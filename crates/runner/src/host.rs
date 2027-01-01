//! Host for compiler-produced, whole-program native images. Only the cold
//! store state differs from the CLI. Both link the same runtime imports.
use std::sync::{Arc, OnceLock};
use wasmtime::{Engine, Instance, Linker, Module, Result, Store, bail, ensure, error::Context};

#[cfg(feature = "node")]
#[path = "host/node.rs"]
pub(crate) mod embedding;
#[cfg(feature = "node")]
#[path = "../../../src/host/fetch.rs"]
mod fetch;
#[cfg(feature = "intl")]
#[path = "../../../src/intl/host.rs"]
mod intl;
#[path = "../../../src/javascript.rs"]
pub(crate) mod javascript;
#[path = "../../../src/musl_math.rs"]
pub(crate) mod musl_math;
#[path = "../../../src/musl_math_tables.rs"]
pub(crate) mod musl_math_tables;
#[path = "../../../src/stack_traces.rs"]
mod stack_traces;
#[path = "../../../src/temporal.rs"]
mod temporal;
mod timers;
#[path = "../../../src/host/wasi.rs"]
mod wasi;
#[path = "../../../src/host/weak.rs"]
mod weak;
pub(crate) use weak::{Sentinel, WeakDeaths};

/// Minimal interface used by the generic imports shared with the embedder.
/// The runner has one store type and needs no compiler, module loader or
/// dynamic realm state.
pub(crate) trait Runtime: Send + 'static {
    fn offscript(&self) -> &Host;
    fn offscript_mut(&mut self) -> &mut Host;
    fn runtime_charge(&mut self, bytes: usize) -> wasmtime::Result<()>;
}
#[cfg(not(feature = "node"))]
pub(crate) mod embedding {
    pub(crate) use super::Runtime as Host;
}

pub(crate) struct Host {
    pub(crate) stdout: Vec<u8>,
    pub(crate) import_calls: u64,
    stream_output: bool,
    pub(crate) weak: OnceLock<Arc<WeakDeaths>>,
    weak_limit: usize,
    #[cfg(feature = "intl")]
    intl_payload: Option<offscript_intl_host::Payload>,
    zones: Option<Box<temporal::Zones>>,
    stacks: stack_traces::Frames,
    pub(crate) timers: timers::Timers,
    #[cfg(feature = "node")]
    node: Option<Box<crate::node_compat::NodeState>>,
    #[cfg(feature = "node")]
    argv: Vec<String>,
    #[cfg(feature = "node")]
    pub(crate) http: Option<Arc<embedding::os::HttpFetch>>,
    #[cfg(feature = "node")]
    pending: Option<Box<crate::host_fetch::Pending>>,
    #[cfg(feature = "node")]
    pub(crate) compression: Option<Arc<crate::web_compression::Quota>>,
}

impl Host {
    pub(crate) fn weak(&self) -> &Arc<WeakDeaths> {
        self.weak.get_or_init(Default::default)
    }

    fn temporal(&mut self) -> &mut temporal::Zones {
        self.zones.get_or_insert_with(Default::default)
    }
}

impl Runtime for Host {
    fn offscript(&self) -> &Host {
        self
    }
    fn offscript_mut(&mut self) -> &mut Host {
        self
    }
    fn runtime_charge(&mut self, _: usize) -> Result<()> {
        self.import_calls += 1;
        Ok(())
    }
}

pub(crate) fn guest_thread_builder() -> std::thread::Builder {
    std::thread::Builder::new().stack_size(crate::GUEST_THREAD_STACK_BYTES)
}

fn linker(engine: &Engine) -> Result<Linker<Host>> {
    let mut linker = Linker::new(engine);
    javascript::link_host(&mut linker)?;
    temporal::link_host(&mut linker)?;
    #[cfg(feature = "intl")]
    intl::link_host(&mut linker)?;
    #[cfg(feature = "node")]
    {
        crate::node_compat::link(&mut linker)?;
        crate::web_compression::link(&mut linker)?;
        crate::host_fetch::link(&mut linker)?;
    }
    stack_traces::link(&mut linker)?;
    crate::script_sources::link(&mut linker)?;
    wasi::link(&mut linker, || true)?;
    // Require a concrete implementation for every imported function.
    // Unsupported modules fail here, before any guest code runs.
    Ok(linker)
}

