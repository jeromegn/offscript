//! Ring-0 virtual memory manager for Wasmtime's `custom-virtual-memory` C ABI
//! and hardware trap dispatch (`custom-native-signals`).
//!
//! Virtual reservations (`prot_flags == 0`) AND accessible mappings
//! (`PROT_READ | PROT_WRITE`, including linear-memory heaps and dynamic
//! `.cwasm` code buffers) reserve canonical 64 KiB-aligned virtual spans in
//! `PML4[2..256]` (`0x0000_0102_0000_0000 .. 0x0000_8000_0000_0000`, ~127 TiB)
//! without eagerly allocating physical Slot 3 frames.
//!
//! The fixed zone `[LAZY_VMA_MIN, VIRT_ARENA_BASE)` (`2 GiB .. 1 TiB + 8 GiB`) is only
//! handed out at exact addresses by [`wasmtime_mmap_new_at`], for
//! `Config::unikernel_fixed_gc_heap`: the Generational GC `CardTable`
//! (`8 MiB + 4 KiB` at `0x8000_0000`, `PDPT0[2]`) and the GC heap (base
//! `0x0100_0000_0000`, `PML4[2]`, with its 2 GiB pre-guard below it), so that
//! compiled code bakes both in and its card mark is `mov byte [a >> 9], 1`.
//!
//! Accessible virtual intervals are tracked in a small static, allocation-free
//! sorted VMA table (`MAX_VMAS = 64` in `.bss`). On a non-present `#PF`,
//! [`try_demand_commit`] checks the VMA table, allocates a single zeroed 4 KiB
//! Slot 3 frame (lock-free, no `dlmalloc`!), maps the PTE, and returns via
//! `iretq` with 0 `VMEXIT`s. Faults on guard pages (`prot == 0`) or protection
//! violations are forwarded to Wasmtime's [`TRAP_HANDLER`] via
//! [`dispatch_wasm_trap`].

use alloc::vec::Vec;
use core::arch::asm;
use core::cell::UnsafeCell;
use core::ptr;
use core::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use offscript_unikernel_abi::{PAGE_SIZE, PML4_GPA};

const PTE_P: u64 = 1 << 0;
const PTE_RW: u64 = 1 << 1;
const PTE_NX: u64 = 1 << 63;
const ADDR_MASK: u64 = 0x000f_ffff_ffff_f000;

const PF_ERR_PRESENT: u64 = 1 << 0;
const PF_ERR_WRITE: u64 = 1 << 1;
const PF_ERR_INSTR: u64 = 1 << 4;

pub(crate) const WASMTIME_PROT_READ: u32 = 1 << 0;
pub(crate) const WASMTIME_PROT_WRITE: u32 = 1 << 1;
pub(crate) const WASMTIME_PROT_EXEC: u32 = 1 << 2;
const WASMTIME_PROT_MASK: u32 = WASMTIME_PROT_READ | WASMTIME_PROT_WRITE | WASMTIME_PROT_EXEC;

/// Lowest lazily committed virtual address: everything below is the boot-time
/// identity map (Slots 0-3 in `PDPT0[0..2]`, 2 MiB/4 KiB pages) that the `#PF`
/// handler must never touch. `[LAZY_VMA_MIN, VIRT_ARENA_BASE)` is the fixed zone
/// for [`wasmtime_mmap_new_at`].
pub(crate) const LAZY_VMA_MIN: u64 = 0x0000_0000_8000_0000;
/// Base of the canonical lower-half bump reservation arena (`PML4[2..256]`,
/// ~127 TiB): right above the fixed GC heap window
/// `[0x0100_0000_0000, 0x0102_0000_0000)` (4 GiB heap + up to 4 GiB guard), in
/// the same `PML4[2]` entry so both share one PDPT page-table frame.
pub(crate) const VIRT_ARENA_BASE: u64 = 0x0000_0102_0000_0000;
pub(crate) const VIRT_ARENA_END: u64 = 0x0000_8000_0000_0000;
/// 64 KiB alignment satisfies 4 KiB paging, Wasm pages, and Generational GC `CARD_SIZE`.
const VIRT_ALIGN: u64 = 64 * 1024;

