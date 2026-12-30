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
        "--target x86-64-v2 and x86-64-v3 require an x86_64 host; use baseline or native on {}",
        std::env::consts::ARCH
    );
    config
        .target(env!("OFFSCRIPT_HOST_TRIPLE"))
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

/// The browser-embedding engine configuration (epoch interruption, quick
/// tier, small initial heap). Production embedders should pass
/// their own exact Config to `configure_precompile_target` and their Engine to
/// `precompile_runtimes`.
pub fn browser_runtime_config() -> Config {
    let mut config = crate::runtime_config();
    config
        .consume_fuel(false)
        .epoch_interruption(true)
        .compiler_inlining(wasmtime::Inlining::No)
        .gc_heap_initial_size(1 << 20)
        .async_stack_size(8 << 20)
        .max_wasm_stack(4 << 20)
        .offscript_quick_compiler(Some((
            wasmtime::OptLevel::None,
            wasmtime::RegallocAlgorithm::Backtracking,
        )));
    config
}

/// Stable engine presets shared by producers and embedders. Apply additional
/// settings before Engine::new only when producing a matching custom package.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Profile {
    /// Matches `offscript::runtime_config()` verbatim (8 MiB initial guest heap).
    Default,
    /// Matches ordinary CLI runs (16 MiB initial guest heap, fuel disabled).
    Cli,
    /// Matches CLI HTTP workers, including request deadline checks.
    #[cfg(feature = "http")]
    Http,
    /// Matches `browser_runtime_config()` (browser embedding).
    Browser,
}

impl std::str::FromStr for Profile {
    type Err = anyhow::Error;

    fn from_str(value: &str) -> Result<Self> {
        match value.trim() {
            "default" => Ok(Self::Default),
            "cli" => Ok(Self::Cli),
            #[cfg(feature = "http")]
            "http" => Ok(Self::Http),
            "bowser" | "browser" => Ok(Self::Browser),
            other => {
                let choices = if cfg!(feature = "http") { "default|cli|http|browser" } else { "default|cli|browser" };
                anyhow::bail!("unknown precompile config '{other}' (expected {choices})")
            }
        }
    }
}

pub fn engine_profile(profile: Profile) -> Config {
    match profile {
        Profile::Default => crate::runtime_config(),
        Profile::Cli => cli_runtime_config(),
        #[cfg(feature = "http")]
        Profile::Http => {
            let mut config = cli_runtime_config();
            config.epoch_interruption(true);
            config
        }
        Profile::Browser => browser_runtime_config(),
    }
}

/// A runtime variant and JavaScript compilation settings to distribute.
#[derive(Clone, Copy, Debug)]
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

impl RuntimeTarget {
    /// Parse a single runtime target spec such as `"script"`, `"default"`,
    /// `"script+host_fetch"`, `"script+host_fetch+node_compat"`,
    /// `"host_fetch+node_compat"`, or `"browser"`. Both `-` and `_` are
    /// accepted in option modifiers.
    pub fn parse(spec: &str) -> Result<Self> {
        let trimmed = spec.trim();
        ensure!(!trimmed.is_empty(), "empty runtime target specification");
        #[cfg(feature = "http")]
        if trimmed == "http" {
            return Ok(Self {
                variant: crate::units::Variant::Script,
                options: crate::http::guest::runtime_options(),
            });
        }
        let mut variant: Option<crate::units::Variant> = None;
        let mut options = crate::JavascriptOptions::default();
        for token in trimmed.split('+') {
            let token = token.trim();
            ensure!(!token.is_empty(), "empty token in runtime target '{spec}'");
            match token {
                "default" | "script" => {
                    ensure!(
                        variant.replace(crate::units::Variant::Script).is_none(),
                        "duplicate runtime variant in '{spec}'"
                    );
                }
                "browser" => {
                    ensure!(
                        variant.replace(crate::units::Variant::Browser).is_none(),
                        "duplicate runtime variant in '{spec}'"
                    );
                }
                "test262" => {
                    ensure!(
                        variant.replace(crate::units::Variant::Test262).is_none(),
                        "duplicate runtime variant in '{spec}'"
                    );
                }
                "host_fetch" | "host-fetch" => options.host_fetch = true,
                "node_compat" | "node-compat" => options.node_compat = true,
                "web_fetch_browser_rules"
                | "web-fetch-browser-rules"
                | "fetch_browser_rules"
                | "fetch-browser-rules" => options.web_fetch_browser_rules = true,
                other => anyhow::bail!(
                    "unknown runtime target token '{other}' in '{spec}' \
                     (expected script|browser|test262|default and/or +host_fetch|+node_compat|+web_fetch_browser_rules)"
                ),
            }
        }
        let variant = variant.unwrap_or(crate::units::Variant::Script);
        ensure!(
            !options.node_compat || variant == crate::units::Variant::Script,
            "node_compat is only supported with the script runtime variant (got '{spec}')"
        );
        Ok(Self { variant, options })
    }

