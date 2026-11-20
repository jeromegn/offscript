//! Linked page setup shared by the execution-tier and property probes.
use super::support::{Host, error, linker};
use anyhow::{Result, ensure};
use ferroscript::{
    embedding,
    units::{self, Variant},
};
use wasmtime::{AsContextMut, Engine, ExternType, Instance, Linker, Module, Store, Val};

pub fn runtime(engine: &Engine, variant: Variant) -> Result<(Module, Linker<Host>)> {
    runtime_with_options(engine,variant,Default::default())
}

pub fn runtime_with_options(engine:&Engine, variant:Variant, options:ferroscript::JavascriptOptions) -> Result<(Module,Linker<Host>)> {
    let runtime = units::runtime(variant, options)?;
    let module = units::runtime_module(
        engine,
        variant,
        options,
        &runtime.manifest.id,
        || Ok(runtime.wasm.clone()),
    )?;
    let mut linker = linker(engine)?;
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
        let name = import.name();
        let ExternType::Func(ty) = import.ty() else {
            anyhow::bail!("unexpected Browser import {name}")
        };
        let value = if name == "trusted_script_next" { -1 } else { 0 };
        linker
            .func_new(import.module(), name, ty, move |_, _, results| {
                if let Some(result) = results.first_mut() {
                    *result = Val::I32(value);
                }
                Ok(())
            })
            .map_err(error)?;
    }

    Ok((module, linker))
}

pub fn enter_child(store: &mut Store<Host>, runtime: Instance) -> Result<()> {
    enter_child_id(store, runtime, 7)
}

pub fn enter_child_id(store: &mut Store<Host>, runtime: Instance, id: embedding::RealmId) -> Result<()> {
    enter_scoped_child(store, runtime, id).map(drop)
}

pub fn enter_scoped_child(store: &mut impl AsContextMut<Data=Host>, runtime: Instance, id: embedding::RealmId) -> Result<Val> {
    let child = embedding::create_realm(&mut *store, runtime, id)?;
    let alloc = runtime
        .get_typed_func::<i32, i32>(&mut *store, "page_alloc")
        .map_err(error)?;
    let ptr = alloc.call(&mut *store, 6).map_err(error)?;
    runtime.get_memory(&mut *store, "memory").unwrap().write(
        &mut *store,
        ptr as usize,
        b"Object",
    )?;
    let mut key = [Val::null_any_ref()];
    runtime
        .get_func(&mut *store, "func/br_decode")
        .unwrap()
        .call(&mut *store, &[Val::I32(ptr), Val::I32(6)], &mut key)
        .map_err(error)?;
    let mut object = [Val::null_any_ref()];
    runtime
        .get_func(&mut *store, "func/get_property_value_str")
        .unwrap()
        .call(&mut *store, &[Val::AnyRef(child), key[0]], &mut object)
        .map_err(error)?;
    runtime
        .get_func(&mut *store, "func/fs_realm_enter_probe")
        .unwrap()
        .call(&mut *store, &object, &mut key)
        .map_err(error)?;
    ensure!(embedding::current_realm_id(&mut *store, runtime)? == id);
    Ok(key[0])
}
