//! Standalone executables: `offscript compile --standalone`.
//!
//! A standalone executable is an Offscript runner (this executable, or a
//! release build for another target) followed by one appended bundle:
//!
//! ```text
//! [runner][zstd .cwasm][zstd .wasm][zstd custom sections][zstd native imports][metadata JSON][48-byte trailer]
//! ```
//!
//! The `.cwasm` is the program's Wasmtime native code for the chosen target;
//! only a host with a compiler needs the portable `.wasm` for fallback
//! when the native image does not fit the machine or engine. The custom
//! sections carry the program's script names and, with `--embed-source`, its
//! text, which the native code does not keep.
//!
//! The fixed trailer at the very end of the file locates the metadata. Every
//! run of every Offscript executable reads those 48 bytes once, so detection
//! is one open, one seek and one read with no allocation, and the trailer is
//! only accepted when its offsets are consistent and the metadata's SHA-256
//! matches, so a plain executable never looks like a bundle.
//!
//! On Apple Silicon the kernel kills a Mach-O executable with bytes outside
//! its `__LINKEDIT` segment or a stale code signature, so a Mach-O runner's
//! signature is removed, `__LINKEDIT` is extended over the bundle, and on
//! macOS the result is signed ad hoc. `codesign` then places its signature
//! after the trailer; detection on macOS looks just before the signature.
//!
//! Startup decodes the native code once into the private cache (or, without
//! one, into a sealed memfd on Linux) and maps it from there, so it is never
//! held twice in memory.

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use wasmtime::{Engine, Module};
#[cfg(not(offscript_compact))]
use wasmtime::Config;

/// Size of the fixed trailer at the end of a standalone executable.
pub const TRAILER_LEN: usize = 48;
const MAGIC: [u8; 16] = *b"OFFSCRIPT_EXE_01";
/// Largest metadata record a trailer may describe.
pub const METADATA_LIMIT: u64 = 64 << 10;
/// Largest decoded `.cwasm`, `.wasm` or custom-section payload.
const DECODED_LIMIT: u64 = 2 << 30;
/// `codesign` aligns its signature; the trailer ends at most this many bytes
/// before it.
const SIGNATURE_PADDING: usize = 64;
/// zstd level for the bundle: within 10% of level 19's size on native code
/// at a small fraction of its time, so `compile --standalone` stays quick.
const COMPRESSION_LEVEL: i32 = 9;
const FORMAT_VERSION: u32 = 1;

/// The program's runtime: a script run once, or an HTTP application.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Runtime {
    Script,
    Http,
}

/// What the bundle holds and where, as JSON before the trailer. Offsets are
/// absolute file offsets; `*_len` are compressed and `*_size` decoded sizes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Metadata {
    pub version: u32,
    pub runtime: Runtime,
    pub target_triple: String,
    pub program_name: String,
    pub node_compat: bool,
    pub embed_source: bool,
    /// Present for an HTTP image compiled with a nondefault heap.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub http_initial_heap: Option<u64>,
    pub cwasm_sha256: String,
    pub cwasm_offset: u64,
    pub cwasm_len: u64,
    pub cwasm_size: u64,
    pub wasm_sha256: String,
    pub wasm_offset: u64,
    pub wasm_len: u64,
    pub wasm_size: u64,
    /// A Wasm module of only the program's `offscript.*` custom sections
    /// (script names, embedded text); 0 bytes when it has none.
    #[serde(default)]
    pub sections_sha256: String,
    #[serde(default)]
    pub sections_offset: u64,
    #[serde(default)]
    pub sections_len: u64,
    #[serde(default)]
    pub sections_size: u64,
    /// Native images of statically imported core modules. Kept separate
    /// from program-controlled Wasm data and custom sections.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub imports: Option<ImportPart>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ImportPart {
    sha256: String,
    offset: u64,
    len: u64,
    size: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Trailer {
    bundle_start: u64,
    meta_offset: u64,
    meta_len: u64,
    meta_prefix: [u8; 8],
}

impl Trailer {
    fn encode(&self) -> [u8; TRAILER_LEN] {
        let mut bytes = [0; TRAILER_LEN];
        bytes[..8].copy_from_slice(&self.bundle_start.to_le_bytes());
        bytes[8..16].copy_from_slice(&self.meta_offset.to_le_bytes());
        bytes[16..24].copy_from_slice(&self.meta_len.to_le_bytes());
        bytes[24..32].copy_from_slice(&self.meta_prefix);
        bytes[32..].copy_from_slice(&MAGIC);
        bytes
    }

    /// The trailer in `bytes`, which end at file offset `end`, when its magic
    /// and offsets are consistent (the metadata ends where the trailer starts).
    fn decode(bytes: &[u8; TRAILER_LEN], end: u64) -> Option<Self> {
        if bytes[32..] != MAGIC {
            return None;
        }
        let word = |at: usize| u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap());
        let trailer = Self {
            bundle_start: word(0),
            meta_offset: word(8),
            meta_len: word(16),
            meta_prefix: bytes[24..32].try_into().unwrap(),
        };
        (trailer.bundle_start > 0
            && trailer.meta_offset >= trailer.bundle_start
            && trailer.meta_len <= METADATA_LIMIT
            && trailer.meta_offset.checked_add(trailer.meta_len) == end.checked_sub(TRAILER_LEN as u64))
        .then_some(trailer)
    }
}

fn meta_prefix(meta: &[u8]) -> [u8; 8] {
    Sha256::digest(meta)[..8].try_into().unwrap()
}

/// The trailer of an executable image held in memory and the offset just
/// past it: at the end, or (a signed Mach-O) just before the signature.
fn locate(bytes: &[u8]) -> Option<(Trailer, u64)> {
    if let Some(trailer) = trailer_ending_at(bytes, bytes.len()) {
        return Some((trailer, bytes.len() as u64));
    }
    let signature = usize::try_from(macho::Layout::parse(bytes).ok()??.signature?.dataoff).ok()?;
    trailer_ending_near(bytes, signature)
}

/// A trailer (with matching metadata) that ends at `end`.
fn trailer_ending_at(bytes: &[u8], end: usize) -> Option<Trailer> {
    let start = end.checked_sub(TRAILER_LEN)?;
    let trailer = Trailer::decode(bytes.get(start..end)?.try_into().ok()?, end as u64)?;
    let meta = bytes.get(usize::try_from(trailer.meta_offset).ok()?..start)?;
    (meta_prefix(meta) == trailer.meta_prefix).then_some(trailer)
}

/// A trailer that ends at `end` or up to `codesign`'s alignment before it.
fn trailer_ending_near(bytes: &[u8], end: usize) -> Option<(Trailer, u64)> {
    (end.saturating_sub(SIGNATURE_PADDING)..=end)
        .rev()
        .find_map(|end| trailer_ending_at(bytes, end).map(|trailer| (trailer, end as u64)))
}

/// Where the standalone bundle appended to an executable image starts, if it
/// carries one.
pub fn bundle_start(bytes: &[u8]) -> Option<u64> {
    locate(bytes).map(|(trailer, _)| trailer.bundle_start)
}

// ---------------------------------------------------------------------------
// Targets

/// The machine a standalone executable runs on.
#[derive(Clone, Copy, Debug)]
#[cfg(not(offscript_compact))]
pub enum StandaloneTarget {
    /// This executable's own target triple, with a CPU preset.
    Host(crate::PrecompileTarget),
    /// An explicit runner triple, at its conservative CPU baseline.
    Triple(&'static str),
}

const LINUX_X64: &str = "x86_64-unknown-linux-musl";
const LINUX_ARM64: &str = "aarch64-unknown-linux-musl";
const MACOS_ARM64: &str = "aarch64-apple-darwin";
const GNU_X64: &str = "x86_64-unknown-linux-gnu";
const GNU_ARM64: &str = "aarch64-unknown-linux-gnu";

/// The targets for which GitHub Releases provides standalone runners.
pub const TRIPLES: [&str; 3] = [LINUX_X64, LINUX_ARM64, MACOS_ARM64];

#[cfg(not(offscript_compact))]
impl StandaloneTarget {
    /// `baseline`, `x86-64-v2`, `x86-64-v3`, `native`, a triple of
    /// [`TRIPLES`], or an alias (`linux-x64`, `linux-arm64`, `macos-arm64`, ...).
    /// Exact GNU triples are still available with matching local runners.
    pub fn parse(name: &str) -> Result<Self> {
        use crate::PrecompileTarget as Cpu;
        Ok(match name {
            "baseline" => Self::Host(Cpu::Baseline),
            "x86-64-v2" => Self::Host(Cpu::X86_64V2),
            "x86-64-v3" => Self::Host(Cpu::X86_64V3),
            "native" => Self::Host(Cpu::Native),
            LINUX_X64 | "linux-x86_64" | "linux-x64" => Self::Triple(LINUX_X64),
            LINUX_ARM64 | "linux-aarch64" | "linux-arm64" => Self::Triple(LINUX_ARM64),
            MACOS_ARM64 | "macos-aarch64" | "macos-arm64" | "darwin-arm64" => Self::Triple(MACOS_ARM64),
            GNU_X64 => Self::Triple(GNU_X64),
            GNU_ARM64 => Self::Triple(GNU_ARM64),
            _ => bail!(
                "unknown --target {name}; expected baseline, x86-64-v2, x86-64-v3, native, \
                 {LINUX_X64} (linux-x64), {LINUX_ARM64} (linux-arm64) or {MACOS_ARM64} (macos-arm64). \
                 Use {GNU_X64} or {GNU_ARM64} with a local GNU runner"
            ),
        })
    }

    pub fn triple(&self) -> &'static str {
        match self {
            Self::Host(_) => env!("OFFSCRIPT_HOST_TRIPLE"),
            Self::Triple(triple) => triple,
        }
    }

    /// Whether this executable can serve as the runner. A GNU executable
    /// cannot provide the static runner promised by a Linux release alias.
    pub fn is_host(&self) -> bool {
        self.triple() == env!("OFFSCRIPT_HOST_TRIPLE")
    }

