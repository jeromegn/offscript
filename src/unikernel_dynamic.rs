//! Host-side dynamic compiler backend (`DynamicCompilerBackend`) for the
//! Ring-0 Wasmtime 50 AoT KVM Unikernel (`0x0500..=0x05ff`).
//!
//! All JS parsing (`oxc`), Wasm GC lowering (`tarnik_ast`), Tier-0 bytecode
//! emission, and Cranelift `.cwasm` precompilation execute here on the host
//! while the Ring-0 guest stays `< 2.0 MiB` (`ET_EXEC`, 0 relocations) and
//! maps returned `.cwasm` buffers `W^X` `RX` into `PML4[1..256]`.

use crate::units::{CompiledLazyUnit, DynamicError, DynamicKind, DynamicRequest, Variant};
use anyhow::{Context, Result, bail, ensure};
#[cfg(not(target_arch = "wasm32"))]
use offscript_unikernel_abi::{
    HOST_OP_DYNAMIC_COMPILE, HOST_OP_DYNAMIC_RELEASE, HOST_OP_DYNAMIC_SCRIPT_SOURCE,
    HostCallRequest, HostCallResponse,
};
#[cfg(not(target_arch = "wasm32"))]
use offscript_unikernel_vmm::dynamic_host::DynamicCompilerBackend;
#[cfg(target_arch = "wasm32")]
pub use wire::{HostCallRequest, HostCallResponse};
#[cfg(target_arch = "wasm32")]
use wire::{HOST_OP_DYNAMIC_COMPILE, HOST_OP_DYNAMIC_RELEASE, HOST_OP_DYNAMIC_SCRIPT_SOURCE};

/// The `offscript-unikernel-abi` request subset the self-hosted `wasm32`
/// compiler (crates/unikernel-compiler-wasm) receives from the Ring-0 guest
/// in place of an `HC_HOST_CALL`; the ABI crate itself is a KVM-host dependency.
#[cfg(target_arch = "wasm32")]
mod wire {
    pub const HOST_OP_DYNAMIC_COMPILE: u32 = 0x0500;
    pub const HOST_OP_DYNAMIC_RELEASE: u32 = 0x0502;
    pub const HOST_OP_DYNAMIC_SCRIPT_SOURCE: u32 = 0x0503;

    #[derive(Clone, Copy, Debug, Default)]
    pub struct HostCallRequest {
        pub op: u32,
        pub flags: u32,
        pub arg0: u64,
        pub arg1: u64,
        pub arg2: u64,
    }

    #[derive(Clone, Copy, Debug, Default)]
    pub struct HostCallResponse {
        pub status: i32,
    }
}
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

const SYNTAX_ERROR: u32 = 1;
const UNSUPPORTED: u32 = 2;

const REQ_SUB_COMPILE_DYNAMIC: u32 = 0;
const REQ_SUB_EMIT_TIER0: u32 = 1;
const REQ_SUB_COMPILE_LAZY: u32 = 2;
const REQ_SUB_SUBMIT_TIER2: u32 = 3;
const REQ_SUB_POLL_TIER2: u32 = 4;

const ACTION_ERROR: u8 = 0;
const ACTION_RESYNC_NAMES: u8 = 1;
const ACTION_NEED_ARENA: u8 = 2;
const ACTION_LITERAL: u8 = 3;
const ACTION_EMIT_TIER0: u8 = 4;
const ACTION_COMPILED_UNIT: u8 = 5;
const ACTION_TIER2_SKIP: u8 = 6;
const ACTION_TIER2_PENDING: u8 = 7;
const ACTION_TIER2_READY: u8 = 8;
const ACTION_TIER2_POLL_RESULT: u8 = 9;

const LIT_NUMBER: u8 = 0;
const LIT_BOOL: u8 = 1;
const LIT_NULL: u8 = 2;
const LIT_STRING: u8 = 3;
const LIT_REGEXP: u8 = 4;
const LIT_MODULE_FAILED: u8 = 5;

const UNIT_FLAG_HAS_SCRIPT_RECORD: u32 = 1 << 0;
const UNIT_FLAG_HAS_TIER0_DIR: u32 = 1 << 1;
const UNIT_FLAG_RELEASABLE: u32 = 1 << 2;
const UNIT_FLAG_CACHEABLE: u32 = 1 << 3;

const MAX_CWASM_CACHE_ENTRIES: usize = 256;
#[cfg(not(target_arch = "wasm32"))]
const MAX_CWASM_CACHE_BYTES: usize = 16 << 20;
/// Inside the guest the cache is Slot 3 memory; its own `SourceKey` cache
/// already links repeated sources without compiling.
#[cfg(target_arch = "wasm32")]
const MAX_CWASM_CACHE_BYTES: usize = 2 << 20;

/// Precompile profiles are the guest's initial GC heap size in bytes, plus
/// these A/B flags of its `Engine` (`FLAG_LEGACY_GC_LAYOUT`, `FLAG_NO_INLINING`,
/// `FLAG_LEGACY_LINEAR_MEMORY`).
pub const PROFILE_LEGACY_GC_LAYOUT: u64 = 1 << 63;
pub const PROFILE_NO_INLINING: u64 = 1 << 62;
pub const PROFILE_LEGACY_LINEAR_MEMORY: u64 = 1 << 61;
const PROFILE_FLAGS: u64 =
    PROFILE_LEGACY_GC_LAYOUT | PROFILE_NO_INLINING | PROFILE_LEGACY_LINEAR_MEMORY;

// ---------------------------------------------------------------------------
// Cached `x86_64-unknown-none` Precompiler Engine & Bounded `.cwasm` Cache
// ---------------------------------------------------------------------------

fn unikernel_precompile_engine(profile: u64) -> Result<wasmtime::Engine> {
    static ENGINES: OnceLock<Mutex<HashMap<u64, wasmtime::Engine>>> = OnceLock::new();
    let map = ENGINES.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(engine) = map.lock().unwrap_or_else(|e| e.into_inner()).get(&profile) {
        return Ok(engine.clone());
    }
    let gc_heap_initial_bytes = profile & !PROFILE_FLAGS;
    let mut config = wasmtime::Config::new();
    config
        .target("x86_64-unknown-none")
        .map_err(|e| anyhow::anyhow!("{e:#}"))?;
    // The self-hosted compiler has one thread; the output does not depend on it.
    #[cfg(target_arch = "wasm32")]
    config.parallel_compilation(false);
    config
        .wasm_threads(false)
        .wasm_gc(true)
        .wasm_function_references(true)
        .wasm_exceptions(true)
        .collector(wasmtime::Collector::Generational)
        .gc_heap_initial_size(gc_heap_initial_bytes)
        .offscript_host_entries_for_exports_only(true)
        .gc_heap_reservation(4 << 30)
        .gc_heap_guard_size(2 << 30)
        .gc_heap_reservation_for_growth(2 << 20)
        // Must match the guest `Engine` (`Tunables` are checked on load).
        .unikernel_fixed_gc_heap(profile & PROFILE_LEGACY_GC_LAYOUT == 0)
        .unikernel_fixed_linear_memory(profile & PROFILE_LEGACY_LINEAR_MEMORY == 0)
        .compiler_inlining(if profile & PROFILE_NO_INLINING == 0 {
            wasmtime::Inlining::Yes
        } else {
            wasmtime::Inlining::No
        })
        .memory_init_cow(false)
        .memory_reservation(4 << 30)
        .memory_guard_size(2 << 30)
        .memory_reservation_for_growth(2 << 20)
        .signals_based_traps(true);

    unsafe {
        config.cranelift_flag_set("enable_heap_access_spectre_mitigation", "false");
        config.cranelift_flag_set("enable_table_access_spectre_mitigation", "false");
        for flag in [
            "has_sse3",
            "has_ssse3",
            "has_sse41",
            "has_sse42",
            "has_popcnt",
            "has_cmpxchg16b",
            "has_avx",
            "has_avx2",
            "has_fma",
            "has_bmi1",
            "has_bmi2",
            "has_lzcnt",
        ] {
            config.cranelift_flag_enable(flag);
        }
    }

    let engine = wasmtime::Engine::new(&config).map_err(|e| anyhow::anyhow!("{e:#}"))?;
    let mut guard = map.lock().unwrap_or_else(|e| e.into_inner());
    if guard.len() < 8 {
        guard.insert(profile, engine.clone());
    }
    Ok(engine)
}

#[derive(Default)]
struct BoundedCwasmCache {
    map: HashMap<(u64, [u8; 32]), Arc<[u8]>>,
    order: VecDeque<(u64, [u8; 32])>,
    bytes: usize,
}

impl BoundedCwasmCache {
    fn get(&self, key: &(u64, [u8; 32])) -> Option<Arc<[u8]>> {
        self.map.get(key).cloned()
    }

    fn insert(&mut self, key: (u64, [u8; 32]), val: Arc<[u8]>) {
        if self.map.contains_key(&key) || val.len() > MAX_CWASM_CACHE_BYTES / 2 {
            return;
        }
        while (self.map.len() >= MAX_CWASM_CACHE_ENTRIES
            || self.bytes.saturating_add(val.len()) > MAX_CWASM_CACHE_BYTES)
            && let Some(old_key) = self.order.pop_front()
        {
            if let Some(old) = self.map.remove(&old_key) {
                self.bytes = self.bytes.saturating_sub(old.len());
            }
        }
        self.bytes += val.len();
        self.map.insert(key, val);
        self.order.push_back(key);
    }
}

fn shared_cwasm_cache() -> &'static Mutex<BoundedCwasmCache> {
    static CACHE: OnceLock<Mutex<BoundedCwasmCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(BoundedCwasmCache::default()))
}

/// Link units against the KVM host's build of the Script runtime the guest
/// runs (its stored `.manifest` and `.wasm`), which the self-hosted compiler
/// then never rebuilds itself. Returns that runtime's options (from its
/// manifest) for [`OffscriptDynamicBackend::set_options`].
#[cfg(target_arch = "wasm32")]
pub fn seed_script_runtime(manifest: &[u8], wasm: Vec<u8>) -> Result<crate::JavascriptOptions> {
    // The seed is whichever runtime Slot 0 runs (default, `--node-compat`,
    // `host_fetch`, ...): units must link against its options' layout.
    crate::units::seed_runtime(Variant::Script, manifest, wasm)
}

/// The lazy descriptors of a program compiled with `compile_program_lazy`, for
/// [`OffscriptDynamicBackend::set_main_lazy_descriptors`]: its scripts'
/// identities and text (`count: u32`, then `hash: u64, units: u32, len: u32,
/// utf8` each), which a compiler that did not compile the program lacks,
/// followed by `lazy::encode`.
pub fn encode_lazy_descriptors(program: &crate::lazy::Program) -> Vec<u8> {
    let descriptors = crate::lazy::encode(program);
    let text: usize = program.scripts.iter().map(|s| 16 + s.text.len()).sum();
    let mut out = Vec::with_capacity(4 + text + descriptors.len());
    out.extend_from_slice(&(program.scripts.len() as u32).to_le_bytes());
    for script in &program.scripts {
        out.extend_from_slice(&script.identity.0.to_le_bytes());
        out.extend_from_slice(&script.identity.1.to_le_bytes());
        out.extend_from_slice(&(script.text.len() as u32).to_le_bytes());
        out.extend_from_slice(script.text.as_bytes());
    }
    out.extend_from_slice(&descriptors);
    out
}

pub(crate) fn precompile_dynamic_cwasm(
    wasm: &[u8],
    options: crate::JavascriptOptions,
    gc_heap_initial_bytes: u64,
    telemetry: &DynamicTelemetry,
) -> Result<Arc<[u8]>> {
    // Units of different runtimes already differ in their bytes; the option
    // bits keep the key explicit for runtimes whose unit Wasm could coincide.
    let digest: [u8; 32] = Sha256::new()
        .chain_update(crate::units::option_bits(options).to_le_bytes())
        .chain_update(wasm)
        .finalize()
        .into();
    let key = (gc_heap_initial_bytes, digest);
    if let Some(hit) = shared_cwasm_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&key)
    {
        telemetry.cwasm_cache_hits.fetch_add(1, Ordering::Relaxed);
        return Ok(hit);
    }
    let engine = unikernel_precompile_engine(gc_heap_initial_bytes)?;
    let cwasm: Arc<[u8]> = engine
        .precompile_module(wasm)
        .map_err(|e| anyhow::anyhow!("{e:#}"))?
        .into();
    telemetry.cwasm_compiles.fetch_add(1, Ordering::Relaxed);
    telemetry
        .cwasm_bytes_total
        .fetch_add(cwasm.len() as u64, Ordering::Relaxed);
    shared_cwasm_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(key, cwasm.clone());
    Ok(cwasm)
}