static VIRT_NEXT: AtomicU64 = AtomicU64::new(VIRT_ARENA_BASE);
/// Intrusive singly-linked stack of recycled 4 KiB physical frames in Slot 3.
static FREE_FRAME_HEAD: AtomicU64 = AtomicU64::new(0);
/// Counter of lazily demand-committed 4 KiB pages (telemetry).
static DEMAND_COMMITS: AtomicU64 = AtomicU64::new(0);

#[inline]
pub fn demand_commit_count() -> u64 {
    DEMAND_COMMITS.load(Ordering::Relaxed)
}

// ---------------------------------------------------------------------------
// Allocation-Free Static VMA Table (Sorted, Non-Overlapping, Coalesced)
// ---------------------------------------------------------------------------

const STATIC_VMAS: usize = 64;
const MAX_OVERFLOW_VMAS: usize = 4096;

#[derive(Copy, Clone)]
struct Vma {
    start: u64,
    end: u64,
    prot: u32,
}

impl Vma {
    const EMPTY: Self = Self {
        start: 0,
        end: 0,
        prot: 0,
    };
}

struct VmaTable {
    len: usize,
    entries: [Vma; STATIC_VMAS],
    /// Materialized only when a workload keeps more than `STATIC_VMAS` live
    /// non-coalescing VMAs simultaneously (e.g. dozens of live dynamic `.cwasm`
    /// modules). Read-only in `#PF` (`lookup`), never allocated from an ISR.
    overflow: Vec<Vma>,
}

impl VmaTable {
    const fn new() -> Self {
        Self {
            len: 0,
            entries: [Vma::EMPTY; STATIC_VMAS],
            overflow: Vec::new(),
        }
    }

    #[inline]
    fn active_slice(&self) -> &[Vma] {
        if !self.overflow.is_empty() {
            &self.overflow
        } else {
            &self.entries[..self.len]
        }
    }

    #[inline]
    fn lookup(&self, addr: u64) -> u32 {
        let slice = self.active_slice();
        let mut lo = 0usize;
        let mut hi = slice.len();
        while lo < hi {
            let mid = lo + ((hi - lo) >> 1);
            let e = slice[mid];
            if addr < e.start {
                hi = mid;
            } else if addr >= e.end {
                lo = mid + 1;
            } else {
                return e.prot;
            }
        }
        0
    }

