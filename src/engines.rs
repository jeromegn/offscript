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
use std::sync::Mutex;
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

/// Share reloadable optional modules between active stores. Once the last store
/// releases one, a later realm maps its verified native disk artifact again.
/// Cacheless modules retain the old bounded strong reuse policy. Bookkeeping is
/// bounded to four engines; expired engine slots are removed on the next lookup.
static MODULES: Mutex<Vec<(wasmtime::EngineWeak, Vec<Option<CachedModule>>)>> = Mutex::new(Vec::new());
const CACHED_ENGINES: usize = 4;

#[derive(Clone)]
enum CachedModule {
    Reloadable(wasmtime::ModuleWeak),
    // Preserve reuse when the disk cache is absent or could not publish code.
    Compiled(wasmtime::Module),
}
impl CachedModule {
    fn new(module: &wasmtime::Module, reloadable: bool) -> Self {
        if reloadable { Self::Reloadable(module.weak()) } else { Self::Compiled(module.clone()) }
    }
    fn get(&self) -> Option<wasmtime::Module> {
        match self {
            Self::Reloadable(weak) => weak.upgrade(),
            Self::Compiled(module) => Some(module.clone()),
        }
    }
}

fn module(engine: &wasmtime::Engine, index: usize) -> Result<wasmtime::Module> {
    let mut modules = MODULES.lock().unwrap();
    modules.retain(|(known, _)| known.upgrade().is_some());
    let position = match modules.iter().position(|(known, _)| {
        known.upgrade().is_some_and(|known| wasmtime::Engine::same(&known, engine))
    }) {
        Some(position) => position,
        None => {
            if modules.len() == CACHED_ENGINES {
                modules.remove(0);
            }
            modules.push((engine.weak(), vec![None; ENGINES.len()]));
            modules.len() - 1
        }
    };
    if let Some(module) = modules[position].1[index].as_ref().and_then(CachedModule::get) {
        return Ok(module);
    }
    let (module, reloadable) = compile(engine, ENGINES[index])?;
    modules[position].1[index] = Some(CachedModule::new(&module, reloadable));
    Ok(module)
}

fn wasm(error: wasmtime::Error) -> anyhow::Error {
    anyhow::anyhow!("{error:#}")
}

/// An engine's module, compiled once and kept with the runtime's native code
/// in the private cache (`units::cached_engine_module`): mapped rather than
/// read, under a name that binds this build, the engine's Wasm (SHA-256) and
/// Wasmtime's compatibility hash, and retired with the build's runtime.
fn compile(engine: &wasmtime::Engine, spec: &Spec) -> Result<(wasmtime::Module, bool)> {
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
    fn optional_modules_follow_the_last_store_lifetime() {
        let mut config = crate::runtime_config();
        config.compiler_inlining(wasmtime::Inlining::No);
        let engine = wasmtime::Engine::new(&config).unwrap();
        let engine_weak = engine.weak();
        let first = wasmtime::Module::new(&engine, b"(module (memory (import \"env\" \"memory\") 1) (func (export \"answer\") (result i32) i32.const 42))").unwrap();
        let cached = super::CachedModule::new(&first, true);
        let weak = first.weak();
        let second = cached.get().unwrap();
        assert_eq!(first.text().as_ptr(), second.text().as_ptr(), "active modules share code");
        let start = |module: &wasmtime::Module| {
            let mut store = wasmtime::Store::new(&engine, ());
            let imports: Vec<_> = module.imports().map(|import| {
                let wasmtime::ExternType::Memory(ty) = import.ty() else {
                    panic!("fixture imports only its placeholder memory");
                };
                wasmtime::Extern::Memory(wasmtime::Memory::new(&mut store, ty).unwrap())
            }).collect();
            let instance = wasmtime::Instance::new(&mut store, module, &imports).unwrap();
            let answer = instance.get_typed_func::<(), i32>(&mut store, "answer").unwrap();
            assert_eq!(answer.call(&mut store, ()).unwrap(), 42);
            (store, answer)
        };
        let (one, _) = start(&first);
        let (mut two, answer) = start(&second);
        drop(first);
        drop(second);
        assert!(weak.upgrade().is_some(), "instances own their module");
        drop(one);
        assert!(weak.upgrade().is_some(), "the other store still owns its code");
        assert_eq!(answer.call(&mut two, ()).unwrap(), 42);
        let reused = cached.get().unwrap();
        assert_eq!(weak.upgrade().unwrap().text().as_ptr(), reused.text().as_ptr());
        drop(reused);
        drop(two);
        // TypedFunc owns its FuncType/Engine independently of the store.
        drop(answer);
        assert!(weak.upgrade().is_none(), "the cache must not root idle native code");
        assert!(cached.get().is_none());
        // Without a disk artifact, retain the old bounded reuse policy.
        let reloaded = wasmtime::Module::new(&engine, b"(module)").unwrap();
        let fallback = super::CachedModule::new(&reloaded, false);
        let fallback_weak = reloaded.weak();
        drop(reloaded);
        assert!(fallback.get().is_some());
        assert!(fallback_weak.upgrade().is_some());
        drop(fallback);
        assert!(fallback_weak.upgrade().is_none());
        drop(engine);
        assert!(engine_weak.upgrade().is_none(), "weak bookkeeping must not root engines");
    }

    #[test]
    fn embedded_engine_hashes_match_content() {
        use sha2::{Digest, Sha256};
        for spec in crate::regex_engine::ENGINES {
            assert_eq!(spec.module_hash(), format!("{:x}", Sha256::digest(spec.module())),
                "{} cache identity must match its embedded bytes", spec.key());
        }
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
