//! Native code for WebAssembly modules a program imports statically, compiled
//! when a standalone executable is built.
//!
//! An image holds what `new WebAssembly.Module(bytes)` would build: the native
//! code of the transformed module, the metadata read from the author's bytes,
//! and the small signature adapters calls across the JavaScript boundary use.
//! Without the adapters, an engine without a compiler would call every import
//! and export through the generic path.
//!
//! Installed images are process-wide, so the workers of an HTTP server share
//! one copy of the code. Each still gets its own `WebAssembly.Module` objects,
//! instances, quota charges and realm policy checks.

use super::{CompileOptions, Compiled, Failure, Metadata, author_builder, author_gc, transform};
use anyhow::{Context as _, ensure};
use sha2::{Digest as _, Sha256};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, PoisonError, RwLock};
use wasmtime::{Engine, Module};

type Digest = [u8; 32];
/// How many adapter signatures imports and exports have in the parent module.
const IMPORT_ADAPTERS: usize = 4;
const RAW_ADAPTERS: usize = 6;
const MAGIC: &[u8; 8] = b"ofswimp1";

/// Postcard-encoded after the magic and its length (u32). The native code of
/// the module follows, then that of each adapter.
#[derive(serde::Serialize, serde::Deserialize)]
struct Header {
    source_len: u64,
    source: Digest,
    metadata: Metadata,
    module_len: u64,
    /// The digest of each adapter's text, and the length of its native code.
    adapters: Vec<(Digest, u64)>,
}

struct Installed {
    id: u64,
    source_len: usize,
    source: Digest,
    /// Also identifies the engine.
    compiled: Arc<Compiled>,
    adapters: Vec<(Digest, Module)>,
}

/// One entry for each live [`ImportGuard`].
static INSTALLED: RwLock<Vec<Installed>> = RwLock::new(Vec::new());

/// Keeps an installed import available. Dropping it only stops later
/// `WebAssembly.Module` constructions from finding the code. Modules and
/// instances already made from it keep it alive.
#[must_use = "dropping the guard uninstalls the import"]
pub(crate) struct ImportGuard(u64);

impl Drop for ImportGuard {
    fn drop(&mut self) {
        let removed = {
            let mut installed = INSTALLED.write().unwrap_or_else(PoisonError::into_inner);
            installed
                .iter()
                .position(|entry| entry.id == self.0)
                .map(|at| installed.swap_remove(at))
        };
        // Unmap code, if this was its last owner, outside the lock.
        drop(removed);
    }
}

fn digest(bytes: &[u8]) -> Digest {
    Sha256::digest(bytes).into()
}

fn failure(failure: Failure) -> anyhow::Error {
    match failure {
        Failure::Host(error) => anyhow::anyhow!("{error:#}"),
        Failure::Api(_, message) => anyhow::anyhow!("{message}"),
    }
}

/// Compile the core module `bytes` for `engine`'s target, which need not be
/// this machine, exactly as `new WebAssembly.Module(bytes)` would: the same
/// validation, rewriting, limits and code generation settings. The result is
/// for [`install_import`] only; it is not a plain `.cwasm`.
pub(crate) fn precompile_import(
    engine: &Engine,
    bytes: &[u8],
    source: Digest,
    shared_adapters: &mut std::collections::HashSet<Digest>,
) -> anyhow::Result<Vec<u8>> {
    let transformed = transform(engine, bytes, &CompileOptions::default()).map_err(failure)?;
    // At run time a build with JSPI puts every author module in the author GC
    // domain, and other builds only those with GC types. The target's build
    // may differ from this one, and the domain changes nothing for a module
    // without GC types, so always ask for it.
    let (builder, _) = author_builder(engine, &transformed.wasm, bytes.len(), author_gc(engine)).map_err(failure)?;
    let module = builder
        .compile_module_serialized()
        .map_err(|e| anyhow::anyhow!("{e:#}"))?;
    let mut adapters = Vec::new();
    for text in adapter_texts(&transformed.wasm)? {
        // All imports for this executable stay installed together. Compile
        // each signature and the shared memory helpers just once.
        let key = digest(text.as_bytes());
        if !shared_adapters.insert(key) {
            continue;
        }
        let code = engine
            .precompile_module(text.as_bytes())
            .map_err(|e| anyhow::anyhow!("{e:#}"))?;
        adapters.push((key, code));
    }
    let header = postcard::to_allocvec(&Header {
        source_len: bytes.len() as u64,
        source,
        metadata: transformed.metadata,
        module_len: module.len() as u64,
        adapters: adapters
            .iter()
            .map(|(digest, code)| (*digest, code.len() as u64))
            .collect(),
    })?;
    let codes = module.len() + adapters.iter().map(|(_, code)| code.len()).sum::<usize>();
    let mut image = Vec::with_capacity(MAGIC.len() + 4 + header.len() + codes);
    image.extend_from_slice(MAGIC);
    image.extend_from_slice(&u32::try_from(header.len())?.to_le_bytes());
    image.extend_from_slice(&header);
    image.extend_from_slice(&module);
    for (_, code) in &adapters {
        image.extend_from_slice(code);
    }
    Ok(image)
}

