//! Host-side dynamic compiler backend trait (`0x0500..=0x05ff`).
//!
//! Kept in `offscript-unikernel-vmm` as a zero-compiler-dependency trait so the
//! root `offscript` crate can implement it (`src/unikernel_dynamic.rs`) without
//! introducing a Cargo dependency cycle.

use offscript_unikernel_abi::{HostCallRequest, HostCallResponse};

/// Host-side compiler backend for Ring-0 dynamic code execution (`eval`,
/// `new Function`, dynamic ES modules `import()`, `--lazy`, and Tier-0 ->
/// Native Cranelift JIT tier-up).
pub trait DynamicCompilerBackend: Send {
    /// Handle a synchronous `HOST_OP_DYNAMIC_*` (`0x0500..=0x05ff`) call.
    ///
    /// Responses whose payload exceeds `SLOT2_HOST_RESP_LEN` (`1 MiB`) are
    /// automatically chunked by [`crate::host_capabilities::HostCapabilityState`]
    /// and served via `HOST_OP_DYNAMIC_READ_CHUNK`.
    fn handle_dynamic_call(
        &mut self,
        req: &HostCallRequest,
        req_bytes: &[u8],
    ) -> (HostCallResponse, Vec<u8>);

    /// Scrub all per-VM dynamic state (mirrored canonical names, loaded module
    /// sets, `import.meta.url` maps, per-VM dynamic lazy namespaces) so
    /// `WarmVm::reset_to_template` and cross-tenant hot-swaps have zero
    /// cross-tenant leakage. Content-addressed immutable `.cwasm` caches may
    /// remain warm.
    fn reset_vm_state(&mut self);
}

// ---------------------------------------------------------------------------
// Self-hosted Slot 0 `compiler.cwasm` (docs/unikernel-self-hosted-compiler.md)
// ---------------------------------------------------------------------------

use crate::{UnikernelImage, alloc_slot0, finish_slot0, snapshot};
use anyhow::{Context, Result, bail, ensure};
use offscript_unikernel_abi::{HUGE_PAGE_SIZE, PAGE_SIZE, SLOT0_GPA, SLOT0_MAX_LEN};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

/// Magic of the guest's `.rodata` record of the compiler's Slot 0 location
/// (`offscript_unikernel_host::dynamic::OFFSCRIPT_SELF_HOSTED_COMPILER`),
/// which [`UnikernelImage::with_self_hosted_compiler`] patches: the VMM does
/// not populate `ControlPage::compiler_cwasm_{gpa,len}` (the guest prefers
/// them when it does).
pub const COMPILER_RECORD_MAGIC: [u8; 16] = *b"FSBM4\x00COMPILER\x01\x00";
const COMPILER_RECORD_ALIGN: usize = 64;
/// Magic of the runtime seed packed on the page after `compiler.cwasm`.
pub const RUNTIME_SEED_MAGIC: [u8; 8] = *b"FSRSEED1";
/// Magic of the lazy-descriptor trailer of a Slot 1 unit.
pub const LAZY_TRAILER_MAGIC: [u8; 8] = *b"FSLAZYD1";

/// `crates/unikernel-compiler-wasm`'s `wasm32-wasip1` build output.
pub fn compiler_wasm_path(repo_root: &Path) -> PathBuf {
    repo_root.join("target/wasm32-wasip1/test262/offscript_unikernel_compiler_wasm.wasm")
}

/// Build `compiler.wasm` (`scripts/agent-cargo.sh`, incremental and cached
/// in `target/wasm32-wasip1/test262/`) and return its path.
pub fn build_compiler_wasm(repo_root: &Path) -> Result<PathBuf> {
    let crate_dir = repo_root.join("crates/unikernel-compiler-wasm");
    let status = std::process::Command::new(repo_root.join("scripts/agent-cargo.sh"))
        .args(["build", "--target", "wasm32-wasip1"])
        .current_dir(&crate_dir)
        .status()
        .context("running scripts/agent-cargo.sh for compiler.wasm")?;
    ensure!(status.success(), "building compiler.wasm failed ({status})");
    let path = compiler_wasm_path(repo_root);
    ensure!(path.is_file(), "missing {}", path.display());
    Ok(path)
}