    /// Point `config` (already configured as the runtime engine will be)
    /// at this target. Explicit targets disable host CPU feature inference.
    pub fn configure(&self, config: &mut Config) -> Result<()> {
        match *self {
            Self::Host(cpu) => crate::configure_precompile_target(config, cpu),
            Self::Triple(triple) => {
                config.target(triple).map_err(|e| anyhow::anyhow!("{e:#}"))?;
                if triple.starts_with("x86_64") {
                    // x86-64-v2, as `PrecompileTarget::Baseline` on x86_64.
                    for flag in ["has_sse3", "has_ssse3", "has_sse41", "has_sse42", "has_popcnt", "has_cmpxchg16b"] {
                        // SAFETY: an ISA requirement for the chosen CPU
                        // baseline, checked when the code is loaded.
                        unsafe {
                            config.cranelift_flag_enable(flag);
                        }
                    }
                }
                Ok(())
            }
        }
    }
}

/// The engine configuration a standalone executable runs `runtime` with:
/// the CLI's for scripts (`run`), `serve`'s for HTTP applications.
#[cfg(not(offscript_compact))]
fn runtime_config(runtime: Runtime) -> Config {
    match runtime {
        Runtime::Script => crate::precompiled::cli_runtime_config(),
        Runtime::Http => {
            let mut config = crate::runtime_config();
            config.epoch_interruption(true).gc_heap_initial_size(HTTP_INITIAL_HEAP);
            config
        }
    }
}

/// `serve`'s default initial GC heap per session.
const HTTP_INITIAL_HEAP: u64 = 2 << 20;

/// The configuration that compiles native code for `target` that the
/// standalone runtime's engine loads.
#[cfg(not(offscript_compact))]
pub fn precompile_config(runtime: Runtime, target: &StandaloneTarget) -> Result<Config> {
    let mut config = runtime_config(runtime);
    target.configure(&mut config)?;
    Ok(config)
}

/// Compile `wasm` to serialized native code (`.cwasm`) for `target`.
#[cfg(not(offscript_compact))]
pub fn precompile(wasm: &[u8], runtime: Runtime, target: &StandaloneTarget) -> Result<Vec<u8>> {
    Ok(precompile_program(wasm, runtime, target, &Default::default())?.0)
}

/// Only Offscript's compiler can construct this native executable payload.
#[derive(Default)]
pub struct NativeImports {
    payload: Vec<u8>,
    http_initial_heap: Option<u64>,
}

/// Compile the program and its imported core modules for exactly the same
/// engine configuration. Distinct paths can share code but never instances.
#[cfg(not(offscript_compact))]
pub fn precompile_program(wasm: &[u8], runtime: Runtime, target: &StandaloneTarget, imports: &crate::module_bundle::WasmImports) -> Result<(Vec<u8>, NativeImports)> {
    precompile_program_with_heap(wasm, runtime, target, imports, None)
}

/// Wasmtime verifies the initial heap setting when loading an image. Keep
/// that setting with the compiled images so the server can use them directly.
#[cfg(not(offscript_compact))]
pub fn precompile_program_with_heap(
    wasm: &[u8], runtime: Runtime, target: &StandaloneTarget,
    imports: &crate::module_bundle::WasmImports, http_initial_heap: Option<u64>,
) -> Result<(Vec<u8>, NativeImports)> {
    let mut config = precompile_config(runtime, target)?;
    if let Some(heap) = http_initial_heap {
        ensure!(runtime == Runtime::Http && heap > 0, "expected a positive HTTP heap size");
        config.gc_heap_initial_size(heap);
    }
    let engine = Engine::new(&config).map_err(|e| anyhow::anyhow!("{e:#}"))?;
    let types = crate::units::hold_runtime_types(&engine, wasm);
    let main = engine.precompile_module(wasm).map_err(|e| anyhow::anyhow!("{e:#}"))?;
    drop(types);
    let mut images = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut adapters = std::collections::HashSet::new();
    for (path, bytes) in &imports.files {
        let digest: [u8; 32] = Sha256::digest(bytes).into();
        if !seen.insert(digest) {
            continue;
        }
        let image = crate::web_assembly::precompile_import(&engine, bytes, digest, &mut adapters)
            .with_context(|| format!("precompiling {}", path.display()))?;
        ensure!((images.len() + 4 + image.len()) as u64 <= DECODED_LIMIT, "native import payload too large");
        images.extend_from_slice(&u32::try_from(image.len())?.to_le_bytes());
        images.extend_from_slice(&image);
    }
    Ok((main, NativeImports { payload: images, http_initial_heap }))
}

// ---------------------------------------------------------------------------
// Runners

/// The executable a standalone program for `target` is appended to, with any
/// earlier bundle (and Mach-O signature) still attached: `runner` when given,
/// this executable for its own triple, else a release build of this version
/// from `$OFFSCRIPT_RUNNER_DIR`, the cache, or GitHub. A download needs the
/// user's approval: see [`runner_bytes_with_approval`].
#[cfg(not(offscript_compact))]
pub fn runner_bytes(target: &StandaloneTarget, runner: Option<&Path>) -> Result<Vec<u8>> {
    runner_bytes_with_approval(target, runner, false)
}

/// Locate the trusted CLI whose directory also contains its runtime files.
#[cfg(not(offscript_compact))]
pub fn runner_path_with_approval(target: &StandaloneTarget, runner: Option<&Path>, approve_download: bool) -> Result<PathBuf> {
    match runner {
        Some(path) => Ok(path.to_owned()),
        None if target.is_host() => std::env::current_exe().context("locating this executable"),
        None => cross_runner(target.triple(), approve_download),
    }
}

/// [`runner_bytes`], where `approve_download` (`compile --yes`) allows a
/// download from GitHub without asking. Otherwise an interactive terminal is
/// asked first, and a non-interactive caller gets an error naming the URL.
#[cfg(not(offscript_compact))]
pub fn runner_bytes_with_approval(target: &StandaloneTarget, runner: Option<&Path>, approve_download: bool) -> Result<Vec<u8>> {
    let path = runner_path_with_approval(target, runner, approve_download)?;
    let bytes = std::fs::read(&path).with_context(|| format!("reading runner {}", path.display()))?;
    validate_runner(target, &path, &bytes)?;
    Ok(bytes)
}

/// Linux release aliases must select a static image of the right architecture
/// whether the bytes came from a target CLI or one of its runtime files.
#[cfg(not(offscript_compact))]
pub fn validate_runner(target: &StandaloneTarget, path: &Path, bytes: &[u8]) -> Result<()> {
    if let StandaloneTarget::Triple(LINUX_X64 | LINUX_ARM64) = *target {
        let machine = if target.triple() == LINUX_X64 { 62 } else { 183 }; // EM_X86_64 or EM_AARCH64
        ensure!(
            static_linux_runner(bytes, machine),
            "expected a static {} executable at {}. Use --runner with the matching release binary",
            target.triple(), path.display()
        );
    }
    Ok(())
}

// Check supplied runners without executing them. A static PIE can contain
// PT_DYNAMIC for relocations. It must have neither PT_INTERP nor DT_NEEDED.
fn static_linux_runner(bytes: &[u8], machine: u16) -> bool {
    const PH_SIZE: usize = 56;
    let Some(header) = bytes.get(..64) else { return false };
    let half = |at: usize| u16::from_le_bytes([header[at], header[at + 1]]);
    let offset = |part: &[u8], at: usize| u64::from_le_bytes(part[at..at + 8].try_into().unwrap());
    if !header.starts_with(b"\x7fELF\x02\x01") // ELF64, little endian
        || !matches!(half(16), 2 | 3) // ET_EXEC or ET_DYN
        || half(18) != machine
        || usize::from(half(54)) != PH_SIZE
    {
        return false;
    }
    let region = |start: u64, len: u64| -> Option<&[u8]> {
        bytes.get(usize::try_from(start).ok()?..)?.get(..usize::try_from(len).ok()?)
    };
    let Some(headers) = region(offset(header, 32), u64::from(half(56)) * PH_SIZE as u64) else { return false };
    let mut loadable = false;
    let mut has_dynamic = false;
    for ph in headers.chunks_exact(PH_SIZE) {
        match u32::from_le_bytes(ph[..4].try_into().unwrap()) {
            1 => loadable = true, // PT_LOAD
            2 => { // PT_DYNAMIC
                if has_dynamic { return false; }
                has_dynamic = true;
                let Some(dynamic) = region(offset(ph, 8), offset(ph, 32)) else { return false };
                if !dynamic.len().is_multiple_of(16)
                    || dynamic.chunks_exact(16).any(|entry| offset(entry, 0) == 1)
                {
                    return false;
                }
            }
            3 => return false, // PT_INTERP
            _ => {}
        }
    }
    loadable
}

fn cross_runner(triple: &str, approve_download: bool) -> Result<PathBuf> {
    let version = env!("CARGO_PKG_VERSION");
    if let Some(directory) = std::env::var_os("OFFSCRIPT_RUNNER_DIR").filter(|d| !d.is_empty()) {
        let path = PathBuf::from(directory).join(format!("offscript-{triple}"));
        if path.is_file() {
            return Ok(path);
        }
    }
    let cached = crate::cache_dir::root().map(|root| root.join("runners").join(format!("v{version}-{triple}")));
    if let Some(path) = cached.as_ref().map(|directory| directory.join("offscript")).filter(|path| path.is_file()) {
        return Ok(path);
    }
    let help = format!(
        "pass --runner /path/to/offscript-{triple} (an Offscript {version} executable for {triple}), \
         or place it at $OFFSCRIPT_RUNNER_DIR/offscript-{triple}"
    );
    if !TRIPLES.contains(&triple) {
        bail!("no release runner for {triple}. Use linux-x64 or linux-arm64 for static Linux output, or {help}");
    }
    if std::env::var("OFFSCRIPT_OFFLINE").as_deref() == Ok("1") {
        bail!("no runner for {triple} (OFFSCRIPT_OFFLINE=1); {help}");
    }
    let directory = cached.with_context(|| format!("no runner for {triple} and no cache directory; {help}"))?;
    if !approve_download {
        use std::io::IsTerminal;
        let interactive = std::io::stdin().is_terminal() && std::io::stderr().is_terminal();
        confirm_download(triple, interactive, &mut std::io::stdin().lock(), &mut std::io::stderr())?;
    }
    download_runner(triple, &directory).with_context(|| format!("no runner for {triple}; {help}"))
}

