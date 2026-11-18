//! Measure empty Script or Browser runtime start with native Fetch groups enabled.
//! Pass `script` or `browser`; set FETCH_JS_HOOK for the legacy transport.
//! PROBE_PERF_CTL/ACK gate perf counters around guest start, after compilation,
//! linking and Store configuration. No author code touches the Fetch globals.
#[path = "../bench/tier0/counters.rs"]
mod counters;
#[path = "tier0/support.rs"]
mod support;
use ferroscript::{
    JavascriptOptions as Options,
    units::{self, Variant},
};
fn main() -> anyhow::Result<()> {
    ferroscript::target::on_compiler_thread("startup", |_| {
        let browser = match std::env::args().nth(1).as_deref() {
            Some("browser") => true,
            Some("script") => false,
            _ => anyhow::bail!("expected script or browser"),
        };
        let variant = if browser {
            Variant::Browser
        } else {
            Variant::Script
        };
        let options = Options {
            web_headers: Some(true),
            web_form_data: Some(true),
            web_blob: Some(true),
            web_fetch: Some(true),
            web_abort: Some(true),
            web_fetch_browser_rules: browser,
            host_fetch: std::env::var_os("FETCH_JS_HOOK").is_none(),
            ..Default::default()
        };
        let engine =
            wasmtime::Engine::new(&ferroscript::engine_profile(ferroscript::Profile::Browser))
                .map_err(support::error)?;
        let prep = units::runtime_preparation(variant, options)?;
        let module = prep.module(&engine)?;
        let mut linker = support::linker(&engine)?;
        let mut store = wasmtime::Store::new(&engine, support::Host::default());
        // No empty-page operation uses the external DOM or page I/O bridges.
        linker
            .define_unknown_imports_as_default_values(&mut store, &module)
            .map_err(support::error)?;
        store.set_epoch_deadline(1);
        ferroscript::configure_gc_heap(&mut store);
        let inst = linker
            .instantiate(&mut store, &module)
            .map_err(support::error)?;
        ferroscript::embedding::enable_dynamic(&mut store, inst, variant, options)?;
        let start = inst
            .get_typed_func::<(), ()>(&mut store, "func/fs_runtime_start")
            .map_err(support::error)?;
        let page = if browser {
            Some(
                inst.get_typed_func::<(), i32>(&mut store, "page_init")
                    .map_err(support::error)?,
            )
        } else {
            None
        };
        let mut counters = counters::Counters::open()?;
        let before = ferroscript::load_timings::resident().0;
        counters.set(true)?;
        start.call(&mut store, ()).map_err(support::error)?;
        if let Some(init) = page {
            init.call(&mut store, ()).map_err(support::error)?;
        }
        counters.set(false)?;
        let after = ferroscript::load_timings::resident().0;
        let occupied = store.gc_heap_allocated_bytes();
        for name in [
            "global/fs_web_fetch_classes",
            "global/fs_web_fetch_watch_map",
            "global/fs_web_fetch_keepalive",
        ] {
            if let Some(slot) = inst.get_global(&mut store, name) {
                anyhow::ensure!(
                    slot.get(&mut store).unwrap_anyref().is_none(),
                    "eager Fetch state: {name}"
                );
            }
        }
        println!(
            "anon_kib {before} {after} delta {} occupied {occupied} native_text {}",
            after as i64 - before as i64,
            module.text().len()
        );
        Ok(())
    })
}
