//! Source-independent entry code for guarded, data-only classic scripts.
//! Data, names, source pins and namespace placement stay in the script link record.
use super::*;

const SECTION: &str = "ferroscript.tier0.script-record.v1";

#[derive(Clone, Copy)]
pub(crate) struct Record {
    pub root: u32,
    pub threshold: u32,
    pub(super) code_end: usize,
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

/// The fixed entry's encoded Wasm belongs with the runtime, just like its
/// native artifact. Loading it avoids bringing WAT encoding and native IR
/// support into every source-cold interpreter-only process.
fn template_cache(runtime: &Runtime) -> Option<(FileStore, String)> {
    let files = FileStore::open()?;
    let stem = stored_name(runtime.variant, runtime.options)?;
    Some((files, format!("{stem}-{}-tier0-entry.wasm", runtime.manifest.id)))
}

const TEMPLATE_LIMIT: u64 = 64 << 10;

// Keep the compiler/encoder initialization off the cached entry path's code
// pages as well as off its allocation path.
#[cold]
#[inline(never)]
fn encode_template(runtime: &Runtime) -> Result<Vec<u8>> {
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
    crate::wasm_names::prune(wasm)
}

pub(super) fn template(runtime: &Runtime, root: u32, threshold: u32) -> Result<Vec<u8>> {
    if runtime.lookups.script_entry.get().is_none() {
        if crate::precompiled::available() {
            let name = format!("{}-{}-tier0-entry.wasm", distribution_stem(runtime.variant, runtime.options), runtime.manifest.id);
            if let Some(mut wasm) = crate::precompiled::read(&name, TEMPLATE_LIMIT) {
                if wasm.len() >= 16 && wasm.starts_with(b"\0asm\x01\0\0\0") {
                    let end = wasm.len() - 8;
                    let expected = u64::from_le_bytes(wasm[end..].try_into().unwrap());
                    if fnv(&wasm[..end]) == expected {
                        wasm.truncate(end);
                        let _ = runtime.lookups.script_entry.set(wasm);
                    }
                }
            }
        }
    }
    let cache = if runtime.lookups.script_entry.get().is_none() {
        let cache = template_cache(runtime);
        if let Some((files, name)) = &cache {
            if let Some(mut wasm) = files.read(name, TEMPLATE_LIMIT) {
                if wasm.len() >= 16 && wasm.starts_with(b"\0asm\x01\0\0\0") {
                    let end = wasm.len() - 8;
                    let expected = u64::from_le_bytes(wasm[end..].try_into().unwrap());
                    if fnv(&wasm[..end]) == expected {
                        wasm.truncate(end);
                        let _ = runtime.lookups.script_entry.set(wasm);
                    }
                }
            }
        }
        cache
    } else { None };
    if runtime.lookups.script_entry.get().is_none() {
        let mut wasm = encode_template(runtime)?;
        if let Some((files, name)) = cache {
            if wasm.len() as u64 + 8 <= TEMPLATE_LIMIT {
                let end = wasm.len();
                let check = fnv(&wasm);
                wasm.extend_from_slice(&check.to_le_bytes());
                let _ = files.write(&name, &wasm);
                wasm.truncate(end);
            }
        }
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

pub(super) fn native_name(engine: &wasmtime::Engine, code: &[u8], full: bool) -> Option<String> {
    build_tokens().map(|(_, current)| {
        format!(
            "runtime-tier0-entry-{}{current}-{}-{:016x}.cwasm",
            if full { "full".to_owned() } else { format!("quick-{}", sha256(format!("{:?}", engine.ferroscript_quick_compiler_settings()).as_bytes())) },
            sha256(code),
            engine_hash(engine)
        )
    })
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
    type Cached = (bool, Vec<u8>, wasmtime::ModuleWeak);
    static CACHE: std::sync::Mutex<Vec<Cached>> = std::sync::Mutex::new(Vec::new());
    let code = &wasm[..record.code_end];
    let mut cache = CACHE.lock().unwrap_or_else(|error| error.into_inner());
    let mut hit = None;
    let mut at = 0;
    cache.retain(|(mode, bytes, weak)| {
        let Some(module) = weak.upgrade() else { return false; };
        if *mode == full && bytes == code && wasmtime::Engine::same(module.engine(), engine) {
            hit = Some((at, module));
        }
        at += 1;
        true
    });
    if let Some((at, module)) = hit {
        let entry = cache.remove(at);
        cache.push(entry);
        return Ok(Some(module));
    }
    let convert = |error: wasmtime::Error| anyhow::anyhow!("{error:#}");
    let distributed = crate::precompiled::available().then(|| crate::precompiled::module(engine, &entry_key(engine, code, full))).flatten();
    let store = if distributed.is_none() { FileStore::open() } else { None };
    let name = store.as_ref().and_then(|_| native_name(engine, code, full));
    let mapped = distributed.or_else(|| match (&store, &name) {
        (Some(store), Some(name)) => map_native(engine, store, name),
        _ => None,
    });
    let module = if let Some(module) = mapped {
        module
    } else {
        crate::runtime::note_compiled(name.as_deref());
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
    cache.push((full, code.to_vec(), module.weak()));
    Ok(Some(module))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_entry_cache_reuses_live_stores_without_retaining_engines() -> Result<()> {
        use wasm_encoder::Encode;
        let convert = |error: wasmtime::Error| anyhow::anyhow!("{error:#}");
        let mut wasm = wat::parse_str("(module (func (export \"answer\") (result i32) i32.const 42))")?;
        let mut data = vec![0; 8];
        data.extend(u32::try_from(wasm.len())?.to_le_bytes());
        wasm.push(0);
        wasm_encoder::CustomSection { name: SECTION.into(), data: data.into() }.encode(&mut wasm);
        let engine = crate::host::engine(false).map_err(convert)?;
        let engine_weak = engine.weak();
        let entry = module(&engine, &wasm, true)?.context("fixed entry")?;
        let entry_weak = entry.weak();
        let mut store = wasmtime::Store::new(&engine, ());
        let instance = wasmtime::Instance::new(&mut store, &entry, &[]).map_err(convert)?;
        drop(entry);
        // The store owns the module even after the caller drops its handle.
        let cached = module(&engine, &wasm, true)?.context("cached entry")?;
        assert!(wasmtime::Module::same(&cached, &entry_weak.upgrade().context("store's entry")?));
        assert_eq!(instance.get_typed_func::<(), i32>(&mut store, "answer").map_err(convert)?.call(&mut store, ()).map_err(convert)?, 42);
        let other_engine = crate::host::engine(false).map_err(convert)?;
        let other = module(&other_engine, &wasm, true)?.context("other entry")?;
        assert!(wasmtime::Engine::same(other.engine(), &other_engine));
        drop(other);
        drop(other_engine);
        drop(cached);
        drop(store);
        assert!(entry_weak.upgrade().is_none(), "cache must not retain departed modules");
        // Expired cache entries reload correctly for an engine still in use.
        let reloaded = module(&engine, &wasm, true)?.context("reloaded entry")?;
        let mut store = wasmtime::Store::new(&engine, ());
        let instance = wasmtime::Instance::new(&mut store, &reloaded, &[]).map_err(convert)?;
        assert_eq!(instance.get_typed_func::<(), i32>(&mut store, "answer").map_err(convert)?.call(&mut store, ()).map_err(convert)?, 42);
        drop(store);
        drop(reloaded);
        drop(engine);
        assert!(engine_weak.upgrade().is_none(), "cache must not retain departed engines");
        Ok(())
    }

    #[test]
    fn fixed_entry_wasm_cache_loads_and_repairs_corruption() {
        on_compiler_thread(|| {
            let shared = runtime_metadata(Variant::Script, Default::default())?;
            let fresh = || Runtime {
                variant: shared.variant, options: shared.options,
                wasm: Vec::new(), manifest: shared.manifest.clone(),
                fingerprint: shared.fingerprint.clone(),
                baseline: Default::default(), release_after_native_view: Default::default(),
                shared_baseline: Default::default(), baseline_globals: Default::default(),
                lookups: Default::default(),
            };
            let first = fresh();
            let Some((files, name)) = template_cache(&first) else { return Ok(()); };
            let expected = template(&first, 17, 19)?;
            let (loaded, trace) = crate::timings::capture(|| template(&fresh(), 17, 19));
            assert_eq!(loaded?, expected);
            assert!(!trace.iter().any(|row| row.name == "print"), "cache hit must skip entry encoding");
            let mut invalid = files.read(&name, TEMPLATE_LIMIT).context("stored entry")?;
            invalid[8] ^= 1;
            files.write(&name, &invalid)?;
            let (repaired, trace) = crate::timings::capture(|| template(&fresh(), 17, 19));
            assert_eq!(repaired?, expected);
            assert!(trace.iter().any(|row| row.name == "print"), "corrupt entry must be regenerated");
            assert_ne!(files.read(&name, TEMPLATE_LIMIT).unwrap(), invalid);
            Ok(())
        }).unwrap();
    }
}
