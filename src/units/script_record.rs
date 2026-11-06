//! Source-independent entry code for guarded, data-only classic scripts.
//! Data, names, source pins and namespace placement stay in the script link record.
use super::*;

const SECTION: &str = "ferroscript.tier0.script-record.v1";

#[derive(Clone, Copy)]
pub(crate) struct Record {
    pub root: u32,
    pub threshold: u32,
    code_end: usize,
}

pub(crate) fn read(wasm: &[u8]) -> Result<Option<Record>> {
    let mut found = None;
    for payload in wasmparser::Parser::new(0).parse_all(wasm) {
        if let wasmparser::Payload::CustomSection(section) = payload? {
            if section.name() != SECTION {
                continue;
            }
            ensure!(
                found.is_none() && section.data().len() == 12,
                "invalid script record"
            );
            let word = |at| u32::from_le_bytes(section.data()[at..at + 4].try_into().unwrap());
            let code_end = word(8) as usize;
            ensure!(
                code_end >= 8 && code_end as u64 <= section.range().start,
                "invalid script entry code range"
            );
            found = Some(Record {
                root: word(0),
                threshold: word(4),
                code_end,
            });
        }
    }
    Ok(found)
}

pub(crate) fn validate(wasm: &[u8], data: &[u8], start: u32) -> Result<()> {
    if let Some(record) = read(wasm)? {
        let relative = record
            .root
            .checked_sub(start)
            .context("script root precedes data")? as usize;
        ensure!(
            relative.checked_add(8).is_some_and(|end| end <= data.len()),
            "script root outside data"
        );
    }
    Ok(())
}

/// Every new callable body must have been retired to data. Unknown roots,
/// initializers, table entries and direct eval keep the existing native loader.
pub(super) fn emit(
    module: &WatModule,
    runtime: &Runtime,
    threshold: u32,
) -> Result<Option<Vec<u8>>> {
    if !module.unit_initializers.is_empty()
        || module
            .function_tables
            .values()
            .any(|table| !table.functions.is_empty())
        || module.functions().iter().any(|function| {
            function.name != "init" && runtime.manifest.functions.get(&format!("${}", function.name))
                .is_none_or(|existing| existing.hash != fnv(function.to_string().as_bytes()))
        })
    {
        return Ok(None);
    }
    root(module).map(|root| template(runtime, root, threshold)).transpose()
}

/// A stronger guard than `emit`: before the native passes, no runtime override
/// or other native definition may remain. The fixed entry's body has no native
/// locals, suspension, call protocol, code references or property sites to lower.
pub(super) fn recipe_only(module: &WatModule) -> bool {
    module.unit_initializers.is_empty()
        && module.function_tables.values().all(|table| table.functions.is_empty())
        && module.functions().iter().all(|function| function.name == "init")
        && root(module).is_some()
}