/// The release archive of this version's runner for `triple`.
fn runner_url(triple: &str) -> (String, String) {
    let version = env!("CARGO_PKG_VERSION");
    let name = format!("offscript-v{version}-{triple}");
    let url = format!("https://github.com/jeromegn/offscript/releases/download/v{version}/{name}.tar.gz");
    (name, url)
}

/// Ask before downloading the runner for `triple`: an error when `interactive`
/// is false (no terminal to ask on), or unless the answer read from `input`
/// is y or yes.
fn confirm_download(triple: &str, interactive: bool, input: &mut impl std::io::BufRead, prompt: &mut impl Write) -> Result<()> {
    let version = env!("CARGO_PKG_VERSION");
    let (_, url) = runner_url(triple);
    ensure!(
        interactive,
        "no cached runner for {triple} in non-interactive mode; pass --runner /path/to/offscript-{triple}, \
         set $OFFSCRIPT_RUNNER_DIR, or pass --yes to download {url}"
    );
    write!(prompt, "Download Offscript v{version} runner for {triple} from GitHub Releases ({url})? [y/N] ")?;
    prompt.flush()?;
    let mut answer = String::new();
    input.read_line(&mut answer).context("reading the answer")?;
    let answer = answer.trim().to_ascii_lowercase();
    ensure!(
        answer == "y" || answer == "yes",
        "download cancelled; pass --runner /path/to/offscript-{triple} or set $OFFSCRIPT_RUNNER_DIR"
    );
    Ok(())
}

/// Fetch this version's release archive for `triple`, check it against its
/// published SHA-256, and keep its executable in `directory`.
fn download_runner(triple: &str, directory: &Path) -> Result<PathBuf> {
    let (name, url) = runner_url(triple);
    std::fs::create_dir_all(directory)?;
    let scratch = directory.join(format!(".download-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&scratch);
    std::fs::create_dir(&scratch)?;
    let result = (|| -> Result<PathBuf> {
        let archive = scratch.join("runner.tar.gz");
        let checksum = scratch.join("runner.tar.gz.sha256");
        for (url, out) in [(url.clone(), &archive), (format!("{url}.sha256"), &checksum)] {
            eprintln!("Downloading {url}");
            let status = std::process::Command::new("curl")
                .args(["-fsSL", "--proto", "=https", "-o"])
                .arg(out)
                .arg(&url)
                .status()
                .context("running curl")?;
            ensure!(status.success(), "downloading {url} failed");
        }
        let expected = std::fs::read_to_string(&checksum)?;
        let expected = expected.split_whitespace().next().context("empty checksum file")?;
        // Stream the archive so downloading a runner doesn't add its whole
        // compressed size to the resident compiler and native code.
        let mut hash = Sha256::new();
        std::io::copy(&mut File::open(&archive)?, &mut hash)?;
        let actual = format!("{:x}", hash.finalize());
        ensure!(expected.eq_ignore_ascii_case(&actual), "checksum mismatch for {url}");
        let status = std::process::Command::new("tar")
            .arg("-xzf")
            .arg(&archive)
            .arg("-C")
            .arg(&scratch)
            .arg(&name)
            .status()
            .context("running tar")?;
        ensure!(status.success(), "extracting {name}/offscript failed");
        install_runner_files(&scratch.join(&name), directory)
    })();
    let _ = std::fs::remove_dir_all(&scratch);
    result
}

/// Runtime files that a release archive may ship beside its CLI.
const RUNNER_FILES: [&str; 4] =
    ["offscript-runner-script", "offscript-runner-http", "offscript-runner-http-crypto", "offscript-runner-node"];

// Publish the CLI last. Older archives lack some or all runtime files, and a
// stale one cannot match a different build's pinned fingerprint.
fn install_runner_files(source: &Path, directory: &Path) -> Result<PathBuf> {
    for file in RUNNER_FILES {
        let path = source.join(file);
        if path.is_file() {
            std::fs::rename(&path, directory.join(file))?;
        }
    }
    let path = directory.join("offscript");
    std::fs::rename(source.join("offscript"), &path)?;
    Ok(path)
}

/// `runner` without an earlier standalone bundle or a Mach-O code signature,
/// and the Mach-O `__LINKEDIT` to extend over the new bundle.
fn prepare_runner(mut runner: Vec<u8>) -> Result<(Vec<u8>, Option<macho::Linkedit>)> {
    let Some(layout) = macho::Layout::parse(&runner)? else {
        if let Some((trailer, _)) = locate(&runner) {
            runner.truncate(trailer.bundle_start as usize);
        }
        return Ok((runner, None));
    };
    let linkedit = macho::strip(&mut runner, layout)?;
    Ok((runner, Some(linkedit)))
}

// ---------------------------------------------------------------------------
// Writing

/// A compiled program to bundle with a runner.
pub struct Program<'a> {
    pub runtime: Runtime,
    pub target_triple: &'a str,
    /// Shown as `process.argv[1]`: the input file's name.
    pub program_name: &'a str,
    pub node_compat: bool,
    pub embed_source: bool,
    pub wasm: &'a [u8],
    pub cwasm: &'a [u8],
}

/// Sizes of a written standalone executable.
#[derive(Debug)]
pub struct Written {
    pub runner_bytes: u64,
    pub cwasm_bytes: u64,
    pub wasm_bytes: u64,
    pub total_bytes: u64,
}

struct Counting<W> {
    inner: W,
    count: u64,
}
impl<W: Write> Write for Counting<W> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let written = self.inner.write(bytes)?;
        self.count += written as u64;
        Ok(written)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

/// The program's `offscript.*` custom sections (script names and embedded
/// text) as a Wasm module of their own, or nothing when it has none.
fn custom_sections(wasm: &[u8]) -> Vec<u8> {
    fn leb(bytes: &[u8], at: &mut usize) -> Option<u64> {
        let mut value = 0u64;
        for shift in (0..64).step_by(7) {
            let byte = *bytes.get(*at)?;
            *at += 1;
            value |= u64::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Some(value);
            }
        }
        None
    }
    let mut out = Vec::new();
    let mut at = 8;
    while at < wasm.len() {
        let start = at;
        let id = wasm[at];
        at += 1;
        let Some(end) = leb(wasm, &mut at).and_then(|size| at.checked_add(usize::try_from(size).ok()?)).filter(|&end| end <= wasm.len())
        else {
            break;
        };
        if id == 0 {
            let mut name_at = at;
            let name = leb(wasm, &mut name_at)
                .and_then(|len| wasm.get(name_at..name_at.checked_add(usize::try_from(len).ok()?)?));
            if name.is_some_and(|name| name.starts_with(b"offscript.")) {
                if out.is_empty() {
                    out.extend_from_slice(b"\0asm\x01\0\0\0");
                }
                out.extend_from_slice(&wasm[start..end]);
            }
        }
        at = end;
    }
    out
}

/// Write `runner` with `program` appended to `output`, atomically and
/// executable. A Mach-O runner's `__LINKEDIT` covers the bundle, and on
/// macOS the result is signed ad hoc before it replaces `output`.
pub fn write_executable(output: &Path, runner: Vec<u8>, program: &Program<'_>) -> Result<Written> {
    write(output, runner, program, cfg!(target_os = "macos"))
}

/// `write_executable`, signing a Mach-O for macOS when `sign` is set.
fn write(output: &Path, runner: Vec<u8>, program: &Program<'_>, sign: bool) -> Result<Written> {
    write_bundle(output, runner, program, sign, &NativeImports::default(), true)
}

/// As `write_executable`, with the native dependencies of `precompile_program`.
pub fn write_executable_with_imports(output: &Path, runner: Vec<u8>, program: &Program<'_>, imports: &NativeImports) -> Result<Written> {
    write_bundle(output, runner, program, cfg!(target_os = "macos"), imports, true)
}

/// Write a verified runtime that only loads precompiled images. Retain
/// script names and requested source text even when omitting portable code.
pub fn write_native_executable(output: &Path, runner: Vec<u8>, program: &Program<'_>, imports: &NativeImports) -> Result<Written> {
    ensure!(!program.cwasm.is_empty() && imports.payload.is_empty(), "expected a standalone native image");
    write_bundle(output, runner, program, cfg!(target_os = "macos"), imports, false)
}