    fn set_range(&mut self, start: u64, end: u64, prot: u32) -> Result<(), ()> {
        if start >= end {
            return Ok(());
        }
        let prot = prot & WASMTIME_PROT_MASK;

        // Fast allocation-free inline path when staying within STATIC_VMAS (64).
        if self.overflow.is_empty() && self.len + 2 <= STATIC_VMAS {
            let mut out = [Vma::EMPTY; STATIC_VMAS];
            let mut out_len = 0usize;
            let mut inserted = prot == 0;

            let push = |out: &mut [Vma; STATIC_VMAS], len: &mut usize, v: Vma| -> Result<(), ()> {
                if v.start >= v.end || v.prot == 0 {
                    return Ok(());
                }
                if *len > 0 {
                    let prev = &mut out[*len - 1];
                    if prev.end == v.start && prev.prot == v.prot {
                        prev.end = v.end;
                        return Ok(());
                    }
                }
                if *len >= STATIC_VMAS {
                    return Err(());
                }
                out[*len] = v;
                *len += 1;
                Ok(())
            };

            let mut ok = true;
            for i in 0..self.len {
                let e = self.entries[i];
                if e.end <= start {
                    if push(&mut out, &mut out_len, e).is_err() {
                        ok = false;
                        break;
                    }
                    continue;
                }
                if !inserted && e.start >= start {
                    if push(&mut out, &mut out_len, Vma { start, end, prot }).is_err() {
                        ok = false;
                        break;
                    }
                    inserted = true;
                }
                if e.start >= end {
                    if push(&mut out, &mut out_len, e).is_err() {
                        ok = false;
                        break;
                    }
                    continue;
                }
                if e.start < start
                    && push(
                        &mut out,
                        &mut out_len,
                        Vma {
                            start: e.start,
                            end: start,
                            prot: e.prot,
                        },
                    )
                    .is_err()
                {
                    ok = false;
                    break;
                }
                if !inserted {
                    if push(&mut out, &mut out_len, Vma { start, end, prot }).is_err() {
                        ok = false;
                        break;
                    }
                    inserted = true;
                }
                if e.end > end
                    && push(
                        &mut out,
                        &mut out_len,
                        Vma {
                            start: end,
                            end: e.end,
                            prot: e.prot,
                        },
                    )
                    .is_err()
                {
                    ok = false;
                    break;
                }
            }
            if ok && !inserted && push(&mut out, &mut out_len, Vma { start, end, prot }).is_err() {
                ok = false;
            }
            if ok {
                self.entries[..out_len].copy_from_slice(&out[..out_len]);
                self.len = out_len;
                return Ok(());
            }
        }

        // Dynamic overflow path (non-ISR context only).
        let src: &[Vma] = if !self.overflow.is_empty() {
            &self.overflow
        } else {
            &self.entries[..self.len]
        };
        let mut out = Vec::with_capacity(src.len().saturating_add(2));
        let mut inserted = prot == 0;

        let push = |out: &mut Vec<Vma>, v: Vma| -> Result<(), ()> {
            if v.start >= v.end || v.prot == 0 {
                return Ok(());
            }
            if let Some(prev) = out.last_mut() {
                if prev.end == v.start && prev.prot == v.prot {
                    prev.end = v.end;
                    return Ok(());
                }
            }
            if out.len() >= MAX_OVERFLOW_VMAS {
                return Err(());
            }
            out.push(v);
            Ok(())
        };

        for &e in src {
            if e.end <= start {
                push(&mut out, e)?;
                continue;
            }
            if !inserted && e.start >= start {
                push(&mut out, Vma { start, end, prot })?;
                inserted = true;
            }
            if e.start >= end {
                push(&mut out, e)?;
                continue;
            }
            if e.start < start {
                push(
                    &mut out,
                    Vma {
                        start: e.start,
                        end: start,
                        prot: e.prot,
                    },
                )?;
            }
            if !inserted {
                push(&mut out, Vma { start, end, prot })?;
                inserted = true;
            }
            if e.end > end {
                push(
                    &mut out,
                    Vma {
                        start: end,
                        end: e.end,
                        prot: e.prot,
                    },
                )?;
            }
        }
        if !inserted {
            push(&mut out, Vma { start, end, prot })?;
        }

        if out.len() <= STATIC_VMAS {
            self.entries[..out.len()].copy_from_slice(&out);
            self.len = out.len();
            self.overflow.clear();
        } else {
            self.len = 0;
            self.overflow = out;
        }
        Ok(())
    }
}

struct SyncVmaTable(UnsafeCell<VmaTable>);
unsafe impl Sync for SyncVmaTable {}

/// Single-vCPU Ring-0 VMA table (lives in permanently mapped Slot 3 `.bss`).
static VMAS: SyncVmaTable = SyncVmaTable(UnsafeCell::new(VmaTable::new()));

#[inline]
fn vma_lookup(addr: u64) -> u32 {
    unsafe { (*VMAS.0.get()).lookup(addr) }
}

#[inline]
fn vma_set_range(start: u64, end: u64, prot: u32) -> Result<(), ()> {
    unsafe { (*VMAS.0.get()).set_range(start, end, prot) }
}

// ---------------------------------------------------------------------------
// Lock-Free Physical Frame Allocator & Page Table Helpers
// ---------------------------------------------------------------------------

