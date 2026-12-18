//! `#![no_std]` Ring-0 guest dynamic linker, `W^X` code loader, and Tier-0 ->
//! Native Cranelift tier-up bridge over synchronous `HC_HOST_CALL` (`0x0500..=0x05ff`).
//!
//! All parsing (`oxc`), JS->Wasm lowering (`tarnik_ast`), and Cranelift `.cwasm`
//! compilation happen on the host, or, when the VMM packed the self-hosted
//! Slot 0 `compiler.cwasm`, inside the guest with no host involvement
//! (docs/unikernel-self-hosted-compiler.md). The guest stays tiny (`< 2.0 MiB` RX `PT_LOAD`)
//! while linking units into the live `Store`, mapping dynamic `.cwasm` buffers
//! into `PML4[1..256]` with hardware `W^X` (`RW -> RX -> RO+NX`), and reclaiming
//! unreferenced dynamic instances & physical 4 KiB frames via `release_instances`.

use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::ops::Range;
use core::ptr::NonNull;
use core::ptr::read_volatile;
use offscript_unikernel_abi::{
    ControlPage, HOST_CAP_DYNAMIC, HOST_OP_DYNAMIC_COMPILE, HOST_OP_DYNAMIC_READ_CHUNK,
    HOST_OP_DYNAMIC_RELEASE, HOST_OP_DYNAMIC_SCRIPT_SOURCE, HostCallRequest, SLOT2_GPA,
    SLOT2_HOST_RESP_LEN,
};
use wasmtime::{
    AnyRef, ArrayRef, ArrayRefPre, AsContextMut, Caller, Extern, Func, Global, HeapType, I31,
    Instance, Memory, Module, Result, StorageType, Store, StructType, Table, TypedFunc, Val,
    ValType, bail, ensure, format_err,
};

use crate::UnikernelHostState;

const UNSUPPORTED: i32 = 2;

const PART_KIND: i32 = -4;
const LAZY_KIND: i32 = 10;
const LAZY_DEMAND: i32 = 2;

const REQ_SUB_COMPILE_DYNAMIC: u32 = 0;
const REQ_SUB_EMIT_TIER0: u32 = 1;
const REQ_SUB_COMPILE_LAZY: u32 = 2;
#[allow(dead_code)]
const REQ_SUB_SUBMIT_TIER2: u32 = 3;
const REQ_SUB_POLL_TIER2: u32 = 4;
const REQ_SUB_SUBMIT_SUPER_TIER2: u32 = 5;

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

const TIER2_CTRL_EXPORT: &str = "offscript.tier2.ctrl";
const TIER2_UID_EXPORT: &str = "offscript.tier2.uid";
const TIER2_ENTRY_EXPORT: &str = "offscript.tier2.entry";
const TIER2_CODE_EXPORT_PREFIX: &str = "offscript.tier2.code";
const TIER2_OWNER_IMPORT_MODULE: &str = "offscript-tier2-owner";
const TIER2_OWNER_IMPORT_PREFIX: &str = "offscript-tier2-owner-";
const TIER2_RING_CAP: u32 = 64;
const TIER2_RING_MASK: u32 = TIER2_RING_CAP - 1;
const TIER2_CTRL_HEADER_BYTES: u32 = 16;
const TIER2_RING_ENTRY_BYTES: u32 = 16;
const TIER2_CTRL_CANDS_OFFSET: u32 =
    TIER2_CTRL_HEADER_BYTES + TIER2_RING_CAP * TIER2_RING_ENTRY_BYTES;
const MAX_TIER2_VERSIONS_PER_FUNC: u8 = 2;
const MAX_UNIT_BATCH_REBUILDS: u8 = 1;
const MAX_SUPER_BATCH_ENTRIES: u32 = 256;
const MAX_SUPER_BATCH_WAVES: u8 = 2;
const SUPER_WAVE2_MIN_TURNS: u32 = 72;
const SUPER_WAVE2_QUIET_TURNS: u16 = 8;
const MAX_TIER2_REGISTERED_GUEST_UNITS: usize = 128;
const MAX_TIER2_GUEST_CODE_BYTES: usize = 2 << 20;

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

const TIER0_DEFERRED_FORWARD_FLAG: u32 = (1u32 << 31) | (1u32 << 30);

const UNIT_OVERHEAD: usize = 32 * 1024;
const RELEASE_MIN_WEIGHT: usize = 512 * 1024;
const MAX_EXPORT_CACHE: usize = 512;
const LAZY_DATA_ALIGNMENT: u32 = 256;

const FUNCTION_CODE_FIELD: usize = 1;
const CODE_TABLES: [&str; 4] = [
    "table/fs_js_code_table",
    "table/fs_scalar_code_table",
    "table/fs_typed_code_table",
    "table/fs_wide_code_table",
];

// ---------------------------------------------------------------------------
// Owned `PML4[1..256]` Dynamic `.cwasm` Code Buffer
// ---------------------------------------------------------------------------

pub(crate) struct DynamicCodeBuffer {
    ptr: *mut u8,
    len: usize,
    free_fn: fn(*mut u8, usize),
}

// Single-vCPU Ring-0 guest; Store owns DynamicGuestState exclusively.
unsafe impl Send for DynamicCodeBuffer {}

impl DynamicCodeBuffer {
    fn alloc_and_copy(
        alloc_fn: fn(usize) -> Option<*mut u8>,
        free_fn: fn(*mut u8, usize),
        bytes: &[u8],
    ) -> Result<Self> {
        ensure!(!bytes.is_empty(), "empty dynamic .cwasm");
        let ptr = (alloc_fn)(bytes.len())
            .ok_or_else(|| format_err!("OOM allocating {} B dynamic code buffer", bytes.len()))?;
        unsafe {
            core::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len());
        }
        Ok(Self {
            ptr,
            len: bytes.len(),
            free_fn,
        })
    }

    #[inline]
    fn as_non_null(&self) -> NonNull<[u8]> {
        let slice = unsafe { core::slice::from_raw_parts(self.ptr, self.len) };
        NonNull::from(slice)
    }
}

impl Drop for DynamicCodeBuffer {
    fn drop(&mut self) {
        if !self.ptr.is_null() && self.len > 0 {
            (self.free_fn)(self.ptr, self.len);
        }
    }
}

// ---------------------------------------------------------------------------
// Per-Store Guest Dynamic State
// ---------------------------------------------------------------------------

#[derive(Copy, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct SourceKey {
    h0: u64,
    h1: u64,
    plen: u32,
    blen: u32,
}