fn instantiate(
    engine: &Engine,
    module: &Module,
    stream_output: bool,
    deadline: u64,
) -> Result<(Store<Host>, Instance)> {
    let linker = linker(engine)?;
    let mut store = Store::new(
        engine,
        Host {
            stdout: Vec::new(),
            import_calls: 0,
            stream_output,
            weak: OnceLock::new(),
            weak_limit: usize::MAX,
            #[cfg(feature = "intl")]
            intl_payload: None,
            zones: None,
            stacks: Default::default(),
            timers: Default::default(),
            #[cfg(feature = "node")]
            node: None,
            #[cfg(feature = "node")]
            argv: Vec::new(),
            #[cfg(feature = "node")]
            http: None,
            #[cfg(feature = "node")]
            pending: None,
            #[cfg(feature = "node")]
            compression: None,
        },
    );
    // Keep the same generational heap policy as the CLI.
    store.set_gc_heap_growth_target(Some(33))?;
    store.set_gc_heap_target_utilization(40)?;
    store.set_epoch_deadline(deadline);
    let instance = linker.instantiate(&mut store, module)?;
    timers::enable(&mut store, &instance)?;
    Ok((store, instance))
}

#[cfg(feature = "http")]
pub(crate) fn initialize_with_deadline(
    engine: &Engine,
    module: &Module,
    stream_output: bool,
    ticks: u64,
) -> Result<(Store<Host>, Instance)> {
    let (mut store, instance) = instantiate(engine, module, stream_output, ticks)?;
    #[cfg(feature = "web-crypto")]
    crate::web_crypto::enable(&mut store, instance).map_err(|e| wasmtime::format_err!("{e:#}"))?;
    let run = instance.get_typed_func::<(), i32>(&mut store, "wasi:cli/run@0.2.1#run")?;
    let code = run.call(&mut store, ()).with_context(|| {
        format!(
            "guest execution; output: {}",
            String::from_utf8_lossy(&store.data().stdout)
        )
    })?;
    ensure!(code == 0, "guest returned exit code {code}");
    if let Some(setup) = instance.get_func(&mut store, "offscript.setup") {
        setup.typed::<(), ()>(&store)?.call(&mut store, ())?;
    }
    Ok((store, instance))
}

pub(crate) fn run_script(module: &Module, program: String) -> anyhow::Result<()> {
    execute(module, program).map_err(|error| anyhow::anyhow!("{error:#}"))
}

fn execute(module: &Module, program: String) -> Result<()> {
    ensure!(
        module.get_export("offscript.http.dispatch").is_none(),
        "HTTP programs must be run with `offscript serve`"
    );
    let (mut store, instance) = instantiate(module.engine(), module, true, 0)?;
    #[cfg(feature = "node")]
    {
        store.data_mut().argv = crate::standalone::script_argv(program);
        crate::node_compat::http_server::enable(&mut store);
        crate::web_crypto::enable(&mut store, instance)
            .map_err(|e| wasmtime::format_err!("{e:#}"))?;
    }
    #[cfg(not(feature = "node"))]
    drop(program);
    crate::load_timings::mark("instantiate");
    // As in the standalone CLI, a script runs its promise checkpoint
    // without the per-turn budget used by long-lived applications.
    if let Some(set) =
        instance.get_cached_func(&mut store, export_key!("offscript.microtask_budget"))
    {
        set.typed::<i32, ()>(&store)?.call(&mut store, 0)?;
    }
    if let Some(set) = instance.get_cached_func(&mut store, export_key!("offscript.uncaught_fd")) {
        set.typed::<i32, ()>(&store)?
            .call(&mut store, wasi::UNCAUGHT_FD)?;
    }
    let result = instance
        .get_typed_func::<(), i32>(&mut store, "wasi:cli/run@0.2.1#run")?
        .call(&mut store, ());
    #[cfg(feature = "node")]
    let result = result.and_then(|code| {
        if code == 0 { fetch::drive_host_fetches(&mut store, &instance)?; }
        Ok(code)
    });
    let result = result.context("guest execution");
    crate::load_timings::mark("top level");
    if !store.data().stdout.is_empty() {
        let text = String::from_utf8_lossy(&store.data().stdout);
        let message = text.trim_end_matches('\n');
        if std::env::var_os("OFFSCRIPT_WASM_BACKTRACE").as_deref()
            == Some(std::ffi::OsStr::new("1"))
            && let Err(error) = &result
        {
            bail!("{message}\n{error:#}");
        }
        bail!("{message}");
    }
    let code = result?;
    ensure!(code == 0, "guest returned exit code {code}");
    Ok(())
}