pub(crate) fn alloc_frame_zeroed() -> Option<u64> {
    let mut head = FREE_FRAME_HEAD.load(Ordering::Acquire);
    while head != 0 {
        let next = unsafe { core::ptr::read_volatile(head as *const u64) };
        match FREE_FRAME_HEAD.compare_exchange_weak(head, next, Ordering::AcqRel, Ordering::Acquire)
        {
            Ok(_) => {
                // Recycled frame already has a warm host NPT entry; zero once in guest.
                unsafe {
                    crate::mem::memset(head as *mut _, 0, PAGE_SIZE as usize);
                }
                return Some(head);
            }
            Err(actual) => head = actual,
        }
    }
    // Fresh frame above high-watermark: already zeroed by the host Linux kernel.
    crate::alloc_pages_zeroed(PAGE_SIZE as usize).map(|p| p as u64)
}

unsafe fn free_frame(gpa: u64) {
    let mut head = FREE_FRAME_HEAD.load(Ordering::Relaxed);
    loop {
        unsafe {
            core::ptr::write_volatile(gpa as *mut u64, head);
        }
        match FREE_FRAME_HEAD.compare_exchange_weak(head, gpa, Ordering::Release, Ordering::Relaxed)
        {
            Ok(_) => return,
            Err(actual) => head = actual,
        }
    }
}

#[inline]
fn prot_to_pte_flags(prot_flags: u32) -> u64 {
    let mut flags = PTE_P;
    if (prot_flags & WASMTIME_PROT_WRITE) != 0 {
        flags |= PTE_RW;
    }
    if (prot_flags & WASMTIME_PROT_EXEC) == 0 {
        flags |= PTE_NX;
    }
    flags
}

#[inline]
unsafe fn ensure_next_table(parent_gpa: u64, idx: usize) -> Option<u64> {
    let entry_ptr = (parent_gpa as *mut u64).wrapping_add(idx);
    let cur = unsafe { core::ptr::read_volatile(entry_ptr) };
    if (cur & PTE_P) != 0 {
        return Some(cur & ADDR_MASK);
    }
    let table_gpa = alloc_frame_zeroed()?;
    unsafe {
        core::ptr::write_volatile(entry_ptr, table_gpa | PTE_P | PTE_RW);
    }
    Some(table_gpa)
}

/// Demand-commit a single 4 KiB page from `#PF` if `cr2` falls in an accessible
/// lazy VMA and the faulting access matches its recorded protections.
pub fn try_demand_commit(cr2: u64, error_code: u64) -> bool {
    // Only non-present faults can be demand-committed; protection violations are real traps.
    if (error_code & PF_ERR_PRESENT) != 0 {
        return false;
    }
    if !(LAZY_VMA_MIN..VIRT_ARENA_END).contains(&cr2) {
        return false;
    }
    let prot = vma_lookup(cr2);
    if prot == 0 {
        return false;
    }
    if (error_code & PF_ERR_WRITE) != 0 && (prot & WASMTIME_PROT_WRITE) == 0 {
        return false;
    }
    if (error_code & PF_ERR_INSTR) != 0 && (prot & WASMTIME_PROT_EXEC) == 0 {
        return false;
    }

    let vaddr = cr2 & !(PAGE_SIZE - 1);
    let pml4_idx = ((vaddr >> 39) & 0x1ff) as usize;
    let pdpt_idx = ((vaddr >> 30) & 0x1ff) as usize;
    let pd_idx = ((vaddr >> 21) & 0x1ff) as usize;
    let pt_idx = ((vaddr >> 12) & 0x1ff) as usize;
    let flags = prot_to_pte_flags(prot);

    unsafe {
        let Some(pdpt) = ensure_next_table(PML4_GPA, pml4_idx) else {
            return false;
        };
        let Some(pd) = ensure_next_table(pdpt, pdpt_idx) else {
            return false;
        };
        let Some(pt) = ensure_next_table(pd, pd_idx) else {
            return false;
        };
        let pte_ptr = (pt as *mut u64).add(pt_idx);
        let cur = core::ptr::read_volatile(pte_ptr);
        if (cur & PTE_P) == 0 {
            let Some(frame) = alloc_frame_zeroed() else {
                return false;
            };
            core::ptr::write_volatile(pte_ptr, frame | flags);
            DEMAND_COMMITS.fetch_add(1, Ordering::Relaxed);
        } else {
            core::ptr::write_volatile(pte_ptr, (cur & ADDR_MASK) | flags);
            asm!("invlpg [{}]", in(reg) vaddr, options(nostack, preserves_flags));
        }
    }
    true
}

