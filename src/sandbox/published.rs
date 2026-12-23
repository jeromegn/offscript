//! Publish a single script ahead of time, then load it into private stores.
//!
//! Run [Runtime::publish] and [Runtime::publish_typescript] in a trusted,
//! resource-limited build service. Accept source from authors. Keep the
//! [PublicationKey] and all native code generation under platform control.
//! A package is build- and machine-specific. It contains plaintext JavaScript.
//!
//! Precompile the shared runtime once with [Runtime::precompile] or
//! [Runtime::precompile_with_eval]. Each serving process creates one [Server]
//! from that image. [Server::load] verifies apps before loading native code.
//! It never recompiles an incompatible app. At execution time [SandboxBuilder::allow_eval]
//! optionally enables a metered Wasm frontend that emits interpreted bytecode.
//! Use [crate::with_guest_stack] or a worker with [crate::GUEST_THREAD_STACK_BYTES].
//! See the Rust sandbox guide for the isolation boundary and remaining limits.

mod artifact;
#[cfg(test)]
mod tests;

pub use super::restricted::{Capacity, CompileLimits, ExecutionLimits, LimitError, Sandbox};
use super::{
    BRIDGE, bridge,
    restricted::{self, Compiler, Core, Host, Permit, error, setup_error, ticks},
};
use crate::{embedding, units::published::Published};
use anyhow::{Context, Result, ensure};
pub use artifact::PublicationKey;
use std::{
    collections::HashMap,
    sync::{Arc, OnceLock},
    time::{Duration, Instant},
};
use wasmtime::{Engine, Instance, InstancePre, Module};

// Only the publisher has a path to native compilation. Keep the loader
// indirect so serving-only hosts needn't link the compressed guest either.
enum Eval {
    Disabled,
    Ready(Arc<Compiler>),
    OnDemand {
        build: fn(&Engine) -> Result<Compiler>,
        cached: OnceLock<Result<Arc<Compiler>, String>>,
    },
}

struct Shared {
    core: Arc<Core>,
    code: Published,
    runtime: InstancePre<Host>,
    eval: Eval,
}

impl Shared {
    fn link(core: Arc<Core>, code: Published, eval: Eval) -> Result<Arc<Self>> {
        let runtime = restricted::host::linker(&core.engine)?
            .instantiate_pre(&code.module)
            .map_err(error)?;
        Ok(Arc::new(Self {
            core,
            code,
            runtime,
            eval,
        }))
    }

    fn compiler(&self) -> Result<&Arc<Compiler>> {
        match &self.eval {
            Eval::Disabled => anyhow::bail!("runtime image does not include the eval compiler"),
            Eval::Ready(compiler) => Ok(compiler),
            Eval::OnDemand { build, cached } => cached
                .get_or_init(|| {
                    build(&self.core.engine)
                        .map(Arc::new)
                        .map_err(|e| format!("{e:#}"))
                })
                .as_ref()
                .map_err(|e| anyhow::anyhow!("{e}")),
        }
    }
}

/// A trusted publisher. Can also load its own apps for local execution.
/// Use [Server] to skip runtime generation and native compilation at startup.
#[derive(Clone)]
pub struct Runtime(Arc<Shared>);

impl Runtime {
    /// Build the fixed runtime with the default [Capacity].
    pub fn new() -> Result<Self> {
        Self::with_capacity(Capacity::default())
    }

    /// Prelink the restricted imports and set admission ceilings.
    pub fn with_capacity(capacity: Capacity) -> Result<Self> {
        let core = Core::new(capacity)?;
        let code = Published::build(&core.engine)?;
        let eval = Eval::OnDemand {
            cached: OnceLock::new(),
            build: |engine| {
                crate::units::on_compiler_thread(|| {
                    let wasm = restricted::unpack(include_bytes!("wasm/eval.wasm.gz"), 8 << 20)?;
                    let module = Module::from_binary(engine, &wasm).map_err(error)?;
                    Compiler::new(engine, module)
                })
            },
        };
        Ok(Self(Shared::link(core, code, eval)?))
    }

    /// Prepare the built-in Wasm frontend once, before admitting eval-enabled
    /// sandboxes. Otherwise the first such sandbox builder does this.
    pub fn prepare_eval(&self) -> Result<()> {
        self.0.compiler().map(|_| ())
    }

    /// Produce the authenticated runtime image once per build and machine
    /// configuration. A [Server] using this image cannot enable eval.
    pub fn precompile(&self, key: &PublicationKey) -> Result<Vec<u8>> {
        let _slot = self.0.core.compilers.take()?;
        key.seal_runtime(&self.0.code, None)
    }

