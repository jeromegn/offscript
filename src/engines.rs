//! Engines loaded on first use.
//!
//! A runtime built for units does not link its engines (`regex_engine`).
//! [`defer`] turns each engine stub into an indirect call through one table
//! whose slots start as trampolines; the first call asks the host to load the
//! engine with `offscript:engines` `load`, which [`link_host`] provides: it
//! instantiates the engine's cached module into the caller's store, on the
//! runtime's placeholder memory, and stores the engine's entry points in
//! their slots.
use anyhow::{Context, Result, ensure};
use std::collections::BTreeMap;
use std::sync::Mutex;
use tarnik_ast::{Global, Signature, StaticFunctionTable, WasmType as T, WatFunction, WatInstruction as W, WatModule};

use crate::intl_partition;
use crate::regex_engine::{ENGINES, Spec};

pub(crate) const INTL_BASE: usize = 3;
const INTL_OP_BITS: i32 = 10;
const INTL_INITIAL: i32 = 1 << (INTL_OP_BITS + intl_partition::CALLS.len() as i32);
const MODULE_COUNT: usize = INTL_BASE + intl_partition::CALLS.len();
const BATCH_CACHE: usize = 8;

/// The runtime's table of engine entry points, and its export.
const TABLE: &str = "$fs_engines";
pub(crate) const TABLE_EXPORT: &str = "fs-engine:table";
const LOAD: &str = "$fs_engine_load";
const LOAD_MODULE: &str = "offscript:engines";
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