/// Update hardware PTE flags ONLY for pages already present in `[vaddr_start, end)`.
/// Non-present pages remain lazy and will be committed on first touch with the new VMA prot.
fn update_present_ptes(vaddr_start: u64, len: u64, prot_flags: u32) {
    let end = vaddr_start.saturating_add(len);
    let flags = prot_to_pte_flags(prot_flags);
    let mut vaddr = vaddr_start & !(PAGE_SIZE - 1);
    while vaddr < end {
        let pml4_idx = ((vaddr >> 39) & 0x1ff) as usize;
        let pml4e = unsafe { core::ptr::read_volatile((PML4_GPA as *const u64).add(pml4_idx)) };
        if (pml4e & PTE_P) == 0 {
            vaddr = ((vaddr >> 39) + 1) << 39;
            continue;
        }
        let pdpt = pml4e & ADDR_MASK;
        let pdpt_idx = ((vaddr >> 30) & 0x1ff) as usize;
        let pdpte = unsafe { core::ptr::read_volatile((pdpt as *const u64).add(pdpt_idx)) };
        if (pdpte & PTE_P) == 0 {
            vaddr = ((vaddr >> 30) + 1) << 30;
            continue;
        }
        let pd = pdpte & ADDR_MASK;
        let pd_idx = ((vaddr >> 21) & 0x1ff) as usize;
        let pde = unsafe { core::ptr::read_volatile((pd as *const u64).add(pd_idx)) };
        if (pde & PTE_P) == 0 {
            vaddr = ((vaddr >> 21) + 1) << 21;
            continue;
        }
        let pt = pde & ADDR_MASK;
        let pt_idx = ((vaddr >> 12) & 0x1ff) as usize;
        unsafe {
            let pte_ptr = (pt as *mut u64).add(pt_idx);
            let cur = core::ptr::read_volatile(pte_ptr);
            if (cur & PTE_P) != 0 {
                core::ptr::write_volatile(pte_ptr, (cur & ADDR_MASK) | flags);
                asm!("invlpg [{}]", in(reg) vaddr, options(nostack, preserves_flags));
            }
        }
        vaddr += PAGE_SIZE;
    }
}

fn unmap_range(vaddr_start: u64, len: u64) {
    let end = vaddr_start.saturating_add(len);
    let mut vaddr = vaddr_start & !(PAGE_SIZE - 1);
    while vaddr < end {
        let pml4_idx = ((vaddr >> 39) & 0x1ff) as usize;
        let pml4e = unsafe { core::ptr::read_volatile((PML4_GPA as *const u64).add(pml4_idx)) };
        if (pml4e & PTE_P) == 0 {
            vaddr = ((vaddr >> 39) + 1) << 39;
            continue;
        }
        let pdpt = pml4e & ADDR_MASK;
        let pdpt_idx = ((vaddr >> 30) & 0x1ff) as usize;
        let pdpte = unsafe { core::ptr::read_volatile((pdpt as *const u64).add(pdpt_idx)) };
        if (pdpte & PTE_P) == 0 {
            vaddr = ((vaddr >> 30) + 1) << 30;
            continue;
        }
        let pd = pdpte & ADDR_MASK;
        let pd_idx = ((vaddr >> 21) & 0x1ff) as usize;
        let pde = unsafe { core::ptr::read_volatile((pd as *const u64).add(pd_idx)) };
        if (pde & PTE_P) == 0 {
            vaddr = ((vaddr >> 21) + 1) << 21;
            continue;
        }
        let pt = pde & ADDR_MASK;
        let pt_idx = ((vaddr >> 12) & 0x1ff) as usize;
        unsafe {
            let pte_ptr = (pt as *mut u64).add(pt_idx);
            let cur = core::ptr::read_volatile(pte_ptr);
            if (cur & PTE_P) != 0 {
                core::ptr::write_volatile(pte_ptr, 0);
                asm!("invlpg [{}]", in(reg) vaddr, options(nostack, preserves_flags));
                free_frame(cur & ADDR_MASK);
            }
        }
        vaddr += PAGE_SIZE;
    }
}

