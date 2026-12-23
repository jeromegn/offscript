//! Run synchronous, single-file plugins with private state and JSON input/output.
//!
//! Share a [Runtime] across programs. Compile each [Program] once, then build
//! one [Sandbox] for each independent copy of its globals. Run guest work on
//! a thread with [crate::GUEST_THREAD_STACK_BYTES] of stack, for example via
//! [crate::with_guest_stack]. Compilation is outside the execution limits.
//!
//! This API provides no filesystem, network, timer or Node.js hooks. Dynamic
//! JS compilation is off by default. GC and execution limits do not bound the entire host process.
//! Enable the `sandbox-tier0` Cargo feature for `sandbox::restricted`, which
//! meters both the compiler and the interpreter in separate Wasm stores.
//! The same feature includes `sandbox::published` for authenticated native
//! apps with metered, interpreted dynamic JavaScript enabled by default.
//! Isolate compilation and execution in a separate resource-limited process
//! when accepting untrusted source.

use crate::{embedding, units};
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
    mpsc,
};
use std::time::Duration;
use wasmtime::{Engine, Linker, Module, Store};

mod bridge;
mod host;
/// Compile and run a single script in separate metered Wasm stores.
#[cfg(feature = "sandbox-tier0")]
pub mod restricted;
#[cfg(feature = "sandbox-tier0")]
pub mod published;
#[cfg(test)]
mod tests;

use bridge::{BRIDGE, Bridge, MAX_UNITS};
use host::{Host, linker};

const MIN_HEAP: usize = 2 << 20;
const TICK: Duration = Duration::from_millis(5);
fn error(e: wasmtime::Error) -> anyhow::Error {
    anyhow::anyhow!("{e:#}")
}

struct Shared {
    engine: Engine,
    runtime: Module,
    linker: Linker<Host>,
    clock: Clock,
}

struct Clock {
    active: Arc<AtomicUsize>,
    wake: mpsc::SyncSender<()>,
}

// One interrupt clock per engine. Sleep indefinitely while all stores are idle.
// The last owner disconnects the channel and releases the engine.
struct Turn<'a>(&'a AtomicUsize);
impl Drop for Turn<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}
impl Clock {
    fn new(engine: &Engine) -> Result<Self> {
        let (wake, rx) = mpsc::sync_channel(1);
        let active = Arc::new(AtomicUsize::new(0));
        let clock = engine.clone();
        let running = active.clone();
        std::thread::Builder::new()
            .name("offscript-epoch".into())
            .spawn(move || {
                while rx.recv().is_ok() {
                    while running.load(Ordering::Acquire) > 0 {
                        std::thread::sleep(TICK);
                        clock.increment_epoch();
                    }
                }
            })?;
        Ok(Self { active, wake })
    }
    fn enter(&self) -> Turn<'_> {
        if self.active.fetch_add(1, Ordering::AcqRel) == 0 {
            let _ = self.wake.try_send(());
        }
        Turn(&self.active)
    }
}
impl Shared {
    fn enter(&self, store: &mut Store<Host>, ticks: u64) -> Turn<'_> {
        let turn = self.clock.enter();
        store.set_epoch_deadline(ticks);
        store.data_mut().begin_turn();
        turn
    }
}

/// Shared code and interrupt clock. Clones use the same engine.
#[derive(Clone)]
pub struct Runtime(Arc<Shared>);

impl Runtime {
    /// Prepare one reusable Offscript runtime.
    pub fn new() -> Result<Self> {
        let mut config = crate::runtime_config();
        config
            // Keeping module-wide IR just for inlining adds substantial
            // cold compile memory and loses caller frames in JS stacks.
            .compiler_inlining(wasmtime::Inlining::No)
            .epoch_interruption(true)
            .gc_heap_initial_size(MIN_HEAP as u64);
        let engine = Engine::new(&config).map_err(error)?;
        let runtime = units::on_compiler_thread(|| {
            units::runtime_preparation(units::Variant::Script, Default::default())?.module(&engine)
        })?;
        let linker = linker(&engine)?;
        let clock = Clock::new(&engine)?;
        Ok(Self(Arc::new(Shared {
            engine,
            runtime,
            linker,
            clock,
        })))
    }

