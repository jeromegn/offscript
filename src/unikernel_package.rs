//! Immutable deployment packages and the self-hosted multi-tenant runner:
//! `offscript vm package | inspect | deploy` (`docs/unikernel-packaging.md`).
//!
//! - [`package`] turns a JS/TS app, a `--link runtime` Offscript unit, or a
//!   native WASI `.wasm` server into one stateless `OFFSPKG1` file: manifest,
//!   the AoT `unit.cwasm`, read-only static files, and (for apps without a
//!   volume) the `L1` checkpoint taken after `$init`. A package never carries
//!   disk contents; it can only declare that the app needs a volume.
//! - [`inspect_package`] verifies every SHA-256 digest and summarizes it.
//! - [`deploy::DeployServerBuilder`] (`--features http`) serves many packages
//!   behind one HTTP/1.1 listener, routing by `X-Offscript-App`, `Host`
//!   subdomain or a default app, and attaches each app's volume
//!   ([`crate::unikernel_volume`]) when its package requires one.
//!
//! The container is indexed: a fixed header and section directory (`kind`,
//! `offset`, `len`, `sha256`) followed by the sections and a whole-file
//! SHA-256. Readers `pread` only the sections they need.

use crate::unikernel_vm::{
    DEFAULT_GC_HEAP_BYTES, DEFAULT_SLOT3_SIZE, HandlerKind, LoadedL0Cache, PrewarmOptions,
    analyze_and_prepare_http_source, current_script_runtime_id_for, find_unikernel_elf,
    fresh_rng_seed, hex_encode, inspect_wasm_module, load_or_prewarm_variant, on_large_stack,
    parse_env_spec, precompile_for_unikernel, resolve_cache_dir,
};
use anyhow::{Context, Result, bail, ensure};
use kvm_ioctls::Kvm;
use offscript_unikernel_abi::{CALL_OFFSCRIPT_RUN, HOST_CAP_ALL};
use offscript_unikernel_vmm::net_backend::EgressPolicy;
use offscript_unikernel_vmm::nvme_emu::{NvmeDisk, NvmeEmulator};
#[cfg(feature = "http")]
use offscript_unikernel_vmm::snapshot::Slot1Target;
use offscript_unikernel_vmm::snapshot::{MaterializedSnapshot, SnapshotLayer, WarmVm, sha256_bytes};
use offscript_unikernel_vmm::wasi_host::{WasiConfig, parse_embedded_script_sources};
use offscript_unikernel_vmm::{RunRequest, UnikernelImage};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::net::Ipv4Addr;
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
#[cfg(feature = "http")]
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

// ---------------------------------------------------------------------------
// `OFFSPKG1` container
// ---------------------------------------------------------------------------

const PACKAGE_MAGIC: [u8; 8] = *b"OFFSPKG1";
/// Container (and manifest) format version. Version 1 could carry an `/nvme`
/// disk image; version 2 packages are stateless and only declare a volume
/// requirement (see [`VolumeRequirement`]).
pub const PACKAGE_FORMAT_VERSION: u32 = 2;
/// `magic` + `version: u32` + `section_count: u32`.
const HEADER_LEN: u64 = 16;
/// `kind: u32` + `flags: u32` + `offset: u64` + `stored_len: u64` +
/// `raw_len: u64` + `sha256: [u8; 32]`.
const ENTRY_LEN: u64 = 64;
/// Whole-file SHA-256 over everything before it.
const TRAILER_LEN: u64 = 32;
const MAX_SECTIONS: u32 = 16;
/// The section is zstd-compressed by the container (`raw_len` = decoded size).
const SECTION_FLAG_ZSTD: u32 = 1;
const ZSTD_LEVEL: i32 = 3;
/// Bounded host I/O chunk for hashing and extraction.
const IO_CHUNK: usize = 1 << 20;
/// Default Slot 3 (guest RAM) cap for standalone Wasm packages.
const DEFAULT_STANDALONE_SLOT3_MB: u64 = 256;
/// `init_console` kept in the manifest (the rest is dropped).
const MAX_INIT_CONSOLE: usize = 4096;
const RUN_EXPORT: &str = "wasi:cli/run@0.2.1#run";

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum SectionKind {
    Manifest = 1,
    UnitCwasm = 2,
    L1Snapshot = 3,
    // 4 was `nvme-seed.fat.zst` (format 1); packages no longer carry disks.
    /// Slot 0 WASI pass-through runtime of a standalone Wasm package.
    RuntimeCwasm = 5,
    /// Read-only static directories (`--static-dir`), an `OFFSTAT1` archive.
    StaticFiles = 6,
}

impl SectionKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Manifest => "manifest.json",
            Self::UnitCwasm => "unit.cwasm",
            Self::L1Snapshot => "l1.snap",
            Self::RuntimeCwasm => "runtime.cwasm",
            Self::StaticFiles => "static-files",
        }
    }

    fn from_u32(v: u32) -> Result<Self> {
        Ok(match v {
            1 => Self::Manifest,
            2 => Self::UnitCwasm,
            3 => Self::L1Snapshot,
            4 => bail!("section kind 4 (nvme-seed) is a format-1 disk image; packages no longer carry disks"),
            5 => Self::RuntimeCwasm,
            6 => Self::StaticFiles,
            other => bail!("unknown .offspkg section kind {other}"),
        })
    }
}

/// One section directory entry.
#[derive(Debug, Clone)]
pub struct SectionEntry {
    pub kind: SectionKind,
    pub flags: u32,
    pub offset: u64,
    pub stored_len: u64,
    pub raw_len: u64,
    pub sha256: [u8; 32],
}

impl SectionEntry {
    pub fn compressed(&self) -> bool {
        self.flags & SECTION_FLAG_ZSTD != 0
    }
}

/// A section ready to be written: `stored` bytes plus how to decode them.
struct OutSection {
    kind: SectionKind,
    flags: u32,
    raw_len: u64,
    stored: Vec<u8>,
}

impl OutSection {
    fn raw(kind: SectionKind, bytes: Vec<u8>) -> Self {
        Self { kind, flags: 0, raw_len: bytes.len() as u64, stored: bytes }
    }

    fn zstd(kind: SectionKind, raw: &[u8]) -> Result<Self> {
        let stored = zstd::bulk::compress(raw, ZSTD_LEVEL)
            .with_context(|| format!("compressing {}", kind.name()))?;
        Ok(Self { kind, flags: SECTION_FLAG_ZSTD, raw_len: raw.len() as u64, stored })
    }

    fn info(&self) -> SectionInfo {
        SectionInfo {
            name: self.kind.name().to_owned(),
            stored_bytes: self.stored.len() as u64,
            raw_bytes: self.raw_len,
            compression: if self.flags & SECTION_FLAG_ZSTD != 0 { "zstd" } else { "none" }.to_owned(),
            sha256: hex_encode(&sha256_bytes(&self.stored)),
        }
    }
}

/// Write the container atomically (temp file + rename), hashing as it goes.
/// Returns `(file_bytes, package_sha256)`.
fn write_container(path: &Path, sections: &[OutSection]) -> Result<(u64, [u8; 32])> {
    ensure!(sections.len() as u32 <= MAX_SECTIONS, "too many sections");
    let mut header = Vec::with_capacity((HEADER_LEN + ENTRY_LEN * sections.len() as u64) as usize);
    header.extend_from_slice(&PACKAGE_MAGIC);
    header.extend_from_slice(&PACKAGE_FORMAT_VERSION.to_le_bytes());
    header.extend_from_slice(&(sections.len() as u32).to_le_bytes());
    let mut offset = HEADER_LEN + ENTRY_LEN * sections.len() as u64;
    for s in sections {
        header.extend_from_slice(&(s.kind as u32).to_le_bytes());
        header.extend_from_slice(&s.flags.to_le_bytes());
        header.extend_from_slice(&offset.to_le_bytes());
        header.extend_from_slice(&(s.stored.len() as u64).to_le_bytes());
        header.extend_from_slice(&s.raw_len.to_le_bytes());
        header.extend_from_slice(&sha256_bytes(&s.stored));
        offset += s.stored.len() as u64;
    }

    let parent = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
    let file_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("package");
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = parent.join(format!(".{file_name}.{}.{seq}.tmp", std::process::id()));
    let result = (|| -> Result<(u64, [u8; 32])> {
        let mut f = std::io::BufWriter::with_capacity(IO_CHUNK, File::create(&tmp)?);
        let mut hasher = Sha256::new();
        hasher.update(&header);
        f.write_all(&header)?;
        for s in sections {
            hasher.update(&s.stored);
            f.write_all(&s.stored)?;
        }
        let digest: [u8; 32] = hasher.finalize().into();
        f.write_all(&digest)?;
        let f = f.into_inner().map_err(|e| e.into_error())?;
        f.sync_all()?;
        Ok((offset + TRAILER_LEN, digest))
    })();
    match result {
        Ok(r) => {
            fs::rename(&tmp, path).with_context(|| format!("renaming into {}", path.display()))?;
            Ok(r)
        }
        Err(e) => {
            let _ = fs::remove_file(&tmp);
            Err(e).with_context(|| format!("writing {}", path.display()))
        }
    }
}

/// An opened `.offspkg`: header and section directory parsed and bounds
/// checked; section bytes are read (and digest-checked) on demand.
pub struct PackageFile {
    path: PathBuf,
    file: File,
    len: u64,
    entries: Vec<SectionEntry>,
}

impl PackageFile {
    pub fn open(path: &Path) -> Result<Self> {
        let file = File::open(path).with_context(|| format!("opening {}", path.display()))?;
        let len = file.metadata()?.len();
        ensure!(len >= HEADER_LEN + TRAILER_LEN, "{} is not an .offspkg (truncated)", path.display());
        let mut head = [0u8; HEADER_LEN as usize];
        file.read_exact_at(&mut head, 0)?;
        ensure!(head[..8] == PACKAGE_MAGIC, "{} is not an .offspkg (bad magic)", path.display());
        let version = u32::from_le_bytes(head[8..12].try_into().unwrap());
        ensure!(
            version != 1,
            "{} is a format-1 .offspkg, which could carry an /nvme disk image. Packages are now stateless: \
             rebuild it with `offscript vm package` (declare storage with `--volume /nvme[:MIN_MB]`) and create \
             the app's volume with `offscript vm volume create`",
            path.display()
        );
        ensure!(version == PACKAGE_FORMAT_VERSION, "unsupported .offspkg version {version} (this build reads {PACKAGE_FORMAT_VERSION})");
        let count = u32::from_le_bytes(head[12..16].try_into().unwrap());
        ensure!(count <= MAX_SECTIONS, ".offspkg declares {count} sections (max {MAX_SECTIONS})");
        let dir_end = HEADER_LEN + ENTRY_LEN * u64::from(count);
        ensure!(dir_end + TRAILER_LEN <= len, ".offspkg section directory is truncated");
        let mut dir = vec![0u8; (dir_end - HEADER_LEN) as usize];
        file.read_exact_at(&mut dir, HEADER_LEN)?;

        let data_end = len - TRAILER_LEN;
        let mut entries: Vec<SectionEntry> = Vec::with_capacity(count as usize);
        let mut next = dir_end;
        for e in dir.chunks_exact(ENTRY_LEN as usize) {
            let u64_at = |o: usize| u64::from_le_bytes(e[o..o + 8].try_into().unwrap());
            let entry = SectionEntry {
                kind: SectionKind::from_u32(u32::from_le_bytes(e[0..4].try_into().unwrap()))?,
                flags: u32::from_le_bytes(e[4..8].try_into().unwrap()),
                offset: u64_at(8),
                stored_len: u64_at(16),
                raw_len: u64_at(24),
                sha256: e[32..64].try_into().unwrap(),
            };
            ensure!(entry.flags & !SECTION_FLAG_ZSTD == 0, "{}: unknown flags", entry.kind.name());
            // Sections are contiguous, in directory order, between the
            // directory and the trailer (no gaps, overlaps or hidden bytes).
            let end = entry.offset.checked_add(entry.stored_len).context("section length overflow")?;
            ensure!(entry.offset == next && end <= data_end, "{}: section out of bounds", entry.kind.name());
            ensure!(
                entries.iter().all(|x| x.kind != entry.kind),
                "duplicate {} section",
                entry.kind.name()
            );
            next = end;
            entries.push(entry);
        }
        ensure!(next == data_end, ".offspkg has {} unindexed bytes", data_end - next);
        ensure!(
            entries.iter().any(|e| e.kind == SectionKind::Manifest),
            ".offspkg has no manifest.json section"
        );
        Ok(Self { path: path.to_path_buf(), file, len, entries })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn len(&self) -> u64 {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn entries(&self) -> &[SectionEntry] {
        &self.entries
    }

    pub fn entry(&self, kind: SectionKind) -> Option<&SectionEntry> {
        self.entries.iter().find(|e| e.kind == kind)
    }

    /// Stream the whole file once and check the trailing package SHA-256.
    pub fn verify_package_digest(&self) -> Result<[u8; 32]> {
        let data_end = self.len - TRAILER_LEN;
        let mut hasher = Sha256::new();
        let mut buf = vec![0u8; IO_CHUNK];
        let mut off = 0u64;
        while off < data_end {
            let n = (data_end - off).min(IO_CHUNK as u64) as usize;
            self.file.read_exact_at(&mut buf[..n], off)?;
            hasher.update(&buf[..n]);
            off += n as u64;
        }
        let mut trailer = [0u8; 32];
        self.file.read_exact_at(&mut trailer, data_end)?;
        let digest: [u8; 32] = hasher.finalize().into();
        ensure!(
            digest == trailer,
            "{}: package SHA-256 mismatch (corrupted or truncated .offspkg)",
            self.path.display()
        );
        Ok(digest)
    }

    /// The section's stored bytes, digest-checked.
    pub fn read_stored(&self, kind: SectionKind) -> Result<Option<Vec<u8>>> {
        let Some(e) = self.entry(kind) else { return Ok(None) };
        let mut buf = vec![0u8; usize::try_from(e.stored_len)?];
        self.file.read_exact_at(&mut buf, e.offset)?;
        ensure!(
            sha256_bytes(&buf) == e.sha256,
            "{}: {} SHA-256 mismatch (corrupted .offspkg)",
            self.path.display(),
            kind.name()
        );
        Ok(Some(buf))
    }

    /// The section's decoded bytes (decompressed when the container compressed it).
    pub fn read_section(&self, kind: SectionKind) -> Result<Option<Vec<u8>>> {
        let Some(stored) = self.read_stored(kind)? else { return Ok(None) };
        let e = self.entry(kind).expect("entry exists");
        if !e.compressed() {
            return Ok(Some(stored));
        }
        let raw = zstd::bulk::decompress(&stored, usize::try_from(e.raw_len)?)
            .with_context(|| format!("decompressing {}", kind.name()))?;
        ensure!(raw.len() as u64 == e.raw_len, "{}: decoded length mismatch", kind.name());
        Ok(Some(raw))
    }

    /// Decode the section straight into `out` (exactly its raw length):
    /// no intermediate buffer for large sections such as `unit.cwasm`.
    pub fn read_section_into(&self, kind: SectionKind, out: &mut [u8]) -> Result<()> {
        let stored = self.read_stored(kind)?.with_context(|| format!("package has no {}", kind.name()))?;
        let e = self.entry(kind).expect("entry exists");
        ensure!(out.len() as u64 == e.raw_len, "{}: buffer length mismatch", kind.name());
        if !e.compressed() {
            out.copy_from_slice(&stored);
            return Ok(());
        }
        let n = zstd::bulk::decompress_to_buffer(&stored, out).with_context(|| format!("decompressing {}", kind.name()))?;
        ensure!(n as u64 == e.raw_len, "{}: decoded length mismatch", kind.name());
        Ok(())
    }

    pub fn manifest(&self) -> Result<PackageManifest> {
        let bytes = self.read_section(SectionKind::Manifest)?.context("missing manifest.json")?;
        let manifest: PackageManifest =
            serde_json::from_slice(&bytes).context("parsing manifest.json")?;
        ensure!(
            manifest.format_version == PACKAGE_FORMAT_VERSION,
            "unsupported manifest format_version {}",
            manifest.format_version
        );
        validate_volume_requirements(&manifest.volumes)?;
        ensure!(
            manifest.volumes.is_empty() || manifest.l1.is_none(),
            "package declares a volume but carries a post-$init snapshot"
        );
        // The manifest's own digest list must describe the directory exactly.
        for e in self.entries.iter().filter(|e| e.kind != SectionKind::Manifest) {
            let info = manifest
                .sections
                .iter()
                .find(|s| s.name == e.kind.name())
                .with_context(|| format!("manifest does not list section {}", e.kind.name()))?;
            ensure!(
                info.sha256 == hex_encode(&e.sha256)
                    && info.stored_bytes == e.stored_len
                    && info.raw_bytes == e.raw_len,
                "manifest digest for {} does not match the section directory",
                e.kind.name()
            );
        }
        ensure!(
            manifest.sections.len() + 1 == self.entries.len(),
            "manifest lists sections the package does not contain"
        );
        Ok(manifest)
    }
}

// ---------------------------------------------------------------------------
// Manifest
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PackageKind {
    /// ES2025+ JS/TS (or `--link runtime` unit) on the shared Script `L0`.
    #[serde(rename = "l0-script")]
    L0Script,
    /// `--node-compat` JS on the shared node-compat `L0`.
    #[serde(rename = "l0-node")]
    L0Node,
    /// Native WASI `.wasm` on its own Slot 0 pass-through runtime.
    #[serde(rename = "standalone-wasm")]
    StandaloneWasm,
}

impl PackageKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::L0Script => "l0-script",
            Self::L0Node => "l0-node",
            Self::StandaloneWasm => "standalone-wasm",
        }
    }

    pub fn l0_linked(self) -> bool {
        !matches!(self, Self::StandaloneWasm)
    }
}

/// How requests reach the app (and whether it serves at all).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AppHandler {
    /// `serve(handler)` / `export default` JS: HTTP bridge framing.
    JsHttp,
    /// A raw `__es.module_host` handler: body (or path) in, text out.
    JsRaw,
    /// `offscript.http.dispatch` Wasm: HTTP bridge framing in, flat
    /// `STATUS\nname\tvalue\n\nbody` (or `B`-framed) bytes out.
    WasmHttpDispatch,
    /// Run-to-completion script / command: packaged, not served.
    Script,
}

impl AppHandler {
    pub fn serves_http(self) -> bool {
        !matches!(self, Self::Script)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SectionInfo {
    pub name: String,
    pub stored_bytes: u64,
    pub raw_bytes: u64,
    pub compression: String,
    pub sha256: String,
}

/// A volume the app needs at run time (`--volume /nvme[:MIN_MB]`). The
/// package carries only this requirement, never disk contents: the app's
/// volume is created with `offscript vm volume create` and attached by the
/// runtime at start. A list so named volumes and other mount points can be
/// added later; today at most one entry, mounted at `/nvme`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VolumeRequirement {
    /// Volume name within the app (`data` unless named).
    pub name: String,
    /// Guest mount point (always `/nvme` today).
    pub mount: String,
    /// Smallest volume the app accepts (`0`: any size).
    pub min_size_bytes: u64,
}

/// The only guest mount point a volume can have today.
pub const VOLUME_MOUNT: &str = "/nvme";
/// Name of a volume declared without one.
pub const DEFAULT_VOLUME_NAME: &str = "data";

/// Checks a manifest's volume list against what this runtime can attach.
pub fn validate_volume_requirements(volumes: &[VolumeRequirement]) -> Result<()> {
    ensure!(volumes.len() <= 1, "a package can declare at most one volume (got {})", volumes.len());
    for v in volumes {
        crate::unikernel_volume::validate_volume_name(&v.name)?;
        ensure!(v.mount == VOLUME_MOUNT, "volume `{}` mounts at {}; only {VOLUME_MOUNT} is supported", v.name, v.mount);
        ensure!(
            v.min_size_bytes <= crate::unikernel_volume::MAX_VOLUME_MB << 20,
            "volume `{}` requires {} MiB (max {})",
            v.name,
            v.min_size_bytes >> 20,
            crate::unikernel_volume::MAX_VOLUME_MB
        );
    }
    Ok(())
}

/// One `--static-dir HOST::GUEST` directory in the `static-files` section.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StaticDirInfo {
    pub guest_path: String,
    pub files: u64,
    pub dirs: u64,
    pub file_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct L1Info {
    pub pages: u64,
    /// `true`: one layer holding `L0 + L1` (standalone Wasm; no shared `L0`).
    pub self_contained: bool,
    pub init_console: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackageManifest {
    pub format_version: u32,
    pub name: String,
    pub version: String,
    pub kind: PackageKind,
    pub handler: AppHandler,
    /// Input file name and SHA-256.
    pub source: String,
    pub source_sha256: String,
    /// Guest entry export and `CALL_*` kind used for `$init`.
    pub entry_export: String,
    pub call_kind: u32,
    /// Export a synthesized `wasi:cli/run@0.2.1#run` calls during `$init`
    /// (`_initialize` / `_start` of a WASI reactor or command).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub init_shim: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime_id: Option<String>,
    /// Ring-0 kernel ELF and Slot 0 identity the checkpoint was taken on.
    pub elf_sha256: String,
    pub slot0_sha256: String,
    /// The shared `L0` snapshot `l1.snap` is a delta of (`L0`-linked kinds).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub l0_sha256: Option<String>,
    pub gc_heap_bytes: u64,
    pub slot3_bytes: u64,
    pub host_cap_flags: u32,
    /// Guest `fetch()` is served by the host (subject to the egress policy).
    pub host_fetch: bool,
    pub env: BTreeMap<String, String>,
    pub egress_allow: Vec<String>,
    pub egress_deny_all: bool,
    /// Volumes the app needs attached at run time (at most one, `/nvme`).
    /// A package that declares one has no `l1.snap`: `$init` runs at every
    /// start against the attached volume.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub volumes: Vec<VolumeRequirement>,
    /// Read-only directories mounted into the guest (`--static-dir`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub static_dirs: Vec<StaticDirInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub healthcheck_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub l1: Option<L1Info>,
    /// Digests of every other section (the directory repeats them).
    pub sections: Vec<SectionInfo>,
    pub built_at_unix: u64,
    pub offscript_version: String,
}

impl PackageManifest {
    pub fn section(&self, kind: SectionKind) -> Option<&SectionInfo> {
        self.sections.iter().find(|s| s.name == kind.name())
    }
}

// ---------------------------------------------------------------------------
// Egress rules
// ---------------------------------------------------------------------------

/// Parsed `--allow-egress` rules on top of [`EgressPolicy`]: `CIDR`, `IP`,
/// `IP:PORT`, `NAME`, `*.NAME` and `NAME:PORT`.
#[derive(Debug, Clone)]
pub struct EgressRules {
    pub deny_all: bool,
    policy: EgressPolicy,
    /// Lower-case DNS names (`*.` = any subdomain) with an optional port.
    names: Vec<(String, Option<u16>)>,
}

impl EgressRules {
    pub fn parse(allow: &[String], deny_all: bool) -> Result<Self> {
        let mut policy = EgressPolicy::public_internet_only();
        let mut names = Vec::new();
        for rule in allow {
            let rule = rule.trim();
            ensure!(!rule.is_empty(), "empty --allow-egress rule");
            if let Some((net, prefix)) = rule.split_once('/') {
                let ip: Ipv4Addr = net.parse().with_context(|| format!("bad CIDR `{rule}`"))?;
                let prefix: u8 = prefix.parse().with_context(|| format!("bad CIDR `{rule}`"))?;
                ensure!(prefix <= 32, "bad CIDR prefix in `{rule}`");
                policy = policy.allow_cidr(ip, prefix);
                continue;
            }
            let (host, port) = match rule.rsplit_once(':') {
                Some((h, p)) => {
                    let port: u16 = p.parse().with_context(|| format!("bad port in `{rule}`"))?;
                    (h, Some(port))
                }
                None => (rule, None),
            };
            if let Ok(ip) = host.parse::<Ipv4Addr>() {
                policy = match port {
                    Some(p) => policy.allow_host_port(ip, p),
                    None => policy.allow_cidr(ip, 32),
                };
                continue;
            }
            let name = host.trim_end_matches('.').to_ascii_lowercase();
            let bare = name.strip_prefix("*.").unwrap_or(&name);
            ensure!(
                !bare.is_empty()
                    && bare.split('.').all(|l| {
                        !l.is_empty() && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
                    }),
                "bad --allow-egress host `{rule}` (expected IP[:PORT], CIDR or NAME[:PORT])"
            );
            names.push((name, port));
        }
        Ok(Self { deny_all, policy, names })
    }

    fn name_matches(pattern: &str, name: &str) -> bool {
        match pattern.strip_prefix("*.") {
            Some(suffix) => {
                name.len() > suffix.len() + 1
                    && name.ends_with(suffix)
                    && name.as_bytes()[name.len() - suffix.len() - 1] == b'.'
            }
            None => pattern == name,
        }
    }

    /// Whether `name` (any port) is explicitly allowed by a name rule.
    pub fn allows_name(&self, name: &str) -> bool {
        let name = name.trim_end_matches('.').to_ascii_lowercase();
        !self.deny_all && self.names.iter().any(|(p, _)| Self::name_matches(p, &name))
    }

    /// Whether a connection to `name:port` is allowed by a name rule.
    pub fn allows_name_port(&self, name: &str, port: u16) -> bool {
        let name = name.trim_end_matches('.').to_ascii_lowercase();
        !self.deny_all
            && self
                .names
                .iter()
                .any(|(p, rp)| Self::name_matches(p, &name) && rp.is_none_or(|rp| rp == port))
    }

    /// Whether an address (reached by IP or via DNS) is allowed.
    pub fn allows_ip(&self, ip: std::net::IpAddr) -> bool {
        if self.deny_all {
            return false;
        }
        match ip {
            std::net::IpAddr::V4(v4) => self.policy.allows_ip(v4),
            // The IPv4 policy cannot vet IPv6 ranges: refuse them.
            std::net::IpAddr::V6(v6) => v6.to_ipv4_mapped().is_some_and(|v4| self.policy.allows_ip(v4)),
        }
    }

    pub fn allows_endpoint(&self, ip: std::net::IpAddr, port: u16) -> bool {
        if self.deny_all {
            return false;
        }
        match ip {
            std::net::IpAddr::V4(v4) => self.policy.allows_endpoint(v4, port),
            std::net::IpAddr::V6(_) => self.allows_ip(ip),
        }
    }
}

// ---------------------------------------------------------------------------
// `offscript vm package`
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default)]
pub struct PackageOptions {
    pub input: PathBuf,
    pub output: PathBuf,
    pub name: Option<String>,
    pub version: Option<String>,
    /// `.ts`: `Some(false)` = strict native TS (`--mode native`).
    pub mode_js: Option<bool>,
    pub node_compat: bool,
    pub host_fetch: Option<bool>,
    /// Entry export for native / standalone Wasm.
    pub export: Option<String>,
    pub env: Vec<(String, String)>,
    /// Volumes the app needs at run time (`--volume`; at most one, `/nvme`).
    pub volumes: Vec<VolumeRequirement>,
    pub allow_egress: Vec<String>,
    pub deny_egress: bool,
    pub gc_heap_mb: Option<u64>,
    pub memory_mb: Option<u64>,
    pub healthcheck: Option<String>,
    pub no_l1: bool,
    /// `(host dir, guest path)`: packaged read-only directories.
    pub static_dirs: Vec<(PathBuf, String)>,
    pub cache_dir: Option<PathBuf>,
    pub unikernel_elf: Option<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct PackageReport {
    pub output: PathBuf,
    pub manifest: PackageManifest,
    pub package_bytes: u64,
    pub package_sha256: String,
    pub compile_ms: f64,
    pub precompile_ms: f64,
    pub init_ms: f64,
    /// Archiving `--static-dir` directories.
    pub static_ms: f64,
    pub total_ms: f64,
    /// Status of the package-time healthcheck turn (`--healthcheck`).
    pub healthcheck_status: Option<u16>,
}

/// A compiled unit plus everything needed to boot it.
struct BuiltUnit {
    kind: PackageKind,
    handler: AppHandler,
    unit_cwasm: Vec<u8>,
    runtime_id: Option<String>,
    /// Standalone Slot 0 pass-through runtime.
    runtime_cwasm: Option<Vec<u8>>,
    entry_export: String,
    call_kind: u32,
    init_shim: Option<String>,
    script_sources: std::collections::HashMap<(u64, u32), String>,
    compile_ms: f64,
    precompile_ms: f64,
}

fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

/// App names route requests (`Host: <name>.<domain>`) and name state
/// directories: lower-case DNS labels only.
pub fn validate_app_name(name: &str) -> Result<()> {
    ensure!(
        !name.is_empty()
            && name.len() <= 63
            && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            && !name.starts_with('-')
            && !name.ends_with('-'),
        "invalid app name `{name}`: use 1-63 lower-case letters, digits or `-` (a DNS label)"
    );
    Ok(())
}

fn default_app_name(input: &Path) -> String {
    let stem = input.file_stem().and_then(|s| s.to_str()).unwrap_or("app");
    let mut out: String = stem
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' })
        .collect();
    out = out.trim_matches('-').to_owned();
    out.truncate(63);
    if out.is_empty() { "app".to_owned() } else { out }
}

fn extension(path: &Path) -> String {
    path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase()
}

/// Build a `.offspkg` from `opts.input`.
pub fn package(opts: &PackageOptions) -> Result<PackageReport> {
    let t_total = Instant::now();
    let name = opts.name.clone().unwrap_or_else(|| default_app_name(&opts.input));
    validate_app_name(&name)?;
    let version = opts.version.clone().unwrap_or_else(|| "0.1.0".to_owned());
    ensure!(
        !version.is_empty() && version.len() <= 64 && !version.chars().any(char::is_whitespace),
        "invalid --version `{version}`"
    );
    EgressRules::parse(&opts.allow_egress, opts.deny_egress)?;
    ensure!(
        !(opts.deny_egress && !opts.allow_egress.is_empty()),
        "--deny-egress cannot be combined with --allow-egress"
    );
    let env: BTreeMap<String, String> = opts.env.iter().cloned().collect();
    let healthcheck = match &opts.healthcheck {
        Some(p) => {
            ensure!(p.starts_with('/') && !p.contains(char::is_whitespace), "--healthcheck must be an absolute path");
            Some(p.clone())
        }
        None => None,
    };
    validate_volume_requirements(&opts.volumes)?;

    let source_bytes = fs::read(&opts.input).with_context(|| format!("reading {}", opts.input.display()))?;
    let source_sha256 = hex_encode(&sha256_bytes(&source_bytes));
    let prewarm = PrewarmOptions { cache_dir: opts.cache_dir.clone(), unikernel_elf: opts.unikernel_elf.clone() };

    let ext = extension(&opts.input);
    let built = match ext.as_str() {
        "js" | "mjs" | "cjs" => build_js_unit(opts, String::from_utf8(source_bytes).context("JS source is not UTF-8")?, false)?,
        "ts" if opts.mode_js != Some(false) => {
            build_js_unit(opts, String::from_utf8(source_bytes).context("TS source is not UTF-8")?, true)?
        }
        "ts" => {
            ensure!(!opts.node_compat, "--node-compat requires --mode js");
            let source = String::from_utf8(source_bytes).context("TS source is not UTF-8")?;
            let t = Instant::now();
            crate::set_wat_text(false);
            let artifact = on_large_stack(move || crate::compile_native(&source))
                .context("native TypeScript compilation (pass --mode js for ES2025+ apps)")?;
            let compile_ms = ms(t);
            let mut b = build_wasm_unit(opts, &artifact.wasm)?;
            b.compile_ms += compile_ms;
            b
        }
        "wasm" => build_wasm_unit(opts, &source_bytes)?,
        "wat" => {
            let wasm = wat::parse_bytes(&source_bytes).context("parsing .wat")?.into_owned();
            build_wasm_unit(opts, &wasm)?
        }
        "cwasm" => build_cwasm_unit(&source_bytes)?,
        other => bail!("unsupported package input `.{other}` (expected .js, .mjs, .ts, .wasm, .wat or .cwasm)"),
    };

    // Slot 3 and GC heap: `L0`-linked apps inherit the shared `L0`'s sizes.
    let (slot3_bytes, gc_heap_bytes) = if built.kind.l0_linked() {
        let slot3 = DEFAULT_SLOT3_SIZE as u64;
        if let Some(mb) = opts.memory_mb {
            ensure!(
                mb << 20 == slot3,
                "--memory-mb {mb}: L0-linked JS packages share the prewarmed L0's {} MiB Slot 3 \
                 (package a standalone .wasm for a custom guest memory size)",
                slot3 >> 20
            );
        }
        if let Some(mb) = opts.gc_heap_mb {
            ensure!(
                mb << 20 == DEFAULT_GC_HEAP_BYTES,
                "--gc-heap-mb {mb}: L0-linked JS packages share the prewarmed L0's {} MiB GC heap",
                DEFAULT_GC_HEAP_BYTES >> 20
            );
        }
        (slot3, DEFAULT_GC_HEAP_BYTES)
    } else {
        let mb = opts.memory_mb.unwrap_or(DEFAULT_STANDALONE_SLOT3_MB);
        ensure!((8..=4096).contains(&mb), "--memory-mb must be between 8 and 4096");
        let gc = opts.gc_heap_mb.unwrap_or(DEFAULT_GC_HEAP_BYTES >> 20);
        ensure!((1..=1024).contains(&gc) && gc < mb, "--gc-heap-mb must be between 1 and --memory-mb");
        (mb << 20, gc << 20)
    };

    let host_fetch = opts.host_fetch.unwrap_or(true) && !opts.deny_egress;
    let mut manifest = PackageManifest {
        format_version: PACKAGE_FORMAT_VERSION,
        name,
        version,
        kind: built.kind,
        handler: built.handler,
        source: opts.input.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned()),
        source_sha256,
        entry_export: built.entry_export.clone(),
        call_kind: built.call_kind,
        init_shim: built.init_shim.clone(),
        runtime_id: built.runtime_id.clone(),
        elf_sha256: String::new(),
        slot0_sha256: String::new(),
        l0_sha256: None,
        gc_heap_bytes,
        slot3_bytes,
        host_cap_flags: HOST_CAP_ALL,
        host_fetch,
        env,
        egress_allow: opts.allow_egress.clone(),
        egress_deny_all: opts.deny_egress,
        volumes: opts.volumes.clone(),
        static_dirs: Vec::new(),
        healthcheck_path: healthcheck,
        l1: None,
        sections: Vec::new(),
        built_at_unix: now_unix(),
        offscript_version: env!("CARGO_PKG_VERSION").to_owned(),
    };

    // Read-only static directories: archived into the package, and mounted
    // straight from the host directories for a script package's boot.
    let t_static = Instant::now();
    let static_section = build_static_section(&opts.static_dirs)?;
    let static_ms = ms(t_static);
    let static_mounts: Vec<(String, PathBuf)> = opts
        .static_dirs
        .iter()
        .map(|(host, guest)| Ok((guest.clone(), fs::canonicalize(host)?)))
        .collect::<Result<_>>()?;
    if let Some((_, infos)) = &static_section {
        manifest.static_dirs = infos.clone();
    }

    // Script packages boot once: `$init` up to `HC_READY_FOR_REQUEST` on the
    // shared preloaded runtime, capture `L1`, then run the optional
    // healthcheck turn on the same VM. A package that declares a volume is
    // never booted here: its `$init` belongs with the app's volume. A native
    // Wasm package is never booted here either: it is compiled code, a
    // manifest and static files, and every deploy start boots it fresh.
    let boot = !opts.no_l1 && manifest.volumes.is_empty() && built.kind.l0_linked();
    let kvm = if boot { Some(offscript_unikernel_vmm::ring_backend::open_kvm().context("opening /dev/kvm")?) } else { None };
    let t_init = Instant::now();
    let mut l1_bytes: Option<Vec<u8>> = None;
    let mut healthcheck_vm: Option<WarmVm> = None;
    // The VM's memory slots point into the kernel image and `L0` template:
    // they must outlive it.
    let mut keep_cache: Option<LoadedL0Cache> = None;
    let request_loop = built.handler.serves_http();
    let wasi = wasi_config_for(&manifest, &built.script_sources, &[], &static_mounts);
    match built.kind {
        PackageKind::L0Script | PackageKind::L0Node => {
            let node = built.kind == PackageKind::L0Node;
            let rt_id = built.runtime_id.as_deref().expect("L0-linked unit has a runtime id");
            let cache = load_or_prewarm_variant(&prewarm, Some(rt_id), node)?;
            manifest.elf_sha256 = cache.manifest.elf_sha256.clone();
            manifest.slot0_sha256 = cache.manifest.slot0_sha256.clone();
            manifest.l0_sha256 = Some(cache.manifest.l0_sha256.clone());
            if boot {
                let spec = BootSpec {
                    kernel: &cache.kernel,
                    l0: &cache.l0_template,
                    l0_parent: cache.l0_sha256,
                    unit_cwasm: &built.unit_cwasm,
                    manifest: &manifest,
                    wasi: wasi.as_ref(),
                };
                let kvm = kvm.as_ref().expect("opened for the package-time boot");
                let (vm, layer, console) = spec.cold_boot(kvm, None, request_loop)?;
                manifest.l1 = Some(l1_info(&layer, false, &console));
                l1_bytes = Some(layer.to_bytes(true)?);
                healthcheck_vm = Some(vm);
            }
            keep_cache = Some(cache);
        }
        PackageKind::StandaloneWasm => {
            let elf_path = find_unikernel_elf(
                opts.unikernel_elf.as_deref(),
                resolve_cache_dir(opts.cache_dir.as_deref()).ok().as_deref(),
            )?;
            // Provenance only: nothing restores against this kernel build.
            let elf = fs::read(&elf_path).with_context(|| format!("reading {}", elf_path.display()))?;
            manifest.elf_sha256 = hex_encode(&sha256_bytes(&elf));
        }
    }
    let init_ms = ms(t_init);

    let healthcheck_status = match healthcheck_vm.as_mut() {
        Some(vm) => package_healthcheck(vm, &manifest),
        None => Ok(None),
    };
    if let Some(mut vm) = healthcheck_vm {
        let _ = vm.shutdown();
    }
    drop(keep_cache);
    let healthcheck_status = healthcheck_status?;

    let mut sections = vec![OutSection::zstd(SectionKind::UnitCwasm, &built.unit_cwasm)?];
    if let Some(rt) = &built.runtime_cwasm {
        sections.push(OutSection::zstd(SectionKind::RuntimeCwasm, rt)?);
    }
    if let Some(l1) = l1_bytes {
        // Already an `OFFSSNP1` zstd layer: stored as is.
        sections.push(OutSection::raw(SectionKind::L1Snapshot, l1));
    }
    if let Some((section, _)) = static_section {
        sections.push(section);
    }
    manifest.sections = sections.iter().map(OutSection::info).collect();
    let manifest_json = serde_json::to_vec_pretty(&manifest)?;
    sections.insert(0, OutSection::raw(SectionKind::Manifest, manifest_json));
    let (package_bytes, digest) = write_container(&opts.output, &sections)?;

    Ok(PackageReport {
        output: opts.output.clone(),
        manifest,
        package_bytes,
        package_sha256: hex_encode(&digest),
        compile_ms: built.compile_ms,
        precompile_ms: built.precompile_ms,
        init_ms,
        static_ms,
        total_ms: ms(t_total),
        healthcheck_status,
    })
}