type BaselineNames = Arc<HashMap<Vec<u8>, u32>>;

/// Cached baseline runtime static names (`UTF-16 bytes -> linear memory offset`)
/// of the Script runtime built with `options`, for O(1) canonical name lookup
/// during `EmitTier0`. One immutable map per runtime configuration (a process
/// serves a handful: default, `--node-compat`, `host_fetch`), bounded below.
fn baseline_script_names(options: crate::JavascriptOptions) -> Result<BaselineNames> {
    static NAMES: OnceLock<Mutex<Vec<(u64, BaselineNames)>>> = OnceLock::new();
    let bits = crate::units::option_bits(options);
    let cache = NAMES.get_or_init(|| Mutex::new(Vec::new()));
    if let Some((_, map)) = cache.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|(b, _)| *b == bits) {
        return Ok(map.clone());
    }
    let built = crate::units::on_compiler_thread(|| -> Result<HashMap<Vec<u8>, u32>> {
        let rt = crate::units::runtime_metadata(Variant::Script, options)?;
        let hex_str = rt.manifest.name_bytes.as_bytes();
        ensure!(hex_str.len().is_multiple_of(2), "odd manifest hex length");
        let mut raw = Vec::with_capacity(hex_str.len() / 2);
        let nibble = |b: u8| -> Result<u8> {
            match b {
                b'0'..=b'9' => Ok(b - b'0'),
                b'a'..=b'f' => Ok(b - b'a' + 10),
                b'A'..=b'F' => Ok(b - b'A' + 10),
                _ => bail!("invalid hex in manifest"),
            }
        };
        for pair in hex_str.chunks_exact(2) {
            raw.push((nibble(pair[0])? << 4) | nibble(pair[1])?);
        }
        let mut map = HashMap::with_capacity(rt.manifest.names.len());
        let mut at = 0usize;
        for &(offset, len) in &rt.manifest.names {
            let end = at + len as usize;
            let bytes = raw.get(at..end).context("manifest name slice OOB")?;
            map.insert(bytes.to_vec(), offset);
            at = end;
        }
        Ok(map)
    })?;
    let built = Arc::new(built);
    let mut cache = cache.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, map)) = cache.iter().find(|(b, _)| *b == bits) {
        return Ok(map.clone());
    }
    if cache.len() < 8 {
        cache.push((bits, built.clone()));
    }
    Ok(built)
}

// ---------------------------------------------------------------------------
// Telemetry & Backend Configuration
// ---------------------------------------------------------------------------

#[derive(Debug, Default)]
pub struct DynamicTelemetry {
    pub compile_calls: AtomicU64,
    pub eval_compiles: AtomicU64,
    pub function_compiles: AtomicU64,
    pub module_compiles: AtomicU64,
    pub lazy_demand_compiles: AtomicU64,
    pub tier0_emissions: AtomicU64,
    pub tier_up_promotions: AtomicU64,
    pub literal_fast_paths: AtomicU64,
    pub cwasm_cache_hits: AtomicU64,
    pub cwasm_compiles: AtomicU64,
    pub cwasm_bytes_total: AtomicU64,
    pub syntax_errors: AtomicU64,
    pub namespace_retirements: AtomicU64,
    pub tier2_compiles: AtomicU64,
    pub tier2_cache_hits: AtomicU64,
}

#[derive(Clone)]
pub struct DynamicBackendConfig {
    /// The options of the runtime the guest links units against (Slot 0):
    /// `node_compat`, `host_fetch`, ... A unit compiled with other options
    /// links against another runtime's names, data layout and exports.
    pub options: crate::JavascriptOptions,
    pub gc_heap_initial_bytes: u64,
    pub eval_tier0: bool,
    pub eval_tier_threshold: u32,
    pub main_lazy_program: Option<Arc<crate::lazy::Program>>,
    pub module_base_dir: Option<PathBuf>,
    pub telemetry: Arc<DynamicTelemetry>,
}

impl Default for DynamicBackendConfig {
    fn default() -> Self {
        Self {
            options: crate::JavascriptOptions::default(),
            gc_heap_initial_bytes: 2 << 20,
            eval_tier0: true,
            eval_tier_threshold: 1000,
            main_lazy_program: None,
            module_base_dir: None,
            telemetry: Arc::new(DynamicTelemetry::default()),
        }
    }
}

struct HostLazyScript {
    base: u32,
    program: Arc<crate::lazy::Program>,
}

static BACKEND_STORE_SEQ: AtomicU64 = AtomicU64::new(1);

pub struct OffscriptDynamicBackend {
    // Immutable configuration (preserved across `reset_vm_state`).
    variant: Variant,
    options: crate::JavascriptOptions,
    gc_heap_initial_bytes: u64,
    eval_tier0: bool,
    eval_tier_threshold: u32,
    tier2_enabled: bool,
    main_lazy_program: Option<Arc<crate::lazy::Program>>,
    module_base_dir: Option<PathBuf>,
    telemetry: Arc<DynamicTelemetry>,
    /// [`baseline_script_names`] of `options`, fetched on first `EmitTier0`.
    baseline_names: Option<BaselineNames>,

    // Per-VM mutable state (scrubbed on `reset_vm_state` for 0 cross-tenant leakage).
    names_id: u64,
    names_generation: u64,
    names: Arc<Vec<(u32, Vec<u8>)>>,
    name_map: HashMap<Vec<u8>, u32>,
    modules: HashMap<i32, HashSet<String>>,
    module_urls: HashMap<i32, HashMap<String, String>>,
    lazy_scripts: Vec<HostLazyScript>,
    lazy_next: u32,
    emitted_tier0_ids: HashSet<u32>,
    tier2_in_flight: Vec<(u64, crate::tier2::Tier2BatchCacheKey)>,
}

impl OffscriptDynamicBackend {
    pub fn new(config: DynamicBackendConfig) -> Self {
        let initial_lazy_next = config
            .main_lazy_program
            .as_ref()
            .map_or(0, |p| p.functions() as u32);
        Self {
            variant: Variant::Script,
            options: config.options,
            gc_heap_initial_bytes: config.gc_heap_initial_bytes,
            eval_tier0: config.eval_tier0,
            eval_tier_threshold: config.eval_tier_threshold,
            tier2_enabled: crate::tier2::server_enabled(),
            main_lazy_program: config.main_lazy_program,
            module_base_dir: config.module_base_dir,
            telemetry: config.telemetry,
            baseline_names: None,
            names_id: BACKEND_STORE_SEQ.fetch_add(1, Ordering::Relaxed),
            names_generation: 0,
            names: Arc::new(Vec::new()),
            name_map: HashMap::new(),
            modules: HashMap::new(),
            module_urls: HashMap::new(),
            lazy_scripts: Vec::new(),
            lazy_next: initial_lazy_next,
            emitted_tier0_ids: HashSet::new(),
            tier2_in_flight: Vec::new(),
        }
    }

    pub fn telemetry(&self) -> &Arc<DynamicTelemetry> {
        &self.telemetry
    }

    pub fn set_tier2_enabled(&mut self, enabled: bool) {
        self.tier2_enabled = enabled;
    }

    /// Compile for a runtime built with `options` from here on (the
    /// self-hosted compiler learns them from its seeded runtime, after
    /// `compiler_init`). Per-VM state is kept: it describes the guest.
    pub fn set_options(&mut self, options: crate::JavascriptOptions) {
        self.options = options;
        self.baseline_names = None;
    }

    /// Match a guest `Engine` booted with `FLAG_LEGACY_GC_LAYOUT` /
    /// `FLAG_NO_INLINING` (A/B runs): its `Tunables` reject other `.cwasm`s.
    pub fn set_guest_codegen(&mut self, legacy_gc_layout: bool, no_inlining: bool) {
        self.gc_heap_initial_bytes &= !(PROFILE_LEGACY_GC_LAYOUT | PROFILE_NO_INLINING);
        if legacy_gc_layout {
            self.gc_heap_initial_bytes |= PROFILE_LEGACY_GC_LAYOUT;
        }
        if no_inlining {
            self.gc_heap_initial_bytes |= PROFILE_NO_INLINING;
        }
    }

    /// Match a guest `Engine` booted with `FLAG_LEGACY_LINEAR_MEMORY` (A/B runs).
    pub fn set_legacy_linear_memory(&mut self, legacy_linear_memory: bool) {
        self.gc_heap_initial_bytes &= !PROFILE_LEGACY_LINEAR_MEMORY;
        if legacy_linear_memory {
            self.gc_heap_initial_bytes |= PROFILE_LEGACY_LINEAR_MEMORY;
        }
    }

    /// Adopt the main program's lazy descriptors ([`encode_lazy_descriptors`]),
    /// for a compiler that did not compile the program itself (the guest's
    /// self-hosted `compiler.cwasm`).
    pub fn set_main_lazy_descriptors(&mut self, descriptors: &[u8]) -> Result<()> {
        fn split(bytes: &[u8], n: usize) -> Result<(&[u8], &[u8])> {
            bytes.split_at_checked(n).context("truncated lazy descriptors")
        }
        let (count, mut rest) = split(descriptors, 4)?;
        for _ in 0..u32::from_le_bytes(count.try_into()?) {
            let (header, after) = split(rest, 16)?;
            let hash = u64::from_le_bytes(header[..8].try_into()?);
            let units = u32::from_le_bytes(header[8..12].try_into()?);
            let len = u32::from_le_bytes(header[12..].try_into()?) as usize;
            let (text, after) = split(after, len)?;
            crate::script_sources::register_identified((hash, units), std::str::from_utf8(text)?);
            rest = after;
        }
        let program = crate::lazy::decode(rest).context("invalid lazy descriptors")?;
        let program = crate::lazy::register(program);
        self.lazy_next = self.lazy_next.max(program.functions() as u32);
        self.main_lazy_program = Some(program);
        Ok(())
    }

    fn next_lazy_base(&self) -> u32 {
        self.lazy_next
            .max(self.main_lazy_program.as_ref().map_or(0, |p| p.functions() as u32))
    }

    fn append_names(&mut self, added: &[(u32, Vec<u8>)]) {
        if added.is_empty() {
            return;
        }
        let vec = Arc::make_mut(&mut self.names);
        for (offset, bytes) in added {
            vec.push((*offset, bytes.clone()));
            self.name_map.insert(bytes.clone(), *offset);
        }
    }

    fn sync_names_from_cursor(&mut self, cur: &mut ReqCursor<'_>) -> Result<bool> {
        let expected_host_count = cur.read_u32()? as usize;
        let mode = cur.read_u8()?;
        let delta_count = cur.read_u32()? as usize;

        if mode != 2 && expected_host_count != self.names.len() {
            return Ok(false);
        }
        if mode == 2 {
            self.names = Arc::new(Vec::with_capacity(delta_count));
            self.name_map.clear();
            self.names_generation = self.names_generation.wrapping_add(1);
        }
        if delta_count > 0 {
            let vec = Arc::make_mut(&mut self.names);
            vec.reserve(delta_count);
            for _ in 0..delta_count {
                let offset = cur.read_u32()?;
                let blen = cur.read_u32()? as usize;
                let bytes = cur.read_bytes(blen)?.to_vec();
                self.name_map.insert(bytes.clone(), offset);
                vec.push((offset, bytes));
            }
        }
        Ok(true)
    }

    fn find_lazy_program(
        &self,
        id: u32,
        lazy_key: u64,
    ) -> Option<(Arc<crate::lazy::Program>, u32, u32)> {
        let at = self.lazy_scripts.partition_point(|s| s.base <= id);
        if let Some(script) = at
            .checked_sub(1)
            .and_then(|i| self.lazy_scripts.get(i))
            .filter(|s| (id - s.base) < s.program.functions() as u32)
        {
            return Some((script.program.clone(), script.base, id - script.base));
        }
        if let Some(ref main) = self.main_lazy_program {
            if (lazy_key == 0 || main.key == lazy_key) && (id as usize) < main.functions() {
                return Some((main.clone(), 0, id));
            }
        }
        if lazy_key != 0 {
            if let Some(prog) = crate::lazy::lookup(lazy_key) {
                if (id as usize) < prog.functions() {
                    return Some((prog, 0, id));
                }
            }
        }
        None
    }