/// `wasm` without its `name` custom section: in a `.cwasm` it costs about
/// 16 MiB of Slot 0 (`.name.wasm` plus longer ELF symbols) and only names
/// frames in the compiler's own trap backtraces.
fn strip_name_section(wasm: &[u8]) -> Result<Vec<u8>> {
    fn leb(bytes: &[u8], at: &mut usize) -> Result<usize> {
        let (mut value, mut shift) = (0usize, 0);
        loop {
            let byte = *bytes.get(*at).context("truncated Wasm section header")?;
            *at += 1;
            value |= usize::from(byte & 0x7f) << shift;
            if byte < 0x80 {
                return Ok(value);
            }
            shift += 7;
            ensure!(shift < 35, "malformed LEB128 in Wasm section header");
        }
    }
    ensure!(wasm.len() >= 8 && wasm[..4] == *b"\0asm", "not a Wasm module");
    let mut out = Vec::with_capacity(wasm.len());
    out.extend_from_slice(&wasm[..8]);
    let mut at = 8;
    while at < wasm.len() {
        let start = at;
        let id = wasm[at];
        at += 1;
        let len = leb(wasm, &mut at)?;
        let end = at.checked_add(len).filter(|&end| end <= wasm.len()).context("truncated Wasm section")?;
        let is_name = id == 0 && {
            let mut name_at = at;
            let name_len = leb(wasm, &mut name_at)?;
            wasm.get(name_at..name_at + name_len) == Some(b"name".as_slice())
        };
        if !is_name {
            out.extend_from_slice(&wasm[start..end]);
        }
        at = end;
    }
    Ok(out)
}