    /// Also precompile the metered JavaScript frontend. Individual sandboxes
    /// still need [SandboxBuilder::allow_eval] to evaluate code.
    pub fn precompile_with_eval(&self, key: &PublicationKey) -> Result<Vec<u8>> {
        let _slot = self.0.core.compilers.take()?;
        key.seal_runtime(&self.0.code, Some(self.0.compiler()?.module()))
    }

    /// Compile and authenticate a classic JavaScript script. Native compilation
    /// consumes host resources outside the execution budgets.
    pub fn publish(&self, source: &str, key: &PublicationKey) -> Result<Vec<u8>> {
        let _slot = self.0.core.compilers.take()?;
        self.seal(source, &Default::default(), key)
    }

    /// Strictly check TypeScript and publish the resulting JavaScript with hints.
    /// Apply external resource limits during checking and compilation.
    pub fn publish_typescript(&self, source: &str, key: &PublicationKey) -> Result<Vec<u8>> {
        ensure!(
            source.len() <= PublicationKey::MAX_SOURCE_BYTES,
            LimitError::Source
        );
        let _slot = self.0.core.compilers.take()?;
        let (js, hints) = crate::checked_javascript_with_hints(source, false)?;
        self.seal(&js, &hints, key)
    }

    fn seal(
        &self,
        source: &str,
        hints: &crate::TypeHints,
        key: &PublicationKey,
    ) -> Result<Vec<u8>> {
        ensure!(
            source.len() <= PublicationKey::MAX_SOURCE_BYTES,
            LimitError::Source
        );
        let module = self
            .0
            .code
            .compile(&self.0.core.engine, source, BRIDGE, hints)?;
        key.seal(&module, &self.0.code.abi, source)
    }

    /// Check authenticity and compatibility before loading. The caller must
    /// separately authorize this particular app and revision for the request.
    pub fn load(&self, package: &[u8], key: &PublicationKey) -> Result<Program> {
        self.0.load(package, key)
    }
}

/// A serving host for precompiled apps. Create once per process. Clones
/// share the native modules, interrupt clock and admission limits.
#[derive(Clone)]
pub struct Server(Arc<Shared>);

impl Server {
    /// Verify and load a shared image with the default [Capacity].
    /// Limit input to [PublicationKey::MAX_RUNTIME_BYTES] before reading.
    /// The input buffer can be released immediately after this call.
    pub fn from_precompiled(image: &[u8], key: &PublicationKey) -> Result<Self> {
        Self::from_precompiled_with_capacity(image, key, Capacity::default())
    }

    /// Load a runtime with host-selected admission limits. Invalid or
    /// incompatible images fail without starting a native compiler.
    pub fn from_precompiled_with_capacity(
        image: &[u8],
        key: &PublicationKey,
        capacity: Capacity,
    ) -> Result<Self> {
        let core = Core::new(capacity)?;
        let (code, frontend) = key.open_runtime(&core.engine, image)?;
        let eval = match frontend {
            Some(module) => Eval::Ready(Arc::new(Compiler::new(&core.engine, module)?)),
            None => Eval::Disabled,
        };
        Ok(Self(Shared::link(core, code, eval)?))
    }

    /// Verify and load one published app. Authorize its identity and revision
    /// separately. The input buffer can be released after loading.
    pub fn load(&self, package: &[u8], key: &PublicationKey) -> Result<Program> {
        self.0.load(package, key)
    }
}

impl Shared {
    fn load(self: &Arc<Self>, package: &[u8], key: &PublicationKey) -> Result<Program> {
        let slot = self.core.programs.take()?;
        let (unit, source) = key.open(&self.core.engine, &self.code.abi, package)?;
        let identity = jawsm::script_identity(&source).0;
        // Resolve the immutable import layout once for all stores.
        let exports = unit
            .imports()
            .map(|import| {
                self.code
                    .module
                    .get_export_index(import.name())
                    .with_context(|| format!("missing runtime export {}", import.name()))
            })
            .collect::<Result<Box<[_]>>>()?;
        Ok(Program(Arc::new(Prepared {
            shared: self.clone(),
            unit,
            exports,
            source,
            identity,
            slot: Arc::new(slot),
        })))
    }
}

struct Prepared {
    shared: Arc<Shared>,
    unit: Module,
    exports: Box<[wasmtime::ModuleExport]>,
    source: Arc<str>,
    identity: u64,
    slot: Arc<Permit>,
}