    fn handle_compile_dynamic(
        &mut self,
        req: &HostCallRequest,
        req_bytes: &[u8],
    ) -> Result<Vec<u8>> {
        self.telemetry.compile_calls.fetch_add(1, Ordering::Relaxed);
        let mut cur = ReqCursor(req_bytes);
        if !self.sync_names_from_cursor(&mut cur)? {
            return Ok(encode_resync_names());
        }

        let kind_and_flags = (req.arg0 & 0xffff_ffff) as u32 as i32;
        let module_realm = (req.arg0 >> 32) as u32 as i32;
        let data_start = (req.arg1 & 0xffff_ffff) as u32;
        let avail_arena = (req.arg1 >> 32) as u32 as usize;
        let table_length = (req.arg2 & 0xffff_ffff) as usize;
        let tier0_policy_threshold = (req.arg2 >> 32) as u32;

        let intl_part_index = cur.read_u32()? as usize;
        let guest_next_lazy_base = cur.read_u32()?;
        let param_len = cur.read_u32()? as usize;
        let param_raw = cur.read_bytes(param_len)?;
        let body_len = cur.read_u32()? as usize;
        let body_raw = cur.read_bytes(body_len)?;

        let is_intl_part = kind_and_flags == crate::intl::PART_KIND;
        let flags = if is_intl_part { 0 } else { kind_and_flags >> 8 };
        let (kind, parameters, body) = if is_intl_part {
            let Some(source) = crate::intl::part_source(intl_part_index) else {
                return Ok(encode_error(UNSUPPORTED));
            };
            (DynamicKind::Function, String::from("context"), String::from(source))
        } else {
            let Some(kind) = DynamicKind::from_i32(kind_and_flags & 0xff) else {
                return Ok(encode_error(UNSUPPORTED));
            };

            // RegExp literal fast path (supports raw UTF-16 surrogates too).
            if matches!(kind, DynamicKind::Eval | DynamicKind::DirectEval) {
                let units = decode_utf16_units(body_raw);
                if let Some((pat, flg)) = parse_regexp_literal(&units) {
                    if crate::early_errors::validate(
                        &String::from_utf16_lossy(&units),
                        false,
                        Default::default(),
                    )
                    .is_err()
                    {
                        self.telemetry.syntax_errors.fetch_add(1, Ordering::Relaxed);
                        return Ok(encode_error(SYNTAX_ERROR));
                    }
                    self.telemetry.literal_fast_paths.fetch_add(1, Ordering::Relaxed);
                    return Ok(encode_literal_regexp(pat, flg));
                }
            }

            let Some(parameters) = decode_utf16_string(param_raw) else {
                return Ok(encode_error(UNSUPPORTED));
            };
            let Some(body) = decode_utf16_string(body_raw) else {
                return Ok(encode_error(UNSUPPORTED));
            };

            match kind {
                DynamicKind::Module => {
                    let key = if parameters.starts_with('/') {
                        std::fs::canonicalize(&parameters)
                            .map(|p| p.to_string_lossy().into_owned())
                            .unwrap_or(parameters)
                    } else {
                        parameters
                    };
                    (DynamicKind::Module, key, body)
                }
                DynamicKind::ModuleLoad => {
                    if flags == 8 {
                        let url = self
                            .module_urls
                            .get(&module_realm)
                            .and_then(|urls| urls.get(&parameters))
                            .cloned()
                            .unwrap_or_default();
                        let u16s: Vec<u16> = url.encode_utf16().collect();
                        return Ok(encode_literal_string(&u16s));
                    }
                    let mod_kind = flags & 15;
                    // Node.js built-ins (`node:fs`, bare `path`, ...) resolve
                    // to their embedded sources on a node-compat runtime,
                    // before any file lookup (as `dynamic.rs` does).
                    if mod_kind == 0
                        && crate::node_compat::enabled(self.options, Some(self.variant))
                        && let Some((key, source)) = crate::node_compat::resolve_builtin(&body)
                    {
                        if self.modules.get(&module_realm).is_some_and(|keys| keys.contains(key)) {
                            let u16s: Vec<u16> = key.encode_utf16().collect();
                            return Ok(encode_literal_string(&u16s));
                        }
                        (DynamicKind::Module, key.to_owned(), source.to_owned())
                    } else {
                        let effective_referrer = if parameters.is_empty() {
                            self.module_base_dir
                                .as_ref()
                                .map(|d| d.join("__entry__.mjs").to_string_lossy().into_owned())
                                .unwrap_or_default()
                        } else {
                            parameters.clone()
                        };
                        let Some(path) = crate::dynamic::resolve_module(&effective_referrer, &body)
                        else {
                            return Ok(encode_module_failed(&format!("Cannot find module {body}")));
                        };
                        let key = match mod_kind {
                            1 => format!("json:{path}"),
                            2 => format!("text:{path}"),
                            _ => path.clone(),
                        };
                        if self
                            .modules
                            .get(&module_realm)
                            .is_some_and(|keys| keys.contains(&key))
                        {
                            let u16s: Vec<u16> = key.encode_utf16().collect();
                            return Ok(encode_literal_string(&u16s));
                        }
                        let text = match std::fs::read_to_string(&path) {
                            Ok(s) => s,
                            Err(e) => {
                                return Ok(encode_module_failed(&format!(
                                    "Cannot load module {body}: {e}"
                                )));
                            }
                        };
                        let source = match mod_kind {
                            1 => {
                                if serde_json::from_str::<serde_json::Value>(&text).is_err() {
                                    self.telemetry.syntax_errors.fetch_add(1, Ordering::Relaxed);
                                    return Ok(encode_error(SYNTAX_ERROR));
                                }
                                format!(
                                    "export default __es.module_parse({});",
                                    serde_json::Value::String(text)
                                )
                            }
                            2 => format!("export default {};", serde_json::Value::String(text)),
                            _ => text,
                        };
                        (DynamicKind::Module, key, source)
                    }
                }
                other => (other, parameters, body),
            }
        };

        // Pure JS literal fast path for `eval` / direct `eval`.
        if matches!(kind, DynamicKind::Eval | DynamicKind::DirectEval) {
            if let Some(lit_resp) = try_eval_literal(&body, kind == DynamicKind::DirectEval, (flags & 1) != 0) {
                self.telemetry.literal_fast_paths.fetch_add(1, Ordering::Relaxed);
                return Ok(lit_resp);
            }
        }

        match kind {
            DynamicKind::Eval | DynamicKind::DirectEval => {
                self.telemetry.eval_compiles.fetch_add(1, Ordering::Relaxed);
            }
            DynamicKind::Function
            | DynamicKind::Generator
            | DynamicKind::AsyncFunction
            | DynamicKind::AsyncGenerator
            | DynamicKind::ScopedFunction => {
                self.telemetry.function_compiles.fetch_add(1, Ordering::Relaxed);
            }
            DynamicKind::Module | DynamicKind::ModuleLoad => {
                self.telemetry.module_compiles.fetch_add(1, Ordering::Relaxed);
            }
            DynamicKind::Script => {}
        }

        let request = DynamicRequest {
            kind,
            strict_caller: (flags & 1) != 0,
            in_function: (flags & 2) != 0,
            in_parameters: (flags & 4) != 0,
            in_derived_constructor: (flags & 8) != 0,
            in_field_initializer: (flags & 16) != 0,
            has_new_target: (flags & 32) != 0,
            in_method: (flags & 64) != 0,
            in_class: (flags & 128) != 0,
            in_with: (flags & 256) != 0,
            in_parameter_expressions: (flags & 512) != 0,
            parameters: parameters.clone(),
            body: body.clone(),
            names: self.names.clone(),
            names_key: (self.names_id, self.names_generation),
            data_start,
            names_start: None,
            table_length,
            param_feedback: Default::default(),
            script_call_feedback: Default::default(),
        };

        let threshold = if self.eval_tier0
            && matches!(
                kind,
                DynamicKind::Eval
                    | DynamicKind::DirectEval
                    | DynamicKind::Function
                    | DynamicKind::Generator
                    | DynamicKind::AsyncFunction
                    | DynamicKind::AsyncGenerator
            )
            && self.options.optimize_function_tables
        {
            Some(if self.eval_tier_threshold != 0 {
                self.eval_tier_threshold
            } else if tier0_policy_threshold != 0 {
                tier0_policy_threshold
            } else {
                1000
            })
        } else {
            None
        };

        let variant = self.variant;
        let options = self.options;
        let tier2_enabled = self.tier2_enabled;
        let compiled_res = crate::units::on_compiler_thread(|| {
            let _tier2 = (tier2_enabled
                && threshold.is_none()
                && matches!(kind, DynamicKind::Module | DynamicKind::Script))
            .then(crate::tier2::CompileScope::enter);
            let rt = crate::units::runtime_metadata(variant, options)?;
            Ok(match threshold {
                Some(t) => rt.compile_tiered_eval(&request, t),
                None => rt.compile_dynamic(&request).map(|unit| CompiledLazyUnit {
                    unit,
                    dependencies: Vec::new(),
                    lazy_program: None,
                    lazy_sites: Vec::new(),
                    eval_root: None,
                    reclaimable: false,
                    suspends: false,
                }),
            })
        })?;

        let mut compiled = match compiled_res {
            Ok(u) => u,
            Err(DynamicError::Syntax(_)) => {
                self.telemetry.syntax_errors.fetch_add(1, Ordering::Relaxed);
                return Ok(encode_error(SYNTAX_ERROR));
            }
            Err(DynamicError::Unsupported(_)) => {
                return Ok(encode_error(UNSUPPORTED));
            }
        };

        if compiled.unit.data.len() > avail_arena {
            let need = compiled.unit.data.len() as u32 + 4096;
            for src in compiled.unit.sources.drain(..) {
                src.release();
            }
            return Ok(encode_need_arena(need));
        }

        let base = self.next_lazy_base().max(guest_next_lazy_base);
        let lazy_func_count = compiled
            .lazy_program
            .as_ref()
            .map_or(0, |p| p.functions() as u32);
        if lazy_func_count > 0 {
            for &site_at in &compiled.lazy_sites {
                let word = &mut compiled.unit.data[site_at as usize..site_at as usize + 4];
                let local_id = u32::from_le_bytes([word[0], word[1], word[2], word[3]]);
                word.copy_from_slice(&(base + local_id).to_le_bytes());
            }
        }

        let tier0 = crate::tier0::linked::Data::read(&compiled.unit.wasm)?;
        if let Some(ref t0) = tier0 {
            t0.bind_namespace(&compiled.unit.wasm, &mut compiled.unit.data, base)?;
        }

        let eval_root = compiled.eval_root.unwrap_or(0);
        let (cwasm, gc_caches, code_count, script_record) = if eval_root != 0 {
            (Vec::new(), Vec::new(), 0u32, None)
        } else {
            let sr = crate::units::script_record::read(&compiled.unit.wasm)?;
            let gc = crate::dynamic::unit_gc_caches(&compiled.unit.wasm)?;
            let cc = crate::dynamic::code_count(&compiled.unit.wasm).unwrap_or(0);
            let cw = precompile_dynamic_cwasm(
                &compiled.unit.wasm,
                self.options,
                self.gc_heap_initial_bytes,
                &self.telemetry,
            )?;
            (cw.to_vec(), gc, cc, sr)
        };

        // Commit state updates on the host in exact lockstep with the guest.
        self.append_names(&compiled.unit.names);
        if let Some(program) = compiled.lazy_program.take().filter(|p| p.functions() != 0) {
            self.lazy_next = base + program.functions() as u32;
            self.lazy_scripts.push(HostLazyScript { base, program });
        }
        if kind == DynamicKind::Module {
            let identity = jawsm::script_identity(&body);
            crate::script_sources::register_identified(identity, &body);
            crate::script_sources::set_name(identity, &parameters);
            self.modules
                .entry(module_realm)
                .or_default()
                .insert(parameters);
        }
        // Keep dynamic source text registered for `Function.prototype.toString`.
        for src in compiled.unit.sources.drain(..) {
            std::mem::forget(src);
        }

        let mut unit_flags = 0u32;
        if script_record.is_some() {
            unit_flags |= UNIT_FLAG_HAS_SCRIPT_RECORD;
        }
        if tier0.is_some() && lazy_func_count > 0 {
            unit_flags |= UNIT_FLAG_HAS_TIER0_DIR;
        }
        if !matches!(kind, DynamicKind::Module | DynamicKind::ModuleLoad) {
            unit_flags |= UNIT_FLAG_RELEASABLE | UNIT_FLAG_CACHEABLE;
        }

        Ok(encode_compiled_unit(
            unit_flags,
            eval_root,
            script_record.map_or(0, |r| r.root),
            script_record.map_or(0, |r| r.threshold),
            base,
            lazy_func_count,
            tier0.as_ref().map_or(0, |t| t.directory),
            tier0.as_ref().map_or(0, |t| t.count),
            code_count,
            &compiled.unit.data,
            &compiled.unit.names,
            &gc_caches,
            &cwasm,
        ))
    }