// ---------------------------------------------------------------------------
// Wasmtime `custom-virtual-memory` C ABI
// ---------------------------------------------------------------------------

#[repr(C)]
pub struct WasmtimeMemoryImage {
    _unused: [u8; 0],
}

#[unsafe(no_mangle)]
pub extern "C" fn wasmtime_page_size() -> usize {
    PAGE_SIZE as usize
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wasmtime_mmap_new(
    size: usize,
    prot_flags: u32,
    ret: &mut *mut u8,
) -> i32 {
    let aligned_size = ((size.max(PAGE_SIZE as usize) as u64) + PAGE_SIZE - 1) & !(PAGE_SIZE - 1);
    let span = (aligned_size + VIRT_ALIGN - 1) & !(VIRT_ALIGN - 1);
    let vaddr = VIRT_NEXT.fetch_add(span, Ordering::Relaxed);
    let Some(end) = vaddr.checked_add(span) else {
        return -1;
    };
    if end > VIRT_ARENA_END {
        return -1;
    }
    let prot = prot_flags & WASMTIME_PROT_MASK;
    if prot != 0 && vma_set_range(vaddr, vaddr + aligned_size, prot).is_err() {
        return -1;
    }
    *ret = vaddr as *mut u8;
    0
}

// ---------------------------------------------------------------------------
// Fixed-Address Reservations (`Config::unikernel_fixed_gc_heap`)
// ---------------------------------------------------------------------------

/// The GC heap (pre-guard + 4 GiB + guard) and the card table: one `Store`
/// per VM, so two live reservations, with room for a dropped-and-recreated
/// pair while the old one is torn down.
const MAX_FIXED_RESERVATIONS: usize = 4;

struct FixedReservations {
    entries: [(u64, u64); MAX_FIXED_RESERVATIONS],
}

struct SyncFixedReservations(UnsafeCell<FixedReservations>);
unsafe impl Sync for SyncFixedReservations {}

/// Every live mapping in the fixed zone, accessible or not (the VMA table only
/// records accessible ranges, so it cannot detect an overlapping reservation).
static FIXED_RESERVATIONS: SyncFixedReservations =
    SyncFixedReservations(UnsafeCell::new(FixedReservations {
        entries: [(0, 0); MAX_FIXED_RESERVATIONS],
    }));

/// Map `size` bytes at exactly `addr` in the fixed zone
/// `[LAZY_VMA_MIN, VIRT_ARENA_BASE)`, lazily committed like
/// [`wasmtime_mmap_new`]. Fails without side effects if `addr` is unaligned,
/// outside the zone, or overlaps a live fixed mapping.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wasmtime_mmap_new_at(addr: *mut u8, size: usize, prot_flags: u32) -> i32 {
    let start = addr as u64;
    if start & (PAGE_SIZE - 1) != 0 || size == 0 {
        return -1;
    }
    let len = (size as u64 + PAGE_SIZE - 1) & !(PAGE_SIZE - 1);
    let Some(end) = start.checked_add(len) else {
        return -1;
    };
    if start < LAZY_VMA_MIN || end > VIRT_ARENA_BASE {
        return -1;
    }
    let table = unsafe { &mut *FIXED_RESERVATIONS.0.get() };
    if table
        .entries
        .iter()
        .any(|&(s, e)| s < e && s < end && start < e)
    {
        return -1;
    }
    let Some(slot) = table.entries.iter_mut().find(|(s, e)| s >= e) else {
        return -1;
    };
    let prot = prot_flags & WASMTIME_PROT_MASK;
    if prot != 0 && vma_set_range(start, end, prot).is_err() {
        return -1;
    }
    *slot = (start, end);
    0
}