impl SourceKey {
    fn compute(kind_and_flags: i32, param_bytes: &[u8], body_bytes: &[u8]) -> Self {
        let mut h0: u64 = 0xcbf2_9ce4_8422_2325 ^ (kind_and_flags as u32 as u64);
        let mut h1: u64 = 0x8422_2325_cbf2_9ce4 ^ ((kind_and_flags as u32 as u64).rotate_left(17));
        for &b in (param_bytes.len() as u64).to_le_bytes().iter().chain(param_bytes).chain(body_bytes) {
            h0 = (h0 ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
            h1 = h1.rotate_left(5).wrapping_add(u64::from(b) ^ 0x9e37_79b9_7f4a_7c15);
        }
        Self {
            h0,
            h1,
            plen: param_bytes.len() as u32,
            blen: body_bytes.len() as u32,
        }
    }
}

#[derive(Copy, Clone)]
struct LinkedEntry {
    entry: Func,
    root: u32,
}

struct GuestReleasable {
    instance: Option<Instance>,
    #[allow(dead_code)]
    code_buf: Option<DynamicCodeBuffer>,
    root: u32,
    key: Option<SourceKey>,
    code: Range<u32>,
    data_range: Range<u32>,
    weight: usize,
    namespace: Option<(u32, u32)>,
}

#[derive(Clone, Copy)]
struct GuestTier2RawCand {
    cand_idx: u32,
    prop_base: u32,
    prop_len: u16,
    call_base: u32,
    call_len: u16,
}

struct GuestTier2Installed {
    cand_idx: u32,
    code_idx: u32,
    pub is_wide: bool,
    epoch_resets: u8,
    tier1_func: Option<Func>,
    watch_epoch: i32,
    depends_on_epoch: bool,
}

#[derive(Clone, Copy)]
struct SuperBatchInstallEntry {
    unit_uid: u64,
    cand_idx: u32,
    code_idx: u32,
    is_wide: bool,
    depends_on_epoch: bool,
}

struct GuestTier2Unit {
    unit_uid: u64,
    ctrl_addr: u32,
    instance: Instance,
    hot_set: Vec<GuestTier2RawCand>,
    rebuilds: u8,
    installed: Vec<GuestTier2Installed>,
}

pub struct DynamicGuestState {
    runtime: Option<Instance>,
    realm_caches_ready: bool,
    synced_resume_gen: u64,
    synced_name_count: u32,
    synced_last_offset: u32,
    lazy_next: u32,
    tier0_capacity: u32,
    linked: BTreeMap<SourceKey, LinkedEntry>,
    export_cache: BTreeMap<String, Extern>,
    eval_entry: Option<(Global, Func)>,
    releasable: Vec<GuestReleasable>,
    retained_code_bufs: Vec<DynamicCodeBuffer>,
    release_pending: usize,
    release_kept: usize,
    census_types: Option<Option<(StructType, StructType)>>,
    frame_type: Option<Option<StructType>>,
    /// The self-hosted Slot 0 compiler, instantiated on first use.
    compiler: Option<Box<SelfHostedCompiler>>,
    /// The WASI state of a self-hosted compiler's own store.
    compiler_wasi: Option<Box<WasiState>>,
    /// Ring-0 `/nvme` and `/tmp` ES modules already loaded into `(module_realm, key)`.
    loaded_ring0_modules: BTreeMap<(i32, String), ()>,
    /// Retained units/modules instrumented with live Tier-2 feedback rings.
    tier2_units: Vec<GuestTier2Unit>,
    /// Cached linear memory & `$fs_watch_epoch` global handles (zero export lookups per turn).
    tier2_memory: Option<Memory>,
    tier2_watch_epoch: Option<Global>,
    tier2_epoch_deps: u32,
    /// Bounded `PML4[1..256]` `W^X` `RX` code buffers backing installed Tier-2 `.cwasm`s.
    tier2_code_bufs: Vec<DynamicCodeBuffer>,
    tier2_code_bytes: usize,
    tier2_pending_jobs: u32,
    tier2_last_poll_tsc: u64,
    tier2_resume_gen: u64,
    tier2_turns_since_reset: u32,
    tier2_disabled: bool,
    pub tier2_super_waves: u8,
    pub tier2_super_in_flight: bool,
    pub tier2_super_dirty: bool,
    pub tier2_quiet_turns: u16,
}

impl Default for DynamicGuestState {
    fn default() -> Self {
        Self {
            runtime: None,
            realm_caches_ready: false,
            synced_resume_gen: u64::MAX,
            synced_name_count: 0,
            synced_last_offset: 0,
            lazy_next: 0,
            tier0_capacity: 0,
            linked: BTreeMap::new(),
            export_cache: BTreeMap::new(),
            eval_entry: None,
            releasable: Vec::new(),
            retained_code_bufs: Vec::new(),
            release_pending: 0,
            release_kept: 0,
            census_types: None,
            frame_type: None,
            compiler: None,
            compiler_wasi: None,
            loaded_ring0_modules: BTreeMap::new(),
            tier2_units: Vec::new(),
            tier2_memory: None,
            tier2_watch_epoch: None,
            tier2_epoch_deps: 0,
            tier2_code_bufs: Vec::new(),
            tier2_code_bytes: 0,
            tier2_pending_jobs: 0,
            tier2_last_poll_tsc: 0,
            tier2_resume_gen: u64::MAX,
            tier2_turns_since_reset: 0,
            tier2_disabled: false,
            tier2_super_waves: 0,
            tier2_super_in_flight: false,
            tier2_super_dirty: false,
            tier2_quiet_turns: 0,
        }
    }
}

// ---------------------------------------------------------------------------
// Installation Hook (`global/fs_dynamic_compiler`)
// ---------------------------------------------------------------------------

/// Install `$fs_dynamic_compiler` on `runtime` if exported and `HOST_CAP_DYNAMIC`
/// is enabled. Safe to call inside `L0` before `fs_runtime_start` so every
/// `L0`-restored tenant VM already has dynamic compilation active at 0 setup cost.
pub fn enable_dynamic(store: &mut Store<UnikernelHostState>, runtime: &Instance) -> Result<()> {
    if !dynamic_enabled(store.data()) {
        return Ok(());
    }
    let Some(global) = runtime.get_global(&mut *store, "global/fs_dynamic_compiler") else {
        return Ok(());
    };
    if matches!(global.get(&mut *store), Val::FuncRef(Some(_))) {
        return Ok(());
    }
    store.data_mut().dynamic.runtime = Some(*runtime);
    let compiler = Func::wrap(
        &mut *store,
        |mut caller: Caller<'_, UnikernelHostState>,
         kind: i32,
         at: i32,
         parameters: i32,
         body: i32|
         -> Result<Option<Func>> {
            match handle_dynamic_callback(&mut caller, kind, at, parameters, body) {
                Ok(entry) => Ok(Some(entry)),
                Err(GuestFailure::Report(code)) => {
                    let rt = caller.data().dynamic.runtime;
                    if let Some(rt) = rt {
                        if let Some(err_g) = rt.get_global(&mut caller, "global/fs_dynamic_error") {
                            let _ = err_g.set(&mut caller, Val::I32(code));
                        }
                    }
                    Ok(None)
                }
                Err(GuestFailure::Trap(e)) => Err(e),
            }
        },
    );
    global.set(&mut *store, Val::FuncRef(Some(compiler)))?;
    Ok(())
}

enum GuestFailure {
    Report(i32),
    Trap(wasmtime::Error),
}

impl From<wasmtime::Error> for GuestFailure {
    fn from(e: wasmtime::Error) -> Self {
        Self::Trap(e)
    }
}

impl From<wasmtime::MemoryAccessError> for GuestFailure {
    fn from(e: wasmtime::MemoryAccessError) -> Self {
        Self::Trap(e.into())
    }
}

// ---------------------------------------------------------------------------
// Runtime Global / Memory Helpers
// ---------------------------------------------------------------------------

#[inline]
fn read_u32_le(data: &[u8], at: usize) -> Result<u32> {
    let slice = data
        .get(at..at + 4)
        .ok_or_else(|| format_err!("memory u32 out of bounds at {at}"))?;
    Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn global_i32(caller: &mut Caller<'_, UnikernelHostState>, rt: Instance, name: &str) -> Result<i32> {
    rt.get_global(&mut *caller, name)
        .ok_or_else(|| format_err!("missing runtime global {name}"))?
        .get(&mut *caller)
        .i32()
        .ok_or_else(|| format_err!("runtime global {name} is not i32"))
}

fn set_global_i32(
    caller: &mut Caller<'_, UnikernelHostState>,
    rt: Instance,
    name: &str,
    val: u32,
) -> Result<()> {
    rt.get_global(&mut *caller, name)
        .ok_or_else(|| format_err!("missing runtime global {name}"))?
        .set(&mut *caller, Val::I32(val as i32))
}

fn arena_bounds(caller: &mut Caller<'_, UnikernelHostState>, rt: Instance) -> Result<(u32, u32)> {
    Ok((
        global_i32(caller, rt, "global/fs_arena_start")? as u32,
        global_i32(caller, rt, "global/fs_arena_end")? as u32,
    ))
}

fn set_arena(
    caller: &mut Caller<'_, UnikernelHostState>,
    rt: Instance,
    start: u32,
    end: u32,
) -> Result<()> {
    set_global_i32(caller, rt, "global/fs_arena_start", start)?;
    set_global_i32(caller, rt, "global/fs_arena_end", end)
}

fn grow_arena_fresh(
    caller: &mut Caller<'_, UnikernelHostState>,
    rt: Instance,
    memory: Memory,
    bytes: usize,
) -> Result<u32> {
    let (start, end) = arena_bounds(caller, rt)?;
    if start != 0 && (end.saturating_sub(start) as usize) >= bytes {
        return Ok(start);
    }
    let pages = bytes.div_ceil(65_536).max(1) as u64;
    let prev = memory.grow(&mut *caller, pages)?;
    let new_start = u32::try_from(prev * 65_536).map_err(|_| format_err!("arena overflow"))?;
    let new_end =
        u32::try_from((prev + pages) * 65_536).map_err(|_| format_err!("arena overflow"))?;
    set_arena(caller, rt, new_start, new_end)?;
    Ok(new_start)
}

fn unit_arena(
    caller: &mut Caller<'_, UnikernelHostState>,
    rt: Instance,
    memory: Memory,
    bytes: usize,
) -> Result<u32> {
    let (start, end) = arena_bounds(caller, rt)?;
    if start != 0
        && (end as usize) < (start as usize).saturating_add(bytes)
        && u64::from(end) == memory.data_size(&*caller) as u64
    {
        let extra = (start as usize + bytes - end as usize).div_ceil(65_536) as u64;
        let extended = u32::try_from(u64::from(end) + extra * 65_536)
            .map_err(|_| format_err!("arena overflow"))?;
        memory.grow(&mut *caller, extra)?;
        set_arena(caller, rt, start, extended)?;
        return Ok(start);
    }
    grow_arena_fresh(caller, rt, memory, bytes)
}

fn lazy_arena(
    caller: &mut Caller<'_, UnikernelHostState>,
    rt: Instance,
    memory: Memory,
    bytes: usize,
) -> Result<u32> {
    let (start, end) = arena_bounds(caller, rt)?;
    if start != 0 {
        if let Some(aligned) = start
            .checked_add(LAZY_DATA_ALIGNMENT - 1)
            .map(|v| v & !(LAZY_DATA_ALIGNMENT - 1))
        {
            if end >= aligned && (end - aligned) as usize >= bytes {
                if aligned != start {
                    set_global_i32(caller, rt, "global/fs_arena_start", aligned)?;
                }
                return Ok(aligned);
            }
        }
    }
    let pages = bytes.div_ceil(65_536).max(1) as u64;
    let prev = memory.grow(&mut *caller, pages)?;
    let new_start = u32::try_from(prev * 65_536).map_err(|_| format_err!("lazy arena overflow"))?;
    let new_end =
        u32::try_from((prev + pages) * 65_536).map_err(|_| format_err!("lazy arena overflow"))?;
    set_arena(caller, rt, new_start, new_end)?;
    Ok(new_start)
}

fn allocate_arena(
    caller: &mut Caller<'_, UnikernelHostState>,
    rt: Instance,
    memory: Memory,
    bytes: usize,
) -> Result<u32> {
    let start = grow_arena_fresh(caller, rt, memory, bytes)?;
    let (_, end) = arena_bounds(caller, rt)?;
    let next = start
        .checked_add(((bytes as u32).wrapping_add(3)) & !3)
        .ok_or_else(|| format_err!("arena bump overflow"))?;
    set_arena(caller, rt, next, end)?;
    Ok(start)
}

// ---------------------------------------------------------------------------
// Canonical Name Table (`UnitNames` + `UnitIndex`)
// ---------------------------------------------------------------------------

#[inline]
fn fnv_utf16(bytes: &[u8]) -> u32 {
    bytes.chunks_exact(2).fold(0x811c_9dc5_u32, |hash, pair| {
        let unit = u16::from_le_bytes([pair[0], pair[1]]);
        (hash ^ u32::from(unit)).wrapping_mul(16_777_619)
    })
}

#[inline]
fn index_slot(hash: u32, capacity: usize) -> usize {
    ((u64::from(hash) * capacity as u64) >> 32) as usize
}

fn name_table(
    caller: &mut Caller<'_, UnikernelHostState>,
    rt: Instance,
    memory: Memory,
) -> Result<(u32, u32)> {
    let table = global_i32(caller, rt, "global/fs_unit_names")? as u32;
    if table == 0 {
        return Ok((0, 0));
    }
    let count = read_u32_le(memory.data(&*caller), table as usize)?;
    Ok((table, count))
}

fn insert_name_entry(
    data: &mut [u8],
    index: usize,
    slots: usize,
    offset: u32,
    u16_len: u32,
    hash: u32,
) -> Result<()> {
    let mut slot = index_slot(hash, slots);
    for _ in 0..slots {
        let at = index + slot * 8;
        let entry = data
            .get_mut(at..at + 8)
            .ok_or_else(|| format_err!("unit name index out of bounds"))?;
        if entry[..4] == [0; 4] {
            entry[..4].copy_from_slice(&offset.to_le_bytes());
            entry[4..].copy_from_slice(&u16_len.to_le_bytes());
            return Ok(());
        }
        slot = if slot + 1 == slots { 0 } else { slot + 1 };
    }
    bail!("unit name index full")
}

fn register_names(
    caller: &mut Caller<'_, UnikernelHostState>,
    rt: Instance,
    memory: Memory,
    names: &[(u32, &[u8])],
) -> Result<()> {
    if names.is_empty() {
        return Ok(());
    }
    let (table_u32, first_u32) = name_table(caller, rt, memory)?;
    let (mut table, first) = (table_u32 as usize, first_u32 as usize);
    let count = first + names.len();
    if global_i32(caller, rt, "global/fs_unit_data_start")? == 0 {
        set_global_i32(caller, rt, "global/fs_unit_data_start", names[0].0)?;
    }
    if first != 0 {
        let last = read_u32_le(memory.data(&*caller), table + 4 + (first - 1) * 8)?;
        ensure!(
            names.iter().all(|&(offset, _)| offset > last),
            "dynamic unit names out of order"
        );
    }
    let capacity = global_i32(caller, rt, "global/fs_unit_names_capacity")? as usize;
    if table == 0 || capacity < count {
        let new_cap = (count * 2).max(64);
        let moved = allocate_arena(caller, rt, memory, 4 + new_cap * 8)? as usize;
        set_global_i32(caller, rt, "global/fs_unit_names_capacity", new_cap as u32)?;
        if first != 0 {
            let data = memory.data_mut(&mut *caller);
            ensure!(
                table + 4 + first * 8 <= data.len() && moved + 4 + first * 8 <= data.len(),
                "name table copy out of bounds"
            );
            data.copy_within(table + 4..table + 4 + first * 8, moved + 4);
        }
        set_global_i32(caller, rt, "global/fs_unit_names", moved as u32)?;
        table = moved;
    }
    {
        let data = memory.data_mut(&mut *caller);
        let entries = data
            .get_mut(table + 4 + first * 8..table + 4 + count * 8)
            .ok_or_else(|| format_err!("name table write out of bounds"))?;
        for (entry, &(offset, bytes)) in entries.chunks_exact_mut(8).zip(names.iter()) {
            entry[..4].copy_from_slice(&offset.to_le_bytes());
            entry[4..].copy_from_slice(&(bytes.len() as u32 / 2).to_le_bytes());
        }
        data.get_mut(table..table + 4)
            .ok_or_else(|| format_err!("name table count out of bounds"))?
            .copy_from_slice(&(count as u32).to_le_bytes());
    }

    let size = global_i32(caller, rt, "global/fs_unit_index_size")? as usize;
    if size == 0 && global_i32(caller, rt, "global/fs_string_index_size")? == 0 {
        return Ok(());
    }
    let indexed = global_i32(caller, rt, "global/fs_unit_index_count")? as usize;
    if indexed != 0 && indexed == first && (count * 2) <= size {
        let index = global_i32(caller, rt, "global/fs_unit_index_offset")? as usize;
        let data = memory.data_mut(&mut *caller);
        for &(offset, bytes) in names {
            insert_name_entry(
                data,
                index,
                size,
                offset,
                (bytes.len() / 2) as u32,
                fnv_utf16(bytes),
            )?;
        }
    } else {
        let slots = count * 4;
        let index = allocate_arena(caller, rt, memory, slots * 8)? as usize;
        memory
            .data_mut(&mut *caller)
            .get_mut(index..index + slots * 8)
            .ok_or_else(|| format_err!("name index zero out of bounds"))?
            .fill(0);
        set_global_i32(caller, rt, "global/fs_unit_index_offset", index as u32)?;
        set_global_i32(caller, rt, "global/fs_unit_index_size", slots as u32)?;
        let data = memory.data_mut(&mut *caller);
        for i in 0..first {
            let offset = read_u32_le(data, table + 4 + i * 8)?;
            let u16_len = read_u32_le(data, table + 8 + i * 8)?;
            let start = offset as usize;
            let end = start + (u16_len as usize) * 2;
            let bytes = data
                .get(start..end)
                .ok_or_else(|| format_err!("existing canonical name out of bounds"))?;
            let hash = fnv_utf16(bytes);
            insert_name_entry(data, index, slots, offset, u16_len, hash)?;
        }
        for &(offset, bytes) in names {
            insert_name_entry(
                data,
                index,
                slots,
                offset,
                (bytes.len() / 2) as u32,
                fnv_utf16(bytes),
            )?;
        }
    }
    set_global_i32(caller, rt, "global/fs_unit_index_count", count as u32)?;
    Ok(())
}

/// Append canonical name sync header into `buf`.
fn append_names_sync(
    caller: &mut Caller<'_, UnikernelHostState>,
    rt: Instance,
    memory: Memory,
    force_full: bool,
    buf: &mut Vec<u8>,
) -> Result<(u32, u32)> {
    let resume_gen = unsafe {
        let ctrl = SLOT2_GPA as *const ControlPage;
        read_volatile(&raw const (*ctrl).resume_generation)
    };
    let (synced_count, synced_last) = {
        let st = &mut caller.data_mut().dynamic;
        if st.synced_resume_gen != resume_gen {
            st.synced_resume_gen = resume_gen;
            st.synced_name_count = 0;
            st.synced_last_offset = 0;
            st.loaded_ring0_modules.clear();
        }
        (st.synced_name_count, st.synced_last_offset)
    };

    let (table, count) = name_table(caller, rt, memory)?;
    let data = memory.data(&*caller);
    let last_offset = if count == 0 {
        0
    } else {
        read_u32_le(data, table as usize + 4 + (count as usize - 1) * 8)?
    };

    let (mode, expected_host_count, from): (u8, u32, usize) = if force_full {
        (2, 0, 0)
    } else if count == synced_count
        && (count == 0
            || read_u32_le(data, table as usize + 4 + (count as usize - 1) * 8)? == synced_last)
    {
        (0, synced_count, count as usize)
    } else if count > synced_count
        && (synced_count == 0
            || read_u32_le(data, table as usize + 4 + (synced_count as usize - 1) * 8)?
                == synced_last)
    {
        (1, synced_count, synced_count as usize)
    } else {
        (2, 0, 0)
    };

    let delta = count as usize - from;
    buf.extend_from_slice(&expected_host_count.to_le_bytes());
    buf.push(mode);
    buf.extend_from_slice(&(delta as u32).to_le_bytes());
    for i in from..count as usize {
        let offset = read_u32_le(data, table as usize + 4 + i * 8)?;
        let u16_len = read_u32_le(data, table as usize + 8 + i * 8)? as usize;
        let byte_len = u16_len * 2;
        let bytes = data
            .get(offset as usize..offset as usize + byte_len)
            .ok_or_else(|| format_err!("canonical name bytes out of bounds"))?;
        buf.extend_from_slice(&offset.to_le_bytes());
        buf.extend_from_slice(&(byte_len as u32).to_le_bytes());
        buf.extend_from_slice(bytes);
    }
    Ok((count, last_offset))
}

// ---------------------------------------------------------------------------
// Host RPC with Automatic Chunked Transfer for > 1 MiB Responses
// ---------------------------------------------------------------------------

fn host_dynamic_rpc(
    caller: &mut Caller<'_, UnikernelHostState>,
    sub_kind: u32,
    arg0: u64,
    arg1: u64,
    arg2: u64,
    req_buf: &[u8],
) -> Result<Vec<u8>> {
    if self_hosted_compiler_present() {
        let (status, response) =
            self_hosted_call(caller, HOST_OP_DYNAMIC_COMPILE, sub_kind, [arg0, arg1, arg2], req_buf)?;
        ensure!(status >= 0, "self-hosted dynamic compiler failed with status {status}");
        return Ok(response);
    }
    let host_call = caller.data().callbacks.host_call;
    let req = HostCallRequest {
        op: HOST_OP_DYNAMIC_COMPILE,
        flags: sub_kind,
        arg0,
        arg1,
        arg2,
        req_gpa: if req_buf.is_empty() {
            0
        } else {
            req_buf.as_ptr() as u64
        },
        req_len: req_buf.len() as u32,
        _pad: 0,
    };
    let (resp, first_chunk) = (host_call)(&req);
    if resp.status < 0 {
        bail!("dynamic compiler host call failed with status {}", resp.status);
    }
    if resp.status == 0 {
        return Ok(first_chunk.to_vec());
    }
    // Chunked transfer (`status == 1`, `out0 = total_bytes`, `out1 = transfer_id`).
    let total_bytes = resp.out0 as usize;
    let transfer_id = resp.out1;
    let max_chunk =
        (SLOT2_HOST_RESP_LEN as usize).saturating_sub(core::mem::size_of::<offscript_unikernel_abi::HostCallResponse>());
    let mut out = Vec::with_capacity(total_bytes);
    out.extend_from_slice(first_chunk);
    while out.len() < total_bytes {
        let want = (total_bytes - out.len()).min(max_chunk);
        let chunk_req = HostCallRequest {
            op: HOST_OP_DYNAMIC_READ_CHUNK,
            flags: 0,
            arg0: transfer_id,
            arg1: out.len() as u64,
            arg2: want as u64,
            req_gpa: 0,
            req_len: 0,
            _pad: 0,
        };
        let (cresp, chunk) = (host_call)(&chunk_req);
        ensure!(
            cresp.status >= 0 && !chunk.is_empty(),
            "dynamic chunk read failed (status={}, got={})",
            cresp.status,
            chunk.len()
        );
        out.extend_from_slice(chunk);
    }
    Ok(out)
}

fn notify_host_retire_namespace(caller: &mut Caller<'_, UnikernelHostState>, base: u32) {
    if self_hosted_compiler_present() {
        // Only an instantiated compiler holds namespaces to retire.
        if caller.data().dynamic.compiler.is_some() {
            let _ = self_hosted_call(caller, HOST_OP_DYNAMIC_RELEASE, 0, [1, u64::from(base), 0], &[]);
        }
        return;
    }
    let host_call = caller.data().callbacks.host_call;
    let req = HostCallRequest {
        op: HOST_OP_DYNAMIC_RELEASE,
        flags: 0,
        arg0: 1,
        arg1: u64::from(base),
        arg2: 0,
        req_gpa: 0,
        req_len: 0,
        _pad: 0,
    };
    let _ = (host_call)(&req);
}

// ---------------------------------------------------------------------------
// Self-Hosted Slot 0 `compiler.cwasm` (0 `HC_HOST_CALL`s, 0 `VMEXIT`s)
// ---------------------------------------------------------------------------

/// Where the VMM packed the self-hosted compiler when it does not populate
/// `ControlPage::compiler_cwasm_{gpa,len}`: it finds this `.rodata` record in
/// Slot 0 by its magic and patches it (`offscript_unikernel_vmm::dynamic_host`).
/// Slot 0 is read-only to the guest, so reading it dirties no page.
#[repr(C, align(64))]
pub struct SelfHostedCompilerRecord {
    pub magic: [u8; 16],
    pub compiler_gpa: u64,
    pub compiler_len: u64,
    pub reserved: [u64; 4],
}

/// `offscript_unikernel_vmm::dynamic_host::COMPILER_RECORD_MAGIC`.
pub const COMPILER_RECORD_MAGIC: [u8; 16] = *b"FSBM4\x00COMPILER\x01\x00";

#[used]
#[unsafe(no_mangle)]
pub static OFFSCRIPT_SELF_HOSTED_COMPILER: SelfHostedCompilerRecord = SelfHostedCompilerRecord {
    magic: COMPILER_RECORD_MAGIC,
    compiler_gpa: 0,
    compiler_len: 0,
    reserved: [0; 4],
};

/// Magic of the runtime seed the VMM packs on the next page after
/// `compiler.cwasm`: `magic, manifest_len: u32, wasm_len: u32`, the host's
/// stored script runtime manifest, then its Wasm.
const RUNTIME_SEED_MAGIC: [u8; 8] = *b"FSRSEED1";
/// Magic of the lazy-descriptor trailer the VMM appends to a Slot 1 unit:
/// `descriptors, descriptors_len: u64, magic`.
const LAZY_TRAILER_MAGIC: [u8; 8] = *b"FSLAZYD1";

/// `compiler_init` `guest_flags` (crates/unikernel-compiler-wasm).
const COMPILER_LEGACY_GC_LAYOUT: u32 = 1 << 0;
const COMPILER_NO_INLINING: u32 = 1 << 1;
const COMPILER_LEGACY_LINEAR_MEMORY: u32 = 1 << 2;

const WASI_ESUCCESS: i32 = 0;
const WASI_EBADF: i32 = 8;
const WASI_ENOSYS: i32 = 52;
/// The last bytes the compiler wrote to stderr, for error reports.
const STDERR_TAIL: usize = 2048;

#[inline]
fn ctrl_u64(field: *const u64) -> u64 {
    unsafe { read_volatile(field) }
}

/// The Slot 0 `compiler.cwasm` (`gpa`, `len`), if the VMM packed one.
fn compiler_slot0() -> Option<(u64, u64)> {
    let ctrl = SLOT2_GPA as *const ControlPage;
    let (gpa, len) = unsafe {
        (
            ctrl_u64(&raw const (*ctrl).compiler_cwasm_gpa),
            ctrl_u64(&raw const (*ctrl).compiler_cwasm_len),
        )
    };
    if gpa != 0 && len != 0 {
        return Some((gpa, len));
    }
    let record = &raw const OFFSCRIPT_SELF_HOSTED_COMPILER;
    let (gpa, len) = unsafe {
        (
            ctrl_u64(&raw const (*record).compiler_gpa),
            ctrl_u64(&raw const (*record).compiler_len),
        )
    };
    (gpa != 0 && len != 0).then_some((gpa, len))
}

/// Dynamic compilation is served inside the guest (no host involvement).
pub fn self_hosted_compiler_present() -> bool {
    compiler_slot0().is_some()
}

#[inline]
fn dynamic_enabled(state: &UnikernelHostState) -> bool {
    (state.host_cap_flags & HOST_CAP_DYNAMIC) != 0 || self_hosted_compiler_present()
}

/// A guest-physical read-only slice (Slot 0 / Slot 1 are identity-mapped).
unsafe fn guest_slice<'a>(gpa: u64, len: u64) -> &'a [u8] {
    unsafe { core::slice::from_raw_parts(gpa as *const u8, len as usize) }
}

/// The instantiated compiler: its own `Store` (so no `Caller` borrow of the
/// tenant's store is held while it runs, and Wasm stack limits start afresh)
/// sharing the tenant's `Engine`. It has no GC types, so it never claims the
/// fixed GC heap. Lives in Slot 3 with the tenant: snapshots and
/// `reset_to_template` restore it in lockstep with the guest's own state.
pub(crate) struct SelfHostedCompiler {
    store: Store<UnikernelHostState>,
    memory: Memory,
    alloc: TypedFunc<u32, u32>,
    free: TypedFunc<(u32, u32), ()>,
    compile: TypedFunc<(u32, u32), u64>,
    status: TypedFunc<(), i32>,
    request: (u32, u32),
    stats: SelfHostedStats,
}

/// Counters of the self-hosted compiler, for telemetry and tests.
#[derive(Copy, Clone, Default, Debug)]
pub struct SelfHostedStats {
    pub instantiate_cycles: u64,
    pub compile_calls: u64,
    pub compile_cycles: u64,
    pub last_compile_cycles: u64,
    pub memory_bytes: u64,
}

struct WasiState {
    tsc_khz: u64,
    wall_clock_ns: u64,
    boot_tsc: u64,
    rng: u64,
    stderr: Vec<u8>,
}

impl SelfHostedCompiler {
    fn instantiate(caller: &mut Caller<'_, UnikernelHostState>) -> Result<Box<Self>> {
        let (gpa, len) = compiler_slot0().ok_or_else(|| format_err!("no self-hosted compiler"))?;
        let read_tsc = caller.data().callbacks.read_tsc;
        let start = read_tsc();
        let engine = caller.engine().clone();
        let module = unsafe { Module::deserialize_raw(&engine, NonNull::from(guest_slice(gpa, len)))? };
        let ctrl = unsafe { &*(SLOT2_GPA as *const ControlPage) };
        let callbacks = caller.data().callbacks;
        let mut state = UnikernelHostState::from_control(ctrl, callbacks);
        state.host_cap_flags = 0;
        let mut store = Store::new(&engine, state);
        let wasi = WasiState {
            tsc_khz: ctrl_u64(&raw const ctrl.tsc_khz).max(1),
            wall_clock_ns: ctrl_u64(&raw const ctrl.wall_clock_ns),
            boot_tsc: start,
            rng: start | 1,
            stderr: Vec::new(),
        };
        store.data_mut().dynamic.compiler_wasi = Some(Box::new(wasi));
        let mut imports = Vec::new();
        for import in module.imports() {
            let wasmtime::ExternType::Func(ty) = import.ty() else {
                bail!("compiler.cwasm import {}::{} is not a function", import.module(), import.name());
            };
            ensure!(
                import.module() == "wasi_snapshot_preview1",
                "compiler.cwasm imports {}::{}",
                import.module(),
                import.name()
            );
            let call = WasiCall::from_name(import.name());
            let func = Func::new(&mut store, ty, move |mut caller, params, results| {
                let errno = wasi_call(&mut caller, call, params)?;
                if let Some(result) = results.first_mut() {
                    *result = Val::I32(errno);
                }
                Ok(())
            });
            imports.push(Extern::Func(func));
        }
        let instance = Instance::new(&mut store, &module, &imports)?;
        let memory = instance
            .get_memory(&mut store, "memory")
            .ok_or_else(|| format_err!("compiler.cwasm exports no memory"))?;
        let init = instance.get_typed_func::<(u64, u32, u32), i32>(&mut store, "compiler_init")?;
        let flags = unsafe { read_volatile(&raw const ctrl.flags) };
        let mut guest_flags = 0;
        if flags & offscript_unikernel_abi::FLAG_LEGACY_GC_LAYOUT != 0 {
            guest_flags |= COMPILER_LEGACY_GC_LAYOUT;
        }
        if flags & offscript_unikernel_abi::FLAG_NO_INLINING != 0 {
            guest_flags |= COMPILER_NO_INLINING;
        }
        if flags & offscript_unikernel_abi::FLAG_LEGACY_LINEAR_MEMORY != 0 {
            guest_flags |= COMPILER_LEGACY_LINEAR_MEMORY;
        }
        let gc_bytes = match ctrl_u64(&raw const ctrl.gc_heap_initial_bytes) {
            0 => 512 << 10,
            bytes => bytes,
        };
        ensure!(init.call(&mut store, (gc_bytes, guest_flags, 0))? == 0, "compiler_init failed");
        let mut compiler = Box::new(Self {
            alloc: instance.get_typed_func(&mut store, "compiler_alloc")?,
            free: instance.get_typed_func(&mut store, "compiler_free")?,
            compile: instance.get_typed_func(&mut store, "compiler_compile")?,
            status: instance.get_typed_func(&mut store, "compiler_status")?,
            store,
            memory,
            request: (0, 0),
            stats: SelfHostedStats::default(),
        });

        // The host's own build of the runtime the guest runs, so the compiler
        // never rebuilds it (`compiler_seed_runtime`). Supports both:
        // 1. Bare-metal `pack_compiler_with_seed` trailing `[seed][len: u64][RUNTIME_SEED_MAGIC]`
        //    inside `compiler_cwasm_gpa..compiler_cwasm_gpa+len`, and
        // 2. VMM `with_self_hosted_compiler` page-aligned seed at `(gpa + len + 0xfff) & !0xfff`.
        let compiler_blob = unsafe { guest_slice(gpa, len) };
        let inline_seed = if compiler_blob.len() >= 32
            && compiler_blob[compiler_blob.len() - 8..] == RUNTIME_SEED_MAGIC
        {
            let tail = &compiler_blob[compiler_blob.len() - 16..compiler_blob.len() - 8];
            let seed_len = u64::from_le_bytes(tail.try_into().unwrap()) as usize;
            let body = &compiler_blob[..compiler_blob.len() - 16];
            body.len()
                .checked_sub(seed_len)
                .map(|at| &body[at..])
                .filter(|s| s.len() >= 16 && s[..8] == RUNTIME_SEED_MAGIC)
        } else {
            None
        };
        let seed_slice: Option<&[u8]> = if let Some(s) = inline_seed {
            Some(s)
        } else {
            let seed_gpa = (gpa + len + 0xfff) & !0xfff;
            let seed_header = unsafe { guest_slice(seed_gpa, 16) };
            if seed_header[..8] == RUNTIME_SEED_MAGIC {
                let mlen = read_u32_le(seed_header, 8)? as u64;
                let wlen = read_u32_le(seed_header, 12)? as u64;
                Some(unsafe { guest_slice(seed_gpa, 16 + mlen + wlen) })
            } else {
                None
            }
        };
        if let Some(seed_bytes) = seed_slice {
            let manifest_len = read_u32_le(seed_bytes, 8)? as usize;
            let wasm_len = read_u32_le(seed_bytes, 12)? as usize;
            ensure!(
                16 + manifest_len + wasm_len <= seed_bytes.len(),
                "truncated runtime seed"
            );
            let manifest = compiler.copy_in(&seed_bytes[16..16 + manifest_len])?;
            let wasm =
                compiler.copy_in(&seed_bytes[16 + manifest_len..16 + manifest_len + wasm_len])?;
            let seed = instance
                .get_typed_func::<(u32, u32, u32, u32), i32>(&mut compiler.store, "compiler_seed_runtime")?;
            let rc = seed.call(&mut compiler.store, (manifest, manifest_len as u32, wasm, wasm_len as u32))?;
            ensure!(rc == 0, "compiler_seed_runtime failed: {}", compiler.stderr_tail());
        }

        // The tenant's lazy program descriptors, appended to its Slot 1 unit.
        if let Some(descriptors) = slot1_lazy_descriptors() {
            let ptr = compiler.copy_in(descriptors)?;
            let set = instance
                .get_typed_func::<(u32, u32), i32>(&mut compiler.store, "compiler_set_lazy_descriptors")?;
            let rc = set.call(&mut compiler.store, (ptr, descriptors.len() as u32))?;
            compiler.free.call(&mut compiler.store, (ptr, descriptors.len() as u32))?;
            ensure!(rc == 0, "compiler_set_lazy_descriptors failed: {}", compiler.stderr_tail());
        }
        compiler.stats.instantiate_cycles = read_tsc().wrapping_sub(start);
        compiler.stats.memory_bytes = compiler.memory.data_size(&compiler.store) as u64;
        Ok(compiler)
    }

    /// Copy `bytes` into a fresh `compiler_alloc` buffer.
    fn copy_in(&mut self, bytes: &[u8]) -> Result<u32> {
        let ptr = self.alloc.call(&mut self.store, bytes.len() as u32)?;
        ensure!(ptr != 0 || bytes.is_empty(), "compiler_alloc({}) failed", bytes.len());
        self.memory.write(&mut self.store, ptr as usize, bytes)?;
        Ok(ptr)
    }

    fn stderr_tail(&self) -> String {
        self.store
            .data()
            .dynamic
            .compiler_wasi
            .as_ref()
            .map(|wasi| String::from_utf8_lossy(&wasi.stderr).into_owned())
            .unwrap_or_default()
    }

    /// One `HOST_OP_DYNAMIC_*` request, served by `compiler_compile`.
    fn call(&mut self, op: u32, flags: u32, args: [u64; 3], payload: &[u8]) -> Result<(i32, Vec<u8>)> {
        let len = 32 + payload.len();
        if (self.request.1 as usize) < len {
            if self.request.0 != 0 {
                self.free.call(&mut self.store, self.request)?;
            }
            let capacity = len.next_power_of_two().max(4096) as u32;
            let ptr = self.alloc.call(&mut self.store, capacity)?;
            ensure!(ptr != 0, "compiler_alloc({capacity}) failed");
            self.request = (ptr, capacity);
        }
        let at = self.request.0 as usize;
        {
            let data = self.memory.data_mut(&mut self.store);
            let header = &mut data[at..at + 32];
            header[0..4].copy_from_slice(&op.to_le_bytes());
            header[4..8].copy_from_slice(&flags.to_le_bytes());
            header[8..16].copy_from_slice(&args[0].to_le_bytes());
            header[16..24].copy_from_slice(&args[1].to_le_bytes());
            header[24..32].copy_from_slice(&args[2].to_le_bytes());
            data[at + 32..at + len].copy_from_slice(payload);
        }
        let start = (self.store.data().callbacks.read_tsc)();
        let located = match self.compile.call(&mut self.store, (self.request.0, len as u32)) {
            Ok(located) => located,
            Err(error) => bail!("compiler.cwasm trapped: {error:?}\n{}", self.stderr_tail()),
        };
        let cycles = (self.store.data().callbacks.read_tsc)().wrapping_sub(start);
        self.stats.compile_calls += 1;
        self.stats.compile_cycles += cycles;
        self.stats.last_compile_cycles = cycles;
        let status = self.status.call(&mut self.store, ())?;
        let (ptr, resp_len) = ((located & 0xffff_ffff) as usize, (located >> 32) as usize);
        let response = self
            .memory
            .data(&self.store)
            .get(ptr..ptr + resp_len)
            .ok_or_else(|| format_err!("compiler.cwasm response out of bounds"))?
            .to_vec();
        self.stats.memory_bytes = self.memory.data_size(&self.store) as u64;
        Ok((status, response))
    }
}

/// The lazy descriptors appended to the tenant's Slot 1 unit, if any.
fn slot1_lazy_descriptors() -> Option<&'static [u8]> {
    let ctrl = SLOT2_GPA as *const ControlPage;
    let (gpa, len) = unsafe {
        (ctrl_u64(&raw const (*ctrl).cwasm_gpa), ctrl_u64(&raw const (*ctrl).cwasm_len))
    };
    if gpa == 0 || len < 16 {
        return None;
    }
    let image = unsafe { guest_slice(gpa, len) };
    let (rest, trailer) = image.split_at(image.len() - 16);
    if trailer[8..] != LAZY_TRAILER_MAGIC {
        return None;
    }
    let size = u64::from_le_bytes(trailer[..8].try_into().ok()?) as usize;
    rest.get(rest.len().checked_sub(size)?..)
}

/// Run `op` on the self-hosted compiler, instantiating it on first use.
fn self_hosted_call(
    caller: &mut Caller<'_, UnikernelHostState>,
    op: u32,
    flags: u32,
    args: [u64; 3],
    payload: &[u8],
) -> Result<(i32, Vec<u8>)> {
    if caller.data().dynamic.compiler.is_none() {
        let compiler = SelfHostedCompiler::instantiate(caller)?;
        caller.data_mut().dynamic.compiler = Some(compiler);
    }
    let compiler = caller.data_mut().dynamic.compiler.as_mut().unwrap();
    compiler.call(op, flags, args, payload)
}

/// Counters of the instantiated self-hosted compiler (`None` until first use).
pub fn self_hosted_stats(state: &UnikernelHostState) -> Option<SelfHostedStats> {
    state.dynamic.compiler.as_ref().map(|compiler| compiler.stats)
}

#[derive(Copy, Clone)]
enum WasiCall {
    FdWrite,
    RandomGet,
    ClockTimeGet,
    EnvironSizesGet,
    Success,
    ProcExit,
    BadFd,
    NoSys,
}

impl WasiCall {
    fn from_name(name: &str) -> Self {
        match name {
            "fd_write" => Self::FdWrite,
            "random_get" => Self::RandomGet,
            "clock_time_get" => Self::ClockTimeGet,
            "environ_sizes_get" | "args_sizes_get" => Self::EnvironSizesGet,
            "environ_get" | "args_get" | "sched_yield" => Self::Success,
            "proc_exit" => Self::ProcExit,
            name if name.starts_with("fd_") || name.starts_with("path_") => Self::BadFd,
            _ => Self::NoSys,
        }
    }
}

fn wasi_call(caller: &mut Caller<'_, UnikernelHostState>, call: WasiCall, params: &[Val]) -> Result<i32> {
    let arg = |i: usize| params.get(i).and_then(Val::i32).unwrap_or(0) as u32 as usize;
    match call {
        WasiCall::Success => Ok(WASI_ESUCCESS),
        WasiCall::BadFd => Ok(WASI_EBADF),
        WasiCall::NoSys => Ok(WASI_ENOSYS),
        WasiCall::ProcExit => bail!("compiler.cwasm exited ({})", arg(0) as i32),
        WasiCall::EnvironSizesGet => {
            let memory = caller_memory(caller)?;
            memory.write(&mut *caller, arg(0), &0u32.to_le_bytes())?;
            memory.write(&mut *caller, arg(1), &0u32.to_le_bytes())?;
            Ok(WASI_ESUCCESS)
        }
        WasiCall::ClockTimeGet => {
            let now = (caller.data().callbacks.read_tsc)();
            let wasi = caller.data().dynamic.compiler_wasi.as_ref().ok_or_else(|| format_err!("no WASI state"))?;
            let elapsed = now.wrapping_sub(wasi.boot_tsc) as u128 * 1_000_000 / wasi.tsc_khz as u128;
            // Realtime clock (0) is wall time; the others count from boot.
            let ns = if arg(0) == 0 { wasi.wall_clock_ns.wrapping_add(elapsed as u64) } else { elapsed as u64 + 1 };
            let memory = caller_memory(caller)?;
            memory.write(&mut *caller, arg(2), &ns.to_le_bytes())?;
            Ok(WASI_ESUCCESS)
        }
        WasiCall::RandomGet => {
            let memory = caller_memory(caller)?;
            let (at, len) = (arg(0), arg(1));
            let (data, state) = memory.data_and_store_mut(&mut *caller);
            let wasi = state.dynamic.compiler_wasi.as_mut().ok_or_else(|| format_err!("no WASI state"))?;
            let out = data.get_mut(at..at + len).ok_or_else(|| format_err!("random_get out of bounds"))?;
            for chunk in out.chunks_mut(8) {
                // xorshift64*: hashing seeds only, never cryptography.
                wasi.rng ^= wasi.rng << 13;
                wasi.rng ^= wasi.rng >> 7;
                wasi.rng ^= wasi.rng << 17;
                let word = wasi.rng.wrapping_mul(0x2545_f491_4f6c_dd1d).to_le_bytes();
                chunk.copy_from_slice(&word[..chunk.len()]);
            }
            Ok(WASI_ESUCCESS)
        }
        WasiCall::FdWrite => {
            let memory = caller_memory(caller)?;
            let (fd, iovs, count, written) = (arg(0), arg(1), arg(2), arg(3));
            let (data, state) = memory.data_and_store_mut(&mut *caller);
            let mut total = 0u32;
            for i in 0..count {
                let ptr = read_u32_le(data, iovs + i * 8)? as usize;
                let len = read_u32_le(data, iovs + i * 8 + 4)? as usize;
                let bytes = data.get(ptr..ptr + len).ok_or_else(|| format_err!("fd_write out of bounds"))?;
                if (fd == 1 || fd == 2)
                    && let Some(wasi) = state.dynamic.compiler_wasi.as_mut()
                {
                    wasi.stderr.extend_from_slice(bytes);
                    if wasi.stderr.len() > STDERR_TAIL {
                        let drop = wasi.stderr.len() - STDERR_TAIL;
                        wasi.stderr.drain(..drop);
                    }
                }
                total += len as u32;
            }
            data.get_mut(written..written + 4)
                .ok_or_else(|| format_err!("fd_write out of bounds"))?
                .copy_from_slice(&total.to_le_bytes());
            Ok(WASI_ESUCCESS)
        }
    }
}

fn caller_memory(caller: &mut Caller<'_, UnikernelHostState>) -> Result<Memory> {
    caller
        .get_export("memory")
        .and_then(Extern::into_memory)
        .ok_or_else(|| format_err!("compiler.cwasm exports no memory"))
}

// ---------------------------------------------------------------------------
// Minimal Binary Cursor
// ---------------------------------------------------------------------------

struct Cursor<'a>(&'a [u8]);