    /// Canonical human-readable description matching `RuntimeTarget::parse`.
    pub fn describe(self) -> String {
        if self.options.http_guest {
            return "http".to_owned();
        }
        let mut out = match self.variant {
            crate::units::Variant::Script => String::from("script"),
            crate::units::Variant::Browser => String::from("browser"),
            crate::units::Variant::Test262 => String::from("test262"),
        };
        if self.options.host_fetch {
            out.push_str("+host_fetch");
        }
        if self.options.node_compat {
            out.push_str("+node_compat");
        }
        if self.options.web_fetch_browser_rules {
            out.push_str("+web_fetch_browser_rules");
        }
        out
    }
}

impl std::str::FromStr for RuntimeTarget {
    type Err = anyhow::Error;

    fn from_str(spec: &str) -> Result<Self> {
        Self::parse(spec)
    }
}

/// Parse a comma-separated list of [`RuntimeTarget`] specs, preserving order
/// and deduplicating identical `(variant, option_bits)` targets.
pub fn parse_runtime_targets(specs: &str) -> Result<Vec<RuntimeTarget>> {
    let mut targets = Vec::new();
    let mut seen = Vec::new();
    for item in specs.split(',') {
        let item = item.trim();
        if item.is_empty() {
            continue;
        }
        let target = RuntimeTarget::parse(item)?;
        let key = (target.variant, crate::units::option_bits(target.options));
        if !seen.contains(&key) {
            seen.push(key);
            targets.push(target);
        }
    }
    ensure!(
        !targets.is_empty(),
        "select at least one runtime target specification"
    );
    Ok(targets)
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
        eprintln!("offscript: no writable runtime cache; decoding embedded artifacts in memory")
    });
}

pub(crate) const BUILD_ID: &str = env!("OFFSCRIPT_RUNTIME_BUILD_ID");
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

#[cfg(unix)]
use crate::runtime_cache::security_diagnostic;
fn incompatible(detail: impl std::fmt::Display) {
    static ONCE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if std::env::var_os("OFFSCRIPT_PRECOMPILED_DIAGNOSTICS").is_some()
        && !ONCE.swap(true, std::sync::atomic::Ordering::Relaxed)
    {
        eprintln!("offscript: precompiled runtime unavailable: {detail}");
    }
}