/// Forget the fixed-zone reservations that `[start, end)` unmaps entirely.
fn release_fixed_reservations(start: u64, end: u64) {
    if start >= VIRT_ARENA_BASE || end <= LAZY_VMA_MIN {
        return;
    }
    let table = unsafe { &mut *FIXED_RESERVATIONS.0.get() };
    for entry in &mut table.entries {
        if entry.0 < entry.1 && start <= entry.0 && entry.1 <= end {
            *entry = (0, 0);
        }
    }
}

// ---------------------------------------------------------------------------
// Dynamic `.cwasm` Code Buffer Allocator (`PML4[2..256]` 4 KiB W^X Arena)
// ---------------------------------------------------------------------------

const MAX_RECYCLED_CODE_SPANS: usize = 32;

struct RecycledCodeSpans {
    len: usize,
    entries: [(u64, u64); MAX_RECYCLED_CODE_SPANS],
}

impl RecycledCodeSpans {
    const fn new() -> Self {
        Self {
            len: 0,
            entries: [(0, 0); MAX_RECYCLED_CODE_SPANS],
        }
    }

    fn take(&mut self, aligned_size: u64) -> Option<u64> {
        let mut best: Option<(usize, u64)> = None;
        for i in 0..self.len {
            let (_, span) = self.entries[i];
            if span >= aligned_size && span <= aligned_size.saturating_mul(4).max(VIRT_ALIGN) {
                if best.is_none_or(|(_, bspan)| span < bspan) {
                    best = Some((i, span));
                }
            }
        }
        let (idx, _) = best?;
        let vaddr = self.entries[idx].0;
        self.len -= 1;
        self.entries[idx] = self.entries[self.len];
        self.entries[self.len] = (0, 0);
        Some(vaddr)
    }

    fn push(&mut self, vaddr: u64, span: u64) {
        if self.len < MAX_RECYCLED_CODE_SPANS {
            self.entries[self.len] = (vaddr, span);
            self.len += 1;
        }
    }
}

struct SyncRecycledCodeSpans(UnsafeCell<RecycledCodeSpans>);
unsafe impl Sync for SyncRecycledCodeSpans {}

static RECYCLED_CODE_SPANS: SyncRecycledCodeSpans =
    SyncRecycledCodeSpans(UnsafeCell::new(RecycledCodeSpans::new()));

/// Allocate a 4 KiB-page-aligned `PROT_READ | PROT_WRITE` buffer inside
/// `PML4[2..256]` for a dynamically compiled `.cwasm` module, avoiding any
/// split of `PD1` 2 MiB hugepages shared with `dlmalloc`.
pub(crate) fn alloc_code_buf(size: usize) -> Option<*mut u8> {
    if size == 0 {
        return None;
    }
    let aligned_size = ((size as u64) + PAGE_SIZE - 1) & !(PAGE_SIZE - 1);
    let span = (aligned_size + VIRT_ALIGN - 1) & !(VIRT_ALIGN - 1);
    let reused = unsafe { (*RECYCLED_CODE_SPANS.0.get()).take(aligned_size) };
    if let Some(vaddr) = reused {
        if vma_set_range(vaddr, vaddr + aligned_size, WASMTIME_PROT_READ | WASMTIME_PROT_WRITE)
            .is_ok()
        {
            return Some(vaddr as *mut u8);
        }
        return None;
    }
    let mut ptr = ptr::null_mut();
    let rc = unsafe {
        wasmtime_mmap_new(
            size,
            WASMTIME_PROT_READ | WASMTIME_PROT_WRITE,
            &mut ptr,
        )
    };
    if rc == 0 && !ptr.is_null() {
        let _ = span;
        Some(ptr)
    } else {
        None
    }
}

