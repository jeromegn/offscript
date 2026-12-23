//! Fixed runtime and eager script compiler for published sandboxes.
//!
//! Build the runtime from this binary's own sources. A regular Script cache
//! entry with the same JavaScript options could require host-loaded engines.

use super::{
    BUILDING, Lookups, Manifest, Runtime, RuntimeBaseline, Variant, baseline, compile_oxc_unit,
    on_compiler_thread, standalone,
};
use crate::JavascriptOptions;
use anyhow::Result;
use sha2::{Digest, Sha256};
use std::sync::{Arc, OnceLock};
use wasmtime::{Engine, Module};

/// Keep the same builtins as the restricted interpreter. In particular the
/// script cannot create another Wasm engine or acquire a Web API that does I/O.
pub(crate) fn options() -> JavascriptOptions {
    JavascriptOptions {
        web_fetch: Some(false),
        web_crypto: false,
        web_compression: Some(false),
        web_assembly: Some(false),
        web_blob: Some(false),
        web_form_data: Some(false),
        web_headers: Some(false),
        web_url_pattern: false,
        web_streams: false,
        web_url: false,
        web_messaging: Some(false),
        web_performance: Some(false),
        web_timers: Some(false),
        ..Default::default()
    }
}

/// One process-wide image, independent of the applications being served.
/// The portable compiler view is only materialized on a publishing host.
struct Image {
    wasm: Vec<u8>,
    names: Arc<[u8]>,
    abi: [u8; 32],
    manifest: Arc<Manifest>,
    lookups: Arc<Lookups>,
    baseline: Arc<OnceLock<std::result::Result<RuntimeBaseline, String>>>,
}

impl Image {
    fn build() -> Result<Self> {
        let _building = BUILDING.lock().unwrap_or_else(|e| e.into_inner());
        let mut state = crate::backend::RuntimeState {
            link_portable_engines: true,
            ..Default::default()
        };
        let options = options();
        // Retain the full unit ABI. The same runtime must satisfy native
        // script imports and the interpreter's dynamic evaluation records.
        let runtime = Runtime::from_baseline_with_state(
            baseline(Variant::Script, options)?,
            Variant::Script,
            options,
            &mut state,
        )?;
        let names = standalone::encode_names(runtime.manifest.data_end, state.names)?;
        let abi = Sha256::new()
            .chain_update(b"offscript-published-script-v1\0")
            .chain_update(&runtime.wasm)
            .finalize()
            .into();
        Ok(Self {
            wasm: runtime.wasm,
            names: names.into(),
            abi,
            manifest: runtime.manifest,
            lookups: runtime.lookups,
            baseline: runtime.shared_baseline,
        })
    }

    fn compiler(&self) -> Runtime {
        Runtime {
            variant: Variant::Script,
            options: options(),
            wasm: Vec::new(),
            manifest: self.manifest.clone(),
            fingerprint: self.manifest.fingerprint.clone(),
            lookups: self.lookups.clone(),
            shared_baseline: self.baseline.clone(),
            baseline: Default::default(),
            baseline_globals: Default::default(),
            release_after_native_view: Default::default(),
        }
    }
}

pub(crate) struct Published {
    pub(crate) module: Module,
    pub(crate) names: Arc<[u8]>,
    pub(crate) abi: [u8; 32],
    image: &'static Image,
}

impl Published {
    pub(crate) fn build(engine: &Engine) -> Result<Self> {
        static IMAGE: OnceLock<std::result::Result<Image, String>> = OnceLock::new();
        on_compiler_thread(|| {
            let image = IMAGE
                .get_or_init(|| Image::build().map_err(|e| format!("{e:#}")))
                .as_ref()
                .map_err(|e| anyhow::anyhow!("{e}"))?;
            Ok(Self {
                module: Module::from_binary(engine, &image.wasm)
                    .map_err(|e| anyhow::anyhow!("{e:#}"))?,
                names: image.names.clone(),
                abi: image.abi,
                image,
            })
        })
    }

    pub(crate) fn compile(
        &self,
        engine: &Engine,
        source: &str,
        bridge: &str,
        hints: &crate::TypeHints,
    ) -> Result<Module> {
        on_compiler_thread(|| {
            // Reuse the fixed image's local IR handles on the bounded idle
            // compiler pool. Never place this view in the CLI runtime cache.
            thread_local! {
                static VIEW: std::cell::OnceCell<Runtime> = const { std::cell::OnceCell::new() };
            }
            let (artifact, held) = VIEW.with(|view| {
                let runtime = view.get_or_init(|| self.image.compiler());
                crate::script_sources::transient(|| {
                    // A separate script preserves directives and type-hint offsets.
                    // Bypass the CLI's probing and lazy compilation policies.
                    compile_oxc_unit(
                        runtime,
                        &[source, bridge],
                        &mut |_, _| {},
                        false,
                        None,
                        None,
                        Some(hints),
                    )
                })
            });
            // Lowering registers only scripts with source descriptors. The
            // restricted host supplies its own source during execution.
            drop(crate::script_sources::ProgramSources(held));
            Module::from_binary(engine, &artifact?.wasm).map_err(|e| anyhow::anyhow!("{e:#}"))
        })
    }
}