fn write_bundle(output: &Path, runner: Vec<u8>, program: &Program<'_>, sign: bool, images: &NativeImports, portable: bool) -> Result<Written> {
    let (runner, linkedit) = prepare_runner(runner)?;
    if program.target_triple.ends_with("apple-darwin") {
        ensure!(linkedit.is_some(), "the runner for {} must be a 64-bit Mach-O executable", program.target_triple);
    } else if program.target_triple.contains("-linux-") {
        ensure!(runner.starts_with(b"\x7fELF"), "the runner for {} must be an ELF executable", program.target_triple);
    }
    let file_name = output.file_name().context("output path has no file name")?;
    let directory = match output.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    let temporary = directory.join(format!(".{}.{}.offscript-tmp", file_name.to_string_lossy(), std::process::id()));
    let result = (|| -> Result<Written> {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).read(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o755);
        let file = options.open(&temporary).with_context(|| format!("creating {}", temporary.display()))?;
        let mut out = Counting { inner: std::io::BufWriter::with_capacity(256 << 10, file), count: 0 };
        out.write_all(&runner)?;
        let bundle_start = out.count;
        let part = |bytes: &[u8], out: &mut Counting<_>| -> Result<(String, u64, u64, u64)> {
            if bytes.is_empty() {
                return Ok((String::new(), 0, 0, 0));
            }
            let offset = out.count;
            zstd::stream::copy_encode(bytes, &mut *out, COMPRESSION_LEVEL)?;
            Ok((format!("{:x}", Sha256::digest(bytes)), offset, out.count - offset, bytes.len() as u64))
        };
        let (cwasm_sha256, cwasm_offset, cwasm_len, cwasm_size) = part(program.cwasm, &mut out)?;
        let (wasm_sha256, wasm_offset, wasm_len, wasm_size) = part(if portable { program.wasm } else { &[] }, &mut out)?;
        let sections = custom_sections(program.wasm);
        let (sections_sha256, sections_offset, sections_len, sections_size) = part(&sections, &mut out)?;
        drop(sections);
        let (sha256, offset, len, size) = part(&images.payload, &mut out)?;
        let imports = (len != 0).then_some(ImportPart { sha256, offset, len, size });
        let metadata = Metadata {
            version: FORMAT_VERSION,
            runtime: program.runtime,
            target_triple: program.target_triple.into(),
            program_name: program.program_name.into(),
            node_compat: program.node_compat,
            embed_source: program.embed_source,
            http_initial_heap: images.http_initial_heap,
            cwasm_sha256,
            cwasm_offset,
            cwasm_len,
            cwasm_size,
            wasm_sha256,
            wasm_offset,
            wasm_len,
            wasm_size,
            sections_sha256,
            sections_offset,
            sections_len,
            sections_size,
            imports,
        };
        let meta = serde_json::to_vec(&metadata)?;
        ensure!(meta.len() as u64 <= METADATA_LIMIT, "standalone metadata is too large");
        let trailer = Trailer {
            bundle_start,
            meta_offset: out.count,
            meta_len: meta.len() as u64,
            meta_prefix: meta_prefix(&meta),
        };
        out.write_all(&meta)?;
        out.write_all(&trailer.encode())?;
        let total = out.count;
        let mut file = out.inner.into_inner().map_err(|e| e.into_error())?;
        if let Some(linkedit) = linkedit {
            linkedit.extend(&mut file, total)?;
        }
        file.sync_all()?;
        drop(file);
        if linkedit.is_some() && sign && program.target_triple.ends_with("apple-darwin") {
            let status = std::process::Command::new("/usr/bin/codesign")
                .args(["--force", "--sign", "-"])
                .arg(&temporary)
                .status()
                .context("running /usr/bin/codesign")?;
            ensure!(status.success(), "codesign failed for {}", output.display());
        }
        // What runs must find what was written.
        let found = detect_file(File::open(&temporary)?, linkedit.is_some())
            .context("the written executable has no standalone bundle")??;
        ensure!(found.metadata == metadata, "the written executable's bundle does not match");
        let total_bytes = std::fs::metadata(&temporary)?.len();
        std::fs::rename(&temporary, output).with_context(|| format!("writing {}", output.display()))?;
        Ok(Written { runner_bytes: bundle_start, cwasm_bytes: cwasm_len + len, wasm_bytes: wasm_len, total_bytes })
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result
}

// ---------------------------------------------------------------------------
// Running

/// A standalone bundle found in an executable.
pub struct Bundle {
    file: File,
    pub metadata: Metadata,
}

/// The bundle appended to the running executable, if any. Without one this
/// opens the executable, seeks to its last 48 bytes, reads them into a stack
/// buffer and returns `None` (on macOS, a signed executable's load commands
/// are also read). An error means the trailer is valid but its metadata is not.
pub fn detect_current_exe() -> Option<Result<Bundle>> {
    // /proc/self/exe is a short path: opened without allocating.
    #[cfg(target_os = "linux")]
    let file = match File::open("/proc/self/exe") {
        Ok(file) => file,
        Err(_) => File::open(std::env::current_exe().ok()?).ok()?,
    };
    #[cfg(not(target_os = "linux"))]
    let file = File::open(std::env::current_exe().ok()?).ok()?;
    detect_file(file, cfg!(target_os = "macos"))
}

/// The bundle in `file`, also looking before a Mach-O code signature when
/// `macho` is set.
pub fn detect_file(mut file: File, macho: bool) -> Option<Result<Bundle>> {
    let end = file.seek(SeekFrom::End(-(TRAILER_LEN as i64))).ok()? + TRAILER_LEN as u64;
    let mut bytes = [0u8; TRAILER_LEN];
    file.read_exact(&mut bytes).ok()?;
    let trailer = match Trailer::decode(&bytes, end) {
        Some(trailer) => trailer,
        None if macho => signed_macho_trailer(&file)?,
        None => return None,
    };
    let mut meta = vec![0; trailer.meta_len as usize];
    read_at(&file, &mut meta, trailer.meta_offset).ok()?;
    if meta_prefix(&meta) != trailer.meta_prefix {
        return None;
    }
    Some(Bundle::new(file, &meta, &trailer))
}

/// The trailer just before a signed Mach-O executable's code signature.
fn signed_macho_trailer(file: &File) -> Option<Trailer> {
    let mut header = [0u8; 32];
    read_at(file, &mut header, 0).ok()?;
    let sizeofcmds = macho::header_commands_len(&header)?;
    let mut commands = vec![0u8; 32 + sizeofcmds];
    read_at(file, &mut commands, 0).ok()?;
    let signature = macho::Layout::parse(&commands).ok()??.signature?.dataoff;
    let window = (signature as usize).min(SIGNATURE_PADDING + TRAILER_LEN);
    let mut tail = vec![0u8; window];
    read_at(file, &mut tail, signature - window as u64).ok()?;
    (TRAILER_LEN..=window).rev().find_map(|end| {
        Trailer::decode(tail[end - TRAILER_LEN..end].try_into().ok()?, signature - (window - end) as u64)
    })
}

#[cfg(unix)]
fn read_at(file: &File, buffer: &mut [u8], offset: u64) -> std::io::Result<()> {
    std::os::unix::fs::FileExt::read_exact_at(file, buffer, offset)
}

#[cfg(not(unix))]
fn read_at(file: &File, buffer: &mut [u8], offset: u64) -> std::io::Result<()> {
    let mut file = file;
    file.seek(SeekFrom::Start(offset))?;
    file.read_exact(buffer)
}

/// A byte range of the executable, read positionally.
struct Range<'a> {
    file: &'a File,
    at: u64,
    end: u64,
}
impl Read for Range<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let len = buffer.len().min((self.end - self.at) as usize);
        if len == 0 {
            return Ok(0);
        }
        #[cfg(unix)]
        let read = std::os::unix::fs::FileExt::read_at(self.file, &mut buffer[..len], self.at)?;
        #[cfg(not(unix))]
        let read = {
            let mut file = self.file;
            file.seek(SeekFrom::Start(self.at))?;
            file.read(&mut buffer[..len])?
        };
        self.at += read as u64;
        Ok(read)
    }
}

/// Writes through to `inner`, hashing, and refuses more than `limit` bytes.
struct Verified<W> {
    inner: W,
    hasher: Sha256,
    written: u64,
    limit: u64,
}
impl<W: Write> Write for Verified<W> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if self.written + bytes.len() as u64 > self.limit {
            return Err(std::io::Error::other("standalone payload is larger than recorded"));
        }
        let written = self.inner.write(bytes)?;
        self.hasher.update(&bytes[..written]);
        self.written += written as u64;
        Ok(written)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

#[derive(Clone, Copy)]
enum Part {
    Cwasm,
    Wasm,
    Sections,
    Imports,
}

/// Keep argv identical for all standalone scripts, including programs
/// copied or renamed after compilation.
#[cfg(any(not(offscript_compact), feature = "node"))]
pub(crate) fn script_argv(program: String) -> Vec<String> {
    fn text(value: std::ffi::OsString) -> String {
        value.into_string().unwrap_or_else(|value| value.to_string_lossy().into_owned())
    }
    let args = std::env::args_os().skip(1);
    let mut argv = Vec::with_capacity(args.len() + 2);
    argv.push(std::env::current_exe().map_or_else(|_| program.clone(), |path| text(path.into_os_string())));
    argv.push(program);
    argv.extend(args.map(text));
    argv
}

impl Bundle {
    fn new(file: File, meta: &[u8], trailer: &Trailer) -> Result<Self> {
        let metadata: Metadata = serde_json::from_slice(meta).context("standalone metadata")?;
        ensure!(metadata.version == FORMAT_VERSION, "unsupported standalone format {}", metadata.version);
        let bundle = Self { file, metadata };
        for part in [Part::Cwasm, Part::Wasm, Part::Sections, Part::Imports] {
            let (_, offset, len, size) = bundle.part(part);
            ensure!(
                len == 0
                    || offset >= trailer.bundle_start
                        && offset.checked_add(len).is_some_and(|end| end <= trailer.meta_offset)
                        && size <= DECODED_LIMIT,
                "corrupt standalone metadata"
            );
        }
        ensure!(bundle.metadata.wasm_len > 0 || bundle.metadata.cwasm_len > 0, "corrupt standalone metadata");
        Ok(bundle)
    }

    pub fn runtime(&self) -> Runtime {
        self.metadata.runtime
    }

    fn part(&self, part: Part) -> (&str, u64, u64, u64) {
        let m = &self.metadata;
        match part {
            Part::Cwasm => (&m.cwasm_sha256, m.cwasm_offset, m.cwasm_len, m.cwasm_size),
            Part::Wasm => (&m.wasm_sha256, m.wasm_offset, m.wasm_len, m.wasm_size),
            Part::Sections => (&m.sections_sha256, m.sections_offset, m.sections_len, m.sections_size),
            Part::Imports => match &m.imports {
                Some(part) => (&part.sha256, part.offset, part.len, part.size),
                None => ("", 0, 0, 0),
            },
        }
    }

    /// Stream-decode `part` into `out`, checking its size and SHA-256.
    fn decode_into(&self, part: Part, out: &mut impl Write) -> Result<()> {
        let (sha256, offset, len, size) = self.part(part);
        let mut verified = Verified { inner: out, hasher: Sha256::new(), written: 0, limit: size };
        zstd::stream::copy_decode(Range { file: &self.file, at: offset, end: offset + len }, &mut verified)
            .context("decoding the standalone bundle")?;
        ensure!(
            verified.written == size && format!("{:x}", verified.hasher.finalize()) == sha256,
            "the standalone bundle is corrupt"
        );
        Ok(())
    }

    fn decode(&self, part: Part) -> Result<Vec<u8>> {
        let mut bytes = Vec::with_capacity(self.part(part).3 as usize);
        self.decode_into(part, &mut bytes)?;
        Ok(bytes)
    }