/// Unmap a dynamic `.cwasm` code buffer, recycle its 4 KiB physical Slot 3
/// frames back to `FREE_FRAME_HEAD`, and retain its virtual span for reuse so
/// page-table frames do not grow across repeated `eval()` calls.
pub(crate) fn free_code_buf(ptr: *mut u8, size: usize) {
    if ptr.is_null() || size == 0 {
        return;
    }
    let aligned_size = ((size as u64) + PAGE_SIZE - 1) & !(PAGE_SIZE - 1);
    let span = (aligned_size + VIRT_ALIGN - 1) & !(VIRT_ALIGN - 1);
    unsafe {
        wasmtime_munmap(ptr, size);
        (*RECYCLED_CODE_SPANS.0.get()).push(ptr as u64, span);
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wasmtime_mmap_remap(
    addr: *mut u8,
    size: usize,
    prot_flags: u32,
) -> i32 {
    if addr.is_null() {
        return -1;
    }
    if size == 0 {
        return 0;
    }
    let start = (addr as u64) & !(PAGE_SIZE - 1);
    let len = (size as u64 + PAGE_SIZE - 1) & !(PAGE_SIZE - 1);
    let Some(end) = start.checked_add(len) else {
        return -1;
    };
    unmap_range(start, len);
    let prot = prot_flags & WASMTIME_PROT_MASK;
    if vma_set_range(start, end, prot).is_err() {
        return -1;
    }
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wasmtime_munmap(ptr: *mut u8, size: usize) -> i32 {
    if !ptr.is_null() && size > 0 {
        let start = (ptr as u64) & !(PAGE_SIZE - 1);
        let len = (size as u64 + PAGE_SIZE - 1) & !(PAGE_SIZE - 1);
        let end = start.saturating_add(len);
        let _ = vma_set_range(start, end, 0);
        unmap_range(start, len);
        release_fixed_reservations(start, end);
    }
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wasmtime_mprotect(
    ptr: *mut u8,
    size: usize,
    prot_flags: u32,
) -> i32 {
    if ptr.is_null() {
        return -1;
    }
    if size == 0 {
        return 0;
    }
    let vaddr = ptr as u64;
    if vaddr >= LAZY_VMA_MIN {
        let start = vaddr & !(PAGE_SIZE - 1);
        let len = (size as u64 + PAGE_SIZE - 1) & !(PAGE_SIZE - 1);
        let Some(end) = start.checked_add(len) else {
            return -1;
        };
        let prot = prot_flags & WASMTIME_PROT_MASK;
        if vma_set_range(start, end, prot).is_err() {
            return -1;
        }
        if prot == 0 {
            unmap_range(start, len);
        } else {
            update_present_ptes(start, len, prot);
        }
        0
    } else if (prot_flags & WASMTIME_PROT_EXEC) != 0 {
        match crate::set_slot1_executable(ptr as *const u8, size, true) {
            Ok(()) => 0,
            Err(_) => -1,
        }
    } else {
        0
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wasmtime_memory_image_new(
    _ptr: *const u8,
    _len: usize,
    ret: &mut *mut WasmtimeMemoryImage,
) -> i32 {
    *ret = ptr::null_mut();
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wasmtime_memory_image_map_at(
    _image: *mut WasmtimeMemoryImage,
    _addr: *mut u8,
    _len: usize,
) -> i32 {
    -1
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wasmtime_memory_image_free(_image: *mut WasmtimeMemoryImage) {}

// ---------------------------------------------------------------------------
// Wasmtime `custom-native-signals` C ABI (`wasmtime_init_traps`)
// ---------------------------------------------------------------------------

pub type WasmtimeTrapHandler =
    extern "C" fn(ip: usize, fp: usize, has_faulting_addr: bool, faulting_addr: usize);

static TRAP_HANDLER: AtomicUsize = AtomicUsize::new(0);

#[cfg(feature = "vm-traps")]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wasmtime_init_traps(handler: WasmtimeTrapHandler) -> i32 {
    TRAP_HANDLER.store(handler as usize, Ordering::Release);
    0
}

/// Forward a Ring-0 CPU exception (`#PF`, `#DE`, `#UD`) to Wasmtime's registered
/// trap handler. Never returns if the fault originated from a Wasm trap PC.
pub fn dispatch_wasm_trap(ip: usize, fp: usize, has_faulting_addr: bool, faulting_addr: usize) {
    let raw = TRAP_HANDLER.load(Ordering::Acquire);
    if raw != 0 {
        let handler: WasmtimeTrapHandler = unsafe { core::mem::transmute(raw) };
        handler(ip, fp, has_faulting_addr, faulting_addr);
    }
}