    /// Compile a JavaScript script. Declare entry points with `function name(input) { … }`.
    pub fn compile(&self, source: &str) -> Result<Program> {
        self.compile_with_hints(source, &Default::default())
    }

    /// Check a TypeScript script in strict mode and compile it with guarded type hints.
    pub fn compile_typescript(&self, source: &str) -> Result<Program> {
        let (js, hints) = crate::checked_javascript_with_hints(source, false)?;
        self.compile_with_hints(&js, &hints)
    }

    fn compile_with_hints(&self, source: &str, hints: &crate::TypeHints) -> Result<Program> {
        let (unit, sources) = units::on_compiler_thread(|| {
            let (artifact, held) = crate::script_sources::transient(|| {
                crate::script_sources::register(source);
                units::compile_sandbox_script(source, BRIDGE, hints)
            });
            let sources = crate::script_sources::ProgramSources(held);
            let unit = Module::new(&self.0.engine, artifact?.wasm).map_err(error)?;
            Ok((unit, Arc::new(sources)))
        })?;
        Ok(Program {
            shared: self.0.clone(),
            unit,
            sources,
        })
    }
}

/// An immutable plugin. No plugin globals are shared between instances.
#[derive(Clone)]
pub struct Program {
    shared: Arc<Shared>,
    unit: Module,
    sources: Arc<crate::script_sources::ProgramSources>,
}
impl Program {
    /// Configure a fresh instance with a 4 MiB GC heap and one second per turn.
    pub fn sandbox(&self) -> SandboxBuilder<'_> {
        SandboxBuilder {
            program: self,
            heap: 4 << 20,
            console: 16 << 10,
            eval: false,
            timeout: Duration::from_secs(1),
        }
    }
}

/// Limits apply independently to each new store.
pub struct SandboxBuilder<'a> {
    program: &'a Program,
    heap: usize,
    console: usize,
    eval: bool,
    timeout: Duration,
}

impl SandboxBuilder<'_> {
    /// Keep at most this many bytes of console output per turn, 16 KiB by
    /// default. Pass zero to discard it. No capacity is reserved up front.
    pub fn console_limit(mut self, bytes: usize) -> Self {
        self.console = bytes;
        self
    }

    /// Set the maximum GC heap in bytes, at least 2 MiB. The per-memory
    /// limit is the larger of this value and 64 MiB. Neither is a limit on
    /// the total of native code, stacks, linear memories or host resources.
    pub fn gc_heap_limit(mut self, bytes: usize) -> Self {
        self.heap = bytes;
        self
    }

    /// Set an approximate execution timeout per initialization and per call.
    /// Epoch checks run every 5 ms and cannot preempt native host functions.
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Allow JavaScript eval and function constructors in trusted programs.
    /// Off by default. Compiling generated source costs native memory and
    /// cannot be interrupted by an execution deadline. This does not allow
    /// module loading, nested Wasm compilation or OS access.
    pub fn allow_eval(mut self, allow: bool) -> Self {
        self.eval = allow;
        self
    }

    /// Instantiate and run the script once. No I/O capabilities are installed.
    pub fn build(self) -> Result<Sandbox> {
        ensure!(self.heap >= MIN_HEAP, "GC heap must be at least 2 MiB");
        ensure!(!self.timeout.is_zero(), "timeout must be positive");
        let ticks = u64::try_from(self.timeout.as_nanos().div_ceil(TICK.as_nanos()) + 1)?;
        let shared = &self.program.shared;
        let mut store = Store::new(
            &shared.engine,
            Host::new(self.heap, self.console, self.eval),
        );
        store.limiter(|h| h);
        embedding::set_shared_memory_can_block(&mut store, false);
        crate::configure_gc_heap_policy(
            &mut store,
            crate::GcHeapPolicy {
                max_capacity_bytes: Some(self.heap),
                ..Default::default()
            },
        )
        .map_err(error)?;
        let _turn = shared.enter(&mut store, ticks);
        let (runtime, guest) = units::instantiate(
            &mut store,
            &shared.linker,
            &shared.runtime,
            &self.program.unit,
        )
        .map_err(error)?;
        // The small initial heap is for dense hosts. For larger budgets,
        // start at the CLI's 8 MiB so large first allocations have room.
        if self.heap >= 8 << 20 {
            let grow = (8usize << 20).saturating_sub(store.gc_heap_capacity());
            store.gc_heap_grow(grow as u64).map_err(error)?;
        }
        crate::shared_memory::enable_clock_only(&mut store, &runtime)?;
        // Intl lazily loads host-owned constructor factories through this
        // hook. The host policy independently filters guest dynamic code.
        embedding::enable_dynamic(
            &mut store,
            runtime,
            units::Variant::Script,
            Default::default(),
        )?;
        crate::set_microtask_budget(&mut store, &runtime, 1024).map_err(error)?;
        crate::set_max_call_depth(&mut store, &runtime, 1000).map_err(error)?;
        let status = guest
            .get_typed_func::<(), i32>(&mut store, "wasi:cli/run@0.2.1#run")
            .map_err(error)?
            .call(&mut store, ())
            .map_err(|cause| bridge::initialization_error(&mut store, runtime, cause))?;
        ensure!(
            status == 0,
            "plugin initialization failed ({status}) {}",
            String::from_utf8_lossy(&store.data().output)
        );
        let bridge = Bridge::new(&mut store, runtime)?;
        Ok(Sandbox {
            shared: shared.clone(),
            ticks,
            instance: Some((store, bridge)),
            _sources: self.program.sources.clone(),
            input: Input::new(MAX_UNITS),
        })
    }
}