/// Precompile `compiler.wasm` (less its `name` section) with the guest
/// `Engine`'s exact `Tunables` ([`crate::precompile_for_unikernel`]) for
/// Slot 0. Cranelift spends tens of seconds on its ~26 MB of code, so the
/// result is cached in `cache_dir` by the SHA-256 of the input and the GC heap
/// size; the directory keeps only the latest entry (each is ~100 MiB).
pub fn precompile_compiler_cwasm(
    compiler_wasm: &[u8],
    gc_heap_initial_bytes: u64,
    cache_dir: Option<&Path>,
) -> Result<Vec<u8>> {
    let mut key = Sha256::new();
    key.update(b"offscript compiler.cwasm v3 (no name section, no fixed linear mem)\0");
    key.update(compiler_wasm);
    key.update(gc_heap_initial_bytes.to_le_bytes());
    let name = format!("compiler-{:x}.cwasm", key.finalize());
    if let Some(dir) = cache_dir
        && let Ok(cached) = std::fs::read(dir.join(&name))
    {
        return Ok(cached);
    }
    let cwasm = crate::precompile_aux_for_unikernel(&strip_name_section(compiler_wasm)?, gc_heap_initial_bytes)?;
    if let Some(dir) = cache_dir {
        std::fs::create_dir_all(dir)?;
        let partial = dir.join(format!("{name}.{}", std::process::id()));
        std::fs::write(&partial, &cwasm)?;
        std::fs::rename(&partial, dir.join(&name))?;
        for entry in std::fs::read_dir(dir)?.flatten() {
            let file = entry.file_name();
            let file = file.to_string_lossy();
            if file.starts_with("compiler-") && *file != *name {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
    Ok(cwasm)
}

/// The runtime seed the guest hands to `compiler_seed_runtime`: the host's
/// stored script runtime (`runtime-v*-script-*.manifest` and `.wasm`), so the
/// compiler links units against exactly the runtime the guest runs and never
/// rebuilds it (about 190 MiB and 1.5 s inside the guest otherwise).
pub fn pack_runtime_seed(manifest: &[u8], wasm: &[u8]) -> Result<Vec<u8>> {
    let manifest_len = u32::try_from(manifest.len()).context("runtime manifest too large")?;
    let wasm_len = u32::try_from(wasm.len()).context("runtime Wasm too large")?;
    let mut seed = Vec::with_capacity(16 + manifest.len() + wasm.len());
    seed.extend_from_slice(&RUNTIME_SEED_MAGIC);
    seed.extend_from_slice(&manifest_len.to_le_bytes());
    seed.extend_from_slice(&wasm_len.to_le_bytes());
    seed.extend_from_slice(manifest);
    seed.extend_from_slice(wasm);
    Ok(seed)
}

/// A Slot 1 unit `.cwasm` carrying its lazy program's descriptors
/// (`offscript::unikernel_dynamic::encode_lazy_descriptors`) for the guest's
/// self-hosted compiler: `cwasm, descriptors, len: u64, magic`. Wasmtime
/// reads the ELF by its headers and ignores the trailing bytes.
pub fn append_lazy_descriptors(unit_cwasm: &[u8], descriptors: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(unit_cwasm.len() + descriptors.len() + 16);
    out.extend_from_slice(unit_cwasm);
    out.extend_from_slice(descriptors);
    out.extend_from_slice(&(descriptors.len() as u64).to_le_bytes());
    out.extend_from_slice(&LAZY_TRAILER_MAGIC);
    out
}

/// Pack `compiler.cwasm` together with [`pack_runtime_seed`] into a single
/// Slot 0 blob for bare-metal [`crate::bare_image::BareMetalPack::with_compiler_cwasm`]:
/// `[compiler.cwasm][runtime_seed][seed_len: u64][RUNTIME_SEED_MAGIC]`.
/// Wasmtime's `Module::deserialize_raw` reads the `.cwasm` ELF by its headers
/// and ignores the trailing seed bytes.
pub fn pack_compiler_with_seed(compiler_cwasm: &[u8], runtime_seed: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(compiler_cwasm.len() + runtime_seed.len() + 16);
    out.extend_from_slice(compiler_cwasm);
    out.extend_from_slice(runtime_seed);
    out.extend_from_slice(&(runtime_seed.len() as u64).to_le_bytes());
    out.extend_from_slice(&RUNTIME_SEED_MAGIC);
    out
}

impl UnikernelImage {
    /// Append `compiler.cwasm` (and the optional [`pack_runtime_seed`]) to
    /// Slot 0, 2 MiB-aligned after its current contents, and record its
    /// location in the guest's `.rodata` compiler record. The guest then
    /// serves every dynamic compile itself, even with `host_cap_flags == 0`.
    /// Slot 0 stays read-only and shared: a VM that never compiles touches
    /// none of these pages.
    pub fn with_self_hosted_compiler(
        mut self,
        compiler_cwasm: &[u8],
        runtime_seed: Option<&[u8]>,
    ) -> Result<Self> {
        ensure!(!compiler_cwasm.is_empty(), "empty compiler.cwasm");
        let old = self.slot0.as_slice();
        let mut records = (0..old.len().saturating_sub(COMPILER_RECORD_MAGIC.len()))
            .step_by(COMPILER_RECORD_ALIGN)
            .filter(|&at| old[at..at + COMPILER_RECORD_MAGIC.len()] == COMPILER_RECORD_MAGIC);
        let record = records
            .next()
            .context("the unikernel ELF has no self-hosted compiler record")?;
        if records.next().is_some() {
            bail!("the unikernel ELF has several self-hosted compiler records");
        }
        let compiler_offset = old.len();
        let seed_offset = (compiler_offset + compiler_cwasm.len()).next_multiple_of(PAGE_SIZE as usize);
        let end = seed_offset + runtime_seed.map_or(0, <[u8]>::len);
        let len = end.next_multiple_of(HUGE_PAGE_SIZE as usize);
        ensure!(len as u64 <= SLOT0_MAX_LEN, "Slot 0 with compiler.cwasm ({len} B) exceeds SLOT0_MAX_LEN");

        let mut slot0 = alloc_slot0(len, self.slot0_hugepage_mode)?;
        let bytes = slot0.as_mut_slice();
        bytes[..old.len()].copy_from_slice(old);
        bytes[compiler_offset..compiler_offset + compiler_cwasm.len()].copy_from_slice(compiler_cwasm);
        if let Some(seed) = runtime_seed {
            bytes[seed_offset..seed_offset + seed.len()].copy_from_slice(seed);
        }
        let gpa = SLOT0_GPA + compiler_offset as u64;
        bytes[record + 16..record + 24].copy_from_slice(&gpa.to_le_bytes());
        bytes[record + 24..record + 32].copy_from_slice(&(compiler_cwasm.len() as u64).to_le_bytes());
        finish_slot0(&slot0, self.slot0_hugepage_mode);
        self.slot0_sha256 = snapshot::sha256_bytes(slot0.as_slice());
        self.slot0 = slot0;
        self.compiler_cwasm = Some((gpa, compiler_cwasm.len() as u64));
        Ok(self)
    }
}