#[cfg(unix)]
fn package() -> Option<&'static Package> {
    PACKAGE
        .get_or_init(|| {
            let path = DIRECTORY
                .get()
                .cloned()
                .or_else(|| std::env::var_os("OFFSCRIPT_PRECOMPILED_DIR").map(PathBuf::from))
                .or_else(|| {
                    Some(
                        std::env::current_exe()
                            .ok()?
                            .parent()?
                            .join("offscript-runtimes"),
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
    precompile_profile(engine, out_dir, targets, None)
}

/// Optional application-guided block-layout overlay for `offscript precompile`.
#[derive(Clone, Debug, Default)]
pub struct PrecompileTrainOptions {
    pub node_entry: Option<PathBuf>,
    pub paths: Option<String>,
    pub headers: Option<String>,
    pub rounds: Option<usize>,
}

impl PrecompileTrainOptions {
    pub fn has_overlay(&self) -> bool {
        self.node_entry.is_some()
    }
}

/// The bootstrap CLI knows which workload matches its engine configuration.
/// Custom embedder configurations keep the ordinary compilation path.
#[doc(hidden)]
pub fn precompile_profile(
    engine: &Engine,
    out_dir: &Path,
    targets: &[RuntimeTarget],
    profile: Option<Profile>,
) -> Result<()> {
    precompile_profile_with_options(
        engine,
        out_dir,
        targets,
        profile,
        &PrecompileTrainOptions::default(),
    )
}

#[doc(hidden)]
pub fn precompile_profile_with_options(
    engine: &Engine,
    out_dir: &Path,
    targets: &[RuntimeTarget],
    profile: Option<Profile>,
    train_options: &PrecompileTrainOptions,
) -> Result<()> {
    #[cfg(unix)]
    {
        ensure!(!targets.is_empty(), "select at least one runtime");
        if train_options.has_overlay() {
            let has_node_http = profile == Some(Profile::Http)
                && targets
                    .iter()
                    .any(|t| t.variant == crate::units::Variant::Script && t.options.node_compat && t.options.host_fetch);
            ensure!(
                has_node_http,
                "--train-node requires --config http with a script+host_fetch+node_compat runtime target"
            );
        }
        std::fs::create_dir_all(out_dir).context("create precompiled output directory")?;
        let path = std::path::absolute(out_dir)?;
        let files = crate::runtime_cache::FileStore::distribution(&path, true)?;
        let mut index = files
            .read(&index_name(), INDEX_LIMIT)
            .and_then(|bytes| decode_index(&bytes))
            .unwrap_or_default();
        crate::units::precompile_distribution_with_options(
            engine,
            &files,
            &mut index,
            targets,
            profile,
            train_options,
        )?;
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
        let _ = (engine, out_dir, targets, profile, train_options);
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
    publish_module(
        engine,
        files,
        index,
        key,
        wasm,
        quick,
        None,
        &PrecompileTrainOptions::default(),
    )
}

#[cfg(unix)]
fn compile_artifact(
    engine: &Engine,
    wasm: &[u8],
    quick: bool,
    runtime: Option<(Profile, RuntimeTarget)>,
    train_options: &PrecompileTrainOptions,
) -> Result<Vec<u8>> {
    #[cfg(all(
        feature = "probe-package-layout",
        not(feature = "embed-precompiled-runtimes")
    ))]
    if !quick
        && let Some((profile, target)) = runtime
        && let Some(native) =
            crate::runtime_layout::train_with_options(engine, profile, target, wasm, train_options)
                .with_context(|| format!("training {profile:?} {}", target.describe()))?
    {
        return Ok(native);
    }
    #[cfg(not(all(
        feature = "probe-package-layout",
        not(feature = "embed-precompiled-runtimes")
    )))]
    if !quick
        && runtime.is_some()
        && (train_options.has_overlay()
            || std::env::var_os("OFFSCRIPT_LAYOUT_TRAIN_NODE").is_some_and(|v| !v.is_empty())
            || std::env::var_os("OFFSCRIPT_LAYOUT_OVERLAY").is_some_and(|v| !v.is_empty()))
    {
        anyhow::bail!(
            "app-guided runtime layout training requires building offscript with --features probe-package-layout"
        );
    }
    #[cfg(not(all(
        feature = "probe-package-layout",
        not(feature = "embed-precompiled-runtimes")
    )))]
    let _ = train_options;
    wasmtime::CodeBuilder::new(engine)
        .wasm_binary(wasm, None)
        .and_then(|builder| {
            builder.offscript_quick(quick).offscript_assign_type_ids(runtime.is_some());
            builder.compile_module_serialized()
        })
        .map_err(|e| anyhow::anyhow!("{e:#}"))
}