    fn handle_emit_tier0(&mut self, req: &HostCallRequest, req_bytes: &[u8]) -> Result<Vec<u8>> {
        let mut cur = ReqCursor(req_bytes);
        if !self.sync_names_from_cursor(&mut cur)? {
            return Ok(encode_resync_names());
        }

        let id = (req.arg0 & 0xffff_ffff) as u32;
        let data_start = (req.arg1 & 0xffff_ffff) as u32;
        let avail_arena = (req.arg1 >> 32) as u32 as usize;

        let lazy_key = cur.read_u64()?;
        let hdr_slice = cur.read_bytes(36)?;
        let mut header = [0u8; 36];
        header.copy_from_slice(hdr_slice);
        let creators_len = cur.read_u32()? as usize;
        let creators = cur.read_bytes(creators_len)?;

        let Some((program, _base, local_id)) = self.find_lazy_program(id, lazy_key) else {
            return Ok(encode_error(UNSUPPORTED));
        };
        let Some(function) = program.function(local_id as usize) else {
            return Ok(encode_error(UNSUPPORTED));
        };
        let candidate = &function.candidate;
        let Some(script) = program.scripts.get(candidate.script as usize) else {
            return Ok(encode_error(UNSUPPORTED));
        };
        let Some(source) = script
            .text
            .get(candidate.start as usize..candidate.end as usize)
        else {
            return Ok(encode_error(UNSUPPORTED));
        };

        let legacy_timers = crate::web_global::legacy_timers(self.variant, self.options);
        let emitted = if script.module {
            crate::tier0::deferred::cached_module(source, candidate.kind, legacy_timers, None)
        } else {
            crate::tier0::deferred::cached(
                source,
                candidate.kind,
                function.enclosing_strict,
                function.dynamic_scope,
                legacy_timers,
            )
        };

        let Some(body) = emitted else {
            return Ok(vec![ACTION_EMIT_TIER0, 0]);
        };

        let bound = crate::tier0::deferred::storage_bound(&body);
        if bound > avail_arena {
            return Ok(encode_need_arena(bound as u32));
        }

        let baseline = match &self.baseline_names {
            Some(names) => names.clone(),
            None => self.baseline_names.insert(baseline_script_names(self.options)?).clone(),
        };
        let free = program.free(local_id);
        let unit = crate::tier0::deferred::place(
            &body,
            data_start,
            &header,
            creators,
            |text| {
                if let Some(&off) = baseline.get(text) {
                    Ok(Some(off))
                } else {
                    Ok(self.name_map.get(text).copied())
                }
            },
            |key| {
                free.iter()
                    .find(|&(name, _)| name as u32 == key)
                    .and_then(|(name, placed)| placed.get(name))
            },
        )?;

        self.append_names(&unit.names);
        self.emitted_tier0_ids.insert(id);
        self.telemetry.tier0_emissions.fetch_add(1, Ordering::Relaxed);

        let mut out = Vec::with_capacity(16 + unit.data.len() + unit.names.len() * 16);
        out.push(ACTION_EMIT_TIER0);
        out.push(1);
        out.extend_from_slice(&(unit.data.len() as u32).to_le_bytes());
        out.extend_from_slice(&unit.data);
        encode_names(&mut out, &unit.names);
        Ok(out)
    }

    fn handle_compile_lazy(&mut self, req: &HostCallRequest, req_bytes: &[u8]) -> Result<Vec<u8>> {
        self.telemetry.compile_calls.fetch_add(1, Ordering::Relaxed);
        let mut cur = ReqCursor(req_bytes);
        if !self.sync_names_from_cursor(&mut cur)? {
            return Ok(encode_resync_names());
        }

        let id = (req.arg0 & 0xffff_ffff) as u32;
        let demand = (req.arg0 >> 32) != 0;
        let data_start = (req.arg1 & 0xffff_ffff) as u32;
        let avail_arena = (req.arg1 >> 32) as u32 as usize;
        let table_length = (req.arg2 & 0xffff_ffff) as usize;

        let lazy_key = cur.read_u64()?;
        let _guest_next_lazy_base = cur.read_u32()?;

        let Some((program, id_base, local_id)) = self.find_lazy_program(id, lazy_key) else {
            return Ok(encode_error(UNSUPPORTED));
        };
        let Some(batch) = program.function_batch(local_id as usize) else {
            return Ok(encode_error(UNSUPPORTED));
        };

        let lazy_req = crate::lazy::LazyRequest {
            call_feedback: Default::default(),
            param_feedback: Default::default(),
            compiled_call_targets: Default::default(),
            compiled_construct_targets: Default::default(),
            id_base,
            program: program.clone(),
            batch,
            names: self.names.clone(),
            names_key: (self.names_id, self.names_generation),
            data_start,
            table_length,
        };

        let variant = self.variant;
        let options = self.options;
        let compiled_res = crate::units::on_compiler_thread(|| {
            let rt = crate::units::runtime_metadata(variant, options)?;
            Ok(rt.compile_lazy_for_cache(&lazy_req, false))
        })?;

        let compiled = match compiled_res {
            Ok(u) => u,
            Err(DynamicError::Syntax(_) | DynamicError::Unsupported(_)) => {
                return Ok(encode_error(UNSUPPORTED));
            }
        };

        if compiled.unit.data.len() > avail_arena {
            return Ok(encode_need_arena(compiled.unit.data.len() as u32 + 4096));
        }

        let sr = crate::units::script_record::read(&compiled.unit.wasm)?;
        let gc = crate::dynamic::unit_gc_caches(&compiled.unit.wasm)?;
        let cc = crate::dynamic::code_count(&compiled.unit.wasm).unwrap_or(0);
        let cwasm = precompile_dynamic_cwasm(
            &compiled.unit.wasm,
            self.options,
            self.gc_heap_initial_bytes,
            &self.telemetry,
        )?;

        self.append_names(&compiled.unit.names);

        // In single-vCPU synchronous Ring-0 mode (`$fs_tier0_background == 0`),
        // a hot Tier-0 function triggers `fs_lazy_compile` (`demand == true`)
        // once `$fs_tier0_cold` reaches 0. Checking `emitted_tier0_ids` proves
        // the function started in Tier-0 bytecode and promoted to native `.cwasm`.
        let was_tier0 = self.emitted_tier0_ids.remove(&id);
        if was_tier0 || (program.tiered && !demand) {
            self.telemetry
                .tier_up_promotions
                .fetch_add(1, Ordering::Relaxed);
        } else {
            self.telemetry
                .lazy_demand_compiles
                .fetch_add(1, Ordering::Relaxed);
        }

        let mut unit_flags = 0u32;
        if sr.is_some() {
            unit_flags |= UNIT_FLAG_HAS_SCRIPT_RECORD;
        }
        // Keep promoted lazy batches retained for the lifetime of the Store (or dynamic namespace).
        Ok(encode_compiled_unit(
            unit_flags,
            0,
            sr.map_or(0, |r| r.root),
            sr.map_or(0, |r| r.threshold),
            id_base,
            0,
            0,
            0,
            cc,
            &compiled.unit.data,
            &compiled.unit.names,
            &gc,
            &cwasm,
        ))
    }

    fn encode_tier2_batch_payload(out: &mut Vec<u8>, batch: &crate::tier2::CompiledTier2Batch) {
        crate::tier2::global_telemetry()
            .specialized_installs
            .fetch_add(batch.entries.len() as u64, Ordering::Relaxed);
        out.extend_from_slice(&batch.watch_epoch.to_le_bytes());
        out.extend_from_slice(&(batch.entries.len() as u32).to_le_bytes());
        for entry in &batch.entries {
            out.extend_from_slice(&entry.cand_idx.to_le_bytes());
            out.extend_from_slice(&entry.code_idx.to_le_bytes());
            out.push(u8::from(entry.depends_on_watch_epoch));
        }
        out.extend_from_slice(&(batch.bytes.len() as u32).to_le_bytes());
        out.extend_from_slice(&batch.bytes);
    }

    fn handle_submit_tier2(
        &mut self,
        req: &HostCallRequest,
        req_bytes: &[u8],
    ) -> Result<Vec<u8>> {
        if !self.tier2_enabled {
            return Ok(vec![ACTION_TIER2_SKIP]);
        }
        let unit_uid = req.arg0;
        let watch_epoch = (req.arg1 & 0xffff_ffff) as u32 as i32;
        let cand_count = (req.arg2 as usize).min(crate::tier2::MAX_TIER2_CANDIDATES);
        if cand_count == 0 {
            return Ok(vec![ACTION_TIER2_SKIP]);
        }
        let mut raw_cands: Vec<crate::tier2::RawCandidateWindow<'_>> =
            Vec::with_capacity(cand_count);
        let mut at = 0usize;
        for _ in 0..cand_count {
            let Some(hdr) = req_bytes.get(at..at.saturating_add(8)) else {
                return Ok(vec![ACTION_TIER2_SKIP]);
            };
            let cand_idx = u32::from_le_bytes(hdr[0..4].try_into().unwrap());
            let prop_len = u16::from_le_bytes(hdr[4..6].try_into().unwrap()) as usize;
            let call_len = u16::from_le_bytes(hdr[6..8].try_into().unwrap()) as usize;
            at += 8;
            let Some(prop_end) = at.checked_add(prop_len) else {
                return Ok(vec![ACTION_TIER2_SKIP]);
            };
            let Some(call_end) = prop_end.checked_add(call_len) else {
                return Ok(vec![ACTION_TIER2_SKIP]);
            };
            let (Some(prop_window), Some(call_window)) = (
                req_bytes.get(at..prop_end),
                req_bytes.get(prop_end..call_end),
            ) else {
                return Ok(vec![ACTION_TIER2_SKIP]);
            };
            raw_cands.push(crate::tier2::RawCandidateWindow {
                cand_idx,
                prop_window,
                call_window,
            });
            at = call_end;
        }
        let profile = self.gc_heap_initial_bytes;
        let precompile: crate::tier2::PrecompileFn = Arc::new(move |wasm_bytes: &[u8]| {
            let engine = unikernel_precompile_engine(profile)?;
            let cwasm = engine
                .precompile_module(wasm_bytes)
                .map_err(|e| anyhow::anyhow!("{e:#}"))?;
            Ok(cwasm.into())
        });
        match crate::tier2::submit_tier2_batch_job(
            profile,
            unit_uid,
            watch_epoch,
            &raw_cands,
            precompile,
        ) {
            crate::tier2::SubmitBatchOutcome::Ready(batch) => {
                self.telemetry
                    .tier2_cache_hits
                    .fetch_add(1, Ordering::Relaxed);
                let mut out =
                    Vec::with_capacity(13 + batch.entries.len() * 9 + batch.bytes.len());
                out.push(ACTION_TIER2_READY);
                Self::encode_tier2_batch_payload(&mut out, &batch);
                Ok(out)
            }
            crate::tier2::SubmitBatchOutcome::Pending(key) => {
                if let Some(existing) = self
                    .tier2_in_flight
                    .iter_mut()
                    .find(|(u, _)| *u == unit_uid)
                {
                    existing.1 = key;
                } else if self.tier2_in_flight.len() < crate::tier2::MAX_IN_FLIGHT_TIER2_JOBS {
                    self.tier2_in_flight.push((unit_uid, key));
                }
                Ok(vec![ACTION_TIER2_PENDING])
            }
            crate::tier2::SubmitBatchOutcome::Skipped => Ok(vec![ACTION_TIER2_SKIP]),
        }
    }

