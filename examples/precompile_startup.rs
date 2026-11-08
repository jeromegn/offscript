//! Focused first-launch probe: PROFILE [warm|cold|precompile|ready].
//! `warm` opens the realm 500ms after starting background precompile.
#[path = "tier0/support.rs"]
mod support;
use anyhow::{Context, Result, ensure};
use ferroscript::{
    Profile, RuntimeTarget, runtime,
    units::{self, Variant},
};
use std::time::{Duration, Instant};
use wasmtime::Engine;

fn main() -> Result<()> {
    let profile = if std::env::args().nth(1).as_deref() == Some("bowser") {
        Profile::Browser
    } else {
        Profile::Cli
    };
    let mode = std::env::args().nth(2).unwrap_or_else(|| "cold".into());
    ferroscript::set_wat_text(false);
    let engine =
        Engine::new(&ferroscript::engine_profile(profile)).map_err(|e| anyhow::anyhow!("{e:#}"))?;
    let targets = [RuntimeTarget::default()];
    let launched = Instant::now();
    if mode == "ready" {
        assert!(runtime::is_precompiled(&engine, &targets));
        let begin = Instant::now();
        let report = runtime::precompile(&engine, &targets)?;
        println!(
            "{}",
            serde_json::json!({"ready_us":begin.elapsed().as_micros(),"compiled":report.compiled.len(),"skipped":report.skipped.len()})
        );
        return Ok(());
    }
    std::thread::scope(|scope| -> Result<()> {
        let warm = matches!(mode.as_str(), "warm" | "precompile").then(|| scope.spawn(|| -> Result<()> {
            let report = runtime::precompile(&engine, &targets)?;
            println!("{}", serde_json::json!({"precompile_ms":launched.elapsed().as_secs_f64()*1000.,"compiled":report.compiled.len(),"restored":report.restored.len(),"skipped":report.skipped.len()}));
            Ok(())
        }));
        if mode != "precompile" {
            if matches!(mode.as_str(), "warm" | "cold") {
                std::thread::sleep(Duration::from_millis(500));
            }
            let opened = Instant::now();
            let source = match std::env::var_os("STARTUP_SOURCE") {
                Some(path) => std::fs::read_to_string(path)?,
                None => "/a/.test('a'); new Intl.NumberFormat('en').format(1); Temporal.Now.instant(); 'é'.normalize();".to_owned(),
            };
            // Include runtime mapping, entries and realm execution. The default
            // small source exercises all optional engines; STARTUP_SOURCE can
            // select a real page with its host shim.
            ferroscript::target::on_compiler_thread("startup-page", |_| -> Result<()> {
                let prepared = units::runtime_preparation(Variant::Script, Default::default())?;
                let module = prepared.module(&engine)?;
                let full = !engine.ferroscript_has_quick_compiler();
                prepared.prepare_tier0_entry(&engine, full)?;
                let artifact = prepared.compile_lazy_program(&[&source, "__fsDrain();"], &ferroscript::lazy::LazyOptions { tier_threshold: Some(1000), batch_bytes: 1, ..Default::default() })?;
                let entry = units::script_module(&engine, &artifact.wasm, full)?;
                let mut store = wasmtime::Store::new(&engine, support::Host::default());
                store.set_epoch_deadline(1);
                ferroscript::configure_gc_heap(&mut store);
                let (instance, unit) = units::instantiate(&mut store, &support::linker(&engine)?, &module, &entry).map_err(support::error)?;
                ferroscript::embedding::enable_dynamic(&mut store, instance, Variant::Script, Default::default())?;
                ensure!(unit.get_typed_func::<(), i32>(&mut store, "wasi:cli/run@0.2.1#run").map_err(support::error)?.call(&mut store, ()).map_err(support::error)? == 0, "realm execution failed");
                drop(module);
                Ok(())
            })?;
            println!("{}", serde_json::json!({"page_ms":opened.elapsed().as_secs_f64()*1000.,"launch_ms":launched.elapsed().as_secs_f64()*1000.}));
        }
        if let Some(warm) = warm { warm.join().map_err(|_| anyhow::anyhow!("warm-up panic"))??; }
        Ok(())
    }).context("startup probe")
}