/// An authenticated native module. Clones and live instances share a program slot.
#[derive(Clone)]
pub struct Program(Arc<Prepared>);
impl Program {
    /// Create an independent instance. Dynamic evaluation is off by default.
    pub fn sandbox(&self) -> SandboxBuilder<'_> {
        SandboxBuilder {
            program: &self.0,
            limits: ExecutionLimits::default(),
            eval: false,
            eval_limits: EvalLimits::default(),
        }
    }
}

/// Settings for one private execution store.
pub struct SandboxBuilder<'a> {
    program: &'a Prepared,
    limits: ExecutionLimits,
    eval: bool,
    eval_limits: EvalLimits,
}

impl SandboxBuilder<'_> {
    /// Set execution budgets, including initialization.
    pub fn limits(mut self, limits: ExecutionLimits) -> Self {
        self.limits = limits;
        self
    }

    /// Allow dynamic JavaScript via the metered interpreter. This never
    /// grants imports, I/O, Wasm compilation or native tier promotion.
    pub fn allow_eval(mut self, allow: bool) -> Self {
        self.eval = allow;
        self
    }

    /// Configure the optional frontend. Call [Self::allow_eval] to enable it.
    pub fn eval_limits(mut self, limits: EvalLimits) -> Self {
        self.eval_limits = limits;
        self
    }

    /// Link only against the fixed runtime, install limits and run top-level code.
    pub fn build(self) -> Result<Sandbox> {
        let Prepared {
            shared,
            source,
            identity,
            unit,
            exports,
            slot,
        } = self.program;
        let limits = self.limits;
        limits.validate()?;
        let mut host = Host::new(&limits, source.clone(), *identity);
        host.budget.published = true;
        host.program_slot = Some(slot.clone());
        if self.eval {
            self.eval_limits.validate()?;
            host.dynamic = Some(Box::new(Dynamic {
                compiler: shared.compiler()?.clone(),
                slots: shared.core.compilers.clone(),
                names: shared.code.names.clone(),
                limits: self.eval_limits,
                timeout: limits.timeout,
                started: Instant::now(),
                state: Default::default(),
                sources: HashMap::new(),
                compilations: 0,
                turn: 0,
                retained: 0,
            }));
        }
        restricted::start(&shared.core, &limits, host, |store| {
            let runtime = shared
                .runtime
                .instantiate(&mut *store)
                .map_err(|cause| setup_error(store, cause))?;
            let imports = exports
                .iter()
                .map(|export| {
                    runtime
                        .get_module_export(&mut *store, export)
                        .context("incompatible runtime export")
                })
                .collect::<Result<Vec<_>>>()?;
            let guest = Instance::new(&mut *store, unit, &imports)
                .map_err(|cause| setup_error(store, cause))?;
            drop(imports);
            restricted::set_limits(store, runtime, &limits)?;
            if self.eval {
                crate::dynamic::sandbox::enable(store, runtime)?;
            }
            let status = guest
                .get_typed_func::<(), i32>(&mut *store, "wasi:cli/run@0.2.1#run")
                .map_err(error)?
                .call(&mut *store, ())
                .map_err(|cause| bridge::initialization_error(store, runtime, cause))?;
            ensure!(status == 0, "plugin initialization failed ({status})");
            Ok(runtime)
        })
    }
}

/// Extra ceilings for dynamic code. Reusing an identical linked entry in
/// the same sandbox consumes execution fuel and host work on every call.
#[derive(Clone, Debug)]
pub struct EvalLimits {
    /// Independent metered store per compiler invocation. The enclosing
    /// turn's remaining deadline also applies.
    pub compiler: CompileLimits,
    /// Maximum compiler invocations in a turn, including invalid source.
    pub per_turn: usize,
    /// Maximum compiler invocations over this sandbox's lifetime.
    pub per_sandbox: usize,
    /// Cumulative compiler output and retained UTF-16 source, in bytes.
    pub total_bytes: usize,
}
impl Default for EvalLimits {
    fn default() -> Self {
        Self {
            compiler: CompileLimits {
                source_bytes: 64 << 10,
                memory_bytes: 128 << 20,
                fuel: 1_000_000_000,
                bytecode_bytes: 1 << 20,
                host_bytes: 4 << 20,
                ..Default::default()
            },
            per_turn: 16,
            per_sandbox: 256,
            total_bytes: 4 << 20,
        }
    }
}
impl EvalLimits {
    /// Validate before creating the execution store.
    pub fn validate(&self) -> Result<()> {
        self.compiler.validate()?;
        ensure!(
            self.per_turn > 0 && self.per_sandbox > 0,
            "eval counts must be positive"
        );
        ensure!(self.total_bytes > 0, "eval byte limit must be positive");
        Ok(())
    }
}