impl<'a> Cursor<'a> {
    fn read_u8(&mut self) -> Result<u8> {
        let (&b, rest) = self
            .0
            .split_first()
            .ok_or_else(|| format_err!("truncated dynamic response u8"))?;
        self.0 = rest;
        Ok(b)
    }

    fn read_u32(&mut self) -> Result<u32> {
        ensure!(self.0.len() >= 4, "truncated dynamic response u32");
        let v = u32::from_le_bytes([self.0[0], self.0[1], self.0[2], self.0[3]]);
        self.0 = &self.0[4..];
        Ok(v)
    }

    fn read_i32(&mut self) -> Result<i32> {
        Ok(self.read_u32()? as i32)
    }

    fn read_u64(&mut self) -> Result<u64> {
        ensure!(self.0.len() >= 8, "truncated dynamic response u64");
        let v = u64::from_le_bytes([
            self.0[0], self.0[1], self.0[2], self.0[3], self.0[4], self.0[5], self.0[6], self.0[7],
        ]);
        self.0 = &self.0[8..];
        Ok(v)
    }

    fn read_bytes(&mut self, len: usize) -> Result<&'a [u8]> {
        ensure!(self.0.len() >= len, "truncated dynamic response slice ({len} B)");
        let (head, tail) = self.0.split_at(len);
        self.0 = tail;
        Ok(head)
    }

    fn read_names(&mut self) -> Result<Vec<(u32, &'a [u8])>> {
        let count = self.read_u32()? as usize;
        let mut names = Vec::with_capacity(count);
        for _ in 0..count {
            let offset = self.read_u32()?;
            let blen = self.read_u32()? as usize;
            let bytes = self.read_bytes(blen)?;
            names.push((offset, bytes));
        }
        Ok(names)
    }
}