/// A stateful instance. Discarding it releases its store and all guest roots.
pub struct Sandbox {
    shared: Arc<Shared>,
    ticks: u64,
    instance: Option<(Store<Host>, Bridge)>,
    // Function source text must also live through calls after Program drops.
    _sources: Arc<crate::script_sources::ProgramSources>,
    input: Input,
}
impl Sandbox {
    /// True after a trap or a failure reading a result from the guest. Build a
    /// fresh sandbox from the program to resume with clean state.
    pub fn is_retired(&self) -> bool {
        self.instance.is_none()
    }

    /// Console bytes from initialization or the last call, up to the configured limit.
    /// No host file descriptor is available to the plugin.
    pub fn output(&self) -> &[u8] {
        self.instance
            .as_ref()
            .map_or(&[], |(store, _)| store.data().output.as_slice())
    }

    /// Call a global function with one JSON argument. Names, serialized inputs
    /// and results are each limited to 16,384 UTF-16 code units. A Wasm trap
    /// (including a timeout) retires this store. A JS exception is recoverable.
    pub fn call(&mut self, name: &str, input: &Value) -> Result<Value> {
        let (store, bridge) = self
            .instance
            .as_mut()
            .context("sandbox retired after a trap")?;
        self.input.0.clear();
        serde_json::to_writer(&mut self.input, input)?;
        let text = std::str::from_utf8(&self.input.0)?;
        for s in [name, text] {
            ensure!(
                s.len() <= MAX_UNITS || s.encode_utf16().take(MAX_UNITS + 1).count() <= MAX_UNITS,
                "sandbox input too long"
            );
        }
        let result = {
            let _turn = self.shared.enter(store, self.ticks);
            bridge.call(store, name, text)
        };
        let json = match result {
            Ok(json) => json,
            Err(e) => {
                self.instance = None;
                return Err(e);
            }
        };
        if let Some(message) = json.strip_prefix('!') {
            bail!("plugin: {message}");
        }
        Ok(serde_json::from_str(&json)?)
    }
}

// Bound serialization even when passed a huge JSON value. UTF-8 takes at
// most three bytes per UTF-16 code unit. Reuse the buffer between calls.
struct Input(Vec<u8>, usize);
impl Input {
    fn new(units: usize) -> Self {
        Self(Vec::new(), 3 * units)
    }
}
impl std::io::Write for Input {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if bytes.len() > self.1 - self.0.len() {
            return Err(std::io::Error::other("sandbox input too long"));
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