    /// The decoded native code as a file to map: the private cache's copy,
    /// else (Linux) a sealed memfd.
    fn native_file(&self) -> Option<File> {
        #[cfg(unix)]
        if let Some(store) = crate::runtime_cache::FileStore::open() {
            // A unit entry: kept least recently used within the cache's bound.
            let name = format!("unit-standalone-{}.cwasm", self.metadata.cwasm_sha256);
            if let Some((file, _)) = store.open_file(&name, DECODED_LIMIT) {
                crate::load_timings::note("standalone native code: mapped from the cache");
                return Some(file);
            }
            if store.write_with(&name, |file| self.decode_into(Part::Cwasm, file)).is_ok() {
                if let Some((file, _)) = store.open_file(&name, DECODED_LIMIT) {
                    crate::load_timings::note("standalone native code: decoded into the cache");
                    return Some(file);
                }
            }
        }
        #[cfg(target_os = "linux")]
        return (|| {
            use rustix::fs::{MemfdFlags, SealFlags, fcntl_add_seals, memfd_create};
            let memfd = memfd_create("offscript-standalone", MemfdFlags::CLOEXEC | MemfdFlags::ALLOW_SEALING).ok()?;
            let mut file = File::from(memfd);
            self.decode_into(Part::Cwasm, &mut file).ok()?;
            fcntl_add_seals(&file, SealFlags::SHRINK | SealFlags::GROW | SealFlags::WRITE | SealFlags::SEAL).ok()?;
            crate::load_timings::note("standalone native code: decoded into a sealed memfd");
            Some(file)
        })();
        #[cfg(not(target_os = "linux"))]
        return None;
    }

    /// The program's native code loaded into `engine`, or `None` when it is
    /// missing or does not fit this machine or engine (the Wasm is compiled
    /// instead).
    fn native_module(&self, engine: &Engine) -> Option<Module> {
        if self.metadata.cwasm_len == 0
            || self.metadata.wasm_len != 0 && std::env::var_os("OFFSCRIPT_STANDALONE_FORCE_WASM").is_some_and(|value| value == "1")
        {
            return None;
        }
        let loaded = match self.native_file() {
            // SAFETY: the native code was serialized by Offscript's own
            // `precompile_module` and is this executable's own content,
            // checked against the SHA-256 recorded with it when decoded.
            Some(file) => unsafe { Module::deserialize_open_file(engine, file) },
            None => {
                let bytes = self.decode(Part::Cwasm).ok()?;
                // SAFETY: as above.
                unsafe { Module::deserialize(engine, &bytes) }
            }
        };
        match loaded {
            Ok(module) => Some(module),
            Err(error) => {
                crate::load_timings::note(&format!("standalone native code rejected: {error:#}"));
                None
            }
        }
    }

    #[cfg(not(offscript_compact))]
    fn install_imports(&self, engine: &Engine) -> Result<Vec<crate::web_assembly::ImportGuard>> {
        fn take<'a>(input: &mut &'a [u8]) -> Result<&'a [u8]> {
            let (len, bytes) = input.split_first_chunk::<4>().context("missing native import length")?;
            let (payload, rest) = bytes.split_at_checked(u32::from_le_bytes(*len) as usize)
                .context("truncated native import")?;
            *input = rest;
            Ok(payload)
        }
        let mut guards = Vec::new();
        if self.metadata.imports.is_some() {
            let payload = self.decode(Part::Imports)?;
            let mut input = payload.as_slice();
            while !input.is_empty() {
                let image = take(&mut input)?;
                // SAFETY: like the main native module, these images are our
                // compiler's own output in the running executable, decoded
                // and checked as one part. Never load them from user Wasm.
                guards.push(unsafe { crate::web_assembly::install_import(engine, image) }?);
            }
            crate::load_timings::note("standalone native imports loaded");
        }
        Ok(guards)
    }

    /// Register the script names and embedded text the native code lacks.
    fn load_sections(&self) -> Result<()> {
        if self.metadata.sections_len != 0 {
            crate::script_sources::load_embedded(&self.decode(Part::Sections)?)?;
        }
        Ok(())
    }

    /// Run the bundled program with this process's arguments.
    pub fn run(self) -> Result<()> {
        #[cfg(offscript_compact)]
        ensure!(self.metadata.node_compat == cfg!(feature = "node") && self.metadata.imports.is_none(),
            "runtime does not support this application. Rebuild it with offscript compile");
        match self.metadata.runtime {
            Runtime::Script => self.run_script(),
            Runtime::Http => self.run_http(),
        }
    }

    #[cfg(offscript_compact)]
    fn require_native(&self, engine: &Engine) -> Result<Module> {
        self.native_module(engine).context(
            "cannot load this native image on the current CPU or runtime. Rebuild with offscript compile --target baseline for this platform"
        )
    }

    #[cfg(offscript_compact)]
    fn run_script(mut self) -> Result<()> {
        crate::intl_use_system_locale();
        self.load_sections()?;
        let module = self.require_native(&crate::engine(false, 16 << 20)?)?;
        crate::load_timings::mark("program native");
        let program_name = std::mem::take(&mut self.metadata.program_name);
        drop(self);
        crate::host::run_script(&module, program_name)
    }

    #[cfg(not(offscript_compact))]
    fn run_script(mut self) -> Result<()> {
        crate::intl_use_system_locale();
        self.load_sections()?;
        let node_compat = self.metadata.node_compat;
        let options = crate::RunOptions {
            initial_heap_bytes: Some(crate::precompiled::CLI_INITIAL_HEAP),
            fuel: None,
            stream_output: true,
            // As `run`: no limit on a script's single checkpoint.
            microtask_budget: Some(0),
            max_call_depth: None,
            argv: node_compat.then(|| script_argv(std::mem::take(&mut self.metadata.program_name))),
        };
        let engine = Engine::new(&runtime_config(Runtime::Script)).map_err(|e| anyhow::anyhow!("{e:#}"))?;
        crate::load_timings::mark("engine");
        let (module, _imports) = if let Some(module) = self.native_module(&engine) {
            (module, self.install_imports(&engine)?)
        } else {
            let wasm = self.decode(Part::Wasm)?;
            let module = crate::units::cached_module_for(&engine, &wasm, None)
                .context("Wasmtime validation/compilation")?;
            (module, Vec::new())
        };
        drop(self);
        crate::load_timings::mark("program native");
        crate::host::run_module(&engine, &module, options, Some(node_compat))
            .map_err(|e| anyhow::anyhow!("{e:#}"))?;
        Ok(())
    }

    #[cfg(all(feature = "http", not(offscript_compact)))]
    fn http_module(&self, heap: u64) -> Result<(Module, Vec<crate::web_assembly::ImportGuard>)> {
        // Wasmtime checks the initial heap setting against the native image.
        if heap == self.metadata.http_initial_heap.unwrap_or(HTTP_INITIAL_HEAP)
            && let Some(module) = self.native_module(&crate::http::prepared::engine_for_precompiled(Some(heap))?)
        {
            let imports = self.install_imports(module.engine())?;
            return Ok((module, imports));
        }
        let wasm = self.decode(Part::Wasm)?;
        let engine = crate::http::prepared::engine_with_gc_heap(Some(heap))?;
        let module = Module::new(&engine, &wasm).map_err(|e| anyhow::anyhow!("{e:#}"))?;
        Ok((module, Vec::new()))
    }

    #[cfg(not(feature = "http"))]
    fn run_http(self) -> Result<()> {
        bail!("this executable was built without HTTP support")
    }

    #[cfg(feature = "http")]
    fn run_http(self) -> Result<()> {
        let heap = self.metadata.http_initial_heap.unwrap_or(HTTP_INITIAL_HEAP);
        let options = HttpOptions::parse(std::env::args().skip(1), heap)?;
        let Some(options) = options else {
            print!("{}", http_help(&self.metadata.program_name, heap));
            return Ok(());
        };
        let tls = crate::http::ServerTls::from_options(
            options.tls_cert.as_deref(), options.tls_key.as_deref(),
        )?;
        let scheme = if tls.is_some() { "https" } else { "http" };
        self.load_sections()?;
        crate::intl_use_system_locale();
        #[cfg(not(offscript_compact))]
        let (module, _imports) = self.http_module(options.gc_heap_bytes)?;
        #[cfg(offscript_compact)]
        let module = {
            ensure!(options.gc_heap_bytes == heap,
                "this server starts with a {} MiB heap per worker. Rebuild with offscript compile --runtime http --gc-heap-mib {} to change it",
                heap >> 20, options.gc_heap_bytes >> 20);
            self.require_native(&crate::engine(true, heap)?)?
        };
        drop(self);
        ensure!(
            module.exports().any(|export| export.name() == "offscript.http.dispatch"),
            "the bundled program is not an HTTP application"
        );
        let workers = options.workers;
        let config = crate::http::ServerConfig {
            listen: options.listen,
            tls,
            workers,
            max_requests: options.max_requests,
            timeout: std::time::Duration::from_millis(options.timeout_ms),
            prepared_module: Some(module),
            gc_target_percent: options.gc_target_percent,
            memory_details: options.memory_details,
            gc_idle_after: (options.gc_idle_ms != 0).then(|| std::time::Duration::from_millis(options.gc_idle_ms)),
            native_heap_idle_after: (options.native_heap_idle_ms != 0)
                .then(|| std::time::Duration::from_millis(options.native_heap_idle_ms)),
            ..Default::default()
        };
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_stack_size(crate::GUEST_THREAD_STACK_BYTES)
            .enable_all()
            .build()?
            .block_on(async {
                let server = crate::http::start(config).await?;
                eprintln!("Listening on {scheme}://{} ({workers} worker(s))", server.address);
                #[cfg(unix)]
                {
                    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
                    tokio::select! {result = tokio::signal::ctrl_c() => {result?;}, _ = term.recv() => {}}
                }
                #[cfg(not(unix))]
                tokio::signal::ctrl_c().await?;
                server.shutdown().await?;
                Ok(())
            })
    }
}

#[cfg(feature = "http")]
fn http_help(program: &str, heap: u64) -> String {
    let mib = heap >> 20;
    let (heap_option, heap_note) = if cfg!(offscript_compact) {
        ("", "Set --gc-heap-mib when compiling to change it.")
    } else {
        ("[--gc-heap-mib N] ", "Changing --gc-heap-mib at startup recompiles the program.")
    };
    format!(
        "{program} (an Offscript HTTP application)

Usage: [--listen IP:PORT] [--workers N] [--timeout-ms N] [--max-requests N]
       [--tls-cert FILE --tls-key FILE]
       {heap_option}[--gc-target-percent N] [--gc-idle-ms N]
       [--native-heap-idle-ms N] [--memory-details]

Default listen: 127.0.0.1:8000. See offscript --help (serve) for the options.
Initial GC heap per worker: {mib} MiB. {heap_note}
"
    )
}