// ---------------------------------------------------------------------------
// Guest Linking, GC Caches, Literal & Root Entries, Tier-0 Directory
// ---------------------------------------------------------------------------

fn prepare_realm_gc_caches(
    caller: &mut Caller<'_, UnikernelHostState>,
    rt: Instance,
) -> Result<()> {
    if caller.data().dynamic.realm_caches_ready {
        return Ok(());
    }
    if let Some(make) = rt.get_func(&mut *caller, "func/fs_new_site") {
        if let Some(ValType::Ref(r)) = make.ty(&*caller).results().next() {
            if let HeapType::ConcreteStruct(ty) = r.heap_type() {
                wasmtime::offscript::register_struct_gc_caches(&mut *caller, rt, ty)?;
            }
        }
    }
    if rt.get_global(&mut *caller, "global/fs_holder_refs").is_some() {
        wasmtime::offscript::register_gc_cache_arrays(
            &mut *caller,
            rt,
            &[
                ("global/fs_holder_refs", None),
                (
                    "global/fs_global_read_properties",
                    Some("global/fs_global_read_epoch"),
                ),
            ],
        )?;
    }
    caller.data_mut().dynamic.realm_caches_ready = true;
    Ok(())
}

fn root_entry(
    caller: &mut Caller<'_, UnikernelHostState>,
    rt: Instance,
    record: u32,
) -> Result<Func> {
    let pair = match caller.data().dynamic.eval_entry {
        Some(pair) => pair,
        None => {
            let global = rt
                .get_global(&mut *caller, "global/fs_tier0_root_record")
                .ok_or_else(|| format_err!("missing global/fs_tier0_root_record"))?;
            let entry = rt
                .get_func(&mut *caller, "func/fs_tier0_eval_data")
                .ok_or_else(|| format_err!("missing func/fs_tier0_eval_data"))?;
            caller.data_mut().dynamic.eval_entry = Some((global, entry));
            (global, entry)
        }
    };
    pair.0.set(&mut *caller, Val::I32(record as i32))?;
    Ok(pair.1)
}

fn make_host_string(
    caller: &mut Caller<'_, UnikernelHostState>,
    rt: Instance,
    utf16_le: &[u8],
) -> Result<Val> {
    let create = rt
        .get_func(&mut *caller, "func/fs_string_from_units")
        .ok_or_else(|| format_err!("missing func/fs_string_from_units"))?;
    let ValType::Ref(param) = create
        .ty(&*caller)
        .params()
        .next()
        .ok_or_else(|| format_err!("fs_string_from_units param"))?
    else {
        bail!("fs_string_from_units param type");
    };
    let HeapType::ConcreteArray(array_ty) = param.heap_type().clone() else {
        bail!("fs_string_from_units array type");
    };
    let elements: Vec<Val> = utf16_le
        .chunks_exact(2)
        .map(|p| Val::I32(i32::from(u16::from_le_bytes([p[0], p[1]]))))
        .collect();
    let pre = ArrayRefPre::new(&mut *caller, array_ty);
    let arr = ArrayRef::new_fixed(&mut *caller, &pre, &elements)?;
    let mut out = [Val::AnyRef(None)];
    create.call(&mut *caller, &[Val::AnyRef(Some(arr.to_anyref()))], &mut out)?;
    Ok(out[0].clone())
}

fn handle_literal_action(
    caller: &mut Caller<'_, UnikernelHostState>,
    rt: Instance,
    cur: &mut Cursor<'_>,
) -> Result<Func> {
    let lit_kind = cur.read_u8()?;
    let mut flags_val: Option<Val> = None;
    let value = match lit_kind {
        LIT_NUMBER => {
            let bits = cur.read_u64()?;
            let make = rt
                .get_func(&mut *caller, "func/new_number")
                .ok_or_else(|| format_err!("missing func/new_number"))?;
            let mut out = [Val::AnyRef(None)];
            make.call(&mut *caller, &[Val::F64(bits)], &mut out)?;
            out[0].clone()
        }
        LIT_BOOL => {
            let b = cur.read_u8()?;
            Val::AnyRef(Some(AnyRef::from_i31(
                &mut *caller,
                I31::wrapping_u32(u32::from(b != 0)),
            )))
        }
        LIT_NULL => Val::AnyRef(Some(AnyRef::from_i31(
            &mut *caller,
            I31::wrapping_u32(2),
        ))),
        LIT_STRING => {
            let u16_len = cur.read_u32()? as usize;
            let bytes = cur.read_bytes(u16_len * 2)?;
            make_host_string(caller, rt, bytes)?
        }
        LIT_REGEXP => {
            let pat_len = cur.read_u32()? as usize;
            let pat_bytes = cur.read_bytes(pat_len * 2)?;
            let flg_len = cur.read_u32()? as usize;
            let flg_bytes = cur.read_bytes(flg_len * 2)?;
            flags_val = Some(make_host_string(caller, rt, flg_bytes)?);
            make_host_string(caller, rt, pat_bytes)?
        }
        LIT_MODULE_FAILED => {
            let msg_len = cur.read_u32()? as usize;
            let msg_bytes = cur.read_bytes(msg_len * 2)?;
            let tag = AnyRef::from_i31(&mut *caller, I31::wrapping_u32(0));
            flags_val = Some(Val::AnyRef(Some(tag)));
            make_host_string(caller, rt, msg_bytes)?
        }
        other => bail!("unknown literal kind {other}"),
    };
    if let Some(fval) = flags_val {
        rt.get_global(&mut *caller, "global/fs_dynamic_flags")
            .ok_or_else(|| format_err!("missing global/fs_dynamic_flags"))?
            .set(&mut *caller, fval)?;
    }
    rt.get_global(&mut *caller, "global/fs_dynamic_value")
        .ok_or_else(|| format_err!("missing global/fs_dynamic_value"))?
        .set(&mut *caller, value)?;
    rt.get_func(&mut *caller, "func/fs_dynamic_literal")
        .ok_or_else(|| format_err!("missing func/fs_dynamic_literal"))
}

fn register_tier0_directory(
    caller: &mut Caller<'_, UnikernelHostState>,
    rt: Instance,
    memory: Memory,
    data_start: u32,
    dir_offset: u32,
    dir_count: u32,
    base: u32,
) -> Result<()> {
    let count = base
        .checked_add(dir_count)
        .ok_or_else(|| format_err!("tier0 directory overflow"))?;
    let old_count = global_i32(caller, rt, "global/fs_tier0_count")? as u32;
    let mut directory = global_i32(caller, rt, "global/fs_tier0_directory")? as u32;
    let capacity = caller.data().dynamic.tier0_capacity;
    if count > capacity {
        let new_cap = count
            .checked_next_power_of_two()
            .ok_or_else(|| format_err!("tier0 capacity overflow"))?
            .max(16_384);
        let pages = (u64::from(new_cap) * 4).div_ceil(65_536);
        let start = u32::try_from(memory.data_size(&*caller))
            .map_err(|_| format_err!("tier0 dir mem overflow"))?;
        let end = start
            .checked_add(
                u32::try_from(pages * 65_536).map_err(|_| format_err!("tier0 dir overflow"))?,
            )
            .ok_or_else(|| format_err!("tier0 dir end overflow"))?;
        memory.grow(&mut *caller, pages)?;
        if old_count != 0 {
            memory.data_mut(&mut *caller).copy_within(
                directory as usize..directory as usize + (old_count as usize) * 4,
                start as usize,
            );
        }
        directory = start;
        set_arena(caller, rt, start + new_cap * 4, end)?;
        set_global_i32(caller, rt, "global/fs_tier0_directory", directory)?;
        caller.data_mut().dynamic.tier0_capacity = new_cap;
    }
    ensure!(base >= old_count, "overlapping tier0 namespace ({base} < {old_count})");
    let data = memory.data_mut(&mut *caller);
    data[directory as usize + (old_count as usize) * 4..directory as usize + (base as usize) * 4]
        .fill(0);
    let src = data_start as usize + dir_offset as usize;
    let dst = directory as usize + (base as usize) * 4;
    data.copy_within(src..src + (dir_count as usize) * 4, dst);
    set_global_i32(caller, rt, "global/fs_tier0_count", count)?;
    Ok(())
}

fn instantiate_dynamic_module(
    caller: &mut Caller<'_, UnikernelHostState>,
    rt: Instance,
    module: &Module,
    script_record_root: u32,
    script_record_threshold: u32,
    lazy_base: u32,
) -> Result<Instance> {
    let mut externs = Vec::with_capacity(module.imports().len());
    let mut constants: Vec<(usize, i32)> = Vec::new();
    for (pos, import) in module.imports().enumerate() {
        if import.module() == "offscript:unit" {
            let val = match import.name() {
                "fs_unit_record" => script_record_root as i32,
                "fs_unit_policy_threshold" => script_record_threshold as i32,
                "fs_unit_lazy_base" => lazy_base as i32,
                other => bail!("unsupported offscript:unit import {other}"),
            };
            constants.push((pos, val));
            continue;
        }
        let name = import.name();
        if let Some(ext) = caller.data().dynamic.export_cache.get(name).cloned() {
            externs.push(ext);
            continue;
        }
        let ext = rt
            .get_export(&mut *caller, name)
            .ok_or_else(|| format_err!("runtime lacks dynamic import {name}"))?;
        let cache = &mut caller.data_mut().dynamic.export_cache;
        if cache.len() < MAX_EXPORT_CACHE {
            cache.insert(String::from(name), ext.clone());
        }
        externs.push(ext);
    }
    Instance::offscript_new_with_i32_imports(&mut *caller, module, &externs, &constants)
}

// ---------------------------------------------------------------------------
// Bounded Retention: Release Unreferenced Dynamic Instances & Code Buffers
// ---------------------------------------------------------------------------

fn resolve_census_types(
    caller: &mut Caller<'_, UnikernelHostState>,
    rt: Instance,
) -> Option<(StructType, StructType)> {
    let concrete = |ty: Option<ValType>| match ty? {
        ValType::Ref(r) => match r.heap_type() {
            HeapType::ConcreteStruct(st) => Some(st.clone()),
            _ => None,
        },
        _ => None,
    };
    let with_site = rt.get_func(&mut *caller, "func/fs_function_with_site")?;
    let func_ty = concrete(with_site.ty(&*caller).params().next())?;
    let new_site = rt.get_func(&mut *caller, "func/fs_new_site")?;
    let site_ty = concrete(new_site.ty(&*caller).results().next())?;
    let fields: Vec<_> = func_ty.fields().map(|f| f.element_type().clone()).collect();
    let is_i32 = |f: &StorageType| matches!(f, StorageType::ValType(ValType::I32));
    let is_ref = |f: &StorageType| matches!(f, StorageType::ValType(ValType::Ref(_)));
    let shaped = fields.len() == 9
        && is_ref(&fields[0])
        && is_i32(&fields[FUNCTION_CODE_FIELD])
        && fields[2..6].iter().all(is_ref)
        && fields[6..9].iter().all(is_i32);
    shaped.then_some((func_ty, site_ty))
}

fn resolve_frame_type(
    caller: &mut Caller<'_, UnikernelHostState>,
    rt: Instance,
) -> Option<StructType> {
    let make = rt.get_func(&mut *caller, "func/fs_tier0_new_frame")?;
    let ValType::Ref(r) = make.ty(&*caller).results().next()? else {
        return None;
    };
    let HeapType::ConcreteStruct(st) = r.heap_type() else {
        return None;
    };
    st.field(0)
        .is_some_and(|f| matches!(f.element_type(), StorageType::ValType(ValType::I32)))
        .then(|| st.clone())
}

