//! Trusted Node applications served by Offscript's HTTP worker pool.
use super::{CliRunPolicy, Host};
use anyhow::{Context, Result};
use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use wasmtime::{Engine, Instance, Linker, Module, Store};

/// The entry, runtime and linker are shared across workers. Each worker
/// evaluates the entry once in its own Store with a private module graph.
#[doc(hidden)]
pub struct NodeServerProgram {
    module: Module,
    runtime: Option<Module>,
    options: crate::JavascriptOptions,
    linker: Linker<Host>,
    policy: CliRunPolicy,
    argv: Vec<String>,
    files: Option<Arc<super::ServerFiles>>,
}

impl NodeServerProgram {
    /// Use the same module wrapper as createRequire for CommonJS entries.
    /// A bare script would have no require, __filename or __dirname.
    pub fn linked_javascript(
        path: &std::path::Path,
        options: crate::JavascriptOptions,
    ) -> Result<Vec<u8>> {
        let path = path
            .canonicalize()
            .with_context(|| format!("reading {}", path.display()))?;
        let mut source = std::fs::read_to_string(&path)?;
        if crate::modules::node_cjs::is_required_commonjs(&path, &source) {
            source = crate::modules::node_cjs::wrap_for_require(&source, &path)?;
        }
        Ok(crate::units::compile_module_source_with_options(&path, &source, options)?.wasm)
    }

    /// Prepare the output of the CLI's Node script compiler. The server
    /// grants the application the same filesystem and network access as
    /// `run --node`, except that listen() registers a worker callback.
    pub fn new(
        wasm: &[u8],
        argv: Vec<String>,
        lazy: Option<crate::lazy::LazyOptions>,
        heap: u64,
    ) -> Result<Self> {
        let engine = crate::http::prepared::engine_with_gc_heap(Some(heap))?;
        let module = crate::units::cached_module(&engine, wasm)?;
        let (runtime, options) = match crate::units::runtime_id(&module) {
            Some(id) => {
                let (runtime, options) =
                    crate::units::script_runtime_module_with_hint(&engine, &id, true)?;
                anyhow::ensure!(options.node_compat, "expected a Node script runtime");
                (Some(runtime), options)
            }
            None => (None, crate::JavascriptOptions::default()),
        };
        let linker = super::linker(&engine).map_err(|e| anyhow::anyhow!("{e:#}"))?;
        crate::preparation_memory::release();
        Ok(Self {
            module,
            runtime,
            options,
            linker,
            policy: CliRunPolicy::new(Some(true), lazy),
            argv,
            files: None,
        })
    }

    /// Auto-detection selects the loader, not unrestricted Node capabilities.
    /// Restrict runtime reads to the project, including framework assets in
    /// sibling directories, and keep the listener's private key out of it.
    pub fn restrict_to_app(&mut self, input: &Path, key: Option<&Path>) -> Result<()> {
        let entry = input.canonicalize()?;
        let cwd = std::env::current_dir()?.canonicalize()?;
        let root = if entry.starts_with(&cwd)
            && cwd.parent().is_some()
            && std::env::home_dir().as_ref() != Some(&cwd)
        {
            cwd
        } else {
            entry
                .parent()
                .context("missing application directory")?
                .to_owned()
        };
        anyhow::ensure!(
            root.parent().is_some() && std::env::home_dir().as_ref() != Some(&root),
            "serve a Node app from a project directory or use --node for trusted host access"
        );
        let private_key = key
            .map(Path::canonicalize)
            .transpose()
            .context("resolving TLS private key")?;
        self.files = Some(Arc::new(super::ServerFiles { root, private_key }));
        Ok(())
    }

    pub(crate) fn engine(&self) -> &Engine {
        self.module.engine()
    }

    pub(crate) fn instantiate(
        &self,
        address: SocketAddr,
        gc_target_percent: Option<u8>,
        encrypted: bool,
    ) -> Result<(Store<Host>, Instance)> {
        self.start(address, gc_target_percent, encrypted)
            .map_err(|e| anyhow::anyhow!("{e:#}"))
            .context("starting Node HTTP worker")
    }

    fn start(
        &self,
        address: SocketAddr,
        gc_target_percent: Option<u8>,
        encrypted: bool,
    ) -> wasmtime::Result<(Store<Host>, Instance)> {
        // Frameworks also use these values to construct public URLs and
        // self-requests. Never change the native process's environment.
        let mut env = if self.files.is_some() {
            vec![("NODE_ENV".into(), "production".into())]
        } else {
            let mut env = super::node_environment();
            env.retain(|(key, _)| !matches!(key.as_str(), "HOST" | "HOSTNAME" | "PORT"));
            env
        };
        let host = address.ip().to_string();
        env.push(("HOST".into(), host.clone()));
        env.push(("HOSTNAME".into(), host));
        env.push(("PORT".into(), address.port().to_string()));
        let mut store = Store::new(
            self.engine(),
            Host {
                stream_output: true,
                cli_io: true,
                server_files: self.files.clone(),
                module_lazy: self.policy.module_lazy.clone(),
                node_env: Some(env),
                node_cwd: std::env::current_dir()
                    .ok()
                    .and_then(|p| p.into_os_string().into_string().ok()),
                node_argv: Some(self.argv.clone()),
                ..Host::default()
            },
        );
        super::configure_gc_heap(&mut store);
        match gc_target_percent {
            Some(percent) => store.set_gc_heap_target_utilization(percent)?,
            None => store.set_gc_heap_target_utilization_above(65, 8 << 20)?,
        }
        // Allow cold module graphs time to load. The driver resets the
        // deadline for each request using the server's 10 ms epoch clock.
        store.set_epoch_deadline(30_000);
        crate::node_compat::http_server::capture(&mut store, address, encrypted);
        let (runtime, entry) = super::instantiate_script(
            &mut store,
            &self.linker,
            &self.module,
            self.runtime.as_ref(),
            self.options,
        )?;
        super::enable_script_tiering(&mut store, self.policy.tiered(), true, None)?;
        if let Some(set) = runtime.get_cached_func(&mut store, export_key!("offscript.uncaught_fd"))
        {
            set.typed::<i32, ()>(&store)?.call(&mut store, 2)?;
        }
        let code = entry
            .get_typed_func::<(), i32>(&mut store, "wasi:cli/run@0.2.1#run")?
            .call(&mut store, ())?;
        wasmtime::ensure!(code == 0, "Node entry returned exit code {code}");
        // Check once after loading the module graph. A large old generation
        // beside a busy nursery leaves too little room for promotion at 65%.
        // Wasmtime then compacts every 16 minors to reclaim host sentinels.
        // Restore the normal generational target for these workers so it can
        // use its longer (at most 64 minors) interval when there's headroom.
        // An oversized initial reservation alone says nothing about retention.
        if gc_target_percent.is_none()
            && store.engine().get_collector() == Some(wasmtime::Collector::Generational)
        {
            let (_, _, old, capacity, _, _) = store.gc_heap_quick_stats();
            if capacity >= 32 << 20 && old >= 8 << 20 {
                store.set_gc_heap_target_utilization(super::MARK_COMPACT_TARGET_UTILIZATION_PERCENT)?;
            }
        }
        crate::placed_data::runtime_intact(&mut store, &runtime)
            .map_err(|e| wasmtime::format_err!("{e:#}"))?;
        Ok((store, runtime))
    }
}