pub(super) struct Dynamic {
    compiler: Arc<restricted::Compiler>,
    slots: Arc<restricted::Slots>,
    names: Arc<[u8]>,
    limits: EvalLimits,
    state: embedding::State,
    timeout: Duration,
    started: Instant,
    compilations: usize,
    turn: usize,
    retained: usize,
    sources: HashMap<(u64, u32), Box<[u16]>>,
}
impl Dynamic {
    pub(super) fn begin_turn(&mut self) {
        self.turn = 0;
        self.started = Instant::now();
    }
    pub(super) fn source(&self, identity: u64, length: usize) -> Option<&[u16]> {
        self.sources
            .get(&(identity, u32::try_from(length).ok()?))
            .map(Box::as_ref)
    }
    fn charge(&mut self, n: usize) -> wasmtime::Result<()> {
        if n > self.limits.total_bytes - self.retained {
            return Err(LimitError::EvalBytes.into());
        }
        self.retained += n;
        Ok(())
    }
}

fn compiler_error(cause: anyhow::Error) -> wasmtime::Error {
    if let Some(limit) = cause.downcast_ref::<LimitError>() {
        return (*limit).into();
    }
    wasmtime::format_err!("dynamic bytecode compiler: {cause:#}")
}

// Only the dedicated callback uses these methods. The restricted linker
// never installs the general embedding host or its dynamic compiler.
impl embedding::Host for Host {
    fn offscript(&self) -> &embedding::State {
        &self.dynamic.as_ref().expect("eval enabled").state
    }
    fn offscript_mut(&mut self) -> &mut embedding::State {
        &mut self.dynamic.as_mut().expect("eval enabled").state
    }
    fn runtime_charge(&mut self, bytes: usize) -> wasmtime::Result<()> {
        self.budget.charge(bytes)
    }
    fn allow_dynamic(&self, _: embedding::RealmId, kind: crate::units::DynamicKind) -> bool {
        use crate::units::DynamicKind::*;
        self.dynamic.is_some()
            && matches!(
                kind,
                Eval | DirectEval | Function | Generator | AsyncFunction | AsyncGenerator
            )
    }
    fn allow_web_assembly(&self, _: embedding::RealmId) -> bool {
        false
    }
    fn allow_local_fetch(&self, _: embedding::RealmId, _: &str) -> bool {
        false
    }
    fn dynamic_disk_cache(&self) -> bool {
        false
    }
    fn module_cache(&self) -> bool {
        false
    }
    fn share_tier_up_history(&self) -> bool {
        false
    }
}

impl crate::dynamic::sandbox::Host for Host {
    fn dynamic_source_limit(&self) -> usize {
        self.dynamic
            .as_ref()
            .expect("eval enabled")
            .limits
            .compiler
            .source_bytes
    }
    fn dynamic_work(&mut self, bytes: usize) -> wasmtime::Result<()> {
        self.budget.charge(bytes)
    }
    fn dynamic_compile(&mut self, input: Vec<u8>) -> wasmtime::Result<Vec<u8>> {
        let d = self.dynamic.as_mut().expect("eval enabled");
        if d.turn >= d.limits.per_turn || d.compilations >= d.limits.per_sandbox {
            return Err(LimitError::EvalCompilations.into());
        }
        d.turn += 1;
        d.compilations += 1;
        let _slot = d.slots.take().map_err(compiler_error)?;
        let limits = &d.limits.compiler;
        let remaining = d
            .timeout
            .checked_sub(d.started.elapsed())
            .ok_or(LimitError::Timeout)?;
        let deadline = ticks(remaining.min(limits.timeout)).map_err(compiler_error)?;
        let output = d
            .compiler
            .prepare(&d.names, input, limits, deadline)
            .map_err(compiler_error)?;
        if d.started.elapsed() >= d.timeout {
            return Err(LimitError::Timeout.into());
        }
        d.charge(output.len())?;
        Ok(output)
    }
    fn dynamic_keep_source(&mut self, identity: (u64, u32), text: &str) -> wasmtime::Result<()> {
        let d = self.dynamic.as_mut().expect("eval enabled");
        if !d.sources.contains_key(&identity) {
            let size = (identity.1 as usize).saturating_mul(2);
            d.charge(size)?;
            self.budget.charge(size)?;
            let mut units = Vec::with_capacity(identity.1 as usize);
            units.extend(text.encode_utf16());
            d.sources.insert(identity, units.into_boxed_slice());
        }
        Ok(())
    }
}
