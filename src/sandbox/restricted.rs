//! Experimental single-script SDK for running plugins without guest-directed
//! native compilation. Enable the `sandbox-tier0` feature. Share one [Runtime]
//! across callers and set [Capacity] to fit your host.
//!
//! Both the compiler and the Tier 0 interpreter run in fresh, independently
//! metered Wasm stores. Only the two fixed modules shipped with Offscript
//! enter Wasmtime's native compiler. The execution store receives bytecode
//! as data and has no import for compiling new code.
//!
//! Use [crate::with_guest_stack] or a pool with [crate::GUEST_THREAD_STACK_BYTES]
//! of stack per worker. Limits bound specific resources, not total process
//! memory or the impact of a native runtime defect. See the repository's
//! Rust sandbox guide for the threat model and the remaining limitations.
mod compiler;
pub(super) mod host;
mod limits;
mod record;
#[cfg(test)]
mod tests;

use super::{
    Clock, Input, MIN_HEAP, TICK,
    bridge::{self, Bridge, BridgeHost},
};
use anyhow::{Context, Result, bail, ensure};
pub(super) use compiler::Compiler;
pub(super) use host::Host;
pub use limits::{Capacity, CompileLimits, ExecutionLimits, LimitError};
use record::Record;
use serde_json::Value;
use std::io::Read;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use std::time::Duration;
use wasmtime::{Config, Engine, InstancePre, Module, Store, Trap, Val};

// Leave headroom on ordinary Rust threads. Deeply nested Wasm calls can
// trap before the JavaScript guard for functions with large frames.
const WASM_STACK: usize = 512 << 10;

pub(super) fn error(cause: wasmtime::Error) -> anyhow::Error {
    if let Some(limit) = cause.downcast_ref::<LimitError>() {
        return (*limit).into();
    }
    if cause.is::<wasmtime::GcHeapOutOfMemory<()>>() {
        return LimitError::Memory.into();
    }
    match cause.downcast_ref::<Trap>() {
        Some(Trap::OutOfFuel) => LimitError::Fuel.into(),
        Some(Trap::Interrupt) => LimitError::Timeout.into(),
        _ => super::error(cause),
    }
}

pub(super) fn setup_error(store: &Store<Host>, cause: wasmtime::Error) -> anyhow::Error {
    match store.data().budget.denied() {
        Some(limit) => limit.into(),
        None => error(cause),
    }
}

impl BridgeHost for Host {
    fn guest_error(&self, cause: wasmtime::Error) -> anyhow::Error {
        if (matches!(
            cause.downcast_ref::<Trap>(),
            Some(Trap::UnreachableCodeReached)
        ) || (self.dynamic.is_some() && !cause.is::<Trap>() && !cause.is::<LimitError>()))
            && let Some(limit) = self.budget.denied()
        {
            return limit.into();
        }
        error(cause)
    }
    fn check_result(&mut self, units: usize) -> Result<()> {
        ensure!(units <= self.message_units, LimitError::Message);
        self.budget.charge(units * 2).map_err(error)
    }
}

pub(super) fn ticks(timeout: Duration) -> Result<u64> {
    Ok(u64::try_from(
        timeout.as_nanos().div_ceil(TICK.as_nanos()) + 1,
    )?)
}

// Reject instead of queueing unbounded host work. Every reservation releases
// on early return, including compiler diagnostics and traps during startup.
pub(super) struct Slots {
    left: AtomicUsize,
    exhausted: LimitError,
}
pub(super) struct Permit(Arc<Slots>);
impl Slots {
    fn new(n: usize, exhausted: LimitError) -> Arc<Self> {
        Arc::new(Self {
            left: AtomicUsize::new(n),
            exhausted,
        })
    }
    pub(super) fn take(self: &Arc<Self>) -> Result<Permit> {
        self.left
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1))
            .map_err(|_| self.exhausted)?;
        Ok(Permit(self.clone()))
    }
}
impl Drop for Permit {
    fn drop(&mut self) {
        self.0.left.fetch_add(1, Ordering::Relaxed);
    }
}

struct Shared {
    core: Arc<Core>,
    interpreter: InstancePre<Host>,
    names: Arc<[u8]>,
    start: u32,
}

impl std::ops::Deref for Shared {
    type Target = Core;
    fn deref(&self) -> &Core {
        &self.core
    }
}

// Shared admission, metering and compiler infrastructure for both paths.
pub(super) struct Core {
    pub(super) engine: Engine,
    clock: Clock,
    compiler: std::sync::OnceLock<std::result::Result<Arc<Compiler>, String>>,
    pub(super) compilers: Arc<Slots>,
    pub(super) programs: Arc<Slots>,
    sandboxes: Arc<Slots>,
    turns: Arc<Slots>,
}