fn l1_info(layer: &SnapshotLayer, self_contained: bool, console: &str) -> L1Info {
    let mut init_console = console.to_owned();
    if init_console.len() > MAX_INIT_CONSOLE {
        let mut cut = MAX_INIT_CONSOLE;
        while !init_console.is_char_boundary(cut) {
            cut -= 1;
        }
        init_console.truncate(cut);
    }
    L1Info {
        pages: layer.pages.len() as u64,
        self_contained,
        init_console,
    }
}

fn build_js_unit(opts: &PackageOptions, raw: String, is_ts: bool) -> Result<BuiltUnit> {
    let node_compat = opts.node_compat;
    let t = Instant::now();
    let (js, hints) = if is_ts {
        crate::checked_javascript_with_node_compat_and_hints(&raw, true, node_compat)
            .with_context(|| format!("type-checking {}", opts.input.display()))?
    } else {
        (raw, crate::TypeHints::default())
    };
    let (js_source, handler_kind) = analyze_and_prepare_http_source(&js, false);
    let handler = match handler_kind {
        HandlerKind::Http => AppHandler::JsHttp,
        HandlerKind::Raw => AppHandler::JsRaw,
        HandlerKind::Script => AppHandler::Script,
    };
    let js_opts = crate::JavascriptOptions { node_compat, ..Default::default() };
    crate::set_wat_text(false);
    let artifact = on_large_stack(move || crate::units::compile_script_with_hints(&js_source, js_opts, &hints))
        .context("compiling --link runtime script unit")?;
    let compile_ms = ms(t);
    let runtime_id = current_script_runtime_id_for(node_compat)?;
    let script_sources = parse_embedded_script_sources(&artifact.wasm);
    let t = Instant::now();
    let unit_cwasm = precompile_for_unikernel(&artifact.wasm, DEFAULT_GC_HEAP_BYTES)
        .context("precompiling unit.cwasm")?;
    Ok(BuiltUnit {
        kind: if node_compat { PackageKind::L0Node } else { PackageKind::L0Script },
        handler,
        unit_cwasm,
        runtime_id: Some(runtime_id),
        runtime_cwasm: None,
        entry_export: RUN_EXPORT.to_owned(),
        call_kind: CALL_OFFSCRIPT_RUN,
        init_shim: None,
        script_sources,
        compile_ms,
        precompile_ms: ms(t),
    })
}

/// Which runtime variant an Offscript unit importing `rt_id` links against.
fn l0_variant_for(rt_id: &str, prefer_node: bool) -> Result<PackageKind> {
    if rt_id == current_script_runtime_id_for(false)? {
        Ok(PackageKind::L0Script)
    } else if rt_id == current_script_runtime_id_for(true)? {
        Ok(PackageKind::L0Node)
    } else {
        bail!(
            "unit links against runtime `{rt_id}`, which this offscript build does not provide \
             (recompile the unit{})",
            if prefer_node { " with --node-compat" } else { "" }
        )
    }
}

#[path = "unikernel_package_pbkdf2.rs"]
mod guest_pbkdf2;

fn build_wasm_unit(opts: &PackageOptions, wasm: &[u8]) -> Result<BuiltUnit> {
    use std::borrow::Cow;
    let mut shape = WasmShape::parse(wasm)?;
    if let Some(rt_id) = shape.runtime_import.clone() {
        // A `--link runtime` Offscript unit: boots on the matching shared `L0`.
        let kind = l0_variant_for(&rt_id, opts.node_compat)?;
        let t = Instant::now();
        let unit_cwasm = precompile_for_unikernel(wasm, DEFAULT_GC_HEAP_BYTES)?;
        return Ok(BuiltUnit {
            kind,
            handler: AppHandler::JsHttp,
            unit_cwasm,
            runtime_id: Some(rt_id),
            runtime_cwasm: None,
            entry_export: RUN_EXPORT.to_owned(),
            call_kind: CALL_OFFSCRIPT_RUN,
            init_shim: None,
            script_sources: parse_embedded_script_sources(wasm),
            compile_ms: 0.0,
            precompile_ms: ms(t),
        });
    }
    ensure!(
        !shape.offscript_whole,
        "whole-program Offscript .wasm is a run-to-completion artifact; package the JS source \
         (or a `--link runtime` unit) instead"
    );
    let t = Instant::now();
    let gc_heap = opts.gc_heap_mb.unwrap_or(DEFAULT_GC_HEAP_BYTES >> 20) << 20;
    let (unit_wasm, handler, entry_export, call_kind, init_shim) = if shape.http_dispatch {
        // `$init` runs through `wasi:cli/run@0.2.1#run` (the only entry that
        // continues into the request loop): synthesize it for reactors
        // (`_initialize`) and commands (`_start`).
        if shape.has_export(RUN_EXPORT) {
            (Cow::Borrowed(wasm), AppHandler::WasmHttpDispatch, RUN_EXPORT.to_owned(), CALL_OFFSCRIPT_RUN, None)
        } else {
            let init = ["_initialize", "_start"].into_iter().find(|n| shape.has_export(n));
            let rewritten = add_run_export(wasm, &shape, init)?;
            (Cow::Owned(rewritten), AppHandler::WasmHttpDispatch, RUN_EXPORT.to_owned(), CALL_OFFSCRIPT_RUN, init.map(str::to_owned))
        }
    } else {
        let info = inspect_wasm_module(wasm, opts.export.as_deref())?;
        (Cow::Borrowed(wasm), AppHandler::Script, info.entry_export, info.call_kind, None)
    };
    let unit_wasm = guest_pbkdf2::link(unit_wasm, &mut shape)?;
    let rt_wasm = passthrough_runtime(&shape)?;
    let compile_ms = ms(t);
    let t = Instant::now();
    let (unit_cwasm, runtime_cwasm) = std::thread::scope(|s| -> Result<_> {
        let rt = s.spawn(|| precompile_for_unikernel(&rt_wasm, gc_heap));
        let unit = precompile_for_unikernel(&unit_wasm, gc_heap).context("precompiling unit.cwasm")?;
        let rt = rt.join().unwrap_or_else(|p| std::panic::resume_unwind(p)).context("precompiling runtime.cwasm")?;
        Ok((unit, rt))
    })?;
    Ok(BuiltUnit {
        kind: PackageKind::StandaloneWasm,
        handler,
        unit_cwasm,
        runtime_id: None,
        runtime_cwasm: Some(runtime_cwasm),
        entry_export,
        call_kind,
        init_shim,
        script_sources: std::collections::HashMap::new(),
        compile_ms,
        precompile_ms: ms(t),
    })
}

fn build_cwasm_unit(cwasm: &[u8]) -> Result<BuiltUnit> {
    // A precompiled `--link runtime` unit names its runtime in an import
    // module string (`offscript-runtime:<id>`) kept in the module metadata.
    const MARK: &[u8] = b"offscript-runtime:";
    let Some(at) = cwasm.windows(MARK.len()).position(|w| w == MARK) else {
        bail!(
            "only precompiled `--link runtime` Offscript units can be packaged as .cwasm; \
             package standalone WASI apps from their .wasm (their imports define the Slot 0 runtime)"
        );
    };
    let id: String = cwasm[at + MARK.len()..]
        .iter()
        .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        .map(|&b| b as char)
        .collect();
    ensure!(!id.is_empty(), "malformed runtime id in .cwasm");
    Ok(BuiltUnit {
        kind: l0_variant_for(&id, false)?,
        handler: AppHandler::JsHttp,
        unit_cwasm: cwasm.to_vec(),
        runtime_id: Some(id),
        runtime_cwasm: None,
        entry_export: RUN_EXPORT.to_owned(),
        call_kind: CALL_OFFSCRIPT_RUN,
        init_shim: None,
        script_sources: std::collections::HashMap::new(),
        compile_ms: 0.0,
        precompile_ms: 0.0,
    })
}

// ---------------------------------------------------------------------------
// Standalone Wasm: shape, `run` shim, Slot 0 pass-through runtime
// ---------------------------------------------------------------------------

/// Function imports/exports of a standalone module.
struct WasmShape {
    /// `(module, name, params, results)` of each function import.
    func_imports: Vec<(String, String, Vec<wasmparser::ValType>, Vec<wasmparser::ValType>)>,
    /// Non-function imports (unsupported: the unit must own its memory).
    other_imports: Vec<String>,
    /// `(name, func index)` of function exports.
    func_exports: Vec<(String, u32)>,
    /// Signatures of every function (imported first).
    func_sigs: Vec<Option<(usize, usize)>>,
    type_count: u32,
    pbkdf2: Option<(u32, u32)>,
    http_dispatch: bool,
    /// `offscript-runtime:<id>` import: a `--link runtime` Offscript unit.
    runtime_import: Option<String>,
    /// Imports only whole-program Offscript artifacts use.
    offscript_whole: bool,
}

impl WasmShape {
    fn parse(wasm: &[u8]) -> Result<Self> {
        use wasmparser::{CompositeInnerType, ExternalKind, Parser, Payload, TypeRef};
        let mut types: Vec<Option<(Vec<wasmparser::ValType>, Vec<wasmparser::ValType>)>> = Vec::new();
        let mut func_imports = Vec::new();
        let mut other_imports = Vec::new();
        let mut func_type_idx: Vec<u32> = Vec::new();
        let mut func_exports = Vec::new();
        let mut exported = std::collections::HashSet::new();
        let mut global_exports = std::collections::HashSet::new();
        let mut runtime_import = None;
        let mut offscript_whole = false;
        for payload in Parser::new(0).parse_all(wasm) {
            match payload.context("parsing .wasm")? {
                Payload::TypeSection(reader) => {
                    for group in reader {
                        for sub in group?.into_types() {
                            types.push(match sub.composite_type.inner {
                                CompositeInnerType::Func(f) => Some((f.params().to_vec(), f.results().to_vec())),
                                _ => None,
                            });
                        }
                    }
                }
                Payload::ImportSection(reader) => {
                    for import in reader.into_imports() {
                        let import = import?;
                        if let Some(id) = import.module.strip_prefix("offscript-runtime:") {
                            runtime_import.get_or_insert_with(|| id.to_owned());
                        }
                        offscript_whole |= matches!(
                            import.module,
                            "offscript:engines" | "offscript:intl" | "offscript:temporal" | "offscript:node"
                        );
                        match import.ty {
                            TypeRef::Func(idx) | TypeRef::FuncExact(idx) => {
                                let (p, r) = types
                                    .get(idx as usize)
                                    .and_then(Clone::clone)
                                    .context("import uses a non-function type")?;
                                func_imports.push((import.module.to_owned(), import.name.to_owned(), p, r));
                                func_type_idx.push(idx);
                            }
                            _ => other_imports.push(format!("{}.{}", import.module, import.name)),
                        }
                    }
                }
                Payload::FunctionSection(reader) => {
                    for idx in reader {
                        func_type_idx.push(idx?);
                    }
                }
                Payload::ExportSection(reader) => {
                    for export in reader {
                        let export = export?;
                        match export.kind {
                            ExternalKind::Func | ExternalKind::FuncExact => {
                                func_exports.push((export.name.to_owned(), export.index));
                            }
                            ExternalKind::Global => {
                                global_exports.insert(export.name.to_owned());
                            }
                            _ => {}
                        }
                        exported.insert(export.name.to_owned());
                    }
                }
                _ => {}
            }
        }
        let mut pbkdf2 = None;
        if let Some((_, index)) = func_exports.iter().find(|(n, _)| n == guest_pbkdf2::MARKER) {
            use wasmparser::ValType::I32;
            let ty = *func_type_idx.get(*index as usize).context("invalid PBKDF2 export")?;
            ensure!(
                types.get(ty as usize).and_then(Option::as_ref)
                    .is_some_and(|(p, r)| p == &[I32; 7] && r == &[I32]),
                "PBKDF2 marker must have signature (i32 x 7) -> i32"
            );
            pbkdf2 = Some((*index, ty));
        }
        let func_sigs = func_type_idx
            .iter()
            .map(|&t| types.get(t as usize).and_then(|s| s.as_ref()).map(|(p, r)| (p.len(), r.len())))
            .collect();
        let http_dispatch = func_exports.iter().any(|(n, _)| n == "offscript.http.dispatch")
            && exported.contains("memory")
            && ["fs_http_in", "fs_http_out", "fs_http_out_len"].iter().all(|g| global_exports.contains(*g));
        Ok(Self {
            func_imports,
            other_imports,
            func_exports,
            func_sigs,
            type_count: types.len() as u32,
            pbkdf2,
            http_dispatch,
            runtime_import,
            offscript_whole,
        })
    }

    fn has_export(&self, name: &str) -> bool {
        self.func_exports.iter().any(|(n, _)| n == name)
    }

    fn export_index(&self, name: &str) -> Option<u32> {
        self.func_exports.iter().find(|(n, _)| n == name).map(|&(_, i)| i)
    }
}

/// Re-encode `wasm` with an extra `wasi:cli/run@0.2.1#run: () -> i32` that
/// calls `init` (if any) and returns `0`.
fn add_run_export(wasm: &[u8], shape: &WasmShape, init: Option<&str>) -> Result<Vec<u8>> {
    use wasm_encoder::reencode::{Reencode, RoundtripReencoder};
    use wasm_encoder::{CodeSection, ExportKind, ExportSection, FunctionSection, RawSection, TypeSection};
    use wasmparser::{Parser, Payload};

    let init_idx = match init {
        Some(name) => {
            let idx = shape.export_index(name).context("init export vanished")?;
            ensure!(
                shape.func_sigs.get(idx as usize).copied().flatten() == Some((0, 0)),
                "`{name}` must have type () -> ()"
            );
            Some(idx)
        }
        None => None,
    };
    let new_type = shape.type_count;
    let new_func = shape.func_sigs.len() as u32;
    let mut module = wasm_encoder::Module::new();
    let mut saw_types = false;
    let mut saw_funcs = false;
    let mut saw_exports = false;
    let mut code: Option<CodeSection> = None;
    let shim_body = || {
        let mut f = wasm_encoder::Function::new([]);
        if let Some(idx) = init_idx {
            f.instructions().call(idx);
        }
        f.instructions().i32_const(0).end();
        f
    };
    let missing_exports = |module: &mut wasm_encoder::Module| {
        let mut ex = ExportSection::new();
        ex.export(RUN_EXPORT, ExportKind::Func, new_func);
        module.section(&ex);
    };
    for payload in Parser::new(0).parse_all(wasm) {
        let payload = payload?;
        // Close an open code section before any following section.
        if code.is_some() && !matches!(payload, Payload::CodeSectionEntry(_)) {
            let mut c = code.take().unwrap();
            c.function(&shim_body());
            module.section(&c);
        }
        match payload {
            Payload::Version { .. } | Payload::End(_) => {}
            Payload::TypeSection(reader) => {
                let mut s = TypeSection::new();
                RoundtripReencoder.parse_type_section(&mut s, reader)?;
                s.ty().function([], [wasm_encoder::ValType::I32]);
                module.section(&s);
                saw_types = true;
            }
            Payload::FunctionSection(reader) => {
                let mut s = FunctionSection::new();
                RoundtripReencoder.parse_function_section(&mut s, reader)?;
                s.function(new_type);
                module.section(&s);
                saw_funcs = true;
            }
            Payload::ExportSection(reader) => {
                let mut s = ExportSection::new();
                RoundtripReencoder.parse_export_section(&mut s, reader)?;
                s.export(RUN_EXPORT, ExportKind::Func, new_func);
                module.section(&s);
                saw_exports = true;
            }
            Payload::CodeSectionStart { .. } => {
                ensure!(saw_types && saw_funcs, "module has code but no type/function section");
                if !saw_exports {
                    missing_exports(&mut module);
                    saw_exports = true;
                }
                code = Some(CodeSection::new());
            }
            Payload::CodeSectionEntry(body) => {
                let r = body.range();
                code.as_mut().context("code entry outside code section")?.raw(&wasm[r.start as usize..r.end as usize]);
            }
            other => {
                if let Some((id, range)) = other.as_section() {
                    // Exports precede start/element/datacount/code/data.
                    if !saw_exports && matches!(id, 8 | 9 | 10 | 11 | 12) {
                        missing_exports(&mut module);
                        saw_exports = true;
                    }
                    module.section(&RawSection { id, data: &wasm[range.start as usize..range.end as usize] });
                }
            }
        }
    }
    if let Some(mut c) = code.take() {
        c.function(&shim_body());
        module.section(&c);
    }
    ensure!(saw_types && saw_funcs, "module defines no functions");
    // `precompile_for_unikernel` validates the result.
    Ok(module.finish())
}

/// A Slot 0 runtime that imports exactly the unit's function imports from
/// the Ring-0 host and re-exports them by name (`L0` wake-up links unit
/// imports against runtime exports by name).
fn passthrough_runtime(shape: &WasmShape) -> Result<Vec<u8>> {
    use wasm_encoder::reencode::{Reencode, RoundtripReencoder};
    use wasm_encoder::{CodeSection, EntityType, ExportKind, ExportSection, FunctionSection, ImportSection, TypeSection};
    ensure!(
        shape.other_imports.is_empty(),
        "standalone Wasm must define its own memory/tables/globals (imports {:?} are not provided)",
        shape.other_imports
    );
    let mut types = TypeSection::new();
    let mut imports = ImportSection::new();
    let mut exports = ExportSection::new();
    let mut seen = std::collections::HashSet::new();
    let mut n = 0u32;
    for (module, name, params, results) in &shape.func_imports {
        if !seen.insert(name.as_str()) {
            // Same name from two modules: identical signatures share one export.
            ensure!(
                shape.func_imports.iter().filter(|(_, n2, ..)| n2 == name).all(|(_, _, p, r)| p == params && r == results),
                "import name `{name}` is used with different signatures; the Slot 0 runtime links by name"
            );
            continue;
        }
        let p: Vec<_> = params.iter().map(|t| RoundtripReencoder.val_type(*t)).collect::<Result<_, _>>()?;
        let r: Vec<_> = results.iter().map(|t| RoundtripReencoder.val_type(*t)).collect::<Result<_, _>>()?;
        types.ty().function(p, r);
        imports.import(module, name, EntityType::Function(n));
        exports.export(name, ExportKind::Func, n);
        n += 1;
    }
    types.ty().function([], []);
    let mut funcs = FunctionSection::new();
    funcs.function(n);
    exports.export("func/fs_runtime_start", ExportKind::Func, n);
    let mut code = CodeSection::new();
    let mut f = wasm_encoder::Function::new([]);
    f.instructions().end();
    code.function(&f);
    let mut module = wasm_encoder::Module::new();
    module.section(&types).section(&imports).section(&funcs).section(&exports).section(&code);
    Ok(module.finish())
}

/// The Slot 0 image of a native Wasm package: the Ring-0 kernel ELF plus
/// the package's WASI pass-through runtime.
#[cfg(feature = "http")]
fn standalone_kernel(elf: &[u8], runtime_cwasm: &[u8]) -> Result<UnikernelImage> {
    UnikernelImage::load_elf_with_capabilities(elf, Some(runtime_cwasm), [None; 4], None, None, HOST_CAP_ALL)
        .context("packing Slot 0 (kernel + WASI pass-through runtime)")
}

/// The `$init` turn of a package: run its entry export up to `HC_READY_FOR_REQUEST`.
fn init_request(manifest: &PackageManifest) -> RunRequest<'_> {
    RunRequest {
        export_name: &manifest.entry_export,
        call_kind: manifest.call_kind,
        gc_heap_initial_bytes: manifest.gc_heap_bytes,
        slot3_size_bytes: manifest.slot3_bytes as usize,
        ..Default::default()
    }
}

/// Everything one cold boot (`L0` → `$init` → `L1`) needs.
struct BootSpec<'a> {
    kernel: &'a UnikernelImage,
    l0: &'a MaterializedSnapshot,
    l0_parent: [u8; 32],
    unit_cwasm: &'a [u8],
    manifest: &'a PackageManifest,
    wasi: Option<&'a WasiConfig>,
}

impl BootSpec<'_> {
    /// Restore `L0`, attach `disk`, run `$init` to `HC_READY_FOR_REQUEST`.
    fn cold_boot(&self, kvm: &Kvm, disk: Option<NvmeDisk>, request_loop: bool) -> Result<(WarmVm, SnapshotLayer, String)> {
        let mut vm = WarmVm::restore_from_layers(kvm, self.kernel, self.l0, &[], Some(self.unit_cwasm), fresh_rng_seed(), 1)
            .context("restoring L0 for $init")?;
        configure_vm(&mut vm, self.manifest, self.wasi);
        if let Some(disk) = disk {
            vm.attach_nvme(NvmeEmulator::new(disk));
        }
        let req = init_request(self.manifest);
        let (layer, mut console) = vm
            .run_to_l1_checkpoint(&req, self.l0_parent, request_loop)
            .context("running $init to HC_READY_FOR_REQUEST")?;
        // `run_to_l1_checkpoint` returns only flushed console bytes; the
        // unflushed tail is still in the `OutputPage` (Slot 3 page 0), and the
        // first request turn resets it. Recover it from the layer's page 0.
        if let Some((_, page)) = layer.pages.iter().find(|(idx, _)| *idx == 0) {
            use offscript_unikernel_abi::{CONSOLE_BUF_CAP, OutputPage};
            let len_at = std::mem::offset_of!(OutputPage, console_len);
            let at = std::mem::offset_of!(OutputPage, console);
            if let Some(len) = page.get(len_at..len_at + 4) {
                let n = (u32::from_le_bytes(len.try_into().unwrap()) as usize).min(CONSOLE_BUF_CAP);
                if let Some(tail) = page.get(at..at + n) {
                    console.push_str(&String::from_utf8_lossy(tail));
                }
            }
        }
        // Persistent volumes never rewind with RAM.
        vm.set_nvme_template(None);
        Ok((vm, layer, console))
    }
}

/// Per-VM host configuration: dynamic compiler (JS kinds) and WASI.
fn configure_vm(vm: &mut WarmVm, manifest: &PackageManifest, wasi: Option<&WasiConfig>) {
    if manifest.kind.l0_linked() {
        vm.set_dynamic_backend(Some(Box::new(crate::unikernel_dynamic::OffscriptDynamicBackend::new(
            crate::unikernel_dynamic::DynamicBackendConfig {
                gc_heap_initial_bytes: manifest.gc_heap_bytes,
                ..Default::default()
            },
        ))));
    }
    if let Some(cfg) = wasi {
        vm.set_wasi_config(cfg.clone());
    }
}

/// `static_dirs`: `(guest path, host dir)` read-only mounts.
fn wasi_config_for(
    manifest: &PackageManifest,
    script_sources: &std::collections::HashMap<(u64, u32), String>,
    overrides: &[(String, String)],
    static_dirs: &[(String, PathBuf)],
) -> Option<WasiConfig> {
    let mut env: BTreeMap<String, String> = manifest.env.clone();
    for (k, v) in overrides {
        env.insert(k.clone(), v.clone());
    }
    let node = manifest.kind == PackageKind::L0Node;
    // WASI programs (Rust `std::env::args`, C `main(argc, argv)`, argument
    // parsers) expect `argv[0]`; an empty argv makes some of them panic.
    let argv0 = !env.is_empty() || node || manifest.kind == PackageKind::StandaloneWasm;
    let cfg = WasiConfig {
        args: if argv0 { vec![manifest.name.clone()] } else { Vec::new() },
        env: env.into_iter().collect(),
        cwd: node.then(|| "/".to_owned()),
        preopens: Vec::new(),
        read_only_preopens: static_dirs.to_vec(),
        stdin: Vec::new(),
        script_sources: script_sources.clone(),
    };
    (cfg.has_host_data() || !cfg.script_sources.is_empty()).then_some(cfg)
}

/// One `GET <healthcheck>` turn on the package-time VM (`None` without one).
fn package_healthcheck(vm: &mut WarmVm, manifest: &PackageManifest) -> Result<Option<u16>> {
    let Some(path) = manifest.healthcheck_path.as_deref() else { return Ok(None) };
    let (status, body) = healthcheck_turn(vm, manifest.handler, path)?;
    ensure!(
        status < 500,
        "healthcheck GET {path} returned {status} at package time: {}",
        String::from_utf8_lossy(&body[..body.len().min(512)])
    );
    Ok(Some(status))
}

/// One `GET path` turn: `(status, body)`.
fn healthcheck_turn(vm: &mut WarmVm, handler: AppHandler, path: &str) -> Result<(u16, Vec<u8>)> {
    let ingress = match handler {
        AppHandler::JsHttp | AppHandler::WasmHttpDispatch => format!("EGET\thttp://localhost{path}\n\n").into_bytes(),
        AppHandler::JsRaw => path.as_bytes().to_vec(),
        AppHandler::Script => bail!("--healthcheck requires an HTTP app"),
    };
    let mut collected = offscript_unikernel_vmm::snapshot::CollectedResponse::default();
    vm.serve_request_streaming(&ingress, None, &mut |ev| collected.push(ev))
        .context("healthcheck turn")?;
    let bytes = collected.into_bytes();
    match parse_status_line(&bytes).filter(|_| handler != AppHandler::JsRaw) {
        Some((status, at)) => {
            // The blank line may directly follow the status line.
            let body = bytes.windows(2).skip(at - 1).position(|w| w == b"\n\n").map_or(&[][..], |i| &bytes[at + i + 1..]);
            Ok((status, body.to_vec()))
        }
        None => Ok((200, bytes)),
    }
}

/// `STATUS\n` prefix of a flat bridge response: `(status, header_start)`.
fn parse_status_line(bytes: &[u8]) -> Option<(u16, usize)> {
    let nl = bytes.iter().take(4).position(|&b| b == b'\n')?;
    if nl != 3 || !bytes[..3].iter().all(u8::is_ascii_digit) {
        return None;
    }
    let status = std::str::from_utf8(&bytes[..3]).ok()?.parse().ok()?;
    Some((status, nl + 1))
}

// ---------------------------------------------------------------------------
// Static directories (`--static-dir HOST::GUEST`)
// ---------------------------------------------------------------------------
//
// `static-files` section (zstd), decoded:
//   "OFFSTAT1"
//   entry* : tag u8 (1 = dir, 2 = file) | dir index u8 | path len u16 | path
//            | file only: len u64 | bytes
//   0u8    : end
// Paths are relative, `/`-separated, parents before children.

const STATIC_MAGIC: &[u8; 8] = b"OFFSTAT1";
const STATIC_END: u8 = 0;
const STATIC_DIR: u8 = 1;
const STATIC_FILE: u8 = 2;
const MAX_STATIC_DIRS: usize = 16;

/// `HOST_DIR::GUEST_PATH`.
fn parse_static_dir_spec(spec: &str) -> Result<(PathBuf, String)> {
    let (host, guest) = spec.split_once("::").context("--static-dir expects HOST_DIR::GUEST_PATH")?;
    Ok((PathBuf::from(host), guest.to_owned()))
}

/// Guest mount points: absolute, normalized, and not over the guest's own
/// `/nvme` volume, `/tmp` tmpfs or `/dev`.
fn validate_static_guest_path(p: &str) -> Result<()> {
    let rel = p.strip_prefix('/').unwrap_or_default();
    ensure!(
        !rel.is_empty() && p.len() <= 255 && static_rel_path_ok(rel),
        "--static-dir guest path `{p}` must be an absolute, normalized path such as /web-vault"
    );
    let top = rel.split('/').next().unwrap_or_default();
    ensure!(!matches!(top, "nvme" | "tmp" | "dev"), "--static-dir cannot mount over /{top}");
    Ok(())
}

/// A relative archive path: no empty, `.` or `..` components, NUL or `\`.
fn static_rel_path_ok(p: &str) -> bool {
    !p.is_empty()
        && p.len() <= usize::from(u16::MAX)
        && p.split('/').all(|c| !c.is_empty() && c != "." && c != ".." && !c.contains(['\0', '\\']))
}

fn write_static_head(w: &mut impl Write, tag: u8, dir: usize, path: &str) -> Result<u64> {
    w.write_all(&[tag, dir as u8])?;
    w.write_all(&(path.len() as u16).to_le_bytes())?;
    w.write_all(path.as_bytes())?;
    Ok(4 + path.len() as u64)
}

/// Archive `dirs` into a `static-files` section, streaming every file through
/// the encoder (only the compressed output is held). Regular files and
/// directories only, in sorted order; symlinks and special files are skipped.
fn build_static_section(dirs: &[(PathBuf, String)]) -> Result<Option<(OutSection, Vec<StaticDirInfo>)>> {
    if dirs.is_empty() {
        return Ok(None);
    }
    ensure!(dirs.len() <= MAX_STATIC_DIRS, "at most {MAX_STATIC_DIRS} --static-dir directories");
    let mut enc = zstd::stream::Encoder::new(Vec::new(), ZSTD_LEVEL)?;
    enc.write_all(STATIC_MAGIC)?;
    let mut raw_len = STATIC_MAGIC.len() as u64;
    let mut infos = Vec::with_capacity(dirs.len());
    for (idx, (host, guest)) in dirs.iter().enumerate() {
        validate_static_guest_path(guest)?;
        ensure!(dirs[..idx].iter().all(|(_, g)| g != guest), "--static-dir guest path {guest} given twice");
        ensure!(host.is_dir(), "--static-dir {} is not a directory", host.display());
        let mut info = StaticDirInfo { guest_path: guest.clone(), files: 0, dirs: 0, file_bytes: 0 };
        let mut stack = vec![(host.clone(), String::new())];
        while let Some((dir, rel)) = stack.pop() {
            let mut entries: Vec<_> = fs::read_dir(&dir)?.collect::<std::io::Result<_>>()?;
            entries.sort_by_key(|e| e.file_name());
            for e in entries {
                let name = e.file_name();
                let name = name.to_str().with_context(|| format!("non-UTF-8 name in {}", dir.display()))?;
                let path = if rel.is_empty() { name.to_owned() } else { format!("{rel}/{name}") };
                ensure!(static_rel_path_ok(&path), "unsupported file name `{path}` in --static-dir");
                let ty = e.file_type()?;
                if ty.is_dir() {
                    raw_len += write_static_head(&mut enc, STATIC_DIR, idx, &path)?;
                    info.dirs += 1;
                    stack.push((e.path(), path));
                } else if ty.is_file() {
                    let mut src = File::open(e.path())?;
                    let len = src.metadata()?.len();
                    raw_len += write_static_head(&mut enc, STATIC_FILE, idx, &path)? + 8 + len;
                    enc.write_all(&len.to_le_bytes())?;
                    let copied = std::io::copy(&mut (&mut src).take(len), &mut enc)?;
                    ensure!(copied == len, "{} changed while packaging", e.path().display());
                    info.files += 1;
                    info.file_bytes += len;
                }
            }
        }
        infos.push(info);
    }
    enc.write_all(&[STATIC_END])?;
    raw_len += 1;
    let stored = enc.finish()?;
    Ok(Some((OutSection { kind: SectionKind::StaticFiles, flags: SECTION_FLAG_ZSTD, raw_len, stored }, infos)))
}

#[cfg(feature = "http")]
/// Reads a section's stored bytes from the package file, hashing them.
struct HashingSectionReader<'a> {
    file: &'a File,
    off: u64,
    end: u64,
    hasher: Sha256,
}

#[cfg(feature = "http")]
impl Read for HashingSectionReader<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = (self.end - self.off).min(buf.len() as u64) as usize;
        if n == 0 {
            return Ok(0);
        }
        let n = self.file.read_at(&mut buf[..n], self.off)?;
        if n == 0 {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
        self.hasher.update(&buf[..n]);
        self.off += n as u64;
        Ok(n)
    }
}

/// Extract a `static-files` section into `dest/d<index>/` (`dest` must be a
/// new, empty directory), streaming from the package file and checking the
/// section digest and decoded length. The caller renames `dest` into place
/// only on success.
#[cfg(feature = "http")]
fn extract_static_section(file: &File, entry: &SectionEntry, dirs: usize, dest: &Path) -> Result<()> {
    ensure!(entry.compressed(), "static-files must be zstd-compressed");
    let mut src = HashingSectionReader { file, off: entry.offset, end: entry.offset + entry.stored_len, hasher: Sha256::new() };
    {
        let mut dec = zstd::stream::Decoder::new(&mut src)?.take(entry.raw_len);
        let mut magic = [0u8; 8];
        dec.read_exact(&mut magic)?;
        ensure!(magic == *STATIC_MAGIC, "static-files: bad magic");
        for d in 0..dirs {
            fs::create_dir(dest.join(format!("d{d}")))?;
        }
        loop {
            let mut tag = [0u8; 1];
            dec.read_exact(&mut tag)?;
            if tag[0] == STATIC_END {
                break;
            }
            let mut head = [0u8; 3];
            dec.read_exact(&mut head)?;
            let d = usize::from(head[0]);
            ensure!(d < dirs, "static-files: directory index {d} out of range");
            let mut path = vec![0u8; usize::from(u16::from_le_bytes([head[1], head[2]]))];
            dec.read_exact(&mut path)?;
            let path = String::from_utf8(path).context("static-files: non-UTF-8 path")?;
            ensure!(static_rel_path_ok(&path), "static-files: invalid path `{path}`");
            let target = dest.join(format!("d{d}")).join(&path);
            match tag[0] {
                // Parents come first; a duplicate entry fails here.
                STATIC_DIR => fs::create_dir(&target).with_context(|| format!("static-files: mkdir {path}"))?,
                STATIC_FILE => {
                    let mut len = [0u8; 8];
                    dec.read_exact(&mut len)?;
                    let len = u64::from_le_bytes(len);
                    let mut out = File::options()
                        .write(true)
                        .create_new(true)
                        .open(&target)
                        .with_context(|| format!("static-files: create {path}"))?;
                    let copied = std::io::copy(&mut (&mut dec).take(len), &mut out)?;
                    ensure!(copied == len, "static-files: {path} is truncated");
                }
                other => bail!("static-files: unknown entry tag {other}"),
            }
        }
        ensure!(dec.limit() == 0, "static-files: decoded length does not match the directory");
        let mut inner = dec.into_inner();
        ensure!(std::io::copy(&mut inner, &mut std::io::sink())? == 0, "static-files: trailing data");
    }
    std::io::copy(&mut src, &mut std::io::sink())?;
    ensure!(
        src.off == src.end && <[u8; 32]>::from(src.hasher.finalize()) == entry.sha256,
        "static-files SHA-256 mismatch (corrupted .offspkg)"
    );
    Ok(())
}

// ---------------------------------------------------------------------------
// `offscript vm inspect`
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
pub struct InspectReport {
    pub path: PathBuf,
    pub package_bytes: u64,
    pub package_sha256: String,
    pub manifest: PackageManifest,
    /// `ok`, `different` or `unknown` (no cache) against this host's `L0`.
    pub l0_compatibility: String,
}

/// Verify every digest of `path` and describe it.
pub fn inspect_package(path: &Path, cache_dir: Option<&Path>) -> Result<InspectReport> {
    let pkg = PackageFile::open(path)?;
    let digest = pkg.verify_package_digest()?;
    for e in pkg.entries() {
        pkg.read_stored(e.kind)?;
    }
    let manifest = pkg.manifest()?;
    let l0_compatibility = l0_compatibility(&manifest, cache_dir);
    Ok(InspectReport {
        path: path.to_path_buf(),
        package_bytes: pkg.len(),
        package_sha256: hex_encode(&digest),
        manifest,
        l0_compatibility,
    })
}

fn l0_compatibility(manifest: &PackageManifest, cache_dir: Option<&Path>) -> String {
    let Some(want) = &manifest.l0_sha256 else {
        return "self-contained".to_owned();
    };
    let Ok(base) = resolve_cache_dir(cache_dir) else { return "unknown".to_owned() };
    let vdir = if manifest.kind == PackageKind::L0Node { base.join("node-compat") } else { base };
    let Ok(bytes) = fs::read(vdir.join("manifest.json")) else { return "unknown (no L0 cache)".to_owned() };
    let Ok(cache) = serde_json::from_slice::<serde_json::Value>(&bytes) else { return "unknown".to_owned() };
    let field = |k: &str| cache.get(k).and_then(|v| v.as_str()).unwrap_or("").to_owned();
    if field("runtime_id") != manifest.runtime_id.clone().unwrap_or_default() {
        "incompatible (runtime id differs: rebuild the package)".to_owned()
    } else if &field("l0_sha256") == want && field("slot0_sha256") == manifest.slot0_sha256 {
        "ok (packaged L1 restores directly)".to_owned()
    } else {
        "runtime ok, L0 differs (deploy re-runs $init once)".to_owned()
    }
}

fn human_bytes(n: u64) -> String {
    if n >= 10 << 20 {
        format!("{:.1} MiB", n as f64 / (1 << 20) as f64)
    } else if n >= 10 << 10 {
        format!("{:.1} KiB", n as f64 / 1024.0)
    } else {
        format!("{n} B")
    }
}

impl InspectReport {
    pub fn render(&self) -> String {
        use std::fmt::Write as _;
        let m = &self.manifest;
        let mut s = String::new();
        let _ = writeln!(s, "{} {} ({})", m.name, m.version, self.path.display());
        let _ = writeln!(s, "  verified     package + {} section SHA-256 digests OK", m.sections.len() + 1);
        let _ = writeln!(s, "  package      {} sha256:{}", human_bytes(self.package_bytes), &self.package_sha256[..16]);
        let _ = writeln!(s, "  kind         {} ({:?} handler)", m.kind.as_str(), m.handler);
        let _ = writeln!(s, "  source       {} sha256:{}", m.source, &m.source_sha256[..16]);
        let _ = writeln!(s, "  entry        {} (call kind {})", m.entry_export, m.call_kind);
        if let Some(shim) = &m.init_shim {
            let _ = writeln!(s, "  init shim    {RUN_EXPORT} -> {shim}");
        }
        if let Some(rt) = &m.runtime_id {
            let _ = writeln!(s, "  runtime      {rt}");
        }
        let _ = writeln!(s, "  L0           {}", self.l0_compatibility);
        let _ = writeln!(
            s,
            "  memory       Slot 3 {} MiB, GC heap {} MiB, host caps {:#x}",
            m.slot3_bytes >> 20,
            m.gc_heap_bytes >> 20,
            m.host_cap_flags
        );
        for sec in &m.sections {
            let _ = writeln!(
                s,
                "  {:<12} {:>10} stored / {:>10} raw ({}) sha256:{}",
                sec.name,
                human_bytes(sec.stored_bytes),
                human_bytes(sec.raw_bytes),
                sec.compression,
                &sec.sha256[..16]
            );
        }
        match &m.l1 {
            Some(l1) => {
                let _ = writeln!(
                    s,
                    "  L1           {} pages{}",
                    l1.pages,
                    if l1.self_contained { ", self-contained (L0 + L1)" } else { ", delta over shared L0" },
                );
            }
            None if !m.volumes.is_empty() => {
                let _ = writeln!(s, "  L1           none: $init runs at every start with the app's volume attached");
            }
            None => {
                let _ = writeln!(s, "  L1           none (deploy runs $init on first boot)");
            }
        }
        for d in &m.static_dirs {
            let _ = writeln!(
                s,
                "  static       {} (read-only): {} files, {} dirs, {}",
                d.guest_path,
                d.files,
                d.dirs,
                human_bytes(d.file_bytes)
            );
        }
        if m.volumes.is_empty() {
            let _ = writeln!(s, "  volume       none (stateless)");
        }
        for v in &m.volumes {
            let _ = writeln!(
                s,
                "  volume       `{}` at {} required{} (not in the package: attached per app at run time)",
                v.name,
                v.mount,
                if v.min_size_bytes > 0 { format!(", at least {} MiB", v.min_size_bytes >> 20) } else { String::new() }
            );
        }
        let egress = if m.egress_deny_all {
            "deny all".to_owned()
        } else if m.egress_allow.is_empty() {
            "public internet only".to_owned()
        } else {
            format!("public internet + {}", m.egress_allow.join(", "))
        };
        let _ = writeln!(s, "  egress       {egress}{}", if m.host_fetch { "" } else { " (host fetch off)" });
        if !m.env.is_empty() {
            let keys: Vec<&str> = m.env.keys().map(String::as_str).collect();
            let _ = writeln!(s, "  env          {}", keys.join(", "));
        }
        if let Some(h) = &m.healthcheck_path {
            let _ = writeln!(s, "  healthcheck  GET {h}");
        }
        s
    }
}

