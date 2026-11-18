//! Opt-in, read-only native runtime distributions. See docs/precompiled-runtime.md.
use anyhow::{Context, Result, ensure};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::OnceLock,
};
use wasmtime::{Config, Engine, Module};

/// CPU requirements for distributed native artifacts, independent of the host CPU.
#[derive(Clone, Copy, Debug, Default)]
pub enum PrecompileTarget {
    /// x86-64-v2 on x86_64; base AArch64 on aarch64.
    #[default]
    Baseline,
    X86_64V2,
    X86_64V3,
    /// Infer this machine's CPU features. Only for a matching deployment fleet.
    Native,
}

/// Apply *after* configuring the embedder's engine, before creating it.
/// Explicit targets disable Wasmtime's host feature inference.
pub fn configure_precompile_target(config: &mut Config, target: PrecompileTarget) -> Result<()> {
    if matches!(target, PrecompileTarget::Native) {
        return Ok(());
    }
    ensure!(
        cfg!(target_arch = "x86_64") || matches!(target, PrecompileTarget::Baseline),
        "x86 target on another architecture"
    );
    config
        .target(env!("FERROSCRIPT_HOST_TRIPLE"))
        .map_err(|e| anyhow::anyhow!("{e:#}"))?;
    if cfg!(target_arch = "x86_64") {
        let mut flags = vec![
            "has_sse3",
            "has_ssse3",
            "has_sse41",
            "has_sse42",
            "has_popcnt",
            "has_cmpxchg16b",
        ];
        if matches!(target, PrecompileTarget::X86_64V3) {
            flags.extend([
                "has_avx",
                "has_avx2",
                "has_bmi1",
                "has_bmi2",
                "has_fma",
                "has_lzcnt",
            ]);
        }
        for flag in flags {
            // SAFETY: these are ISA requirements for the explicitly chosen CPU
            // baseline, not changes to Wasmtime's memory-safety settings.
            unsafe {
                config.cranelift_flag_enable(flag);
            }
        }
    } else {
        ensure!(
            cfg!(target_arch = "aarch64"),
            "no conservative baseline for this architecture; choose native"
        );
    }
    Ok(())
}

#[doc(hidden)]
pub const CLI_INITIAL_HEAP: u64 = 16 << 20;

/// The CLI's default run configuration (16 MiB initial guest heap, no fuel).
/// Heap overrides and fuel-enabled runs require their own package variants.
pub fn cli_runtime_config() -> Config {
    let mut config = crate::runtime_config();
    config.gc_heap_initial_size(CLI_INITIAL_HEAP).consume_fuel(false);
    config
}

/// The Bowser probe's engine configuration. Production embedders should pass
/// their own exact Config to `configure_precompile_target` and their Engine to
/// `precompile_runtimes`.
pub fn bowser_runtime_config() -> Config {
    let mut config = crate::runtime_config();
    config
        .consume_fuel(false)
        .epoch_interruption(true)
        .compiler_inlining(wasmtime::Inlining::No)
        .gc_heap_initial_size(1 << 20)
        .async_stack_size(8 << 20)
        .max_wasm_stack(4 << 20)
        .ferroscript_quick_compiler(Some((
            wasmtime::OptLevel::None,
            wasmtime::RegallocAlgorithm::Backtracking,
        )));
    config
}

/// Stable engine presets shared by producers and embedders. Apply additional
/// settings before Engine::new only when producing a matching custom package.
#[derive(Clone, Copy, Debug)]
pub enum Profile {
    Cli,
    Browser,
}

pub fn engine_profile(profile: Profile) -> Config {
    match profile {
        Profile::Cli => cli_runtime_config(),
        Profile::Browser => bowser_runtime_config(),
    }
}

/// A runtime variant and JavaScript compilation settings to distribute.
#[derive(Clone, Copy)]
pub struct RuntimeTarget {
    pub variant: crate::units::Variant,
    pub options: crate::JavascriptOptions,
}
impl Default for RuntimeTarget {
    fn default() -> Self {
        Self {
            variant: crate::units::Variant::Script,
            options: Default::default(),
        }
    }
}

static DIRECTORY: OnceLock<PathBuf> = OnceLock::new();

