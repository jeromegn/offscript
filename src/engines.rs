//! Engines loaded on first use (docs/lazy-engines.md).
//!
//! A runtime built for units does not link its engines (`regex_engine`).
//! [`defer`] turns each engine stub into an indirect call through one table
//! whose slots start as trampolines; the first call asks the host to load the
//! engine with `ferroscript:engines` `load`, which [`link_host`] provides: it
//! instantiates the engine's cached module into the caller's store, on the
//! runtime's placeholder memory, and stores the engine's entry points in
//! their slots.
use anyhow::{Context, Result, ensure};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, Weak};
use tarnik_ast::{Global, Signature, StaticFunctionTable, WasmType as T, WatFunction, WatInstruction as W, WatModule};

use crate::regex_engine::{ENGINES, Spec};

/// The runtime's table of engine entry points, and its export.
const TABLE: &str = "$fs_engines";
pub(crate) const TABLE_EXPORT: &str = "fs-engine:table";
const LOAD: &str = "$fs_engine_load";
const LOAD_MODULE: &str = "ferroscript:engines";
const LOAD_NAME: &str = "load";

/// The export under which a runtime offers an engine's placeholder memory.
pub(crate) fn memory_export(spec: &Spec) -> String {
    format!("fs-engine:{}:memory", spec.key())
}

/// The export of the immutable global that holds an entry point's slot.
pub(crate) fn slot_export(spec: &Spec, entry: &str) -> String {
    format!("fs-engine-slot:{}:{entry}", spec.key())
}

fn type_key(ty: &T) -> String {
    ty.to_string().chars().filter(|c| c.is_ascii_alphanumeric()).collect()
}

/// Defer every engine of a runtime unit to its first use. Runs after the
/// passes and the manifest (units never refer to what this adds), before
/// printing.
pub(crate) fn defer(module: &mut WatModule) -> Result<()> {
    let mut trampolines = Vec::new();
    let mut signatures = BTreeMap::new();
    for (engine, spec) in ENGINES.iter().enumerate() {
        let stubs: Vec<(String, tarnik_ast::Name)> = module
            .exports
            .iter()
            .filter(|(name, kind, _)| kind == "func" && name.starts_with(spec.function_prefix))
            .map(|(name, _, internal)| (name[spec.function_prefix.len()..].to_owned(), internal.clone()))
            .collect();
        if stubs.is_empty() {
            continue;
        }
        module
            .exports
            .retain(|(name, _, _)| !(name.starts_with(spec.function_prefix) || name == spec.memory_export));
        module.add_export(memory_export(spec), "memory", format!("${}", spec.memory_name));
        // Throw a TypeError naming the feature, built from code units so
        // that the runtime's data stays as the manifest recorded it.
        let unavailable = format!("fs_engine_unavailable_{engine}");
        let message = format!("{} is not available in this host", spec.feature);
        ensure!(message.is_ascii(), "engine feature names are ASCII");
        let mut thrower = WatFunction::new(&unavailable);
        let mut text = String::new();
        for byte in message.bytes() {
            text.push_str(&format!("i32.const {byte}\n"));
        }
        text.push_str(&format!("array.new_fixed $StringBytes {}\n", message.len()));
        thrower.add_instructions(vec![
            W::Identifier(text),
            W::call("$create_string_from_array"),
            W::call("$fs_regex_type_error"),
        ]);
        module.add_function(thrower);
        for (entry, internal) in stubs {
            let slot = trampolines.len();
            let function = module
                .get_function(&internal)
                .with_context(|| format!("missing {} engine stub {internal}", spec.key()))?;
            let params = function.params.clone();
            let results = function.results.clone();
            ensure!(results.len() <= 1, "engine stub {internal} has several results");
            // A standalone function type is canonically the engine's own.
            let key = params
                .iter()
                .map(|(_, ty)| type_key(ty))
                .chain(std::iter::once("to".into()))
                .chain(results.iter().map(type_key))
                .collect::<Vec<_>>()
                .join("_");
            let signature = signatures
                .entry(key.clone())
                .or_insert_with(|| {
                    let name = format!("$fs_engine_signature_{key}");
                    module.add_type(
                        name.clone(),
                        T::Func {
                            name: None,
                            signature: Box::new(Signature {
                                params: params.iter().map(|(_, ty)| (None, ty.clone())).collect(),
                                result: results.first().cloned(),
                            }),
                        },
                    );
                    name
                })
                .clone();
            let mut forward: Vec<W> = params
                .iter()
                .map(|(name, _)| W::local_get(name.clone().unwrap_or_default()))
                .collect();
            forward.push(W::i32_const(i32::try_from(slot)?));
            forward.push(W::CallIndirect {
                table: TABLE.into(),
                signature: signature.clone().into(),
            });
            *module.get_function_mut(&internal).unwrap().body.borrow_mut() = forward.clone();

            // The slot's first value: load the engine, then call through
            // the slot again, which now holds the engine's entry point.
            let name = format!("fs_engine_trampoline_{slot}");
            let mut trampoline = WatFunction::new(&name);
            for (param, ty) in &params {
                trampoline.add_param(param.clone().unwrap_or_default(), ty);
            }
            for ty in &results {
                trampoline.add_result(ty.clone());
            }
            trampoline.add_instructions(vec![
                W::i32_const(i32::try_from(engine)?),
                W::call(LOAD),
                W::I32Eqz,
                W::r#if(vec![W::call(format!("${unavailable}"))], None),
            ]);
            trampoline.add_instructions(forward);
            module.add_function(trampoline);
            trampolines.push(format!("${name}").into());

            let global = format!("$fs_engine_slot_{slot}");
            module.globals.insert(
                global.clone().into(),
                Global {
                    name: global.clone().into(),
                    ty: T::I32,
                    init: vec![W::I32Const(i32::try_from(slot)?)],
                    mutable: false,
                },
            );
            module.add_export(slot_export(spec, &entry), "global", global);
        }
    }
    if trampolines.is_empty() {
        return Ok(());
    }
    module.function_tables.insert(
        TABLE.into(),
        StaticFunctionTable {
            signature: "func".into(),
            functions: trampolines,
        },
    );
    module.add_export(TABLE_EXPORT, "table", TABLE);
    module.add_import(
        LOAD_MODULE,
        LOAD_NAME,
        T::Func {
            name: Some(LOAD.into()),
            signature: Box::new(Signature {
                params: vec![(None, T::I32)],
                result: Some(T::I32),
            }),
        },
    );
    Ok(())
}