/// The adapters calls between JavaScript and this module's functions use. A
/// missing one is only slower, so signatures are matched loosely.
fn adapter_texts(wasm: &[u8]) -> anyhow::Result<Vec<String>> {
    use wasmparser::{AbstractHeapType, CompositeInnerType, ExternalKind, HeapType, Payload, TypeRef, ValType};
    let is_extern = |ty: &ValType| {
        matches!(ty, ValType::Ref(r) if r.is_nullable()
        && matches!(r.heap_type(), HeapType::Abstract { shared: false, ty: AbstractHeapType::Extern }))
    };
    let mut kinds: Vec<Option<usize>> = Vec::new();
    let mut functions: Vec<u32> = Vec::new();
    let mut memory = false;
    // The kinds `scalar_import` and `raw_export` number their adapters by.
    // Only exports have adapters for the later kinds.
    let (mut imported, mut exported) = ([false; IMPORT_ADAPTERS], [false; RAW_ADAPTERS]);
    let kind_of = |kinds: &[Option<usize>], ty: u32| kinds.get(ty as usize).copied().flatten();
    for payload in wasmparser::Parser::new(0).parse_all(wasm) {
        match payload? {
            Payload::TypeSection(section) => {
                for group in section {
                    for ty in group?.into_types() {
                        kinds.push(match &ty.composite_type.inner {
                            CompositeInnerType::Func(f) => match (f.params(), f.results()) {
                                ([ValType::I32, ValType::I32], [ValType::I32]) => Some(0),
                                ([ValType::F64], [ValType::F64]) => Some(1),
                                ([], []) => Some(2),
                                ([param], [result]) if is_extern(param) && is_extern(result) => Some(3),
                                ([ValType::I32], [ValType::I32]) => Some(4),
                                ([ValType::F64, ValType::F64], [ValType::F64]) => Some(5),
                                _ => None,
                            },
                            _ => None,
                        });
                    }
                }
            }
            Payload::ImportSection(section) => {
                for import in section.into_imports() {
                    if let TypeRef::Func(ty) | TypeRef::FuncExact(ty) = import?.ty {
                        functions.push(ty);
                        if let Some(used) = kind_of(&kinds, ty).and_then(|kind| imported.get_mut(kind)) {
                            *used = true;
                        }
                    }
                }
            }
            Payload::FunctionSection(section) => {
                for ty in section {
                    functions.push(ty?);
                }
            }
            // The rewritten module exports every function JavaScript can get.
            Payload::ExportSection(section) => {
                for export in section {
                    let export = export?;
                    memory |= export.kind == ExternalKind::Memory;
                    if export.kind == ExternalKind::Func {
                        let kind = functions.get(export.index as usize).and_then(|ty| kind_of(&kinds, *ty));
                        if let Some(used) = kind.and_then(|kind| exported.get_mut(kind)) {
                            *used = true;
                        }
                    }
                }
            }
            _ => {}
        }
    }
    let imports = (0..IMPORT_ADAPTERS)
        .filter(|kind| imported[*kind])
        .map(super::import_adapter_text);
    let exports = (0..RAW_ADAPTERS)
        .filter(|kind| exported[*kind])
        .map(super::raw_adapter_text);
    // Reading memory.buffer lazily instantiates these Wasm accessors.
    let accessors = memory.then(|| crate::external_buffers::ACCESSORS.to_owned());
    Ok(imports.chain(exports).chain(accessors).collect())
}