fn root(module: &WatModule) -> Option<u32> {
    let init = module.get_function("init")?;
    let body = init.body.borrow();
    let [
        W::GlobalGet(scope),
        cast,
        W::GlobalGet(this),
        W::GlobalGet(args),
        W::GlobalGet(completion),
        address,
        W::Call(recipe),
        W::GlobalSet(result),
    ] = body.as_slice()
    else {
        return None;
    };
    if scope != "$global_scope"
        || !matches!(cast, W::RefAsNonNull) && *cast != W::RefCast(T::r#ref("$Scope"))
        || this != "$global_this"
        || args != "$fs_empty_js_args"
        || completion != COMPLETION
        || result != COMPLETION
        || recipe != "$fs_tier0_recipe"
    {
        return None;
    }
    address.i32_identity().and_then(|at| u32::try_from(at).ok())
}

pub(super) fn template(runtime: &Runtime, root: u32, threshold: u32) -> Result<Vec<u8>> {
    if runtime.lookups.script_entry.get().is_none() {
        let mut template = WatModule::new();
        template.unit_data_base = Some(0);
        for name in ["$fs_unit_record", "$fs_unit_policy_threshold"] {
            template.globals.insert(
                name.into(),
                Global {
                    name: name.into(),
                    ty: T::I32,
                    mutable: false,
                    init: vec![W::i32_const(0)],
                },
            );
        }
        crate::ecmascript::raw(
            &mut template,
            "fs_dynamic_link",
            &[],
            None,
            &[],
            "global.get $fs_unit_policy_threshold global.set $fs_tier0_policy_threshold",
        );
        crate::ecmascript::raw(
            &mut template,
            "fs_dynamic_run",
            &[],
            Some(T::Anyref),
            &[],
            "global.get $fs_unit_record call $fs_tier0_script_record",
        );
        let (_, wasm) = emit_unit(
            &template,
            &runtime.manifest,
            &HashSet::new(),
            Entry::Dynamic,
        )?;
        let wasm = crate::wasm_names::prune(wasm)?;
        let _ = runtime.lookups.script_entry.set(wasm);
    }
    let mut wasm = runtime
        .lookups
        .script_entry
        .get()
        .expect("entry code initialized")
        .clone();
    let mut data = Vec::with_capacity(12);
    data.extend(root.to_le_bytes());
    data.extend(threshold.to_le_bytes());
    data.extend(u32::try_from(wasm.len())?.to_le_bytes());
    use wasm_encoder::Encode;
    wasm.push(0);
    wasm_encoder::CustomSection {
        name: SECTION.into(),
        data: data.into(),
    }
    .encode(&mut wasm);
    Ok(wasm)
}

/// A bounded process cache. Exact Engine identity keeps its GC type registry;
/// code bytes bind the runtime/configuration. Eviction drops the Engine/Module.
/// No source-specific bytes, data or Store roots are retained here.
pub(super) fn module(
    engine: &wasmtime::Engine,
    wasm: &[u8],
    full: bool,
) -> Result<Option<wasmtime::Module>> {
    let Some(record) = read(wasm)? else {
        return Ok(None);
    };
    // The quick path falls back to the primary compiler when absent. Share
    // its artifact too, rather than compiling identical fixed code twice.
    let full = full || !engine.ferroscript_has_quick_compiler();
    type Cached = (wasmtime::Engine, bool, Vec<u8>, wasmtime::Module);
    static CACHE: std::sync::Mutex<Vec<Cached>> = std::sync::Mutex::new(Vec::new());
    let code = &wasm[..record.code_end];
    let mut cache = CACHE.lock().unwrap_or_else(|error| error.into_inner());
    if let Some(at) = cache.iter().position(|(cached, mode, bytes, _)| {
        *mode == full && wasmtime::Engine::same(cached, engine) && bytes == code
    }) {
        let hit = cache.remove(at);
        let module = hit.3.clone();
        cache.push(hit);
        return Ok(Some(module));
    }
    let convert = |error: wasmtime::Error| anyhow::anyhow!("{error:#}");
    let store = FileStore::open();
    let name = build_tokens().map(|(_, current)| {
        format!(
            "runtime-tier0-entry-{}{current}-{}-{:016x}.cwasm",
            if full { "full".to_owned() } else { format!("quick-{}", sha256(format!("{:?}", engine.ferroscript_quick_compiler_settings()).as_bytes())) },
            sha256(code),
            engine_hash(engine)
        )
    });
    let mapped = match (&store, &name) {
        (Some(store), Some(name)) => map_native(engine, store, name),
        _ => None,
    };
    let module = if let Some(module) = mapped {
        module
    } else {
        let module = if full {
            wasmtime::Module::new(engine, code).map_err(convert)?
        } else {
            let mut builder = wasmtime::CodeBuilder::new(engine);
            builder
                .wasm_binary(code, None)
                .map_err(convert)?
                .ferroscript_quick(true);
            builder.compile_module().map_err(convert)?
        };
        if let (Some(store), Some(name)) = (&store, &name) {
            if let Ok(bytes) = module.serialize() {
                let _ = store.write(name, &bytes);
            }
        }
        module
    };
    if cache.len() == 8 {
        cache.remove(0);
    }
    cache.push((engine.clone(), full, code.to_vec(), module.clone()));
    Ok(Some(module))
}