fn release_units(caller: &mut Caller<'_, UnikernelHostState>, rt: Instance) -> Result<()> {
    let (types_opt, units) = {
        let st = &mut caller.data_mut().dynamic;
        if st.release_pending < RELEASE_MIN_WEIGHT.max(st.release_kept) {
            return Ok(());
        }
        st.release_pending = 0;
        (st.census_types.clone(), core::mem::take(&mut st.releasable))
    };
    let types = match types_opt {
        Some(t) => t,
        None => {
            let t = resolve_census_types(caller, rt);
            caller.data_mut().dynamic.census_types = Some(t.clone());
            t
        }
    };
    let restore = |caller: &mut Caller<'_, UnikernelHostState>, units: Vec<GuestReleasable>| {
        let st = &mut caller.data_mut().dynamic;
        st.release_kept = units.iter().map(|u| u.weight).sum();
        st.releasable = units;
    };

    let (Some((func_ty, site_ty)), Some(table)) = (
        types,
        rt.get_table(&mut *caller, CODE_TABLES[0]),
    ) else {
        restore(caller, units);
        return Ok(());
    };

    let size = table.size(&*caller) as usize;
    let instances: Vec<Instance> = units.iter().filter_map(|u| u.instance).collect();
    let mut native_running =
        wasmtime::offscript::instances_on_stack(&*caller, &instances).into_iter();
    let mut running: Vec<bool> = units
        .iter()
        .map(|u| u.instance.is_some() && native_running.next().unwrap_or(true))
        .collect();
    for (unit, &active) in units.iter().zip(&running) {
        if let Some(inst) = unit.instance.filter(|_| !active) {
            wasmtime::offscript::clear_struct_globals(&mut *caller, inst, &site_ty)?;
        }
    }

    // Protect any active Tier-0 data roots on the register stack.
    let mut active_root = if units.iter().any(|u| u.root != 0) {
        global_i32(caller, rt, "global/fs_tier0_eval_active")? as u32
    } else {
        0
    };
    if active_root != 0 {
        let registers = rt
            .get_table(&mut *caller, "table/fs_tier0_registers")
            .ok_or_else(|| format_err!("missing table/fs_tier0_registers"))?;
        let mut active_records = Vec::new();
        while active_root != 0 {
            let word = |caller: &mut Caller<'_, UnikernelHostState>, slot: u32| -> Result<u32> {
                let val = registers
                    .get(&mut *caller, u64::from(slot))
                    .ok_or_else(|| format_err!("active root slot OOB"))?;
                let wasmtime::Ref::Any(Some(any)) = val else {
                    bail!("invalid active root ref");
                };
                Ok(any
                    .as_i31(&*caller)?
                    .ok_or_else(|| format_err!("active root not i31"))?
                    .get_u32())
            };
            active_records.push(word(caller, active_root)?);
            let prev = word(caller, active_root - 1)?;
            if prev >= active_root {
                break;
            }
            active_root = prev;
        }
        for (i, u) in units.iter().enumerate() {
            if u.root != 0 && active_records.contains(&u.root) {
                running[i] = true;
            }
        }
    }

    if caller.gc(None).is_err() {
        restore(caller, units);
        return Ok(());
    }

    let mut live_bits = vec![0u64; size.div_ceil(64)];
    let mut record_code = |idx: i32| {
        if let Ok(i) = usize::try_from(idx) {
            if i < size {
                live_bits[i / 64] |= 1u64 << (i % 64);
            }
        }
    };
    let mut live_sources: Vec<u32> = Vec::new();
    let mut record_source = |src: i32| {
        if let Ok(at) = u32::try_from(src) {
            if at != 0 {
                live_sources.push(at);
            }
        }
    };
    let mut live_frames: Vec<u32> = Vec::new();
    let mut record_frame = |rec: i32| {
        if let Ok(at) = u32::try_from(rec) {
            if at != 0 {
                live_frames.push(at);
            }
        }
    };

    let has_ns = units.iter().any(|u| u.namespace.is_some());
    let frame_ty = if has_ns {
        let cached = caller.data().dynamic.frame_type.clone();
        match cached {
            Some(ft) => ft,
            None => {
                let ft = resolve_frame_type(caller, rt);
                caller.data_mut().dynamic.frame_type = Some(ft.clone());
                ft
            }
        }
    } else {
        None
    };

    let walked = if has_ns {
        if let Some(ref ft) = frame_ty {
            wasmtime::offscript::gc_heap_struct_i32_queries(
                &*caller,
                &mut [
                    (&func_ty, FUNCTION_CODE_FIELD, &mut record_code),
                    (&func_ty, 8, &mut record_source),
                    (ft, 0, &mut record_frame),
                ],
            )?
        } else {
            wasmtime::offscript::gc_heap_struct_i32_queries(
                &*caller,
                &mut [
                    (&func_ty, FUNCTION_CODE_FIELD, &mut record_code),
                    (&func_ty, 8, &mut record_source),
                ],
            )?
        }
    } else {
        wasmtime::offscript::gc_heap_struct_i32_values(
            &*caller,
            &func_ty,
            FUNCTION_CODE_FIELD,
            record_code,
        )?
    };
    if !walked {
        caller.data_mut().dynamic.census_types = Some(None);
        restore(caller, units);
        return Ok(());
    }

    let code_referenced = |range: Range<usize>| {
        range
            .into_iter()
            .any(|idx| (live_bits[idx / 64] & (1u64 << (idx % 64))) != 0)
    };
    let mut candidates = Vec::new();
    for (i, u) in units.iter().enumerate() {
        let code_end = (u.code.end as usize).min(size);
        let code_start = (u.code.start as usize).min(code_end);
        let blocked = running[i]
            || code_referenced(code_start..code_end)
            || (u.namespace.is_some()
                && (live_sources.iter().any(|at| u.data_range.contains(at))
                    || live_frames.iter().any(|at| u.data_range.contains(at))));
        if !blocked {
            candidates.push(i);
        }
    }

    let cand_instances: Vec<Instance> = candidates
        .iter()
        .filter_map(|&i| units[i].instance)
        .collect();
    let clear_tables: Vec<Table> = CODE_TABLES
        .iter()
        .filter_map(|name| rt.get_table(&mut *caller, name))
        .collect();

    let released_flags = if cand_instances.is_empty() {
        Vec::new()
    } else {
        unsafe { wasmtime::offscript::release_instances(&mut *caller, &cand_instances, &clear_tables)? }
    };

    let mut gone = vec![false; units.len()];
    let mut rel_it = released_flags.into_iter();
    for i in candidates {
        gone[i] = if units[i].instance.is_some() {
            rel_it.next().unwrap_or(false)
        } else {
            true
        };
    }

    let mut kept = Vec::new();
    let mut retired_ranges: Vec<(u32, u32)> = Vec::new();
    for (unit, is_gone) in units.into_iter().zip(gone) {
        if is_gone {
            if let Some(key) = unit.key {
                caller.data_mut().dynamic.linked.remove(&key);
            }
            if let Some((base, count)) = unit.namespace {
                retired_ranges.push((base, count));
            }
            // Dropping `unit` here drops `unit.code_buf` -> `free_code_buf` -> `wasmtime_munmap`,
            // recycling all 4 KiB physical Slot 3 frames back to `FREE_FRAME_HEAD`!
            drop(unit);
        } else {
            kept.push(unit);
        }
    }

    restore(caller, kept);

    if !retired_ranges.is_empty() {
        if let Some(clear) = rt.get_func(&mut *caller, "func/fs_lazy_clear_range") {
            if let Ok(typed) = clear.typed::<(i32, i32), ()>(&*caller) {
                for &(base, count) in &retired_ranges {
                    let _ = typed.call(&mut *caller, (base as i32, count as i32));
                    notify_host_retire_namespace(caller, base);
                }
                let _ = typed.call(&mut *caller, (0, 0));
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Main `$fs_dynamic_compiler` Callback
// ---------------------------------------------------------------------------

fn handle_dynamic_callback(
    caller: &mut Caller<'_, UnikernelHostState>,
    kind_and_flags: i32,
    at: i32,
    parameters: i32,
    body: i32,
) -> core::result::Result<Func, GuestFailure> {
    let rt = caller
        .data()
        .dynamic
        .runtime
        .ok_or_else(|| format_err!("dynamic runtime instance missing"))?;

    // -2: `fs_realm_prepare_caches` (pure in-guest, 0 VMEXITs).
    if kind_and_flags == -2 {
        prepare_realm_gc_caches(caller, rt)?;
        return rt
            .get_func(&mut *caller, "func/fs_realm_supported")
            .ok_or_else(|| format_err!("missing func/fs_realm_supported").into());
    }

    // -3: background checkpoint (not used in synchronous unikernel).
    if kind_and_flags == -3 {
        return Err(GuestFailure::Report(UNSUPPORTED));
    }

    let memory = rt
        .get_memory(&mut *caller, "memory")
        .ok_or_else(|| format_err!("runtime lacks memory"))?;

    let is_intl_part = kind_and_flags == PART_KIND;
    let flags = if is_intl_part { 0 } else { kind_and_flags >> 8 };

    // Lazy / Tier-0 path (`LAZY_KIND == 10`).
    if !is_intl_part && (kind_and_flags & 0xff) == LAZY_KIND {
        if (flags & 1) != 0 {
            return handle_emit_tier0(caller, rt, memory, at as u32, parameters as u32);
        }
        return handle_compile_lazy(
            caller,
            rt,
            memory,
            at as u32,
            (flags & LAZY_DEMAND) != 0,
        );
    }

    // Extract UTF-16 source slices (for non-IntlPart).
    let raw_kind = kind_and_flags & 0xff;
    let is_module_kind = !is_intl_part && matches!(raw_kind, 6 | 7);
    let (cache_key, param_bytes, body_bytes) = if is_intl_part {
        let key = SourceKey::compute(kind_and_flags, &[], &(at as u32).to_le_bytes());
        if let Some(linked) = caller.data().dynamic.linked.get(&key).copied() {
            return if linked.root == 0 {
                Ok(linked.entry)
            } else {
                Ok(root_entry(caller, rt, linked.root)?)
            };
        }
        (Some(key), Vec::new(), Vec::new())
    } else {
        let at_usize = at as u32 as usize;
        let plen_bytes = (parameters as u32 as usize)
            .checked_mul(2)
            .ok_or_else(|| format_err!("param byte length overflow"))?;
        let blen_bytes = (body as u32 as usize)
            .checked_mul(2)
            .ok_or_else(|| format_err!("body byte length overflow"))?;
        let data = memory.data(&*caller);
        let pslice = data
            .get(at_usize..at_usize.saturating_add(plen_bytes))
            .ok_or_else(|| format_err!("dynamic parameters out of bounds"))?;
        let bstart = at_usize + plen_bytes;
        let bslice = data
            .get(bstart..bstart.saturating_add(blen_bytes))
            .ok_or_else(|| format_err!("dynamic body out of bounds"))?;

        let key = (!is_module_kind).then(|| SourceKey::compute(kind_and_flags, pslice, bslice));
        if let Some(k) = key {
            if let Some(linked) = caller.data().dynamic.linked.get(&k).copied() {
                return if linked.root == 0 {
                    Ok(linked.entry)
                } else {
                    Ok(root_entry(caller, rt, linked.root)?)
                };
            }
        }
        (key, pslice.to_vec(), bslice.to_vec())
    };

    // Reclaim unreferenced dynamic instances & code buffers when pending weight exceeds budget.
    release_units(caller, rt)?;

    let mut kind_and_flags = kind_and_flags;
    let module_realm = if is_module_kind {
        global_i32(caller, rt, "global/fs_realm_tag")?
    } else {
        0
    };
    let (mut param_bytes, mut body_bytes) = (param_bytes, body_bytes);
    let mut pending_ring0_module_key: Option<String> = None;
    if self_hosted_compiler_present() && !is_intl_part && raw_kind == 7 {
        match try_resolve_ring0_module_load(
            caller,
            rt,
            flags,
            module_realm,
            &param_bytes,
            &body_bytes,
        )? {
            Ring0ModuleLoad::Immediate(func) => return Ok(func),
            Ring0ModuleLoad::RewriteToModule {
                key,
                key_utf16,
                source_utf16,
            } => {
                kind_and_flags = 6; // DynamicKind::Module
                param_bytes = key_utf16;
                body_bytes = source_utf16;
                pending_ring0_module_key = Some(key);
            }
            Ring0ModuleLoad::Delegate => {}
        }
    }
    let table_length = rt
        .get_table(&mut *caller, "table/fs_js_code_table")
        .map_or(0, |t| t.size(&*caller));
    let tier0_policy_threshold =
        global_i32(caller, rt, "global/fs_tier0_policy_threshold").unwrap_or(0) as u32;
    let tier0_count = global_i32(caller, rt, "global/fs_tier0_count").unwrap_or(0) as u32;
    let next_lazy_base = caller.data().dynamic.lazy_next.max(tier0_count);

    let mut reserve = 16 * 1024 + 3 * (body_bytes.len() / 2);
    let mut force_full_names = false;
    let mut req_buf = Vec::with_capacity(128 + param_bytes.len() + body_bytes.len());

    loop {
        let data_start = unit_arena(caller, rt, memory, reserve)?;
        let (_, arena_end) = arena_bounds(caller, rt)?;
        let avail_arena = arena_end.saturating_sub(data_start);

        req_buf.clear();
        let (synced_count, synced_last) =
            append_names_sync(caller, rt, memory, force_full_names, &mut req_buf)?;
        force_full_names = false;

        req_buf.extend_from_slice(&(if is_intl_part { at as u32 } else { 0u32 }).to_le_bytes());
        req_buf.extend_from_slice(&next_lazy_base.to_le_bytes());
        req_buf.extend_from_slice(&(param_bytes.len() as u32).to_le_bytes());
        req_buf.extend_from_slice(&param_bytes);
        req_buf.extend_from_slice(&(body_bytes.len() as u32).to_le_bytes());
        req_buf.extend_from_slice(&body_bytes);

        let arg0 = (kind_and_flags as u32 as u64) | ((module_realm as u32 as u64) << 32);
        let arg1 = u64::from(data_start) | (u64::from(avail_arena) << 32);
        let arg2 = table_length | (u64::from(tier0_policy_threshold) << 32);

        let resp_bytes = host_dynamic_rpc(
            caller,
            REQ_SUB_COMPILE_DYNAMIC,
            arg0,
            arg1,
            arg2,
            &req_buf,
        )?;
        let mut cur = Cursor(&resp_bytes);
        let action = cur.read_u8()?;
        match action {
            ACTION_ERROR => {
                let code = cur.read_u32()? as i32;
                return Err(GuestFailure::Report(code));
            }
            ACTION_RESYNC_NAMES => {
                force_full_names = true;
                continue;
            }
            ACTION_NEED_ARENA => {
                let min_bytes = cur.read_u32()? as usize;
                reserve = min_bytes.max(reserve + 4096);
                continue;
            }
            ACTION_LITERAL => {
                let st = &mut caller.data_mut().dynamic;
                st.synced_name_count = synced_count;
                st.synced_last_offset = synced_last;
                return Ok(handle_literal_action(caller, rt, &mut cur)?);
            }
            ACTION_COMPILED_UNIT => {
                let func = finish_compiled_unit(
                    caller,
                    rt,
                    memory,
                    data_start,
                    table_length as u32,
                    cache_key,
                    synced_count,
                    synced_last,
                    &mut cur,
                )?;
                if let Some(mkey) = pending_ring0_module_key {
                    caller
                        .data_mut()
                        .dynamic
                        .loaded_ring0_modules
                        .insert((module_realm, mkey), ());
                }
                return Ok(func);
            }
            other => return Err(format_err!("unexpected dynamic action {other}").into()),
        }
    }
}

fn handle_emit_tier0(
    caller: &mut Caller<'_, UnikernelHostState>,
    rt: Instance,
    memory: Memory,
    id: u32,
    record: u32,
) -> core::result::Result<Func, GuestFailure> {
    let lazy_key = rt
        .get_global(&mut *caller, "global/fs_lazy_key")
        .and_then(|g| g.get(&mut *caller).i64())
        .unwrap_or(0) as u64;

    let (header, creators) = {
        let data = memory.data(&*caller);
        let hdr_slice = data
            .get(record as usize..record as usize + 36)
            .ok_or_else(|| format_err!("tier0 deferred header OOB"))?;
        let mut hdr = [0u8; 36];
        hdr.copy_from_slice(hdr_slice);
        let creators_at = u32::from_le_bytes([hdr[32], hdr[33], hdr[34], hdr[35]]);
        let creators_vec = if creators_at == u32::MAX {
            Vec::new()
        } else {
            let count = read_u32_le(data, creators_at as usize)? as usize;
            data.get(creators_at as usize + 4..creators_at as usize + 4 + count * 9)
                .ok_or_else(|| format_err!("tier0 creators table OOB"))?
                .to_vec()
        };
        (hdr, creators_vec)
    };

    let mut reserve = 32 * 1024;
    let mut force_full_names = false;
    let mut req_buf = Vec::with_capacity(128 + creators.len());

    loop {
        let data_start = unit_arena(caller, rt, memory, reserve)?;
        let (_, arena_end) = arena_bounds(caller, rt)?;
        let avail_arena = arena_end.saturating_sub(data_start);

        req_buf.clear();
        let (synced_count, synced_last) =
            append_names_sync(caller, rt, memory, force_full_names, &mut req_buf)?;
        force_full_names = false;

        req_buf.extend_from_slice(&lazy_key.to_le_bytes());
        req_buf.extend_from_slice(&header);
        req_buf.extend_from_slice(&(creators.len() as u32).to_le_bytes());
        req_buf.extend_from_slice(&creators);

        let arg0 = u64::from(id) | (u64::from(record) << 32);
        let arg1 = u64::from(data_start) | (u64::from(avail_arena) << 32);
        let resp_bytes = host_dynamic_rpc(caller, REQ_SUB_EMIT_TIER0, arg0, arg1, 0, &req_buf)?;
        let mut cur = Cursor(&resp_bytes);
        match cur.read_u8()? {
            ACTION_ERROR => return Err(GuestFailure::Report(cur.read_u32()? as i32)),
            ACTION_RESYNC_NAMES => {
                force_full_names = true;
                continue;
            }
            ACTION_NEED_ARENA => {
                reserve = (cur.read_u32()? as usize).max(reserve + 4096);
                continue;
            }
            ACTION_EMIT_TIER0 => {
                let emitted = cur.read_u8()? != 0;
                if emitted {
                    let dlen = cur.read_u32()? as usize;
                    let data = cur.read_bytes(dlen)?;
                    let new_names = cur.read_names()?;
                    let (_, end) = arena_bounds(caller, rt)?;
                    memory.write(&mut *caller, data_start as usize, data)?;
                    set_arena(caller, rt, data_start + dlen as u32, end)?;
                    register_names(caller, rt, memory, &new_names)?;
                    let new_synced_count = synced_count + new_names.len() as u32;
                    let new_synced_last = new_names
                        .last()
                        .map_or(synced_last, |&(off, _)| off);
                    let st = &mut caller.data_mut().dynamic;
                    st.synced_name_count = new_synced_count;
                    st.synced_last_offset = new_synced_last;

                    memory.write(
                        &mut *caller,
                        record as usize + 20,
                        &TIER0_DEFERRED_FORWARD_FLAG.to_le_bytes(),
                    )?;
                    memory.write(&mut *caller, record as usize + 24, &data_start.to_le_bytes())?;
                    let directory = global_i32(caller, rt, "global/fs_tier0_directory")? as u32;
                    memory.write(
                        &mut *caller,
                        (directory + id * 4) as usize,
                        &data_start.to_le_bytes(),
                    )?;
                } else {
                    let st = &mut caller.data_mut().dynamic;
                    st.synced_name_count = synced_count;
                    st.synced_last_offset = synced_last;
                    memory.write(&mut *caller, record as usize + 12, &0u32.to_le_bytes())?;
                    memory.write(&mut *caller, record as usize + 20, &0u32.to_le_bytes())?;
                }
                return rt
                    .get_func(&mut *caller, "func/fs_tier0_eval_data")
                    .ok_or_else(|| format_err!("missing func/fs_tier0_eval_data").into());
            }
            other => return Err(format_err!("unexpected emit_tier0 action {other}").into()),
        }
    }
}

fn handle_compile_lazy(
    caller: &mut Caller<'_, UnikernelHostState>,
    rt: Instance,
    memory: Memory,
    id: u32,
    demand: bool,
) -> core::result::Result<Func, GuestFailure> {
    let lazy_key = rt
        .get_global(&mut *caller, "global/fs_lazy_key")
        .and_then(|g| g.get(&mut *caller).i64())
        .unwrap_or(0) as u64;
    let table_length = rt
        .get_table(&mut *caller, "table/fs_js_code_table")
        .map_or(0, |t| t.size(&*caller));
    let tier0_count = global_i32(caller, rt, "global/fs_tier0_count").unwrap_or(0) as u32;
    let next_lazy_base = caller.data().dynamic.lazy_next.max(tier0_count);

    let mut reserve = 32 * 1024;
    let mut force_full_names = false;
    let mut req_buf = Vec::with_capacity(128);

    loop {
        let data_start = lazy_arena(caller, rt, memory, reserve)?;
        let (_, arena_end) = arena_bounds(caller, rt)?;
        let avail_arena = arena_end.saturating_sub(data_start);

        req_buf.clear();
        let (synced_count, synced_last) =
            append_names_sync(caller, rt, memory, force_full_names, &mut req_buf)?;
        force_full_names = false;

        req_buf.extend_from_slice(&lazy_key.to_le_bytes());
        req_buf.extend_from_slice(&next_lazy_base.to_le_bytes());

        let arg0 = u64::from(id) | (u64::from(demand) << 32);
        let arg1 = u64::from(data_start) | (u64::from(avail_arena) << 32);
        let arg2 = table_length;

        let resp_bytes =
            host_dynamic_rpc(caller, REQ_SUB_COMPILE_LAZY, arg0, arg1, arg2, &req_buf)?;
        let mut cur = Cursor(&resp_bytes);
        match cur.read_u8()? {
            ACTION_ERROR => return Err(GuestFailure::Report(cur.read_u32()? as i32)),
            ACTION_RESYNC_NAMES => {
                force_full_names = true;
                continue;
            }
            ACTION_NEED_ARENA => {
                reserve = (cur.read_u32()? as usize).max(reserve + 4096);
                continue;
            }
            ACTION_COMPILED_UNIT => {
                return finish_compiled_unit(
                    caller,
                    rt,
                    memory,
                    data_start,
                    table_length as u32,
                    None,
                    synced_count,
                    synced_last,
                    &mut cur,
                );
            }
            other => return Err(format_err!("unexpected compile_lazy action {other}").into()),
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn finish_compiled_unit(
    caller: &mut Caller<'_, UnikernelHostState>,
    rt: Instance,
    memory: Memory,
    data_start: u32,
    table_length: u32,
    cache_key: Option<SourceKey>,
    synced_count: u32,
    synced_last: u32,
    cur: &mut Cursor<'_>,
) -> core::result::Result<Func, GuestFailure> {
    let unit_flags = cur.read_u32()?;
    let eval_root = cur.read_u32()?;
    let script_record_root = cur.read_u32()?;
    let script_record_threshold = cur.read_u32()?;
    let lazy_base = cur.read_u32()?;
    let lazy_func_count = cur.read_u32()?;
    let tier0_dir_offset = cur.read_u32()?;
    let tier0_dir_count = cur.read_u32()?;
    let code_count = cur.read_u32()?;

    let dlen = cur.read_u32()? as usize;
    let data = cur.read_bytes(dlen)?;
    let new_names = cur.read_names()?;

    let gc_cache_count = cur.read_u32()? as usize;
    let mut gc_caches: Vec<(u32, Option<i32>)> = Vec::with_capacity(gc_cache_count);
    for _ in 0..gc_cache_count {
        let idx = cur.read_u32()?;
        let has_reset = cur.read_u8()? != 0;
        let reset_val = cur.read_i32()?;
        gc_caches.push((idx, has_reset.then_some(reset_val)));
    }

    let cwasm_len = cur.read_u32()? as usize;
    let cwasm = cur.read_bytes(cwasm_len)?;

    // Place unit data into linear memory and advance arena bump pointer.
    let (_, arena_end) = arena_bounds(caller, rt)?;
    let aligned_dlen = (dlen as u32).wrapping_add(3) & !3;
    set_arena(caller, rt, data_start + aligned_dlen, arena_end)?;
    if !data.is_empty() {
        memory.write(&mut *caller, data_start as usize, data)?;
    }

    // Register newly introduced canonical names and update host sync cursor.
    register_names(caller, rt, memory, &new_names)?;
    {
        let st = &mut caller.data_mut().dynamic;
        st.synced_name_count = synced_count + new_names.len() as u32;
        st.synced_last_offset = new_names.last().map_or(synced_last, |&(off, _)| off);
        if lazy_func_count > 0 {
            st.lazy_next = st.lazy_next.max(lazy_base.saturating_add(lazy_func_count));
        }
    }

    // Install Tier-0 directory entries when the unit owns a lazy namespace.
    if (unit_flags & UNIT_FLAG_HAS_TIER0_DIR) != 0 && tier0_dir_count > 0 {
        register_tier0_directory(
            caller,
            rt,
            memory,
            data_start,
            tier0_dir_offset,
            tier0_dir_count,
            lazy_base,
        )?;
    }

    let is_releasable = (unit_flags & UNIT_FLAG_RELEASABLE) != 0;
    let is_cacheable = (unit_flags & UNIT_FLAG_CACHEABLE) != 0;
    let namespace = (lazy_func_count > 0).then_some((lazy_base, lazy_func_count));
    let data_range = data_start..data_start.saturating_add(aligned_dlen);

    // Data-only Tier-0 eval root (`eval_root != 0`): no `.cwasm` instantiation needed!
    if eval_root != 0 {
        let entry = root_entry(caller, rt, eval_root)?;
        let st = &mut caller.data_mut().dynamic;
        if is_cacheable {
            if let Some(k) = cache_key {
                st.linked.insert(k, LinkedEntry { entry, root: eval_root });
            }
        }
        if is_releasable {
            let weight = UNIT_OVERHEAD + dlen;
            st.releasable.push(GuestReleasable {
                instance: None,
                code_buf: None,
                root: eval_root,
                key: cache_key,
                code: table_length..table_length,
                data_range,
                weight,
                namespace,
            });
            st.release_pending += weight;
        }
        return Ok(entry);
    }

    // Native Cranelift `.cwasm` path: copy into `PML4[1..256]` 4 KiB page-aligned
    // buffer, deserialize (flipping `.text` PTEs to hardware `W^X` `RX`), and instantiate.
    let alloc_fn = caller.data().callbacks.alloc_code_buf;
    let free_fn = caller.data().callbacks.free_code_buf;
    let code_buf = DynamicCodeBuffer::alloc_and_copy(alloc_fn, free_fn, cwasm)?;
    let engine = caller.engine().clone();
    let module = unsafe { Module::deserialize_raw(&engine, code_buf.as_non_null())? };
    let instance = instantiate_dynamic_module(
        caller,
        rt,
        &module,
        script_record_root,
        script_record_threshold,
        lazy_base,
    )?;
    // Drop local `Module` handle so `Store.modules` is the sole owner of `CodeObject`
    // (required so `release_instances` drops `CodeObject` & calls `unpublish_executable`
    // before `code_buf` is unmapped!).
    drop(module);

    if !gc_caches.is_empty() {
        wasmtime::offscript::register_gc_cache_globals(&mut *caller, instance, &gc_caches)?;
    }
    if (unit_flags & UNIT_FLAG_HAS_SCRIPT_RECORD) != 0 {
        instance
            .get_typed_func::<(), ()>(&mut *caller, "offscript.dynamic.link")?
            .call(&mut *caller, ())?;
    }
    let entry = instance
        .get_func(&mut *caller, "offscript.dynamic")
        .ok_or_else(|| format_err!("dynamic unit lacks offscript.dynamic export"))?;

    let st = &mut caller.data_mut().dynamic;
    if is_cacheable {
        if let Some(k) = cache_key {
            st.linked.insert(k, LinkedEntry { entry, root: 0 });
        }
    }
    if is_releasable {
        let weight = cwasm_len + UNIT_OVERHEAD;
        st.releasable.push(GuestReleasable {
            instance: Some(instance),
            code_buf: Some(code_buf),
            root: 0,
            key: cache_key,
            code: table_length..table_length.saturating_add(code_count),
            data_range,
            weight,
            namespace,
        });
        st.release_pending += weight;
    } else {
        st.retained_code_bufs.push(code_buf);
        register_tier2_unit(&mut *caller, instance);
    }

    Ok(entry)
}

// ---------------------------------------------------------------------------
// Automatic Live Host-Side Tier-2 Specialization (`REQ_SUB_{SUBMIT,POLL}_TIER2`)
// ---------------------------------------------------------------------------

/// Register an instantiated Slot 1 or dynamic ES module `Instance` for live
/// turn-boundary Tier-2 specialization if it exports `offscript.tier2.ctrl`
/// and `offscript.tier2.uid`.
pub fn register_tier2_unit(
    mut ctx: impl AsContextMut<Data = UnikernelHostState>,
    instance: Instance,
) {
    {
        let st = ctx.as_context().data();
        if !dynamic_enabled(st)
            || st.dynamic.tier2_units.len() >= MAX_TIER2_REGISTERED_GUEST_UNITS
        {
            return;
        }
    }
    let Some(ctrl_g) = instance.get_global(&mut ctx, TIER2_CTRL_EXPORT) else {
        return;
    };
    let Some(uid_g) = instance.get_global(&mut ctx, TIER2_UID_EXPORT) else {
        return;
    };
    let Some(ctrl_addr) = ctrl_g.get(&mut ctx).i32().map(|v| v as u32) else {
        return;
    };
    let Some(unit_uid) = uid_g.get(&mut ctx).i64().map(|v| v as u64) else {
        return;
    };
    if ctrl_addr == 0 || unit_uid == 0 {
        return;
    }
    let mut store_ctx = ctx.as_context_mut();
    let dyn_st = &mut store_ctx.data_mut().dynamic;
    if !dyn_st
        .tier2_units
        .iter()
        .any(|u| u.unit_uid == unit_uid && u.ctrl_addr == ctrl_addr)
    {
        dyn_st.tier2_units.push(GuestTier2Unit {
            unit_uid,
            ctrl_addr,
            instance,
            hot_set: Vec::new(),
            rebuilds: 0,
            installed: Vec::new(),
        });
    }
}

fn host_dynamic_rpc_store(
    store: &Store<UnikernelHostState>,
    sub_kind: u32,
    arg0: u64,
    arg1: u64,
    arg2: u64,
    req_buf: &[u8],
) -> Option<Vec<u8>> {
    let host_call = store.data().callbacks.host_call;
    let req = HostCallRequest {
        op: HOST_OP_DYNAMIC_COMPILE,
        flags: sub_kind,
        arg0,
        arg1,
        arg2,
        req_gpa: if req_buf.is_empty() {
            0
        } else {
            req_buf.as_ptr() as u64
        },
        req_len: req_buf.len() as u32,
        _pad: 0,
    };
    let (resp, first_chunk) = (host_call)(&req);
    if resp.status < 0 {
        return None;
    }
    if resp.status == 0 {
        return Some(first_chunk.to_vec());
    }
    let total_bytes = resp.out0 as usize;
    let transfer_id = resp.out1;
    let max_chunk = (SLOT2_HOST_RESP_LEN as usize)
        .saturating_sub(core::mem::size_of::<offscript_unikernel_abi::HostCallResponse>());
    let mut out = Vec::with_capacity(total_bytes);
    out.extend_from_slice(first_chunk);
    while out.len() < total_bytes {
        let want = (total_bytes - out.len()).min(max_chunk);
        let chunk_req = HostCallRequest {
            op: HOST_OP_DYNAMIC_READ_CHUNK,
            flags: 0,
            arg0: transfer_id,
            arg1: out.len() as u64,
            arg2: want as u64,
            req_gpa: 0,
            req_len: 0,
            _pad: 0,
        };
        let (cresp, chunk) = (host_call)(&chunk_req);
        if cresp.status < 0 || chunk.is_empty() {
            return None;
        }
        out.extend_from_slice(chunk);
    }
    Some(out)
}

fn install_guest_tier2_batch_cwasm(
    store: &mut Store<UnikernelHostState>,
    base_rt: Instance,
    unit_uid: u64,
    watch_epoch: i32,
    entries: &[(u32, u32, bool)],
    cwasm: &[u8],
) {
    if cwasm.is_empty() || entries.is_empty() {
        return;
    }
    let (owner_inst, alloc_fn, free_fn) = {
        let st = store.data();
        if st.dynamic.tier2_code_bytes.saturating_add(cwasm.len()) > MAX_TIER2_GUEST_CODE_BYTES {
            return;
        }
        let Some(unit) = st.dynamic.tier2_units.iter().find(|u| u.unit_uid == unit_uid) else {
            return;
        };
        if unit.rebuilds >= MAX_UNIT_BATCH_REBUILDS {
            return;
        }
        (
            unit.instance,
            st.callbacks.alloc_code_buf,
            st.callbacks.free_code_buf,
        )
    };

    let Ok(code_buf) = DynamicCodeBuffer::alloc_and_copy(alloc_fn, free_fn, cwasm) else {
        return;
    };
    let engine = store.engine().clone();
    let Ok(module) = (unsafe { Module::deserialize_raw(&engine, code_buf.as_non_null()) }) else {
        return;
    };

    let mut externs = Vec::with_capacity(module.imports().len());
    for import in module.imports() {
        let ext = if import.module() == TIER2_OWNER_IMPORT_MODULE {
            owner_inst.get_export(&mut *store, import.name())
        } else {
            base_rt
                .get_export(&mut *store, import.name())
                .or_else(|| owner_inst.get_export(&mut *store, import.name()))
        };
        let Some(ext) = ext else {
            return;
        };
        externs.push(ext);
    }
    let Ok(t2_inst) = Instance::new(&mut *store, &module, &externs) else {
        return;
    };
    drop(module);

    let Some(scalar_table) = base_rt
        .get_table(&mut *store, "table/fs_scalar_code_table")
        .or_else(|| owner_inst.get_table(&mut *store, "table/fs_scalar_code_table"))
    else {
        return;
    };

    let mut swapped: Vec<(u32, u32, bool, Option<Func>)> = Vec::with_capacity(entries.len());
    for &(cand_idx, code_idx, depends_on_epoch) in entries {
        let exp_name = alloc::format!("{TIER2_ENTRY_EXPORT}.{cand_idx}");
        let Some(entry_fn) = t2_inst.get_func(&mut *store, &exp_name) else {
            continue;
        };
        let prev_fn = match scalar_table.get(&mut *store, u64::from(code_idx)) {
            Some(wasmtime::Ref::Func(f)) => f,
            _ => None,
        };
        if scalar_table
            .set(
                &mut *store,
                u64::from(code_idx),
                wasmtime::Ref::Func(Some(entry_fn)),
            )
            .is_ok()
        {
            swapped.push((cand_idx, code_idx, depends_on_epoch, prev_fn));
        }
    }
    if swapped.is_empty() {
        return;
    }

    let dyn_st = &mut store.data_mut().dynamic;
    dyn_st.tier2_code_bytes = dyn_st.tier2_code_bytes.saturating_add(cwasm.len());
    dyn_st.tier2_code_bufs.push(code_buf);
    if let Some(unit) = dyn_st
        .tier2_units
        .iter_mut()
        .find(|u| u.unit_uid == unit_uid)
    {
        unit.rebuilds = unit.rebuilds.saturating_add(1);
        for (cand_idx, code_idx, depends_on_epoch, prev_fn) in swapped {
            if let Some(existing) = unit
                .installed
                .iter_mut()
                .find(|i| i.cand_idx == cand_idx && !i.is_wide)
            {
                if existing.depends_on_epoch && !depends_on_epoch {
                    dyn_st.tier2_epoch_deps = dyn_st.tier2_epoch_deps.saturating_sub(1);
                } else if !existing.depends_on_epoch && depends_on_epoch {
                    dyn_st.tier2_epoch_deps = dyn_st.tier2_epoch_deps.saturating_add(1);
                }
                existing.watch_epoch = watch_epoch;
                existing.depends_on_epoch = depends_on_epoch;
            } else {
                if depends_on_epoch {
                    dyn_st.tier2_epoch_deps = dyn_st.tier2_epoch_deps.saturating_add(1);
                }
                unit.installed.push(GuestTier2Installed {
                    cand_idx,
                    code_idx,
                    is_wide: false,
                    epoch_resets: 0,
                    tier1_func: prev_fn,
                    watch_epoch,
                    depends_on_epoch,
                });
            }
        }
    }
}

fn decode_and_install_tier2_batch(
    cur: &mut Cursor<'_>,
    store: &mut Store<UnikernelHostState>,
    base_rt: Instance,
    unit_uid: u64,
) -> bool {
    let (Ok(watch_epoch), Ok(entry_count)) = (cur.read_i32(), cur.read_u32()) else {
        return false;
    };
    if entry_count == 0 || entry_count > TIER2_RING_CAP {
        return false;
    }
    let mut entries = Vec::with_capacity(entry_count as usize);
    for _ in 0..entry_count {
        let (Ok(cand_idx), Ok(code_idx), Ok(dep)) =
            (cur.read_u32(), cur.read_u32(), cur.read_u8())
        else {
            return false;
        };
        entries.push((cand_idx, code_idx, dep != 0));
    }
    let Ok(cw_len) = cur.read_u32() else {
        return false;
    };
    let Ok(cwasm) = cur.read_bytes(cw_len as usize) else {
        return false;
    };
    install_guest_tier2_batch_cwasm(store, base_rt, unit_uid, watch_epoch, &entries, cwasm);
    true
}

fn install_guest_tier2_super_cwasm(
    store: &mut Store<UnikernelHostState>,
    base_rt: Instance,
    watch_epoch: i32,
    entries: &[SuperBatchInstallEntry],
    cwasm: &[u8],
) {
    if cwasm.is_empty() || entries.is_empty() {
        return;
    }
    let (primary_owner_inst, alloc_fn, free_fn) = {
        let st = store.data();
        if st.dynamic.tier2_code_bytes.saturating_add(cwasm.len()) > MAX_TIER2_GUEST_CODE_BYTES
            || st.dynamic.tier2_super_waves >= MAX_SUPER_BATCH_WAVES
        {
            return;
        }
        let primary_uid = entries[0].unit_uid;
        let Some(primary_unit) = st
            .dynamic
            .tier2_units
            .iter()
            .find(|u| u.unit_uid == primary_uid)
        else {
            return;
        };
        (
            primary_unit.instance,
            st.callbacks.alloc_code_buf,
            st.callbacks.free_code_buf,
        )
    };

    if entries.iter().any(|e| e.depends_on_epoch)
        && let Some(g) = store.data().dynamic.tier2_watch_epoch
        && let Some(cur_ep) = g.get(&mut *store).i32()
        && cur_ep != watch_epoch
    {
        return;
    }

    let Ok(code_buf) = DynamicCodeBuffer::alloc_and_copy(alloc_fn, free_fn, cwasm) else {
        return;
    };
    let engine = store.engine().clone();
    let Ok(module) = (unsafe { Module::deserialize_raw(&engine, code_buf.as_non_null()) }) else {
        return;
    };

    let mut externs = Vec::with_capacity(module.imports().len());
    for import in module.imports() {
        let ext = if let Some(hex_uid) = import.module().strip_prefix(TIER2_OWNER_IMPORT_PREFIX) {
            let Ok(target_uid) = u64::from_str_radix(hex_uid, 16) else {
                return;
            };
            let Some(u_inst) = store
                .data()
                .dynamic
                .tier2_units
                .iter()
                .find(|u| u.unit_uid == target_uid)
                .map(|u| u.instance)
            else {
                return;
            };
            u_inst.get_export(&mut *store, import.name())
        } else if import.module() == TIER2_OWNER_IMPORT_MODULE {
            primary_owner_inst.get_export(&mut *store, import.name())
        } else {
            base_rt
                .get_export(&mut *store, import.name())
                .or_else(|| primary_owner_inst.get_export(&mut *store, import.name()))
        };
        let Some(ext) = ext else {
            return;
        };
        externs.push(ext);
    }
    let Ok(t2_inst) = Instance::new(&mut *store, &module, &externs) else {
        return;
    };
    drop(module);

    let need_scalar = entries.iter().any(|e| !e.is_wide);
    let need_wide = entries.iter().any(|e| e.is_wide);
    let scalar_table = if need_scalar {
        let Some(tbl) = base_rt
            .get_table(&mut *store, "table/fs_scalar_code_table")
            .or_else(|| primary_owner_inst.get_table(&mut *store, "table/fs_scalar_code_table"))
        else {
            return;
        };
        Some(tbl)
    } else {
        None
    };
    let wide_table = if need_wide {
        let Some(tbl) = base_rt
            .get_table(&mut *store, "table/fs_wide_code_table")
            .or_else(|| primary_owner_inst.get_table(&mut *store, "table/fs_wide_code_table"))
        else {
            return;
        };
        Some(tbl)
    } else {
        None
    };

    let mut swapped: Vec<(SuperBatchInstallEntry, Option<Func>)> =
        Vec::with_capacity(entries.len());
    for &entry in entries {
        let unit_ok = store
            .data()
            .dynamic
            .tier2_units
            .iter()
            .find(|u| u.unit_uid == entry.unit_uid)
            .is_some_and(|u| {
                !u.installed.iter().any(|i| {
                    i.cand_idx == entry.cand_idx
                        && i.is_wide == entry.is_wide
                        && i.epoch_resets >= MAX_TIER2_VERSIONS_PER_FUNC
                })
            });
        if !unit_ok {
            continue;
        }
        let code_exp = alloc::format!("{TIER2_CODE_EXPORT_PREFIX}.{}", entry.code_idx);
        let entry_fn = if let Some(f) = t2_inst.get_func(&mut *store, &code_exp) {
            Some(f)
        } else {
            let cand_exp = alloc::format!("{TIER2_ENTRY_EXPORT}.{}", entry.cand_idx);
            t2_inst.get_func(&mut *store, &cand_exp).or_else(|| {
                if entries.len() == 1 {
                    t2_inst.get_func(&mut *store, TIER2_ENTRY_EXPORT)
                } else {
                    None
                }
            })
        };
        let Some(entry_fn) = entry_fn else {
            continue;
        };
        let Some(tbl) = (if entry.is_wide { wide_table } else { scalar_table }) else {
            continue;
        };
        let cur_fn = match tbl.get(&mut *store, u64::from(entry.code_idx)) {
            Some(wasmtime::Ref::Func(f)) => f,
            _ => None,
        };
        if tbl
            .set(
                &mut *store,
                u64::from(entry.code_idx),
                wasmtime::Ref::Func(Some(entry_fn)),
            )
            .is_ok()
        {
            swapped.push((entry, cur_fn));
        }
    }
    if swapped.is_empty() {
        return;
    }

    let dyn_st = &mut store.data_mut().dynamic;
    dyn_st.tier2_code_bytes = dyn_st.tier2_code_bytes.saturating_add(cwasm.len());
    dyn_st.tier2_code_bufs.push(code_buf);
    dyn_st.tier2_super_waves = dyn_st.tier2_super_waves.saturating_add(1);
    for (entry, cur_fn) in swapped {
        let Some(unit) = dyn_st
            .tier2_units
            .iter_mut()
            .find(|u| u.unit_uid == entry.unit_uid)
        else {
            continue;
        };
        if let Some(existing) = unit
            .installed
            .iter_mut()
            .find(|i| i.cand_idx == entry.cand_idx && i.is_wide == entry.is_wide)
        {
            // Keep `existing.tier1_func` intact so `$fs_watch_epoch` drift rolls back
            // to the original Tier-1 entry even after a Wave-2 super-module upgrade!
            if existing.depends_on_epoch && !entry.depends_on_epoch {
                dyn_st.tier2_epoch_deps = dyn_st.tier2_epoch_deps.saturating_sub(1);
            } else if !existing.depends_on_epoch && entry.depends_on_epoch {
                dyn_st.tier2_epoch_deps = dyn_st.tier2_epoch_deps.saturating_add(1);
            }
            existing.code_idx = entry.code_idx;
            existing.watch_epoch = watch_epoch;
            existing.depends_on_epoch = entry.depends_on_epoch;
        } else {
            if entry.depends_on_epoch {
                dyn_st.tier2_epoch_deps = dyn_st.tier2_epoch_deps.saturating_add(1);
            }
            unit.installed.push(GuestTier2Installed {
                cand_idx: entry.cand_idx,
                code_idx: entry.code_idx,
                is_wide: entry.is_wide,
                epoch_resets: 0,
                tier1_func: cur_fn,
                watch_epoch,
                depends_on_epoch: entry.depends_on_epoch,
            });
        }
    }
}

fn decode_and_install_tier2_super_batch(
    cur: &mut Cursor<'_>,
    store: &mut Store<UnikernelHostState>,
    base_rt: Instance,
) -> bool {
    let (Ok(watch_epoch), Ok(entry_count)) = (cur.read_i32(), cur.read_u32()) else {
        return false;
    };
    if entry_count == 0 || entry_count > MAX_SUPER_BATCH_ENTRIES {
        return false;
    }
    let mut entries = Vec::with_capacity(entry_count as usize);
    for _ in 0..entry_count {
        let (Ok(unit_uid), Ok(cand_idx), Ok(code_idx), Ok(flags)) = (
            cur.read_u64(),
            cur.read_u32(),
            cur.read_u32(),
            cur.read_u8(),
        ) else {
            return false;
        };
        entries.push(SuperBatchInstallEntry {
            unit_uid,
            cand_idx,
            code_idx,
            depends_on_epoch: (flags & 0x01) != 0,
            is_wide: (flags & 0x02) != 0,
        });
    }
    let Ok(cw_len) = cur.read_u32() else {
        return false;
    };
    let Ok(cwasm) = cur.read_bytes(cw_len as usize) else {
        return false;
    };
    install_guest_tier2_super_cwasm(store, base_rt, watch_epoch, &entries, cwasm);
    true
}

fn ensure_tier2_handles(
    store: &mut Store<UnikernelHostState>,
    main_inst: &Instance,
    rt_inst: Option<&Instance>,
) -> Option<(Memory, Option<Global>)> {
    if let Some(mem) = store.data().dynamic.tier2_memory {
        return Some((mem, store.data().dynamic.tier2_watch_epoch));
    }
    let base_rt = rt_inst.copied().unwrap_or(*main_inst);
    let mem = base_rt
        .get_memory(&mut *store, "memory")
        .or_else(|| main_inst.get_memory(&mut *store, "memory"))?;
    let epoch_g = base_rt
        .get_global(&mut *store, "global/fs_watch_epoch")
        .or_else(|| main_inst.get_global(&mut *store, "global/fs_watch_epoch"));
    let dyn_st = &mut store.data_mut().dynamic;
    dyn_st.tier2_memory = Some(mem);
    dyn_st.tier2_watch_epoch = epoch_g;
    Some((mem, epoch_g))
}

/// Pre-cache linear-memory and `$fs_watch_epoch` handles right before the `L1`
/// snapshot is captured so restored server workers perform zero per-turn
/// Wasmtime export hash-map lookups.
pub fn prepare_tier2_before_l1(
    store: &mut Store<UnikernelHostState>,
    main_inst: &Instance,
    rt_inst: Option<&Instance>,
) {
    if store.data().dynamic.tier2_units.is_empty() || !dynamic_enabled(store.data()) {
        return;
    }
    let _ = ensure_tier2_handles(store, main_inst, rt_inst);
}

/// Empty-stack request-turn boundary hook for live Tier-2 feedback harvest,
/// 2-wave quiescent cross-unit super-module scheduling, throttled background
/// compile polling, and atomic `$fs_scalar_code_table` / `$fs_wide_code_table` swap.
///
/// Costs `< 10 ns` (`0` VMEXITs, `0` export lookups, `0` `rdtsc` reads, `0` allocations)
/// in steady state when no new candidate crossed the heat threshold and no job is pending.
pub fn poll_live_tier2(
    store: &mut Store<UnikernelHostState>,
    ctrl: &ControlPage,
    main_inst: &Instance,
    rt_inst: Option<&Instance>,
) {
    {
        let st = store.data();
        if st.dynamic.tier2_disabled
            || st.dynamic.tier2_units.is_empty()
            || !dynamic_enabled(st)
            || self_hosted_compiler_present()
        {
            return;
        }
    }

    let resume_gen = unsafe { read_volatile(&raw const ctrl.resume_generation) };
    let (pending_jobs, epoch_deps) = {
        let dyn_st = &mut store.data_mut().dynamic;
        if dyn_st.tier2_resume_gen != resume_gen {
            dyn_st.tier2_resume_gen = resume_gen;
            dyn_st.tier2_turns_since_reset = 0;
            dyn_st.tier2_pending_jobs = 0;
            dyn_st.tier2_last_poll_tsc = 0;
            dyn_st.tier2_super_waves = 0;
            dyn_st.tier2_super_in_flight = false;
            dyn_st.tier2_super_dirty = false;
            dyn_st.tier2_quiet_turns = 0;
            for u in &mut dyn_st.tier2_units {
                u.hot_set.clear();
                u.rebuilds = 0;
            }
        }
        dyn_st.tier2_turns_since_reset = dyn_st.tier2_turns_since_reset.saturating_add(1);
        if dyn_st.tier2_turns_since_reset < 2 {
            // Skip 1-turn stateless-reset invocations (`0` host calls, `0` extra CoW pages).
            return;
        }
        (dyn_st.tier2_pending_jobs, dyn_st.tier2_epoch_deps)
    };

    let Some((memory, epoch_global)) = ensure_tier2_handles(store, main_inst, rt_inst) else {
        return;
    };
    let base_rt = rt_inst.copied().unwrap_or(*main_inst);

    // 1. Check `$fs_watch_epoch` drift ONLY when at least one installed candidate depends on it.
    let mut cached_watch_epoch: Option<i32> = None;
    if epoch_deps > 0 {
        let watch_epoch = epoch_global
            .and_then(|g| g.get(&mut *store).i32())
            .unwrap_or(0);
        cached_watch_epoch = Some(watch_epoch);
        let mut reverts: Vec<(u32, bool, Option<Func>, u32)> = Vec::new();
        {
            let dyn_st = &mut store.data_mut().dynamic;
            let any_drifted = dyn_st.tier2_units.iter().any(|unit| {
                unit.installed.iter().any(|inst| {
                    inst.depends_on_epoch
                        && inst.watch_epoch != watch_epoch
                        && inst.epoch_resets < MAX_TIER2_VERSIONS_PER_FUNC
                })
            });
            if any_drifted {
                for unit in &mut dyn_st.tier2_units {
                    for inst in &mut unit.installed {
                        if inst.epoch_resets < MAX_TIER2_VERSIONS_PER_FUNC {
                            inst.epoch_resets = inst.epoch_resets.saturating_add(1);
                            if inst.depends_on_epoch {
                                inst.depends_on_epoch = false;
                                dyn_st.tier2_epoch_deps = dyn_st.tier2_epoch_deps.saturating_sub(1);
                            }
                            let cand_slot =
                                unit.ctrl_addr + TIER2_CTRL_CANDS_OFFSET + inst.cand_idx * 8;
                            reverts.push((inst.code_idx, inst.is_wide, inst.tier1_func, cand_slot));
                        }
                    }
                    unit.hot_set.clear();
                    unit.rebuilds = 0;
                }
                dyn_st.tier2_super_waves = 0;
                dyn_st.tier2_super_in_flight = false;
                dyn_st.tier2_super_dirty = false;
                dyn_st.tier2_quiet_turns = 0;
            }
        }
        if !reverts.is_empty() {
            let need_scalar = reverts.iter().any(|r| !r.1);
            let need_wide = reverts.iter().any(|r| r.1);
            let scalar_table = if need_scalar {
                base_rt
                    .get_table(&mut *store, "table/fs_scalar_code_table")
                    .or_else(|| main_inst.get_table(&mut *store, "table/fs_scalar_code_table"))
            } else {
                None
            };
            let wide_table = if need_wide {
                base_rt
                    .get_table(&mut *store, "table/fs_wide_code_table")
                    .or_else(|| main_inst.get_table(&mut *store, "table/fs_wide_code_table"))
            } else {
                None
            };
            for &(code_idx, is_wide, prev_fn, _) in &reverts {
                if let Some(tbl) = if is_wide { wide_table } else { scalar_table } {
                    let _ = tbl.set(
                        &mut *store,
                        u64::from(code_idx),
                        wasmtime::Ref::Func(prev_fn),
                    );
                }
            }
            let data = memory.data_mut(&mut *store);
            for &(_, _, _, cand_slot) in &reverts {
                let at = cand_slot as usize;
                if let Some(cell) = data.get_mut(at..at + 8) {
                    cell.fill(0);
                }
            }
        }
    }

    // 2. Poll any in-flight background compilation on the host (throttled to <= 1 poll / 0.5 ms).
    if pending_jobs > 0 {
        let tsc_khz = unsafe { read_volatile(&raw const ctrl.tsc_khz) }.max(1_000_000);
        let now_tsc = (store.data().callbacks.read_tsc)();
        let poll_interval = tsc_khz / 2;
        if now_tsc.wrapping_sub(store.data().dynamic.tier2_last_poll_tsc) >= poll_interval {
            store.data_mut().dynamic.tier2_last_poll_tsc = now_tsc;
            let Some(resp) = host_dynamic_rpc_store(store, REQ_SUB_POLL_TIER2, 0, 0, 0, &[]) else {
                store.data_mut().dynamic.tier2_disabled = true;
                return;
            };
            let mut cur = Cursor(&resp);
            if cur.read_u8().ok() == Some(ACTION_TIER2_POLL_RESULT) {
                if let (Ok(still_pending), Ok(ready_count)) = (cur.read_u32(), cur.read_u32()) {
                    {
                        let dyn_st = &mut store.data_mut().dynamic;
                        dyn_st.tier2_pending_jobs = still_pending;
                        if still_pending == 0 {
                            dyn_st.tier2_super_in_flight = false;
                        }
                    }
                    for _ in 0..ready_count {
                        let Ok(unit_uid) = cur.read_u64() else {
                            break;
                        };
                        if unit_uid == 0 {
                            store.data_mut().dynamic.tier2_super_in_flight = false;
                            if !decode_and_install_tier2_super_batch(&mut cur, store, base_rt) {
                                break;
                            }
                        } else if !decode_and_install_tier2_batch(
                            &mut cur, store, base_rt, unit_uid,
                        ) {
                            break;
                        }
                    }
                }
            }
        }
    }

    // 3. Steady-state zero-allocation fast path: scan `ring_write != ring_read` across
    //    registered units in a single `memory.data(&*store)` slice (`0` allocations,
    //    `0` export lookups, `0` `rdtsc` reads).
    let any_ring_non_empty = {
        let data = memory.data(&*store);
        store.data().dynamic.tier2_units.iter().any(|u| {
            let c = u.ctrl_addr as usize;
            matches!(
                (read_u32_le(data, c), read_u32_le(data, c + 4)),
                (Ok(w), Ok(r)) if w != r
            )
        })
    };
    if !any_ring_non_empty {
        let dyn_st = &store.data().dynamic;
        if !dyn_st.tier2_super_dirty || dyn_st.tier2_super_waves >= MAX_SUPER_BATCH_WAVES {
            return;
        }
    }

    // 4. Drain all non-empty unit rings into their respective `u.hot_set` (always updating
    //    `r_cell` in linear memory even when `tier2_super_waves >= MAX_SUPER_BATCH_WAVES`).
    let mut drained_any_new = false;
    if any_ring_non_empty {
        let unit_count = store.data().dynamic.tier2_units.len();
        let mut scratch = [GuestTier2RawCand {
            cand_idx: 0,
            prop_base: 0,
            prop_len: 0,
            call_base: 0,
            call_len: 0,
        }; TIER2_RING_CAP as usize];

        for u_idx in 0..unit_count {
            let ctrl_addr = store.data().dynamic.tier2_units[u_idx].ctrl_addr as usize;
            let (ring_w, mut ring_r) = {
                let data = memory.data(&*store);
                let (Ok(w), Ok(r)) =
                    (read_u32_le(data, ctrl_addr), read_u32_le(data, ctrl_addr + 4))
                else {
                    continue;
                };
                (w, r)
            };
            if ring_w == ring_r {
                continue;
            }
            let mut drained_len = 0usize;
            {
                let data = memory.data(&*store);
                let mut steps = 0u32;
                while ring_r != ring_w && steps < TIER2_RING_CAP {
                    let slot = (ring_r & TIER2_RING_MASK) as usize;
                    let e_at = ctrl_addr
                        + TIER2_CTRL_HEADER_BYTES as usize
                        + slot * TIER2_RING_ENTRY_BYTES as usize;
                    if let (Ok(c_idx), Ok(p_base), Ok(lens), Ok(c_base)) = (
                        read_u32_le(data, e_at),
                        read_u32_le(data, e_at + 4),
                        read_u32_le(data, e_at + 8),
                        read_u32_le(data, e_at + 12),
                    ) {
                        scratch[drained_len] = GuestTier2RawCand {
                            cand_idx: c_idx,
                            prop_base: p_base,
                            prop_len: (lens & 0xffff) as u16,
                            call_len: (lens >> 16) as u16,
                            call_base: c_base,
                        };
                        drained_len += 1;
                    }
                    ring_r = ring_r.wrapping_add(1);
                    steps += 1;
                }
            }
            if let Some(r_cell) =
                memory.data_mut(&mut *store).get_mut(ctrl_addr + 4..ctrl_addr + 8)
            {
                r_cell.copy_from_slice(&ring_r.to_le_bytes());
            }
            if drained_len > 0 {
                let dyn_st = &mut store.data_mut().dynamic;
                let u = &mut dyn_st.tier2_units[u_idx];
                for &desc in &scratch[..drained_len] {
                    let max_reached = u.installed.iter().any(|i| {
                        i.cand_idx == desc.cand_idx
                            && i.epoch_resets >= MAX_TIER2_VERSIONS_PER_FUNC
                    });
                    if max_reached {
                        continue;
                    }
                    if let Some(existing) =
                        u.hot_set.iter_mut().find(|d| d.cand_idx == desc.cand_idx)
                    {
                        *existing = desc;
                        drained_any_new = true;
                    } else if u.hot_set.len() < TIER2_RING_CAP as usize {
                        u.hot_set.push(desc);
                        drained_any_new = true;
                    }
                }
            }
        }
    }

    // 5. 2-wave quiescent super-batch trigger:
    //    - Wave 1 (`tier2_super_waves == 0`): submit IMMEDIATELY on first hot batch.
    //    - Wave 2 (`tier2_super_waves == 1`): wait for full-graph quiescence
    //      (`tier2_turns_since_reset >= 72` and `tier2_quiet_turns >= 8`).
    let should_submit_super = {
        let dyn_st = &mut store.data_mut().dynamic;
        if drained_any_new && dyn_st.tier2_super_waves < MAX_SUPER_BATCH_WAVES {
            dyn_st.tier2_super_dirty = true;
            dyn_st.tier2_quiet_turns = 0;
        } else if dyn_st.tier2_super_dirty {
            dyn_st.tier2_quiet_turns = dyn_st.tier2_quiet_turns.saturating_add(1);
        }

        let ready = if !dyn_st.tier2_super_dirty || dyn_st.tier2_super_in_flight {
            false
        } else if dyn_st.tier2_super_waves == 0 {
            true
        } else if dyn_st.tier2_super_waves == 1 {
            dyn_st.tier2_turns_since_reset >= SUPER_WAVE2_MIN_TURNS
                && dyn_st.tier2_quiet_turns >= SUPER_WAVE2_QUIET_TURNS
        } else {
            false
        };
        if ready {
            dyn_st.tier2_super_dirty = false;
            dyn_st.tier2_quiet_turns = 0;
        }
        ready
    };
    if !should_submit_super {
        return;
    }

    let (req_buf, hot_unit_count, registered_unit_count) = {
        let data = memory.data(&*store);
        let units = &store.data().dynamic.tier2_units;
        let reg_count = units.len();
        let mut total_bytes = reg_count * 8;
        let mut hot_units = 0usize;
        for u in units {
            let mut valid_cands = 0usize;
            let mut unit_cand_bytes = 0usize;
            for d in &u.hot_set {
                let p_at = d.prop_base as usize;
                let p_len = d.prop_len as usize;
                let c_at = d.call_base as usize;
                let c_len = d.call_len as usize;
                if p_at.checked_add(p_len).is_some_and(|e| e <= data.len())
                    && c_at.checked_add(c_len).is_some_and(|e| e <= data.len())
                {
                    valid_cands += 1;
                    unit_cand_bytes += 8 + p_len + c_len;
                }
            }
            if valid_cands > 0 {
                hot_units += 1;
                total_bytes += 12 + unit_cand_bytes;
            }
        }
        if hot_units == 0 {
            return;
        }
        let mut buf = Vec::with_capacity(total_bytes);
        for u in units {
            buf.extend_from_slice(&u.unit_uid.to_le_bytes());
        }
        for u in units {
            let mut valid_cands = 0u32;
            for d in &u.hot_set {
                let p_at = d.prop_base as usize;
                let p_len = d.prop_len as usize;
                let c_at = d.call_base as usize;
                let c_len = d.call_len as usize;
                if p_at.checked_add(p_len).is_some_and(|e| e <= data.len())
                    && c_at.checked_add(c_len).is_some_and(|e| e <= data.len())
                {
                    valid_cands += 1;
                }
            }
            if valid_cands == 0 {
                continue;
            }
            buf.extend_from_slice(&u.unit_uid.to_le_bytes());
            buf.extend_from_slice(&valid_cands.to_le_bytes());
            for d in &u.hot_set {
                let p_at = d.prop_base as usize;
                let p_len = d.prop_len as usize;
                let c_at = d.call_base as usize;
                let c_len = d.call_len as usize;
                if let (Some(pw), Some(cw)) = (
                    data.get(p_at..p_at + p_len),
                    data.get(c_at..c_at + c_len),
                ) {
                    buf.extend_from_slice(&d.cand_idx.to_le_bytes());
                    buf.extend_from_slice(&d.prop_len.to_le_bytes());
                    buf.extend_from_slice(&d.call_len.to_le_bytes());
                    buf.extend_from_slice(pw);
                    buf.extend_from_slice(cw);
                }
            }
        }
        (buf, hot_units, reg_count)
    };

    let watch_epoch = match cached_watch_epoch {
        Some(ep) => ep,
        None => epoch_global
            .and_then(|g| g.get(&mut *store).i32())
            .unwrap_or(0),
    };
    let now_tsc = (store.data().callbacks.read_tsc)();
    let Some(resp) = host_dynamic_rpc_store(
        store,
        REQ_SUB_SUBMIT_SUPER_TIER2,
        watch_epoch as u32 as u64,
        hot_unit_count as u64,
        registered_unit_count as u64,
        &req_buf,
    ) else {
        store.data_mut().dynamic.tier2_disabled = true;
        return;
    };
    let mut cur = Cursor(&resp);
    match cur.read_u8().ok() {
        Some(ACTION_TIER2_PENDING) => {
            let dyn_st = &mut store.data_mut().dynamic;
            dyn_st.tier2_super_in_flight = true;
            dyn_st.tier2_pending_jobs = dyn_st.tier2_pending_jobs.saturating_add(1);
            dyn_st.tier2_last_poll_tsc = now_tsc;
        }
        Some(ACTION_TIER2_READY) => {
            let _ = decode_and_install_tier2_super_batch(&mut cur, store, base_rt);
        }
        Some(ACTION_TIER2_SKIP) | _ => {}
    }
}

// ---------------------------------------------------------------------------
// `offscript:js::script_source` over `HC_HOST_CALL` (for `Function.prototype.toString`)
// ---------------------------------------------------------------------------

enum Ring0ModuleLoad {
    Immediate(Func),
    RewriteToModule {
        key: String,
        key_utf16: Vec<u8>,
        source_utf16: Vec<u8>,
    },
    Delegate,
}

fn decode_utf16le_str(bytes: &[u8]) -> Option<String> {
    if bytes.len() % 2 != 0 {
        return None;
    }
    let iter = bytes
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]));
    char::decode_utf16(iter).collect::<core::result::Result<String, _>>().ok()
}

fn encode_utf16le_str(s: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len() * 2);
    for u in s.encode_utf16() {
        out.extend_from_slice(&u.to_le_bytes());
    }
    out
}

fn normalize_ring0_module_path(referrer: &str, specifier: &str) -> Option<String> {
    let spec = specifier.strip_prefix("file://").unwrap_or(specifier);
    let raw = if spec.starts_with('/') {
        String::from(spec)
    } else if spec.starts_with("./") || spec.starts_with("../") {
        let ref_clean = referrer.strip_prefix("file://").unwrap_or(referrer);
        let base_dir = if let Some((dir, _)) = ref_clean.rsplit_once('/') {
            if dir.is_empty() { "/" } else { dir }
        } else {
            "/nvme"
        };
        alloc::format!("{base_dir}/{spec}")
    } else {
        return None;
    };
    let mut parts: Vec<&str> = Vec::new();
    for seg in raw.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            other => parts.push(other),
        }
    }
    let mut norm = String::from("/");
    for (i, seg) in parts.iter().enumerate() {
        if i > 0 {
            norm.push('/');
        }
        norm.push_str(seg);
    }
    if norm.starts_with("/nvme/") || norm.starts_with("/tmp/") {
        Some(norm)
    } else {
        None
    }
}