impl Core {
    pub(super) fn new(capacity: Capacity) -> Result<Arc<Self>> {
        capacity.validate()?;
        let mut config = Config::new();
        config
            .collector(wasmtime::Collector::Generational)
            .wasm_gc(true)
            .wasm_function_references(true)
            .wasm_exceptions(true)
            .wasm_threads(false)
            .max_wasm_stack(WASM_STACK)
            .wasm_backtrace_max_frames(None)
            .compiler_inlining(wasmtime::Inlining::No)
            .offscript_host_entries_for_exports_only(true)
            .epoch_interruption(true)
            .consume_fuel(true)
            .gc_heap_initial_size(MIN_HEAP as u64);
        let engine = Engine::new(&config).map_err(error)?;
        Ok(Arc::new(Self {
            clock: Clock::new(&engine)?,
            engine,
            compiler: Default::default(),
            compilers: Slots::new(capacity.compilers, LimitError::Compilers),
            programs: Slots::new(capacity.programs, LimitError::Programs),
            sandboxes: Slots::new(capacity.sandboxes, LimitError::Sandboxes),
            turns: Slots::new(capacity.turns, LimitError::Turns),
        }))
    }

    // Only initialize from trusted setup, before starting a guest turn.
    pub(super) fn compiler(&self) -> Result<&Arc<Compiler>> {
        self.compiler
            .get_or_init(|| {
                crate::units::on_compiler_thread(|| {
                    let module = Module::from_binary(
                        &self.engine,
                        &unpack(include_bytes!("wasm/compiler.wasm.gz"), 32 << 20)?,
                    )
                    .map_err(error)?;
                    Compiler::new(&self.engine, module).map(Arc::new)
                })
                .map_err(|e| format!("{e:#}"))
            })
            .as_ref()
            .map_err(|e| anyhow::anyhow!("{e}"))
    }
}

fn unpack(data: &[u8], max: usize) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    flate2::read::GzDecoder::new(data)
        .take((max + 1) as u64)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= max, "oversized embedded module");
    Ok(bytes)
}

fn names(wasm: &[u8]) -> Result<Arc<[u8]>> {
    for payload in wasmparser::Parser::new(0).parse_all(wasm) {
        if let wasmparser::Payload::CustomSection(s) = payload?
            && s.name() == "offscript.tier0.names"
        {
            return Ok(Arc::from(s.data()));
        }
    }
    bail!("missing interpreter name table")
}

/// A fixed pair of prelinked modules and shared admission limits. Cloning
/// a runtime shares all four slot pools, including the compiler limit.
#[derive(Clone)]
pub struct Runtime(Arc<Shared>);
impl Runtime {
    /// Compile the two built-in modules once with the default [Capacity].
    pub fn new() -> Result<Self> {
        Self::with_capacity(Capacity::default())
    }

    /// Set maximum concurrency and resident program and sandbox counts.
    pub fn with_capacity(capacity: Capacity) -> Result<Self> {
        let core = Core::new(capacity)?;
        core.compiler()?;
        let engine = &core.engine;
        let (interpreter, names) = crate::units::on_compiler_thread(|| {
            let wasm = unpack(include_bytes!("wasm/interpreter.wasm.gz"), 8 << 20)?;
            let names = names(&wasm)?;
            let interpreter = Module::from_binary(engine, &wasm).map_err(error)?;
            Ok((interpreter, names))
        })?;
        // Names.start is the first postcard field in the trusted module.
        let (start, _) = postcard::take_from_bytes::<u32>(&names)?;
        let interpreter = host::linker(engine)?
            .instantiate_pre(&interpreter)
            .map_err(error)?;
        Ok(Self(Arc::new(Shared {
            core,
            interpreter,
            names,
            start,
        })))
    }

