//! Profile a shim and page installed as independently linked Browser scripts.
#[path = "tier0/support.rs"]
mod support;

use anyhow::{Result, ensure};
use ferroscript::{
    embedding,
    lazy::LazyOptions,
    script_sources,
    units::{self, Variant},
};
use support::{Host, error, linker};
use wasmtime::{Engine, ExternType, Store, Val};

fn main() -> Result<()> {
    ferroscript::target::on_compiler_thread("tier0-profile-browser", |_| run())
}

fn run() -> Result<()> {
    let options = Default::default();
    let variant = Variant::Browser;
    ferroscript::set_wat_text(false);
    let engine = Engine::new(&ferroscript::runtime_config()).map_err(error)?;
    let runtime = units::runtime(variant, options)?;
    let module = units::runtime_module(&engine, variant, options, &runtime.manifest.id, || {
        Ok(runtime.wasm.clone())
    })?;
    let mut linker = linker(&engine)?;
    linker
        .alias(
            "wasi_snapshot_preview1",
            "fd_write",
            "bowser_console_v1",
            "fd_write",
        )
        .map_err(error)?;
    for import in module.imports() {
        if !matches!(import.module(), "bowser_document_v1" | "bowser_page_io_v1") {
            continue;
        }
        let ExternType::Func(ty) = import.ty() else {
            anyhow::bail!("unexpected Browser import {}", import.name());
        };
        let value = if import.name() == "trusted_script_next" {
            -1
        } else {
            0
        };
        linker
            .func_new(import.module(), import.name(), ty, move |_, _, results| {
                if let Some(result) = results.first_mut() {
                    *result = Val::I32(value);
                }
                Ok(())
            })
            .map_err(error)?;
    }
    let mut store = Store::new(&engine, Host::default());
    ferroscript::configure_gc_heap(&mut store);
    let instance = linker.instantiate(&mut store, &module).map_err(error)?;
    embedding::enable_dynamic(&mut store, instance, variant, options)?;
    instance
        .get_typed_func::<(), ()>(&mut store, "func/fs_runtime_start")
        .map_err(error)?
        .call(&mut store, ())
        .map_err(error)?;
    let status = instance
        .get_typed_func::<(), i32>(&mut store, "page_init")
        .map_err(error)?
        .call(&mut store, ())
        .map_err(error)?;
    ensure!(status == 0, "page initialization failed");
    let lazy = LazyOptions {
        tier_threshold: Some(u32::MAX),
        ..Default::default()
    };
    for (index, (url, source)) in [
        (
            "https://embedder.example/shim.js",
            include_str!("tier0/profile-shim.js"),
        ),
        (
            "https://page.example/main.js",
            include_str!("tier0/profile-page.js"),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        script_sources::register_named(source, url);
        let snapshot = embedding::LazyScriptSnapshot::independent(
            variant,
            options,
            source.into(),
            index,
            lazy.clone(),
        );
        let unit = embedding::compile_lazy_script_snapshot(&snapshot)?;
        let module = units::quick_module(&engine, &unit.unit.wasm)?;
        let entry = embedding::link_lazy_script_unit(&mut store, &unit, &module)?;
        entry
            .call(&mut store, &[], &mut [Val::null_any_ref()])
            .map_err(error)?;
    }
    Ok(())
}