/// Live stores own their loaded modules. The process cache only shares them
/// between overlapping stores, without keeping idle engine code/type roots.
pub(crate) type StoreModules = [Option<Arc<wasmtime::Module>>; ENGINES.len()];
static MODULES: Mutex<Vec<(usize, Weak<wasmtime::Module>)>> = Mutex::new(Vec::new());
const CACHED_MODULES: usize = 4 * ENGINES.len();

fn module(engine: &wasmtime::Engine, index: usize) -> Result<Arc<wasmtime::Module>> {
    let mut modules = MODULES.lock().unwrap();
    modules.retain(|(_, module)| module.strong_count() != 0);
    for (known_index, known) in modules.iter() {
        if *known_index == index {
            if let Some(module) = known.upgrade() {
                if wasmtime::Engine::same(module.engine(), engine) {
                    return Ok(module);
                }
            }
        }
    }
    let module = Arc::new(compile(engine, ENGINES[index])?);
    if modules.len() == CACHED_MODULES {
        modules.remove(0);
    }
    modules.push((index, Arc::downgrade(&module)));
    Ok(module)
}

fn wasm(error: wasmtime::Error) -> anyhow::Error {
    anyhow::anyhow!("{error:#}")
}

/// An engine's module, compiled on a cache miss and kept with the runtime's native code
/// in the private cache (`units::cached_engine_module`): mapped rather than
/// read, under a name that binds this build, the engine's Wasm (SHA-256) and
/// Wasmtime's compatibility hash, and retired with the build's runtime.
fn compile(engine: &wasmtime::Engine, spec: &Spec) -> Result<wasmtime::Module> {
    crate::units::cached_engine_module(engine, spec)
}

