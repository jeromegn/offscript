//! `#![no_std]` Ring-0 guest dynamic linker, `W^X` code loader, and Tier-0 ->
//! Native Cranelift tier-up bridge over synchronous `HC_HOST_CALL` (`0x0500..=0x05ff`).
//!
//! All parsing (`oxc`), JS->Wasm lowering (`tarnik_ast`), and Cranelift `.cwasm`
//! compilation happen on the host. The guest stays tiny (`< 2.0 MiB` RX `PT_LOAD`)
//! while linking units into the live `Store`, mapping dynamic `.cwasm` buffers
//! into `PML4[1..256]` with hardware `W^X` (`RW -> RX -> RO+NX`), and reclaiming
//! unreferenced dynamic instances & physical 4 KiB frames via `release_instances`.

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
    AnyRef, ArrayRef, ArrayRefPre, Caller, Extern, Func, Global, HeapType, I31, Instance, Memory,
    Module, Result, StorageType, Store, StructType, Table, Val, ValType, bail, ensure, format_err,
};

use crate::UnikernelHostState;

const UNSUPPORTED: i32 = 2;

const PART_KIND: i32 = -4;
const LAZY_KIND: i32 = 10;
const LAZY_DEMAND: i32 = 2;

const REQ_SUB_COMPILE_DYNAMIC: u32 = 0;
const REQ_SUB_EMIT_TIER0: u32 = 1;
const REQ_SUB_COMPILE_LAZY: u32 = 2;

const ACTION_ERROR: u8 = 0;
const ACTION_RESYNC_NAMES: u8 = 1;
const ACTION_NEED_ARENA: u8 = 2;
const ACTION_LITERAL: u8 = 3;
const ACTION_EMIT_TIER0: u8 = 4;
const ACTION_COMPILED_UNIT: u8 = 5;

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
    if (store.data().host_cap_flags & HOST_CAP_DYNAMIC) == 0 {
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
    caller: &Caller<'_, UnikernelHostState>,
    sub_kind: u32,
    arg0: u64,
    arg1: u64,
    arg2: u64,
    req_buf: &[u8],
) -> Result<Vec<u8>> {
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

fn notify_host_retire_namespace(caller: &Caller<'_, UnikernelHostState>, base: u32) {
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

    let module_realm = if is_module_kind {
        global_i32(caller, rt, "global/fs_realm_tag")?
    } else {
        0
    };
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
                return finish_compiled_unit(
                    caller,
                    rt,
                    memory,
                    data_start,
                    table_length as u32,
                    cache_key,
                    synced_count,
                    synced_last,
                    &mut cur,
                );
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
    }

    Ok(entry)
}

// ---------------------------------------------------------------------------
// `offscript:js::script_source` over `HC_HOST_CALL` (for `Function.prototype.toString`)
// ---------------------------------------------------------------------------

pub(crate) fn fetch_script_source(
    caller: &mut Caller<'_, UnikernelHostState>,
    low: i32,
    high: i32,
    length: i32,
    start: i32,
    destination: i32,
    count: i32,
) -> Result<i32> {
    if (caller.data().host_cap_flags & HOST_CAP_DYNAMIC) == 0 {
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