    /// Compile one classic JavaScript script with default budgets.
    pub fn compile(&self, source: &str) -> Result<Program> {
        self.compile_with_limits(source, &CompileLimits::default())
    }
    /// Type-check a TypeScript script and emit interpreted bytecode.
    pub fn compile_typescript(&self, source: &str) -> Result<Program> {
        self.compile_typescript_with_limits(source, &CompileLimits::default())
    }
    /// Compile JavaScript under the supplied budgets.
    pub fn compile_with_limits(&self, source: &str, limits: &CompileLimits) -> Result<Program> {
        self.prepare(0, source, limits)
    }
    /// Check and compile TypeScript under a single compiler budget.
    pub fn compile_typescript_with_limits(
        &self,
        source: &str,
        limits: &CompileLimits,
    ) -> Result<Program> {
        self.prepare(1, source, limits)
    }
    fn prepare(&self, language: u8, source: &str, limits: &CompileLimits) -> Result<Program> {
        limits.validate()?;
        ensure!(source.len() <= limits.source_bytes, LimitError::Source);
        let _compiler = self.0.compilers.take()?;
        let permit = self.0.programs.take()?;
        let mut input = Vec::with_capacity(source.len() + 1);
        input.push(language);
        input.extend_from_slice(source.as_bytes());
        let bytes = {
            let _clock = self.0.clock.enter();
            self.0
                .compiler()?
                .prepare(&self.0.names, input, limits, ticks(limits.timeout)?)?
        };
        let record = Record::parse(bytes, self.0.start)?;
        Ok(Program(Arc::new(Prepared {
            shared: self.0.clone(),
            record,
            _permit: permit,
        })))
    }
}

struct Prepared {
    shared: Arc<Shared>,
    record: Record,
    _permit: Permit,
}
/// Immutable bytecode. Clones share the same program slot and source text.
#[derive(Clone)]
pub struct Program(Arc<Prepared>);
impl Program {
    /// Configure an independent copy of this program.
    pub fn sandbox(&self) -> SandboxBuilder<'_> {
        SandboxBuilder {
            program: &self.0,
            limits: ExecutionLimits::default(),
        }
    }
}

/// Settings for one instance. Initialization consumes its own turn.
pub struct SandboxBuilder<'a> {
    program: &'a Prepared,
    limits: ExecutionLimits,
}
impl SandboxBuilder<'_> {
    /// Set the per-store and per-turn budgets.
    pub fn limits(mut self, limits: ExecutionLimits) -> Self {
        self.limits = limits;
        self
    }

    /// Create a private store, install the bytecode and run top-level code.
    pub fn build(self) -> Result<Sandbox> {
        let Prepared { shared, record, .. } = self.program;
        let limits = self.limits;
        let host = Host::new(&limits, record.source.clone(), record.identity);
        start(&shared.core, &limits, host, |store| {
            let instance = shared
                .interpreter
                .instantiate(&mut *store)
                .map_err(|cause| setup_error(store, cause))?;
            record.install(&mut *store, instance)?;
            set_limits(store, instance, &limits)?;
            for (name, args, results) in [
                ("func/fs_runtime_start", &[][..], &mut [][..]),
                (
                    "func/fs_tier0_script_record",
                    &[Val::I32(record.root)][..],
                    &mut [Val::null_any_ref()][..],
                ),
                ("func/fs_promise_drain", &[][..], &mut [][..]),
            ] {
                instance
                    .get_func(&mut *store, name)
                    .context(name)?
                    .call(&mut *store, args, results)
                    .map_err(|cause| bridge::initialization_error(&mut *store, instance, cause))?;
            }
            Ok(instance)
        })
    }
}

pub(super) fn set_limits(
    store: &mut Store<Host>,
    instance: wasmtime::Instance,
    limits: &ExecutionLimits,
) -> Result<()> {
    ensure!(
        crate::set_max_call_depth(&mut *store, &instance, limits.call_depth).map_err(error)?
            && crate::set_microtask_budget(&mut *store, &instance, limits.microtasks)
                .map_err(error)?,
        "missing runtime limits"
    );
    Ok(())
}