/// Instantiate engine `index` into the calling runtime's store and fill its
/// slots. Only the runtime's trampolines call this, so the caller is the
/// runtime instance.
fn load<T: crate::embedding::Host>(caller: &mut wasmtime::Caller<'_, T>, index: i32) -> Result<i32> {
    let Some(spec) = usize::try_from(index).ok().and_then(|index| ENGINES.get(index)) else {
        return Ok(0);
    };
    let started = std::time::Instant::now();
    let module = module(caller.engine(), index as usize)?;
    let compiled = started.elapsed();
    let export = |caller: &mut wasmtime::Caller<'_, T>, name: &str| {
        caller.get_export(name).with_context(|| format!("the runtime lacks {name}"))
    };
    let memory = export(caller, &memory_export(spec))?
        .into_memory()
        .context("engine memory export is not a memory")?;
    let table = export(caller, TABLE_EXPORT)?
        .into_table()
        .context("engine table export is not a table")?;
    // The engine's memory is the runtime's placeholder, grown to the
    // engine's minimum; its other imports are the host functions it needs.
    let mut linker = wasmtime::Linker::new(caller.engine());
    match spec.key() {
        "Temporal" => crate::temporal::link_host(&mut linker).map_err(wasm)?,
        "Intl" => crate::intl::link_host(&mut linker).map_err(wasm)?,
        _ => {}
    }
    for import in module.imports() {
        if let wasmtime::ExternType::Memory(ty) = import.ty() {
            let current = memory.size(&*caller);
            if current < ty.minimum() {
                memory.grow(&mut *caller, ty.minimum() - current).map_err(wasm)?;
            }
            linker
                .define(&mut *caller, import.module(), import.name(), memory)
                .map_err(wasm)?;
        }
    }
    let instance = linker.instantiate(&mut *caller, &module).map_err(wasm)?;
    let entries: Vec<(String, wasmtime::Func)> = instance
        .exports(&mut *caller)
        .filter_map(|export| {
            let name = export.name().to_owned();
            export.into_func().map(|func| (name, func))
        })
        .collect();
    for (name, func) in entries {
        let Some(slot) = caller.get_export(&slot_export(spec, &name)) else {
            continue;
        };
        let slot = slot
            .into_global()
            .context("engine slot export is not a global")?
            .get(&mut *caller)
            .i32()
            .context("engine slot is not an i32")?;
        table.set(&mut *caller, u64::try_from(slot)?, wasmtime::Ref::Func(Some(func))).map_err(wasm)?;
    }
    let loaded = caller.data_mut().ferroscript_mut().engine_modules.get_or_insert_with(Box::default);
    loaded[index as usize] = Some(module);
    if std::env::var_os("FERROSCRIPT_ENGINES_DEBUG").is_some() {
        eprintln!(
            "ferroscript: loaded the {} engine: module {compiled:?}, instantiation {:?}",
            spec.key(),
            started.elapsed() - compiled
        );
    }
    Ok(1)
}