// ---------------------------------------------------------------------------
// CLI
// ---------------------------------------------------------------------------

pub const PACKAGE_HELP: &str = "\
Packaging & self-hosted deployment (docs/unikernel-packaging.md):
  offscript vm package <app.js|app.mjs|app.ts|app.wasm|app.wat|unit.cwasm> -o <app.offspkg>
                       [--name NAME] [--version SEMVER] [--mode js|native] [--node-compat]
                       [--host-fetch|--no-host-fetch] [--export NAME] [--env KEY=VAL]...
                       [--volume /nvme[:MIN_MB]] [--static-dir HOST_DIR::GUEST_PATH]...
                       [--allow-egress HOST:PORT|IP|CIDR|NAME]... [--deny-egress]
                       [--gc-heap-mb MB] [--memory-mb MB] [--healthcheck PATH] [--no-l1]
                       [--cache-dir DIR] [--unikernel-elf PATH]
    --volume /nvme[:MIN_MB]  the app needs its volume attached at /nvme (at least MIN_MB).
                    The package carries no disk: create the volume per app with
                    `vm volume create`; `$init` then runs at every start (no packaged snapshot).
    --no-l1         script apps: do not boot at package time (no packaged L1). Native .wasm/.wat
                    apps are never booted or snapshotted: every deploy start boots them fresh.
  offscript vm inspect <app.offspkg> [--json] [--cache-dir DIR]
  offscript vm deploy [app.offspkg ...] [--apps-dir DIR] [--state-dir DIR]
                      [--listen IP:PORT] [--workers N] [--vcpu-threads N] [--default-app NAME]
                      [--env [APP:]KEY=VAL]... [--admin] [--no-watch] [--reload-ms MS]
                      [--queue N] [--cache-dir DIR] [--unikernel-elf PATH]
                      [--unix-dir DIR [--allow-login [APP:]USER@DOMAIN]... [--allow-tag [APP:]tag:NAME]...
                       [--tailscaled-socket PATH] [--trusted-peer-uid UID]... [--check-tailscale]
                       [--print-tailscale TAILNET [--host-tag tag:NAME]]] [--shutdown-grace-ms MS]
                      (requires --features unikernel-vm,http)
    --local-wal     use one local Greff WAL and SlateDB per state dir (requires unikernel-local-wal).
    --unix-dir DIR  serve each app on DIR/<app>.sock (0600) instead of TCP, for one host
                    tailscaled (`tailscale serve --service=svc:<app> unix:DIR/<app>.sock`);
                    sockets are bound before the packages load (early requests wait) and
                    follow hot reload. --admin serves the health JSON on DIR/_admin.sock
                    only; each query checks the sockets (re-creating a missing one) and
                    tailscaled (503 when degraded; ?app=NAME for one app).
    --allow-login / --allow-tag  verify the caller with tailscaled WhoIs before the app's VM
                    starts (fail closed); without APP: the rule applies to every app.
    --tailscaled-socket PATH  LocalAPI socket (default /run/tailscale/tailscaled.sock);
                    given explicitly, every app requires a verified tailnet identity.
    --trusted-peer-uid UID  accept socket connections only from these uids (0: root tailscaled).
    --check-tailscale  include tailscaled in the health report even without access rules
                    (implied by --allow-* / --tailscaled-socket; the read is cached 5 s).
    --print-tailscale TAILNET  print the serve commands and a policy fragment for the apps.
    --shutdown-grace-ms MS  on SIGTERM/Ctrl-C stop accepting, then let in-flight requests
                    finish for up to MS (default 10000).
";

/// `--help` text: packaging plus `vm volume`.
fn print_help() {
    print!("{PACKAGE_HELP}{}", crate::unikernel_volume::VOLUME_HELP);
}

fn next_value(args: &mut impl Iterator<Item = String>, flag: &str) -> Result<String> {
    args.next().with_context(|| format!("{flag} requires a value"))
}

fn parse_mb(v: &str, flag: &str) -> Result<u64> {
    v.parse::<u64>().with_context(|| format!("{flag} expects a size in MiB, got `{v}`"))
}

/// `offscript vm <package|inspect|deploy> ...`.
pub fn run_cli(subcmd: &str, args: impl Iterator<Item = String>) -> Result<()> {
    let args: Vec<String> = args.collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        print_help();
        return Ok(());
    }
    match subcmd {
        "package" => run_package_cli(args.into_iter()),
        "inspect" => run_inspect_cli(args.into_iter()),
        "deploy" => run_deploy_cli(args.into_iter()),
        "volume" => crate::unikernel_volume::run_cli(args.into_iter()),
        other => bail!("unknown packaging command `{other}`"),
    }
}

/// `--volume [NAME=]MOUNT[:MIN_MB]` (`/nvme`, `/nvme:512`, `db=/nvme:512`).
fn parse_volume_spec(spec: &str) -> Result<VolumeRequirement> {
    let (name, rest) = match spec.split_once('=') {
        Some((n, r)) => (n.to_owned(), r),
        None => (DEFAULT_VOLUME_NAME.to_owned(), spec),
    };
    let (mount, min_mb) = match rest.split_once(':') {
        Some((m, mb)) => (m, parse_mb(mb, "--volume")?),
        None => (rest, 0),
    };
    let v = VolumeRequirement { name, mount: mount.to_owned(), min_size_bytes: min_mb << 20 };
    validate_volume_requirements(std::slice::from_ref(&v)).with_context(|| format!("--volume {spec}"))?;
    Ok(v)
}

/// Env names that usually hold credentials (`ADMIN_TOKEN`, `DB_PASSWORD`, …).
fn looks_secret(key: &str) -> bool {
    let k = key.to_ascii_uppercase();
    ["TOKEN", "SECRET", "PASSWORD", "PASSWD", "PRIVATE", "API_KEY", "CREDENTIAL"].iter().any(|w| k.contains(w))
}

fn run_package_cli(mut args: impl Iterator<Item = String>) -> Result<()> {
    let mut opts = PackageOptions::default();
    let mut input = None;
    let mut output = None;
    let mut json = false;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-o" | "--output" => output = Some(PathBuf::from(next_value(&mut args, &arg)?)),
            "--name" => opts.name = Some(next_value(&mut args, &arg)?),
            "--version" => opts.version = Some(next_value(&mut args, &arg)?),
            "--mode" => {
                opts.mode_js = Some(match next_value(&mut args, &arg)?.as_str() {
                    "js" => true,
                    "native" => false,
                    other => bail!("--mode must be js or native, got {other}"),
                })
            }
            "--native" => opts.mode_js = Some(false),
            "--node-compat" => opts.node_compat = true,
            "--host-fetch" => opts.host_fetch = Some(true),
            "--no-host-fetch" => opts.host_fetch = Some(false),
            "--export" => opts.export = Some(next_value(&mut args, &arg)?),
            "--env" => {
                if let Some(kv) = parse_env_spec(&next_value(&mut args, &arg)?)? {
                    opts.env.push(kv);
                }
            }
            "--volume" => opts.volumes.push(parse_volume_spec(&next_value(&mut args, &arg)?)?),
            "--nvme-size-mb" | "--nvme-seed-dir" | "--keep-init-state" => bail!(
                "{arg} was removed: packages no longer carry disks. Declare storage with \
                 `--volume /nvme[:MIN_MB]` and create it per app with `offscript vm volume create`"
            ),
            "--allow-egress" => opts.allow_egress.push(next_value(&mut args, &arg)?),
            "--deny-egress" => opts.deny_egress = true,
            "--gc-heap-mb" => opts.gc_heap_mb = Some(parse_mb(&next_value(&mut args, &arg)?, &arg)?),
            "--memory-mb" => opts.memory_mb = Some(parse_mb(&next_value(&mut args, &arg)?, &arg)?),
            "--healthcheck" => opts.healthcheck = Some(next_value(&mut args, &arg)?),
            "--no-l1" => opts.no_l1 = true,
            "--static-dir" => opts.static_dirs.push(parse_static_dir_spec(&next_value(&mut args, &arg)?)?),
            "--cache-dir" => opts.cache_dir = Some(PathBuf::from(next_value(&mut args, &arg)?)),
            "--unikernel-elf" => opts.unikernel_elf = Some(PathBuf::from(next_value(&mut args, &arg)?)),
            "--json" => json = true,
            _ if !arg.starts_with('-') && input.is_none() => input = Some(PathBuf::from(arg)),
            other => bail!("unexpected argument to `vm package`: {other}"),
        }
    }
    opts.input = input.context("usage: offscript vm package <INPUT> -o <OUT.offspkg>")?;
    opts.output = output.unwrap_or_else(|| opts.input.with_extension("offspkg"));
    for (key, _) in opts.env.iter().filter(|(k, _)| looks_secret(k)) {
        eprintln!(
            "warning: --env {key} is stored in the package manifest (and any L1); pass secrets at deploy \
             time instead: `vm deploy --env APP:{key}=...`"
        );
    }
    let rep = package(&opts)?;
    if json {
        println!("{}", serde_json::to_string_pretty(&rep.manifest)?);
        return Ok(());
    }
    let m = &rep.manifest;
    eprintln!(
        "Packaged {} {} ({}, {:?}) -> {} ({}, sha256:{})",
        m.name,
        m.version,
        m.kind.as_str(),
        m.handler,
        rep.output.display(),
        human_bytes(rep.package_bytes),
        &rep.package_sha256[..16],
    );
    for s in &m.sections {
        eprintln!("  {:<18} {:>10} ({} raw, {})", s.name, human_bytes(s.stored_bytes), human_bytes(s.raw_bytes), s.compression);
    }
    if let Some(l1) = &m.l1 {
        eprintln!("  L1: {} pages", l1.pages);
    }
    for v in &m.volumes {
        eprintln!(
            "  volume `{}` at {} required{}: attached at every start, before $init runs",
            v.name,
            v.mount,
            if v.min_size_bytes > 0 { format!(" (at least {} MiB)", v.min_size_bytes >> 20) } else { String::new() }
        );
    }
    for d in &m.static_dirs {
        eprintln!("  static {}: {} files, {} dirs, {}", d.guest_path, d.files, d.dirs, human_bytes(d.file_bytes));
    }
    if let Some(status) = rep.healthcheck_status {
        eprintln!("  healthcheck {}: {status}", m.healthcheck_path.as_deref().unwrap_or("/"));
    }
    eprintln!(
        "  compile {:.1} ms, precompile {:.1} ms, {} {:.1} ms, static {:.1} ms, total {:.1} ms",
        rep.compile_ms,
        rep.precompile_ms,
        if m.l1.is_some() { "$init + L1" } else { "no boot" },
        rep.init_ms,
        rep.static_ms,
        rep.total_ms
    );
    Ok(())
}

fn run_inspect_cli(mut args: impl Iterator<Item = String>) -> Result<()> {
    let mut path = None;
    let mut json = false;
    let mut cache_dir = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--json" => json = true,
            "--cache-dir" => cache_dir = Some(PathBuf::from(next_value(&mut args, &arg)?)),
            _ if !arg.starts_with('-') && path.is_none() => path = Some(PathBuf::from(arg)),
            other => bail!("unexpected argument to `vm inspect`: {other}"),
        }
    }
    let path = path.context("usage: offscript vm inspect <APP.offspkg> [--json]")?;
    let rep = inspect_package(&path, cache_dir.as_deref())?;
    if json {
        println!("{}", serde_json::to_string_pretty(&rep)?);
    } else {
        print!("{}", rep.render());
    }
    Ok(())
}

#[cfg(not(feature = "http"))]
fn run_deploy_cli(_: impl Iterator<Item = String>) -> Result<()> {
    bail!("offscript vm deploy requires building offscript with --features unikernel-vm,http")
}

#[cfg(feature = "http")]
fn run_deploy_cli(args: impl Iterator<Item = String>) -> Result<()> {
    deploy::run_deploy_cli(args)
}

#[cfg(feature = "http")]
pub use deploy::{DeployOptions, DeployServer, DeployServerBuilder, NvmeDiskRequest, ProvidedDisk};

#[cfg(feature = "http")]
/// The package's `l1.snap`, unit and (standalone) runtime, decoded once.
pub(crate) struct LoadedPackage {
    pub(crate) manifest: PackageManifest,
    pub(crate) package_sha256: [u8; 32],
    /// The unit's code: script units as bytes (copied into each VM's Slot 1
    /// by the snapshot restore), native Wasm decoded once into the
    /// read-only Slot 1 mapping every VM of this version shares.
    pub(crate) unit: UnitCode,
    pub(crate) runtime_cwasm: Option<Vec<u8>>,
    /// A script package's `l1.snap` as stored (zstd `OFFSSNP1`, ~4x smaller
    /// than decoded); decoded only while a tenant starts. Native Wasm
    /// packages carry none (an older package's section is ignored).
    pub(crate) l1_snap: Option<Vec<u8>>,
    pub(crate) script_sources: std::collections::HashMap<(u64, u32), String>,
    /// The verified package file and its `static-files` entry. The section
    /// is streamed from this descriptor (the same inode that was verified)
    /// when a tenant starts, never held in memory.
    pub(crate) static_files: Option<(Arc<File>, SectionEntry)>,
}

#[cfg(feature = "http")]
/// A loaded package's `unit.cwasm`.
#[derive(Clone)]
pub(crate) enum UnitCode {
    Bytes(Arc<Vec<u8>>),
    Slot1 { mapping: Arc<offscript_unikernel_vmm::HostMapping>, len: usize },
}

#[cfg(feature = "http")]
impl UnitCode {
    fn bytes(&self) -> &[u8] {
        match self {
            Self::Bytes(b) => b,
            Self::Slot1 { mapping, len } => &mapping.as_slice()[..*len],
        }
    }
}

#[cfg(feature = "http")]
impl LoadedPackage {
    pub(crate) fn load(path: &Path) -> Result<Self> {
        let pkg = PackageFile::open(path)?;
        let package_sha256 = pkg.verify_package_digest()?;
        let manifest = pkg.manifest()?;
        validate_app_name(&manifest.name)?;
        let native = manifest.kind == PackageKind::StandaloneWasm;
        let unit = if native {
            let e = pkg.entry(SectionKind::UnitCwasm).context("package has no unit.cwasm")?;
            let len = usize::try_from(e.raw_len)?;
            let mut m = WarmVm::slot1_mapping(len)?;
            pkg.read_section_into(SectionKind::UnitCwasm, &mut m.as_mut_slice()[..len])?;
            UnitCode::Slot1 { mapping: Arc::new(m), len }
        } else {
            UnitCode::Bytes(Arc::new(pkg.read_section(SectionKind::UnitCwasm)?.context("package has no unit.cwasm")?))
        };
        let runtime_cwasm = pkg.read_section(SectionKind::RuntimeCwasm)?;
        ensure!(
            runtime_cwasm.is_some() == native,
            "runtime.cwasm section does not match package kind {}",
            manifest.kind.as_str()
        );
        // Native Wasm never restores a snapshot.
        let l1_snap = if native { None } else { pkg.read_section(SectionKind::L1Snapshot)? };
        // Validate once; the decoded pages are dropped again. A packaged
        // snapshot is disk-free: it never holds NVMe controller state, and a
        // package that needs a volume has none at all.
        if let Some(bytes) = &l1_snap {
            ensure!(manifest.volumes.is_empty(), "package declares a volume but carries l1.snap");
            let layer = SnapshotLayer::from_bytes(bytes).context("decoding l1.snap")?;
            ensure!(layer.nvme_snapshot().is_none(), "l1.snap carries NVMe controller state");
        }
        let static_files = pkg.entry(SectionKind::StaticFiles).cloned();
        ensure!(
            static_files.is_some() == !manifest.static_dirs.is_empty() && manifest.static_dirs.len() <= MAX_STATIC_DIRS,
            "static-files section does not match the manifest's static_dirs"
        );
        for d in &manifest.static_dirs {
            validate_static_guest_path(&d.guest_path)?;
        }
        let static_files = match static_files {
            Some(e) => Some((Arc::new(pkg.file.try_clone()?), e)),
            None => None,
        };
        Ok(Self {
            static_files,
            manifest,
            package_sha256,
            unit,
            runtime_cwasm,
            l1_snap,
            script_sources: std::collections::HashMap::new(),
        })
    }
}

#[cfg(feature = "http")]
/// Load the shared `L0` a package's kind links against.
pub(crate) fn load_l0_for(manifest: &PackageManifest, prewarm: &PrewarmOptions) -> Result<LoadedL0Cache> {
    let rt_id = manifest.runtime_id.as_deref().context("L0-linked package without runtime_id")?;
    let node = manifest.kind == PackageKind::L0Node;
    let local = current_script_runtime_id_for(node)?;
    ensure!(
        local == rt_id,
        "package `{}` was built for runtime `{rt_id}`, this offscript provides `{local}`; rebuild the package",
        manifest.name
    );
    load_or_prewarm_variant(prewarm, Some(rt_id), node)
}

// ---------------------------------------------------------------------------
// `offscript vm deploy`
// ---------------------------------------------------------------------------

/// The multi-tenant `.offspkg` server (`offscript vm deploy`).
#[cfg(feature = "http")]
pub mod deploy {
    use super::*;
    use crate::unikernel_vm::serve::{
        HttpBody, MAX_FETCH_RESPONSE_BYTES, MAX_HTTP_BODY_BYTES, STREAM_CHANNEL_CHUNKS,
        encode_http_ingress, full_body, plain_response, streamed_response,
    };
    use bytes::Bytes;
    use http_body_util::BodyExt;
    use hyper::body::Incoming;
    use hyper::header::{HeaderName, HeaderValue};
    use hyper::service::service_fn;
    use hyper::{Request, Response, StatusCode};
    use hyper_util::rt::TokioIo;
    use offscript_unikernel_abi::SLOT2_INGRESS_MAX_LEN;
    use offscript_unikernel_vmm::host_capabilities::{FetchResponseSpec, OutboundFetchRequest};
    use offscript_unikernel_vmm::snapshot::{HttpStreamEvent, HttpStep, HttpTurn};
    use offscript_unikernel_vmm::ring_backend::{self, BackendSelection, UnikernelBackend};
    use offscript_unikernel_vmm::async_storage::drive_pending_io;
    use offscript_unikernel_vmm::nvme_backend::{PendingNvmeIoMeta, PendingNvmeCompletion};
    use std::collections::HashMap;
    use std::convert::Infallible;
    use std::net::{IpAddr, SocketAddr};
    use std::sync::{Mutex, RwLock};
    use std::time::{Duration, SystemTime};
    use tokio::net::TcpListener;
    use tokio::sync::{mpsc, oneshot, Mutex as AsyncMutex, Semaphore};
    use tokio::task::JoinHandle;

    const DEFAULT_QUEUE: usize = 256;
    const DEFAULT_RELOAD_MS: u64 = 1000;
    const APP_HEADER: &str = "x-offscript-app";
    const ADMIN_PATH: &str = "/__offscript/health";

    // -- Options & builder -------------------------------------------------

    #[derive(Debug, Clone)]
    pub struct DeployOptions {
        /// Explicit `.offspkg` files.
        pub packages: Vec<PathBuf>,
        /// Directory of `.offspkg` files (watched for hot reload).
        pub apps_dir: Option<PathBuf>,
        /// Per-app state: volumes (`<state>/<app>/volumes/`, see
        /// [`crate::unikernel_volume`]) and extracted static files.
        pub state_dir: Option<PathBuf>,
        pub listen: SocketAddr,
        /// Max warm VMs per stateless tenant; tenants with a volume
        /// always run one VM (exclusive attach).
        pub workers: usize,
        /// Concurrent CPU segments across the whole deployment.
        pub vcpu_threads: usize,
        pub default_app: Option<String>,
        /// `--env [APP:]KEY=VAL` overrides (`None` app = every app).
        pub env: Vec<(Option<String>, String, String)>,
        /// Serve `GET /__offscript/health` (otherwise every path is the tenant's).
        pub admin: bool,
        /// Poll `apps_dir` and the explicit files for changes.
        pub watch: bool,
        pub reload_interval: Duration,
        /// Bounded per-tenant request queue (full = `503`).
        pub queue_capacity: usize,
        pub cache_dir: Option<PathBuf>,
        pub unikernel_elf: Option<PathBuf>,
        /// `--unix-dir DIR`: serve every app on its own `DIR/<app>.sock`
        /// (mode `0600`) instead of the TCP `listen` address, for fronting
        /// with one host `tailscaled`. The socket set follows hot reload.
        pub unix_dir: Option<PathBuf>,
        /// `--tailscaled-socket PATH`: LocalAPI socket for WhoIs. When set,
        /// every app requires a verified tailnet identity; otherwise only apps
        /// with an `allow_logins`/`allow_tags` rule do, through
        /// `/run/tailscale/tailscaled.sock`. Needs `unix_dir`.
        pub tailscaled_socket: Option<PathBuf>,
        /// `--allow-login [APP:]LOGIN` (`None` app = every app). Needs `unix_dir`.
        pub allow_logins: Vec<(Option<String>, String)>,
        /// `--allow-tag [APP:]tag:NAME` (`None` app = every app). Needs `unix_dir`.
        pub allow_tags: Vec<(Option<String>, String)>,
        /// `--trusted-peer-uid UID`: when non-empty, socket connections from
        /// other uids are closed before a byte is read. Needs `unix_dir`.
        pub trusted_peer_uids: Vec<u32>,
        /// `--check-tailscale`: the health check also reads `tailscaled`
        /// (backend state, whether each app is published) even when no app
        /// needs an identity. It always does when a `tailscaled` socket is in
        /// use. Needs `unix_dir`.
        pub check_tailscale: bool,
        /// How long the health check reuses a `tailscaled` read (default 5 s).
        pub health_cache: Duration,
        /// `--shutdown-grace-ms`: how long shutdown waits for in-flight
        /// requests after it stops accepting (default 10 s).
        pub shutdown_grace: Duration,
    }

    impl Default for DeployOptions {
        fn default() -> Self {
            Self {
                packages: Vec::new(),
                apps_dir: None,
                state_dir: None,
                listen: ([127, 0, 0, 1], 8080).into(),
                workers: 1,
                vcpu_threads: std::thread::available_parallelism().map_or(1, usize::from),
                default_app: None,
                env: Vec::new(),
                admin: false,
                watch: true,
                reload_interval: Duration::from_millis(DEFAULT_RELOAD_MS),
                queue_capacity: DEFAULT_QUEUE,
                cache_dir: None,
                unikernel_elf: None,
                unix_dir: None,
                tailscaled_socket: None,
                allow_logins: Vec::new(),
                allow_tags: Vec::new(),
                trusted_peer_uids: Vec::new(),
                check_tailscale: false,
                health_cache: DEFAULT_HEALTH_CACHE,
                shutdown_grace: DEFAULT_SHUTDOWN_GRACE,
            }
        }
    }

    impl DeployOptions {
        /// Rejects combinations that would be silently ignored, in
        /// particular access rules that only the Unix-socket front enforces.
        fn validate(&self) -> Result<()> {
            ensure!((1..=Semaphore::MAX_PERMITS).contains(&self.vcpu_threads), "invalid --vcpu-threads");
            ensure!(self.queue_capacity <= Semaphore::MAX_PERMITS, "queue capacity too large");
            ensure!(self.workers > 0, "--workers must be positive");
            ensure!(
                !self.packages.is_empty() || self.apps_dir.is_some(),
                "nothing to deploy: pass .offspkg files and/or --apps-dir"
            );
            if let Some(d) = &self.default_app {
                validate_app_name(d)?;
            }
            if self.unix_dir.is_none() {
                let unenforced = [
                    (!self.allow_logins.is_empty(), "--allow-login"),
                    (!self.allow_tags.is_empty(), "--allow-tag"),
                    (self.tailscaled_socket.is_some(), "--tailscaled-socket"),
                    (!self.trusted_peer_uids.is_empty(), "--trusted-peer-uid"),
                    (self.check_tailscale, "--check-tailscale"),
                ];
                if let Some((_, flag)) = unenforced.iter().find(|(set, _)| *set) {
                    bail!("{flag} is enforced only on --unix-dir sockets; the TCP listener would ignore it");
                }
            }

            for (app, login) in &self.allow_logins {
                if let Some(app) = app {
                    validate_app_name(app).context("--allow-login APP")?;
                }
                validate_login(login)?;
            }
            for (app, tag) in &self.allow_tags {
                if let Some(app) = app {
                    validate_app_name(app).context("--allow-tag APP")?;
                }
                validate_tag(tag)?;
            }
            Ok(())
        }

        /// `--allow-login` values that apply to `app`.
        fn logins_for(&self, app: &str) -> Vec<String> {
            rules_for(&self.allow_logins, app)
        }

        /// `--allow-tag` values that apply to `app`.
        fn tags_for(&self, app: &str) -> Vec<String> {
            rules_for(&self.allow_tags, app)
        }

        /// The `tailscaled` socket the health check reads, if any.
        fn tailscale_socket(&self) -> Option<PathBuf> {
            self.unix_dir.as_ref()?;
            self.whois_socket().or_else(|| {
                self.check_tailscale.then(|| PathBuf::from(crate::unikernel_tailscale::DEFAULT_TAILSCALED_SOCKET))
            })
        }

        /// The LocalAPI socket WhoIs goes through, if any app may need it.
        pub(super) fn whois_socket(&self) -> Option<PathBuf> {
            self.unix_dir.as_ref()?;
            match &self.tailscaled_socket {
                Some(path) => Some(path.clone()),
                None if !self.allow_logins.is_empty() || !self.allow_tags.is_empty() => {
                    Some(PathBuf::from(crate::unikernel_tailscale::DEFAULT_TAILSCALED_SOCKET))
                }
                None => None,
            }
        }
    }

    fn rules_for(rules: &[(Option<String>, String)], app: &str) -> Vec<String> {
        rules
            .iter()
            .filter(|(a, _)| a.as_deref().is_none_or(|a| a == app))
            .map(|(_, v)| v.clone())
            .collect()
    }

    /// Tailscale login names are `user@domain` (`alice@example.com`,
    /// `alice@github`).
    fn validate_login(login: &str) -> Result<()> {
        ensure!(
            login.split_once('@').is_some_and(|(user, domain)| !user.is_empty() && !domain.is_empty())
                && !login.bytes().any(|b| b == b':' || b.is_ascii_whitespace() || b.is_ascii_control()),
            "invalid login `{login}`: expected [APP:]USER@DOMAIN (use --allow-tag for tag:NAME)"
        );
        Ok(())
    }

    /// Tailscale tags are `tag:` plus letters, digits and `-`, starting with
    /// a letter.
    fn validate_tag(tag: &str) -> Result<()> {
        let name = tag.strip_prefix("tag:").unwrap_or("");
        ensure!(
            name.bytes().next().is_some_and(|b| b.is_ascii_alphabetic())
                && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'),
            "invalid tag `{tag}`: expected [APP:]tag:NAME"
        );
        Ok(())
    }

    /// `[APP:]USER@DOMAIN`. Neither part may contain `:`, so the split is
    /// unambiguous.
    fn parse_login_rule(spec: &str) -> Result<(Option<String>, String)> {
        let (app, login) = match spec.split_once(':') {
            Some((app, login)) => (Some(app), login),
            None => (None, spec),
        };
        if let Some(app) = app {
            validate_app_name(app).with_context(|| format!("--allow-login `{spec}`"))?;
        }
        validate_login(login).with_context(|| format!("--allow-login `{spec}`"))?;
        Ok((app.map(str::to_owned), login.to_owned()))
    }

    /// `[APP:]tag:NAME`. The `tag:` prefix is required, so `vault:personal`
    /// is an error rather than a guess.
    fn parse_tag_rule(spec: &str) -> Result<(Option<String>, String)> {
        let (app, tag) = match spec.split_once(':') {
            Some((app, rest)) if rest.starts_with("tag:") => (Some(app), rest),
            _ => (None, spec),
        };
        if let Some(app) = app {
            validate_app_name(app).with_context(|| format!("--allow-tag `{spec}`"))?;
        }
        validate_tag(tag).with_context(|| format!("--allow-tag `{spec}`"))?;
        Ok((app.map(str::to_owned), tag.to_owned()))
    }