    fn handle_poll_tier2(&mut self) -> Result<Vec<u8>> {
        let mut ready = Vec::new();
        let mut remaining = Vec::with_capacity(self.tier2_in_flight.len());
        for (unit_uid, key) in self.tier2_in_flight.drain(..) {
            match crate::tier2::poll_tier2_batch_job(&key) {
                crate::tier2::PollBatchOutcome::Ready(batch) => {
                    self.telemetry
                        .tier2_compiles
                        .fetch_add(1, Ordering::Relaxed);
                    ready.push((unit_uid, batch));
                }
                crate::tier2::PollBatchOutcome::Pending => {
                    remaining.push((unit_uid, key));
                }
                crate::tier2::PollBatchOutcome::Failed => {}
            }
        }
        self.tier2_in_flight = remaining;
        let still_pending = self.tier2_in_flight.len() as u32;
        let ready_bytes: usize = ready
            .iter()
            .map(|(_, b)| 20 + b.entries.len() * 9 + b.bytes.len())
            .sum();
        let mut out = Vec::with_capacity(9 + ready_bytes);
        out.push(ACTION_TIER2_POLL_RESULT);
        out.extend_from_slice(&still_pending.to_le_bytes());
        out.extend_from_slice(&(ready.len() as u32).to_le_bytes());
        for (unit_uid, batch) in ready {
            out.extend_from_slice(&unit_uid.to_le_bytes());
            Self::encode_tier2_batch_payload(&mut out, &batch);
        }
        Ok(out)
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl DynamicCompilerBackend for OffscriptDynamicBackend {
    fn handle_dynamic_call(
        &mut self,
        req: &HostCallRequest,
        req_bytes: &[u8],
    ) -> (HostCallResponse, Vec<u8>) {
        self.handle_call(req, req_bytes)
    }

    fn reset_vm_state(&mut self) {
        self.reset_state();
    }
}

impl OffscriptDynamicBackend {
    /// Serve one `HOST_OP_DYNAMIC_*` request: over `HC_HOST_CALL` on the KVM
    /// host, or inside the guest through the self-hosted `compiler.cwasm`.
    pub fn handle_call(
        &mut self,
        req: &HostCallRequest,
        req_bytes: &[u8],
    ) -> (HostCallResponse, Vec<u8>) {
        match req.op {
            HOST_OP_DYNAMIC_COMPILE => {
                let res = match req.flags {
                    REQ_SUB_COMPILE_DYNAMIC => self.handle_compile_dynamic(req, req_bytes),
                    REQ_SUB_EMIT_TIER0 => self.handle_emit_tier0(req, req_bytes),
                    REQ_SUB_COMPILE_LAZY => self.handle_compile_lazy(req, req_bytes),
                    REQ_SUB_SUBMIT_TIER2 => self.handle_submit_tier2(req, req_bytes),
                    REQ_SUB_POLL_TIER2 => self.handle_poll_tier2(),
                    _ => Ok(encode_error(UNSUPPORTED)),
                };
                match res {
                    Ok(payload) => (HostCallResponse { status: 0, ..Default::default() }, payload),
                    Err(err) => {
                        eprintln!("unikernel dynamic compiler error: {err:#}");
                        (
                            HostCallResponse { status: 0, ..Default::default() },
                            encode_error(UNSUPPORTED),
                        )
                    }
                }
            }
            HOST_OP_DYNAMIC_RELEASE => {
                if req.arg0 == 1 {
                    let base = req.arg1 as u32;
                    let count = req.arg2 as u32;
                    let before = self.lazy_scripts.len();
                    self.lazy_scripts.retain(|s| s.base != base);
                    if count > 0 {
                        let end = base.saturating_add(count);
                        self.emitted_tier0_ids.retain(|&id| id < base || id >= end);
                    }
                    if self.lazy_scripts.len() < before {
                        self.telemetry
                            .namespace_retirements
                            .fetch_add(1, Ordering::Relaxed);
                    }
                }
                (HostCallResponse { status: 0, ..Default::default() }, Vec::new())
            }
            HOST_OP_DYNAMIC_SCRIPT_SOURCE => {
                let hash = req.arg0;
                let length = (req.arg1 & 0xffff_ffff) as u32;
                let start = (req.arg1 >> 32) as usize;
                let count = req.arg2 as usize;
                match crate::script_sources::read_units_for_host((hash, length), start, count) {
                    Some(bytes) => (HostCallResponse { status: 0, ..Default::default() }, bytes),
                    None => (HostCallResponse { status: -1, ..Default::default() }, Vec::new()),
                }
            }
            _ => (HostCallResponse { status: -28, ..Default::default() }, Vec::new()),
        }
    }

    /// Scrub all per-VM state (`DynamicCompilerBackend::reset_vm_state`).
    pub fn reset_state(&mut self) {
        self.names_id = BACKEND_STORE_SEQ.fetch_add(1, Ordering::Relaxed);
        self.names_generation = 0;
        self.names = Arc::new(Vec::new());
        self.name_map.clear();
        self.modules.clear();
        self.module_urls.clear();
        self.lazy_scripts.clear();
        self.emitted_tier0_ids.clear();
        self.tier2_in_flight.clear();
        self.lazy_next = self
            .main_lazy_program
            .as_ref()
            .map_or(0, |p| p.functions() as u32);
    }
}

// ---------------------------------------------------------------------------
// Wire Encoding / Decoding & Fast-Path Literal Helpers
// ---------------------------------------------------------------------------

struct ReqCursor<'a>(&'a [u8]);

impl<'a> ReqCursor<'a> {
    fn read_u8(&mut self) -> Result<u8> {
        let (&b, rest) = self.0.split_first().context("truncated req u8")?;
        self.0 = rest;
        Ok(b)
    }
    fn read_u32(&mut self) -> Result<u32> {
        ensure!(self.0.len() >= 4, "truncated req u32");
        let v = u32::from_le_bytes(self.0[..4].try_into().unwrap());
        self.0 = &self.0[4..];
        Ok(v)
    }
    fn read_u64(&mut self) -> Result<u64> {
        ensure!(self.0.len() >= 8, "truncated req u64");
        let v = u64::from_le_bytes(self.0[..8].try_into().unwrap());
        self.0 = &self.0[8..];
        Ok(v)
    }
    fn read_bytes(&mut self, len: usize) -> Result<&'a [u8]> {
        ensure!(self.0.len() >= len, "truncated req bytes ({len})");
        let (head, tail) = self.0.split_at(len);
        self.0 = tail;
        Ok(head)
    }
}

fn encode_error(code: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity(5);
    out.push(ACTION_ERROR);
    out.extend_from_slice(&code.to_le_bytes());
    out
}

fn encode_resync_names() -> Vec<u8> {
    vec![ACTION_RESYNC_NAMES]
}

fn encode_need_arena(min_bytes: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity(5);
    out.push(ACTION_NEED_ARENA);
    out.extend_from_slice(&min_bytes.to_le_bytes());
    out
}

fn encode_literal_number(val: f64) -> Vec<u8> {
    let mut out = Vec::with_capacity(10);
    out.push(ACTION_LITERAL);
    out.push(LIT_NUMBER);
    out.extend_from_slice(&val.to_bits().to_le_bytes());
    out
}

fn encode_literal_bool(val: bool) -> Vec<u8> {
    vec![ACTION_LITERAL, LIT_BOOL, u8::from(val)]
}

fn encode_literal_null() -> Vec<u8> {
    vec![ACTION_LITERAL, LIT_NULL]
}

fn encode_literal_string(units: &[u16]) -> Vec<u8> {
    let mut out = Vec::with_capacity(6 + units.len() * 2);
    out.push(ACTION_LITERAL);
    out.push(LIT_STRING);
    out.extend_from_slice(&(units.len() as u32).to_le_bytes());
    for &u in units {
        out.extend_from_slice(&u.to_le_bytes());
    }
    out
}

fn encode_literal_regexp(pat: &[u16], flags: &[u16]) -> Vec<u8> {
    let mut out = Vec::with_capacity(10 + (pat.len() + flags.len()) * 2);
    out.push(ACTION_LITERAL);
    out.push(LIT_REGEXP);
    out.extend_from_slice(&(pat.len() as u32).to_le_bytes());
    for &u in pat {
        out.extend_from_slice(&u.to_le_bytes());
    }
    out.extend_from_slice(&(flags.len() as u32).to_le_bytes());
    for &u in flags {
        out.extend_from_slice(&u.to_le_bytes());
    }
    out
}

fn encode_module_failed(msg: &str) -> Vec<u8> {
    let units: Vec<u16> = msg.encode_utf16().collect();
    let mut out = Vec::with_capacity(6 + units.len() * 2);
    out.push(ACTION_LITERAL);
    out.push(LIT_MODULE_FAILED);
    out.extend_from_slice(&(units.len() as u32).to_le_bytes());
    for &u in &units {
        out.extend_from_slice(&u.to_le_bytes());
    }
    out
}

fn encode_names(out: &mut Vec<u8>, names: &[(u32, Vec<u8>)]) {
    out.extend_from_slice(&(names.len() as u32).to_le_bytes());
    for (offset, bytes) in names {
        out.extend_from_slice(&offset.to_le_bytes());
        out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        out.extend_from_slice(bytes);
    }
}

#[allow(clippy::too_many_arguments)]
fn encode_compiled_unit(
    unit_flags: u32,
    eval_root: u32,
    script_record_root: u32,
    script_record_threshold: u32,
    lazy_base: u32,
    lazy_func_count: u32,
    tier0_dir_offset: u32,
    tier0_dir_count: u32,
    code_count: u32,
    data: &[u8],
    new_names: &[(u32, Vec<u8>)],
    gc_caches: &[(u32, Option<i32>)],
    cwasm: &[u8],
) -> Vec<u8> {
    let cap = 64 + data.len() + new_names.len() * 16 + gc_caches.len() * 9 + cwasm.len();
    let mut out = Vec::with_capacity(cap);
    out.push(ACTION_COMPILED_UNIT);
    out.extend_from_slice(&unit_flags.to_le_bytes());
    out.extend_from_slice(&eval_root.to_le_bytes());
    out.extend_from_slice(&script_record_root.to_le_bytes());
    out.extend_from_slice(&script_record_threshold.to_le_bytes());
    out.extend_from_slice(&lazy_base.to_le_bytes());
    out.extend_from_slice(&lazy_func_count.to_le_bytes());
    out.extend_from_slice(&tier0_dir_offset.to_le_bytes());
    out.extend_from_slice(&tier0_dir_count.to_le_bytes());
    out.extend_from_slice(&code_count.to_le_bytes());

    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(data);
    encode_names(&mut out, new_names);

    out.extend_from_slice(&(gc_caches.len() as u32).to_le_bytes());
    for &(idx, reset) in gc_caches {
        out.extend_from_slice(&idx.to_le_bytes());
        match reset {
            Some(v) => {
                out.push(1);
                out.extend_from_slice(&v.to_le_bytes());
            }
            None => {
                out.push(0);
                out.extend_from_slice(&0i32.to_le_bytes());
            }
        }
    }

    out.extend_from_slice(&(cwasm.len() as u32).to_le_bytes());
    out.extend_from_slice(cwasm);
    out
}

fn decode_utf16_units(bytes: &[u8]) -> Vec<u16> {
    bytes
        .chunks_exact(2)
        .map(|p| u16::from_le_bytes([p[0], p[1]]))
        .collect()
}

fn decode_utf16_string(bytes: &[u8]) -> Option<String> {
    let units = decode_utf16_units(bytes);
    String::from_utf16(&units).ok()
}

fn is_line_terminator(unit: u16) -> bool {
    matches!(unit, 0x0a | 0x0d | 0x2028 | 0x2029)
}

fn is_white_space(unit: u16) -> bool {
    is_line_terminator(unit)
        || matches!(
            unit,
            0x09 | 0x0b | 0x0c | 0x20 | 0xa0 | 0xfeff | 0x1680 | 0x2000..=0x200a | 0x202f | 0x205f | 0x3000
        )
}

fn parse_regexp_literal(source: &[u16]) -> Option<(&[u16], &[u16])> {
    let mut i = source.iter().position(|&u| !is_white_space(u))?;
    if source.get(i) != Some(&(b'/' as u16)) {
        return None;
    }
    i += 1;
    let body_start = i;
    if matches!(source.get(i), None | Some(0x2f | 0x2a)) {
        return None;
    }
    let mut in_class = false;
    while i < source.len() {
        let u = source[i];
        if is_line_terminator(u) {
            return None;
        }
        if u == b'\\' as u16 {
            i += 2;
            if i > source.len() || is_line_terminator(source[i - 1]) {
                return None;
            }
            continue;
        }
        if u == b'[' as u16 {
            in_class = true;
        } else if u == b']' as u16 {
            in_class = false;
        } else if u == b'/' as u16 && !in_class {
            let pattern = &source[body_start..i];
            i += 1;
            let flags_start = i;
            while i < source.len() && source[i] < 128 && (source[i] as u8).is_ascii_alphabetic() {
                i += 1;
            }
            let flags = &source[flags_start..i];
            while i < source.len() && is_white_space(source[i]) {
                i += 1;
            }
            if source.get(i) == Some(&(b';' as u16)) {
                i += 1;
                while i < source.len() && is_white_space(source[i]) {
                    i += 1;
                }
            }
            return (i == source.len()).then_some((pattern, flags));
        }
        i += 1;
    }
    None
}