/// Make default-option compilations matching the source digest use `image`
/// for as long as the guard lives. This generates no code and validates
/// nothing, and works on an engine without a compiler.
///
/// A damaged image or one incompatible with the engine installs nothing.
///
/// # Safety
///
/// `image` must be the unmodified result of [`precompile_import`],
/// from a trusted source: in practice the native payload Offscript itself
/// appended to the standalone executable that is running. The machine code in
/// it runs as is, and the checks here catch mistakes, not forgeries. Never
/// derive it from anything a program supplies, such as a section of the
/// `.wasm` file.
pub(crate) unsafe fn install_import(engine: &Engine, image: &[u8]) -> anyhow::Result<ImportGuard> {
    let rest = image
        .strip_prefix(MAGIC)
        .context("not a precompiled WebAssembly import")?;
    let (len, rest) = rest.split_first_chunk::<4>().context("truncated WebAssembly import")?;
    let (header, mut rest) = rest
        .split_at_checked(u32::from_le_bytes(*len) as usize)
        .context("truncated WebAssembly import")?;
    let header: Header = postcard::from_bytes(header).context("invalid WebAssembly import metadata")?;
    // The digest and length belong to the verified native image. Match
    // them against the guest's actual bytes in lookup(), never a path.
    let source_len = usize::try_from(header.source_len)?;
    ensure!(source_len <= super::MAX_MODULE_BYTES, "oversized WebAssembly import");
    let source = header.source;
    let mut load = |len: u64| -> anyhow::Result<Module> {
        let (code, after) = usize::try_from(len)
            .ok()
            .and_then(|len| rest.split_at_checked(len))
            .context("truncated WebAssembly import code")?;
        rest = after;
        // SAFETY: the caller promises these are the bytes Wasmtime serialized
        // in `precompile_import`. Wasmtime checks they fit `engine`.
        unsafe { Module::deserialize(engine, code) }.map_err(|e| anyhow::anyhow!("{e:#}"))
    };
    let module = load(header.module_len)?;
    let adapters = header
        .adapters
        .iter()
        .map(|(digest, len)| Ok((*digest, load(*len)?)))
        .collect::<anyhow::Result<Vec<_>>>()?;
    ensure!(rest.is_empty(), "trailing data after a WebAssembly import");
    let compiled = Arc::new(header.metadata.into_compiled(module).map_err(failure)?);
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    INSTALLED
        .write()
        .unwrap_or_else(PoisonError::into_inner)
        .push(Installed {
            id,
            source_len,
            source,
            compiled,
            adapters,
        });
    Ok(ImportGuard(id))
}

/// The installed module for exactly these bytes and this engine. The caller
/// checks that the compile options are the default ones.
pub(super) fn lookup(engine: &Engine, bytes: &[u8]) -> Option<Arc<Compiled>> {
    let installed = INSTALLED.read().unwrap_or_else(PoisonError::into_inner);
    let mut candidates = installed
        .iter()
        .filter(|entry| entry.source_len == bytes.len() && Engine::same(entry.compiled.module.engine(), engine))
        .peekable();
    // Other modules are not hashed, unless their length matches.
    candidates.peek()?;
    let source = digest(bytes);
    candidates
        .find(|entry| entry.source == source)
        .map(|entry| entry.compiled.clone())
}