/// Provide `ferroscript:engines` `load` to every runtime.
pub(crate) fn link_host<T: crate::embedding::Host>(linker: &mut wasmtime::Linker<T>) -> wasmtime::Result<()> {
    linker.func_wrap(
        LOAD_MODULE,
        LOAD_NAME,
        |mut caller: wasmtime::Caller<'_, T>, index: i32| -> wasmtime::Result<i32> {
            load(&mut caller, index).map_err(|error| wasmtime::Error::msg(format!("{error:#}")))
        },
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::units::{Runtime, Variant, instantiate, runtime_module};

    #[test]
    fn embedded_engine_hashes_match_content() {
        use sha2::{Digest, Sha256};
        for spec in crate::regex_engine::ENGINES {
            assert_eq!(spec.module_hash(), format!("{:x}", Sha256::digest(spec.module())),
                "{} cache identity must match its embedded bytes", spec.key());
        }
    }

    #[test]
    fn modules_shared_only_while_stores_are_live() {
        let engine = crate::host::engine(false).unwrap();
        let first = super::module(&engine, 0).unwrap();
        let weak = std::sync::Arc::downgrade(&first);
        let mut a = wasmtime::Store::new(&engine, crate::embedding::State::default());
        let mut b = wasmtime::Store::new(&engine, crate::embedding::State::default());
        assert!(a.data().engine_modules.is_none());
        a.data_mut().engine_modules = Some(Box::new(Default::default()));
        a.data_mut().engine_modules.as_mut().unwrap()[0] = Some(first);
        let second = super::module(&engine, 0).unwrap();
        assert!(std::sync::Arc::ptr_eq(
            a.data().engine_modules.as_ref().unwrap()[0].as_ref().unwrap(), &second,
        ));
        b.data_mut().engine_modules = Some(Box::new(Default::default()));
        b.data_mut().engine_modules.as_mut().unwrap()[0] = Some(second);
        drop(a);
        assert!(weak.upgrade().is_some(), "another store still owns the module");
        drop(b);
        assert!(weak.upgrade().is_none(), "the process cache must not root idle code");
        let reloaded = super::module(&engine, 0).unwrap();
        assert!(wasmtime::Engine::same(reloaded.engine(), &engine));
        let other_engine = crate::host::engine(false).unwrap();
        let other = super::module(&other_engine, 0).unwrap();
        assert!(!std::sync::Arc::ptr_eq(&reloaded, &other), "type registries stay isolated");
    }

    /// Run `source` as a unit against a runtime built for units; `available`
    /// false gives the host a `load` that has no engines.
    fn run(source: &'static str, available: bool) -> String {
        let options = crate::JavascriptOptions::default();
        let (wasm, id, unit) = std::thread::Builder::new()
            .stack_size(16 * 1024 * 1024)
            .spawn(move || {
                let runtime = Runtime::build(Variant::Script, options).unwrap();
                let unit = runtime.compile(&[source, "__fsDrain();"], |_, _| {}).unwrap().wasm;
                (runtime.wasm.clone(), runtime.manifest.id.clone(), unit)
            })
            .unwrap()
            .join()
            .unwrap();
        // The runtime imports the loader and offers each engine a memory.
        let engine = crate::host::engine(false).unwrap();
        let runtime = runtime_module(&engine, Variant::Script, options, &id, || Ok(wasm)).unwrap();
        assert!(
            runtime.imports().any(|import| import.module() == super::LOAD_MODULE && import.name() == super::LOAD_NAME),
            "the runtime imports the engine loader"
        );
        for spec in crate::regex_engine::ENGINES {
            assert!(runtime.exports().any(|export| export.name() == super::memory_export(spec)));
        }
        let module = wasmtime::Module::new(&engine, &unit).unwrap();
        let mut linker = crate::host::linker(&engine).unwrap();
        if !available {
            linker.allow_shadowing(true);
            linker
                .func_wrap(super::LOAD_MODULE, super::LOAD_NAME, |_: i32| -> i32 { 0 })
                .unwrap();
        }
        let mut store = wasmtime::Store::new(&engine, crate::host::Host::default());
        let (_, instance) = instantiate(&mut store, &linker, &runtime, &module).unwrap();
        let run = instance.get_typed_func::<(), i32>(&mut store, "wasi:cli/run@0.2.1#run").unwrap();
        let code = run.call(&mut store, ());
        let stdout = String::from_utf8(store.data().stdout.clone()).unwrap();
        assert!(code.is_ok_and(|code| code == 0), "unit failed: {stdout}");
        assert_eq!(store.data().embedded.engine_modules.is_some(), available);
        stdout
    }

    #[test]
    fn engines_load_on_first_use() {
        assert_eq!(
            run(
                "console.log('before'); console.log(/a(b)/.exec('xab')[1], 'x1y2'.replace(/\\d/g, '#'), '\\u00e9'.normalize('NFD').length, 'e\\u0301'.localeCompare('\\u00e9'));",
                true,
            ),
            "before\nb x#y# 2 0\n"
        );
    }

    #[test]
    fn all_engine_modules_load_into_the_store() {
        assert_eq!(run(
            "console.log(/a/.test('a'), 'e\\u0301'.normalize('NFC'), new Intl.NumberFormat('en', {useGrouping:false}).format(1234), Temporal.Instant.fromEpochMilliseconds(0).epochMilliseconds);",
            true,
        ), "true é 1234 0\n");
    }

    #[test]
    fn a_host_without_engines_reports_them_unavailable() {
        assert_eq!(
            run(
                "console.log('runs'); try { /a/.test('a'); } catch (e) { console.log(e instanceof TypeError, e.message); } try { '\\u00e9'.normalize('NFD'); } catch (e) { console.log(e.message); }",
                false,
            ),
            "runs\ntrue RegExp is not available in this host\nString.prototype.normalize is not available in this host\n"
        );
    }
}