/// Defer runtime engines to first use, preserving any static links. Runs after the
/// passes and the manifest (units never refer to what this adds), before
/// printing.
pub(crate) fn defer(module: &mut WatModule, link_portable: bool) -> Result<()> {
    let mut trampolines = Vec::new();
    let mut signatures = BTreeMap::new();
    for (engine, spec) in ENGINES.iter().enumerate() {
        if link_portable && spec.host.is_none() {
            // Leave the markers for regex_engine::link.
            continue;
        }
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
        if engine == INTL_BASE {
            let invoke = module.get_function_mut("fs_intl_invoke").context("missing Intl bridge")?;
            invoke.add_local_exact("$intl_hint", T::I32);
            invoke.prepend_instructions(vec![W::Identifier(crate::allocator::flat_body(&format!(r#"
                global.get $fs_intl_base i32.const 0 i32.lt_s
                if
                    global.get $fs_intl_base local.tee $intl_hint
                    i32.const -1 i32.xor i32.const {INTL_OP_BITS} i32.shl
                    local.get $op i32.const 1023 i32.and i32.or
                    i32.const {INTL_INITIAL} i32.or i32.const -1 i32.xor global.set $fs_intl_base
                    i32.const {INTL_BASE} call {LOAD}
                    local.get $intl_hint global.set $fs_intl_base
                    i32.eqz
                    if call ${unavailable} end
                end
            "#)))]);
        }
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
            growable: false,
            signature: "func".into(),
            functions: trampolines,
        },
    );
    module.add_export(TABLE_EXPORT, "table", TABLE);
    request_loader(module);

    Ok(())
}

/// Share the existing numeric loader with lazy native platform services.
pub(crate) fn request_loader(module:&mut WatModule) {
    if module.imports.iter().any(|(_,_,ty)| matches!(ty,T::Func {name:Some(name),..} if name.as_str()==LOAD)) {return;}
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
}

/// The named Intl operations a script may call. A hint only affects what is
/// compiled together. The guest resolves operations that were not named here
/// (for example, ones reached through computed keys, eval or later scripts).
pub(crate) fn intl_names(sources: &[&str]) -> intl_partition::Parts {
    let mut parts = 0;
    for source in sources {
        for (at, _) in source.match_indices("Intl") {
            if source[..at].chars().next_back().is_some_and(identifier_char) {
                continue;
            }
            let rest = source[at + 4..].trim_start();
            let name = if let Some(rest) = rest.strip_prefix('.').or_else(|| rest.strip_prefix("?.")) {
                let rest = rest.trim_start();
                rest.split(|c| !identifier_char(c)).next().unwrap_or("")
            } else if let Some(rest) = rest.strip_prefix('[') {
                let rest = rest.trim_start();
                let Some(quote @ ('"' | '\'')) = rest.chars().next() else { continue };
                let Some((name, tail)) = rest[1..].split_once(quote) else { continue };
                if !tail.trim_start().starts_with(']') { continue; }
                name
            } else {
                continue;
            };
            let part = match name {
                "NumberFormat" | "PluralRules" => 1,
                "DateTimeFormat" => 2,
                "Collator" => 3,
                "ListFormat" => 4,
                "RelativeTimeFormat" => 5,
                "DisplayNames" => 6,
                "Segmenter" => 7,
                "Locale" => 8,
                "supportedValuesOf" => 9,
                "DurationFormat" => 10,
                _ => continue,
            };
            parts |= 1 << part;
        }
    }
    parts
}

fn identifier_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '$' | '\u{200c}' | '\u{200d}')
}

fn initial_parts(request: i32) -> intl_partition::Parts {
    let named = ((request >> INTL_OP_BITS) as intl_partition::Parts) & intl_partition::ALL;
    let op = request & ((1 << INTL_OP_BITS) - 1);
    let part = intl_partition::part_for(op);
    // An unannotated numbering operation commonly comes from NumberFormat.
    // Relative and Duration also use NumberFormat for their numeric elements.
    let mut parts = named | ((1 << part) & intl_partition::ALL);
    if (parts == 0 && matches!(op, 4 | 5)) || parts & ((1 << 5) | (1 << 10)) != 0 {
        parts |= 1 << 1;
    }
    parts
}

/// Encode the hint in the uninitialized I/O address, avoiding another
/// runtime global. Once the guest's buffer address is installed, this is
/// a no-op. A subsequent script can add to the hint until the first use.
pub(crate) fn note_intl_names(parts: intl_partition::Parts) -> String {
    format!("global.get $fs_intl_base i32.const 0 i32.lt_s if
        global.get $fs_intl_base i32.const {} i32.and global.set $fs_intl_base end", !i32::from(parts))
}

/// A process normally has one engine. Bound the native mappings kept by
/// this cache independently of the (potentially different) group sets of
/// active stores. A store keeps its own instantiated code alive.
struct Modules {
    engine: wasmtime::Engine,
    fixed: [Option<wasmtime::Module>; MODULE_COUNT],
    batches: Vec<(intl_partition::Parts, wasmtime::Module)>,
    packaged_intl: Option<Option<wasmtime::Module>>,
}

static MODULES: Mutex<Vec<Modules>> = Mutex::new(Vec::new());
const CACHED_ENGINES: usize = 4;

pub(crate) fn trim_cache(engine: &wasmtime::Engine) -> usize {
    let Ok(mut modules) = MODULES.try_lock() else { return 0 };
    let mut bytes = 0;
    modules.retain(|entry| {
        if !wasmtime::Engine::same(&entry.engine, engine) {
            return true;
        }
        bytes += entry.fixed.iter().flatten().chain(entry.batches.iter().map(|entry| &entry.1))
            .chain(entry.packaged_intl.as_ref().and_then(Option::as_ref))
            .map(|m| m.text().len()).sum::<usize>();
        false
    });
    bytes
}

fn module(engine: &wasmtime::Engine, index: usize, batch: Option<intl_partition::Parts>) -> Result<wasmtime::Module> {
    let mut modules = MODULES.lock().unwrap();
    let position = match modules.iter().position(|known| wasmtime::Engine::same(&known.engine, engine)) {
        Some(position) => position,
        None => {
            if modules.len() == CACHED_ENGINES {
                modules.remove(0);
            }
            modules.push(Modules { engine: engine.clone(), fixed: Default::default(), batches: Vec::new(), packaged_intl: None });
            modules.len() - 1
        }
    };
    let entry = &mut modules[position];
    if let Some(parts) = batch {
        if let Some(packaged) = entry.packaged_intl.get_or_insert_with(|| crate::units::packaged_intl(engine)) {
            return Ok(packaged.clone());
        }
        if let Some(found) = entry.batches.iter().position(|(known, _)| *known == parts) {
            let pair = entry.batches.remove(found);
            let module = pair.1.clone();
            entry.batches.push(pair);
            return Ok(module);
        }
        let module = crate::units::cached_intl_batch(engine, parts)?;
        if entry.batches.len() == BATCH_CACHE {
            entry.batches.remove(0);
        }
        entry.batches.push((parts, module.clone()));
        return Ok(module);
    }
    if let Some(module) = &entry.fixed[index] {
        return Ok(module.clone());
    }
    let module = if index > INTL_BASE {
        crate::units::cached_intl_module(engine, index - INTL_BASE)?
    } else {
        crate::units::cached_engine_module(engine, ENGINES[index])?
    };
    entry.fixed[index] = Some(module.clone());
    Ok(module)
}

fn wasm(error: wasmtime::Error) -> anyhow::Error {
    anyhow::anyhow!("{error:#}")
}

/// Instantiate the engine into the calling runtime's store and fill its slots.
fn load<T: crate::embedding::Host>(caller: &mut wasmtime::Caller<'_, T>, request: i32) -> Result<i32> {
    let debug = std::env::var_os("OFFSCRIPT_ENGINES_DEBUG").is_some();
    let start = debug.then(std::time::Instant::now);
    let Ok(index) = usize::try_from(request) else { return Ok(0); };
    if index >= ENGINES.len() { return Ok(0); }
    // Keep the engine index ABI for hosts that provide their own loader.
    // They can ignore the temporary hint and install the ordinary guest.
    let batch = if index == INTL_BASE {
        caller.get_cached_export(export_key!("global/fs_intl_base"))
            .and_then(wasmtime::Extern::into_global)
            .and_then(|slot| slot.get(&mut *caller).i32())
            .map(|value| !value)
            .filter(|hint| (INTL_INITIAL..INTL_INITIAL * 2).contains(hint))
            .map(initial_parts)
    } else { None };
    let spec = ENGINES[index];
    let module = module(caller.engine(), index, batch)?;
    let compiled = start.map(|start| start.elapsed());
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
    // engine's minimum. Connect only the callbacks the engine imports.
    let mut linker = wasmtime::Linker::new(caller.engine());
    match spec.key() {
        "Temporal" => crate::temporal::link_host(&mut linker).map_err(wasm)?,
        "Intl" => {
            crate::intl::link_host(&mut linker).map_err(wasm)?;
            if module.imports().any(|import| import.module() == intl_partition::LATE_IMPORT) {
                linker.func_wrap(intl_partition::LATE_IMPORT, "dispatch", load_intl_late::<T>).map_err(wasm)?;
            }
        }
        _ => {}
    }
    for import in module.imports() {
        if let wasmtime::ExternType::Memory(ty) = import.ty() {
            let current = memory.size(&*caller);
            if current < ty.minimum() {
                memory.grow(&mut *caller, ty.minimum() - current).map_err(wasm)?;
            }
            linker.define(&mut *caller, import.module(), import.name(), memory).map_err(wasm)?;
        }
    }
    let instance = linker.instantiate(&mut *caller, &module).map_err(wasm)?;
    if let Some((memory, backtrack)) = crate::regex_engine::embedder_limits().filter(|_| spec.key() == "regex") {
        let set = instance.get_typed_func::<(u32, u32), ()>(&mut *caller, "fs_regex_set_limits").map_err(wasm)?;
        set.call(&mut *caller, (memory, backtrack)).map_err(wasm)?;
    }
    let publish = |caller: &mut wasmtime::Caller<'_, T>, name: &str, func: wasmtime::Func| -> Result<()> {
        let Some(slot) = caller.get_export(&slot_export(spec, name)) else {
            return Ok(());
        };
        let slot = slot.into_global().context("engine slot export is not a global")?
            .get(&mut *caller).i32().context("engine slot is not an i32")?;
        table.set(&mut *caller, u64::try_from(slot)?, wasmtime::Ref::Func(Some(func))).map_err(wasm)?;
        Ok(())
    };
    if index == INTL_BASE {
        for name in intl_partition::IO.into_iter().chain([intl_partition::DISPATCH]) {
            let func = instance.get_func(&mut *caller, name)
                .with_context(|| format!("missing Intl entry {name}"))?;
            publish(caller, name, func)?;
        }
    } else {
        let entries: Vec<_> = instance.exports(&mut *caller).filter_map(|export| {
            let name = export.name().to_owned();
            export.into_func().map(|func| (name, func))
        }).collect();
        for (name, func) in entries {
            publish(caller, &name, func)?;
        }
    }
    if let (Some(start), Some(compiled)) = (start, compiled) {
        if let Some(parts) = batch {
            let parts = if module.exports().any(|export| export.name() == intl_partition::CALLS[1]) {
                intl_partition::ALL
            } else {
                parts
            };
            eprintln!("offscript: loaded the Intl batch {parts:03x}: module {compiled:?}, instantiation {:?}",
                start.elapsed() - compiled);
        } else {
            eprintln!("offscript: loaded the {} engine: module {compiled:?}, instantiation {:?}",
                spec.key(), start.elapsed() - compiled);
        }
    }
    Ok(1)
}

/// First call to an operation outside the initial batch. The caller is
/// the Intl core, currently executing its dispatcher. The component shares
/// its memory, Rust stack pointer and table. After patching the slot,
/// subsequent calls go directly from Wasm to Wasm.
fn load_intl_late<T: crate::embedding::Host>(
    mut caller: wasmtime::Caller<'_, T>, op: i32, count: i32,
) -> wasmtime::Result<i32> {
    let mut load = || -> Result<_> {
        let part = intl_partition::part_for(op);
        ensure!(part != 0, "invalid deferred Intl operation");
        let start = std::env::var_os("OFFSCRIPT_ENGINES_DEBUG").map(|_| std::time::Instant::now());
        let module = module(caller.engine(), INTL_BASE + part, None)?;
        let compiled = start.map(|start| start.elapsed());
        let imports = module.imports().map(|import| {
            let name = if matches!(import.ty(), wasmtime::ExternType::Memory(_)) {
                intl_partition::MEMORY_EXPORT
            } else {
                import.name()
            };
            caller.get_export(name).with_context(|| format!("missing common Intl export {name}"))
        }).collect::<Result<Vec<_>>>()?;
        let instance = wasmtime::Instance::new(&mut caller, &module, &imports).map_err(wasm)?;
        let entry = instance.get_typed_func::<(i32, i32), i32>(&mut caller, intl_partition::CALLS[part]).map_err(wasm)?;
        let table = caller.get_export("table").and_then(wasmtime::Extern::into_table)
            .context("missing Intl table")?;
        let slot = intl_partition::late_slot(table.size(&caller), part);
        table.set(&mut caller, slot, wasmtime::Ref::Func(Some(*entry.func()))).map_err(wasm)?;
        if let (Some(start), Some(compiled)) = (start, compiled) {
            eprintln!("offscript: loaded the {} engine: module {compiled:?}, instantiation {:?}",
                intl_partition::NAMES[part], start.elapsed() - compiled);
        }
        Ok(entry)
    };
    load().map_err(|error| wasmtime::Error::msg(format!("{error:#}")))?.call(&mut caller, (op, count))
}

/// Provide `offscript:engines` `load` to every runtime.
pub(crate) fn link_host<T: crate::embedding::Host>(linker: &mut wasmtime::Linker<T>) -> wasmtime::Result<()> {
    linker.func_wrap(
        LOAD_MODULE,
        LOAD_NAME,
        |mut caller: wasmtime::Caller<'_, T>, index: i32| -> wasmtime::Result<i32> {
            if index<0 {return crate::web_assembly::engine_bootstrap(caller,index);}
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
        linker.allow_shadowing(true);
        if available {
            linker.func_wrap(
                super::LOAD_MODULE,
                super::LOAD_NAME,
                |mut caller: wasmtime::Caller<'_, crate::host::Host>, index: i32| -> wasmtime::Result<i32> {
                    assert!((0..crate::regex_engine::ENGINES.len() as i32).contains(&index));
                    super::load(&mut caller, index).map_err(|error| wasmtime::Error::msg(format!("{error:#}")))
                },
            ).unwrap();
        } else {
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