/// Select a read-only distribution before the first runtime lookup. This takes
/// precedence over the environment and the executable-adjacent directory.
/// Existing runtime handles and modules are never invalidated.
pub fn set_precompiled_runtime_dir(directory: impl Into<PathBuf>) -> Result<()> {
    ensure!(
        PACKAGE.get().is_none(),
        "precompiled lookup already initialized"
    );
    DIRECTORY
        .set(directory.into())
        .map_err(|_| anyhow::anyhow!("precompiled directory already set"))
}

#[cfg(feature = "embed-precompiled-runtimes")]
mod embedded {
    include!(concat!(env!("OUT_DIR"), "/embedded_runtime.rs"));
}

#[cfg(feature = "embed-precompiled-runtimes")]
fn compressed_bytes(name: &str) -> Option<&'static [u8]> {
    embedded::ARTIFACTS
        .iter()
        .find(|(key, _)| *key == name)
        .map(|(_, bytes)| *bytes)
}

/// Decode into an atomic cache publication, then use only file-backed bytes.
/// The mutex bounds decoder memory and prevents same-process temporary races.
#[cfg(all(unix, feature = "embed-precompiled-runtimes"))]
pub(crate) fn embedded_file(name: &str) -> Option<crate::runtime_cache::FileStore> {
    embedded_file_as(name, name)
}

#[cfg(all(unix, feature = "embed-precompiled-runtimes"))]
fn embedded_file_as(source: &str, name: &str) -> Option<crate::runtime_cache::FileStore> {
    let compressed = compressed_bytes(source)?;
    let files = crate::runtime_cache::FileStore::open()?;
    if files.open_file(name, 2 << 30).is_some() {
        return Some(files);
    }
    static EXTRACTING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = EXTRACTING.lock().unwrap_or_else(|e| e.into_inner());
    if files.open_file(name, 2 << 30).is_none() {
        files
            .write_with(name, |out| {
                zstd::stream::copy_decode(compressed, out)?;
                Ok(())
            })
            .ok()?;
    }
    Some(files)
}

fn embedded_read(name: &str, limit: u64) -> Option<Vec<u8>> {
    #[cfg(feature = "embed-precompiled-runtimes")]
    {
        let compressed = compressed_bytes(name)?;
        #[cfg(unix)]
        {
            // Profile selection changes the index without changing runtime
            // source identity. Bind its private-cache name to actual contents.
            let cached = if name.ends_with(".json") {
                format!(
                    "runtime-embedded-index-{}.json",
                    crate::units::sha256(compressed)
                )
            } else {
                name.to_owned()
            };
            if let Some(files) = embedded_file_as(name, &cached) {
                return files.read(&cached, limit);
            }
        }
        cacheless_diagnostic();
        use std::io::Read;
        let mut bytes = Vec::new();
        zstd::stream::read::Decoder::new(compressed)
            .ok()?
            .take(limit + 1)
            .read_to_end(&mut bytes)
            .ok()?;
        return (bytes.len() as u64 <= limit).then_some(bytes);
    }
    #[cfg(not(feature = "embed-precompiled-runtimes"))]
    {
        let _ = (name, limit);
        None
    }
}

#[cfg(feature = "embed-precompiled-runtimes")]
fn cacheless_diagnostic() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        eprintln!("ferroscript: no writable runtime cache; decoding embedded artifacts in memory")
    });
}

pub(crate) const BUILD_ID: &str = env!("FERROSCRIPT_RUNTIME_BUILD_ID");
const INDEX_LIMIT: u64 = 1 << 20;
const MAX_KEYS: usize = 128;
const MAX_CANDIDATES: usize = 8;
pub(crate) type Index = BTreeMap<String, Vec<String>>;
pub(crate) fn index_name() -> String {
    format!("runtime-package-{BUILD_ID}.json")
}

#[cfg(unix)]
struct Package {
    files: crate::runtime_cache::FileStore,
    index: Index,
}
#[cfg(not(unix))]
struct Package;
static PACKAGE: OnceLock<Option<Package>> = OnceLock::new();