    /// What a volume backend factory is asked for: the app volume its
    /// package requires, to be attached at `mount`.
    pub struct NvmeDiskRequest<'a> {
        pub app: &'a str,
        /// Volume name within the app (`data` unless the package names it).
        pub volume: &'a str,
        /// Guest mount point (`/nvme`).
        pub mount: &'a str,
        /// The package's minimum size (`0`: any); deploy checks the returned
        /// disk against it.
        pub min_size_bytes: u64,
        /// The deploy state directory (the file backend's volumes live here).
        pub state_dir: &'a Path,
    }

    /// An app's volume, opened. Its contents belong to the app, not to any
    /// package version; a backend that starts blank is formatted by the
    /// guest on first use.
    pub struct ProvidedDisk {
        pub disk: NvmeDisk,
    }

    pub type NvmeBackendFactory =
        Arc<dyn Fn(&NvmeDiskRequest<'_>) -> Result<ProvidedDisk> + Send + Sync>;

    /// The actionable error for a volume that does not exist (volumes are
    /// never created implicitly: a mistyped app name must not get an empty one).
    fn missing_volume(req: &NvmeDiskRequest<'_>) -> anyhow::Error {
        let size = if req.min_size_bytes > 0 {
            (req.min_size_bytes >> 20).max(crate::unikernel_volume::MIN_VOLUME_MB).to_string()
        } else {
            "MB".to_owned()
        };
        let name = if req.volume == DEFAULT_VOLUME_NAME { String::new() } else { format!(" --name {}", req.volume) };
        anyhow::anyhow!(
            "app `{}` has no volume `{}` (its package requires one at {}{}); create it with \
             `offscript vm volume create {} --size-mb {size}{name} --state-dir {}`",
            req.app,
            req.volume,
            req.mount,
            if req.min_size_bytes > 0 { format!(", at least {} MiB", req.min_size_bytes >> 20) } else { String::new() },
            req.app,
            req.state_dir.display()
        )
    }

    fn too_small(req: &NvmeDiskRequest<'_>, size: u64) -> anyhow::Error {
        anyhow::anyhow!(
            "volume `{}` of app `{}` is {} MiB but its package requires at least {} MiB at {}; \
             volumes cannot be resized yet: destroy and re-create it larger (this deletes its data)",
            req.volume,
            req.app,
            size >> 20,
            req.min_size_bytes >> 20,
            req.mount
        )
    }

    /// The default backend: the volume image `offscript vm volume create`
    /// made under `<state>/<app>/volumes/<name>/`. Never creates one.
    pub fn file_disk_factory(req: &NvmeDiskRequest<'_>) -> Result<ProvidedDisk> {
        let vol = crate::unikernel_volume::open(req.state_dir, req.app, req.volume)?.ok_or_else(|| missing_volume(req))?;
        Ok(ProvidedDisk { disk: NvmeDisk::open_file(vol.image_path(), None)? })
    }

    /// Open `app`'s volume `v` through `factory` (default: the file backend).
    /// The caller holds the volume's attach lock.
    fn open_volume(factory: Option<&NvmeBackendFactory>, state_dir: &Path, app: &str, v: &VolumeRequirement) -> Result<NvmeDisk> {
        let req = NvmeDiskRequest { app, volume: &v.name, mount: &v.mount, min_size_bytes: v.min_size_bytes, state_dir };
        let provided = match factory {
            Some(f) => f(&req),
            None => file_disk_factory(&req),
        }
        .with_context(|| format!("attaching volume `{}` of app `{app}` at {}", v.name, v.mount))?;
        if provided.disk.size() < v.min_size_bytes {
            return Err(too_small(&req, provided.disk.size()));
        }
        Ok(provided.disk)
    }

    pub struct DeployServerBuilder {
        opts: DeployOptions,
        factory: Option<NvmeBackendFactory>,
        /// Test hook: holds startup after the early socket bind.
        startup_pause: Option<oneshot::Receiver<()>>,
    }

    impl DeployServerBuilder {
        pub fn new(opts: DeployOptions) -> Self {
            Self { opts, factory: None, startup_pause: None }
        }

        /// Back app volumes with a custom
        /// [`offscript_unikernel_vmm::nvme_backend::NvmeBlockBackend`] (object
        /// store, LSM, replicated log, …) instead of the local volume images,
        /// keyed by [`NvmeDiskRequest::app`] and [`NvmeDiskRequest::volume`].
        /// Deploy still takes the host-local exclusive attach lock; a backend
        /// shared between hosts needs its own lease.
        pub fn with_nvme_backend_factory(
            mut self,
            factory: impl Fn(&NvmeDiskRequest<'_>) -> Result<ProvidedDisk> + Send + Sync + 'static,
        ) -> Self {
            self.factory = Some(Arc::new(factory));
            self
        }

        #[cfg(test)]
        pub(crate) fn with_startup_pause(mut self, pause: oneshot::Receiver<()>) -> Self {
            self.startup_pause = Some(pause);
            self
        }

        pub fn start(self) -> impl std::future::Future<Output = Result<DeployServer>> {
            // Capture before returning the future: the caller may poll it and
            // run our blocking workers outside a thread-local with_backend.
            let backends = ring_backend::backend_selection();
            async move {
                DeployServer::start(self.opts, self.factory, self.startup_pause, backends?).await
            }
        }
    }

    pub use crate::unikernel_volume::default_state_dir;

    // -- Shared server context --------------------------------------------

    struct Ctx {
        opts: DeployOptions,
        /// Custom volume backend (`None`: the local volume images).
        factory: Option<NvmeBackendFactory>,
        state_dir: PathBuf,
        /// Exclusive attach locks of the app volumes this process serves,
        /// taken when a package that requires the volume is loaded and held
        /// until the app is removed or the server stops.
        volume_locks: Mutex<HashMap<(String, String), crate::unikernel_volume::VolumeLock>>,
        /// Set by `shutdown`: kept-alive connections may still deliver
        /// requests, but no tenant (or volume) is started again.
        closed: std::sync::atomic::AtomicBool,
        kvm: Arc<Kvm>,
        has_kvm: bool,
        backends: BackendSelection,
        cpu: CpuPool,
        /// Script and Node L0s for the default backend and, on mixed hosts,
        /// a separate pair for volume tenants booted on KVM.
        l0: Mutex<[Option<Arc<LoadedL0Cache>>; 4]>,
        elf: Mutex<Option<Arc<Vec<u8>>>>,
    }

    impl Ctx {
        fn prewarm(&self) -> PrewarmOptions {
            PrewarmOptions { cache_dir: self.opts.cache_dir.clone(), unikernel_elf: self.opts.unikernel_elf.clone() }
        }

        fn backend_for(&self, nvme: bool) -> Result<UnikernelBackend> {
            if !nvme {
                return Ok(self.backends.backend());
            }
            let backend = self.backends.for_port_io()?;
            ensure!(self.has_kvm, "NVMe app volumes require access to /dev/kvm for PCI port I/O");
            Ok(backend)
        }

        fn shared_l0(&self, manifest: &PackageManifest) -> Result<Arc<LoadedL0Cache>> {
            let backend = self.backend_for(!manifest.volumes.is_empty())?;
            let separate = backend != self.backends.backend();
            let idx = usize::from(manifest.kind == PackageKind::L0Node) + 2 * usize::from(separate);
            let mut guard = self.l0.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(c) = &guard[idx] {
                return Ok(c.clone());
            }
            let mut opts = self.prewarm();
            if separate {
                // Ring snapshots need not have the Ring-0 boot/IDT state that
                // KVM restores. Keep both memory and disk caches independent.
                let base = resolve_cache_dir(opts.cache_dir.as_deref())?;
                opts.unikernel_elf = Some(find_unikernel_elf(opts.unikernel_elf.as_deref(), Some(&base))?);
                opts.cache_dir = Some(base.join("kvm-volumes"));
            }
            let cache = Arc::new(ring_backend::with_backend(backend, || load_l0_for(manifest, &opts))?);
            guard[idx] = Some(cache.clone());
            Ok(cache)
        }

        fn elf(&self) -> Result<Arc<Vec<u8>>> {
            let mut guard = self.elf.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(e) = &*guard {
                return Ok(e.clone());
            }
            let cache = resolve_cache_dir(self.opts.cache_dir.as_deref()).ok();
            let path = find_unikernel_elf(self.opts.unikernel_elf.as_deref(), cache.as_deref())?;
            let elf = Arc::new(fs::read(&path).with_context(|| format!("reading {}", path.display()))?);
            *guard = Some(elf.clone());
            Ok(elf)
        }

        /// Check that `app`'s required volumes can be attached here, before
        /// its package replaces a running version: take each volume's
        /// exclusive lock (kept), and with the file backend check that the
        /// volume exists and is large enough. Custom backends are checked
        /// when the tenant starts.
        fn preflight_volumes(&self, app: &str, volumes: &[VolumeRequirement]) -> Result<()> {
            // Reject an unsupported replacement before taking its lock or
            // detaching the running version's disk.
            self.backend_for(!volumes.is_empty())?;
            for v in volumes {
                let req = self.volume_request(app, v);
                if self.factory.is_none() {
                    let vol = crate::unikernel_volume::open(&self.state_dir, app, &v.name)?
                        .ok_or_else(|| missing_volume(&req))?;
                    if vol.meta.size_bytes < v.min_size_bytes {
                        return Err(too_small(&req, vol.meta.size_bytes));
                    }
                }
                let mut locks = self.volume_locks.lock().unwrap_or_else(|e| e.into_inner());
                let key = (app.to_owned(), v.name.clone());
                if !locks.contains_key(&key) {
                    locks.insert(key, crate::unikernel_volume::VolumeLock::acquire(&self.state_dir, app, &v.name)?);
                }
            }
            Ok(())
        }

        /// Health view of `app`'s volumes: the requirement, whether this process
        /// holds the attach lock, and (file backend) the volume's size.
        fn volumes_health(&self, app: &str, volumes: &[VolumeRequirement]) -> serde_json::Value {
            let ctx = self;
            let locks = ctx.volume_locks.lock().unwrap_or_else(|e| e.into_inner());
            volumes
                .iter()
                .map(|v| {
                    let attached = locks.contains_key(&(app.to_owned(), v.name.clone()));
                    let size = match &ctx.factory {
                        None => crate::unikernel_volume::open(&ctx.state_dir, app, &v.name)
                            .ok()
                            .flatten()
                            .map(|vol| vol.meta.size_bytes),
                        Some(_) => None,
                    };
                    serde_json::json!({
                        "name": v.name,
                        "mount": v.mount,
                        "min_size_bytes": v.min_size_bytes,
                        "size_bytes": size,
                        "backend": if ctx.factory.is_some() { "custom" } else { "file" },
                        "attached": attached,
                    })
                })
                .collect()
        }

        /// Release every volume lock (failed start, shutdown).
        fn release_all_volumes(&self) {
            self.volume_locks.lock().unwrap_or_else(|e| e.into_inner()).clear();
        }

        /// Release `app`'s volume locks except `keep` (after its old version stopped).
        fn release_volumes(&self, app: &str, keep: &[VolumeRequirement]) {
            self.volume_locks
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .retain(|(a, v), _| a != app || keep.iter().any(|k| &k.name == v));
        }

        fn volume_request<'a>(&'a self, app: &'a str, v: &'a VolumeRequirement) -> NvmeDiskRequest<'a> {
            NvmeDiskRequest { app, volume: &v.name, mount: &v.mount, min_size_bytes: v.min_size_bytes, state_dir: &self.state_dir }
        }


        fn env_for(&self, app: &str) -> Vec<(String, String)> {
            self.opts
                .env
                .iter()
                .filter(|(a, ..)| a.as_deref().is_none_or(|a| a == app))
                .map(|(_, k, v)| (k.clone(), v.clone()))
                .collect()
        }
    }

    // -- Egress -------------------------------------------------------------

    /// DNS resolver that drops addresses the tenant's egress policy forbids
    /// (names allowed by a rule keep every IPv4 address).
    struct PolicyResolver {
        rules: Arc<EgressRules>,
    }

    impl reqwest::dns::Resolve for PolicyResolver {
        fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
            let rules = self.rules.clone();
            let host = name.as_str().to_owned();
            Box::pin(async move {
                let named = rules.allows_name(&host);
                let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host.as_str(), 0))
                    .await?
                    .filter(|a| (named && a.is_ipv4()) || rules.allows_ip(a.ip()))
                    .collect();
                if addrs.is_empty() {
                    return Err(format!("egress to {host} is not allowed by the app's policy").into());
                }
                Ok(Box::new(addrs.into_iter()) as reqwest::dns::Addrs)
            })
        }
    }

    /// Whether a URL may be requested before DNS (IP literals, name ports).
    fn url_allowed(rules: &EgressRules, url: &reqwest::Url) -> bool {
        if !matches!(url.scheme(), "http" | "https") {
            return false;
        }
        let Some(port) = url.port_or_known_default() else { return false };
        let Some(host) = url.host_str() else { return false };
        let literal = host.strip_prefix('[').and_then(|h| h.strip_suffix(']')).unwrap_or(host);
        match literal.parse::<IpAddr>() {
            Ok(ip) => rules.allows_endpoint(ip, port),
            // A `NAME:PORT` rule limits that name to its ports.
            Err(_) => !rules.allows_name(host) || rules.allows_name_port(host, port),
        }
    }

    /// Host side of a tenant's guest `fetch()`, filtered by its egress rules.
    struct EgressFetcher {
        client: Option<reqwest::Client>,
        rules: Arc<EgressRules>,
    }

    impl EgressFetcher {
        fn new(manifest: &PackageManifest) -> Result<Self> {
            let rules = Arc::new(EgressRules::parse(&manifest.egress_allow, manifest.egress_deny_all)?);
            let client = if manifest.host_fetch && !rules.deny_all {
                let redirect_rules = rules.clone();
                Some(
                    reqwest::Client::builder()
                        .dns_resolver(Arc::new(PolicyResolver { rules: rules.clone() }))
                        .redirect(reqwest::redirect::Policy::custom(move |attempt| {
                            if attempt.previous().len() >= 10 {
                                attempt.error("too many redirects")
                            } else if url_allowed(&redirect_rules, attempt.url()) {
                                attempt.follow()
                            } else {
                                attempt.error("redirect target not allowed by the egress policy")
                            }
                        }))
                        .build()
                        .context("building the egress HTTP client")?,
                )
            } else {
                None
            };
            Ok(Self { client, rules })
        }

        async fn fetch(&self, req: OutboundFetchRequest) -> Option<FetchResponseSpec> {
            let client = self.client.as_ref()?;
            let url = reqwest::Url::parse(&req.url).ok()?;
            if !url_allowed(&self.rules, &url) {
                return None;
            }
            let method = reqwest::Method::from_bytes(req.method.as_bytes()).ok()?;
            let mut builder = client.request(method, url).timeout(Duration::from_secs(30));
            for (k, v) in &req.headers {
                builder = builder.header(k.as_str(), v.as_str());
            }
            if let Some(body) = req.body {
                builder = builder.body(body);
            }
            let requested = req.url;
            let resp = builder.send().await.ok()?;
            if resp.content_length().is_some_and(|n| n > MAX_FETCH_RESPONSE_BYTES as u64) {
                return None;
            }
            let status = resp.status();
            let url = resp.url().to_string();
            let headers = resp
                .headers()
                .iter()
                .filter_map(|(k, v)| Some((k.as_str().to_owned(), v.to_str().ok()?.to_owned())))
                .collect();
            // Bounded read: stop at the Slot 2 window instead of buffering
            // an unbounded chunked body.
            let mut resp = resp;
            let mut body = Vec::new();
            while let Some(chunk) = resp.chunk().await.ok()? {
                if body.len() + chunk.len() > MAX_FETCH_RESPONSE_BYTES {
                    return None;
                }
                body.extend_from_slice(&chunk);
            }
            Some(FetchResponseSpec {
                status: status.as_u16(),
                status_text: status.canonical_reason().unwrap_or("").to_owned(),
                redirected: url != requested,
                url: Some(url),
                headers,
                body: Some(body),
            })
        }
    }

    // -- Tenants ------------------------------------------------------------

    enum ReplyBody {
        /// The whole flat reply (`STATUS\nname\tvalue\n\nbody`, or raw text).
        Flat(Vec<u8>),
        Stream { status: u16, headers: Vec<u8>, rx: tokio::sync::mpsc::Receiver<std::io::Result<Bytes>> },
    }

    struct Job {
        ingress: Vec<u8>,
        reply: oneshot::Sender<std::result::Result<ReplyBody, String>>,
    }

    /// Everything a tenant's workers boot from, built on its first request.
    struct TenantRuntime {
        backend: UnikernelBackend,
        kernel: Arc<UnikernelImage>,
        unit: UnitCode,
        manifest: PackageManifest,
        wasi: Option<WasiConfig>,
        cold: TenantRuntimeCold,
        /// `[L0 + L1]` restore template of a stateless script tenant.
        /// `None`: a native Wasm app (booted fresh, no snapshot) or a script
        /// app with a volume (every boot runs `$init` with it attached).
        template: Option<Arc<MaterializedSnapshot>>,
        /// Whether the template is the packaged `L1` (vs. captured here).
        packaged_l1: bool,
        fetcher: EgressFetcher,
        /// The app's volume while no VM holds it.
        disk: Mutex<Option<NvmeDisk>>,
        /// An unsuccessful recovery during init must also keep the disk.
        recovery_pending: std::sync::atomic::AtomicBool,
    }

    // Tokio reuses blocking threads across all VMs. Acquire before spawning,
    // and release in the closure even if its waiter is cancelled. A parked VM
    // holds neither a thread nor a permit.
    #[derive(Clone)]
    struct CpuPool(Arc<Semaphore>);

    impl CpuPool {
        async fn run<T: Send + 'static>(&self, f: impl FnOnce() -> T + Send + 'static) -> Result<T> {
            let permit = self.0.clone().acquire_owned().await?;
            Ok(tokio::task::spawn_blocking(move || {
                let _permit = permit;
                f()
            }).await?)
        }
    }

    struct Running {
        tx: Option<mpsc::Sender<Job>>,
        tasks: Vec<JoinHandle<Result<()>>>,
        runtime: Arc<TenantRuntime>,
    }

    pub(super) struct Tenant {
        name: String,
        pkg: LoadedPackage,
        source: PathBuf,
        running: Mutex<Option<Running>>,
        /// Bound admission while a cold boot is waiting on storage.
        starting: Arc<Semaphore>,
        /// Serializes starts. Once retired a stale Arc held by a slow
        /// request may never restart this version after volume handoff.
        retired: AsyncMutex<bool>,
        requests: AtomicU64,
        errors: AtomicU64,
    }

    impl Tenant {
        /// The app's package requires a volume (one VM, `$init` at every start).
        fn uses_nvme(&self) -> bool {
            !self.pkg.manifest.volumes.is_empty()
        }

        fn queue(&self) -> Option<mpsc::Sender<Job>> {
            self.running.lock().unwrap_or_else(|e| e.into_inner()).as_ref()?.tx.clone()
        }

        async fn ensure_started(self: Arc<Self>, ctx: Arc<Ctx>) -> Result<mpsc::Sender<Job>> {
            let mut retired = self.retired.lock().await;
            ensure!(!*retired && !ctx.closed.load(Ordering::Acquire), "app is stopping");
            if let Some(tx) = self.queue() {
                return Ok(tx);
            }
            let t = Instant::now();
            let (tenant, c) = (self.clone(), ctx.clone());
            let backend = ctx.backend_for(self.uses_nvme())?;
            let runtime = Arc::new(ctx.cpu.run(move || {
                ring_backend::with_backend(backend, || tenant.prepare(&c, backend))
            }).await??);
            let workers = if self.uses_nvme() { 1 } else { ctx.opts.workers };
            let (tx, rx) = mpsc::channel(ctx.opts.queue_capacity.max(1));
            let rx = Arc::new(AsyncMutex::new(rx));
            let mut tasks = Vec::with_capacity(workers);
            let mut ready = Vec::with_capacity(workers);
            for i in 0..workers {
                let (ready_tx, ready_rx) = oneshot::channel();
                ready.push(ready_rx);
                let (c, rt, queue) = (ctx.clone(), runtime.clone(), rx.clone());
                tasks.push(tokio::spawn(async move {
                    let worker = worker_main(c, rt.clone(), i, queue, ready_tx);
                    worker.await.inspect_err(|e| eprintln!("[deploy] {}: worker stopped: {e:#}", rt.manifest.name))
                }));
            }
            drop(rx);
            for r in ready {
                if let Err(e) = r.await.context("tenant task exited before ready").and_then(|r| r) {
                    drop(tx);
                    for task in tasks {
                        let _ = task.await;
                    }
                    if runtime.recovery_pending.load(Ordering::Acquire) {
                        *retired = true;
                        self.starting.close();
                        *self.running.lock().unwrap_or_else(|e| e.into_inner()) =
                            Some(Running { tx: None, tasks: Vec::new(), runtime });
                    }
                    return Err(e);
                }
            }
            eprintln!(
                "[deploy] {} {} started: {} VM(s), {}, {:.1} ms",
                self.name,
                self.pkg.manifest.version,
                workers,
                match (&runtime.template, runtime.packaged_l1, &runtime.unit, self.uses_nvme()) {
                    (Some(_), true, ..) => "packaged L1",
                    (Some(_), false, ..) => "L1 captured on this host",
                    (None, _, UnitCode::Slot1 { .. }, false) => "booted fresh",
                    (None, _, UnitCode::Slot1 { .. }, true) => "booted fresh with the app volume attached",
                    (None, _, UnitCode::Bytes(_), _) => "$init with the app volume attached",
                },
                ms(t)
            );
            *self.running.lock().unwrap_or_else(|e| e.into_inner()) = Some(Running { tx: Some(tx.clone()), tasks, runtime });
            Ok(tx)
        }

        fn prepare(&self, ctx: &Ctx, backend: UnikernelBackend) -> Result<TenantRuntime> {
            let m = &self.pkg.manifest;
            let env = ctx.env_for(&self.name);
            let tenant_dir = ctx.state_dir.join(&self.name);
            let static_dirs = match &self.pkg.static_files {
                Some((file, entry)) => static_dirs_for(&tenant_dir, file, entry, m)?,
                None => Vec::new(),
            };
            let wasi = wasi_config_for(m, &self.pkg.script_sources, &env, &static_dirs);
            let kvm = &ctx.kvm;

            // The app's volume: re-checked here (it is normally locked since load).
            let volume = m.volumes.first();
            let disk = match volume {
                Some(v) => {
                    ctx.preflight_volumes(&self.name, &m.volumes)?;
                    Some(open_volume(ctx.factory.as_ref(), &ctx.state_dir, &self.name, v)?)
                }
                None => None,
            };

            // Kernel, and whether the packaged `L1` restores on it.
            let (kernel, shared, l1_compatible) = if m.kind.l0_linked() {
                let c = ctx.shared_l0(m)?;
                let ok = m.l0_sha256.as_deref() == Some(c.manifest.l0_sha256.as_str())
                    && m.slot0_sha256 == c.manifest.slot0_sha256;
                (c.kernel.clone(), Some(c), ok)
            } else {
                let rt = self.pkg.runtime_cwasm.as_deref().context("missing runtime.cwasm")?;
                (Arc::new(standalone_kernel(&ctx.elf()?, rt)?), None, false)
            };
            let cold = TenantRuntimeCold {
                l0: shared.as_ref().map(|c| c.l0_template.clone()),
                l0_parent: shared.as_ref().map_or([0; 32], |c| c.l0_sha256),
            };

            // Volume packages carry no `L1` (checked at load).
            let use_l1 = self.pkg.l1_snap.is_some() && l1_compatible && env.is_empty();
            let l1 = match self.pkg.l1_snap.as_deref().filter(|_| use_l1) {
                Some(bytes) => Some(SnapshotLayer::from_bytes(bytes).context("decoding l1.snap")?),
                None => None,
            };
            let l1 = l1.as_ref();
            let mut rt = TenantRuntime {
                backend,
                kernel,
                unit: self.pkg.unit.clone(),
                manifest: m.clone(),
                wasi,
                cold,
                template: None,
                packaged_l1: l1.is_some(),
                fetcher: EgressFetcher::new(m)?,
                disk: Mutex::new(disk),
                recovery_pending: std::sync::atomic::AtomicBool::new(false),
            };
            rt.template = match (l1, &shared) {
                // Native Wasm: every VM boots fresh and runs `$init`.
                (_, None) => None,
                (Some(l1), Some(c)) => Some(Arc::new(MaterializedSnapshot::from_layers(&c.l0_layer, &[l1])?)),
                // Stateless script tenant without a usable `L1`: capture one
                // on the shared preloaded runtime.
                (None, Some(c)) if volume.is_none() => {
                    let (mut vm, layer, _) = rt.boot_spec(&c.l0_template).cold_boot(kvm, None, true)?;
                    let _ = vm.shutdown();
                    Some(Arc::new(MaterializedSnapshot::from_layers(&c.l0_layer, &[&layer])?))
                }
                // The app's volume is state the snapshot must not capture:
                // every boot runs `$init` with it attached.
                (None, Some(_)) => None,
            };
            Ok(rt)
        }

        /// Retire admission before draining. Keep a failed volume in the
        /// table, with its lock and overlay, until a later stop can flush it.
        async fn stop(&self, ctx: &Ctx) -> Result<()> {
            self.drain(ctx, true).await
        }

        // A volume move holds the backend admission gate through the
        // decision. Keep this package available for a retry or return trip.
        async fn drain(&self, ctx: &Ctx, permanent: bool) -> Result<()> {
            let mut retired = self.retired.lock().await;
            if permanent {
                *retired = true;
                self.starting.close();
            }
            let running = self.running.lock().unwrap_or_else(|e| e.into_inner()).take();
            let Some(mut r) = running else { return Ok(()) };
            r.tx.take();
            let mut result = Ok(());
            if r.tasks.is_empty() && self.uses_nvme() {
                result = r.runtime.flush_disk(&ctx.cpu).await;
            }
            for task in r.tasks.drain(..) {
                if let Err(e) = task.await.context("tenant task failed").and_then(|r| r) {
                    result = Err(e);
                }
            }
            if let Err(e) = result {
                *retired = true;
                self.errors.fetch_add(1, Ordering::Relaxed);
                *self.running.lock().unwrap_or_else(|e| e.into_inner()) = Some(r);
                return Err(e.context(format!("stopping {}", self.name)));
            }
            if !permanent && !self.starting.is_closed() {
                *retired = false;
            }
            Ok(())
        }
    }

    /// `(guest path, host dir)` read-only mounts for a package's static
    /// directories, extracted once per section digest into
    /// `<tenant>/static-<sha16>/d<N>` (verified while streaming, renamed into
    /// place only when complete). Other versions' directories are removed:
    /// a new version prepares only after the old tenant has stopped.
    fn static_dirs_for(
        tenant_dir: &Path,
        file: &File,
        entry: &SectionEntry,
        m: &PackageManifest,
    ) -> Result<Vec<(String, PathBuf)>> {
        fs::create_dir_all(tenant_dir)?;
        let name = format!("static-{}", &hex_encode(&entry.sha256)[..16]);
        let root = tenant_dir.join(&name);
        if !root.is_dir() {
            let t = Instant::now();
            let tmp = tenant_dir.join(format!(".{name}.tmp"));
            let _ = fs::remove_dir_all(&tmp);
            fs::create_dir(&tmp)?;
            if let Err(e) = extract_static_section(file, entry, m.static_dirs.len(), &tmp) {
                let _ = fs::remove_dir_all(&tmp);
                return Err(e.context(format!("extracting static files of `{}`", m.name)));
            }
            fs::rename(&tmp, &root)?;
            eprintln!(
                "[deploy] {}: extracted {} static files ({}) in {:.1} ms",
                m.name,
                m.static_dirs.iter().map(|d| d.files).sum::<u64>(),
                human_bytes(m.static_dirs.iter().map(|d| d.file_bytes).sum()),
                ms(t)
            );
        }
        for e in fs::read_dir(tenant_dir)?.flatten() {
            let n = e.file_name();
            let n = n.to_string_lossy();
            if (n.starts_with("static-") || n.starts_with(".static-")) && n != name.as_str() {
                let _ = fs::remove_dir_all(e.path());
            }
        }
        Ok(m.static_dirs.iter().enumerate().map(|(i, d)| (d.guest_path.clone(), root.join(format!("d{i}")))).collect())
    }

    // -- Workers --------------------------------------------------------------

    /// The shared `L0` a script app's cold boots (`$init` with a volume
    /// attached) start from; `None` for native Wasm.
    struct TenantRuntimeCold {
        l0: Option<Arc<MaterializedSnapshot>>,
        l0_parent: [u8; 32],
    }

    impl TenantRuntime {
        fn configure(&self, vm: &mut WarmVm) {
            configure_vm(vm, &self.manifest, self.wasi.as_ref());
        }

        fn boot_spec<'a>(&'a self, l0: &'a MaterializedSnapshot) -> BootSpec<'a> {
            BootSpec {
                kernel: &self.kernel,
                l0,
                l0_parent: self.cold.l0_parent,
                unit_cwasm: self.unit.bytes(),
                manifest: &self.manifest,
                wasi: self.wasi.as_ref(),
            }
        }

        /// A VM parked at `HC_READY_FOR_REQUEST`: a native Wasm app booted
        /// fresh through `$init`; a script app restored from its `L1`
        /// template, or (with a volume) `L0` + `$init`. A volume is attached
        /// before `$init` runs.
        fn boot(&self, kvm: &Kvm, generation: u64) -> Result<WarmVm> {
            if let Some(t) = &self.template {
                let mut vm =
                    WarmVm::restore_from_layers(kvm, &self.kernel, t, &[], Some(self.unit.bytes()), fresh_rng_seed(), generation)?;
                self.configure(&mut vm);
                return Ok(vm);
            }
            let disk = if self.manifest.volumes.is_empty() {
                None
            } else {
                Some(self.disk.lock().unwrap_or_else(|e| e.into_inner()).take().context("missing app volume")?)
            };
            let mut vm = match &self.unit {
                UnitCode::Slot1 { mapping, len } => {
                    let slot1 = Slot1Target::Shared { mapping: mapping.clone(), cwasm_len: *len, sha256: [0; 32] };
                    WarmVm::boot_fresh(kvm, &self.kernel, slot1, self.manifest.slot3_bytes as usize, fresh_rng_seed(), generation)
                        .context("booting the app")?
                }
                UnitCode::Bytes(_) => {
                    let l0 = self.cold.l0.as_ref().context("internal: script tenant without its L0")?;
                    WarmVm::restore_from_layers(kvm, &self.kernel, l0, &[], Some(self.unit.bytes()), fresh_rng_seed(), generation)?
                }
            };
            self.configure(&mut vm);
            if let Some(disk) = disk {
                vm.attach_nvme(NvmeEmulator::new(disk));
            }
            vm.begin_ready(&init_request(&self.manifest))?;
            Ok(vm)
        }

        async fn flush_disk(&self, cpu: &CpuPool) -> Result<()> {
            let disk = self.disk.lock().unwrap_or_else(|e| e.into_inner()).take()
                .context("volume unavailable for flush")?;
            let (disk, result) = cpu.run(move || disk.begin_final_flush()).await?.await;
            *self.disk.lock().unwrap_or_else(|e| e.into_inner()) = Some(disk);
            self.recovery_pending.store(result.is_err(), Ordering::Release);
            result.context("flushing app volume")
        }

        async fn retire_vm(&self, cpu: &CpuPool, mut vm: Box<WarmVm>, crashed: bool) -> Result<()> {
            let volume = !self.manifest.volumes.is_empty();
            self.recovery_pending.store(volume, Ordering::Release);
            let disk = cpu.run(move || -> Result<_> {
                let disk = if volume {
                    Some(vm.detach_nvme()?.context("missing app volume")?.into_disk())
                } else {
                    None
                };
                // A crashed vCPU is not waiting for another request.
                if !crashed {
                    let _ = vm.shutdown();
                }
                Ok(disk)
            }).await??;
            if let Some(disk) = disk {
                *self.disk.lock().unwrap_or_else(|e| e.into_inner()) = Some(disk);
                self.flush_disk(cpu).await?;
            }
            Ok(())
        }
    }

    type StorageResult = (PendingNvmeIoMeta, PendingNvmeCompletion);

    async fn boot_worker(ctx: &Ctx, rt: &Arc<TenantRuntime>, generation: u64) -> Result<Box<WarmVm>> {
        let (kvm, runtime) = (ctx.kvm.clone(), rt.clone());
        let (mut vm, mut console, mut step) = ctx.cpu.run(move || -> Result<_> {
            let mut vm = Box::new(ring_backend::with_backend(runtime.backend, || runtime.boot(&kvm, generation))?);
            let mut console = String::new();
            let step = if runtime.template.is_none() { vm.step_ready(&mut console, "$init") } else { Ok(None) };
            Ok((vm, console, step))
        }).await??;
        loop {
            match step {
                Ok(Some(io)) => {
                    let done = drive_pending_io(io).await;
                    (vm, console, step) = ctx.cpu.run(move || {
                        let next = match vm.resume_storage(done) {
                            Ok(None) => vm.step_ready(&mut console, "$init"),
                            other => other,
                        };
                        (vm, console, next)
                    }).await?;
                }
                Ok(None) => {
                    if rt.template.is_none() {
                        console.push_str(&vm.take_console_tail()?);
                        print_guest_lines(&rt.manifest.name, console.as_bytes());
                    }
                    return Ok(vm);
                }
                Err(error) => {
                    rt.retire_vm(&ctx.cpu, vm, true).await
                        .with_context(|| format!("volume recovery after failed init ({error:#})"))?;
                    return Err(error);
                }
            }
        }
    }

    async fn worker_main(
        ctx: Arc<Ctx>,
        rt: Arc<TenantRuntime>,
        idx: usize,
        rx: Arc<AsyncMutex<mpsc::Receiver<Job>>>,
        ready: oneshot::Sender<Result<()>>,
    ) -> Result<()> {
        let mut generation = 10 + idx as u64;
        let mut vm = match boot_worker(&ctx, &rt, generation).await {
            Ok(vm) => vm,
            Err(e) => {
                let _ = ready.send(Err(e));
                return Ok(());
            }
        };
        let _ = ready.send(Ok(()));
        loop {
            // Release the receive lock before running: stateless replicas
            // can serve in parallel, a volume has exactly one consumer.
            let job = rx.lock().await.recv().await;
            let Some(job) = job else { break };
            let failed;
            (vm, failed) = serve_job(&ctx.cpu, vm, job, &rt.fetcher).await?;
            if failed {
                if rt.template.is_some() {
                    let runtime = rt.clone();
                    vm = ctx.cpu.run(move || -> Result<_> {
                        vm.reset_to_template(runtime.template.as_ref().unwrap(), fresh_rng_seed())?;
                        Ok(vm)
                    }).await??;
                } else {
                    // Never reopen or reboot over an uncommitted overlay.
                    rt.retire_vm(&ctx.cpu, vm, true).await?;
                    generation += 1;
                    vm = boot_worker(&ctx, &rt, generation).await?;
                }
            }
        }
        rt.retire_vm(&ctx.cpu, vm, false).await
    }

    type Chunk = std::io::Result<Bytes>;

    struct Output {
        reply: Option<oneshot::Sender<std::result::Result<ReplyBody, String>>>,
        body: Option<mpsc::Sender<Chunk>>,
        // At most the current descriptor (one body and possibly an error).
        // No allocation unless its bounded channel actually fills.
        pending: Vec<(mpsc::Sender<Chunk>, Chunk)>,
    }

    impl Output {
        fn send(&mut self, chunk: Chunk) {
            if let Some(tx) = &self.body {
                // A descriptor can carry both data and an error. Never
                // let a concurrently freed channel slot reorder them.
                if !self.pending.is_empty() {
                    self.pending.push((tx.clone(), chunk));
                    return;
                }
                match tx.try_send(chunk) {
                    Ok(()) => {}
                    Err(mpsc::error::TrySendError::Closed(_)) => self.body = None,
                    Err(mpsc::error::TrySendError::Full(chunk)) => self.pending.push((tx.clone(), chunk)),
                }
            }
        }

        fn event(&mut self, ev: HttpStreamEvent<'_>) -> bool {
            match ev {
                HttpStreamEvent::Buffered(_) => unreachable!("flat response stays in HttpTurn"),
                HttpStreamEvent::Head { status, headers } => {
                    if let Some(r) = self.reply.take() {
                        let (tx, rx) = mpsc::channel(STREAM_CHANNEL_CHUNKS);
                        if r.send(Ok(ReplyBody::Stream { status, headers: headers.to_vec(), rx })).is_ok() {
                            self.body = Some(tx);
                        }
                    }
                }
                HttpStreamEvent::Body(b) if self.body.is_some() => self.send(Ok(Bytes::copy_from_slice(b))),
                HttpStreamEvent::Body(_) => {}
                HttpStreamEvent::Eof => self.body = None,
                HttpStreamEvent::Error => {
                    self.send(Err(std::io::Error::other("microVM response body failed")));
                    self.body = None;
                }
            }
            self.pending.is_empty()
        }
    }

    enum Resume {
        Ingress(Vec<u8>),
        Storage(StorageResult),
        Fetch(u64, Option<FetchResponseSpec>),
        Stream,
    }

    fn step_job(vm: &mut WarmVm, turn: &mut HttpTurn, output: &mut Output, resume: Resume) -> Result<HttpStep> {
        match resume {
            Resume::Ingress(bytes) => vm.begin_http(&bytes)?,
            Resume::Storage(done) => {
                if let Some(io) = vm.resume_storage(done)? {
                    return Ok(HttpStep::Storage(io));
                }
            }
            Resume::Fetch(id, reply) => vm.resume_http_fetch(id, reply.as_ref())?,
            Resume::Stream => {}
        }
        vm.step_http(turn, &mut |ev| output.event(ev))
    }

    async fn serve_job(
        cpu: &CpuPool,
        mut vm: Box<WarmVm>,
        job: Job,
        fetcher: &EgressFetcher,
    ) -> Result<(Box<WarmVm>, bool)> {
        let mut turn = HttpTurn::default();
        let mut output = Output { reply: Some(job.reply), body: None, pending: Vec::new() };
        let mut resume = Resume::Ingress(job.ingress);
        loop {
            let result;
            (vm, turn, output, result) = cpu.run(move || {
                let step = step_job(&mut vm, &mut turn, &mut output, resume);
                // Deliver directly, without another scheduler hop or Vec copy.
                if matches!(step, Ok(HttpStep::Done)) && let Some(r) = output.reply.take() {
                    let bytes = std::mem::take(&mut turn).into_response().unwrap_or_default();
                    let _ = r.send(Ok(ReplyBody::Flat(bytes)));
                }
                (vm, turn, output, step)
            }).await?;
            for (tx, chunk) in output.pending.drain(..) {
                let _ = tx.send(chunk).await;
            }
            resume = match result {
                Ok(HttpStep::Storage(io)) => Resume::Storage(drive_pending_io(io).await),
                Ok(HttpStep::Fetch(req)) => Resume::Fetch(req.fetch_id, fetcher.fetch(req).await),
                Ok(HttpStep::Backpressure) => Resume::Stream,
                Ok(HttpStep::Done) => return Ok((vm, false)),
                Err(e) => {
                    if let Some(r) = output.reply {
                        let _ = r.send(Err(format!("{e:#}")));
                    } else if let Some(tx) = output.body {
                        let _ = tx.send(Err(std::io::Error::other(format!("microVM error: {e:#}")))).await;
                    }
                    return Ok((vm, true));
                }
            };
        }
    }

    /// Guest console output, one `[app] line` per line on stderr.
    fn print_guest_lines(app: &str, bytes: &[u8]) {
        for line in String::from_utf8_lossy(bytes).lines().filter(|l| !l.trim().is_empty()) {
            eprintln!("[{app}] {line}");
        }
    }

    /// `STATUS\n` + `name\tvalue\n`* + `\n`: a well-formed text reply head.
    fn text_reply_head_ok(b: &[u8]) -> bool {
        let Some((status, mut pos)) = parse_status_line(b) else { return false };
        if !(100..=599).contains(&status) {
            return false;
        }
        loop {
            let Some(eol) = b[pos..].iter().position(|&c| c == b'\n') else { return false };
            let line = &b[pos..pos + eol];
            if line.is_empty() {
                return true;
            }
            if !line.contains(&b'\t') {
                return false;
            }
            pos += eol + 1;
        }
    }

    /// Length of guest console output (stdout/stderr written during the
    /// turn) in front of a flat dispatch reply. `None` when the reply starts
    /// at offset 0, the normal case, or when no reply head can be found.
    pub(super) fn console_prefix_len(raw: &[u8]) -> Option<usize> {
        let is_reply =
            |b: &[u8]| text_reply_head_ok(b) || offscript_unikernel_vmm::snapshot::split_binary_egress(b).is_some();
        if is_reply(raw) {
            return None;
        }
        raw.iter()
            .enumerate()
            .filter(|&(i, &c)| c == b'\n' && i + 1 < raw.len())
            .map(|(i, _)| i + 1)
            .find(|&at| is_reply(&raw[at..]))
    }

    /// Decode a flat `STATUS\nname\tvalue\n…\n\nbody` reply (binary-safe).
    fn decode_flat_response(raw: Vec<u8>, handler: AppHandler) -> Response<HttpBody> {
        if handler != AppHandler::JsRaw
            && let Some((status, mut pos)) = parse_status_line(&raw)
            && let Ok(status) = StatusCode::from_u16(status)
        {
            let mut builder = Response::builder().status(status);
            loop {
                let Some(eol) = raw[pos..].iter().position(|&b| b == b'\n') else {
                    pos = raw.len();
                    break;
                };
                let line = &raw[pos..pos + eol];
                pos += eol + 1;
                if line.is_empty() {
                    break;
                }
                if let Some(tab) = line.iter().position(|&b| b == b'\t')
                    && let (Ok(name), Ok(val)) =
                        (HeaderName::from_bytes(&line[..tab]), HeaderValue::from_bytes(&line[tab + 1..]))
                {
                    builder = builder.header(name, val);
                }
            }
            let body = Bytes::from(raw).slice(pos..);
            return builder
                .body(full_body(body))
                .unwrap_or_else(|_| plain_response(StatusCode::INTERNAL_SERVER_ERROR, "failed building HTTP response"));
        }
        Response::builder()
            .status(StatusCode::OK)
            .header("content-type", "text/plain; charset=utf-8")
            .body(full_body(Bytes::from(raw)))
            .unwrap()
    }

    // -- App table, routing & hot reload --------------------------------------

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    struct FileStamp {
        len: u64,
        mtime: Option<SystemTime>,
    }

    fn stamp(path: &Path) -> Option<FileStamp> {
        let m = fs::metadata(path).ok()?;
        Some(FileStamp { len: m.len(), mtime: m.modified().ok() })
    }

    enum Slot {
        Ready(Arc<Tenant>),
        /// Being replaced by a newer package: `503` until it is up.
        Reloading,
    }

    #[derive(Default)]
    struct Apps {
        by_name: RwLock<BTreeMap<String, Slot>>,
        /// Last seen stamp of every package file (also failed ones, so a bad
        /// file is retried only after it changes).
        files: AsyncMutex<HashMap<PathBuf, (FileStamp, Option<String>)>>,
    }

    impl Apps {
        fn get(&self, name: &str) -> Option<std::result::Result<Arc<Tenant>, ()>> {
            match self.by_name.read().unwrap_or_else(|e| e.into_inner()).get(name)? {
                Slot::Ready(t) => Some(Ok(t.clone())),
                Slot::Reloading => Some(Err(())),
            }
        }

        fn names(&self) -> Vec<String> {
            self.by_name.read().unwrap_or_else(|e| e.into_inner()).keys().cloned().collect()
        }

        fn single(&self) -> Option<std::result::Result<Arc<Tenant>, ()>> {
            let g = self.by_name.read().unwrap_or_else(|e| e.into_inner());
            if g.len() != 1 {
                return None;
            }
            Some(match g.values().next()? {
                Slot::Ready(t) => Ok(t.clone()),
                Slot::Reloading => Err(()),
            })
        }
    }

    fn package_files(ctx: &Ctx) -> Vec<PathBuf> {
        let mut out = ctx.opts.packages.clone();
        if let Some(dir) = &ctx.opts.apps_dir
            && let Ok(rd) = fs::read_dir(dir)
        {
            let mut found: Vec<PathBuf> = rd
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| p.extension().is_some_and(|e| e == "offspkg") && p.is_file())
                .collect();
            found.sort();
            out.extend(found);
        }
        out.dedup();
        out
    }

    #[cfg(feature = "unikernel-local-wal")]
    #[derive(Clone)]
    pub(crate) struct MoveTenants {
        ctx: Arc<Ctx>,
        apps: Arc<Apps>,
    }

    #[cfg(feature = "unikernel-local-wal")]
    impl MoveTenants {
        pub(crate) async fn drain(&self, app: &str, volume: &str) -> Result<()> {
            // Do not hold a table or reload lock during guest I/O. The
            // backend excludes new attaches, including racing replacements.
            let tenant = match self.apps.get(app) {
                None => return Ok(()),
                Some(Err(())) => bail!("app is reloading, retry the move"),
                Some(Ok(t)) => t,
            };
            let disks = &tenant.pkg.manifest.volumes;
            if !disks.iter().any(|v| v.name == volume) {
                return Ok(());
            }
            ensure!(disks.len() == 1, "cannot move part of a multi-volume app");
            tenant.drain(&self.ctx, false).await
        }
    }

    async fn retire_slot(ctx: &Ctx, apps: &Apps, name: &str) -> Result<()> {
        let Some(Ok(tenant)) = apps.get(name) else { return Ok(()) };
        apps.by_name.write().unwrap_or_else(|e| e.into_inner()).insert(name.to_owned(), Slot::Reloading);
        let stopped = tenant.stop(ctx).await;
        let mut table = apps.by_name.write().unwrap_or_else(|e| e.into_inner());
        if let Err(error) = stopped {
            // Do not publish a new package or release the attach lock. A
            // later pass retries the flush because the stamp didn't advance.
            table.insert(name.to_owned(), Slot::Ready(tenant));
            return Err(error);
        }
        Ok(())
    }

    async fn sync_apps(ctx: &Arc<Ctx>, apps: &Apps, initial: bool) -> Result<()> {
        let mut known = apps.files.lock().await;
        let c = ctx.clone();
        let files = tokio::task::spawn_blocking(move || {
            package_files(&c).into_iter().map(|path| {
                let st = stamp(&path);
                (path, st)
            }).collect::<BTreeMap<_, _>>()
        }).await?;
        let gone: Vec<_> = known.keys().filter(|p| !files.contains_key(*p)).cloned().collect();
        for path in gone {
            if let Some((_, Some(name))) = known.get(&path) {
                if let Err(e) = retire_slot(ctx, apps, name).await {
                    eprintln!("[deploy] removal blocked: {e:#}");
                    continue;
                }
                apps.by_name.write().unwrap_or_else(|e| e.into_inner()).remove(name);
                ctx.release_volumes(name, &[]);
                eprintln!("[deploy] {name} removed ({})", path.display());
            }
            known.remove(&path);
        }
        for (path, st) in files {
            let Some(st) = st else { continue };
            if known.get(&path).is_some_and(|(s, _)| *s == st) {
                continue;
            }
            let previous = known.get(&path).and_then(|(_, n)| n.clone());
            // During a storage outage retry the old disk first. Avoid
            // decoding a large replacement package on every watch tick.
            if let Some(prev) = &previous
                && let Some(Ok(t)) = apps.get(prev)
                && t.starting.is_closed() && t.uses_nvme()
            {
                let runtime = t.running.lock().unwrap_or_else(|e| e.into_inner())
                    .as_ref().map(|r| r.runtime.clone());
                if let Some(rt) = runtime && let Err(e) = rt.flush_disk(&ctx.cpu).await {
                    eprintln!("[deploy] {prev}: reload blocked: {e:#}");
                    continue;
                }
            }
            // The app's volumes must be attachable before a new version
            // replaces a running one (the old version keeps serving if not).
            let (c, file) = (ctx.clone(), path.clone());
            let loaded = tokio::task::spawn_blocking(move || {
                let path = file;
                let t = load_tenant(&path, c.opts.queue_capacity)?;
                c.preflight_volumes(&t.name, &t.pkg.manifest.volumes)
                    .with_context(|| path.display().to_string())?;
                Ok::<_, anyhow::Error>(t)
            }).await?;
            match loaded {
                Ok(tenant) => {
                    let name = tenant.name.clone();
                    let owner = known.iter().find(|(p, (_, n))| **p != path && n.as_deref() == Some(&name)).map(|(p, _)| p.clone());
                    if let Some(owner) = owner {
                        let msg = format!("{}: app `{name}` is already deployed from {}", path.display(), owner.display());
                        known.insert(path, (st, None));
                        if initial {
                            bail!(msg);
                        }
                        eprintln!("[deploy] {msg}");
                        continue;
                    }
                    if let Some(prev) = &previous {
                        if let Err(e) = retire_slot(ctx, apps, prev).await {
                            eprintln!("[deploy] reload blocked: {e:#}");
                            if prev != &name {
                                ctx.release_volumes(&name, &[]);
                            }
                            continue;
                        }
                        if prev != &name {
                            apps.by_name.write().unwrap_or_else(|e| e.into_inner()).remove(prev);
                            ctx.release_volumes(prev, &[]);
                        }
                        eprintln!("[deploy] reloading {name} from {}", path.display());
                    }
                    ctx.release_volumes(&name, &tenant.pkg.manifest.volumes);
                    eprintln!(
                        "[deploy] {name} {} ({}, {:?}) from {}",
                        tenant.pkg.manifest.version,
                        tenant.pkg.manifest.kind.as_str(),
                        tenant.pkg.manifest.handler,
                        path.display()
                    );
                    apps.by_name.write().unwrap_or_else(|e| e.into_inner()).insert(name.clone(), Slot::Ready(Arc::new(tenant)));
                    known.insert(path, (st, Some(name)));
                }
                Err(e) => {
                    if initial {
                        return Err(e);
                    }
                    // Keep serving the previous version of this file.
                    eprintln!("[deploy] ignoring {}: {e:#}", path.display());
                    known.insert(path, (st, previous));
                }
            }
        }
        Ok(())
    }

    fn load_tenant(path: &Path, queue_capacity: usize) -> Result<Tenant> {
        let pkg = LoadedPackage::load(path).with_context(|| format!("loading {}", path.display()))?;
        ensure!(
            pkg.manifest.handler.serves_http(),
            "`{}` is a run-to-completion app (no HTTP handler); it cannot be deployed",
            pkg.manifest.name
        );
        Ok(Tenant {
            name: pkg.manifest.name.clone(),
            pkg,
            source: path.to_path_buf(),
            running: Mutex::new(None),
            starting: Arc::new(Semaphore::new(queue_capacity.max(1))),
            retired: AsyncMutex::new(false),
            requests: AtomicU64::new(0),
            errors: AtomicU64::new(0),
        })
    }

    /// `X-Offscript-App`, then the `Host` subdomain, then `--default-app`,
    /// then the only deployed app. App names are lower-case, so mixed-case
    /// input is the only case that allocates.
    fn route<'a>(
        apps: &Apps,
        default_app: Option<&'a str>,
        headers: &'a hyper::HeaderMap,
    ) -> Option<(std::borrow::Cow<'a, str>, Option<std::result::Result<Arc<Tenant>, ()>>)> {
        use std::borrow::Cow;
        let lower = |s: &'a str| -> Cow<'a, str> {
            if s.bytes().any(|b| b.is_ascii_uppercase()) { Cow::Owned(s.to_ascii_lowercase()) } else { Cow::Borrowed(s) }
        };
        if let Some(name) = headers.get(APP_HEADER).and_then(|v| v.to_str().ok()) {
            let name = lower(name.trim());
            let t = apps.get(&name);
            return Some((name, t));
        }
        if let Some(host) = headers.get(hyper::header::HOST).and_then(|v| v.to_str().ok()) {
            let host = host.rsplit_once(':').map_or(host, |(h, p)| if p.bytes().all(|b| b.is_ascii_digit()) { h } else { host });
            if let Some((label, rest)) = host.split_once('.')
                && !rest.is_empty()
            {
                let label = lower(label);
                if let Some(t) = apps.get(&label) {
                    return Some((label, Some(t)));
                }
            }
        }
        match default_app {
            Some(d) => Some((Cow::Borrowed(d), apps.get(d))),
            None => Some((Cow::Borrowed(""), Some(apps.single()?))),
        }
    }

    /// TCP front: admin endpoint, then header/host routing.
    async fn handle(
        ctx: Arc<Ctx>,
        apps: Arc<Apps>,
        req: Request<Incoming>,
    ) -> std::result::Result<Response<HttpBody>, Infallible> {
        Ok(handle_with_pinned_app(ctx, apps, None, req).await)
    }

    /// Serves one request. `pinned_app` is the app a `--unix-dir` socket
    /// belongs to: it replaces routing, so `X-Offscript-App` / `Host` cannot
    /// reach another tenant, and the admin endpoint does not exist there.
    async fn handle_with_pinned_app(
        ctx: Arc<Ctx>,
        apps: Arc<Apps>,
        pinned_app: Option<&str>,
        req: Request<Incoming>,
    ) -> Response<HttpBody> {
        let (parts, mut incoming) = req.into_parts();
        let path_and_query = parts.uri.path_and_query().map_or("/", |pq| pq.as_str());
        if pinned_app.is_none() && ctx.opts.admin && parts.uri.path() == ADMIN_PATH {
            return admin_response(&ctx, &apps, None, parts.uri.query()).await;
        }
        let routed = match pinned_app {
            Some(app) => Some((std::borrow::Cow::Borrowed(app), apps.get(app))),
            None => route(&apps, ctx.opts.default_app.as_deref(), &parts.headers),
        };
        let Some((name, tenant)) = routed else {
            return plain_response(StatusCode::NOT_FOUND, "no app matches this request (use X-Offscript-App or <app>.<host>)");
        };
        let tenant = match tenant {
            Some(Ok(t)) => t,
            Some(Err(())) => return plain_response(StatusCode::SERVICE_UNAVAILABLE, "app is reloading"),
            None => return plain_response(StatusCode::NOT_FOUND, format!("unknown app `{name}`")),
        };

        let mut body = Vec::new();
        if !hyper::body::Body::is_end_stream(&incoming) {
            while let Some(frame) = incoming.frame().await {
                match frame {
                    Ok(frame) => {
                        if let Ok(data) = frame.into_data() {
                            if body.len() + data.len() > MAX_HTTP_BODY_BYTES {
                                return plain_response(StatusCode::PAYLOAD_TOO_LARGE, "request body exceeds the microVM ingress window");
                            }
                            body.extend_from_slice(&data);
                        }
                    }
                    Err(e) => return plain_response(StatusCode::BAD_REQUEST, format!("error reading request body: {e}")),
                }
            }
        }
        let host = parts.headers.get(hyper::header::HOST).and_then(|v| v.to_str().ok()).unwrap_or("localhost");
        let ingress = match tenant.pkg.manifest.handler {
            AppHandler::JsRaw => if body.is_empty() { path_and_query.as_bytes().to_vec() } else { body },
            _ => encode_http_ingress(parts.method.as_str(), host, path_and_query, &parts.headers, &body),
        };
        if ingress.len() > SLOT2_INGRESS_MAX_LEN as usize {
            return plain_response(StatusCode::PAYLOAD_TOO_LARGE, "encoded request exceeds the microVM ingress window");
        }
        dispatch(&ctx, &tenant, ingress).await
    }

    async fn dispatch(ctx: &Arc<Ctx>, tenant: &Arc<Tenant>, ingress: Vec<u8>) -> Response<HttpBody> {
        let tx = {
            match tenant.queue() {
                Some(tx) => tx,
                None => {
                    let Ok(permit) = tenant.starting.clone().try_acquire_owned() else {
                        if tenant.starting.is_closed() {
                            return plain_response(StatusCode::SERVICE_UNAVAILABLE, "app stopped");
                        }
                        tenant.errors.fetch_add(1, Ordering::Relaxed);
                        return plain_response(StatusCode::SERVICE_UNAVAILABLE, "app queue full");
                    };
                    let (c, t) = (ctx.clone(), tenant.clone());
                    // Finish init even if this client goes away.
                    match tokio::spawn(async move {
                        let _permit = permit;
                        t.ensure_started(c).await
                    }).await {
                        Ok(Ok(tx)) => tx,
                        Ok(Err(e)) => {
                            #[cfg(feature = "unikernel-local-wal")]
                            if let Some(reason) = e.downcast_ref::<crate::unikernel_local_wal::Unavailable>() {
                                return plain_response(StatusCode::SERVICE_UNAVAILABLE, reason.to_string());
                            }
                            tenant.errors.fetch_add(1, Ordering::Relaxed);
                            eprintln!("[deploy] {}: start failed: {e:#}", tenant.name);
                            return plain_response(StatusCode::BAD_GATEWAY, format!("app failed to start: {e:#}"));
                        }
                        Err(_) => return plain_response(StatusCode::INTERNAL_SERVER_ERROR, "app start panicked"),
                    }
                }
            }
        };
        let (reply_tx, reply_rx) = oneshot::channel();
        match tx.try_send(Job { ingress, reply: reply_tx }) {
            Ok(()) => {}
            Err(mpsc::error::TrySendError::Full(_)) => {
                tenant.errors.fetch_add(1, Ordering::Relaxed);
                return plain_response(StatusCode::SERVICE_UNAVAILABLE, "app queue full");
            }
            Err(mpsc::error::TrySendError::Closed(_)) => {
                return plain_response(StatusCode::SERVICE_UNAVAILABLE, "app is restarting");
            }
        }
        drop(tx);
        tenant.requests.fetch_add(1, Ordering::Relaxed);
        match reply_rx.await {
            Ok(Ok(ReplyBody::Flat(mut bytes))) => {
                let handler = tenant.pkg.manifest.handler;
                if handler == AppHandler::WasmHttpDispatch
                    && let Some(at) = console_prefix_len(&bytes)
                {
                    // Guest stdout/stderr written during the turn precedes
                    // the reply in the console buffer: log it, serve the rest.
                    print_guest_lines(&tenant.name, &bytes[..at]);
                    bytes.drain(..at);
                    if let Some((status, headers, body)) = offscript_unikernel_vmm::snapshot::split_binary_egress(&bytes) {
                        let (tx, rx) = tokio::sync::mpsc::channel(1);
                        let _ = tx.try_send(Ok(Bytes::copy_from_slice(body)));
                        return streamed_response(status, headers, rx);
                    }
                }
                decode_flat_response(bytes, handler)
            }
            Ok(Ok(ReplyBody::Stream { status, headers, rx })) => streamed_response(status, &headers, rx),
            Ok(Err(e)) => {
                tenant.errors.fetch_add(1, Ordering::Relaxed);
                plain_response(StatusCode::INTERNAL_SERVER_ERROR, format!("microVM error: {e}"))
            }
            Err(_) => {
                tenant.errors.fetch_add(1, Ordering::Relaxed);
                plain_response(StatusCode::SERVICE_UNAVAILABLE, "app stopped")
            }
        }
    }

    /// `GET /__offscript/health[?app=NAME][&probe=1]`: `200` when every check
    /// passes, `503` otherwise. `app=` limits the report (and the checks) to
    /// one app; `probe=1` also runs each manifest's healthcheck. With
    /// `--unix-dir` (`front`), each checked app's socket is verified and
    /// repaired now, and a `tailscale` block reports a cached `tailscaled`
    /// read. Nothing runs between queries.
    async fn admin_response(
        ctx: &Arc<Ctx>,
        apps: &Arc<Apps>,
        front: Option<&Arc<UnixFront>>,
        query: Option<&str>,
    ) -> Response<HttpBody> {
        let params = || query.unwrap_or("").split('&');
        let probe = params().any(|p| p == "probe=1");
        let only = params().find_map(|p| p.strip_prefix("app="));
        let mut out = Vec::new();
        let mut sockets_ok = true;
        let names = match only {
            Some(app) if apps.get(app).is_none() => {
                return plain_response(StatusCode::NOT_FOUND, format!("unknown app `{app}`"));
            }
            Some(app) => vec![app.to_owned()],
            None => apps.names(),
        };
        for name in &names {
            let socket = match front {
                Some(f) => {
                    let (block, ok) = f.check_socket(ctx, apps, name).await;
                    sockets_ok &= ok;
                    Some(block)
                }
                None => None,
            };
            let Some(Ok(t)) = apps.get(name) else {
                out.push(serde_json::json!({ "name": name, "state": "reloading", "socket": socket }));
                continue;
            };
            let m = &t.pkg.manifest;
            let mut probe_status = None;
            if probe && let Some(path) = &m.healthcheck_path {
                let ingress = match m.handler {
                    AppHandler::JsRaw => path.as_bytes().to_vec(),
                    _ => format!("EGET\thttp://{name}.localhost{path}\n\n").into_bytes(),
                };
                probe_status = Some(dispatch(ctx, &t, ingress).await.status().as_u16());
            }
            let state = match t.running.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
                Some(r) if r.tx.as_ref().is_none_or(mpsc::Sender::is_closed) => "failed",
                Some(_) => "running",
                None => "idle",
            };
            out.push(serde_json::json!({
                "name": name,
                "version": m.version,
                "kind": m.kind.as_str(),
                "package": t.source.display().to_string(),
                "package_sha256": hex_encode(&t.pkg.package_sha256),
                "state": state,
                "requests": t.requests.load(Ordering::Relaxed),
                "errors": t.errors.load(Ordering::Relaxed),
                "healthcheck": probe_status,
                "volumes": ctx.volumes_health(name, &m.volumes),
                "socket": socket,
            }));
        }
        let (tailscale, tailscale_ok) = match front {
            Some(f) => f.tailscale_health(&names).await,
            None => (serde_json::Value::Null, true),
        };
        let ready = front.is_none_or(|f| f.ready.open.load(Ordering::Acquire));
        let ok = ready
            && sockets_ok
            && tailscale_ok
            && out.iter().all(|a| a["state"] != "failed" && a["healthcheck"].as_u64().is_none_or(|s| s < 500));
        let mut report = serde_json::json!({ "ok": ok, "apps": out });
        if front.is_some() {
            report["ready"] = ready.into();
            report["tailscale"] = tailscale;
        }
        let body = serde_json::to_vec_pretty(&report).unwrap_or_default();
        Response::builder()
            .status(if ok { StatusCode::OK } else { StatusCode::SERVICE_UNAVAILABLE })
            .header("content-type", "application/json")
            .body(full_body(body))
            .unwrap()
    }

    // -- Per-app Unix sockets (`--unix-dir`) ------------------------------------

    use crate::unikernel_tailscale::{
        AppListenerConfig, AppRequestContext, ConnectionSet, IdentitySource, IsolatedUnixListeners, ListenerOptions,
        LocalApiWhoIsClient, ServeHandle, ServeTargets, SocketMode, TailscaleAclCheck, TailscaleAuthPolicy,
        TailscaleServiceConfig, TailscaleServiceSpec, TailscaledProbe,
    };

    /// The `--admin` control socket in `--unix-dir`. App names never contain
    /// `_`, so it cannot collide with `<app>.sock`.
    const ADMIN_SOCKET: &str = "_admin.sock";
    const DEFAULT_HEALTH_CACHE: Duration = Duration::from_secs(5);
    const DEFAULT_SHUTDOWN_GRACE: Duration = Duration::from_secs(10);
    const TAILSCALE_PROBE_TIMEOUT: Duration = Duration::from_secs(2);

    /// A socket this process should be serving: bound (`handle`), or not,
    /// with the last bind error.
    #[derive(Default)]
    struct BoundSocket {
        handle: Option<ServeHandle>,
        error: Option<String>,
    }

    /// Opened once startup has loaded every package. Requests that reach an
    /// app socket earlier wait here instead of being refused. After that it
    /// costs one atomic load per request.
    #[derive(Default)]
    struct ReadyGate {
        open: std::sync::atomic::AtomicBool,
        opened: tokio::sync::Notify,
    }

    impl ReadyGate {
        async fn wait(&self) {
            loop {
                let opened = self.opened.notified();
                tokio::pin!(opened);
                opened.as_mut().enable();
                if self.open.load(Ordering::Acquire) {
                    return;
                }
                opened.await;
            }
        }

        fn open(&self) {
            self.open.store(true, Ordering::Release);
            self.opened.notify_waiters();
        }
    }

    /// One `<dir>/<app>.sock` (mode `0600`) per deployed app, plus the
    /// optional `_admin.sock`.
    ///
    /// There is no timer and no per-app background work. The socket set is
    /// reconciled with the app table at startup and after hot-reload passes
    /// that load or remove a package. Everything else happens when
    /// `/__offscript/health` is queried: each checked socket must still be the
    /// inode bound here with its accept task alive, otherwise it is rebound
    /// (never taking over another process's live socket), and `tailscaled` is
    /// read through a short cache.
    struct UnixFront {
        dir: PathBuf,
        /// Shared by every app that needs an identity (one WhoIs cache).
        whois: Option<Arc<LocalApiWhoIsClient>>,
        options: ListenerOptions,
        sockets: Mutex<BTreeMap<String, BoundSocket>>,
        /// `Some` with `--admin`.
        admin: Option<Mutex<BoundSocket>>,
        /// Serializes reconcile and repair, so a socket is never bound twice.
        repair: tokio::sync::Mutex<()>,
        ready: Arc<ReadyGate>,
        /// `tailscaled` socket read by the health check, if any.
        tailscale: Option<PathBuf>,
        /// The last `tailscaled` read and when it was made; the lock also
        /// coalesces concurrent health queries into one read.
        tailscale_cache: tokio::sync::Mutex<Option<(std::time::Instant, std::result::Result<TailscaledProbe, String>)>>,
        cache_ttl: Duration,
    }

    impl UnixFront {
        fn new(dir: PathBuf, opts: &DeployOptions, connections: ConnectionSet) -> Self {
            let trusted = &opts.trusted_peer_uids;
            Self {
                dir,
                whois: opts.whois_socket().map(|path| Arc::new(LocalApiWhoIsClient::new(path))),
                options: ListenerOptions {
                    trusted_peer_uids: (!trusted.is_empty()).then(|| trusted.clone()),
                    idle_timeout: None,
                    connections,
                },
                sockets: Mutex::new(BTreeMap::new()),
                admin: opts.admin.then(|| Mutex::new(BoundSocket::default())),
                repair: tokio::sync::Mutex::new(()),
                ready: Arc::default(),
                tailscale: opts.tailscale_socket(),
                tailscale_cache: tokio::sync::Mutex::new(None),
                cache_ttl: opts.health_cache,
            }
        }

        /// Bind-first: binds `names` (read from the package manifests) before
        /// the packages are verified and loaded. Errors are fatal.
        async fn bind_early(self: &Arc<Self>, ctx: &Arc<Ctx>, apps: &Arc<Apps>, names: Vec<String>) -> Result<()> {
            let _serial = self.repair.lock().await;
            for name in names {
                if self.sockets.lock().unwrap_or_else(|e| e.into_inner()).contains_key(&name) {
                    continue;
                }
                let handle = self.bind(ctx, apps, &name)?;
                eprintln!("[deploy] {name}: listening on {}", self.socket_path(&name).display());
                let socket = BoundSocket { handle: Some(handle), error: None };
                self.sockets.lock().unwrap_or_else(|e| e.into_inner()).insert(name, socket);
            }
            if let Some(admin) = &self.admin {
                let handle = self.bind_admin(ctx, apps)?;
                eprintln!("[deploy] admin: listening on {}", self.dir.join(ADMIN_SOCKET).display());
                admin.lock().unwrap_or_else(|e| e.into_inner()).handle = Some(handle);
            }
            Ok(())
        }

        /// Binds sockets for new apps and removes those of removed apps.
        /// With `initial`, the first bind error is returned; later, it is
        /// logged, reported by the health check, and retried when that check
        /// runs.
        async fn reconcile(&self, ctx: &Arc<Ctx>, apps: &Arc<Apps>, initial: bool) -> Result<()> {
            let _serial = self.repair.lock().await;
            let (add, remove) = {
                let table = apps.by_name.read().unwrap_or_else(|e| e.into_inner());
                let mut sockets = self.sockets.lock().unwrap_or_else(|e| e.into_inner());
                if table.keys().eq(sockets.keys()) {
                    return Ok(());
                }
                let gone: Vec<String> = sockets.keys().filter(|n| !table.contains_key(*n)).cloned().collect();
                let remove: Vec<(String, BoundSocket)> =
                    gone.into_iter().filter_map(|n| sockets.remove(&n).map(|s| (n, s))).collect();
                let add: Vec<String> = table.keys().filter(|n| !sockets.contains_key(*n)).cloned().collect();
                (add, remove)
            };
            for (name, socket) in remove {
                if let Some(handle) = socket.handle {
                    handle.shutdown().await;
                }
                eprintln!("[deploy] {name}: removed {}", self.socket_path(&name).display());
            }
            for name in add {
                let mut socket = BoundSocket::default();
                match self.bind(ctx, apps, &name) {
                    Ok(handle) => {
                        eprintln!("[deploy] {name}: listening on {}", self.socket_path(&name).display());
                        socket.handle = Some(handle);
                    }
                    Err(e) if initial => return Err(e),
                    Err(e) => {
                        let msg = format!("{e:#}");
                        eprintln!("[deploy] {name}: cannot bind its socket: {msg}");
                        socket.error = Some(msg);
                    }
                }
                self.sockets.lock().unwrap_or_else(|e| e.into_inner()).insert(name, socket);
            }
            Ok(())
        }

        /// The health check for one app's socket: one `lstat` and a task
        /// liveness check. A missing or replaced socket, a dead accept task,
        /// or an earlier failed bind is (re)bound now. A path held by another
        /// live socket or a non-socket file is left alone and reported.
        async fn check_socket(&self, ctx: &Arc<Ctx>, apps: &Arc<Apps>, app: &str) -> (serde_json::Value, bool) {
            let path = self.socket_path(app);
            let fault = {
                let sockets = self.sockets.lock().unwrap_or_else(|e| e.into_inner());
                match sockets.get(app) {
                    None => Some(None),
                    Some(s) => match &s.handle {
                        Some(h) => h.check().err().map(Some),
                        None => Some(None),
                    },
                }
            };
            let mut repaired = None;
            let mut error = None;
            if let Some(fault) = fault {
                let _serial = self.repair.lock().await;
                // Re-read under the lock: a concurrent check may have fixed it.
                let old = {
                    let mut sockets = self.sockets.lock().unwrap_or_else(|e| e.into_inner());
                    match sockets.get_mut(app) {
                        Some(s) if s.handle.as_ref().is_some_and(|h| h.check().is_ok()) => None,
                        Some(s) => Some(s.handle.take()),
                        None => None,
                    }
                };
                if let Some(old) = old {
                    if let Some(old) = old {
                        old.shutdown().await;
                    }
                    let result = self.bind(ctx, apps, app);
                    let mut sockets = self.sockets.lock().unwrap_or_else(|e| e.into_inner());
                    if let Some(socket) = sockets.get_mut(app) {
                        match result {
                            Ok(handle) => {
                                let why = fault.map_or_else(|| "earlier bind failed".to_owned(), |f| f.to_string());
                                eprintln!("[deploy] {app}: {why}; rebound {}", path.display());
                                socket.handle = Some(handle);
                                socket.error = None;
                                repaired = Some(why);
                            }
                            Err(e) => {
                                let msg = format!("{e:#}");
                                if socket.error.as_deref() != Some(&msg) {
                                    eprintln!("[deploy] {app}: cannot rebind its socket: {msg}");
                                }
                                socket.error = Some(msg);
                            }
                        }
                    }
                }
                let sockets = self.sockets.lock().unwrap_or_else(|e| e.into_inner());
                error = match sockets.get(app) {
                    Some(s) if s.handle.is_some() => None,
                    Some(s) => Some(s.error.clone().unwrap_or_else(|| "not bound".to_owned())),
                    None => Some("not bound".to_owned()),
                };
            }
            let ok = error.is_none();
            let block = serde_json::json!({
                "path": path.display().to_string(),
                "state": if ok { "ok" } else { "unbound" },
                "repaired": repaired,
                "error": error,
            });
            (block, ok)
        }

        fn bind(&self, ctx: &Arc<Ctx>, apps: &Arc<Apps>, app: &str) -> Result<ServeHandle> {
            let allowed_logins = ctx.opts.logins_for(app);
            let allowed_tags = ctx.opts.tags_for(app);
            let require_tailscale_identity =
                !allowed_logins.is_empty() || !allowed_tags.is_empty() || ctx.opts.tailscaled_socket.is_some();
            let identity = match &self.whois {
                Some(client) if require_tailscale_identity => IdentitySource::LocalApiWhoIs(client.clone()),
                // `bind` refuses an ACL without an identity source.
                _ => IdentitySource::Anonymous,
            };
            let mut config = AppListenerConfig::new(app);
            config.policy = TailscaleAuthPolicy {
                identity,
                acl: TailscaleAclCheck { allowed_logins, allowed_tags, require_tailscale_identity },
            };
            let listeners = IsolatedUnixListeners::bind(&self.dir, vec![config], self.options.clone())
                .with_context(|| format!("binding {}", self.socket_path(app).display()))?;
            let (ctx, apps, ready) = (ctx.clone(), apps.clone(), self.ready.clone());
            let handle = listeners.serve(move |app: AppRequestContext, req| {
                let (ctx, apps, ready) = (ctx.clone(), apps.clone(), ready.clone());
                async move {
                    ready.wait().await;
                    handle_with_pinned_app(ctx, apps, Some(app.route.app()), req).await
                }
            })?;
            Ok(handle)
        }

        /// `_admin.sock`: `GET /__offscript/health` only, mode `0600`, no
        /// peer-uid filter (the monitor need not run as `tailscaled`'s uid).
        fn bind_admin(self: &Arc<Self>, ctx: &Arc<Ctx>, apps: &Arc<Apps>) -> Result<ServeHandle> {
            let (ctx, apps, front) = (ctx.clone(), apps.clone(), Arc::downgrade(self));
            let handle = crate::unikernel_tailscale::serve_control_socket(
                &self.dir,
                ADMIN_SOCKET,
                SocketMode::OwnerOnly,
                self.options.connections.clone(),
                move |req: Request<Incoming>| {
                    let (ctx, apps, front) = (ctx.clone(), apps.clone(), front.upgrade());
                    async move {
                        if req.uri().path() != ADMIN_PATH {
                            return plain_response(StatusCode::NOT_FOUND, format!("only {ADMIN_PATH} is served here"));
                        }
                        admin_response(&ctx, &apps, front.as_ref(), req.uri().query()).await
                    }
                },
            )
            .with_context(|| format!("binding {}", self.dir.join(ADMIN_SOCKET).display()))?;
            Ok(handle)
        }

        /// The last `tailscaled` read, refreshed when older than `cache_ttl`.
        async fn tailscale_probe(&self) -> Option<(SystemTime, std::result::Result<TailscaledProbe, String>)> {
            let socket = self.tailscale.as_ref()?;
            let mut cache = self.tailscale_cache.lock().await;
            let fresh = cache.as_ref().is_some_and(|(at, _)| at.elapsed() < self.cache_ttl);
            if !fresh {
                let probe = crate::unikernel_tailscale::probe_tailscaled(socket, TAILSCALE_PROBE_TIMEOUT)
                    .await
                    .map_err(|e| e.to_string());
                *cache = Some((std::time::Instant::now(), probe));
            }
            let (at, probe) = cache.as_ref()?;
            Some((SystemTime::now() - at.elapsed(), probe.clone()))
        }

        /// The `tailscale` block of the health JSON for `apps`, and whether it
        /// is healthy: `tailscaled` reachable, backend `Running`, the serve
        /// config readable, and every app's socket the target of a handler.
        /// In-process lookups only, after the one cached read.
        async fn tailscale_health(&self, apps: &[String]) -> (serde_json::Value, bool) {
            let Some(socket) = &self.tailscale else { return (serde_json::Value::Null, true) };
            let Some((checked_at, probe)) = self.tailscale_probe().await else { return (serde_json::Value::Null, true) };
            let unix_secs = |t: SystemTime| t.duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs());
            let mut problems = Vec::new();
            let mut published = serde_json::Map::new();
            match &probe {
                Err(e) => problems.push(format!("tailscaled unreachable: {e}")),
                Ok(p) => {
                    if p.backend_state != "Running" {
                        problems.push(format!("backend state {}", p.backend_state));
                    }
                    if let ServeTargets::Unknown(why) = &p.serve {
                        problems.push(format!("publication unknown: {why}"));
                    }
                    for app in apps {
                        let is = p.serve.publishes(&self.socket_path(app));
                        if is == Some(false) {
                            problems.push(format!("{app} is not published by tailscale serve"));
                        }
                        published.insert(app.clone(), is.map_or(serde_json::Value::Null, serde_json::Value::Bool));
                    }
                }
            }
            let ok = problems.is_empty();
            let probe = probe.as_ref().ok();
            let last_whois_error = self.whois.as_ref().and_then(|w| w.last_error());
            let block = serde_json::json!({
                "ok": ok,
                "socket": socket.display().to_string(),
                "checked_at": unix_secs(checked_at),
                "backend_state": probe.map(|p| p.backend_state.clone()),
                "serve_config": match probe.map(|p| &p.serve) {
                    Some(ServeTargets::Known(_)) => serde_json::json!("ok"),
                    Some(ServeTargets::Unknown(why)) => serde_json::json!(format!("unknown: {why}")),
                    None => serde_json::Value::Null,
                },
                "published": published,
                "last_whois_error": last_whois_error.map(|(at, error)| serde_json::json!({ "at": unix_secs(at), "error": error })),
                "problems": problems,
            });
            (block, ok)
        }

        fn socket_path(&self, app: &str) -> PathBuf {
            self.dir.join(format!("{app}.sock"))
        }

        fn sockets(&self) -> Vec<PathBuf> {
            let sockets = self.sockets.lock().unwrap_or_else(|e| e.into_inner());
            sockets.iter().filter(|(_, s)| s.handle.is_some()).map(|(n, _)| self.socket_path(n)).collect()
        }

        /// A failed start: remove every socket bound so far and close the
        /// connections waiting at the (never opened) ready gate.
        async fn abort_startup(&self, connections: &ConnectionSet) {
            self.stop_accepting().await;
            connections.drain(Duration::ZERO).await;
        }

        /// Stops accepting on every socket and removes the socket files.
        /// Accepted connections keep running until drained.
        async fn stop_accepting(&self) {
            let sockets = std::mem::take(&mut *self.sockets.lock().unwrap_or_else(|e| e.into_inner()));
            let admin = self.admin.as_ref().and_then(|a| a.lock().unwrap_or_else(|e| e.into_inner()).handle.take());
            for handle in sockets.into_values().filter_map(|s| s.handle).chain(admin) {
                handle.shutdown().await;
            }
        }
    }

    /// `(app, volumes)` from the manifests of `files`, without verifying or
    /// loading the packages (header, directory and manifest section only),
    /// sorted by app. Unreadable files are skipped; the full load that
    /// follows reports them.
    fn quick_apps(files: &[PathBuf]) -> Vec<(String, Vec<VolumeRequirement>)> {
        let mut apps: Vec<(String, Vec<VolumeRequirement>)> = files
            .iter()
            .filter_map(|path| PackageFile::open(path).and_then(|p| p.manifest()).ok())
            .filter(|m| m.handler.serves_http() && validate_app_name(&m.name).is_ok())
            .map(|m| (m.name, m.volumes))
            .collect();
        apps.sort_by(|a, b| a.0.cmp(&b.0));
        apps.dedup_by(|a, b| a.0 == b.0);
        apps
    }

    // -- Server -----------------------------------------------------------------

    /// Resolves once `DeployServer::shutdown` has set the stop flag.
    async fn stopped(stop: &mut tokio::sync::watch::Receiver<bool>) {
        let _ = stop.wait_for(|s| *s).await;
    }

    pub struct DeployServer {
        /// The TCP listener's address; `None` with `--unix-dir`, which opens
        /// no TCP port.
        pub address: Option<SocketAddr>,
        ctx: Arc<Ctx>,
        apps: Arc<Apps>,
        /// Set to `true` once; a level, so a task busy in a reload pass sees
        /// it on its next `select!`.
        stop: tokio::sync::watch::Sender<bool>,
        accept_task: Option<JoinHandle<()>>,
        unix: Option<Arc<UnixFront>>,
        /// Every served connection (TCP, app sockets, admin), for the drain.
        connections: ConnectionSet,
        /// Hot reload (`--watch`).
        reload_task: Option<JoinHandle<()>>,
    }

    impl DeployServer {
        async fn start(
            opts: DeployOptions,
            factory: Option<NvmeBackendFactory>,
            startup_pause: Option<oneshot::Receiver<()>>,
            backends: BackendSelection,
        ) -> Result<Self> {
            opts.validate()?;
            let state_dir = match &opts.state_dir {
                Some(d) => d.clone(),
                None => default_state_dir()?,
            };
            fs::create_dir_all(&state_dir).with_context(|| format!("creating {}", state_dir.display()))?;
            if let Some(dir) = &opts.apps_dir {
                fs::create_dir_all(dir)?;
            }
            let (kvm, has_kvm) = backends.open_kvm()?;
            let ctx = Arc::new(Ctx {
                factory,
                state_dir,
                volume_locks: Mutex::new(HashMap::new()),
                closed: std::sync::atomic::AtomicBool::new(false),
                kvm: Arc::new(kvm),
                has_kvm,
                backends,
                cpu: CpuPool(Arc::new(Semaphore::new(opts.vcpu_threads))),
                l0: Mutex::new([None, None, None, None]),
                elf: Mutex::new(None),
                opts,
            });
            let apps = Arc::new(Apps::default());
            let connections = ConnectionSet::default();
            // Bind first: the app sockets exist from here on, and requests wait
            // at the ready gate while the packages load.
            let unix = match &ctx.opts.unix_dir {
                Some(dir) => {
                    let front = Arc::new(UnixFront::new(dir.clone(), &ctx.opts, connections.clone()));
                    let c = ctx.clone();
                    let quick = tokio::task::spawn_blocking(move || -> Result<Vec<String>> {
                        let quick = quick_apps(&package_files(&c));
                        // Volumes before sockets: a missing or too-small
                        // volume, or one attached by another deploy on this
                        // state dir, fails startup before anything is bound
                        // (and never touches the other deploy's sockets).
                        for (app, volumes) in &quick {
                            c.preflight_volumes(app, volumes)?;
                        }
                        Ok(quick.into_iter().map(|(app, _)| app).collect())
                    })
                    .await?;
                    let names = match quick {
                        Ok(names) => names,
                        Err(e) => {
                            ctx.release_all_volumes();
                            return Err(e);
                        }
                    };
                    if let Err(e) = front.bind_early(&ctx, &apps, names).await {
                        front.abort_startup(&connections).await;
                        ctx.release_all_volumes();
                        return Err(e);
                    }
                    Some(front)
                }
                None => None,
            };
            match Self::finish_start(ctx, apps, unix.clone(), connections.clone(), startup_pause).await {
                Ok(server) => Ok(server),
                Err(e) => {
                    // Nothing of a failed start stays bound or locked.
                    if let Some(front) = &unix {
                        front.abort_startup(&connections).await;
                    }
                    Err(e)
                }
            }
        }

        /// The rest of `start`, after the early bind: load the packages, open
        /// the gate (or bind TCP), start hot reload. On error, `ctx`'s volume
        /// locks are already released.
        async fn finish_start(
            ctx: Arc<Ctx>,
            apps: Arc<Apps>,
            unix: Option<Arc<UnixFront>>,
            connections: ConnectionSet,
            startup_pause: Option<oneshot::Receiver<()>>,
        ) -> Result<Self> {
            let res = Self::finish_start_inner(ctx.clone(), apps, unix, connections, startup_pause).await;
            if res.is_err() {
                ctx.release_all_volumes();
            }
            res
        }

        async fn finish_start_inner(
            ctx: Arc<Ctx>,
            apps: Arc<Apps>,
            unix: Option<Arc<UnixFront>>,
            connections: ConnectionSet,
            startup_pause: Option<oneshot::Receiver<()>>,
        ) -> Result<Self> {
            if let Some(pause) = startup_pause {
                let _ = pause.await;
            }
            {
                sync_apps(&ctx, &apps, true).await?;
                let (c, a) = (ctx.clone(), apps.clone());
                tokio::task::spawn_blocking(move || -> Result<()> {
                    // Materialize the shared `L0`s once, before the first request.
                    for name in a.names() {
                        if let Some(Ok(t)) = a.get(&name)
                            && t.pkg.manifest.kind.l0_linked()
                        {
                            c.shared_l0(&t.pkg.manifest)?;
                        }
                    }
                    Ok(())
                })
                .await??;
            }
            let (stop, _) = tokio::sync::watch::channel(false);

            let (address, accept_task) = match &unix {
                Some(front) => {
                    front.reconcile(&ctx, &apps, true).await?;
                    front.ready.open();
                    let rules = ctx.opts.allow_logins.iter().chain(&ctx.opts.allow_tags);
                    for (app, value) in rules {
                        if let Some(app) = app
                            && apps.get(app).is_none()
                        {
                            eprintln!("[deploy] warning: rule `{app}:{value}` names no deployed app (yet)");
                        }
                    }
                    (None, None)
                }
                None => {
                    let listener = TcpListener::bind(ctx.opts.listen)
                        .await
                        .with_context(|| format!("binding {}", ctx.opts.listen))?;
                    let address = listener.local_addr()?;
                    let (ctx, apps, connections, mut stop) =
                        (ctx.clone(), apps.clone(), connections.clone(), stop.subscribe());
                    let accept_task = tokio::spawn(async move {
                        loop {
                            tokio::select! {
                                _ = stopped(&mut stop) => break,
                                res = listener.accept() => {
                                    let Ok((stream, _)) = res else { continue };
                                    let _ = stream.set_nodelay(true);
                                    let (ctx, apps) = (ctx.clone(), apps.clone());
                                    let svc = service_fn(move |req| handle(ctx.clone(), apps.clone(), req));
                                    tokio::spawn(crate::unikernel_tailscale::serve_connection(
                                        TokioIo::new(stream),
                                        svc,
                                        None,
                                        connections.clone(),
                                    ));
                                }
                            }
                        }
                    });
                    (Some(address), Some(accept_task))
                }
            };
            let reload_task = ctx.opts.watch.then(|| {
                let (ctx, apps, unix, mut stop) = (ctx.clone(), apps.clone(), unix.clone(), stop.subscribe());
                tokio::spawn(async move {
                    let mut tick = tokio::time::interval(ctx.opts.reload_interval);
                    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
                    tick.tick().await;
                    loop {
                        tokio::select! {
                            _ = stopped(&mut stop) => break,
                            _ = tick.tick() => {
                                if let Err(e) = sync_apps(&ctx, &apps, false).await {
                                    eprintln!("[deploy] reload failed: {e:#}");
                                }
                                if let Some(front) = &unix {
                                    let _ = front.reconcile(&ctx, &apps, false).await;
                                }
                            }
                        }
                    }
                })
            });
            Ok(Self { address, ctx, apps, stop, accept_task, unix, connections, reload_task })
        }

        #[cfg(feature = "unikernel-local-wal")]
        pub(super) fn move_tenants(&self) -> MoveTenants {
            MoveTenants { ctx: self.ctx.clone(), apps: self.apps.clone() }
        }

        pub fn app_names(&self) -> Vec<String> {
            self.apps.names()
        }

        pub fn state_dir(&self) -> &Path {
            &self.ctx.state_dir
        }

        /// The `--unix-dir` sockets bound right now (sorted by app; empty for
        /// the TCP listener).
        pub fn unix_sockets(&self) -> Vec<PathBuf> {
            self.unix.as_ref().map_or_else(Vec::new, |front| front.sockets())
        }

        /// The `--admin` control socket with `--unix-dir`.
        pub fn admin_socket(&self) -> Option<PathBuf> {
            let front = self.unix.as_ref()?;
            front.admin.as_ref()?;
            Some(front.dir.join(ADMIN_SOCKET))
        }

        /// `tailscale serve` commands and the policy fragment that publish
        /// the current apps' sockets on `tailnet` (`None` without
        /// `--unix-dir`). An app's grant sources are its `--allow-login` /
        /// `--allow-tag` rules, or `autogroup:member` when it has none.
        pub fn tailscale_service_config(&self, tailnet: &str, host_tag: &str) -> Result<Option<TailscaleServiceConfig>> {
            let Some(front) = &self.unix else { return Ok(None) };
            let opts = &self.ctx.opts;
            let specs: Vec<TailscaleServiceSpec> = self
                .app_names()
                .into_iter()
                .enumerate()
                .map(|(i, app)| {
                    let mut allowed_src = opts.logins_for(&app);
                    allowed_src.extend(opts.tags_for(&app));
                    if allowed_src.is_empty() {
                        allowed_src.push("autogroup:member".to_owned());
                    }
                    let fallback_https_port = u16::try_from(8443 + i).context("too many apps for the serve fallback")?;
                    Ok(TailscaleServiceSpec { app, https_port: 443, fallback_https_port, allowed_src })
                })
                .collect::<Result<_>>()?;
            Ok(Some(crate::unikernel_tailscale::generate_tailscale_service_config(&front.dir, tailnet, host_tag, &specs)?))
        }

        /// Test hook: ends `app`'s accept task without telling the front.
        #[cfg(test)]
        pub(crate) fn kill_accept_task(&self, app: &str) {
            let front = self.unix.as_ref().expect("--unix-dir");
            let sockets = front.sockets.lock().unwrap();
            sockets[app].handle.as_ref().expect("bound").abort_accept_tasks();
        }

        /// Whether `app`'s VM has been started (`None`: no such app).
        #[cfg(test)]
        pub(crate) fn tenant_started(&self, app: &str) -> Option<bool> {
            match self.apps.get(app)? {
                Ok(t) => Some(t.running.lock().unwrap_or_else(|e| e.into_inner()).is_some()),
                Err(()) => Some(false),
            }
        }

        /// In order: refuse to start any VM; stop accepting (removing the
        /// socket files); let in-flight requests finish for up to
        /// `shutdown_grace`, then close the connections still open; stop
        /// every tenant (its workers run every turn already queued, then
        /// flush and release the volume); release the volume locks.
        pub async fn shutdown(self) -> Result<()> {
            // First, so a request arriving during the drain (or on a kept-alive
            // connection afterwards) gets 503 instead of starting a VM.
            self.ctx.closed.store(true, Ordering::Release);
            self.stop.send_replace(true);
            if let Some(t) = self.accept_task {
                let _ = t.await;
            }
            // Before the sockets go, so no reload pass re-binds them.
            if let Some(t) = self.reload_task {
                let _ = t.await;
            }
            if let Some(front) = &self.unix {
                front.stop_accepting().await;
            }
            // In-flight requests finish while the tenants still run.
            let grace = self.ctx.opts.shutdown_grace;
            let left = self.connections.drain(grace).await;
            if left > 0 {
                eprintln!("[deploy] {left} connection(s) still busy after {grace:?}; closing them");
            }
            let tenants: Vec<_> = self.apps.by_name.read().unwrap_or_else(|e| e.into_inner())
                .values().filter_map(|s| match s {
                    Slot::Ready(t) => Some(t.clone()),
                    Slot::Reloading => None,
                }).collect();
            let mut errors = Vec::new();
            for tenant in tenants {
                if let Err(e) = tenant.stop(&self.ctx).await {
                    errors.push(format!("{e:#}"));
                }
            }
            // Even if a flush failed, drain the other tenants before releasing
            // locks. A consuming shutdown cannot retry: fail the CLI explicitly.
            self.ctx.release_all_volumes();
            ensure!(errors.is_empty(), "deployment shutdown failed: {}", errors.join(", "));
            Ok(())
        }
    }

    // -- CLI --------------------------------------------------------------------

    #[cfg(feature = "unikernel-local-wal")]
    const LOCAL_BLOCKING_THREADS: usize = 16;
    #[cfg(feature = "unikernel-local-wal")]
    const LOCAL_IO_HEADROOM: usize = 4;

    /// Parsed `vm deploy` arguments.
    pub(super) struct DeployCli {
        #[cfg(feature = "unikernel-local-wal")]
        pub(super) local_wal: bool,
        pub(super) opts: DeployOptions,
        /// `--print-tailscale TAILNET`.
        pub(super) print_tailscale: Option<String>,
        /// `--host-tag tag:NAME` (default `tag:offscript-host`).
        pub(super) host_tag: String,
    }

    pub(super) fn parse_deploy_args(mut args: impl Iterator<Item = String>) -> Result<DeployCli> {
        let mut opts = DeployOptions::default();
        #[cfg(feature = "unikernel-local-wal")]
        let mut local_wal = false;
        let mut vcpu_threads = None;
        let mut listen_given = false;
        let mut print_tailscale = None;
        let mut host_tag = None;
        while let Some(arg) = args.next() {
            match arg.as_str() {
                #[cfg(feature = "unikernel-local-wal")]
                "--local-wal" => local_wal = true,
                "--apps-dir" => opts.apps_dir = Some(PathBuf::from(next_value(&mut args, &arg)?)),
                "--state-dir" => opts.state_dir = Some(PathBuf::from(next_value(&mut args, &arg)?)),
                "--listen" => {
                    let v = next_value(&mut args, &arg)?;
                    opts.listen = v.parse().with_context(|| format!("--listen expects IP:PORT, got `{v}`"))?;
                    listen_given = true;
                }
                "--unix-dir" => opts.unix_dir = Some(PathBuf::from(next_value(&mut args, &arg)?)),
                "--tailscaled-socket" => opts.tailscaled_socket = Some(PathBuf::from(next_value(&mut args, &arg)?)),
                "--allow-login" => opts.allow_logins.push(parse_login_rule(&next_value(&mut args, &arg)?)?),
                "--allow-tag" => opts.allow_tags.push(parse_tag_rule(&next_value(&mut args, &arg)?)?),
                "--trusted-peer-uid" => {
                    let v = next_value(&mut args, &arg)?;
                    opts.trusted_peer_uids
                        .push(v.parse().with_context(|| format!("--trusted-peer-uid expects a numeric uid, got `{v}`"))?);
                }
                "--check-tailscale" => opts.check_tailscale = true,
                "--shutdown-grace-ms" => {
                    let v = next_value(&mut args, &arg)?;
                    opts.shutdown_grace =
                        Duration::from_millis(v.parse().with_context(|| format!("--shutdown-grace-ms expects a number, got `{v}`"))?);
                }
                "--print-tailscale" => print_tailscale = Some(next_value(&mut args, &arg)?),
                "--host-tag" => host_tag = Some(next_value(&mut args, &arg)?),
                "--vcpu-threads" => vcpu_threads = Some(next_value(&mut args, &arg)?.parse().context("--vcpu-threads expects a number")?),
                "--workers" => opts.workers = next_value(&mut args, &arg)?.parse().context("--workers expects a number")?,
                "--queue" => opts.queue_capacity = next_value(&mut args, &arg)?.parse().context("--queue expects a number")?,
                "--default-app" => opts.default_app = Some(next_value(&mut args, &arg)?),
                "--env" => {
                    let spec = next_value(&mut args, &arg)?;
                    let (app, kv) = match spec.split_once(':') {
                        Some((a, kv)) if kv.contains('=') && !a.contains('=') => (Some(a.to_owned()), kv.to_owned()),
                        _ => (None, spec),
                    };
                    if let Some((k, v)) = parse_env_spec(&kv)? {
                        opts.env.push((app, k, v));
                    }
                }
                "--admin" => opts.admin = true,
                "--no-watch" => opts.watch = false,
                "--reload-ms" => {
                    opts.reload_interval = Duration::from_millis(next_value(&mut args, &arg)?.parse().context("--reload-ms expects a number")?)
                }
                "--cache-dir" => opts.cache_dir = Some(PathBuf::from(next_value(&mut args, &arg)?)),
                "--unikernel-elf" => opts.unikernel_elf = Some(PathBuf::from(next_value(&mut args, &arg)?)),
                _ if !arg.starts_with('-') => opts.packages.push(PathBuf::from(arg)),
                other => bail!("unexpected argument to `vm deploy`: {other}"),
            }
        }
        if opts.unix_dir.is_some() {
            ensure!(!listen_given, "--listen and --unix-dir are exclusive: --unix-dir opens no TCP port");
        } else {
            ensure!(print_tailscale.is_none(), "--print-tailscale needs --unix-dir");
        }
        ensure!(host_tag.is_none() || print_tailscale.is_some(), "--host-tag only applies to --print-tailscale");
        let host_tag = host_tag.unwrap_or_else(|| "tag:offscript-host".to_owned());
        if print_tailscale.is_some() {
            validate_tag(&host_tag).context("--host-tag")?;
        }
        #[cfg(feature = "unikernel-local-wal")]
        if local_wal {
            opts.vcpu_threads = opts.vcpu_threads.min(LOCAL_BLOCKING_THREADS - LOCAL_IO_HEADROOM);
        }
        if let Some(n) = vcpu_threads {
            opts.vcpu_threads = n;
        }
        opts.validate()?;
        Ok(DeployCli {
            #[cfg(feature = "unikernel-local-wal")]
            local_wal,
            opts, print_tailscale, host_tag,
        })
    }

    pub(super) fn run_deploy_cli(args: impl Iterator<Item = String>) -> Result<()> {
        let DeployCli {
            #[cfg(feature = "unikernel-local-wal")]
            local_wal,
            opts, print_tailscale, host_tag,
        } = parse_deploy_args(args)?;
        let mut runtime = tokio::runtime::Builder::new_multi_thread();
        #[cfg(feature = "unikernel-local-wal")]
        if local_wal {
            // VM preparation may wait for disk I/O that uses the same pool.
            // Leave capacity for I/O and the serialized package loader.
            runtime.max_blocking_threads(LOCAL_BLOCKING_THREADS.max(opts.vcpu_threads + LOCAL_IO_HEADROOM));
        }
        runtime.worker_threads(2)
            .thread_stack_size(crate::GUEST_THREAD_STACK_BYTES)
            .enable_all()
            .build()?
            .block_on(async move {
                #[cfg(feature = "unikernel-local-wal")]
                let store = if local_wal {
                    let state = match &opts.state_dir {
                        Some(dir) => dir.clone(),
                        None => crate::unikernel_volume::default_state_dir()?,
                    };
                    Some(crate::unikernel_local_wal::Store::open(&state, false).await?)
                } else {
                    None
                };
                let builder = DeployServerBuilder::new(opts);
                #[cfg(feature = "unikernel-local-wal")]
                let builder = match &store {
                    Some(storage) => builder.with_nvme_backend_factory(storage.factory()),
                    None => builder,
                };
                let result = serve_cli(
                    builder, print_tailscale, host_tag,
                    #[cfg(feature = "unikernel-local-wal")]
                    store.as_ref(),
                ).await;
                #[cfg(feature = "unikernel-local-wal")]
                if let Some(storage) = store {
                    if let Err(e) = storage.close().await {
                        if result.is_ok() { return Err(e); }
                        eprintln!("also failed to close local WAL: {e:#}");
                    }
                }
                result
            })
    }

    async fn serve_cli(
        builder: DeployServerBuilder,
        print_tailscale: Option<String>,
        host_tag: String,
        #[cfg(feature = "unikernel-local-wal")] store: Option<&crate::unikernel_local_wal::Store>,
    ) -> Result<()> {
        let server = builder.start().await?;
        #[cfg(feature = "unikernel-local-wal")]
        let moves = if let Some(storage) = store {
            match storage.listen_for_moves(server.move_tenants()) {
                Ok(service) => Some(service),
                Err(e) => {
                    server.shutdown().await?;
                    return Err(e);
                }
            }
        } else {
            None
        };
        let names = server.app_names();
        match server.address {
            Some(address) => eprintln!(
                "Deploy listening on http://{address} ({} app(s): {}; state {})",
                names.len(),
                names.join(", "),
                server.state_dir().display()
            ),
            None => eprintln!(
                "Deploy serving {} app(s) on Unix sockets in {}, no TCP port ({}; state {})",
                names.len(),
                server.ctx.opts.unix_dir.as_deref().unwrap_or(Path::new("")).display(),
                names.join(", "),
                server.state_dir().display()
            ),
        }
        if let Some(admin) = server.admin_socket() {
            eprintln!("Health: curl -fsS --unix-socket {} http://localhost{ADMIN_PATH}", admin.display());
        }
        if let Some(tailnet) = &print_tailscale
            && let Some(cfg) = server.tailscale_service_config(tailnet, &host_tag)?
        {
            println!("# Tailscale Services, one name and certificate per app (run as root):");
            for cmd in &cfg.service_commands {
                println!("{cmd}");
            }
            println!("# Or, without Services, one HTTPS port per app on this node (run as root):");
            for cmd in &cfg.serve_fallback_commands {
                println!("{cmd}");
            }
            println!("# Policy-file fragment (merge into the tailnet policy):\n{}", cfg.policy_json);
            println!("# App URLs (with Services):");
            for host in &cfg.service_urls {
                println!("https://{host}");
            }
        }
        let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
        tokio::select! {
            r = tokio::signal::ctrl_c() => { r?; }
            _ = term.recv() => {}
        }
        eprintln!("Stopping (flushing volumes)…");
        #[cfg(feature = "unikernel-local-wal")]
        if let Some(service) = moves {
            // A move can be waiting for a streaming response. Start the
            // connection grace period immediately, then wait for both
            // drains before closing the cell. Tenant::drain serializes
            // shutdown and handoff of the same worker.
            let (closed, stopped) = tokio::join!(service.stop(), server.shutdown());
            return stopped.and(closed);
        }
        server.shutdown().await
    }
}