#[cfg(feature = "http")]
struct HttpOptions {
    listen: std::net::SocketAddr,
    tls_cert: Option<PathBuf>,
    tls_key: Option<PathBuf>,
    workers: usize,
    timeout_ms: u64,
    max_requests: usize,
    gc_heap_bytes: u64,
    gc_target_percent: Option<u8>,
    gc_idle_ms: u64,
    native_heap_idle_ms: u64,
    memory_details: bool,
}

#[cfg(feature = "http")]
impl HttpOptions {
    /// `serve`'s server options; `None` for --help.
    fn parse(args: impl Iterator<Item = String>, heap: u64) -> Result<Option<Self>> {
        let mut options = Self {
            listen: ([127, 0, 0, 1], 8000).into(),
            tls_cert: None,
            tls_key: None,
            workers: 1,
            timeout_ms: 30_000,
            max_requests: 256,
            gc_heap_bytes: heap,
            gc_target_percent: None,
            gc_idle_ms: 1000,
            native_heap_idle_ms: 0,
            memory_details: false,
        };
        let mut args = args;
        while let Some(arg) = args.next() {
            let mut value = || args.next().with_context(|| format!("{arg} requires a value"));
            match arg.as_str() {
                "--help" | "-h" => return Ok(None),
                "--listen" => options.listen = value()?.parse()?,
                "--tls-cert" => options.tls_cert = Some(value()?.into()),
                "--tls-key" => options.tls_key = Some(value()?.into()),
                "--workers" => {
                    options.workers = value()?.parse()?;
                    ensure!(options.workers > 0, "--workers must be positive");
                }
                "--timeout-ms" => {
                    options.timeout_ms = value()?.parse()?;
                    ensure!(options.timeout_ms > 0, "--timeout-ms must be positive");
                }
                "--max-requests" => {
                    options.max_requests = value()?.parse()?;
                    ensure!(options.max_requests > 0, "--max-requests must be positive");
                }
                "--gc-heap-mib" => {
                    options.gc_heap_bytes = value()?
                        .parse::<u64>()?
                        .checked_mul(1024 * 1024)
                        .context("heap size overflow")?;
                    ensure!(options.gc_heap_bytes > 0, "--gc-heap-mib must be positive");
                }
                "--gc-target-percent" => {
                    let percent = value()?.parse()?;
                    ensure!((1..=99).contains(&percent), "--gc-target-percent must be 1..99");
                    options.gc_target_percent = Some(percent);
                }
                "--gc-idle-ms" => options.gc_idle_ms = value()?.parse()?,
                "--native-heap-idle-ms" => options.native_heap_idle_ms = value()?.parse()?,
                "--memory-details" => options.memory_details = true,
                _ => bail!("unexpected argument {arg}; see --help"),
            }
        }
        Ok(Some(options))
    }
}

// ---------------------------------------------------------------------------
// Mach-O

/// Just enough 64-bit little-endian Mach-O to append a bundle that macOS on
/// Apple Silicon accepts: drop the code signature, then extend `__LINKEDIT`
/// (and the string table, so the bytes are accounted for) to the new end.
mod macho {
    use anyhow::{Result, bail, ensure};
    use std::io::{Seek, SeekFrom, Write};

    const MH_MAGIC_64: u32 = 0xfeed_facf;
    const HEADER: usize = 32;
    const LC_SYMTAB: u32 = 0x2;
    const LC_SEGMENT_64: u32 = 0x19;
    const LC_CODE_SIGNATURE: u32 = 0x1d;
    /// Apple Silicon's page size.
    const PAGE: u64 = 0x4000;

    fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
        Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
    }
    fn u64_at(bytes: &[u8], at: usize) -> Option<u64> {
        Some(u64::from_le_bytes(bytes.get(at..at + 8)?.try_into().ok()?))
    }

    /// The load commands' size, from a Mach-O 64 header; `None` otherwise.
    pub(super) fn header_commands_len(header: &[u8]) -> Option<usize> {
        (u32_at(header, 0)? == MH_MAGIC_64).then_some(())?;
        let len = u32_at(header, 20)? as usize;
        (len <= 1 << 20).then_some(len)
    }

    #[derive(Clone, Copy, Debug)]
    pub(super) struct Signature {
        command: usize,
        size: u32,
        pub(super) dataoff: u64,
        datasize: u64,
        last: bool,
    }

    #[derive(Clone, Copy, Debug)]
    pub(super) struct Layout {
        /// Offset of the `__LINKEDIT` segment command.
        linkedit: Option<usize>,
        symtab: Option<usize>,
        pub(super) signature: Option<Signature>,
    }

    impl Layout {
        /// `None` when `bytes` is not a 64-bit little-endian Mach-O; an
        /// error when it is one with malformed load commands.
        pub(super) fn parse(bytes: &[u8]) -> Result<Option<Self>> {
            if u32_at(bytes, 0) != Some(MH_MAGIC_64) {
                return Ok(None);
            }
            let malformed = || anyhow::anyhow!("malformed Mach-O load commands");
            let count = u32_at(bytes, 16).ok_or_else(malformed)?;
            let commands_end = HEADER + u32_at(bytes, 20).ok_or_else(malformed)? as usize;
            ensure!(commands_end <= bytes.len(), "malformed Mach-O load commands");
            let mut layout = Self { linkedit: None, symtab: None, signature: None };
            let mut at = HEADER;
            for index in 0..count {
                let command = u32_at(bytes, at).ok_or_else(malformed)?;
                let size = u32_at(bytes, at + 4).ok_or_else(malformed)?;
                ensure!(size >= 8 && at + size as usize <= commands_end, "malformed Mach-O load commands");
                match command {
                    LC_SEGMENT_64 if bytes.get(at + 8..at + 24).is_some_and(|name| name.starts_with(b"__LINKEDIT\0")) => {
                        ensure!(size >= 72, "malformed Mach-O load commands");
                        layout.linkedit = Some(at);
                    }
                    LC_SYMTAB => {
                        ensure!(size >= 24, "malformed Mach-O load commands");
                        layout.symtab = Some(at);
                    }
                    LC_CODE_SIGNATURE => {
                        ensure!(size >= 16, "malformed Mach-O load commands");
                        layout.signature = Some(Signature {
                            command: at,
                            size,
                            dataoff: u64::from(u32_at(bytes, at + 8).ok_or_else(malformed)?),
                            datasize: u64::from(u32_at(bytes, at + 12).ok_or_else(malformed)?),
                            last: index + 1 == count,
                        });
                    }
                    _ => {}
                }
                at += size as usize;
            }
            Ok(Some(layout))
        }
    }

    /// The `__LINKEDIT` segment to extend once the bundle is written.
    #[derive(Clone, Copy, Debug)]
    pub(crate) struct Linkedit {
        command: usize,
        fileoff: u64,
        /// The string table's command, when the table ends the segment.
        symtab: Option<(usize, u64)>,
    }

    /// Remove `runner`'s code signature and any earlier standalone bundle,
    /// leaving `__LINKEDIT` as the end of the file.
    pub(super) fn strip(runner: &mut Vec<u8>, layout: Layout) -> Result<Linkedit> {
        let Some(command) = layout.linkedit else { bail!("Mach-O runner has no __LINKEDIT segment") };
        let fileoff = u64_at(runner, command + 40).unwrap();
        let filesize = u64_at(runner, command + 48).unwrap();
        ensure!(
            fileoff.checked_add(filesize) == Some(runner.len() as u64),
            "Mach-O runner's __LINKEDIT segment does not end the file"
        );
        if let Some(signature) = layout.signature {
            ensure!(
                signature.last && signature.dataoff + signature.datasize == runner.len() as u64 && signature.dataoff >= fileoff,
                "cannot remove the Mach-O runner's code signature: it is not the last load command and the end of __LINKEDIT"
            );
            runner.truncate(signature.dataoff as usize);
            runner[signature.command..signature.command + signature.size as usize].fill(0);
            let count = u32_at(runner, 16).unwrap() - 1;
            let commands = u32_at(runner, 20).unwrap() - signature.size;
            runner[16..20].copy_from_slice(&count.to_le_bytes());
            runner[20..24].copy_from_slice(&commands.to_le_bytes());
        }
        if let Some((trailer, _)) = super::trailer_ending_near(runner, runner.len()) {
            ensure!(trailer.bundle_start >= fileoff, "malformed standalone Mach-O runner");
            runner.truncate(trailer.bundle_start as usize);
        }
        let end = runner.len() as u64;
        runner[command + 48..command + 56].copy_from_slice(&(end - fileoff).to_le_bytes());
        runner[command + 32..command + 40].copy_from_slice(&(end - fileoff).next_multiple_of(PAGE).to_le_bytes());
        // A string table that ends the segment (up to alignment, or over an
        // earlier bundle) is extended over the bundle.
        let symtab = layout.symtab.and_then(|symtab| {
            let stroff = u64::from(u32_at(runner, symtab + 16)?);
            let strsize = u64::from(u32_at(runner, symtab + 20)?);
            (stroff >= fileoff && stroff <= end && stroff + strsize + super::SIGNATURE_PADDING as u64 >= end)
                .then_some((symtab, stroff))
        });
        Ok(Linkedit { command, fileoff, symtab })
    }

    impl Linkedit {
        /// Make `__LINKEDIT` (and the string table) end at `end`.
        pub(super) fn extend(&self, file: &mut std::fs::File, end: u64) -> Result<()> {
            let filesize = end - self.fileoff;
            file.seek(SeekFrom::Start(self.command as u64 + 32))?;
            file.write_all(&filesize.next_multiple_of(PAGE).to_le_bytes())?;
            file.seek(SeekFrom::Start(self.command as u64 + 48))?;
            file.write_all(&filesize.to_le_bytes())?;
            if let Some((symtab, stroff)) = self.symtab {
                let strsize = u32::try_from(end - stroff).map_err(|_| anyhow::anyhow!("standalone bundle is too large for Mach-O"))?;
                file.seek(SeekFrom::Start(symtab as u64 + 20))?;
                file.write_all(&strsize.to_le_bytes())?;
            }
            Ok(())
        }
    }
}

// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runner_download_asks_first_and_refuses_without_a_terminal() {
        let triple = LINUX_ARM64;
        let (_, url) = runner_url(triple);
        assert!(url.ends_with("-aarch64-unknown-linux-musl.tar.gz"));
        let mut prompt = Vec::new();
        let error = confirm_download(triple, false, &mut &b"y\n"[..], &mut prompt).unwrap_err().to_string();
        assert!(error.contains("non-interactive") && error.contains("--yes") && error.contains(&url), "{error}");
        assert!(prompt.is_empty(), "nothing is asked without a terminal");
        for answer in ["y\n", "YES\n", " yes \r\n"] {
            let mut prompt = Vec::new();
            confirm_download(triple, true, &mut answer.as_bytes(), &mut prompt).unwrap();
            let prompt = String::from_utf8(prompt).unwrap();
            assert!(prompt.contains(&url) && prompt.ends_with("[y/N] "), "{prompt}");
        }
        for answer in ["\n", "n\n", "no\n", "", "yep\n"] {
            let error = confirm_download(triple, true, &mut answer.as_bytes(), &mut Vec::new()).unwrap_err().to_string();
            assert!(error.contains("download cancelled"), "{error}");
        }
    }

    struct Scratch(PathBuf);
    impl Scratch {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("offscript-standalone-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A module with a custom section the native code does not keep.
    fn module() -> Vec<u8> {
        let wasm = wat::parse_str(r#"(module (func (export "answer") (result i32) i32.const 42))"#).unwrap();
        crate::script_sources::custom_section(wasm, "offscript.script_names", b"x")
    }

    fn program<'a>(wasm: &'a [u8], cwasm: &'a [u8]) -> Program<'a> {
        Program {
            runtime: Runtime::Script,
            target_triple: env!("OFFSCRIPT_HOST_TRIPLE"),
            program_name: "app.js",
            node_compat: false,
            embed_source: false,
            wasm,
            cwasm,
        }
    }

    #[test]
    fn standalone_trailer_round_trips_and_rejects_plain_executables() {
        let scratch = Scratch::new("trailer");
        // An ordinary executable (this test binary) has no bundle.
        let exe = std::fs::read(std::env::current_exe().unwrap()).unwrap();
        assert_eq!(bundle_start(&exe), None);
        assert!(detect_file(File::open(std::env::current_exe().unwrap()).unwrap(), true).is_none());
        // Nor does one ending in the magic alone.
        let mut fake = vec![7u8; 4096];
        fake.extend_from_slice(&[0; 32]);
        fake.extend_from_slice(&MAGIC);
        assert_eq!(bundle_start(&fake), None);

        let wasm = module();
        let cwasm = precompile(&wasm, Runtime::Script, &StandaloneTarget::Host(crate::PrecompileTarget::Native)).unwrap();
        let runner = b"\x7fELF runner bytes".repeat(100);
        let output = scratch.0.join("app");
        let written = write(&output, runner.clone(), &program(&wasm, &cwasm), false).unwrap();
        let bytes = std::fs::read(&output).unwrap();
        assert_eq!(written.total_bytes, bytes.len() as u64);
        assert_eq!(bundle_start(&bytes), Some(runner.len() as u64));
        assert_eq!(&bytes[..runner.len()], &runner[..]);
        #[cfg(unix)]
        assert_eq!(std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&output).unwrap().permissions()) & 0o777, 0o755);
        let bundle = detect_file(File::open(&output).unwrap(), false).unwrap().unwrap();
        assert_eq!(bundle.metadata.program_name, "app.js");
        assert_eq!(bundle.decode(Part::Wasm).unwrap(), wasm);
        assert_eq!(bundle.decode(Part::Cwasm).unwrap(), cwasm);
        let sections = bundle.decode(Part::Sections).unwrap();
        assert!(sections.starts_with(b"\0asm") && sections.ends_with(b"x"));
        let engine = Engine::new(&runtime_config(Runtime::Script)).unwrap();
        let module = bundle.native_module(&engine).expect("native code loads");
        let mut store = wasmtime::Store::new(&engine, ());
        let instance = wasmtime::Instance::new(&mut store, &module, &[]).unwrap();
        assert_eq!(instance.get_typed_func::<(), i32>(&mut store, "answer").unwrap().call(&mut store, ()).unwrap(), 42);

        // An image-only host never recompiles. Keep source metadata, even
        // though the original Wasm is absent from the file.
        let native = scratch.0.join("native");
        let image = write_bundle(&native, runner.clone(), &program(&wasm, &cwasm), false, &Default::default(), false).unwrap();
        assert_eq!(image.wasm_bytes, 0);
        assert!(image.total_bytes < written.total_bytes);
        let native = detect_file(File::open(native).unwrap(), false).unwrap().unwrap();
        assert_eq!(native.decode(Part::Sections).unwrap(), sections);
        assert_eq!(native.decode(Part::Cwasm).unwrap(), cwasm);
        assert!(native.native_module(&engine).is_some());

        // Re-wrapping a standalone executable replaces its bundle.
        let again = scratch.0.join("again");
        write(&again, bytes.clone(), &program(&wasm, &cwasm), false).unwrap();
        let rewrapped = std::fs::read(&again).unwrap();
        assert_eq!(bundle_start(&rewrapped), Some(runner.len() as u64));
        assert_eq!(rewrapped, bytes);

        // A corrupted payload is refused, and a corrupted trailer hides the bundle.
        let mut corrupt = bytes.clone();
        corrupt[runner.len() + 10] ^= 0xff;
        std::fs::write(scratch.0.join("corrupt"), &corrupt).unwrap();
        let bundle = detect_file(File::open(scratch.0.join("corrupt")).unwrap(), false).unwrap().unwrap();
        assert!(bundle.decode(Part::Cwasm).is_err());
        let mut corrupt = bytes.clone();
        let at = corrupt.len() - 30;
        corrupt[at] ^= 1;
        assert_eq!(bundle_start(&corrupt), None);
    }

    /// A Mach-O 64 image: __TEXT, __LINKEDIT (string table), LC_SYMTAB and,
    /// when `signed`, an LC_CODE_SIGNATURE ending the file.
    fn macho(signed: bool) -> Vec<u8> {
        let mut commands = Vec::new();
        let segment = |name: &[u8], fileoff: u64, filesize: u64| {
            let mut c = Vec::new();
            c.extend_from_slice(&0x19u32.to_le_bytes());
            c.extend_from_slice(&72u32.to_le_bytes());
            let mut segname = [0u8; 16];
            segname[..name.len()].copy_from_slice(name);
            c.extend_from_slice(&segname);
            c.extend_from_slice(&(0x1_0000_0000 + fileoff).to_le_bytes());
            c.extend_from_slice(&filesize.next_multiple_of(0x4000).to_le_bytes());
            c.extend_from_slice(&fileoff.to_le_bytes());
            c.extend_from_slice(&filesize.to_le_bytes());
            c.extend_from_slice(&[0; 16]);
            c
        };
        let strings = 0x4000u64;
        let strsize = 100u64;
        let signature = (strings + strsize).next_multiple_of(16);
        let signature_size = 272u64;
        let end = if signed { signature + signature_size } else { strings + strsize };
        commands.extend(segment(b"__TEXT", 0, 0x4000));
        commands.extend(segment(b"__LINKEDIT", 0x4000, end - 0x4000));
        commands.extend_from_slice(&2u32.to_le_bytes());
        commands.extend_from_slice(&24u32.to_le_bytes());
        commands.extend_from_slice(&[0; 8]);
        commands.extend_from_slice(&(strings as u32).to_le_bytes());
        commands.extend_from_slice(&(strsize as u32).to_le_bytes());
        if signed {
            commands.extend_from_slice(&0x1du32.to_le_bytes());
            commands.extend_from_slice(&16u32.to_le_bytes());
            commands.extend_from_slice(&(signature as u32).to_le_bytes());
            commands.extend_from_slice(&(signature_size as u32).to_le_bytes());
        }
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&0xfeed_facfu32.to_le_bytes());
        bytes.extend_from_slice(&0x0100_000cu32.to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(&2u32.to_le_bytes());
        bytes.extend_from_slice(&(if signed { 4u32 } else { 3 }).to_le_bytes());
        bytes.extend_from_slice(&(commands.len() as u32).to_le_bytes());
        bytes.extend_from_slice(&[0; 8]);
        bytes.extend_from_slice(&commands);
        bytes.resize(strings as usize, 0);
        bytes.extend(std::iter::repeat_n(b's', strsize as usize));
        if signed {
            bytes.resize(signature as usize, 0);
            bytes.extend(std::iter::repeat_n(0xfa, signature_size as usize));
        }
        assert_eq!(bytes.len() as u64, end);
        bytes
    }

    fn u32_at(bytes: &[u8], at: usize) -> u32 {
        u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
    }
    fn u64_at(bytes: &[u8], at: usize) -> u64 {
        u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap())
    }
    /// Offsets in `macho`'s image.
    const LINKEDIT: usize = 32 + 72;
    const SYMTAB: usize = 32 + 144;
    const SIGNATURE: usize = 32 + 168;

    /// What `codesign` does: sign in the free command slot, 16-byte aligned
    /// after the end of __LINKEDIT, and extend the segment over it.
    fn sign(bytes: &mut Vec<u8>) {
        assert_eq!(u32_at(bytes, SIGNATURE), 0, "free signature slot");
        let dataoff = (bytes.len() as u64).next_multiple_of(16);
        bytes.resize(dataoff as usize, 0);
        bytes.extend(std::iter::repeat_n(0xfa, 300));
        let mut command = Vec::new();
        command.extend_from_slice(&0x1du32.to_le_bytes());
        command.extend_from_slice(&16u32.to_le_bytes());
        command.extend_from_slice(&(dataoff as u32).to_le_bytes());
        command.extend_from_slice(&300u32.to_le_bytes());
        bytes[SIGNATURE..SIGNATURE + 16].copy_from_slice(&command);
        let count = u32_at(bytes, 16) + 1;
        let size = u32_at(bytes, 20) + 16;
        bytes[16..20].copy_from_slice(&count.to_le_bytes());
        bytes[20..24].copy_from_slice(&size.to_le_bytes());
        let filesize = bytes.len() as u64 - 0x4000;
        bytes[LINKEDIT + 48..LINKEDIT + 56].copy_from_slice(&filesize.to_le_bytes());
    }

    #[test]
    fn standalone_macho_signature_is_stripped_and_linkedit_extended() {
        let scratch = Scratch::new("macho");
        let wasm = module();
        let cwasm = precompile(&wasm, Runtime::Script, &StandaloneTarget::Triple("aarch64-apple-darwin")).unwrap();
        let runner = macho(true);
        let signature_at = u32_at(&runner, SIGNATURE + 8) as usize;
        let output = scratch.0.join("app");
        let mut darwin = program(&wasm, &cwasm);
        darwin.target_triple = "aarch64-apple-darwin";
        write(&output, runner.clone(), &darwin, false).unwrap();
        let mut bytes = std::fs::read(&output).unwrap();
        // The signature is gone: commands, count and size, and its bytes.
        assert_eq!(u32_at(&bytes, 16), 3);
        assert_eq!(u32_at(&bytes, 20), 168);
        assert_eq!(&bytes[SIGNATURE..SIGNATURE + 16], &[0; 16]);
        assert_eq!(bundle_start(&bytes), Some(signature_at as u64));
        assert_eq!(&bytes[..signature_at], &{
            let mut unsigned = runner[..signature_at].to_vec();
            unsigned[16..24].copy_from_slice(&bytes[16..24]);
            unsigned[SIGNATURE..SIGNATURE + 16].fill(0);
            unsigned[LINKEDIT + 32..LINKEDIT + 56].copy_from_slice(&bytes[LINKEDIT + 32..LINKEDIT + 56]);
            unsigned[SYMTAB + 20..SYMTAB + 24].copy_from_slice(&bytes[SYMTAB + 20..SYMTAB + 24]);
            unsigned
        }[..]);
        // __LINKEDIT and the string table end with the file.
        let end = bytes.len() as u64;
        assert_eq!(u64_at(&bytes, LINKEDIT + 40) + u64_at(&bytes, LINKEDIT + 48), end);
        assert_eq!(u64_at(&bytes, LINKEDIT + 32), (end - 0x4000).next_multiple_of(0x4000));
        assert_eq!(u64::from(u32_at(&bytes, SYMTAB + 16) + u32_at(&bytes, SYMTAB + 20)), end);
        let bundle = detect_file(File::open(&output).unwrap(), false).unwrap().unwrap();
        assert_eq!(bundle.metadata.target_triple, "aarch64-apple-darwin");
        assert_eq!(bundle.decode(Part::Cwasm).unwrap(), cwasm);

        // Signed again (as codesign would on macOS), the trailer is found
        // before the signature, and only by the Mach-O search.
        sign(&mut bytes);
        let signed = scratch.0.join("signed");
        std::fs::write(&signed, &bytes).unwrap();
        assert!(detect_file(File::open(&signed).unwrap(), false).is_none());
        let bundle = detect_file(File::open(&signed).unwrap(), true).unwrap().unwrap();
        assert_eq!(bundle.decode(Part::Wasm).unwrap(), wasm);
        assert_eq!(bundle_start(&bytes), Some(signature_at as u64));

        // A signed standalone executable re-wraps to the same bytes.
        let again = scratch.0.join("again");
        write(&again, bytes, &darwin, false).unwrap();
        assert_eq!(std::fs::read(&again).unwrap(), std::fs::read(&output).unwrap());

        // An unsigned runner keeps its commands.
        let unsigned = scratch.0.join("unsigned");
        write(&unsigned, macho(false), &darwin, false).unwrap();
        let bytes = std::fs::read(&unsigned).unwrap();
        assert_eq!(u32_at(&bytes, 16), 3);
        assert_eq!(u64_at(&bytes, LINKEDIT + 40) + u64_at(&bytes, LINKEDIT + 48), bytes.len() as u64);

        // A signature that does not end the file is refused.
        let mut runner = macho(true);
        runner.extend_from_slice(b"trailing");
        assert!(write(&scratch.0.join("bad"), runner, &darwin, false).is_err());
    }

    #[test]
    fn standalone_target_cache_keeps_runtime_files_when_available() {
        let dir = Scratch::new("target-cache");
        let source = dir.0.join("unpacked");
        std::fs::create_dir(&source).unwrap();
        for file in RUNNER_FILES.into_iter().chain(["offscript"]) {
            std::fs::write(source.join(file), file).unwrap();
        }
        let cli = install_runner_files(&source, &dir.0).unwrap();
        for file in RUNNER_FILES.into_iter().chain(["offscript"]) {
            assert_eq!(std::fs::read_to_string(dir.0.join(file)).unwrap(), file);
        }
        // An older archive has no companion files.
        std::fs::write(source.join("offscript"), "older").unwrap();
        assert_eq!(install_runner_files(&source, &dir.0).unwrap(), cli);
        assert_eq!(std::fs::read_to_string(cli).unwrap(), "older");
    }

    #[test]
    fn standalone_runner_aliases_select_the_exact_abi() {
        for (name, triple) in [
            ("linux-x64", LINUX_X64), ("linux-x86_64", LINUX_X64),
            ("linux-arm64", LINUX_ARM64), ("linux-aarch64", LINUX_ARM64),
            ("macos-arm64", MACOS_ARM64), ("macos-aarch64", MACOS_ARM64),
            ("darwin-arm64", MACOS_ARM64), (GNU_X64, GNU_X64), (GNU_ARM64, GNU_ARM64),
        ] {
            let target = StandaloneTarget::parse(name).unwrap();
            assert_eq!(target.triple(), triple);
            assert_eq!(target.is_host(), env!("OFFSCRIPT_HOST_TRIPLE") == triple);
        }
        for triple in TRIPLES {
            assert_eq!(StandaloneTarget::parse(triple).unwrap().triple(), triple);
        }
        assert!(!TRIPLES.contains(&GNU_X64) && !TRIPLES.contains(&GNU_ARM64));
    }

    #[test]
    fn static_linux_runner_allows_pie_relocations_and_rejects_dependencies() {
        let mut elf = [0u8; 64 + 2 * 56 + 32];
        elf[..6].copy_from_slice(b"\x7fELF\x02\x01");
        elf[16] = 3; // ET_DYN
        elf[18] = 62; // EM_X86_64
        elf[32] = 64;
        elf[54] = 56;
        elf[56] = 2;
        elf[64] = 1; // PT_LOAD
        elf[120] = 2; // PT_DYNAMIC
        elf[128] = 176;
        elf[152] = 32;
        elf[176] = 7; // DT_RELA
        assert!(static_linux_runner(&elf, 62));
        assert!(!static_linux_runner(&elf, 183));
        assert!(!static_linux_runner(&elf[..elf.len() - 1], 62));
        elf[176] = 1; // DT_NEEDED
        assert!(!static_linux_runner(&elf, 62));
        elf[120] = 3; // PT_INTERP
        assert!(!static_linux_runner(&elf, 62));
        elf[32..40].copy_from_slice(&u64::MAX.to_le_bytes());
        assert!(!static_linux_runner(&elf, 62));
    }

    #[test]
    fn standalone_targets_precompile_for_every_release_triple() {
        let wasm = module();
        let library = wat::parse_str(r#"(module
            (memory (export "memory") 1)
            (func (export "inc") (param i32) (result i32) local.get 0 i32.const 1 i32.add))"#).unwrap();
        let imports = crate::module_bundle::WasmImports { files: vec![
            ("a.wasm".into(), library.clone()),
            ("b.wasm".into(), library),
        ], ..Default::default() };
        for (name, machine, os) in [
            ("linux-x64", 62u16, "linux"), ("linux-arm64", 183, "linux"), ("macos-arm64", 183, "macos"),
        ] {
            let target = StandaloneTarget::parse(name).unwrap();
            for runtime in [Runtime::Script, Runtime::Http] {
                let (cwasm, images) = precompile_program(&wasm, runtime, &target, &imports).unwrap();
                // These files have identical contents and share one native image.
                let (len, image) = images.payload.split_first_chunk::<4>().unwrap();
                assert_eq!(u32::from_le_bytes(*len) as usize, image.len());
                assert_eq!(&cwasm[..4], b"\x7fELF", "{name}");
                assert_eq!(u16::from_le_bytes([cwasm[18], cwasm[19]]), machine, "{name}");
                // Wasmtime native code checks the CPU and OS. Only the runner
                // executable needs the matching libc ABI.
                let engine = Engine::new(&runtime_config(runtime)).unwrap();
                let loaded = unsafe { Module::deserialize(&engine, &cwasm) };
                let arch = if machine == 62 { "x86_64" } else { "aarch64" };
                let compatible = arch == std::env::consts::ARCH && os == std::env::consts::OS;
                assert_eq!(loaded.is_ok(), compatible, "{name} {runtime:?}");
                // SAFETY: the same compiler just produced this image.
                let installed = unsafe { crate::web_assembly::install_import(&engine, image) };
                assert_eq!(installed.is_ok(), compatible, "{name} {runtime:?}");
            }
        }
        for name in ["baseline", "native"] {
            assert!(StandaloneTarget::parse(name).unwrap().is_host());
        }
        assert!(StandaloneTarget::parse("riscv64").is_err());
        // A script's native code does not load into the HTTP engine.
        let cwasm = precompile(&wasm, Runtime::Script, &StandaloneTarget::Host(crate::PrecompileTarget::Native)).unwrap();
        let http = Engine::new(&runtime_config(Runtime::Http)).unwrap();
        assert!(unsafe { Module::deserialize(&http, &cwasm) }.is_err());
    }

    #[cfg(feature = "http")]
    #[test]
    fn http_options_take_an_initial_gc_heap() {
        let parse = |args: &[&str]| HttpOptions::parse(args.iter().map(|a| a.to_string()), HTTP_INITIAL_HEAP);
        assert_eq!(parse(&[]).unwrap().unwrap().gc_heap_bytes, HTTP_INITIAL_HEAP);
        assert_eq!(parse(&["--gc-heap-mib", "8"]).unwrap().unwrap().gc_heap_bytes, 8 << 20);
        assert!(parse(&["--gc-heap-mib", "0"]).is_err());
        assert!(parse(&["--gc-heap-mib"]).is_err());
    }
}