pub(super) fn start(
    shared: &Arc<Core>,
    limits: &ExecutionLimits,
    host: Host,
    initialize: impl FnOnce(&mut Store<Host>) -> Result<wasmtime::Instance>,
) -> Result<Sandbox> {
    limits.validate()?;
    let ticks = ticks(limits.timeout)?;
    let permit = shared.sandboxes.take()?;
    let _turn = shared.turns.take()?;
    let mut store = Store::new(&shared.engine, host);
    store.limiter(|host| &mut host.budget);
    crate::configure_gc_heap_policy(
        &mut store,
        crate::GcHeapPolicy {
            max_capacity_bytes: Some(limits.gc_heap_bytes),
            ..Default::default()
        },
    )
    .map_err(|cause| setup_error(&store, cause))?;
    let _clock = shared.clock.enter();
    store.set_fuel(limits.fuel).map_err(error)?;
    store.set_epoch_deadline(ticks);
    store.data_mut().begin_turn();
    let instance = initialize(&mut store)?;
    crate::embedding::clear_kept_objects(&mut store).map_err(error)?;
    let bridge = Bridge::new(&mut store, instance)?;
    Ok(Sandbox {
        shared: shared.clone(),
        fuel: limits.fuel,
        ticks,
        instance: Some(Live {
            store,
            bridge,
            _permit: permit,
        }),
        input: Input::new(limits.message_units),
    })
}
// Match serde_json's default maximum of 127 nested containers. Delimiters
// appear only at the formatter boundary, never inside quoted text.
struct Depth(u8);
impl Depth {
    fn enter(&mut self) -> std::io::Result<()> {
        if self.0 == 127 {
            return Err(std::io::Error::other("JSON nesting too deep"));
        }
        self.0 += 1;
        Ok(())
    }
}
impl serde_json::ser::Formatter for Depth {
    fn begin_array<W: std::io::Write + ?Sized>(&mut self, w: &mut W) -> std::io::Result<()> {
        self.enter()?;
        w.write_all(b"[")
    }
    fn end_array<W: std::io::Write + ?Sized>(&mut self, w: &mut W) -> std::io::Result<()> {
        self.0 -= 1;
        w.write_all(b"]")
    }
    fn begin_object<W: std::io::Write + ?Sized>(&mut self, w: &mut W) -> std::io::Result<()> {
        self.enter()?;
        w.write_all(b"{")
    }
    fn end_object<W: std::io::Write + ?Sized>(&mut self, w: &mut W) -> std::io::Result<()> {
        self.0 -= 1;
        w.write_all(b"}")
    }
}

struct Live {
    store: Store<Host>,
    bridge: Bridge,
    _permit: Permit,
}

/// One plugin's private state. A trap drops the entire execution store.
pub struct Sandbox {
    shared: Arc<Core>,
    ticks: u64,
    fuel: u64,
    instance: Option<Live>,
    input: Input,
}
impl Sandbox {
    /// True if a trap or invalid result retired this instance.
    pub fn is_retired(&self) -> bool {
        self.instance.is_none()
    }
    /// Console output retained during the most recent turn on a live store.
    pub fn output(&self) -> &[u8] {
        self.instance
            .as_ref()
            .map_or(&[], |live| &live.store.data().output)
    }
    /// Current accounted memory reservations, including GC. Zero after retirement.
    pub fn memory_bytes(&self) -> usize {
        self.instance
            .as_ref()
            .map_or(0, |live| live.store.data().budget.memory_bytes())
    }
    /// Host work charged during the most recent turn on a live store.
    pub fn host_bytes(&self) -> usize {
        self.instance
            .as_ref()
            .map_or(0, |live| live.store.data().budget.charged())
    }
    /// Wasm fuel consumed during the most recent turn on a live store.
    pub fn fuel_consumed(&self) -> Option<u64> {
        self.instance
            .as_ref()?
            .store
            .get_fuel()
            .ok()
            .map(|remaining| self.fuel.saturating_sub(remaining))
    }
    /// Call a global function with one JSON argument. Admission failures and
    /// overlong inputs leave state untouched. Guest exceptions are recoverable.
    pub fn call(&mut self, name: &str, input: &Value) -> Result<Value> {
        let live = self
            .instance
            .as_mut()
            .context("sandbox retired after a trap")?;
        let _turn = self.shared.turns.take()?;
        let store = &mut live.store;
        let max = store.data().message_units;
        ensure!(
            name.len() <= max || name.encode_utf16().take(max + 1).count() <= max,
            LimitError::Message
        );
        self.input.0.clear();
        // A host can construct arbitrarily nested Values without ever using
        // serde_json's depth-limited parser. Bound recursion on the way in too.
        let mut writer = serde_json::Serializer::with_formatter(&mut self.input, Depth(0));
        serde::Serialize::serialize(input, &mut writer).map_err(|_| LimitError::Message)?;
        let text = std::str::from_utf8(&self.input.0)?;
        ensure!(
            text.len() <= max || text.encode_utf16().count() <= max,
            LimitError::Message
        );
        store.data_mut().begin_turn();
        store
            .data_mut()
            .budget
            .charge(name.len() + text.len())
            .map_err(error)?;
        store.set_fuel(self.fuel).map_err(error)?;
        let result = {
            let _clock = self.shared.clock.enter();
            store.set_epoch_deadline(self.ticks);
            live.bridge.call(store, name, text)
        };
        let result = match result {
            Ok(json) if json.starts_with('!') => bail!("plugin: {}", &json[1..]),
            Ok(json) => serde_json::from_str(&json).context("invalid sandbox JSON"),
            Err(e) => Err(e),
        };
        if result.is_err() {
            self.instance = None;
        }
        result
    }
}