pub(crate) fn security_diagnostic(detail: impl std::fmt::Display) {
    static ONCE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if !ONCE.swap(true, std::sync::atomic::Ordering::Relaxed) {
        eprintln!("ferroscript: ignoring unsafe precompiled runtime: {detail}");
    }
}
fn incompatible(detail: impl std::fmt::Display) {
    static ONCE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if std::env::var_os("FERROSCRIPT_PRECOMPILED_DIAGNOSTICS").is_some()
        && !ONCE.swap(true, std::sync::atomic::Ordering::Relaxed)
    {
        eprintln!("ferroscript: precompiled runtime unavailable: {detail}");
    }
}

#[cfg(unix)]
fn package() -> Option<&'static Package> {
    PACKAGE
        .get_or_init(|| {
            let path = DIRECTORY
                .get()
                .cloned()
                .or_else(|| std::env::var_os("FERROSCRIPT_PRECOMPILED_DIR").map(PathBuf::from))
                .or_else(|| {
                    Some(
                        std::env::current_exe()
                            .ok()?
                            .parent()?
                            .join("ferroscript-runtimes"),
                    )
                })?;
            // An absent optional directory is the ordinary default case.
            match std::fs::symlink_metadata(&path) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
                Err(e) => {
                    security_diagnostic(e);
                    return None;
                }
                Ok(_) => {}
            }
            let files = match crate::runtime_cache::FileStore::distribution(&path, false) {
                Ok(files) => files,
                Err(error) => {
                    security_diagnostic(error);
                    return None;
                }
            };
            let index = files
                .read(&index_name(), INDEX_LIMIT)
                .and_then(|bytes| decode_index(&bytes))
                .unwrap_or_default();
            Some(Package { files, index })
        })
        .as_ref()
}
fn decode_index(bytes: &[u8]) -> Option<Index> {
    let index: Index = serde_json::from_slice(bytes).ok()?;
    if index.len() > MAX_KEYS
        || index.values().any(|names| {
            names.len() > MAX_CANDIDATES
                || names.iter().any(|name| {
                    !name.starts_with("runtime-package-")
                        || name.contains('/')
                        || !name.ends_with(".cwasm")
                })
        })
    {
        return None;
    }
    Some(index)
}

/// Map directly from a verified read-only fd. Never serialize or copy a hit
/// into the user's cache. Bounded candidate lists permit a native consumer to
/// use baseline artifacts even though its compatibility hash includes its ISA.
pub(crate) fn available() -> bool {
    #[cfg(unix)]
    {
        package().is_some() || cfg!(feature = "embed-precompiled-runtimes")
    }
    #[cfg(not(unix))]
    {
        cfg!(feature = "embed-precompiled-runtimes")
    }
}

pub(crate) fn module(engine: &Engine, key: &str) -> Option<Module> {
    #[cfg(unix)]
    if let Some(package) = package() {
        if let Some(module) = map_candidates(engine, &package.files, &package.index, key) {
            return Some(module);
        }
    }
    #[cfg(feature = "embed-precompiled-runtimes")]
    {
        static INDEX: OnceLock<Index> = OnceLock::new();
        let index = INDEX.get_or_init(|| {
            embedded_read(&index_name(), INDEX_LIMIT)
                .as_deref()
                .and_then(decode_index)
                .unwrap_or_default()
        });
        let compatible = embedded_compatible(engine, index);
        for name in index.get(key).into_iter().flatten() {
            if !compatible.iter().any(|suffix| name.ends_with(suffix)) {
                continue;
            }
            #[cfg(unix)]
            if let Some(files) = embedded_file(name) {
                if let Some(module) = crate::units::map_native(engine, &files, name) {
                    return Some(module);
                }
                incompatible(name);
                continue;
            }
            // Cacheless hosts have no file to map. This bounded, temporary
            // decompression is the only anonymous-native fallback.
            if let Some(bytes) = embedded_read(name, 2 << 30) {
                cacheless_diagnostic();
                // SAFETY: bytes come from the exact-source build-time producer.
                match unsafe { Module::deserialize(engine, &bytes) } {
                    Ok(module) => return Some(module),
                    Err(error) => incompatible(error),
                }
            }
        }
    }
    None
}
// Probe tiny engine/config artifacts before decompressing multi-MiB candidates.
// Retain only bounded hash/suffix metadata, never an Engine or Module root.
#[cfg(feature = "embed-precompiled-runtimes")]
fn embedded_compatible(engine: &Engine, index: &Index) -> std::sync::Arc<[String]> {
    type Match = (u64, std::sync::Arc<[String]>);
    static MATCHES: std::sync::Mutex<Vec<Match>> = std::sync::Mutex::new(Vec::new());
    let hash = crate::units::engine_hash(engine);
    let mut matches = MATCHES.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, suffixes)) = matches.iter().find(|(key, _)| *key == hash) {
        return suffixes.clone();
    }
    let mut suffixes = Vec::new();
    for name in index.get("compatibility").into_iter().flatten() {
        let compatible = embedded_probe(engine, name);
        if compatible {
            if let Some((_, suffix)) = name.rsplit_once('-') {
                suffixes.push(format!("-{suffix}"));
            }
        }
    }
    if suffixes.is_empty() {
        incompatible("no embedded engine configuration matches");
    }
    if matches.len() == 8 {
        matches.remove(0);
    }
    let suffixes: std::sync::Arc<[String]> = suffixes.into();
    matches.push((hash, suffixes.clone()));
    suffixes
}