fn make_ring0_literal_func(
    caller: &mut Caller<'_, UnikernelHostState>,
    rt: Instance,
    utf16_bytes: &[u8],
    module_failed: bool,
) -> Result<Func> {
    let s = make_host_string(caller, rt, utf16_bytes)?;
    if module_failed {
        let tag = AnyRef::from_i31(&mut *caller, I31::wrapping_u32(0));
        rt.get_global(&mut *caller, "global/fs_dynamic_flags")
            .ok_or_else(|| format_err!("missing global/fs_dynamic_flags"))?
            .set(&mut *caller, Val::AnyRef(Some(tag)))?;
    }
    rt.get_global(&mut *caller, "global/fs_dynamic_value")
        .ok_or_else(|| format_err!("missing global/fs_dynamic_value"))?
        .set(&mut *caller, s)?;
    rt.get_func(&mut *caller, "func/fs_dynamic_literal")
        .ok_or_else(|| format_err!("missing func/fs_dynamic_literal"))
}

fn quote_js_string_literal(s: &str) -> String {
    use core::fmt::Write as _;
    let mut out = String::with_capacity(s.len() + 16);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn read_ring0_fs_file(state: &mut UnikernelHostState, norm_path: &str) -> core::result::Result<Vec<u8>, &'static str> {
    const MAX_MOD_BYTES: usize = 8 << 20;
    if let Some(sub) = norm_path.strip_prefix("/tmp/") {
        return match state.wasi.tmpfs.get(sub) {
            Some(crate::wasi::TmpNode {
                kind: crate::wasi::TmpKind::File(bytes),
                ..
            }) => Ok(bytes.clone()),
            Some(_) => Err("EISDIR"),
            None => Err("ENOENT"),
        };
    }
    if let Some(sub) = norm_path.strip_prefix("/nvme/") {
        if crate::wasi::nvme_system(state).is_none() {
            return Err("ENOENT");
        }
        return crate::wasi::nvme_node_read_file(
            state,
            &crate::wasi::NvmePath::Volume(sub),
            MAX_MOD_BYTES,
        )
        .map_err(|_| "ENOENT");
    }
    Err("ENOENT")
}