#[cfg(unix)]
pub(crate) fn publish_module(
    engine: &Engine,
    files: &crate::runtime_cache::FileStore,
    index: &mut Index,
    key: &str,
    wasm: &[u8],
    quick: bool,
    runtime: Option<(Profile, RuntimeTarget)>,
    train_options: &PrecompileTrainOptions,
) -> Result<()> {
    let native = compile_artifact(engine, wasm, quick, runtime, train_options)?;
    // A trained runtime has the same source and compatibility keys as an
    // untrained one. Give different machine code distinct extraction paths.
    let digest = crate::units::sha256(if runtime.is_some() {
        &native
    } else {
        key.as_bytes()
    });
    let suffix = format!("-{:016x}.cwasm", crate::units::engine_hash(engine));
    let name = format!("runtime-package-{BUILD_ID}-{digest}{suffix}");
    files.write(&name, &native)?;
    let candidates = index.entry(key.to_owned()).or_default();
    if let Some(candidate) = candidates.iter_mut().find(|old| old.ends_with(&suffix)) {
        *candidate = name;
    } else {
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
    fn replacing_a_runtime_keeps_other_engine_candidates() {
        let path = root("replace");
        let files = FileStore::distribution(&path, true).unwrap();
        let engine = Engine::new(&crate::runtime_config()).unwrap();
        let mut index = Index::new();
        let other = "runtime-package-other-ffffffffffffffff.cwasm".to_owned();
        index.insert("runtime".to_owned(), vec![other.clone()]);
        let mut names = Vec::new();
        for value in [1, 2, 2] {
            let wasm =
                wat::parse_str(format!("(module (func (result i32) i32.const {value}))")).unwrap();
            publish_module(
                &engine,
                &files,
                &mut index,
                "runtime",
                &wasm,
                false,
                Some((Profile::Default, RuntimeTarget::default())),
                &PrecompileTrainOptions::default(),
            )
            .unwrap();
            let entries = &index["runtime"];
            assert_eq!(entries.len(), 2);
            assert_eq!(entries[0], other);
            names.push(entries[1].clone());
        }
        assert_ne!(names[0], names[1]);
        assert_eq!(names[1], names[2]);
        std::fs::remove_dir_all(path).unwrap();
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

    #[test]
    fn parse_profile_and_runtime_targets() {
        assert_eq!("default".parse::<Profile>().unwrap(), Profile::Default);
        assert_eq!("cli".parse::<Profile>().unwrap(), Profile::Cli);
        assert_eq!("bowser".parse::<Profile>().unwrap(), Profile::Browser);
        assert_eq!("browser".parse::<Profile>().unwrap(), Profile::Browser);
        assert!("unknown".parse::<Profile>().is_err());

        #[cfg(feature = "http")]
        {
            let http = RuntimeTarget::parse("http").unwrap();
            assert_eq!(http.describe(), "http");
            assert!(http.options.http_guest);
            assert_ne!(crate::units::option_bits(http.options),
                crate::units::option_bits(Default::default()));
            let profile = engine_profile("http".parse().unwrap());
            let runtime = crate::http::prepared::engine_with_gc_heap(Some(CLI_INITIAL_HEAP)).unwrap();
            assert_eq!(crate::units::engine_hash(&Engine::new(&profile).unwrap()),
                crate::units::engine_hash(&runtime));
        }

        // Profile::Default must match offscript::runtime_config() verbatim.
        let default_engine = Engine::new(&engine_profile(Profile::Default)).unwrap();
        let raw_engine = Engine::new(&crate::runtime_config()).unwrap();
        assert_eq!(
            crate::units::engine_hash(&default_engine),
            crate::units::engine_hash(&raw_engine),
        );

        let default_t = RuntimeTarget::parse("default").unwrap();
        assert_eq!(default_t.variant, crate::units::Variant::Script);
        assert!(!default_t.options.host_fetch && !default_t.options.node_compat);
        assert_eq!(default_t.describe(), "script");

        let hf = RuntimeTarget::parse("script+host-fetch").unwrap();
        assert_eq!(hf.variant, crate::units::Variant::Script);
        assert!(hf.options.host_fetch && !hf.options.node_compat);
        assert_eq!(hf.describe(), "script+host_fetch");

        let both = RuntimeTarget::parse("host_fetch+node_compat").unwrap();
        assert_eq!(both.variant, crate::units::Variant::Script);
        assert!(both.options.host_fetch && both.options.node_compat);
        assert_eq!(both.describe(), "script+host_fetch+node_compat");

        let browser = RuntimeTarget::parse("browser+fetch-browser-rules").unwrap();
        assert_eq!(browser.variant, crate::units::Variant::Browser);
        assert!(browser.options.web_fetch_browser_rules);
        assert_eq!(browser.describe(), "browser+web_fetch_browser_rules");

        // Comma-separated parsing deduplicates equivalent spellings while keeping order.
        let parsed =
            parse_runtime_targets("script+host_fetch, host-fetch, script+host_fetch+node_compat")
                .unwrap();
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].describe(), "script+host_fetch");
        assert_eq!(parsed[1].describe(), "script+host_fetch+node_compat");

        for invalid in [
            "",
            "   ",
            "script+",
            "+host_fetch",
            "script+browser",
            "browser+node_compat",
            "test262+node_compat",
            "script+bogus_flag",
        ] {
            assert!(RuntimeTarget::parse(invalid).is_err(), "expected error for {invalid:?}");
        }
        assert!(parse_runtime_targets(" , ").is_err());
    }
}