#[cfg(feature = "embed-precompiled-runtimes")]
fn embedded_probe(engine: &Engine, name: &str) -> bool {
    #[cfg(unix)]
    if let Some(files) = embedded_file(name) {
        return crate::units::map_native(engine, &files, name).is_some();
    }
    embedded_read(name, 1 << 20).is_some_and(|bytes| {
        // SAFETY: exact-source build-time probe, only on cacheless hosts.
        unsafe { Module::deserialize(engine, &bytes) }.is_ok()
    })
}

#[cfg(unix)]
pub(crate) fn map_candidates(
    engine: &Engine,
    files: &crate::runtime_cache::FileStore,
    index: &Index,
    key: &str,
) -> Option<Module> {
    for name in index.get(key)? {
        let Some((file, _)) = files.open_file(name, 2 << 30) else {
            continue;
        };
        // SAFETY: directory and file ownership/modes were checked through
        // no-follow descriptors. Trusted publishers must atomically replace
        // files, never modify a mapped inode. Wasmtime checks config/CPU ABI.
        match unsafe { Module::deserialize_open_file(engine, file) } {
            Ok(module) => return Some(module),
            Err(error) => incompatible(error),
        }
    }
    None
}

#[cfg(unix)]
pub(crate) fn files() -> Option<&'static crate::runtime_cache::FileStore> {
    Some(&package()?.files)
}

pub(crate) fn read(name: &str, limit: u64) -> Option<Vec<u8>> {
    #[cfg(unix)]
    if let Some(files) = files() {
        if let Some(bytes) = files.read(name, limit) {
            return Some(bytes);
        }
    }
    embedded_read(name, limit)
}

/// Produce an atomic, bounded distribution for this exact engine. CPU targets
/// are selected on its Config using `configure_precompile_target`. Call again
/// with another engine to add a config/CPU variant to the same directory.
/// Every optional engine is included, even if no script uses it yet.
pub fn precompile_runtimes(
    engine: &Engine,
    out_dir: &Path,
    targets: &[RuntimeTarget],
) -> Result<()> {
    #[cfg(unix)]
    {
        ensure!(!targets.is_empty(), "select at least one runtime");
        std::fs::create_dir_all(out_dir).context("create precompiled output directory")?;
        let path = std::path::absolute(out_dir)?;
        let files = crate::runtime_cache::FileStore::distribution(&path, true)?;
        let mut index = files
            .read(&index_name(), INDEX_LIMIT)
            .and_then(|bytes| decode_index(&bytes))
            .unwrap_or_default();
        crate::units::precompile_distribution(engine, &files, &mut index, targets)?;
        publish(
            engine,
            &files,
            &mut index,
            "compatibility",
            b"\0asm\x01\0\0\0",
            false,
        )?;
        ensure!(index.len() <= MAX_KEYS, "too many runtime configurations");
        // Publish the index last, after all complete native files.
        files.write(&index_name(), &serde_json::to_vec(&index)?)
    }
    #[cfg(not(unix))]
    {
        let _ = (engine, out_dir, targets);
        anyhow::bail!("secure precompiled distributions currently require Unix")
    }
}