fn try_resolve_ring0_module_load(
    caller: &mut Caller<'_, UnikernelHostState>,
    rt: Instance,
    flags: i32,
    module_realm: i32,
    param_bytes: &[u8],
    body_bytes: &[u8],
) -> Result<Ring0ModuleLoad> {
    let Some(referrer) = decode_utf16le_str(param_bytes) else {
        return Ok(Ring0ModuleLoad::Delegate);
    };
    if flags == 8 {
        let base_key = referrer
            .strip_prefix("json:")
            .or_else(|| referrer.strip_prefix("text:"))
            .unwrap_or(&referrer);
        if base_key.starts_with("/nvme/") || base_key.starts_with("/tmp/") {
            let url = alloc::format!("file://{base_key}");
            let u16s = encode_utf16le_str(&url);
            return Ok(Ring0ModuleLoad::Immediate(make_ring0_literal_func(
                caller, rt, &u16s, false,
            )?));
        }
        return Ok(Ring0ModuleLoad::Delegate);
    }
    let Some(specifier) = decode_utf16le_str(body_bytes) else {
        return Ok(Ring0ModuleLoad::Delegate);
    };
    let Some(path) = normalize_ring0_module_path(&referrer, &specifier) else {
        return Ok(Ring0ModuleLoad::Delegate);
    };
    let mod_kind = flags & 15;
    let key = match mod_kind {
        1 => alloc::format!("json:{path}"),
        2 => alloc::format!("text:{path}"),
        _ => path.clone(),
    };
    let _ = append_names_sync_check_gen(caller);
    if caller
        .data()
        .dynamic
        .loaded_ring0_modules
        .contains_key(&(module_realm, key.clone()))
    {
        let u16s = encode_utf16le_str(&key);
        return Ok(Ring0ModuleLoad::Immediate(make_ring0_literal_func(
            caller, rt, &u16s, false,
        )?));
    }
    let raw_bytes = match read_ring0_fs_file(caller.data_mut(), &path) {
        Ok(b) => b,
        Err(code) => {
            let msg = alloc::format!("Cannot load module {specifier}: {code}");
            let u16s = encode_utf16le_str(&msg);
            return Ok(Ring0ModuleLoad::Immediate(make_ring0_literal_func(
                caller, rt, &u16s, true,
            )?));
        }
    };
    let Ok(text) = core::str::from_utf8(&raw_bytes) else {
        let msg = alloc::format!("Cannot load module {specifier}: invalid UTF-8");
        let u16s = encode_utf16le_str(&msg);
        return Ok(Ring0ModuleLoad::Immediate(make_ring0_literal_func(
            caller, rt, &u16s, true,
        )?));
    };
    let source = match mod_kind {
        1 => alloc::format!(
            "export default __es.module_parse({});",
            quote_js_string_literal(text)
        ),
        2 => alloc::format!("export default {};", quote_js_string_literal(text)),
        _ => String::from(text),
    };
    let key_utf16 = encode_utf16le_str(&key);
    let source_utf16 = encode_utf16le_str(&source);
    Ok(Ring0ModuleLoad::RewriteToModule {
        key,
        key_utf16,
        source_utf16,
    })
}