#[cfg(all(test, feature = "http"))]
mod tests {
    use super::deploy::*;
    use super::*;
    use std::collections::HashMap;
    use std::sync::Mutex;
    use std::sync::OnceLock;

    /// One prewarmed `L0` cache per test process (shared by the JS tests).
    fn test_cache_dir() -> &'static Path {
        static DIR: OnceLock<PathBuf> = OnceLock::new();
        DIR.get_or_init(|| {
            let dir = std::env::temp_dir().join(format!("offscript_pkg_cache_{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            crate::unikernel_vm::prewarm(&PrewarmOptions { cache_dir: Some(dir.clone()), unikernel_elf: None }, true)
                .expect("prewarming the L0 cache");
            dir
        })
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("offscript_pkg_{name}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_stack_size(crate::GUEST_THREAD_STACK_BYTES)
            .enable_all()
            .build()
            .unwrap()
    }

    /// A client resolving `<app>.localhost` to the deploy listener.
    fn client(addr: std::net::SocketAddr, apps: &[&str]) -> reqwest::Client {
        let mut b = reqwest::Client::builder().no_proxy();
        for app in apps {
            b = b.resolve(&format!("{app}.localhost"), addr);
        }
        b.build().unwrap()
    }

    fn deploy_opts(packages: Vec<PathBuf>, state: &Path) -> DeployOptions {
        DeployOptions {
            packages,
            state_dir: Some(state.to_path_buf()),
            listen: ([127, 0, 0, 1], 0).into(),
            watch: false,
            cache_dir: Some(test_cache_dir().to_path_buf()),
            ..Default::default()
        }
    }

    const NOTES_JS: &str = r#"
const notes = new Map();
let nextId = 1;

serve(async (req) => {
  const url = new URL(req.url);
  if (req.method === "POST" && url.pathname === "/notes") {
    const { title, tags = [] } = await req.json();
    const note = { id: nextId++, title, tags: [...new Set(tags)].toSorted() };
    notes.set(note.id, note);
    return Response.json(note, { status: 201, headers: { "x-app": "notes" } });
  }
  if (url.pathname === "/notes") {
    const all = [...notes.values()];
    return Response.json({ count: all.length, titles: all.map((n) => n.title).toReversed() });
  }
  return new Response(`notes app: ${url.pathname}`, { headers: { "x-app": "notes" } });
});
"#;

    #[test]
    fn package_inspect_and_deploy_es2025_notes_app() {
        let dir = scratch("notes");
        let src = dir.join("notes.js");
        fs::write(&src, NOTES_JS).unwrap();
        let out = dir.join("notes.offspkg");
        let rep = package(&PackageOptions {
            input: src,
            output: out.clone(),
            healthcheck: Some("/health".into()),
            cache_dir: Some(test_cache_dir().to_path_buf()),
            env: vec![("NOTES_MODE".into(), "test".into())],
            ..Default::default()
        })
        .expect("packaging notes.js");
        let m = &rep.manifest;
        assert_eq!(m.name, "notes");
        assert_eq!(m.version, "0.1.0");
        assert_eq!(m.kind, PackageKind::L0Script);
        assert_eq!(m.handler, AppHandler::JsHttp);
        assert_eq!(rep.healthcheck_status, Some(200));
        assert!(m.l1.as_ref().is_some_and(|l| l.pages > 0 && !l.self_contained));
        assert!(m.section(SectionKind::UnitCwasm).is_some() && m.section(SectionKind::L1Snapshot).is_some());
        eprintln!(
            "notes.offspkg: {} B (compile {:.1} ms, precompile {:.1} ms, $init+L1 {:.1} ms, total {:.1} ms)",
            rep.package_bytes, rep.compile_ms, rep.precompile_ms, rep.init_ms, rep.total_ms
        );

        // Inspect: every digest verifies; the text and JSON forms agree.
        let ins = inspect_package(&out, Some(test_cache_dir())).expect("inspecting notes.offspkg");
        assert_eq!(ins.package_sha256, rep.package_sha256);
        assert_eq!(ins.manifest, rep.manifest);
        assert!(ins.l0_compatibility.starts_with("ok"), "{}", ins.l0_compatibility);
        let text = ins.render();
        assert!(text.contains("notes 0.1.0") && text.contains("digests OK") && text.contains("public internet only"), "{text}");

        // Corruption anywhere is rejected: a flipped section byte, a
        // truncated file, and a forged directory entry.
        let bytes = fs::read(&out).unwrap();
        let pkg = PackageFile::open(&out).unwrap();
        let unit = pkg.entry(SectionKind::UnitCwasm).unwrap().clone();
        let mut flipped = bytes.clone();
        flipped[(unit.offset + unit.stored_len / 2) as usize] ^= 0x40;
        let bad = dir.join("flipped.offspkg");
        fs::write(&bad, &flipped).unwrap();
        let err = format!("{:#}", inspect_package(&bad, None).unwrap_err());
        assert!(err.contains("SHA-256 mismatch"), "{err}");
        // With the package digest recomputed, the section digest still catches it.
        let n = flipped.len() - 32;
        let digest = sha256_bytes(&flipped[..n]);
        flipped[n..].copy_from_slice(&digest);
        fs::write(&bad, &flipped).unwrap();
        let err = format!("{:#}", inspect_package(&bad, None).unwrap_err());
        assert!(err.contains("unit.cwasm SHA-256 mismatch"), "{err}");
        assert!(LoadedPackage::load(&bad).is_err());
        fs::write(&bad, &bytes[..bytes.len() - 100]).unwrap();
        assert!(inspect_package(&bad, None).is_err());
        let mut forged = bytes.clone();
        forged[HEADER_LEN as usize + 16..HEADER_LEN as usize + 24].copy_from_slice(&u64::MAX.to_le_bytes());
        fs::write(&bad, &forged).unwrap();
        assert!(PackageFile::open(&bad).is_err());

        // Deploy from a watched apps dir and route by `Host: notes.localhost`.
        let state = dir.join("state");
        let apps_dir = dir.join("apps");
        fs::create_dir_all(&apps_dir).unwrap();
        fs::copy(&out, apps_dir.join("notes.offspkg")).unwrap();
        let rt = runtime();
        rt.block_on(async {
            let opts = DeployOptions {
                admin: true,
                apps_dir: Some(apps_dir.clone()),
                watch: true,
                reload_interval: std::time::Duration::from_millis(50),
                ..deploy_opts(Vec::new(), &state)
            };
            let server = DeployServerBuilder::new(opts).start().await.expect("starting deploy");
            assert_eq!(server.app_names(), ["notes"]);
            let addr = server.address.expect("TCP listener");
            let c = client(addr, &["notes"]);
            let base = format!("http://notes.localhost:{}", addr.port());
            let r = c
                .post(format!("{base}/notes"))
                .header("content-type", "application/json")
                .body(serde_json::json!({ "title": "ship PKG-2", "tags": ["b", "a", "b"] }).to_string())
                .send()
                .await
                .unwrap();
            assert_eq!(r.status(), 201);
            assert_eq!(r.headers()["x-app"], "notes");
            let note: serde_json::Value = serde_json::from_slice(&r.bytes().await.unwrap()).unwrap();
            assert_eq!(note, serde_json::json!({ "id": 1, "title": "ship PKG-2", "tags": ["a", "b"] }));
            c.post(format!("{base}/notes")).body(r#"{"title":"second"}"#).send().await.unwrap();
            let all: serde_json::Value =
                serde_json::from_slice(&c.get(format!("{base}/notes")).send().await.unwrap().bytes().await.unwrap()).unwrap();
            assert_eq!(all, serde_json::json!({ "count": 2, "titles": ["second", "ship PKG-2"] }));
            // Keep-alive: several requests on one connection; header routing.
            for i in 0..5 {
                let r = c.get(format!("http://127.0.0.1:{}/p{i}", addr.port())).header("x-offscript-app", "notes").send().await.unwrap();
                assert_eq!(r.text().await.unwrap(), format!("notes app: /p{i}"));
            }
            // Unknown apps are 404, the admin endpoint is opt-in.
            let r = c.get(format!("http://127.0.0.1:{}/", addr.port())).header("x-offscript-app", "nope").send().await.unwrap();
            assert_eq!(r.status(), 404);
            let health = c
                .get(format!("http://127.0.0.1:{}/__offscript/health?probe=1", addr.port()))
                .send()
                .await
                .unwrap();
            let health: serde_json::Value = serde_json::from_slice(&health.bytes().await.unwrap()).unwrap();
            assert_eq!(health["ok"], true, "{health}");
            assert_eq!(health["apps"][0]["name"], "notes");
            assert_eq!(health["apps"][0]["healthcheck"], 200);

            // Hot reload: a new version dropped into the apps dir replaces
            // the running one (fresh VMs, so the in-memory notes are gone).
            let v2_src = dir.join("notes-v2.js");
            fs::write(&v2_src, NOTES_JS.replace("notes app: ", "notes v2: ")).unwrap();
            let v2_out = apps_dir.join("notes.offspkg");
            tokio::task::spawn_blocking(move || {
                package(&PackageOptions {
                    input: v2_src,
                    output: v2_out,
                    name: Some("notes".into()),
                    version: Some("0.2.0".into()),
                    cache_dir: Some(test_cache_dir().to_path_buf()),
                    ..Default::default()
                })
            })
            .await
            .unwrap()
            .expect("packaging notes v2");
            let t = std::time::Instant::now();
            loop {
                let r = c.get(format!("{base}/hello")).send().await.unwrap();
                let status = r.status();
                let text = r.text().await.unwrap();
                if text == "notes v2: /hello" {
                    break;
                }
                assert!(status == 200 || status == 503, "{status} {text}");
                assert!(t.elapsed().as_secs() < 30, "hot reload did not happen: {text}");
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
            let all = c.get(format!("{base}/notes")).send().await.unwrap().bytes().await.unwrap();
            assert_eq!(serde_json::from_slice::<serde_json::Value>(&all).unwrap()["count"], 0);
            server.shutdown().await.unwrap();
        });
    }

    /// A Vaultwarden-shaped native WASI reactor: `_initialize` reads
    /// `/nvme/config.json`; `offscript.http.dispatch` serves JSON, binary
    /// (`B`-framed) and durable `/nvme/data.bin` writes (`fd_sync`).
    const VAULT_WAT: &str = r#"
(module
  (import "wasi_snapshot_preview1" "fd_prestat_get" (func $prestat_get (param i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_prestat_dir_name" (func $prestat_name (param i32 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "path_open" (func $path_open (param i32 i32 i32 i32 i32 i64 i64 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_read" (func $fd_read (param i32 i32 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_write" (func $fd_write (param i32 i32 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_sync" (func $fd_sync (param i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_close" (func $fd_close (param i32) (result i32)))
  (memory (export "memory") 32)
  (global (export "fs_http_in") i32 (i32.const 65536))
  (global (export "fs_http_out") i32 (i32.const 1179648))
  (global $out_len (export "fs_http_out_len") (mut i32) (i32.const 0))
  (global $nvme (mut i32) (i32.const -1))
  (global $cfg_len (mut i32) (i32.const 0))
  (data (i32.const 48) "/nvme")
  (data (i32.const 64) "config.json")
  (data (i32.const 80) "data.bin")
  (data (i32.const 96) "200\ncontent-type\tapplication/json\nx-app\tvault\n\n\00")
  (data (i32.const 160) "200\ncontent-type\tapplication/octet-stream\n\00")
  (data (i32.const 224) "201\ncontent-type\ttext/plain\n\nstored\00")
  (data (i32.const 288) "404\ncontent-type\ttext/plain\n\nnot found\00")
  (data (i32.const 352) "500\ncontent-type\ttext/plain\n\nnvme error\00")

  (func $putb (param $b i32)
    (i32.store8 (i32.add (i32.const 1179648) (global.get $out_len)) (local.get $b))
    (global.set $out_len (i32.add (global.get $out_len) (i32.const 1))))
  (func $puts (param $p i32)
    (block $done (loop $l
      (br_if $done (i32.eqz (i32.load8_u (local.get $p))))
      (call $putb (i32.load8_u (local.get $p)))
      (local.set $p (i32.add (local.get $p) (i32.const 1)))
      (br $l))))
  (func $putmem (param $p i32) (param $n i32)
    (memory.copy (i32.add (i32.const 1179648) (global.get $out_len)) (local.get $p) (local.get $n))
    (global.set $out_len (i32.add (global.get $out_len) (local.get $n))))
  ;; `B` + u32 head length + head (`STATUS\nname\tvalue\n`), then the body.
  (func $binary_head
    (call $putb (i32.const 66))
    (global.set $out_len (i32.const 5))
    (call $puts (i32.const 160))
    (i32.store (i32.const 1179649) (i32.sub (global.get $out_len) (i32.const 5))))

  (func $find_nvme
    (local $fd i32)
    (local.set $fd (i32.const 3))
    (block $done (loop $l
      (br_if $done (i32.ge_u (local.get $fd) (i32.const 16)))
      (if (i32.eqz (call $prestat_get (local.get $fd) (i32.const 16)))
        (then
          (if (i32.eq (i32.load (i32.const 20)) (i32.const 5))
            (then
              (drop (call $prestat_name (local.get $fd) (i32.const 32) (i32.const 5)))
              (if (i32.and
                    (i32.eq (i32.load (i32.const 32)) (i32.load (i32.const 48)))
                    (i32.eq (i32.load8_u (i32.const 36)) (i32.load8_u (i32.const 52))))
                (then (global.set $nvme (local.get $fd)) (br $done)))))))
      (local.set $fd (i32.add (local.get $fd) (i32.const 1)))
      (br $l))))

  (func $open (param $p i32) (param $n i32) (param $oflags i32) (result i32)
    (if (i32.lt_s (global.get $nvme) (i32.const 0)) (then (return (i32.const -1))))
    (if (call $path_open (global.get $nvme) (i32.const 0) (local.get $p) (local.get $n) (local.get $oflags)
          (i64.const -1) (i64.const -1) (i32.const 0) (i32.const 12))
      (then (return (i32.const -1))))
    (i32.load (i32.const 12)))

  (func $read_all (param $fd i32) (param $dst i32) (param $cap i32) (result i32)
    (local $n i32)
    (block $done (loop $l
      (i32.store (i32.const 0) (i32.add (local.get $dst) (local.get $n)))
      (i32.store (i32.const 4) (i32.sub (local.get $cap) (local.get $n)))
      (br_if $done (call $fd_read (local.get $fd) (i32.const 0) (i32.const 1) (i32.const 8)))
      (br_if $done (i32.eqz (i32.load (i32.const 8))))
      (local.set $n (i32.add (local.get $n) (i32.load (i32.const 8))))
      (br_if $done (i32.ge_u (local.get $n) (local.get $cap)))
      (br $l)))
    (local.get $n))

  (func $write_all (param $fd i32) (param $src i32) (param $len i32) (result i32)
    (local $n i32)
    (block $done (loop $l
      (br_if $done (i32.ge_u (local.get $n) (local.get $len)))
      (i32.store (i32.const 0) (i32.add (local.get $src) (local.get $n)))
      (i32.store (i32.const 4) (i32.sub (local.get $len) (local.get $n)))
      (if (call $fd_write (local.get $fd) (i32.const 0) (i32.const 1) (i32.const 8))
        (then (return (i32.const -1))))
      (local.set $n (i32.add (local.get $n) (i32.load (i32.const 8))))
      (br $l)))
    (i32.const 0))

  (func (export "_initialize")
    (local $fd i32)
    (call $find_nvme)
    (local.set $fd (call $open (i32.const 64) (i32.const 11) (i32.const 0)))
    (if (i32.ge_s (local.get $fd) (i32.const 0))
      (then
        (global.set $cfg_len (call $read_all (local.get $fd) (i32.const 4096) (i32.const 4096)))
        (drop (call $fd_close (local.get $fd))))))

  (func (export "offscript.http.dispatch") (param $len i32) (result i32)
    (local $head i32) (local $body i32) (local $end i32) (local $p i32) (local $fd i32) (local $n i32) (local $route i32)
    (global.set $out_len (i32.const 0))
    (local.set $end (i32.add (i32.const 65536) (local.get $len)))
    (if (i32.eq (i32.load8_u (i32.const 65536)) (i32.const 66))
      (then
        (local.set $head (i32.const 65541))
        (local.set $body (i32.add (i32.const 65541) (i32.load (i32.const 65537)))))
      (else
        (local.set $head (i32.const 65537))
        (local.set $body (local.get $end))
        (local.set $p (local.get $head))
        (block $found (loop $l
          (br_if $found (i32.ge_u (i32.add (local.get $p) (i32.const 1)) (local.get $end)))
          (if (i32.and (i32.eq (i32.load8_u (local.get $p)) (i32.const 10))
                       (i32.eq (i32.load8_u (i32.add (local.get $p) (i32.const 1))) (i32.const 10)))
            (then (local.set $body (i32.add (local.get $p) (i32.const 2))) (br $found)))
          (local.set $p (i32.add (local.get $p) (i32.const 1)))
          (br $l)))))
    ;; `METHOD\thttp://host/path`: skip to the tab, `http://`, then the `/`.
    (local.set $p (local.get $head))
    (block $t (loop $l
      (br_if $t (i32.eq (i32.load8_u (local.get $p)) (i32.const 9)))
      (local.set $p (i32.add (local.get $p) (i32.const 1)))
      (br $l)))
    (local.set $p (i32.add (local.get $p) (i32.const 8)))
    (block $s (loop $l
      (br_if $s (i32.eq (i32.load8_u (local.get $p)) (i32.const 47)))
      (local.set $p (i32.add (local.get $p) (i32.const 1)))
      (br $l)))
    (local.set $route (i32.load8_u (i32.add (local.get $p) (i32.const 1))))
    ;; GET /config: the JSON `_initialize` read from /nvme.
    (if (i32.eq (local.get $route) (i32.const 99))
      (then
        (call $puts (i32.const 96))
        (call $putmem (i32.const 4096) (global.get $cfg_len))
        (return (i32.const 0))))
    ;; GET /binary: bytes 0..=255.
    (if (i32.eq (local.get $route) (i32.const 98))
      (then
        (call $binary_head)
        (local.set $n (i32.const 0))
        (block $done (loop $l
          (br_if $done (i32.ge_u (local.get $n) (i32.const 256)))
          (call $putb (local.get $n))
          (local.set $n (i32.add (local.get $n) (i32.const 1)))
          (br $l)))
        (return (i32.const 0))))
    (if (i32.eq (local.get $route) (i32.const 100))
      (then
        ;; POST /data: replace /nvme/data.bin, fsync.
        (if (i32.eq (i32.load8_u (local.get $head)) (i32.const 80))
          (then
            (local.set $fd (call $open (i32.const 80) (i32.const 8) (i32.const 9)))
            (if (i32.lt_s (local.get $fd) (i32.const 0))
              (then (call $puts (i32.const 352)) (return (i32.const 0))))
            (if (i32.or
                  (call $write_all (local.get $fd) (local.get $body) (i32.sub (local.get $end) (local.get $body)))
                  (call $fd_sync (local.get $fd)))
              (then (drop (call $fd_close (local.get $fd))) (call $puts (i32.const 352)) (return (i32.const 0))))
            (drop (call $fd_close (local.get $fd)))
            (call $puts (i32.const 224))
            (return (i32.const 0))))
        ;; GET /data
        (local.set $fd (call $open (i32.const 80) (i32.const 8) (i32.const 0)))
        (if (i32.lt_s (local.get $fd) (i32.const 0))
          (then (call $puts (i32.const 288)) (return (i32.const 0))))
        (local.set $n (call $read_all (local.get $fd) (i32.const 8192) (i32.const 57344)))
        (drop (call $fd_close (local.get $fd)))
        (call $binary_head)
        (call $putmem (i32.const 8192) (local.get $n))
        (return (i32.const 0))))
    (call $puts (i32.const 288))
    (i32.const 0))
)
"#;

    const VAULT_CONFIG: &str = r#"{"domain":"https://vault.localhost","signups_allowed":false}"#;

    /// A stateless native app (no volume): replies `INITS/HITS`, the number
    /// of `$init` runs and requests this VM has seen; a `~` anywhere in the
    /// request traps.
    const COUNTER_WAT: &str = r#"
(module
  (memory (export "memory") 32)
  (global (export "fs_http_in") i32 (i32.const 65536))
  (global (export "fs_http_out") i32 (i32.const 1179648))
  (global $out_len (export "fs_http_out_len") (mut i32) (i32.const 0))
  (global $inits (mut i32) (i32.const 0))
  (global $hits (mut i32) (i32.const 0))
  (data (i32.const 96) "200\ncontent-type\ttext/plain\n\n")
  (func (export "_initialize")
    (global.set $inits (i32.add (global.get $inits) (i32.const 1))))
  (func (export "offscript.http.dispatch") (param $len i32) (result i32)
    (local $p i32)
    (local.set $p (i32.const 65536))
    (block $done (loop $l
      (br_if $done (i32.ge_u (local.get $p) (i32.add (i32.const 65536) (local.get $len))))
      (if (i32.eq (i32.load8_u (local.get $p)) (i32.const 126)) (then unreachable))
      (local.set $p (i32.add (local.get $p) (i32.const 1)))
      (br $l)))
    (global.set $hits (i32.add (global.get $hits) (i32.const 1)))
    (memory.copy (i32.const 1179648) (i32.const 96) (i32.const 29))
    (i32.store8 (i32.const 1179677) (i32.add (i32.const 48) (global.get $inits)))
    (i32.store8 (i32.const 1179678) (i32.const 47))
    (i32.store8 (i32.const 1179679) (i32.add (i32.const 48) (global.get $hits)))
    (global.set $out_len (i32.const 32))
    (i32.const 0))
)
"#;

    #[test]
    fn pbkdf2_guest_marker_derives_and_verifies_inside_the_vm() {
        // No existing imports. Linking must insert the import section and
        // remap the app's functions, including the synthesized run shim.
        // PBKDF2-HMAC-SHA256("password", "salt", 2), one block.
        let app = COUNTER_WAT.replace(
            r#"(func (export "_initialize")"#,
            r#"
  (func $pbkdf2 (export "offscript_crypto_v1.ocv1_pbkdf2_sha256")
    (param i32 i32 i32 i32 i32 i32 i32) (result i32) i32.const -1)
  (data (i32.const 0) "passwordsalt")
  (data (i32.const 32) "\ae\4d\0c\95\af\6b\46\d3\2d\0a\df\f9\28\f0\6d\d0\2a\30\3f\8e\f3\c2\51\df\d6\e2\d8\5a\95\47\4c\43")
  ;; Independent hashlib.pbkdf2_hmac vectors with zero-filled password and salt.
  (data (i32.const 128) "\f7\ce\0b\65\3d\2d\72\a4\10\8c\f5\ab\e9\12\ff\dd\77\76\16\db\bb\27\a7\0e\82\04\f3\ae\2d\0f\6f\ad")
  (data (i32.const 160) "\28\03\6d\e2\1a\4a\f3\f6\6b\f7\7d\db\b5\61\73\11\ce\8b\9d\f7\df\e1\75\27\28\25\bb\6d\9b\8b\0e\17")
  (data (i32.const 192) "\f6\bc\55\b3\36\a4\01\a3\52\10\e4\f7\8e\9f\17\93\97\ef\f2\90\21\ca\46\72\ee\24\53\76\75\d4\24\a4")
  (func $zeros (param $pw i32) (param $salt i32) (param $it i32) (param $key i32)
    (if (call $pbkdf2 (i32.const 1) (i32.const 256) (local.get $pw)
          (i32.const 256) (local.get $salt) (local.get $it) (local.get $key))
        (then unreachable)))
  (func $check (param $op i32) (param $pw i32) (param $it i32) (param $key i32) (param $rc i32)
    (if (i32.ne (call $pbkdf2 (local.get $op) (local.get $pw) (i32.const 8)
                   (i32.const 8) (i32.const 4) (local.get $it) (local.get $key))
                (local.get $rc)) (then unreachable)))
  (func (export "_initialize")
    ;; Empty inputs, long HMAC key with two-block padding, maximum inputs.
    i32.const 0 i32.const 0 i32.const 1 i32.const 128 call $zeros
    i32.const 65 i32.const 52 i32.const 3 i32.const 160 call $zeros
    i32.const 4096 i32.const 4096 i32.const 17 i32.const 192 call $zeros
    ;; Reject invalid requests without overwriting the known hash.
    i32.const 0 i32.const -1 i32.const 2 i32.const 32 i32.const 2 call $check
    i32.const 0 i32.const 0 i32.const 0 i32.const 32 i32.const 3 call $check
    i32.const 0 i32.const 0 i32.const 1000001 i32.const 32 i32.const 3 call $check
    i32.const 0 i32.const 0 i32.const 2 i32.const 2097121 i32.const 2 call $check
    i32.const 2 i32.const 0 i32.const 2 i32.const 32 i32.const 1 call $check
    i32.const 1 i32.const 1 i32.const 2 i32.const 32 i32.const 9 call $check
    i32.const 1 i32.const 0 i32.const 2 i32.const 32 i32.const 0 call $check
    ;; Derive over the inputs, then compare the entire block.
    i32.const 0 i32.const 0 i32.const 2 i32.const 0 i32.const 0 call $check
    (if (i64.ne (i64.load (i32.const 0)) (i64.load (i32.const 32))) (then unreachable))
    (if (i64.ne (i64.load (i32.const 8)) (i64.load (i32.const 40))) (then unreachable))
    (if (i64.ne (i64.load (i32.const 16)) (i64.load (i32.const 48))) (then unreachable))
    (if (i64.ne (i64.load (i32.const 24)) (i64.load (i32.const 56))) (then unreachable))
"#,
        );
        let dir = scratch("pbkdf2");
        let src = dir.join("hash.wat");
        fs::write(&src, app).unwrap();
        let pkg = dir.join("hash.offspkg");
        package(&PackageOptions {
            input: src,
            output: pkg.clone(),
            name: Some("hash".into()),
            version: Some("1.0.0".into()),
            memory_mb: Some(64),
            ..Default::default()
        }).unwrap();
        runtime().block_on(async {
            let server = DeployServerBuilder::new(deploy_opts(vec![pkg], &dir.join("state"))).start().await.unwrap();
            let addr = server.address.unwrap();
            let reply = client(addr, &["hash"]).get(format!("http://hash.localhost:{}/", addr.port()))
                .send().await.unwrap();
            assert_eq!(reply.text().await.unwrap(), "1/1");
            server.shutdown().await.unwrap();
        });
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn pbkdf2_marker_rejects_the_wrong_signature() {
        let bad = wat::parse_str(r#"(module
            (func (export "offscript_crypto_v1.ocv1_pbkdf2_sha256") (param i64)))"#).unwrap();
        assert!(WasmShape::parse(&bad).is_err());
    }

    /// Native Wasm is never booted at package time and never snapshotted:
    /// the package is code only (even with a healthcheck), and each start
    /// boots the app fresh and runs `$init` once. Its memory lives on across
    /// requests; a trap restarts it from scratch.
    #[test]
    fn native_wasm_packages_hold_code_only_and_boot_fresh() {
        let dir = scratch("counter");
        let src = dir.join("counter.wat");
        fs::write(&src, COUNTER_WAT).unwrap();
        let pkg = dir.join("counter.offspkg");
        let rep = package(&PackageOptions {
            input: src,
            output: pkg.clone(),
            name: Some("counter".into()),
            version: Some("1.0.0".into()),
            memory_mb: Some(64),
            healthcheck: Some("/".into()),
            ..Default::default()
        })
        .expect("packaging counter.wat");
        let m = &rep.manifest;
        assert_eq!(m.kind, PackageKind::StandaloneWasm);
        assert!(m.l1.is_none(), "native Wasm carries no snapshot");
        assert_eq!(rep.healthcheck_status, None, "native Wasm is not booted at package time");
        let names: Vec<&str> = m.sections.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["unit.cwasm", "runtime.cwasm"]);
        assert!(m.slot0_sha256.is_empty(), "nothing restores against a kernel build");

        let state = dir.join("state");
        let rt = runtime();
        rt.block_on(async {
            let server = DeployServerBuilder::new(deploy_opts(vec![pkg.clone()], &state)).start().await.unwrap();
            let addr = server.address.expect("TCP listener");
            let c = client(addr, &["counter"]);
            let base = format!("http://counter.localhost:{}", addr.port());
            let get = |path: &'static str| {
                let (c, base) = (c.clone(), base.clone());
                async move {
                    let r = c.get(format!("{base}{path}")).send().await.unwrap();
                    (r.status().as_u16(), r.text().await.unwrap())
                }
            };
            assert_eq!(get("/").await, (200, "1/1".to_owned()), "$init ran once, at start");
            assert_eq!(get("/").await, (200, "1/2".to_owned()), "no reset between requests");
            let (status, _) = get("/~").await;
            assert!(status >= 500, "a trapping request fails ({status})");
            assert_eq!(get("/").await, (200, "1/1".to_owned()), "a trap restarts the app from scratch");
            server.shutdown().await.unwrap();
        });
        let _ = fs::remove_dir_all(&dir);
    }

    /// The vault app declares an 8 MiB `/nvme` volume: the package carries
    /// no disk and no post-`$init` snapshot, and is not booted at package time.
    fn package_vault(dir: &Path) -> PathBuf {
        package_vault_version(dir, "1.32.0")
    }

    fn package_vault_version(dir: &Path, version: &str) -> PathBuf {
        fs::create_dir_all(dir).unwrap();
        let src = dir.join("vault.wat");
        fs::write(&src, VAULT_WAT).unwrap();
        let out = dir.join("vault.offspkg");
        let rep = package(&PackageOptions {
            input: src,
            output: out.clone(),
            name: Some("vault".into()),
            version: Some(version.into()),
            volumes: vec![parse_volume_spec("/nvme:8").unwrap()],
            memory_mb: Some(64),
            healthcheck: Some("/config".into()),
            allow_egress: vec!["10.0.0.5:5432".into(), "*.example.com".into()],
            ..Default::default()
        })
        .expect("packaging vault.wat");
        let m = &rep.manifest;
        assert_eq!(m.kind, PackageKind::StandaloneWasm);
        assert_eq!(m.handler, AppHandler::WasmHttpDispatch);
        assert_eq!(m.init_shim.as_deref(), Some("_initialize"));
        assert_eq!(m.slot3_bytes, 64 << 20);
        assert_eq!(
            m.volumes,
            vec![VolumeRequirement { name: "data".into(), mount: "/nvme".into(), min_size_bytes: 8 << 20 }]
        );
        assert!(m.l1.is_none(), "a volume app gets no packaged snapshot");
        assert_eq!(rep.healthcheck_status, None, "a volume app is not booted at package time");
        let names: Vec<&str> = m.sections.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["unit.cwasm", "runtime.cwasm"], "code only: no disk, no snapshot");
        eprintln!(
            "vault.offspkg: {} B; sections {:?}; total {:.1} ms",
            rep.package_bytes,
            m.sections.iter().map(|s| (s.name.as_str(), s.stored_bytes, s.raw_bytes)).collect::<Vec<_>>(),
            rep.total_ms
        );
        let ins = inspect_package(&out, None).unwrap().render();
        assert!(ins.contains("volume       `data` at /nvme required, at least 8 MiB"), "{ins}");
        assert!(ins.contains("L1           none: $init runs at every start"), "{ins}");
        out
    }

    fn volume_img(state: &Path, app: &str) -> PathBuf {
        crate::unikernel_volume::volume_dir(state, app, "data").join(crate::unikernel_volume::IMAGE_FILE)
    }

    /// Write `/<name>` into a FAT32 image the host owns (stopped volume).
    fn write_fat_file(img: &Path, name: &str, bytes: &[u8]) {
        use offscript_unikernel_nvme::{Fat32, OpenFlags, Opened};
        let file = File::options().read(true).write(true).open(img).unwrap();
        let len = file.metadata().unwrap().len();
        let mut fs = Fat32::mount(crate::unikernel_volume::FileBlockDevice::new(&file, len), 0).map_err(|(_, e)| e).unwrap();
        let flags = OpenFlags { write: true, create: true, truncate: true, ..Default::default() };
        let Ok(Opened::File(h)) = fs.open(name, flags, 0) else { panic!("create {name}") };
        fs.write_at(h, Some(0), bytes, 0).unwrap();
        fs.close(h).unwrap();
        let (_, res) = fs.unmount();
        res.unwrap();
    }

    /// Read `/data.bin` from a FAT32 image the host owns.
    fn read_fat_file(img: &Path, name: &str) -> Option<Vec<u8>> {
        use offscript_unikernel_nvme::{Fat32, OpenFlags, Opened};
        let file = File::options().read(true).write(true).open(img).unwrap();
        let len = file.metadata().unwrap().len();
        let mut fs = Fat32::mount(crate::unikernel_volume::FileBlockDevice::new(&file, len), 0).ok()?;
        let Ok(Opened::File(h)) = fs.open(name, OpenFlags { read: true, ..Default::default() }, 0) else {
            return None;
        };
        let mut out = vec![0u8; 1 << 16];
        let n = fs.read_at(h, 0, &mut out).unwrap();
        out.truncate(n);
        Some(out)
    }

    /// `GET /config`: what `_initialize` read from `/nvme/config.json`.
    async fn vault_config(c: &reqwest::Client, base: &str) -> Vec<u8> {
        let r = c.get(format!("{base}/config")).send().await.unwrap();
        assert_eq!(r.status(), 200);
        assert_eq!(r.headers()["content-type"], "application/json");
        assert_eq!(r.headers()["x-app"], "vault");
        r.bytes().await.unwrap().to_vec()
    }

    async fn exercise_vault(c: &reqwest::Client, base: &str, payload: Option<&[u8]>) -> Option<Vec<u8>> {
        let bin = c.get(format!("{base}/binary")).send().await.unwrap();
        assert_eq!(bin.headers()["content-type"], "application/octet-stream");
        assert_eq!(bin.bytes().await.unwrap().to_vec(), (0..=255u8).collect::<Vec<_>>());
        if let Some(p) = payload {
            let r = c.post(format!("{base}/data")).body(p.to_vec()).send().await.unwrap();
            assert_eq!(r.status(), 201, "{:?}", r.text().await);
        }
        let r = c.get(format!("{base}/data")).send().await.unwrap();
        if r.status() == 404 {
            return None;
        }
        assert_eq!(r.status(), 200);
        Some(r.bytes().await.unwrap().to_vec())
    }

    fn vault_payload() -> Vec<u8> {
        // Non-ASCII: crosses as `B` ingress.
        (0..3000u32).map(|i| (i * 7 + i / 13) as u8).collect()
    }

    #[cfg(feature = "unikernel-local-wal")]
    #[test]
    fn deploy_move_one_live_wal_volume_and_back() {
        use crate::unikernel_local_wal::{Store, create_volume, move_volume};
        let dir = scratch("move-live-wal");
        let pkg = package_vault(&dir);
        let (a, b) = (dir.join("a"), dir.join("b"));
        create_volume(&a, "vault", "data", 8).unwrap();
        create_volume(&b, "neighbor", "data", 8).unwrap();
        let rt = runtime();
        let start = |path: &Path| {
            let store = rt.block_on(Store::open(path, false)).unwrap();
            let builder = DeployServerBuilder::new(deploy_opts(vec![pkg.clone()], path))
                .with_nvme_backend_factory(store.factory());
            let server = rt.block_on(builder.start()).unwrap();
            let service = rt.block_on(async { store.listen_for_moves(server.move_tenants()).unwrap() });
            let addr = server.address.unwrap();
            let http = client(addr, &["vault"]);
            let base = format!("http://vault.localhost:{}", addr.port());
            (store, server, service, http, base)
        };
        let src = start(&a);
        let dst = start(&b);
        let bytes = vault_payload();
        let get = |c: &reqwest::Client, url: &str| rt.block_on(async {
            c.get(format!("{url}/data")).send().await.unwrap().status().as_u16()
        });
        assert_eq!(rt.block_on(exercise_vault(&src.3, &src.4, Some(&bytes))), Some(bytes.clone()));
        move_volume(&a, &b, "vault", "data").unwrap();
        assert_eq!(get(&src.3, &src.4), 503);
        assert_eq!(rt.block_on(exercise_vault(&dst.3, &dst.4, None)), Some(bytes));
        move_volume(&a, &b, "vault", "data").unwrap();
        assert_eq!(dst.1.tenant_started("vault"), Some(true));
        let changed = b"written at B";
        assert_eq!(rt.block_on(exercise_vault(&dst.3, &dst.4, Some(changed))), Some(changed.to_vec()));
        move_volume(&b, &a, "vault", "data").unwrap();
        assert_eq!(get(&dst.3, &dst.4), 503);
        assert_eq!(rt.block_on(exercise_vault(&src.3, &src.4, None)), Some(changed.to_vec()));
        for (store, server, service, _, _) in [src, dst] {
            rt.block_on(async {
                tokio::try_join!(service.stop(), server.shutdown()).unwrap();
                store.close().await.unwrap();
            });
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn deploy_rejects_forced_ring_volume_before_worker_boot() {
        use offscript_unikernel_vmm::ring_backend::{UnikernelBackend, with_backend};
        let dir = scratch("forced_ring_volume");
        let pkg = package_vault(&dir);
        let state = dir.join("state");
        crate::unikernel_volume::create(&state, "vault", "data", 16).unwrap();
        let rt = runtime();
        for backend in [UnikernelBackend::Ring, UnikernelBackend::RingEmu] {
            let opts = deploy_opts(vec![pkg.clone()], &state);
            // Poll outside the override. Spawned admission and boot workers
            // must still honor the backend requested at start().
            let start = with_backend(backend, || DeployServerBuilder::new(opts).start());
            let err = rt.block_on(start).err().expect("the ring cannot emulate PCI");
            let message = format!("{err:#}");
            assert!(message.contains("NVMe") && message.contains("port I/O"), "{message}");
            assert!(message.contains(backend.name()), "{message}");
        }
        let _ = fs::remove_dir_all(&dir);
    }

    /// The app volume lifecycle end to end: a missing volume and a too-small
    /// one fail clearly (and nothing is created implicitly), the volume is
    /// attached exclusively, data persists across restarts, and `$init`
    /// runs at every start against the attached volume.
    #[test]
    fn deploy_vault_wasm_on_an_app_volume_persists_across_restarts() {
        use crate::unikernel_volume as vol;
        let dir = scratch("vault");
        let pkg = package_vault(&dir);
        let state = dir.join("state");
        let payload = vault_payload();
        let rt = runtime();
        let start = || rt.block_on(DeployServerBuilder::new(deploy_opts(vec![pkg.clone()], &state)).start());

        let err = format!("{:#}", start().err().expect("deploy without a volume must fail"));
        assert!(err.contains("app `vault` has no volume `data`"), "{err}");
        assert!(err.contains("offscript vm volume create vault --size-mb 8 --state-dir"), "{err}");
        assert!(vol::list(&state, None).unwrap().is_empty(), "deploy never creates a volume");
        assert!(!vol::volume_dir(&state, "vault", "data").exists());

        vol::create(&state, "vault", "data", 4).unwrap();
        let err = format!("{:#}", start().err().expect("a too-small volume must fail"));
        assert!(err.contains("is 4 MiB but its package requires at least 8 MiB"), "{err}");
        vol::destroy(&state, "vault", "data").unwrap();
        let v = vol::create(&state, "vault", "data", 16).unwrap();
        assert_eq!(v.meta.size_bytes, 16 << 20);
        let img = volume_img(&state, "vault");

        rt.block_on(async {
            let server = DeployServerBuilder::new(deploy_opts(vec![pkg.clone()], &state)).start().await.unwrap();
            let addr = server.address.expect("TCP listener");
            let c = client(addr, &["vault"]);
            let base = format!("http://vault.localhost:{}", addr.port());
            assert_eq!(vault_config(&c, &base).await, b"", "a new volume holds no config.json");
            assert_eq!(exercise_vault(&c, &base, None).await, None, "a new volume has no data.bin");
            assert_eq!(exercise_vault(&c, &base, Some(&payload)).await.as_deref(), Some(&payload[..]));

            // Exclusive attach: a second deploy on this state dir, and
            // `volume destroy`, both fail while the volume is attached.
            let err = DeployServerBuilder::new(deploy_opts(vec![pkg.clone()], &state)).start().await.err().unwrap();
            let err = format!("{err:#}");
            assert!(err.contains("volume `data` of app `vault` is attached by another process"), "{err}");
            let err = format!("{:#}", vol::destroy(&state, "vault", "data").unwrap_err());
            assert!(err.contains("attached by another process"), "{err}");
            server.shutdown().await.unwrap();
        });

        // The volume is a plain FAT32 image holding the write. Add a config
        // file while it is detached: the next start's `$init` must see it.
        assert_eq!(fs::metadata(&img).unwrap().len(), 16 << 20);
        assert_eq!(read_fat_file(&img, "data.bin").as_deref(), Some(&payload[..]));
        write_fat_file(&img, "config.json", VAULT_CONFIG.as_bytes());

        rt.block_on(async {
            let server = DeployServerBuilder::new(deploy_opts(vec![pkg.clone()], &state)).start().await.unwrap();
            let addr = server.address.expect("TCP listener");
            let c = client(addr, &["vault"]);
            let base = format!("http://vault.localhost:{}", addr.port());
            assert_eq!(vault_config(&c, &base).await, VAULT_CONFIG.as_bytes(), "$init ran on the attached volume");
            assert_eq!(exercise_vault(&c, &base, None).await.as_deref(), Some(&payload[..]));
            let second: Vec<u8> = payload.iter().rev().copied().collect();
            assert_eq!(exercise_vault(&c, &base, Some(&second)).await.as_deref(), Some(&second[..]));
            server.shutdown().await.unwrap();
        });
        assert_eq!(read_fat_file(&img, "data.bin").map(|d| d.len()), Some(payload.len()));
        vol::destroy(&state, "vault", "data").unwrap();
        assert!(vol::list(&state, None).unwrap().is_empty());
    }

    /// The vault app plus what a real WASI server (Vaultwarden) does at
    /// `$init` and per request: it needs `argv[0]`, generates a secret on
    /// `/nvme` (`key.bin`, from `random_get`), serves files from a read-only
    /// static mount (`/stat`), and logs to stdout during a request.
    fn keyed_wat() -> String {
        let imports = r#"(import "wasi_snapshot_preview1" "args_sizes_get" (func $args_sizes_get (param i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "random_get" (func $random_get (param i32 i32) (result i32)))
  (memory (export "memory") 32)
  (global $stat (mut i32) (i32.const -1))
  (data (i32.const 400) "/stat")
  (data (i32.const 416) "index.txt")
  (data (i32.const 432) "key.bin")
  (data (i32.const 448) "new")
  (data (i32.const 464) "static log line\n")"#;
        let funcs = r#"(func $find_pre (param $name i32) (result i32)
    (local $fd i32)
    (local.set $fd (i32.const 3))
    (block $done (loop $l
      (br_if $done (i32.ge_u (local.get $fd) (i32.const 16)))
      (if (i32.eqz (call $prestat_get (local.get $fd) (i32.const 16)))
        (then
          (if (i32.eq (i32.load (i32.const 20)) (i32.const 5))
            (then
              (drop (call $prestat_name (local.get $fd) (i32.const 32) (i32.const 5)))
              (if (i32.and
                    (i32.eq (i32.load (i32.const 32)) (i32.load (local.get $name)))
                    (i32.eq (i32.load8_u (i32.const 36)) (i32.load8_u (i32.add (local.get $name) (i32.const 4)))))
                (then (return (local.get $fd))))))))
      (local.set $fd (i32.add (local.get $fd) (i32.const 1)))
      (br $l)))
    (i32.const -1))

  ;; fd, or minus the WASI errno.
  (func $open_at (param $dir i32) (param $p i32) (param $n i32) (param $oflags i32) (result i32)
    (local $e i32)
    (if (i32.lt_s (local.get $dir) (i32.const 0)) (then (return (i32.const -1))))
    (local.set $e (call $path_open (local.get $dir) (i32.const 0) (local.get $p) (local.get $n) (local.get $oflags)
          (i64.const -1) (i64.const -1) (i32.const 0) (i32.const 12)))
    (if (local.get $e) (then (return (i32.sub (i32.const 0) (local.get $e)))))
    (i32.load (i32.const 12)))

  (func (export "_initialize")"#;
        let init = r#"(call $find_nvme)
    (drop (call $args_sizes_get (i32.const 24) (i32.const 28)))
    (if (i32.eqz (i32.load (i32.const 24))) (then unreachable))
    (global.set $stat (call $find_pre (i32.const 400)))
    ;; key.bin: generated once per disk.
    (local.set $fd (call $open (i32.const 432) (i32.const 7) (i32.const 0)))
    (if (i32.ge_s (local.get $fd) (i32.const 0))
      (then (drop (call $fd_close (local.get $fd))))
      (else
        (drop (call $random_get (i32.const 2048) (i32.const 32)))
        (local.set $fd (call $open (i32.const 432) (i32.const 7) (i32.const 9)))
        (if (i32.ge_s (local.get $fd) (i32.const 0))
          (then
            (drop (call $write_all (local.get $fd) (i32.const 2048) (i32.const 32)))
            (drop (call $fd_sync (local.get $fd)))
            (drop (call $fd_close (local.get $fd)))))))"#;
        let routes = r#";; GET /key
    (if (i32.eq (local.get $route) (i32.const 107))
      (then
        (local.set $fd (call $open (i32.const 432) (i32.const 7) (i32.const 0)))
        (if (i32.lt_s (local.get $fd) (i32.const 0)) (then (call $puts (i32.const 288)) (return (i32.const 0))))
        (local.set $n (call $read_all (local.get $fd) (i32.const 8192) (i32.const 64)))
        (drop (call $fd_close (local.get $fd)))
        (call $binary_head)
        (call $putmem (i32.const 8192) (local.get $n))
        (return (i32.const 0))))
    ;; GET /static: /stat/index.txt, after a stdout log line.
    (if (i32.eq (local.get $route) (i32.const 115))
      (then
        (drop (call $write_all (i32.const 1) (i32.const 464) (i32.const 16)))
        (local.set $fd (call $open_at (global.get $stat) (i32.const 416) (i32.const 9) (i32.const 0)))
        (if (i32.lt_s (local.get $fd) (i32.const 0)) (then (call $puts (i32.const 288)) (return (i32.const 0))))
        (local.set $n (call $read_all (local.get $fd) (i32.const 8192) (i32.const 4096)))
        (drop (call $fd_close (local.get $fd)))
        (call $puts (i32.const 96))
        (call $putmem (i32.const 8192) (local.get $n))
        (return (i32.const 0))))
    ;; GET /write: creating /stat/new must fail with EROFS (69).
    (if (i32.eq (local.get $route) (i32.const 119))
      (then
        (local.set $fd (call $open_at (global.get $stat) (i32.const 448) (i32.const 3) (i32.const 1)))
        (if (i32.eq (local.get $fd) (i32.const -69)) (then (call $puts (i32.const 224)) (return (i32.const 0))))
        (call $puts (i32.const 352))
        (return (i32.const 0))))
    (call $puts (i32.const 288))
    (i32.const 0))
)"#;
        let mut wat = VAULT_WAT.to_owned();
        for (from, to) in [
            (r#"(memory (export "memory") 32)"#, imports),
            (r#"(func (export "_initialize")"#, funcs),
            ("(call $find_nvme)\n    (local.set $fd", &format!("{init}\n    (local.set $fd")),
            ("(call $puts (i32.const 288))\n    (i32.const 0))\n)", routes),
        ] {
            assert_eq!(wat.matches(from).count(), 1, "{from}");
            wat = wat.replace(from, to);
        }
        wat
    }

    fn package_keyed(dir: &Path, version: &str, static_text: &str) -> (PathBuf, PackageReport) {
        let stat = dir.join(format!("static-{version}"));
        fs::create_dir_all(stat.join("sub")).unwrap();
        fs::write(stat.join("index.txt"), static_text).unwrap();
        fs::write(stat.join("sub/a.bin"), vec![7u8; 3000]).unwrap();
        let src = dir.join("keyed.wat");
        fs::write(&src, keyed_wat()).unwrap();
        let out = dir.join(format!("keyed-{version}.offspkg"));
        let rep = package(&PackageOptions {
            input: src,
            output: out.clone(),
            name: Some("keyed".into()),
            version: Some(version.into()),
            volumes: vec![parse_volume_spec("/nvme").unwrap()],
            memory_mb: Some(64),
            healthcheck: Some("/static".into()),
            static_dirs: vec![(stat, "/stat".into())],
            ..Default::default()
        })
        .expect("packaging keyed.wat");
        (out, rep)
    }

    /// Secrets `$init` writes to `/nvme` live on the app's volume, never in
    /// the package: two apps (state dirs) deployed from one package get
    /// different keys by construction, and an upgrade over the same volume
    /// keeps its key. Also: `argv[0]` for standalone WASI, read-only
    /// `--static-dir` mounts (extracted per version, old ones removed on
    /// upgrade), and guest stdout during a turn kept out of the reply.
    #[test]
    fn volume_secrets_static_dirs_and_argv0() {
        let dir = scratch("keyed");
        let (pkg, rep) = package_keyed(&dir, "1.0.0", "static v1\n");
        let m = &rep.manifest;
        assert_eq!(rep.healthcheck_status, None);
        assert_eq!(m.volumes.len(), 1);
        assert_eq!(m.volumes[0].min_size_bytes, 0);
        assert!(m.l1.is_none() && m.section(SectionKind::L1Snapshot).is_none());
        assert_eq!(
            m.static_dirs,
            vec![StaticDirInfo { guest_path: "/stat".into(), files: 2, dirs: 1, file_bytes: 10 + 3000 }]
        );
        let names: Vec<&str> = m.sections.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["unit.cwasm", "runtime.cwasm", "static-files"]);
        assert!(inspect_package(&pkg, None).unwrap().render().contains("static       /stat (read-only): 2 files"));

        let rt = runtime();
        let serve = |pkg: &Path, state: &Path| {
            rt.block_on(async {
                let server = DeployServerBuilder::new(deploy_opts(vec![pkg.to_path_buf()], state)).start().await.unwrap();
                let addr = server.address.expect("TCP listener");
                let c = client(addr, &["keyed"]);
                let get = |path: &'static str| {
                    let c = c.clone();
                    async move {
                        let r = c.get(format!("http://keyed.localhost:{}{path}", addr.port())).send().await.unwrap();
                        (r.status().as_u16(), r.bytes().await.unwrap().to_vec())
                    }
                };
                let (status, key) = get("/key").await;
                assert_eq!((status, key.len()), (200, 32));
                let (status, text) = get("/static").await;
                assert_eq!(status, 200, "{}", String::from_utf8_lossy(&text));
                assert_eq!(get("/write").await.0, 201, "creating a file under a static mount must fail with EROFS");
                server.shutdown().await.unwrap();
                (key, text)
            })
        };
        let (state_a, state_b) = (dir.join("state-a"), dir.join("state-b"));
        for state in [&state_a, &state_b] {
            crate::unikernel_volume::create(state, "keyed", "data", 16).unwrap();
            assert_eq!(read_fat_file(&volume_img(state, "keyed"), "key.bin"), None, "a new volume holds no key");
        }
        let (key_a, text) = serve(&pkg, &state_a);
        assert_eq!(text, b"static v1\n");
        let (key_b, _) = serve(&pkg, &state_b);
        assert_ne!(key_a, key_b, "two apps deployed from one package must not share $init secrets");
        assert_eq!(read_fat_file(&volume_img(&state_a, "keyed"), "key.bin"), Some(key_a.clone()));
        let a_bin = |state: &Path| {
            fs::read_dir(state.join("keyed"))
                .unwrap()
                .flatten()
                .filter(|e| e.file_name().to_string_lossy().starts_with("static-"))
                .map(|e| fs::read(e.path().join("d0/sub/a.bin")).unwrap().len())
                .collect::<Vec<_>>()
        };
        assert_eq!(a_bin(&state_a), vec![3000]);

        // Upgrade on the same state: the key survives, the static files are
        // the new version's, and the old version's directory is gone.
        let (pkg2, _) = package_keyed(&dir, "2.0.0", "static v2\n");
        let (key_a2, text) = serve(&pkg2, &state_a);
        assert_eq!((key_a2, text.as_slice()), (key_a, &b"static v2\n"[..]));
        assert_eq!(a_bin(&state_a), vec![3000]);
    }

    /// Packages are stateless: format-1 files (which could carry a disk),
    /// the old disk flags, and more than one volume are rejected clearly.
    #[test]
    fn format_1_packages_disk_flags_and_volume_specs() {
        let dir = scratch("format1");
        let old = dir.join("old.offspkg");
        let mut bytes = PACKAGE_MAGIC.to_vec();
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(&[0; TRAILER_LEN as usize]);
        fs::write(&old, bytes).unwrap();
        let err = format!("{:#}", PackageFile::open(&old).err().unwrap());
        assert!(err.contains("format-1 .offspkg") && err.contains("offscript vm volume create"), "{err}");
        assert!(SectionKind::from_u32(4).is_err());

        for flag in ["--nvme-size-mb", "--nvme-seed-dir", "--keep-init-state"] {
            let args = ["app.wasm", "-o", "x.offspkg", flag, "16"].map(String::from);
            let err = format!("{:#}", run_package_cli(args.into_iter()).unwrap_err());
            assert!(err.contains("packages no longer carry disks") && err.contains("--volume"), "{err}");
        }

        let v = parse_volume_spec("/nvme:512").unwrap();
        assert_eq!((v.name.as_str(), v.mount.as_str(), v.min_size_bytes), ("data", "/nvme", 512 << 20));
        assert_eq!(parse_volume_spec("db=/nvme").unwrap().name, "db");
        for bad in ["/data", "/nvme:x", "Bad=/nvme", "/nvme:2000000"] {
            assert!(parse_volume_spec(bad).is_err(), "{bad}");
        }
        let two = vec![parse_volume_spec("/nvme").unwrap(), parse_volume_spec("b=/nvme").unwrap()];
        assert!(validate_volume_requirements(&two).is_err());
    }

    #[test]
    fn console_output_before_a_flat_reply_is_split_off() {
        use super::deploy::console_prefix_len;
        assert_eq!(console_prefix_len(b"200\ncontent-type\ttext/plain\n\nok"), None);
        assert_eq!(console_prefix_len(b"204\n\n"), None);
        let logged = b"[INFO] GET /alive\nwarn: 200 things\n200\ncontent-type\ttext/plain\n\n200\nok";
        assert_eq!(console_prefix_len(logged), Some(35));
        assert_eq!(&logged[35..39], b"200\n");
        let mut binary = b"log line\nB".to_vec();
        let head = b"201\nx-a\tb\n";
        binary.extend_from_slice(&(head.len() as u32).to_le_bytes());
        binary.extend_from_slice(head);
        binary.extend_from_slice(b"\x00\x01body");
        assert_eq!(console_prefix_len(&binary), Some(9));
        assert_eq!(console_prefix_len(b"no reply here\nat all"), None);
    }

    // -- Custom `NvmeBlockBackend` (object-store shaped) -------------------------

    const OBJ_BLOCK: usize = 4096;

    /// A shared "bucket" of 4 KiB objects with an LSN per commit.
    #[derive(Default)]
    struct Bucket {
        blocks: Mutex<HashMap<u64, Box<[u8; OBJ_BLOCK]>>>,
        lsn: AtomicU64,
        reads: AtomicU64,
        commits: AtomicU64,
        fail: std::sync::atomic::AtomicBool,
        pause: std::sync::atomic::AtomicBool,
        waiting: tokio::sync::Notify,
        release: tokio::sync::Notify,
    }

    struct ObjectBlockStore {
        bucket: Arc<Bucket>,
        size: u64,
    }

    impl offscript_unikernel_vmm::nvme_backend::NvmeBlockBackend for ObjectBlockStore {
        type SnapshotToken = [u8; 8];

        fn size(&self) -> u64 {
            self.size
        }

        fn read_at(&self, off: u64, buf: &mut [u8]) -> std::io::Result<()> {
            self.bucket.reads.fetch_add(1, Ordering::Relaxed);
            let blocks = self.bucket.blocks.lock().unwrap();
            let mut pos = 0usize;
            while pos < buf.len() {
                let abs = off + pos as u64;
                let (b, inner) = (abs / OBJ_BLOCK as u64, (abs % OBJ_BLOCK as u64) as usize);
                let n = (OBJ_BLOCK - inner).min(buf.len() - pos);
                match blocks.get(&b) {
                    Some(block) => buf[pos..pos + n].copy_from_slice(&block[inner..inner + n]),
                    None => buf[pos..pos + n].fill(0),
                }
                pos += n;
            }
            Ok(())
        }

        fn poll_commit_batch(&mut self, runs: &[(u64, &[u8])]) -> offscript_unikernel_vmm::nvme_backend::StoragePoll<()> {
            use offscript_unikernel_vmm::nvme_backend::StoragePoll;
            if self.bucket.pause.swap(false, Ordering::AcqRel) {
                let mut backend = Self { bucket: self.bucket.clone(), size: self.size };
                let owned: Vec<_> = runs.iter().map(|&(off, data)| (off, data.to_vec())).collect();
                return StoragePoll::Pending(Box::pin(async move {
                    backend.bucket.waiting.notify_one();
                    backend.bucket.release.notified().await;
                    let runs: Vec<_> = owned.iter().map(|(off, data)| (*off, data.as_slice())).collect();
                    backend.commit_batch(&runs)
                }));
            }
            if self.bucket.fail.load(Ordering::Acquire) {
                return StoragePoll::Pending(Box::pin(async { Err(std::io::Error::other("quorum unavailable")) }));
            }
            StoragePoll::Ready(self.commit_batch(runs))
        }

        fn commit_batch(&mut self, runs: &[(u64, &[u8])]) -> std::io::Result<()> {
            self.bucket.commits.fetch_add(1, Ordering::Relaxed);
            let mut blocks = self.bucket.blocks.lock().unwrap();
            for &(off, data) in runs {
                let mut pos = 0usize;
                while pos < data.len() {
                    let abs = off + pos as u64;
                    let (b, inner) = (abs / OBJ_BLOCK as u64, (abs % OBJ_BLOCK as u64) as usize);
                    let n = (OBJ_BLOCK - inner).min(data.len() - pos);
                    blocks.entry(b).or_insert_with(|| Box::new([0; OBJ_BLOCK]))[inner..inner + n]
                        .copy_from_slice(&data[pos..pos + n]);
                    pos += n;
                }
            }
            self.bucket.lsn.fetch_add(1, Ordering::Release);
            Ok(())
        }

        fn durable_token(&self) -> [u8; 8] {
            self.bucket.lsn.load(Ordering::Acquire).to_le_bytes()
        }

        fn rewind_to_token(&mut self, token: &[u8]) -> std::io::Result<()> {
            // Deploy never rewinds persistent volumes.
            if token.is_empty() || token == self.durable_token() {
                Ok(())
            } else {
                Err(std::io::Error::other("ObjectBlockStore keeps no history"))
            }
        }
    }

    #[test]
    fn deploy_one_cpu_can_serve_another_tenant_during_quorum_wait() {
        let dir = scratch("shared_cpu");
        let vault = package_vault(&dir);
        let other = package_echo(&dir, "other");
        let mut opts = deploy_opts(vec![vault, other], &dir.join("state"));
        opts.vcpu_threads = 1;
        opts.queue_capacity = 1;
        let bucket = Arc::new(Bucket::default());
        let store = bucket.clone();
        runtime().block_on(async {
            let server = DeployServerBuilder::new(opts).with_nvme_backend_factory(move |_| {
                Ok(ProvidedDisk { disk: NvmeDisk::from_backend(ObjectBlockStore { bucket: store.clone(), size: 16 << 20 })? })
            }).start().await.unwrap();
            let addr = server.address.unwrap();
            let c = client(addr, &["vault", "other"]);
            let base = format!("http://vault.localhost:{}", addr.port());
            let other_url = format!("http://other.localhost:{}/hello", addr.port());
            let independent = || async {
                tokio::time::timeout(std::time::Duration::from_secs(5), c.get(&other_url).send())
                    .await.expect("blocked behind another tenant").unwrap().error_for_status().unwrap();
            };
            // First boot formats a blank volume. Both init and HTTP turns
            // must park on a remote flush without retaining the only permit.
            bucket.pause.store(true, Ordering::Release);
            let init = tokio::spawn(c.get(format!("{base}/binary")).send());
            tokio::time::timeout(std::time::Duration::from_secs(5), bucket.waiting.notified()).await.unwrap();
            independent().await;
            assert_eq!(c.get(format!("{base}/binary")).send().await.unwrap().status(), 503);
            bucket.release.notify_one();
            assert_eq!(init.await.unwrap().unwrap().status(), 200);
            bucket.pause.store(true, Ordering::Release);
            let payload = vault_payload();
            let post = tokio::spawn(c.post(format!("{base}/data")).body(payload.clone()).send());
            tokio::time::timeout(std::time::Duration::from_secs(5), bucket.waiting.notified()).await.unwrap();
            let read = tokio::spawn(c.get(format!("{base}/data")).send());
            independent().await;
            assert!(!post.is_finished() && !read.is_finished(), "flush and subsequent read must stay ordered");
            bucket.release.notify_one();
            assert_eq!(post.await.unwrap().unwrap().status(), 201);
            assert_eq!(&read.await.unwrap().unwrap().bytes().await.unwrap()[..], &payload);
            server.shutdown().await.unwrap();
        });
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn deploy_failed_init_keeps_dirty_disk_until_flush() {
        let dir = scratch("failed_init");
        let src = dir.join("trap.wat");
        // The first path_open triggers formatting. A preopen lookup alone
        // does not touch the disk. Trap after the failed formatting flush.
        let trap = VAULT_WAT.replacen(
            "(call $find_nvme)",
            "(call $find_nvme) (drop (call $open (i32.const 64) (i32.const 11) (i32.const 0))) unreachable",
            1,
        );
        fs::write(&src, trap).unwrap();
        let pkg = dir.join("trap.offspkg");
        package(&PackageOptions {
            input: src,
            output: pkg.clone(),
            name: Some("trap".into()),
            volumes: vec![parse_volume_spec("/nvme:8").unwrap()],
            memory_mb: Some(64),
            ..Default::default()
        }).unwrap();
        let mut opts = deploy_opts(vec![pkg], &dir.join("state"));
        opts.admin = true;
        let bucket = Arc::new(Bucket::default());
        let store = bucket.clone();
        bucket.fail.store(true, Ordering::Release);
        runtime().block_on(async {
            let server = DeployServerBuilder::new(opts).with_nvme_backend_factory(move |_| {
                Ok(ProvidedDisk { disk: NvmeDisk::from_backend(ObjectBlockStore { bucket: store.clone(), size: 16 << 20 })? })
            }).start().await.unwrap();
            let addr = server.address.unwrap();
            let c = client(addr, &["trap"]);
            let base = format!("http://trap.localhost:{}", addr.port());
            let first = c.get(&base).send().await.unwrap();
            assert_eq!(first.status(), 502);
            assert!(first.text().await.unwrap().contains("quorum unavailable"));
            assert_eq!(c.get(&base).send().await.unwrap().status(), 503);
            assert_eq!(c.get(format!("{base}/__offscript/health")).send().await.unwrap().status(), 503);
            assert_eq!(bucket.commits.load(Ordering::Relaxed), 0);
            bucket.fail.store(false, Ordering::Release);
            server.shutdown().await.unwrap();
            assert_eq!(bucket.commits.load(Ordering::Relaxed), 1);
        });
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn deploy_failed_flush_blocks_reload_and_fails_shutdown() {
        let dir = scratch("quorum");
        let pkg = package_vault(&dir);
        let state = dir.join("state");
        let mut opts = deploy_opts(vec![pkg.clone()], &state);
        opts.watch = true;
        opts.admin = true;
        opts.reload_interval = std::time::Duration::from_millis(50);
        let bucket = Arc::new(Bucket::default());
        let store = bucket.clone();
        runtime().block_on(async {
            let server = DeployServerBuilder::new(opts).with_nvme_backend_factory(move |_| {
                Ok(ProvidedDisk { disk: NvmeDisk::from_backend(ObjectBlockStore { bucket: store.clone(), size: 16 << 20 })? })
            }).start().await.unwrap();
            let addr = server.address.unwrap();
            let c = client(addr, &["vault"]);
            let base = format!("http://vault.localhost:{}", addr.port());
            let health = format!("{base}/__offscript/health");
            assert!(exercise_vault(&c, &base, None).await.is_none());
            let payload = vault_payload();
            let post = || c.post(format!("{base}/data")).body(payload.clone()).send();
            bucket.fail.store(true, Ordering::Release);
            assert!(!post().await.unwrap().status().is_success(), "guest fsync must fail");
            let v2 = package_vault_version(&dir.join("next"), "2.0.0");
            fs::rename(v2, &pkg).unwrap();
            let wait_for = |state: &'static str| {
                let (c, health) = (c.clone(), health.clone());
                async move {
                    tokio::time::timeout(std::time::Duration::from_secs(5), async {
                        loop {
                            let res = c.get(&health).send().await.unwrap();
                            let code = res.status().as_u16();
                            let report: serde_json::Value = serde_json::from_slice(&res.bytes().await.unwrap()).unwrap();
                            if report["apps"][0]["state"] == state {
                                break (code, report["apps"][0].clone());
                            }
                            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                        }
                    }).await.unwrap()
                }
            };
            let (code, app) = wait_for("failed").await;
            assert_eq!(code, 503);
            assert_eq!(app["version"], "1.32.0");
            assert_eq!(app["volumes"][0]["attached"], true);
            assert_eq!(post().await.unwrap().status(), 503);
            bucket.fail.store(false, Ordering::Release);
            let (code, app) = wait_for("idle").await;
            assert_eq!(code, 200);
            assert_eq!(app["version"], "2.0.0");
            assert_eq!(exercise_vault(&c, &base, None).await.unwrap(), payload, "retry kept the staged data");
            bucket.fail.store(true, Ordering::Release);
            assert!(!post().await.unwrap().status().is_success());
            let error = server.shutdown().await.unwrap_err();
            assert!(format!("{error:#}").contains("quorum unavailable"), "{error:#}");
        });
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn deploy_with_custom_nvme_backend_factory() {
        let dir = scratch("objstore");
        let pkg = package_vault(&dir);
        let state = dir.join("state");
        let buckets: Arc<Mutex<HashMap<String, Arc<Bucket>>>> = Arc::default();
        let payload = vault_payload();
        let start = |buckets: Arc<Mutex<HashMap<String, Arc<Bucket>>>>| {
            DeployServerBuilder::new(deploy_opts(vec![pkg.clone()], &state)).with_nvme_backend_factory(move |req| {
                assert_eq!((req.volume, req.mount, req.min_size_bytes), ("data", "/nvme", 8 << 20));
                // Keyed by app and volume; a new bucket starts blank and the
                // guest formats it on first use.
                let bucket = buckets.lock().unwrap().entry(format!("{}/{}", req.app, req.volume)).or_default().clone();
                Ok(ProvidedDisk { disk: NvmeDisk::from_backend(ObjectBlockStore { bucket, size: 16 << 20 })? })
            })
        };
        let rt = runtime();
        rt.block_on(async {
            let server = start(buckets.clone()).start().await.unwrap();
            let c = client(server.address.unwrap(), &["vault"]);
            let base = format!("http://vault.localhost:{}", server.address.unwrap().port());
            let bucket = || buckets.lock().unwrap()["vault/data"].clone();
            assert_eq!(exercise_vault(&c, &base, Some(&payload)).await.as_deref(), Some(&payload[..]));
            let b = bucket();
            let (reads, commits) = (b.reads.load(Ordering::Relaxed), b.commits.load(Ordering::Relaxed));
            eprintln!("object store after first deploy: {} blocks, {reads} reads, {commits} commits", b.blocks.lock().unwrap().len());
            assert!(reads > 0, "the guest read /nvme through the backend");
            // The guest's format + the `fd_sync` of POST /data.
            assert!(commits > 1);
            server.shutdown().await.unwrap();
            assert!(!crate::unikernel_volume::volume_dir(&state, "vault", "data").exists(), "no local volume image");

            let server = start(buckets.clone()).start().await.unwrap();
            let c = client(server.address.unwrap(), &["vault"]);
            let base = format!("http://vault.localhost:{}", server.address.unwrap().port());
            assert_eq!(exercise_vault(&c, &base, None).await.as_deref(), Some(&payload[..]));
            server.shutdown().await.unwrap();
        });
    }

    // -- `--unix-dir` ----------------------------------------------------------

    const ECHO_JS: &str = r#"
serve((req) => new Response(`__APP__ ${new URL(req.url).pathname} login=${req.headers.get("tailscale-user-login") ?? "-"}`));
"#;

    /// A JS app answering `<name> <path> login=<Tailscale-User-Login or ->`.
    fn package_echo(dir: &Path, name: &str) -> PathBuf {
        let src = dir.join(format!("{name}.js"));
        fs::write(&src, ECHO_JS.replace("__APP__", name)).unwrap();
        let out = dir.join(format!("{name}.offspkg"));
        package(&PackageOptions {
            input: src,
            output: out.clone(),
            name: Some(name.into()),
            cache_dir: Some(test_cache_dir().to_path_buf()),
            ..Default::default()
        })
        .unwrap_or_else(|e| panic!("packaging {name}: {e:#}"));
        out
    }

    /// Short and not yet created: `sun_path` holds 108 bytes.
    fn unix_test_dir() -> PathBuf {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = PathBuf::from(format!("/tmp/otd-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    /// One `GET` over a Unix socket with `Connection: close`; returns
    /// (status, body).
    async fn unix_get(sock: &Path, path: &str, headers: &[(&str, &str)]) -> (u16, String) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let mut stream = tokio::net::UnixStream::connect(sock).await.unwrap();
        let mut text = format!("GET {path} HTTP/1.1\r\nConnection: close\r\n");
        if !headers.iter().any(|(n, _)| n.eq_ignore_ascii_case("host")) {
            text.push_str("Host: localhost\r\n");
        }
        for (name, value) in headers {
            text.push_str(&format!("{name}: {value}\r\n"));
        }
        text.push_str("\r\n");
        stream.write_all(text.as_bytes()).await.unwrap();
        let mut response = Vec::new();
        stream.read_to_end(&mut response).await.unwrap();
        let response = String::from_utf8_lossy(&response).into_owned();
        let status = response.split(' ').nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);
        let (head, mut body) = response.split_once("\r\n\r\n").unwrap_or((&response, ""));
        if !head.to_ascii_lowercase().contains("transfer-encoding: chunked") {
            return (status, body.to_owned());
        }
        let mut out = String::new();
        while let Some((size, rest)) = body.split_once("\r\n") {
            let n = usize::from_str_radix(size.trim(), 16).unwrap();
            if n == 0 {
                break;
            }
            out.push_str(&rest[..n]);
            body = &rest[n + 2..];
        }
        (status, out)
    }

    async fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
        let t = std::time::Instant::now();
        while !done() {
            assert!(t.elapsed().as_secs() < 30, "timed out waiting for {what}");
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    }

    #[test]
    fn deploy_unix_sockets_pin_apps_and_follow_hot_reload() {
        use std::os::unix::fs::{FileTypeExt, PermissionsExt};
        let dir = scratch("unix_front");
        let alpha = package_echo(&dir, "alpha");
        let beta = package_echo(&dir, "beta");
        let apps_dir = dir.join("apps");
        fs::create_dir_all(&apps_dir).unwrap();
        fs::copy(&alpha, apps_dir.join("alpha.offspkg")).unwrap();
        let sockets = unix_test_dir();
        let (alpha_sock, beta_sock) = (sockets.join("alpha.sock"), sockets.join("beta.sock"));
        let owner_only = |sock: &Path| {
            let meta = fs::symlink_metadata(sock).unwrap();
            meta.file_type().is_socket() && meta.permissions().mode() & 0o777 == 0o600
        };
        runtime().block_on(async {
            let opts = DeployOptions {
                apps_dir: Some(apps_dir.clone()),
                unix_dir: Some(sockets.clone()),
                watch: true,
                reload_interval: std::time::Duration::from_millis(50),
                ..deploy_opts(Vec::new(), &dir.join("state"))
            };
            let server = DeployServerBuilder::new(opts).start().await.expect("starting deploy");
            assert_eq!(server.address, None, "no TCP listener with --unix-dir");
            assert_eq!(server.unix_sockets(), [alpha_sock.clone()]);
            assert!(owner_only(&alpha_sock));

            assert_eq!(unix_get(&alpha_sock, "/hi", &[]).await, (200, "alpha /hi login=-".into()));
            // The socket decides the app: routing headers and forged
            // identity headers are ignored / stripped, and the admin path
            // is an ordinary tenant path.
            let spoof = [("X-Offscript-App", "beta"), ("Host", "beta.localhost"), ("Tailscale-User-Login", "mallory@example.com")];
            assert_eq!(unix_get(&alpha_sock, "/x", &spoof).await, (200, "alpha /x login=-".into()));
            assert_eq!(
                unix_get(&alpha_sock, "/__offscript/health", &[]).await,
                (200, "alpha /__offscript/health login=-".into())
            );

            // Hot add: a package dropped into --apps-dir gets its socket.
            fs::copy(&beta, apps_dir.join("beta.offspkg")).unwrap();
            wait_for("beta.sock", || server.unix_sockets().len() == 2).await;
            assert_eq!(server.unix_sockets(), [alpha_sock.clone(), beta_sock.clone()]);
            assert!(owner_only(&beta_sock));
            assert_eq!(unix_get(&beta_sock, "/y", &[]).await, (200, "beta /y login=-".into()));
            assert_eq!(unix_get(&alpha_sock, "/x", &spoof).await, (200, "alpha /x login=-".into()));
            let to_alpha = [("X-Offscript-App", "alpha"), ("Host", "alpha.localhost")];
            assert_eq!(unix_get(&beta_sock, "/z", &to_alpha).await, (200, "beta /z login=-".into()));

            // Hot remove: the app's socket goes with it.
            fs::remove_file(apps_dir.join("alpha.offspkg")).unwrap();
            wait_for("alpha.sock removal", || server.unix_sockets().len() == 1 && !alpha_sock.exists()).await;
            assert_eq!(server.unix_sockets(), [beta_sock.clone()]);
            assert!(tokio::net::UnixStream::connect(&alpha_sock).await.is_err());
            assert_eq!(unix_get(&beta_sock, "/still", &[]).await, (200, "beta /still login=-".into()));

            server.shutdown().await.unwrap();
            assert!(!beta_sock.exists(), "sockets are removed at shutdown");
        });
        let _ = fs::remove_dir_all(&sockets);
    }

    /// One request over a Unix socket with `Connection: close`; returns
    /// (status, body bytes). Bodies are sent with `Content-Length`.
    async fn unix_send(sock: &Path, method: &str, path: &str, body: &[u8]) -> (u16, Vec<u8>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let mut stream = tokio::net::UnixStream::connect(sock).await.unwrap();
        let head = format!("{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Length: {}\r\n\r\n", body.len());
        stream.write_all(head.as_bytes()).await.unwrap();
        stream.write_all(body).await.unwrap();
        let mut response = Vec::new();
        stream.read_to_end(&mut response).await.unwrap();
        let split = response.windows(4).position(|w| w == b"\r\n\r\n").expect("response head");
        let head = String::from_utf8_lossy(&response[..split]).into_owned();
        let status = head.split(' ').nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);
        let mut body = &response[split + 4..];
        if !head.to_ascii_lowercase().contains("transfer-encoding: chunked") {
            return (status, body.to_vec());
        }
        let mut out = Vec::new();
        loop {
            let eol = body.windows(2).position(|w| w == b"\r\n").expect("chunk size line");
            let n = usize::from_str_radix(std::str::from_utf8(&body[..eol]).unwrap().trim(), 16).unwrap();
            if n == 0 {
                break;
            }
            out.extend_from_slice(&body[eol + 2..eol + 2 + n]);
            body = &body[eol + 2 + n + 2..];
        }
        (status, out)
    }

    /// Bind-first `--unix-dir` with an app volume:
    /// - a missing or too-small volume fails startup and leaves nothing bound;
    /// - a second deploy on the same state dir fails on the volume lock,
    ///   whether its `--unix-dir` is the same or not, binds nothing, and
    ///   leaves the first deploy's sockets alone;
    /// - hot reload keeps the socket inode, the volume and the lock;
    /// - shutdown removes the sockets and releases the lock.
    #[test]
    fn unix_dir_volume_app_start_failures_exclusive_attach_and_hot_reload() {
        use crate::unikernel_volume as vol;
        use std::os::unix::fs::MetadataExt;
        let dir = scratch("unix_vol");
        let v1 = package_vault(&dir);
        let v2 = package_vault_version(&dir.join("v2"), "1.33.0");
        let apps_dir = dir.join("apps");
        fs::create_dir_all(&apps_dir).unwrap();
        fs::copy(&v1, apps_dir.join("vault.offspkg")).unwrap();
        let state = dir.join("state");
        let (s1, s2) = (unix_test_dir(), unix_test_dir());
        let opts = |sockets: &Path| DeployOptions {
            apps_dir: Some(apps_dir.clone()),
            unix_dir: Some(sockets.to_path_buf()),
            admin: true,
            watch: true,
            reload_interval: std::time::Duration::from_millis(50),
            ..deploy_opts(Vec::new(), &state)
        };
        // Every entry of a socket dir (sockets, temp names), sorted.
        let entries = |d: &Path| -> Vec<String> {
            let mut v: Vec<String> = fs::read_dir(d)
                .map(|rd| rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect())
                .unwrap_or_default();
            v.sort();
            v
        };
        let payload = vault_payload();
        runtime().block_on(async {
            let start_err = |sockets: &Path| {
                let o = opts(sockets);
                async move { format!("{:#}", DeployServerBuilder::new(o).start().await.err().expect("start must fail")) }
            };
            let err = start_err(&s1).await;
            assert!(err.contains("app `vault` has no volume `data`"), "{err}");
            assert!(entries(&s1).is_empty(), "nothing bound: {:?}", entries(&s1));
            vol::create(&state, "vault", "data", 4).unwrap();
            let err = start_err(&s1).await;
            assert!(err.contains("is 4 MiB but its package requires at least 8 MiB"), "{err}");
            assert!(entries(&s1).is_empty(), "nothing bound: {:?}", entries(&s1));
            vol::destroy(&state, "vault", "data").unwrap();
            vol::create(&state, "vault", "data", 16).unwrap();

            let server = DeployServerBuilder::new(opts(&s1)).start().await.expect("starting deploy");
            let sock = s1.join("vault.sock");
            let admin = server.admin_socket().expect("--admin");
            assert_eq!(entries(&s1), ["_admin.sock", "vault.sock"]);
            let inode = fs::metadata(&sock).unwrap().ino();
            assert_eq!(unix_send(&sock, "POST", "/data", &payload).await.0, 201);

            for other in [&s1, &s2] {
                let err = start_err(other).await;
                assert!(err.contains("volume `data` of app `vault` is attached by another process"), "{err}");
            }
            assert!(entries(&s2).is_empty(), "the second deploy bound nothing: {:?}", entries(&s2));
            assert_eq!(entries(&s1), ["_admin.sock", "vault.sock"], "the first deploy's sockets are intact");
            assert_eq!(fs::metadata(&sock).unwrap().ino(), inode);
            assert_eq!(unix_send(&sock, "GET", "/data", b"").await, (200, payload.clone()));

            let (_, health) = unix_get(&admin, "/__offscript/health", &[]).await;
            let health: serde_json::Value = serde_json::from_str(&health).unwrap();
            let app = &health["apps"][0];
            assert_eq!(app["volumes"][0]["attached"], true, "{health}");
            assert_eq!(app["volumes"][0]["size_bytes"], 16 << 20, "{health}");

            // Hot reload to v2: same socket inode, same volume, lock kept.
            fs::copy(&v2, apps_dir.join(".vault.tmp")).unwrap();
            fs::rename(apps_dir.join(".vault.tmp"), apps_dir.join("vault.offspkg")).unwrap();
            let t = std::time::Instant::now();
            loop {
                let (_, h) = unix_get(&admin, "/__offscript/health", &[]).await;
                let v: serde_json::Value = serde_json::from_str(&h).unwrap_or_default();
                if v["apps"][0]["version"] == "1.33.0" {
                    break;
                }
                assert!(t.elapsed().as_secs() < 30, "timed out waiting for the reload: {h}");
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
            assert_eq!(fs::metadata(&sock).unwrap().ino(), inode, "hot reload keeps the socket");
            assert_eq!(unix_send(&sock, "GET", "/data", b"").await, (200, payload.clone()));
            let err = start_err(&s2).await;
            assert!(err.contains("attached by another process"), "{err}");
            assert!(entries(&s2).is_empty());

            server.shutdown().await.unwrap();
            assert!(entries(&s1).is_empty(), "shutdown removes the sockets: {:?}", entries(&s1));
        });
        vol::destroy(&state, "vault", "data").expect("shutdown released the lock");
        for d in [&s1, &s2] {
            let _ = fs::remove_dir_all(d);
        }
    }

    #[test]
    fn deploy_unix_socket_acl_checks_tailnet_identity_before_starting_the_vm() {
        use std::os::unix::fs::DirBuilderExt;
        let dir = scratch("unix_acl");
        let vault = package_echo(&dir, "vault");
        let open = package_echo(&dir, "open");
        let sockets = unix_test_dir();
        let ts_dir = unix_test_dir();
        fs::DirBuilder::new().mode(0o700).create(&ts_dir).unwrap();
        let ts_sock = ts_dir.join("ts.sock");
        let (vault_sock, open_sock) = (sockets.join("vault.sock"), sockets.join("open.sock"));
        let alice = [("X-Forwarded-For", "100.64.0.1"), ("Tailscale-User-Login", "mallory@example.com")];
        let mallory = [("X-Forwarded-For", "100.64.0.2")];
        let phone = [("X-Forwarded-For", "100.64.0.3")];
        let unknown = [("X-Forwarded-For", "100.64.0.9")];
        runtime().block_on(async {
            let opts = DeployOptions {
                unix_dir: Some(sockets.clone()),
                // Explicit: every app needs a verified identity, `open` too.
                tailscaled_socket: Some(ts_sock.clone()),
                allow_logins: vec![(Some("vault".into()), "alice@example.com".into())],
                allow_tags: vec![(Some("vault".into()), "tag:personal".into())],
                ..deploy_opts(vec![vault, open], &dir.join("state"))
            };
            let server = DeployServerBuilder::new(opts).start().await.expect("starting deploy");
            assert_eq!(server.unix_sockets(), [open_sock.clone(), vault_sock.clone()]);

            // tailscaled is not running yet: fail closed.
            assert_eq!(unix_get(&vault_sock, "/", &alice).await.0, 503);
            assert_eq!(unix_get(&open_sock, "/", &mallory).await.0, 503);
            // No caller address: nobody to identify.
            assert_eq!(unix_get(&vault_sock, "/", &[]).await.0, 403);
            assert_eq!(unix_get(&vault_sock, "/", &[("Tailscale-User-Login", "alice@example.com")]).await.0, 403);
            assert_eq!(unix_get(&open_sock, "/", &[]).await.0, 403);
            assert_eq!(server.tenant_started("vault"), Some(false));
            assert_eq!(server.tenant_started("open"), Some(false));

            let hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let mock = crate::unikernel_tailscale::tests::mock_tailscaled(ts_sock.clone(), hits.clone()).await;
            // Identified but not allowed on vault; unknown to tailscaled.
            assert_eq!(unix_get(&vault_sock, "/", &mallory).await.0, 403);
            assert_eq!(unix_get(&open_sock, "/", &unknown).await.0, 403);
            assert_eq!(server.tenant_started("vault"), Some(false));
            assert_eq!(server.tenant_started("open"), Some(false));
            // Allowed: the forged login is replaced with the verified one.
            assert_eq!(unix_get(&vault_sock, "/a", &alice).await, (200, "vault /a login=alice@example.com".into()));
            assert_eq!(server.tenant_started("vault"), Some(true));
            // A tagged device has a tag but no user login.
            assert_eq!(unix_get(&vault_sock, "/p", &phone).await, (200, "vault /p login=-".into()));
            // `open` has no rules: any verified tailnet caller.
            assert_eq!(unix_get(&open_sock, "/m", &mallory).await, (200, "open /m login=mallory@example.com".into()));
            assert!(hits.load(std::sync::atomic::Ordering::Relaxed) >= 4);

            // Grant sources follow the rules; rule-less apps get autogroup:member.
            let cfg = server.tailscale_service_config("example.ts.net", "tag:offscript-host").unwrap().unwrap();
            let policy: serde_json::Value = serde_json::from_str(&cfg.policy_json).unwrap();
            assert_eq!(policy["grants"][0]["src"], serde_json::json!(["autogroup:member"]));
            assert_eq!(policy["grants"][0]["dst"], serde_json::json!(["svc:open"]));
            assert_eq!(policy["grants"][1]["src"], serde_json::json!(["alice@example.com", "tag:personal"]));
            assert_eq!(policy["grants"][1]["dst"], serde_json::json!(["svc:vault"]));
            assert_eq!(cfg.serve_fallback_commands.len(), 2);
            assert!(cfg.service_commands[1].ends_with(&format!("unix:{}", vault_sock.display())), "{:?}", cfg.service_commands);

            server.shutdown().await.unwrap();
            mock.abort();
        });
        let _ = fs::remove_dir_all(&sockets);
        let _ = fs::remove_dir_all(&ts_dir);
    }

    /// A stand-in `tailscaled` LocalAPI: `status` reports `state.0` as the
    /// backend state, `serve-config` returns `state.1`, and WhoIs knows
    /// `100.64.0.1` (alice).
    async fn mock_local_api(path: PathBuf, state: Arc<Mutex<(String, String)>>) -> tokio::task::JoinHandle<()> {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::UnixListener::bind(&path).unwrap();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let state = state.clone();
                tokio::spawn(async move {
                    let mut request = Vec::new();
                    let mut buf = [0u8; 1024];
                    while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                        match stream.read(&mut buf).await {
                            Ok(0) | Err(_) => return,
                            Ok(n) => request.extend_from_slice(&buf[..n]),
                        }
                    }
                    let request = String::from_utf8_lossy(&request).into_owned();
                    let target = request.split(' ').nth(1).unwrap_or("").to_owned();
                    let (backend, serve) = state.lock().unwrap().clone();
                    let (status, body) = if target.starts_with("/localapi/v0/status") {
                        ("200 OK", format!(r#"{{"Version":"1.104.5","BackendState":"{backend}"}}"#))
                    } else if target == "/localapi/v0/serve-config" {
                        ("200 OK", serve)
                    } else if target == "/localapi/v0/whois?addr=100.64.0.1" {
                        ("200 OK", r#"{"Node":{"Name":"alice-laptop.t.ts.net.","Tags":null},"UserProfile":{"LoginName":"alice@example.com","DisplayName":"Alice"}}"#.to_owned())
                    } else {
                        ("404 Not Found", "not found\n".to_owned())
                    };
                    let response = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\n\r\n{body}", body.len());
                    let _ = stream.write_all(response.as_bytes()).await;
                });
            }
        })
    }

    /// `GET /__offscript/health` on the admin socket: (status, JSON).
    async fn health(admin: &Path) -> (u16, serde_json::Value) {
        let (status, body) = unix_get(admin, "/__offscript/health", &[]).await;
        (status, serde_json::from_str(&body).unwrap_or_else(|e| panic!("{e}: {body}")))
    }

    #[test]
    fn deploy_unix_health_checks_and_repairs_sockets_on_demand() {
        use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, PermissionsExt};
        let dir = scratch("unix_health");
        let alpha = package_echo(&dir, "alpha");
        let beta = package_echo(&dir, "beta");
        let sockets = unix_test_dir();
        let ts_dir = unix_test_dir();
        fs::DirBuilder::new().mode(0o700).create(&ts_dir).unwrap();
        let ts_sock = ts_dir.join("ts.sock");
        let alpha_sock = sockets.join("alpha.sock");
        let admin_sock = sockets.join("_admin.sock");
        let alice = [("X-Forwarded-For", "100.64.0.1")];
        runtime().block_on(async {
            let opts = DeployOptions {
                unix_dir: Some(sockets.clone()),
                admin: true,
                tailscaled_socket: Some(ts_sock.clone()),
                health_cache: std::time::Duration::ZERO,
                ..deploy_opts(vec![alpha, beta], &dir.join("state"))
            };
            let server = DeployServerBuilder::new(opts).start().await.expect("starting deploy");
            assert_eq!(server.admin_socket(), Some(admin_sock.clone()));
            assert_eq!(server.unix_sockets().len(), 2, "the admin socket is not an app socket");
            let meta = fs::symlink_metadata(&admin_sock).unwrap();
            assert!(meta.file_type().is_socket() && meta.permissions().mode() & 0o777 == 0o600);
            assert_eq!(unix_get(&admin_sock, "/anything", &[]).await.0, 404);

            // tailscaled absent: degraded; the failed WhoIs is recorded.
            assert_eq!(unix_get(&alpha_sock, "/", &alice).await.0, 503);
            let (status, report) = health(&admin_sock).await;
            assert_eq!(status, 503, "{report}");
            assert_eq!((report["ready"].clone(), report["apps"][0]["socket"]["state"].clone()), (true.into(), "ok".into()));
            assert!(report["tailscale"]["problems"][0].as_str().unwrap().contains("unreachable"), "{report}");
            assert!(report["tailscale"]["last_whois_error"]["error"].is_string(), "{report}");

            // Up but not Running; Running without the mapping; healthy.
            let state = Arc::new(Mutex::new(("Stopped".to_owned(), "{}".to_owned())));
            let mock = mock_local_api(ts_sock.clone(), state.clone()).await;
            let (status, report) = health(&admin_sock).await;
            assert_eq!((status, report["tailscale"]["backend_state"].clone()), (503, "Stopped".into()), "{report}");
            state.lock().unwrap().0 = "Running".to_owned();
            let (status, report) = health(&admin_sock).await;
            assert_eq!(status, 503, "{report}");
            assert_eq!(report["tailscale"]["published"]["alpha"], false, "{report}");
            let handler = |app: &str| {
                format!(r#""{app}.t.ts.net:443":{{"Handlers":{{"/":{{"Proxy":"unix:{}"}}}}}}"#, sockets.join(format!("{app}.sock")).display())
            };
            state.lock().unwrap().1 = format!(r#"{{"Web":{{{},{}}}}}"#, handler("alpha"), handler("beta"));
            let (status, report) = health(&admin_sock).await;
            assert_eq!(status, 200, "{report}");
            assert_eq!(report["tailscale"]["published"], serde_json::json!({ "alpha": true, "beta": true }));

            // One app only; unknown apps are 404.
            let (status, body) = unix_get(&admin_sock, "/__offscript/health?app=beta", &[]).await;
            let report: serde_json::Value = serde_json::from_str(&body).unwrap();
            assert_eq!(status, 200, "{report}");
            assert_eq!(report["apps"].as_array().unwrap().len(), 1);
            assert_eq!(report["apps"][0]["name"], "beta");
            assert_eq!(report["tailscale"]["published"], serde_json::json!({ "beta": true }));
            assert_eq!(unix_get(&admin_sock, "/__offscript/health?app=nope", &[]).await.0, 404);

            // The health path on an app socket is the tenant's own path.
            assert_eq!(
                unix_get(&alpha_sock, "/__offscript/health", &alice).await,
                (200, "alpha /__offscript/health login=alice@example.com".into())
            );

            // An unlinked socket stays unlinked until a check runs: nothing
            // watches in the background. The check rebinds it.
            let before = fs::symlink_metadata(&alpha_sock).unwrap().ino();
            fs::remove_file(&alpha_sock).unwrap();
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            assert!(!alpha_sock.exists(), "no background repair");
            let (status, report) = health(&admin_sock).await;
            assert_eq!(status, 200, "{report}");
            assert_eq!(report["apps"][0]["socket"]["repaired"], "socket file missing", "{report}");
            assert_ne!(fs::symlink_metadata(&alpha_sock).unwrap().ino(), before);
            assert_eq!(unix_get(&alpha_sock, "/back", &alice).await, (200, "alpha /back login=alice@example.com".into()));
            let (_, report) = health(&admin_sock).await;
            assert_eq!(report["apps"][0]["socket"]["repaired"], serde_json::Value::Null, "repaired once");

            // A dead accept task is rebound by the check.
            server.kill_accept_task("alpha");
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            let (status, report) = health(&admin_sock).await;
            assert_eq!(status, 200, "{report}");
            assert!(report["apps"][0]["socket"]["repaired"].is_string(), "{report}");
            assert_eq!(unix_get(&alpha_sock, "/alive", &alice).await.0, 200);

            // Another process's live socket renamed over ours: reported, never
            // taken over; once it is gone, the next check rebinds.
            let tmp = sockets.join("foreign.tmp");
            let foreign = std::os::unix::net::UnixListener::bind(&tmp).unwrap();
            fs::rename(&tmp, &alpha_sock).unwrap();
            let foreign_ino = fs::symlink_metadata(&alpha_sock).unwrap().ino();
            let (status, report) = health(&admin_sock).await;
            assert_eq!(status, 503, "{report}");
            assert_eq!(report["apps"][0]["socket"]["state"], "unbound", "{report}");
            assert!(report["apps"][0]["socket"]["error"].as_str().unwrap().contains("live process"), "{report}");
            assert_eq!(fs::symlink_metadata(&alpha_sock).unwrap().ino(), foreign_ino, "never taken over");
            assert_eq!(server.unix_sockets(), [sockets.join("beta.sock")]);
            drop(foreign);
            fs::remove_file(&alpha_sock).unwrap();
            let (status, report) = health(&admin_sock).await;
            assert_eq!(status, 200, "{report}");
            assert_eq!(report["apps"][0]["socket"]["repaired"], "earlier bind failed", "{report}");
            assert_eq!(unix_get(&alpha_sock, "/again", &alice).await.0, 200);

            server.shutdown().await.unwrap();
            assert!(!alpha_sock.exists() && !admin_sock.exists());
            mock.abort();
        });
        let _ = fs::remove_dir_all(&sockets);
        let _ = fs::remove_dir_all(&ts_dir);
    }

    #[test]
    fn deploy_unix_binds_sockets_before_loading_and_holds_early_requests() {
        let dir = scratch("unix_bind_first");
        let alpha = package_echo(&dir, "alpha");
        let sockets = unix_test_dir();
        let (alpha_sock, admin_sock) = (sockets.join("alpha.sock"), sockets.join("_admin.sock"));
        runtime().block_on(async {
            let opts = DeployOptions {
                unix_dir: Some(sockets.clone()),
                admin: true,
                ..deploy_opts(vec![alpha], &dir.join("state"))
            };
            let (release, pause) = tokio::sync::oneshot::channel();
            let starting = tokio::spawn(DeployServerBuilder::new(opts).with_startup_pause(pause).start());
            wait_for("alpha.sock before the packages load", || alpha_sock.exists()).await;
            // Bound but not loaded: the request waits instead of failing.
            let sock = alpha_sock.clone();
            let early = tokio::spawn(async move { unix_get(&sock, "/early", &[]).await });
            let (status, report) = health(&admin_sock).await;
            assert_eq!((status, report["ready"].clone()), (503, false.into()), "{report}");
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            assert!(!early.is_finished(), "held at the ready gate");
            release.send(()).unwrap();
            let server = starting.await.unwrap().expect("starting deploy");
            assert_eq!(early.await.unwrap(), (200, "alpha /early login=-".into()));
            assert_eq!(health(&admin_sock).await.0, 200);
            server.shutdown().await.unwrap();
        });
        let _ = fs::remove_dir_all(&sockets);
    }

    #[test]
    fn deploy_shutdown_stops_accepting_and_finishes_in_flight_requests() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let dir = scratch("unix_drain");
        let alpha = package_echo(&dir, "alpha");
        let sockets = unix_test_dir();
        let alpha_sock = sockets.join("alpha.sock");
        runtime().block_on(async {
            let opts = DeployOptions {
                unix_dir: Some(sockets.clone()),
                shutdown_grace: std::time::Duration::from_millis(1500),
                ..deploy_opts(vec![alpha], &dir.join("state"))
            };
            let server = DeployServerBuilder::new(opts).start().await.expect("starting deploy");
            assert_eq!(unix_get(&alpha_sock, "/warm", &[]).await.0, 200);
            // In flight: head and half the body sent.
            let body = br#"{"title":"in flight"}"#;
            let mut busy = tokio::net::UnixStream::connect(&alpha_sock).await.unwrap();
            let head = format!("POST /notes HTTP/1.1\r\nHost: alpha\r\nContent-Length: {}\r\n\r\n", body.len());
            busy.write_all(head.as_bytes()).await.unwrap();
            busy.write_all(&body[..5]).await.unwrap();
            // Idle keep-alive: closed at once by the drain.
            let mut idle = tokio::net::UnixStream::connect(&alpha_sock).await.unwrap();
            idle.write_all(b"GET /idle HTTP/1.1\r\nHost: alpha\r\n\r\n").await.unwrap();
            let mut buf = [0u8; 4096];
            assert!(idle.read(&mut buf).await.unwrap() > 0);
            // A stalled request (head never finished) is cut at the grace.
            let mut stalled = tokio::net::UnixStream::connect(&alpha_sock).await.unwrap();
            stalled.write_all(b"GET /stall HTTP/1.1\r\nHost: al").await.unwrap();
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;

            let t = std::time::Instant::now();
            let stopping = tokio::spawn(server.shutdown());
            wait_for("the socket file to go", || !alpha_sock.exists()).await;
            assert!(tokio::net::UnixStream::connect(&alpha_sock).await.is_err(), "no new connections");
            let mut rest = Vec::new();
            assert_eq!(idle.read_to_end(&mut rest).await.unwrap(), 0, "idle connection closed by the drain");
            busy.write_all(&body[5..]).await.unwrap();
            let mut reply = Vec::new();
            busy.read_to_end(&mut reply).await.unwrap();
            let reply = String::from_utf8_lossy(&reply);
            assert!(reply.starts_with("HTTP/1.1 200"), "in-flight request finished: {reply}");
            assert!(reply.ends_with("alpha /notes login=-"), "{reply}");
            stopping.await.unwrap().unwrap();
            let took = t.elapsed();
            assert!(took >= std::time::Duration::from_millis(1400), "waited for the stalled request: {took:?}");
            assert!(took < std::time::Duration::from_secs(5), "bounded by the grace: {took:?}");
            let closed = tokio::time::timeout(std::time::Duration::from_secs(2), stalled.read(&mut buf)).await;
            assert_eq!(closed.expect("closed when the grace ran out").unwrap_or(0), 0);
        });
        let _ = fs::remove_dir_all(&sockets);
    }

    #[test]
    fn deploy_cli_parses_access_rules_and_rejects_unenforceable_flags() {
        let parse = |args: &[&str]| parse_deploy_args(args.iter().map(|s| s.to_string()));
        let err = |args: &[&str]| match parse(args) {
            Ok(_) => panic!("{args:?} was accepted"),
            Err(e) => format!("{e:#}"),
        };
        let cli = parse(&[
            "a.offspkg",
            "--unix-dir",
            "/run/offscript/apps",
            "--allow-login",
            "me@example.com",
            "--allow-login",
            "vault:me@example.com",
            "--allow-tag",
            "tag:personal",
            "--allow-tag",
            "vault:tag:personal",
            "--trusted-peer-uid",
            "0",
            "--print-tailscale",
            "example.ts.net",
            "--host-tag",
            "tag:srv",
        ])
        .unwrap();
        let some = |s: &str| Some(s.to_owned());
        assert_eq!(
            cli.opts.allow_logins,
            [(None, "me@example.com".to_owned()), (some("vault"), "me@example.com".to_owned())]
        );
        assert_eq!(cli.opts.allow_tags, [(None, "tag:personal".to_owned()), (some("vault"), "tag:personal".to_owned())]);
        assert_eq!(cli.opts.trusted_peer_uids, [0]);
        assert_eq!((cli.print_tailscale.as_deref(), cli.host_tag.as_str()), (Some("example.ts.net"), "tag:srv"));
        // Rules without --tailscaled-socket use tailscaled's default socket.
        assert_eq!(
            cli.opts.whois_socket(),
            Some(PathBuf::from(crate::unikernel_tailscale::DEFAULT_TAILSCALED_SOCKET))
        );
        assert!(err(&["a.offspkg", "--vcpu-threads", "0"]).contains("--vcpu-threads"));
        let plain = parse(&["a.offspkg", "--unix-dir", "/d", "--vcpu-threads", "2"]).unwrap();
        assert_eq!(plain.opts.vcpu_threads, 2);
        #[cfg(feature = "unikernel-local-wal")]
        {
            let local = parse(&["a.offspkg", "--local-wal"]).unwrap();
            assert!((1..=12).contains(&local.opts.vcpu_threads));
            let explicit = parse(&["a.offspkg", "--vcpu-threads", "20", "--local-wal"]).unwrap();
            assert_eq!(explicit.opts.vcpu_threads, 20);
        }
        assert_eq!(plain.opts.whois_socket(), None);
        assert_eq!(plain.host_tag, "tag:offscript-host");
        let explicit = parse(&["a.offspkg", "--unix-dir", "/d", "--tailscaled-socket", "/ts.sock"]).unwrap();
        assert_eq!(explicit.opts.whois_socket(), Some(PathBuf::from("/ts.sock")));

        // Malformed rules are errors, not guesses.
        for bad in ["vault:personal", "personal", "vault:tag:per:sonal", "vault::tag:x", "Vault:tag:x", "tag:", "tag:-x"] {
            let e = err(&["a.offspkg", "--unix-dir", "/d", "--allow-tag", bad]);
            assert!(e.contains("--allow-tag"), "{bad}: {e}");
        }
        for bad in ["tag:personal", "vault:", ":me@example.com", "vault:me@example.com:443", "vault:a:me@example.com", "me", "@example.com", "bad app:me@example.com"] {
            let e = err(&["a.offspkg", "--unix-dir", "/d", "--allow-login", bad]);
            assert!(e.contains("--allow-login"), "{bad}: {e}");
        }

        // Access rules are only enforced on the sockets.
        for (flag, value) in [
            ("--allow-login", "me@example.com"),
            ("--allow-tag", "tag:personal"),
            ("--tailscaled-socket", "/ts.sock"),
            ("--trusted-peer-uid", "0"),
        ] {
            let e = err(&["a.offspkg", flag, value]);
            assert!(e.contains(flag) && e.contains("--unix-dir"), "{e}");
        }
        assert!(err(&["a.offspkg", "--unix-dir", "/d", "--listen", "127.0.0.1:9"]).contains("--listen"));
        // --admin moves to `<unix-dir>/_admin.sock`.
        assert!(parse(&["a.offspkg", "--unix-dir", "/d", "--admin"]).unwrap().opts.admin);
        assert!(err(&["a.offspkg", "--check-tailscale"]).contains("--unix-dir"));
        let checked = parse(&["a.offspkg", "--unix-dir", "/d", "--check-tailscale", "--shutdown-grace-ms", "2500"]).unwrap();
        assert!(checked.opts.check_tailscale);
        assert_eq!(checked.opts.shutdown_grace, std::time::Duration::from_millis(2500));
        assert!(err(&["a.offspkg", "--print-tailscale", "example.ts.net"]).contains("--unix-dir"));
        assert!(err(&["a.offspkg", "--host-tag", "tag:x"]).contains("--print-tailscale"));
        assert!(err(&["a.offspkg", "--unix-dir", "/d", "--print-tailscale", "t", "--host-tag", "srv"]).contains("--host-tag"));
        assert!(err(&["a.offspkg", "--unix-dir", "/d", "--trusted-peer-uid", "root"]).contains("numeric uid"));

        // The library API refuses the same combinations before touching KVM.
        let e = runtime()
            .block_on(
                DeployServerBuilder::new(DeployOptions {
                    packages: vec!["a.offspkg".into()],
                    allow_logins: vec![(None, "me@example.com".into())],
                    ..Default::default()
                })
                .start(),
            )
            .err()
            .expect("rules without --unix-dir");
        assert!(format!("{e:#}").contains("--allow-login"), "{e:#}");
    }

    #[test]
    fn container_and_egress_rules_unit() {
        let dir = scratch("unit");
        let p = dir.join("x.offspkg");
        let sections = vec![
            OutSection::raw(SectionKind::Manifest, b"{}".to_vec()),
            OutSection::zstd(SectionKind::UnitCwasm, &[7u8; 10000]).unwrap(),
        ];
        write_container(&p, &sections).unwrap();
        let f = PackageFile::open(&p).unwrap();
        f.verify_package_digest().unwrap();
        assert_eq!(f.read_section(SectionKind::UnitCwasm).unwrap().unwrap(), vec![7u8; 10000]);
        assert!(f.manifest().is_err(), "an empty manifest is rejected");

        let rules = EgressRules::parse(&["10.0.0.0/8".into(), "192.168.1.5:5432".into(), "*.Example.com".into(), "db.internal:5432".into()], false).unwrap();
        use std::net::IpAddr;
        assert!(rules.allows_ip("8.8.8.8".parse::<IpAddr>().unwrap()));
        assert!(rules.allows_ip("10.1.2.3".parse::<IpAddr>().unwrap()));
        assert!(!rules.allows_ip("127.0.0.1".parse::<IpAddr>().unwrap()));
        assert!(!rules.allows_ip("169.254.169.254".parse::<IpAddr>().unwrap()));
        assert!(rules.allows_endpoint("192.168.1.5".parse().unwrap(), 5432));
        assert!(!rules.allows_endpoint("192.168.1.5".parse().unwrap(), 22));
        assert!(rules.allows_name("api.example.com") && !rules.allows_name("example.com.evil.net"));
        assert!(rules.allows_name_port("db.internal", 5432) && !rules.allows_name_port("db.internal", 80));
        let deny = EgressRules::parse(&[], true).unwrap();
        assert!(!deny.allows_ip("8.8.8.8".parse::<IpAddr>().unwrap()));
        assert!(EgressRules::parse(&["not a host".into()], false).is_err());
        assert!(validate_app_name("vault").is_ok() && validate_app_name("Vault").is_err() && validate_app_name("-x").is_err());
    }
}