/// The trusted signature adapter `text`, from an installed import if one has
/// it. Each store asks at most once for each signature.
pub(crate) fn adapter(engine: &Engine, text: impl AsRef<str>) -> wasmtime::Result<Module> {
    let text = text.as_ref();
    {
        let installed = INSTALLED.read().unwrap_or_else(PoisonError::into_inner);
        let mut candidates = installed
            .iter()
            .filter(|entry| !entry.adapters.is_empty() && Engine::same(entry.compiled.module.engine(), engine))
            .peekable();
        if candidates.peek().is_some() {
            let key = digest(text.as_bytes());
            if let Some((_, module)) = candidates
                .flat_map(|entry| &entry.adapters)
                .find(|(text, _)| *text == key)
            {
                return Ok(module.clone());
            }
        }
    }
    Module::new(engine, text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::web_assembly::{compile_with_options, module_info};

    fn precompile_import(engine: &Engine, bytes: &[u8]) -> anyhow::Result<Vec<u8>> {
        super::precompile_import(engine, bytes, digest(bytes), &mut Default::default())
    }

    /// An engine and one with the same configuration but no compiler.
    fn engines() -> (Engine, Engine) {
        let mut config = crate::runtime_config();
        let compiling = Engine::new(&config).unwrap();
        config.enable_compiler(false);
        (compiling, Engine::new(&config).unwrap())
    }

    fn compiled(engine: &Engine, bytes: &[u8]) -> Option<Arc<Compiled>> {
        compile_with_options(engine, bytes, &CompileOptions::default()).ok()
    }

    /// Each scalar signature as an import and an export, a start function, a
    /// private escaping function and a custom section.
    fn fixture(tag: &str) -> Vec<u8> {
        wat::parse_str(format!(
            r#"(module
            (import "js" "ii" (func $ii (param i32 i32) (result i32)))
            (import "js" "d" (func $d (param f64) (result f64)))
            (import "js" "v" (func $v))
            (import "js" "x" (func $x (param externref) (result externref)))
            (memory (export "memory") 1 2)
            (table (export "table") 1 funcref)
            (global $started (mut i32) (i32.const 0))
            (func $start i32.const 5 global.set $started)
            (start $start)
            (func $private (result i32) global.get $started)
            (elem (i32.const 0) $private)
            (func (export "ii") (param i32 i32) (result i32) local.get 0 local.get 1 call $ii)
            (func (export "d") (param f64) (result f64) local.get 0 call $d)
            (func (export "v") call $v)
            (func (export "x") (param externref) (result externref) local.get 0 call $x)
            (func (export "i") (param i32) (result i32) local.get 0 i32.const 1 i32.add)
            (func (export "dd") (param f64 f64) (result f64) local.get 0 local.get 1 f64.add)
            (func (export "trap") unreachable)
            (@custom "note" "{tag}"))"#
        ))
        .unwrap()
    }

    #[test]
    fn images_are_found_by_exact_bytes_engine_options_and_guard() {
        let (compiling, disabled) = engines();
        let (bytes, other) = (fixture("lookup"), fixture("lookuq"));
        assert_eq!(bytes.len(), other.len());
        let image = precompile_import(&compiling, &bytes).unwrap();
        assert!(compiled(&disabled, &bytes).is_none());

        // SAFETY: `image` was just made from `bytes`, here and below. The
        // damaged ones are rejected before any code is loaded.
        assert!(unsafe { install_import(&disabled, &image[..40]) }.is_err());
        assert!(unsafe { install_import(&disabled, &bytes) }.is_err());
        assert!(compiled(&disabled, &bytes).is_none());

        let guard = unsafe { install_import(&disabled, &image) }.unwrap();
        let module = compiled(&disabled, &bytes).unwrap();
        assert!(
            Arc::ptr_eq(&module, &compiled(&disabled, &bytes).unwrap()),
            "code is shared"
        );
        assert!(compiled(&disabled, &other).is_none());
        assert!(lookup(&compiling, &bytes).is_none());
        let strings = CompileOptions {
            js_string: true,
            ..Default::default()
        };
        assert!(compile_with_options(&disabled, &bytes, &strings).is_err());

        // A second guard for the same import is independent of the first.
        let second = unsafe { install_import(&disabled, &image) }.unwrap();
        drop(guard);
        assert!(compiled(&disabled, &bytes).is_some());
        drop(second);
        assert!(compiled(&disabled, &bytes).is_none());
        assert!(module.module.get_export("ii").is_some(), "live modules keep their code");
    }

    #[test]
    fn images_match_run_time_compilation() {
        let (compiling, disabled) = engines();
        let mut sources = vec![fixture("same")];
        // Bridges added for reference conversions are part of the metadata.
        sources.push(
            wat::parse_str(
                r#"(module (type $s (struct (field i32)))
            (func (export "f") (param externref) (result externref)
                local.get 0 any.convert_extern extern.convert_any))"#,
            )
            .unwrap(),
        );
        for bytes in sources {
            let image = precompile_import(&compiling, &bytes).unwrap();
            let expected = compiled(&compiling, &bytes).unwrap();
            // SAFETY: `image` was just made from `bytes`.
            let _guard = unsafe { install_import(&disabled, &image) }.unwrap();
            let actual = compiled(&disabled, &bytes).unwrap();
            assert_eq!(module_info(&actual), module_info(&expected));
            assert_eq!(actual.module.text(), expected.module.text());
            assert_eq!(actual.custom, expected.custom);
            assert_eq!(actual.function_exports, expected.function_exports);
            assert_eq!(
                (
                    actual.start,
                    actual.function_count,
                    actual.globals,
                    actual.tags,
                    actual.metadata_bytes,
                    actual.builtin_imports.len()
                ),
                (
                    expected.start,
                    expected.function_count,
                    expected.globals,
                    expected.tags,
                    expected.metadata_bytes,
                    expected.builtin_imports.len()
                ),
            );
        }
        let limits = wat::parse_str("(module (memory 5000))").unwrap();
        assert!(
            precompile_import(&compiling, &limits).is_err(),
            "author limits apply when building"
        );
    }

    #[test]
    fn every_scalar_signature_has_its_adapter() {
        let (compiling, disabled) = engines();
        let bytes = fixture("adapters");
        let image = precompile_import(&compiling, &bytes).unwrap();
        let texts = || {
            (0..IMPORT_ADAPTERS)
                .map(super::super::import_adapter_text)
                .chain((0..RAW_ADAPTERS).map(super::super::raw_adapter_text))
        };
        assert!(texts().all(|text| adapter(&disabled, text).is_err()));
        // SAFETY: `image` was just made from `bytes`.
        let _guard = unsafe { install_import(&disabled, &image) }.unwrap();
        assert!(texts().all(|text| adapter(&disabled, text).is_ok()));
        let plain = wat::parse_str("(module (func (export \"f\") (param i64)))").unwrap();
        assert!(adapter_texts(&plain).unwrap().is_empty());
    }

    /// Whole programs on an engine without a compiler, at once, in the way
    /// HTTP workers share code.
    #[test]
    fn concurrent_stores_run_without_a_compiler() {
        let (compiling, disabled) = engines();
        let bytes = fixture("stores");
        let image = precompile_import(&compiling, &bytes).unwrap();
        let source = format!(
            r#"try {{
            var bytes = new Uint8Array({bytes:?}), calls = 0;
            var module = new WebAssembly.Module(bytes);
            if (module === new WebAssembly.Module(bytes)) throw Error('module identity');
            var thrown = {{}}, fail = false;
            var js = {{ii: (a, b) => {{ if (fail) throw thrown; return a * b; }}, d: x => x / 2, v: () => {{ calls++; }}, x: x => x}};
            var a = new WebAssembly.Instance(module, {{js}}).exports, b = new WebAssembly.Instance(module, {{js}}).exports;
            if (a.ii === b.ii || a.memory === b.memory) throw Error('instances share state');
            var first = new Uint8Array(a.memory.buffer), second = new Uint8Array(b.memory.buffer);
            first[0] = 42;
            if (first[0] !== 42 || second[0] !== 0) throw Error('shared memory contents');
            if (a.table.get(0) !== a.table.get(0) || a.table.get(0)() !== 5) throw Error('function identity');
            for (var i = 0; i < 100; i++) {{
                if (a.ii(i, 3) !== i * 3 || a.d(i) !== i / 2 || a.x(js) !== js || a.i(i) !== i + 1 || a.dd(i, 0.5) !== i + 0.5) throw Error('calls');
                a.v();
            }}
            if (calls !== 100) throw Error('void calls');
            fail = true;
            try {{ a.ii(1, 2); throw Error('no exception'); }} catch (e) {{ if (e !== thrown) throw e; }}
            try {{ a.trap(); throw Error('no trap'); }} catch (e) {{ if (!(e instanceof WebAssembly.RuntimeError)) throw e; }}
            var note = WebAssembly.Module.customSections(module, 'note');
            if (note.length !== 1 || new Uint8Array(note[0]).length !== 6) throw Error('custom sections');
            try {{ new WebAssembly.Module(bytes, {{builtins: ['js-string']}}); throw Error('options'); }}
            catch (e) {{ if (!(e instanceof WebAssembly.CompileError)) throw e; }}
            console.log('ok', WebAssembly.Module.exports(module).length);
        }} catch (e) {{ console.log('failed', String(e)); }}
        "#
        );
        let artifact = crate::compile_javascript(&source).unwrap();
        let program = compiling.precompile_module(&artifact.wasm).unwrap();
        // SAFETY: both images were just made by this process for the same
        // target and configuration.
        let program = unsafe { Module::deserialize(&disabled, &program) }.unwrap();
        let _guard = unsafe { install_import(&disabled, &image) }.unwrap();
        std::thread::scope(|scope| {
            for _ in 0..4 {
                std::thread::Builder::new()
                    .stack_size(crate::GUEST_THREAD_STACK_BYTES)
                    .spawn_scoped(scope, || {
                        let mut store = wasmtime::Store::new(&disabled, crate::host::Host::default());
                        let instance = crate::host::linker(&disabled)
                            .unwrap()
                            .instantiate(&mut store, &program)
                            .unwrap();
                        let result = instance
                            .get_typed_func::<(), i32>(&mut store, "wasi:cli/run@0.2.1#run")
                            .unwrap()
                            .call(&mut store, ());
                        let output = String::from_utf8_lossy(&store.data().stdout).into_owned();
                        assert_eq!(result.unwrap(), 0, "{output}");
                        assert_eq!(output, "ok 9\n");
                    })
                    .unwrap();
            }
        });
    }
}