fn try_eval_literal(source: &str, direct: bool, strict: bool) -> Option<Vec<u8>> {
    use oxc_ast::ast::{Expression, Statement};
    use oxc_parser::Parser;
    use oxc_span::SourceType;

    if direct && strict {
        return None;
    }
    let allocator = oxc_allocator::Allocator::default();
    let parsed = Parser::new(&allocator, source, SourceType::script()).parse();
    if !parsed.diagnostics.is_empty() || parsed.program.body.len() != 1 {
        return None;
    }
    let Statement::ExpressionStatement(stmt) = &parsed.program.body[0] else {
        return None;
    };
    match &stmt.expression {
        Expression::NumericLiteral(n) => Some(encode_literal_number(n.value)),
        Expression::BooleanLiteral(b) => Some(encode_literal_bool(b.value)),
        Expression::NullLiteral(_) => Some(encode_literal_null()),
        Expression::StringLiteral(s) => {
            if parsed.program.directives.is_empty() {
                let units: Vec<u16> = s.value.encode_utf16().collect();
                Some(encode_literal_string(&units))
            } else {
                None
            }
        }
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Comprehensive KVM Ring-0 Integration Tests (Track D Verification)
// ---------------------------------------------------------------------------

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use crate::unikernel_vm::{
        PrewarmOptions, SnapshotOptions, VmRunOptions, create_snapshot, load_or_prewarm, prewarm,
        run_vm,
    };
    use kvm_ioctls::Kvm;
    use offscript_unikernel_abi::{CALL_OFFSCRIPT_RUN, STATUS_OK};
    use offscript_unikernel_vmm::RunRequest;
    use offscript_unikernel_vmm::snapshot::{MaterializedSnapshot, WarmVm};
    use std::fs;
    use std::path::PathBuf;
    use std::time::Instant;

    fn test_cache_dir() -> &'static PathBuf {
        static DIR: OnceLock<PathBuf> = OnceLock::new();
        DIR.get_or_init(|| {
            let dir = std::env::temp_dir()
                .join(format!("offscript_vm_dynamic_cache_{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).expect("create dynamic test cache dir");
            let rep = prewarm(
                &PrewarmOptions {
                    cache_dir: Some(dir.clone()),
                    unikernel_elf: None,
                },
                true,
            )
            .expect("prewarm L0 cache for Track D tests");
            eprintln!(
                "[Track D L0 prewarm] elf={} KiB runtime.cwasm={} KiB L0={} KiB zstd ({} pages) in {:.1} ms",
                rep.elf_bytes / 1024,
                rep.runtime_cwasm_bytes / 1024,
                rep.l0_snap_bytes / 1024,
                rep.l0_pages,
                rep.total_ms,
            );
            dir
        })
    }

    fn run_js_with_backend(
        js: &str,
        eval_tier0: bool,
        eval_tier_threshold: u32,
    ) -> (String, Arc<DynamicTelemetry>, offscript_unikernel_vmm::RunReport) {
        let cache = load_or_prewarm(
            &PrewarmOptions {
                cache_dir: Some(test_cache_dir().clone()),
                unikernel_elf: None,
            },
            None,
        )
        .expect("load L0 cache");

        crate::set_wat_text(false);
        let artifact = crate::units::compile_script_with_hints(
            js,
            crate::JavascriptOptions::default(),
            &crate::TypeHints::default(),
        )
        .expect("compile script unit");
        let telemetry = Arc::new(DynamicTelemetry::default());
        let unit_cwasm = precompile_dynamic_cwasm(&artifact.wasm, crate::JavascriptOptions::default(), 2 << 20, &telemetry)
            .expect("precompile unit");

        let kvm = Kvm::new().expect("open /dev/kvm");
        let mut vm = WarmVm::restore_from_layers(
            &kvm,
            &cache.kernel,
            &cache.l0_template,
            &[],
            Some(&unit_cwasm),
            [0x1234, 0x5678, 0x9abc, 0xdef0],
            1,
        )
        .expect("restore L0 VM");

        let backend = OffscriptDynamicBackend::new(DynamicBackendConfig {
            options: crate::JavascriptOptions::default(),
            gc_heap_initial_bytes: 2 << 20,
            eval_tier0,
            eval_tier_threshold,
            main_lazy_program: None,
            module_base_dir: None,
            telemetry: telemetry.clone(),
        });
        vm.set_dynamic_backend(Some(Box::new(backend)));

        let req = RunRequest {
            export_name: "wasi:cli/run@0.2.1#run",
            call_kind: CALL_OFFSCRIPT_RUN,
            gc_heap_initial_bytes: 2 << 20,
            slot3_size_bytes: 24 << 20,
            ..Default::default()
        };
        let report = vm.run_to_completion(&req).expect("run dynamic VM");
        assert_eq!(
            report.status, STATUS_OK,
            "guest failed (status={}): {}",
            report.status, report.console
        );
        (report.console.clone(), telemetry, report)
    }

    #[test]
    fn kvm_new_function_async_generator_and_syntax_error() {
        let js = r#"
const add = new Function("a", "b", "return a + b;");
const r1 = add(19, 23);
const srcOk = add.toString().includes("return a + b");

const AsyncFunction = Object.getPrototypeOf(async function(){}).constructor;
const asyncAdd = new AsyncFunction("x", "y", "return await Promise.resolve(x * y);");

const GeneratorFunction = Object.getPrototypeOf(function*(){}).constructor;
const genFn = new GeneratorFunction("n", "for (let i = 1; i <= n; i++) yield i * i;");
const squares = [...genFn(4)].join(",");

let syntaxCaught = "";
try {
    new Function("a", "return {{{");
} catch (e) {
    syntaxCaught = e.name;
}

let evalSyntaxCaught = "";
try {
    (0, eval)("if (");
} catch (e) {
    evalSyntaxCaught = e.name;
}

asyncAdd(6, 7).then(r2 => {
    console.log("func:", r1, "src:", srcOk, "async:", r2, "gen:", squares, "syn:", syntaxCaught, evalSyntaxCaught);
});
"#;
        for eval_tier0 in [false, true] {
            let (out, tel, rep) = run_js_with_backend(js, eval_tier0, 1000);
            eprintln!(
                "[new Function eval_tier0={eval_tier0}] kvm_run={} us dirty={} KiB exits={} compiles={} syn_err={} out={:?}",
                rep.kvm_run_micros,
                rep.dirty_slot3_pages * 4,
                rep.exits,
                tel.function_compiles.load(Ordering::Relaxed),
                tel.syntax_errors.load(Ordering::Relaxed),
                out
            );
            assert_eq!(out, "func: 42 src: true async: 42 gen: 1,4,9,16 syn: SyntaxError SyntaxError\n");
            assert!(tel.syntax_errors.load(Ordering::Relaxed) >= 2);
        }
    }

    #[test]
    fn kvm_indirect_direct_strict_eval_and_bounded_200_iterations() {
        let js = r#"
// 1. Indirect global eval
globalThis.gVal = 100;
const ind = (0, eval)("gVal + 23");

// 2. Direct lexical-closure eval reading & mutating local bindings
function makeClosure(start) {
    let localVar = start;
    const getter = eval("localVar += 10; () => localVar");
    localVar += 5;
    return getter();
}
const dir = makeClosure(27);

// 3. Strict-mode direct eval isolates var declarations
function strictCheck() {
    "use strict";
    eval("var leaked = 999;");
    return typeof leaked;
}
const strictRes = strictCheck();

// 4. 250 distinct dynamic eval("({x: " + i + "}).x") iterations with bounded guest memory
let sum = 0;
for (let i = 0; i < 250; i++) {
    sum += (0, eval)("({x: " + i + "}).x");
}
// Expected sum 0..249 = 249 * 250 / 2 = 31125
console.log("ind:", ind, "dir:", dir, "strict:", strictRes, "sum250:", sum);
"#;
        for eval_tier0 in [false, true] {
            let (out, tel, rep) = run_js_with_backend(js, eval_tier0, 1000);
            eprintln!(
                "[eval 250x eval_tier0={eval_tier0}] kvm_run={} us dirty={} KiB hwm={} KiB exits={} evals={} cwasm_comp={} cwasm_hit={}",
                rep.kvm_run_micros,
                rep.dirty_slot3_pages * 4,
                rep.guest_heap_hwm_bytes / 1024,
                rep.exits,
                tel.eval_compiles.load(Ordering::Relaxed),
                tel.cwasm_compiles.load(Ordering::Relaxed),
                tel.cwasm_cache_hits.load(Ordering::Relaxed),
            );
            assert_eq!(out, "ind: 123 dir: 42 strict: undefined sum250: 31125\n");
            // Verify guest physical high-watermark stays bounded well inside the 24 MiB Slot 3 budget!
            assert!(
                rep.dirty_slot3_pages * 4 < 16 * 1024,
                "dirty Slot 3 grew too large: {} KiB",
                rep.dirty_slot3_pages * 4
            );
        }
    }

    #[test]
    fn kvm_tier0_bytecode_to_hot_tier_up_native_cranelift_jit_and_lazy() {
        let cache = load_or_prewarm(
            &PrewarmOptions {
                cache_dir: Some(test_cache_dir().clone()),
                unikernel_elf: None,
            },
            None,
        )
        .expect("load L0 cache");

        // 1. Tier-0 bytecode -> Hot Tier-Up Native Cranelift JIT (`tier_threshold = 2`)
        let tiered_js = r#"
function hotAccum(n) {
    let s = 0;
    for (let i = 0; i < n; i++) {
        s += (i * 3) ^ (i >> 1);
    }
    return s;
}
function neverCalled(x) {
    return x * 12345;
}
let total = 0;
for (let k = 0; k < 10000; k++) {
    total += hotAccum(60);
}
console.log("tiered-total:", total);
"#;
        let lazy_opts = crate::lazy::LazyOptions {
            tier_threshold: Some(2),
            batch_bytes: 1,
            ..Default::default()
        };
        crate::set_wat_text(false);
        let artifact = crate::units::compile_program_lazy(
            tiered_js,
            crate::JavascriptOptions::default(),
            &lazy_opts,
        )
        .expect("compile tiered program");
        assert!(
            artifact.lazy_program.is_some(),
            "expected lazy_program from compile_program_lazy"
        );

        let telemetry = Arc::new(DynamicTelemetry::default());
        let unit_cwasm = precompile_dynamic_cwasm(&artifact.wasm, crate::JavascriptOptions::default(), 2 << 20, &telemetry)
            .expect("precompile tiered unit");

        let kvm = Kvm::new().expect("open /dev/kvm");
        let mut vm = WarmVm::restore_from_layers(
            &kvm,
            &cache.kernel,
            &cache.l0_template,
            &[],
            Some(&unit_cwasm),
            [0xaa, 0xbb, 0xcc, 0xdd],
            1,
        )
        .expect("restore L0 VM for tiered");

        let backend = OffscriptDynamicBackend::new(DynamicBackendConfig {
            options: crate::JavascriptOptions::default(),
            gc_heap_initial_bytes: 2 << 20,
            eval_tier0: true,
            eval_tier_threshold: 2,
            main_lazy_program: artifact.lazy_program.clone(),
            module_base_dir: None,
            telemetry: telemetry.clone(),
        });
        vm.set_dynamic_backend(Some(Box::new(backend)));

        let req = RunRequest {
            export_name: "wasi:cli/run@0.2.1#run",
            call_kind: CALL_OFFSCRIPT_RUN,
            gc_heap_initial_bytes: 2 << 20,
            slot3_size_bytes: 24 << 20,
            ..Default::default()
        };
        let report = vm.run_to_completion(&req).expect("run tiered VM");
        assert_eq!(report.status, STATUS_OK, "tiered guest error: {}", report.console);

        // Compute exact expected answer in Rust.
        let mut per_call: i64 = 0;
        for i in 0..60i64 {
            per_call += (i * 3) ^ (i >> 1);
        }
        let expected = format!("tiered-total: {}\n", per_call * 10_000);
        assert_eq!(report.console, expected);

        let emissions = telemetry.tier0_emissions.load(Ordering::Relaxed);
        let promotions = telemetry.tier_up_promotions.load(Ordering::Relaxed);
        let cwasm_comp = telemetry.cwasm_compiles.load(Ordering::Relaxed);
        eprintln!(
            "[Tier-0 -> Native JIT 10,000x] kvm_run={} us dirty={} KiB exits={} tier0_emissions={} tier_up_promotions={} cwasm_compiles={}",
            report.kvm_run_micros,
            report.dirty_slot3_pages * 4,
            report.exits,
            emissions,
            promotions,
            cwasm_comp,
        );
        assert_eq!(
            emissions, 1,
            "expected hotAccum to emit Tier-0 bytecode once (neverCalled stays unemitted)"
        );
        assert_eq!(
            promotions, 1,
            "expected hotAccum to tier up from Tier-0 to Native Cranelift .cwasm (promotions={promotions}, emissions={emissions})"
        );
        assert_eq!(
            report.exits, 3,
            "expected strictly 3 VMEXITs (emit_tier0 + tier-up native compile + HC_EXIT) across 10,000 calls"
        );

        // 2. `--lazy` first-call compilation (no Tier-0 interpreter, compiles on first call!)
        let lazy_js = r#"
function coldHelper(a, b) {
    return a * 100 + b;
}
function unusedHeavy() {
    let x = 0;
    for (let i = 0; i < 1000; i++) x += i;
    return x;
}
console.log("lazy-res:", coldHelper(7, 42));
"#;
        let lazy_only_opts = crate::lazy::LazyOptions {
            tier_threshold: None,
            batch_bytes: 1,
            ..Default::default()
        };
        let lazy_art = crate::units::compile_program_lazy(
            lazy_js,
            crate::JavascriptOptions::default(),
            &lazy_only_opts,
        )
        .expect("compile lazy program");
        let lazy_tel = Arc::new(DynamicTelemetry::default());
        let lazy_cwasm = precompile_dynamic_cwasm(&lazy_art.wasm, crate::JavascriptOptions::default(), 2 << 20, &lazy_tel)
            .expect("precompile lazy unit");

        let mut lazy_vm = WarmVm::restore_from_layers(
            &kvm,
            &cache.kernel,
            &cache.l0_template,
            &[],
            Some(&lazy_cwasm),
            [0x11, 0x22, 0x33, 0x44],
            2,
        )
        .expect("restore L0 VM for lazy");
        lazy_vm.set_dynamic_backend(Some(Box::new(OffscriptDynamicBackend::new(
            DynamicBackendConfig {
                options: crate::JavascriptOptions::default(),
                gc_heap_initial_bytes: 2 << 20,
                eval_tier0: false,
                eval_tier_threshold: 1000,
                main_lazy_program: lazy_art.lazy_program.clone(),
                module_base_dir: None,
                telemetry: lazy_tel.clone(),
            },
        ))));
        let lazy_rep = lazy_vm.run_to_completion(&req).expect("run lazy VM");
        assert_eq!(lazy_rep.status, STATUS_OK, "lazy guest error: {}", lazy_rep.console);
        assert_eq!(lazy_rep.console, "lazy-res: 742\n");
        let demand_compiles = lazy_tel.lazy_demand_compiles.load(Ordering::Relaxed);
        eprintln!(
            "[--lazy first-call] kvm_run={} us dirty={} KiB exits={} demand_compiles={}",
            lazy_rep.kvm_run_micros,
            lazy_rep.dirty_slot3_pages * 4,
            lazy_rep.exits,
            demand_compiles,
        );
        assert!(
            demand_compiles > 0,
            "expected coldHelper to compile on first call via --lazy"
        );
    }

    #[test]
    fn kvm_es_modules_static_dynamic_import_and_json_attribute() {
        let dir = test_cache_dir().join("esm_test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        fs::write(
            dir.join("math.mjs"),
            r#"
export const FACTOR = 7;
export function mul(a, b) { return a * b; }
"#,
        )
        .unwrap();
        fs::write(
            dir.join("dep.mjs"),
            r#"
import { mul } from "./math.mjs";
export const greeting = "hello-dynamic-esm";
export function compute(x) { return mul(x, 6); }
"#,
        )
        .unwrap();
        fs::write(
            dir.join("data.json"),
            r#"{"engine": "unikernel-ring0", "version": 50}"#,
        )
        .unwrap();
        let entry = dir.join("main.mjs");
        fs::write(
            &entry,
            r#"
import { FACTOR, mul } from "./math.mjs";
const dep = await import("./dep.mjs");
const data = await import("./data.json", { with: { type: "json" } });
console.log(
    "esm:",
    mul(FACTOR, 6),
    dep.greeting,
    dep.compute(7),
    data.default.engine,
    data.default.version
);
"#,
        )
        .unwrap();

        let res = run_vm(&VmRunOptions {
            input: entry,
            mode: None,
            vm_stats: true,
            request: None,
            cache_dir: Some(test_cache_dir().clone()),
            unikernel_elf: None,
            tiered: false,
            tier_threshold: None,
            lazy: false,
            eval_tier0: None,
            module: true,
            ..Default::default()
        })
        .expect("vm run multi-file .mjs");
        eprintln!("[ES Modules + import() + JSON] {res:?}");
        assert_eq!(
            res.stdout,
            "esm: 42 hello-dynamic-esm 42 unikernel-ring0 50\n"
        );
    }

    #[test]
    fn kvm_l1_snapshot_and_reset_to_template_with_dynamic_eval_and_function() {
        let dir = test_cache_dir().join("l1_dynamic_test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let server_js = dir.join("eval_server.js");
        fs::write(
            &server_js,
            r#"
const bootAdder = new Function("a", "b", "return a + b;");
const bootVal = bootAdder(10, 5);
let reqCounter = 0;

serve((req) => {
    reqCounter += 1;
    const url = new URL(req.url);
    const expr = url.searchParams.get("expr") || "1 + 1";
    const dynamicVal = (0, eval)(expr);
    const mult = new Function("x", "return x * " + reqCounter + ";");
    return Response.json({
        boot: bootVal,
        count: reqCounter,
        evalVal: dynamicVal,
        fnVal: mult(dynamicVal),
    });
});
"#,
        )
        .unwrap();

        let snap_path = dir.join("eval_server.uksnap");
        let snap_rep = create_snapshot(&SnapshotOptions {
            input: server_js,
            output: snap_path.clone(),
            mode_js: false,
            force_http: true,
            cache_dir: Some(test_cache_dir().clone()),
            unikernel_elf: None,
        })
        .expect("create L1 snapshot with dynamic eval/Function");
        eprintln!("[L1 snapshot with dynamic] {snap_rep:?}");

        let bundle = crate::unikernel_vm::UksnapBundle::read_from_file(&snap_path).unwrap();
        let cache = load_or_prewarm(
            &PrewarmOptions {
                cache_dir: Some(test_cache_dir().clone()),
                unikernel_elf: None,
            },
            None,
        )
        .unwrap();
        let l1_template =
            MaterializedSnapshot::from_layers(&cache.l0_layer, &[&bundle.l1_layer]).unwrap();

        let kvm = Kvm::new().unwrap();
        let mut vm = WarmVm::restore_from_layers(
            &kvm,
            &cache.kernel,
            &l1_template,
            &[],
            Some(&bundle.unit_cwasm),
            [1, 2, 3, 4],
            1,
        )
        .unwrap();
        let telemetry = Arc::new(DynamicTelemetry::default());
        vm.set_dynamic_backend(Some(Box::new(OffscriptDynamicBackend::new(
            DynamicBackendConfig {
                options: crate::JavascriptOptions::default(),
                gc_heap_initial_bytes: 2 << 20,
                eval_tier0: true,
                eval_tier_threshold: 1000,
                main_lazy_program: None,
                module_base_dir: None,
                telemetry: telemetry.clone(),
            },
        ))));

        let r1 = vm
            .serve_request(b"{\"m\":\"GET\",\"u\":\"http://127.0.0.1/?expr=20%2B1\",\"h\":[]}\n")
            .expect("L1 req 1");
        eprintln!(
            "[L1 req1] kvm_run={} us dirty={} KiB resp={}",
            r1.kvm_run_micros,
            r1.dirty_slot3_pages * 4,
            r1.response
        );
        assert!(r1.response.contains("\"boot\":15"));
        assert!(r1.response.contains("\"count\":1"));
        assert!(r1.response.contains("\"evalVal\":21"));
        assert!(r1.response.contains("\"fnVal\":21"));

        // Stateless reset back to L1 template: scrubs per-VM host dynamic state AND
        // rolls back Slot 3 (reqCounter resets back to 0!), then dynamic eval/Function
        // MUST work cleanly on request #2 with automatic canonical-name resync!
        let t_rst = Instant::now();
        let reset_pages = vm
            .reset_to_template(&l1_template, [5, 6, 7, 8])
            .expect("reset_to_template");
        let reset_us = t_rst.elapsed().as_micros();

        let r2 = vm
            .serve_request(b"{\"m\":\"GET\",\"u\":\"http://127.0.0.1/?expr=6*7\",\"h\":[]}\n")
            .expect("L1 req 2 after reset_to_template");
        eprintln!(
            "[L1 post-reset req2] reset={} us ({} pg) kvm_run={} us dirty={} KiB resp={}",
            reset_us,
            reset_pages,
            r2.kvm_run_micros,
            r2.dirty_slot3_pages * 4,
            r2.response
        );
        assert!(r2.response.contains("\"boot\":15"));
        assert!(
            r2.response.contains("\"count\":1"),
            "reqCounter must reset to 1 after stateless reset_to_template: {}",
            r2.response
        );
        assert!(r2.response.contains("\"evalVal\":42"));
        assert!(r2.response.contains("\"fnVal\":42"));
        let _ = vm.shutdown();

        // Also verify live `offscript vm serve` HTTP server with `.uksnap` + `--stateless-reset`!
        #[cfg(feature = "http")]
        {
            let rt = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .thread_stack_size(crate::GUEST_THREAD_STACK_BYTES)
                .enable_all()
                .build()
                .unwrap();
            rt.block_on(async {
                let srv = crate::unikernel_vm::serve::VmHttpServer::start(
                    &crate::unikernel_vm::serve::VmServeOptions {
                        input: snap_path.clone(),
                        listen: ([127, 0, 0, 1], 0).into(),
                        workers: 2,
                        stateless_reset: true,
                        mode_js: false,
                        cache_dir: Some(test_cache_dir().clone()),
                        unikernel_elf: None,
                        queue_capacity: 64,
                        ..Default::default()
                    },
                )
                .await
                .expect("starting VmHttpServer with dynamic eval/Function .uksnap");
                let addr = srv.address;
                let client = reqwest::Client::new();

                let h1 = client
                    .get(format!("http://{addr}/?expr=3*14"))
                    .send()
                    .await
                    .unwrap();
                assert_eq!(h1.status(), 200);
                let j1: serde_json::Value = serde_json::from_str(&h1.text().await.unwrap()).unwrap();
                assert_eq!(j1["boot"], 15);
                assert_eq!(j1["count"], 1);
                assert_eq!(j1["evalVal"], 42);
                assert_eq!(j1["fnVal"], 42);

                let h2 = client
                    .get(format!("http://{addr}/?expr=100-1"))
                    .send()
                    .await
                    .unwrap();
                assert_eq!(h2.status(), 200);
                let j2: serde_json::Value = serde_json::from_str(&h2.text().await.unwrap()).unwrap();
                assert_eq!(j2["boot"], 15);
                assert_eq!(j2["count"], 1);
                assert_eq!(j2["evalVal"], 99);
                assert_eq!(j2["fnVal"], 99);

                let stats = srv.shutdown().await.unwrap();
                eprintln!("[vm serve dynamic .uksnap + stateless-reset] {stats:?}");
                assert_eq!(stats.requests, 2);
                assert_eq!(stats.errors, 0);
                assert_eq!(stats.resets, 2);
            });
        }
    }

    #[test]
    fn unikernel_live_tier2_background_compile_multi_worker_cache_deopt_isolation_and_10k_turns() {
        let dir = test_cache_dir().join("live_tier2_unikernel_test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        fs::write(
            dir.join("render.mjs"),
            r#"
export function addPair(x, y) { return x + y; }
export function mulPair(x, y) { return x * y; }
export function subPair(x, y) { return x - y; }

export function mutatingPair(x, y, target) {
    delete target.a;
    target.extra = 999;
    Object.defineProperty(target, "after", {
        get() { return "mutated-getter"; },
        configurable: true,
    });
    return x + y;
}

export function renderVNode(vnode, opts, fn) {
    const t = vnode.a;
    const p = vnode.b;
    const c = vnode.c;
    const absent = vnode.__c;
    const nul = vnode.nul;
    const hook = opts.hook;
    let computed = fn(t, p, vnode);
    const after = vnode.after;
    if (hook !== undefined) {
        computed = hook(computed, c);
    }
    return `${computed}|${c}|${absent === undefined ? "undef" : "val:" + absent}|${nul === null ? "null" : "bad:" + nul}|${after}`;
}
"#,
        )
        .unwrap();

        let app_mjs = dir.join("app.mjs");
        fs::write(
            &app_mjs,
            r#"
import { addPair, mulPair, subPair, mutatingPair, renderVNode } from "./render.mjs";

const baseOpts = { mode: 1 };
let tenantSecret = "clean";

export default {
    fetch(req) {
        const u = new URL(req.url);
        const mode = u.searchParams.get("mode") || "warm";
        if (mode === "warm") {
            let out = "";
            for (let i = 0; i < 40; i++) {
                out = renderVNode(
                    { a: i, b: 10, c: "ok", nul: null, after: "orig" },
                    baseOpts,
                    i % 2 === 0 ? addPair : mulPair
                );
            }
            return new Response(out);
        }
        if (mode === "single") {
            return new Response(
                renderVNode({ a: 21, b: 2, c: "fast", nul: null, after: "end" }, baseOpts, mulPair)
            );
        }
        if (mode === "reorder") {
            return new Response(
                renderVNode({ after: "reo", b: 7, a: 30, c: "flip", nul: null }, baseOpts, addPair)
            );
        }
        if (mode === "delete") {
            const d = { a: 50, b: 10, c: "del", nul: null, after: "post" };
            delete d.a;
            return new Response(renderVNode(d, baseOpts, addPair));
        }
        if (mode === "getter") {
            let hits = 0;
            const g = { a: 1, b: 20, c: "get", nul: null, after: "gpost" };
            Object.defineProperty(g, "a", {
                get() { hits++; return 99; },
                configurable: true,
            });
            return new Response(renderVNode(g, baseOpts, addPair) + "|hits=" + hits);
        }
        if (mode === "mid_mutate") {
            return new Response(
                renderVNode({ a: 12, b: 30, c: "mid", nul: null, after: "orig" }, baseOpts, mutatingPair)
            );
        }
        if (mode === "third_callee") {
            return new Response(
                renderVNode({ a: 25, b: 8, c: "sub", nul: null, after: "s" }, baseOpts, subPair)
            );
        }
        if (mode === "type_error") {
            try {
                renderVNode({ a: 1, b: 2, c: "bad", nul: null, after: "b" }, baseOpts, 12345);
                return new Response("no-error");
            } catch (e) {
                return new Response("err:" + (e instanceof TypeError));
            }
        }
        if (mode === "proto_set") {
            tenantSecret = "TENANT_A_SECRET";
            Object.defineProperty(Object.prototype, "__c", {
                get() { return "from-proto"; },
                configurable: true,
            });
            return new Response(
                renderVNode({ a: 4, b: 5, c: "watched", nul: null, after: "w" }, baseOpts, addPair)
            );
        }
        if (mode === "proto_check") {
            return new Response(
                tenantSecret + ":" +
                renderVNode({ a: 4, b: 5, c: "check", nul: null, after: "k" }, baseOpts, addPair)
            );
        }
        return new Response("unknown");
    }
};
"#,
        )
        .unwrap();

        let snap_path = dir.join("app.uksnap");
        create_snapshot(&SnapshotOptions {
            input: app_mjs,
            output: snap_path.clone(),
            mode_js: false,
            force_http: true,
            cache_dir: Some(test_cache_dir().clone()),
            unikernel_elf: None,
        })
        .expect("capture L1 snapshot for ES module app");

        let bundle = crate::unikernel_vm::UksnapBundle::read_from_file(&snap_path).unwrap();
        let cache = load_or_prewarm(
            &PrewarmOptions {
                cache_dir: Some(test_cache_dir().clone()),
                unikernel_elf: None,
            },
            None,
        )
        .unwrap();
        let template =
            MaterializedSnapshot::from_layers(&cache.l0_layer, &[&bundle.l1_layer]).unwrap();
        let kvm = offscript_unikernel_vmm::ring_backend::open_kvm().unwrap();

        // Worker 0: warms on real traffic, triggers non-blocking background Tier-2 compile,
        // and installs `.cwasm` into `PML4[1..256]` `W^X` `RX`!
        let mut vm0 = WarmVm::restore_from_layers(
            &kvm,
            &cache.kernel,
            &template,
            &[],
            Some(&bundle.unit_cwasm),
            [11, 22, 33, 44],
            1,
        )
        .unwrap();
        let tel0 = Arc::new(DynamicTelemetry::default());
        vm0.set_dynamic_backend(Some(Box::new(OffscriptDynamicBackend::new(
            DynamicBackendConfig {
                options: crate::JavascriptOptions::default(),
                gc_heap_initial_bytes: bundle.meta.gc_heap_initial_bytes,
                eval_tier0: true,
                eval_tier_threshold: 1000,
                main_lazy_program: None,
                module_base_dir: Some(dir.clone()),
                telemetry: tel0.clone(),
            },
        ))));

        let warm_req = b"{\"m\":\"GET\",\"u\":\"http://127.0.0.1/?mode=warm\",\"h\":[]}\n";
        let r1 = vm0.serve_request(warm_req).expect("vm0 turn 1");
        assert!(r1.response.ends_with("390|ok|undef|null|orig"), "r1={}", r1.response);
        let r2 = vm0.serve_request(warm_req).expect("vm0 turn 2");
        assert!(r2.response.ends_with("390|ok|undef|null|orig"), "r2={}", r2.response);

        let deadline = Instant::now() + std::time::Duration::from_secs(10);
        while tel0.tier2_compiles.load(Ordering::Relaxed) == 0
            && tel0.tier2_cache_hits.load(Ordering::Relaxed) == 0
        {
            assert!(
                Instant::now() < deadline,
                "timed out waiting for host background Tier-2 .cwasm compilation"
            );
            std::thread::sleep(std::time::Duration::from_millis(15));
            let rn = vm0.serve_request(warm_req).expect("vm0 poll turn");
            assert!(rn.response.ends_with("390|ok|undef|null|orig"));
        }

        // Worker 1: warms the same function with the same shapes -> MUST hit the host
        // `BoundedArtifactCache` in 0 ms (`tier2_cache_hits >= 1`, `tier2_compiles == 0`)!
        let mut vm1 = WarmVm::restore_from_layers(
            &kvm,
            &cache.kernel,
            &template,
            &[],
            Some(&bundle.unit_cwasm),
            [55, 66, 77, 88],
            2,
        )
        .unwrap();
        let tel1 = Arc::new(DynamicTelemetry::default());
        vm1.set_dynamic_backend(Some(Box::new(OffscriptDynamicBackend::new(
            DynamicBackendConfig {
                options: crate::JavascriptOptions::default(),
                gc_heap_initial_bytes: bundle.meta.gc_heap_initial_bytes,
                eval_tier0: true,
                eval_tier_threshold: 1000,
                main_lazy_program: None,
                module_base_dir: Some(dir.clone()),
                telemetry: tel1.clone(),
            },
        ))));
        let w1_r1 = vm1.serve_request(warm_req).expect("vm1 turn 1");
        assert!(w1_r1.response.ends_with("390|ok|undef|null|orig"));
        let w1_r2 = vm1.serve_request(warm_req).expect("vm1 turn 2");
        assert!(w1_r2.response.ends_with("390|ok|undef|null|orig"));
        assert!(
            tel1.tier2_cache_hits.load(Ordering::Relaxed) >= 1,
            "expected Worker 1 to hit cached Tier-2 .cwasm in 0 ms without recompiling"
        );
        assert_eq!(
            tel1.tier2_compiles.load(Ordering::Relaxed),
            0,
            "Worker 1 must not recompile already-cached Tier-2 .cwasm"
        );
        let _ = vm1.shutdown();

        // Adversarial deopts on Worker 0's live Ring-0 Tier-2 specialized code!
        for (query, expected_suffix) in [
            ("reorder", "37|flip|undef|null|reo"),
            ("delete", "NaN|del|undef|null|post"),
            ("getter", "119|get|undef|null|gpost|hits=1"),
            ("mid_mutate", "42|mid|undef|null|mutated-getter"),
            ("third_callee", "17|sub|undef|null|s"),
            ("type_error", "err:true"),
            ("proto_set", "9|watched|val:from-proto|null|w"),
            ("proto_check", "TENANT_A_SECRET:9|check|val:from-proto|null|k"),
        ] {
            let req = format!("{{\"m\":\"GET\",\"u\":\"http://127.0.0.1/?mode={query}\",\"h\":[]}}\n");
            let rep = vm0.serve_request(req.as_bytes()).expect(query);
            assert!(
                rep.response.ends_with(expected_suffix),
                "mode={query}: expected suffix {expected_suffix:?}, got {:?}",
                rep.response
            );
        }

        // Cross-tenant / `reset_to_template` isolation check:
        // Rewinding Worker 0 to `template` MUST erase `TENANT_A_SECRET`, erase
        // `Object.prototype.__c`, scrub host `OffscriptDynamicBackend` state, and
        // rewind guest Tier-2 dispatch tables cleanly!
        vm0.reset_to_template(&template, [99, 88, 77, 66])
            .expect("reset_to_template after Tier-2 + prototype mutation");
        let clean_rep = vm0
            .serve_request(b"{\"m\":\"GET\",\"u\":\"http://127.0.0.1/?mode=proto_check\",\"h\":[]}\n")
            .expect("post-reset proto_check");
        assert!(
            clean_rep.response.ends_with("clean:9|check|undef|null|k"),
            "cross-tenant leakage after reset_to_template: {:?}",
            clean_rep.response
        );

        // Re-warm after reset (hits 0 ms host `.cwasm` cache on turn 2!) and run
        // 10,000 turns verifying 0 unbounded guest memory growth!
        let _ = vm0.serve_request(warm_req).unwrap();
        let _ = vm0.serve_request(warm_req).unwrap();
        let single_req = b"{\"m\":\"GET\",\"u\":\"http://127.0.0.1/?mode=single\",\"h\":[]}\n";
        let mut hwm_at_1000 = 0u64;
        let mut hwm_at_3000 = 0u64;
        let mut hwm_at_5000 = 0u64;
        let mut hwm_at_10000 = 0u64;
        let mut compiles_at_3000 = 0u64;
        for turn in 1..=10_000u32 {
            if matches!(turn, 1 | 1_000 | 3_000 | 5_000 | 10_000) {
                let mut collected = offscript_unikernel_vmm::snapshot::CollectedResponse::default();
                let srep = vm0
                    .serve_request_streaming(single_req, None, &mut |ev| collected.push(ev))
                    .expect("10k turn streaming check");
                let text = collected.into_string();
                assert!(
                    text.ends_with("42|fast|undef|null|end"),
                    "turn {turn}: {:?}",
                    text
                );
                match turn {
                    1_000 => hwm_at_1000 = srep.guest_heap_hwm_bytes,
                    3_000 => {
                        hwm_at_3000 = srep.guest_heap_hwm_bytes;
                        compiles_at_3000 = tel0.tier2_compiles.load(Ordering::Relaxed);
                    }
                    5_000 => hwm_at_5000 = srep.guest_heap_hwm_bytes,
                    10_000 => hwm_at_10000 = srep.guest_heap_hwm_bytes,
                    _ => {}
                }
            } else {
                let _ = vm0.serve_request(single_req).expect("10k turn loop");
            }
        }
        let compiles_at_10000 = tel0.tier2_compiles.load(Ordering::Relaxed);
        eprintln!(
            "[Ring-0 Live Tier-2 10k turns] hwm@1k={} KiB, hwm@3k={} KiB, hwm@5k={} KiB, hwm@10k={} KiB, compiles={}->{} cache_hits={}",
            hwm_at_1000 / 1024,
            hwm_at_3000 / 1024,
            hwm_at_5000 / 1024,
            hwm_at_10000 / 1024,
            compiles_at_3000,
            compiles_at_10000,
            tel0.tier2_cache_hits.load(Ordering::Relaxed),
        );
        assert_eq!(
            compiles_at_10000, compiles_at_3000,
            "Tier-2 compilations must stabilize with 0 unbounded re-compiles"
        );
        assert_eq!(
            hwm_at_10000, hwm_at_3000,
            "expected 0 B guest physical-frame HWM growth once the 2 MiB GC heap is warm (3k={} B, 5k={} B, 10k={} B)",
            hwm_at_3000, hwm_at_5000, hwm_at_10000
        );
        let _ = vm0.shutdown();
    }
}