fn append_names_sync_check_gen(caller: &mut Caller<'_, UnikernelHostState>) {
    let resume_gen = unsafe {
        let ctrl = SLOT2_GPA as *const ControlPage;
        read_volatile(&raw const (*ctrl).resume_generation)
    };
    let st = &mut caller.data_mut().dynamic;
    if st.synced_resume_gen != resume_gen {
        st.synced_resume_gen = resume_gen;
        st.synced_name_count = 0;
        st.synced_last_offset = 0;
        st.loaded_ring0_modules.clear();
    }
}

pub(crate) fn fetch_script_source(
    caller: &mut Caller<'_, UnikernelHostState>,
    low: i32,
    high: i32,
    length: i32,
    start: i32,
    destination: i32,
    count: i32,
) -> Result<i32> {
    if !dynamic_enabled(caller.data()) {
        return Ok(-1);
    }
    if length < 0 || start < 0 || count < 0 || destination < 0 {
        return Ok(-1);
    }
    let Some(mem) = caller.get_export("memory").and_then(Extern::into_memory) else {
        return Ok(-1);
    };
    let byte_len = match (count as usize).checked_mul(2) {
        Some(n) => n,
        None => return Ok(-1),
    };
    let dst = destination as usize;
    if dst
        .checked_add(byte_len)
        .is_none_or(|e| e > mem.data_size(&*caller))
    {
        return Ok(-1);
    }
    let hash = u64::from(low as u32) | (u64::from(high as u32) << 32);
    let req = HostCallRequest {
        op: HOST_OP_DYNAMIC_SCRIPT_SOURCE,
        flags: 0,
        arg0: hash,
        arg1: u64::from(length as u32) | (u64::from(start as u32) << 32),
        arg2: u64::from(count as u32),
        req_gpa: 0,
        req_len: 0,
        _pad: 0,
    };
    if self_hosted_compiler_present() {
        // Sources of dynamic code live in the compiler that compiled it.
        if caller.data().dynamic.compiler.is_none() {
            return Ok(-1);
        }
        let (status, payload) =
            self_hosted_call(caller, req.op, req.flags, [req.arg0, req.arg1, req.arg2], &[])?;
        if status < 0 || payload.len() != byte_len {
            return Ok(-1);
        }
        mem.data_mut(&mut *caller)[dst..dst + byte_len].copy_from_slice(&payload);
        return Ok(count);
    }
    let host_call = caller.data().callbacks.host_call;
    let (resp, payload) = (host_call)(&req);
    if resp.status < 0 || payload.len() != byte_len {
        return Ok(-1);
    }
    if !payload.is_empty() {
        mem.data_mut(&mut *caller)[dst..dst + byte_len].copy_from_slice(payload);
    }
    Ok(count)
}