#[cfg(unix)]
pub(crate) fn publish(
    engine: &Engine,
    files: &crate::runtime_cache::FileStore,
    index: &mut Index,
    key: &str,
    wasm: &[u8],
    quick: bool,
) -> Result<()> {
    let name = format!(
        "runtime-package-{BUILD_ID}-{}-{:016x}.cwasm",
        crate::units::sha256(key.as_bytes()),
        crate::units::engine_hash(engine)
    );
    let mut builder = wasmtime::CodeBuilder::new(engine);
    builder
        .wasm_binary(wasm, None)
        .map_err(|e| anyhow::anyhow!("{e:#}"))?
        .ferroscript_quick(quick);
    let native = builder
        .compile_module_serialized()
        .map_err(|e| anyhow::anyhow!("{e:#}"))?;
    files.write(&name, &native)?;
    let candidates = index.entry(key.to_owned()).or_default();
    if !candidates.contains(&name) {
        ensure!(
            candidates.len() < MAX_CANDIDATES,
            "too many native candidates for {key}"
        );
        candidates.push(name);
    }
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::runtime_cache::FileStore;
    use std::os::unix::fs::{PermissionsExt, symlink};

    fn root(name: &str) -> PathBuf {
        let path = std::env::current_dir()
            .unwrap()
            .join("target")
            .join(format!("precompiled-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn precompiled_rejections_and_file_security() {
        let path = root("reject");
        let output = FileStore::distribution(&path, true).unwrap();
        let mut config = crate::runtime_config();
        configure_precompile_target(&mut config, PrecompileTarget::Baseline).unwrap();
        let baseline = Engine::new(&config).unwrap();
        let engine = Engine::new(&crate::runtime_config()).unwrap();
        let mut index = Index::new();
        publish(
            &baseline,
            &output,
            &mut index,
            "tiny",
            &wat::parse_str("(module (func (export \"answer\") (result i32) i32.const 42))")
                .unwrap(),
            false,
        )
        .unwrap();
        let files = FileStore::distribution(&path, false).unwrap();
        let module = map_candidates(&engine, &files, &index, "tiny").unwrap();
        let mut store = wasmtime::Store::new(&engine, ());
        let instance = wasmtime::Instance::new(&mut store, &module, &[]).unwrap();
        assert_eq!(
            instance
                .get_typed_func::<(), i32>(&mut store, "answer")
                .unwrap()
                .call(&mut store, ())
                .unwrap(),
            42
        );
        assert!(files.write("runtime-forbidden", b"no").is_err());
        let name = &index["tiny"][0];
        let mut wrong = crate::runtime_config();
        wrong.consume_fuel(true);
        assert!(map_candidates(&Engine::new(&wrong).unwrap(), &files, &index, "tiny").is_none());
        assert!(index.get("absent").is_none());
        std::fs::set_permissions(path.join(name), std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(map_candidates(&engine, &files, &index, "tiny").is_some());
        std::fs::set_permissions(path.join(name), std::fs::Permissions::from_mode(0o666)).unwrap();
        assert!(map_candidates(&engine, &files, &index, "tiny").is_none());
        std::fs::set_permissions(path.join(name), std::fs::Permissions::from_mode(0o600)).unwrap();
        output.write(name, b"corrupted header").unwrap();
        assert!(map_candidates(&engine, &files, &index, "tiny").is_none());
        // The caller's ordinary compilation fallback remains usable.
        assert!(Module::new(&engine, b"(module)").is_ok());
        std::fs::remove_file(path.join(name)).unwrap();
        symlink("elsewhere", path.join(name)).unwrap();
        assert!(files.open_file(name, 1024).is_none());
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o777)).unwrap();
        assert!(FileStore::distribution(&path, false).is_err());
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        let alias = path.with_extension("symlink");
        symlink(&path, &alias).unwrap();
        assert!(FileStore::distribution(&alias, false).is_err());
        std::fs::remove_file(alias).unwrap();
        std::fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn precompiled_index_is_bounded_and_paths_are_flat() {
        assert!(decode_index(br#"{"key":["../untrusted.cwasm"]}"#).is_none());
        let index: Index = [(
            "key".into(),
            vec!["runtime-package-a.cwasm".into(); MAX_CANDIDATES + 1],
        )]
        .into();
        assert!(decode_index(&serde_json::to_vec(&index).unwrap()).is_none());
    }
}
