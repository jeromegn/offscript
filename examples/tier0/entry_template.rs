//! Functional entry-template experiment. Existing linking prepares/relocates
//! data outside the template measurements; this is not a shipping loader.
use anyhow::{Context, Result, ensure};
use ferroscript::{timings, units};
use super::support::{Host, error};
use wasmtime::{Engine, Instance, Module, Store};

pub fn record(wasm: &[u8]) -> Result<u32> {
    use wasmparser::{Operator, Payload, TypeRef};
    let mut globals = Vec::new();
    let mut recipe = None;
    let mut functions = 0;
    let mut definitions = 0;
    let mut record = None;
    for payload in wasmparser::Parser::new(0).parse_all(wasm) {
        match payload? {
            Payload::ImportSection(imports) => for import in imports.into_imports() {
                let import = import?;
                match import.ty {
                    TypeRef::Func(_) | TypeRef::FuncExact(_) => {
                        if import.name == "func/fs_tier0_recipe" { recipe = Some(functions); }
                        functions += 1;
                    }
                    TypeRef::Global(_) => globals.push(import.name.to_owned()),
                    _ => {}
                }
            },
            Payload::CodeSectionEntry(body) => {
                definitions += 1;
                let mut previous = None;
                let mut code = body.get_operators_reader()?;
                while !code.eof() {
                    let op = code.read()?;
                    if matches!(op, Operator::Call { function_index } if Some(function_index) == recipe) {
                        let pointer = match previous {
                            Some(Operator::GlobalGet { global_index }) => globals.get(global_index as usize)
                                .and_then(|name| name.strip_prefix("fs_unit_data_")).and_then(|name| name.parse().ok()),
                            Some(Operator::I32Const { value }) => Some(value as u32),
                            _ => None,
                        }.context("template root record operand")?;
                        ensure!(record.replace(pointer).is_none(), "multiple setup entries");
                    }
                    previous = Some(op);
                }
            }
            _ => {}
        }
    }
    ensure!(definitions == 3, "template requires init/link/run only, found {definitions} native functions");
    record.context("no data setup entry")
}

pub fn wasm(runtime: &units::Runtime, module: &Module) -> Result<Vec<u8>> {
    let namespace = module.imports().find(|i| i.name() == "func/fs_tier0_recipe").context("recipe import")?.module().to_owned();
    let mut text = String::from("(module ");
    for (_, ty) in &runtime.manifest.types { text.push_str(ty); }
    let recipe = runtime.manifest.functions.get("$fs_tier0_recipe").context("recipe interface")?;
    text.push_str(&format!("(import {namespace:?} \"func/fs_tier0_recipe\" {})", recipe.import));
    for name in ["global_scope", "global_this", "fs_empty_js_args", "global_strict_mode"] {
        let global = runtime.manifest.globals.get(&format!("${name}")).context("template global")?;
        text.push_str(&format!("(import {namespace:?} \"global/{name}\" {})", global.import));
    }
    text.push_str("(import \"ferroscript:unit\" \"fs_unit_record\" (global $record i32))
      (func (export \"ferroscript.dynamic.link\"))
      (func (export \"ferroscript.dynamic\") (result anyref) (local $strict i32) (local $result anyref)
        global.get $global_strict_mode local.set $strict
        global.get $global_scope ref.cast (ref $Scope) global.get $global_this
        global.get $fs_empty_js_args ref.null any global.get $record call $fs_tier0_recipe local.set $result
        local.get $strict global.set $global_strict_mode local.get $result))");
    Ok(wat::parse_str(text)?)
}

pub fn run(engine: &Engine, runtime: &units::Runtime, original: &Module,
    store: &mut Store<Host>, instance: Instance, physical: u32, quick: bool) -> Result<serde_json::Value> {
    let bytes = wasm(runtime, original)?;
    let template = timings::time("template native", || if quick { units::quick_module(engine, &bytes) } else { Module::new(engine, &bytes).map_err(error) })?;
    let reused = timings::time("template reuse", || template.clone());
    let entry = timings::time("template instance", || -> Result<_> {
        let mut imports = Vec::new();
        for import in reused.imports() {
            imports.push(if import.module() == "ferroscript:unit" {
                wasmtime::Global::new(&mut *store, wasmtime::GlobalType::new(wasmtime::ValType::I32, wasmtime::Mutability::Const), wasmtime::Val::I32(physical as i32)).map_err(error)?.into()
            } else { instance.get_export(&mut *store, import.name()).context("template runtime export")? });
        }
        let instance = Instance::new(&mut *store, &reused, &imports).map_err(error)?;
        instance.get_typed_func::<(), Option<wasmtime::Rooted<wasmtime::AnyRef>>>(&mut *store, "ferroscript.dynamic").map_err(error)
    })?;
    timings::time("template execute", || entry.call(&mut *store, ()).map_err(error))?;
    use sha2::Digest;
    Ok(serde_json::json!({"wasm_bytes":bytes.len(), "sha256":format!("{:x}", sha2::Sha256::digest(&bytes)),
        "native_text_bytes":reused.text().len(), "output":String::from_utf8_lossy(&store.data().output),
        "shipping_loader":false, "limitation":"data/name/namespace linking uses the original module outside the template window; success-only entry experiment"}))
}
