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
//! [`try_demand_commit`] checks the VMA table, allocates a zeroed Slot 3 frame
//! (lock-free, no `dlmalloc`!), maps it, and returns via `iretq` with 0
//! `VMEXIT`s. Writable data VMAs at or above the GC heap base that cover a whole
//! 2 MiB window get one 2 MiB-aligned frame and a 2 MiB `PTE_PS` PDE, so a
//! 2 MiB host page (THP) backs the window with a single combined TLB entry;
//! everything else gets a 4 KiB PTE (`docs/unikernel-stage1-hugepages.md`).
//! Faults on guard pages (`prot == 0`) or protection violations are forwarded
//! to Wasmtime's [`TRAP_HANDLER`] via [`dispatch_wasm_trap`].

use alloc::vec::Vec;
use core::cell::UnsafeCell;
use core::ptr;
use core::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use crate::ring::TlbBatch;
use offscript_unikernel_abi::{HUGE_PAGE_SIZE, PAGE_SIZE, PML4_GPA};

const PTE_P: u64 = 1 << 0;
const PTE_RW: u64 = 1 << 1;
const PTE_PWT: u64 = 1 << 3;
const PTE_PCD: u64 = 1 << 4;
const PTE_NX: u64 = 1 << 63;
const ADDR_MASK: u64 = 0x000f_ffff_ffff_f000;
/// 2 MiB leaf (`PDE.PS`).
const PTE_PS: u64 = 1 << 7;
/// Frame of a 2 MiB leaf PDE: bits 51:21. Clears `PTE_PS` (bit 7), the large
/// page PAT bit (12) and the reserved bits 20:13.
const HUGE_ADDR_MASK: u64 = 0x000f_ffff_ffe0_0000;
/// Flags this module installs on leaf entries (4 KiB PTE or 2 MiB PDE).
const LEAF_FLAGS: u64 = PTE_P | PTE_RW | PTE_NX;
/// Lowest address whose faults may be promoted to a 2 MiB stage-1 PDE: the
/// fixed GC heap base. The sparse card table (`0x8000_0000`, a few 4 KiB pages
/// touched) always stays 4 KiB.
const STAGE1_2M_MIN: u64 = 0x0000_0100_0000_0000;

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
/// Base of the canonical lower-half bump reservation arena (`PML4[4..256]`,
/// ~126 TiB): right above the fixed primary linear memory window
/// `[0x0200_0000_0000, 0x0202_0000_0000)` (4 GiB memory + up to 4 GiB guard),
/// so `[LAZY_VMA_MIN, VIRT_ARENA_BASE)` holds the card table (`0x8000_0000`),
/// the fixed GC heap (`0x0100_0000_0000`), and the fixed primary linear memory
/// (`0x0200_0000_0000`), while sharing `PML4[4]`'s PDPT frame with auxiliary
/// allocations.
pub(crate) const VIRT_ARENA_BASE: u64 = 0x0000_0202_0000_0000;
pub(crate) const VIRT_ARENA_END: u64 = 0x0000_8000_0000_0000;
/// 64 KiB alignment satisfies 4 KiB paging, Wasm pages, and Generational GC `CARD_SIZE`.
const VIRT_ALIGN: u64 = 64 * 1024;

static VIRT_NEXT: AtomicU64 = AtomicU64::new(VIRT_ARENA_BASE);
/// Intrusive singly-linked stack of recycled 4 KiB physical frames in Slot 3.
static FREE_FRAME_HEAD: AtomicU64 = AtomicU64::new(0);
/// Intrusive stack of recycled 2 MiB-aligned Slot 3 frames released as whole
/// 2 MiB stage-1 PDEs.
static FREE_2M_HEAD: AtomicU64 = AtomicU64::new(0);
/// Counter of `#PF` demand commits (one per fault: a 4 KiB PTE or a 2 MiB PDE).
static DEMAND_COMMITS: AtomicU64 = AtomicU64::new(0);
/// `FLAG_DISABLE_STAGE1_2M` latch (zero-initialized: `.bss`, promotion on).
static STAGE1_2M_DISABLED: AtomicBool = AtomicBool::new(false);

/// Latch `FLAG_DISABLE_STAGE1_2M` (boot and `L0` wake). Existing mappings keep
/// their page size; only later faults are affected.
pub fn set_stage1_2m_enabled(enabled: bool) {
    // Store only on change: a same-value store would still dirty the page.
    if STAGE1_2M_DISABLED.load(Ordering::Relaxed) == enabled {
        STAGE1_2M_DISABLED.store(!enabled, Ordering::Relaxed);
    }
}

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
    /// Boxed so `None` is a null pointer (an unboxed `Vec` encodes `None` in
    /// its capacity niche): the whole table is zero-initialized and lives in
    /// `.bss` rather than in the host-copied `.data` image.
    overflow: Option<alloc::boxed::Box<Vec<Vma>>>,
}

impl VmaTable {
    const fn new() -> Self {
        Self {
            len: 0,
            entries: [Vma::EMPTY; STATIC_VMAS],
            overflow: None,
        }
    }

    #[inline]
    fn active_slice(&self) -> &[Vma] {
        match &self.overflow {
            Some(v) => v,
            None => &self.entries[..self.len],
        }
    }

    /// The coalesced VMA containing `addr`: adjacent ranges with equal
    /// protections are merged, so this is the maximal uniform span.
    #[inline]
    fn lookup_span(&self, addr: u64) -> Option<Vma> {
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
                return Some(e);
            }
        }
        None
    }

    fn set_range(&mut self, start: u64, end: u64, prot: u32) -> Result<(), ()> {
        if start >= end {
            return Ok(());
        }
        let prot = prot & WASMTIME_PROT_MASK;

        // Fast allocation-free inline path when staying within STATIC_VMAS (64).
        if self.overflow.is_none() && self.len + 2 <= STATIC_VMAS {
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
        let src: &[Vma] = self.active_slice();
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
            self.overflow = None;
        } else {
            self.len = 0;
            self.overflow = Some(alloc::boxed::Box::new(out));
        }
        Ok(())
    }
}

struct SyncVmaTable(UnsafeCell<VmaTable>);
unsafe impl Sync for SyncVmaTable {}

/// Single-vCPU Ring-0 VMA table (lives in permanently mapped Slot 3 `.bss`).
static VMAS: SyncVmaTable = SyncVmaTable(UnsafeCell::new(VmaTable::new()));

#[inline]
fn vma_lookup_span(addr: u64) -> Option<Vma> {
    unsafe { (*VMAS.0.get()).lookup_span(addr) }
}

#[inline]
fn vma_set_range(start: u64, end: u64, prot: u32) -> Result<(), ()> {
    unsafe { (*VMAS.0.get()).set_range(start, end, prot) }
}

// ---------------------------------------------------------------------------
// Lock-Free Physical Frame Allocator & Page Table Helpers
// ---------------------------------------------------------------------------

#[inline]
fn stack_pop(head_cell: &AtomicU64) -> Option<u64> {
    let mut head = head_cell.load(Ordering::Acquire);
    while head != 0 {
        let next = unsafe { core::ptr::read_volatile(head as *const u64) };
        match head_cell.compare_exchange_weak(head, next, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => return Some(head),
            Err(actual) => head = actual,
        }
    }
    None
}

#[inline]
unsafe fn stack_push(head_cell: &AtomicU64, gpa: u64) {
    let mut head = head_cell.load(Ordering::Relaxed);
    loop {
        unsafe {
            core::ptr::write_volatile(gpa as *mut u64, head);
        }
        match head_cell.compare_exchange_weak(head, gpa, Ordering::Release, Ordering::Relaxed) {
            Ok(_) => return,
            Err(actual) => head = actual,
        }
    }
}

pub(crate) fn alloc_frame_zeroed() -> Option<u64> {
    if let Some(frame) = stack_pop(&FREE_FRAME_HEAD) {
        // Recycled frame already has a warm host NPT entry; zero once in guest.
        unsafe {
            crate::mem::memset(frame as *mut _, 0, PAGE_SIZE as usize);
        }
        return Some(frame);
    }
    // Fresh frame (gap below a 2 MiB frame, or above the high-watermark):
    // already zeroed by the host Linux kernel.
    if let Some(p) = crate::alloc_pages_zeroed(PAGE_SIZE as usize) {
        return Some(p as u64);
    }
    // Slot 3 exhausted: break a recycled 2 MiB frame into 4 KiB frames.
    let huge = stack_pop(&FREE_2M_HEAD)?;
    for i in 1..(HUGE_PAGE_SIZE / PAGE_SIZE) {
        unsafe { free_frame(huge + i * PAGE_SIZE) };
    }
    unsafe {
        crate::mem::memset(huge as *mut _, 0, PAGE_SIZE as usize);
    }
    Some(huge)
}

#[inline]
unsafe fn free_frame(gpa: u64) {
    unsafe { stack_push(&FREE_FRAME_HEAD, gpa) }
}

/// A zeroed 2 MiB-aligned Slot 3 frame: a recycled one (zeroed here, like
/// [`alloc_frame_zeroed`]) or a fresh host-zeroed one.
fn alloc_huge_frame_zeroed() -> Option<u64> {
    if let Some(frame) = stack_pop(&FREE_2M_HEAD) {
        unsafe {
            crate::mem::memset(frame as *mut _, 0, HUGE_PAGE_SIZE as usize);
        }
        return Some(frame);
    }
    crate::alloc_huge_frame_zeroed()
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

/// The page directory covering `vaddr`, or `Err(next)`: the next address whose
/// PML4/PDPT entries may be present.
#[inline]
fn lookup_pd(vaddr: u64) -> Result<u64, u64> {
    let pml4_idx = ((vaddr >> 39) & 0x1ff) as usize;
    let pml4e = unsafe { core::ptr::read_volatile((PML4_GPA as *const u64).add(pml4_idx)) };
    if (pml4e & PTE_P) == 0 {
        return Err(((vaddr >> 39) + 1) << 39);
    }
    let pdpt = pml4e & ADDR_MASK;
    let pdpt_idx = ((vaddr >> 30) & 0x1ff) as usize;
    let pdpte = unsafe { core::ptr::read_volatile((pdpt as *const u64).add(pdpt_idx)) };
    if (pdpte & PTE_P) == 0 {
        return Err(((vaddr >> 30) + 1) << 30);
    }
    Ok(pdpte & ADDR_MASK)
}

/// Whether a non-present fault at `cr2` in `vma` may be committed as one 2 MiB
/// stage-1 PDE: promotion is enabled, `cr2` is in the GC heap / Wasm arena,
/// the mapping is writable data (`RW`, not `X`), and the single coalesced VMA
/// covers the whole 2 MiB window. Smaller VMAs (a 512 KiB GC heap, small
/// linear memories, code buffers) and partially covered tail windows stay 4 KiB.
#[inline]
fn huge_window_eligible(cr2: u64, vma: &Vma) -> bool {
    if cr2 < STAGE1_2M_MIN || STAGE1_2M_DISABLED.load(Ordering::Relaxed) {
        return false;
    }
    if (vma.prot & WASMTIME_PROT_WRITE) == 0 || (vma.prot & WASMTIME_PROT_EXEC) != 0 {
        return false;
    }
    let window = cr2 & !(HUGE_PAGE_SIZE - 1);
    vma.start <= window && window + HUGE_PAGE_SIZE <= vma.end
}

/// Replace the 2 MiB leaf `pde` at `pde_ptr` (mapping `window`) by the 4 KiB
/// page table at `pt_gpa`, which maps the same frames with the same flags,
/// except entry `hole` (if any), which is left non-present.
unsafe fn split_huge_pde(
    pde_ptr: *mut u64,
    pde: u64,
    window: u64,
    pt_gpa: u64,
    hole: Option<usize>,
    tlb: &mut TlbBatch,
) {
    let base = pde & HUGE_ADDR_MASK;
    let flags = pde & LEAF_FLAGS;
    let pt = pt_gpa as *mut u64;
    for i in 0..512usize {
        let entry = if hole == Some(i) {
            0
        } else {
            (base + (i as u64) * PAGE_SIZE) | flags
        };
        unsafe { core::ptr::write_volatile(pt.add(i), entry) };
    }
    unsafe {
        core::ptr::write_volatile(pde_ptr, pt_gpa | PTE_P | PTE_RW);
    }
    // Drops the 2 MiB TLB entry and every paging-structure cache entry.
    tlb.leaf(window, HUGE_PAGE_SIZE);
}

/// Demand-commit the page at `cr2` from `#PF` if it falls in an accessible lazy
/// VMA and the faulting access matches its recorded protections: one 2 MiB
/// `PTE_PS` PDE when [`huge_window_eligible`] and the PDE is still empty (no
/// 4 KiB page table yet), otherwise one 4 KiB PTE.
pub fn try_demand_commit(cr2: u64, error_code: u64) -> bool {
    // Only non-present faults can be demand-committed; protection violations are real traps.
    if (error_code & PF_ERR_PRESENT) != 0 {
        return false;
    }
    if !(LAZY_VMA_MIN..VIRT_ARENA_END).contains(&cr2) {
        return false;
    }
    let Some(vma) = vma_lookup_span(cr2) else {
        return false;
    };
    let prot = vma.prot;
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
        let pde_ptr = (pd as *mut u64).add(pd_idx);
        let pde = core::ptr::read_volatile(pde_ptr);
        if (pde & PTE_P) == 0 {
            if huge_window_eligible(cr2, &vma) {
                // Slot 3 nearly full: fall through to the 4 KiB path.
                if let Some(frame) = alloc_huge_frame_zeroed() {
                    core::ptr::write_volatile(pde_ptr, frame | flags | PTE_PS);
                    DEMAND_COMMITS.fetch_add(1, Ordering::Relaxed);
                    return true;
                }
            }
        } else if (pde & PTE_PS) != 0 {
            core::ptr::write_volatile(pde_ptr, (pde & HUGE_ADDR_MASK) | flags | PTE_PS);
            crate::ring::flush_one(vaddr, HUGE_PAGE_SIZE);
            return true;
        }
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
            crate::ring::flush_one(vaddr, PAGE_SIZE);
        }
    }
    true
}

/// Update hardware PTE flags ONLY for pages already present in `[vaddr_start, end)`.
/// Non-present pages remain lazy and will be committed on first touch with the new VMA prot.
/// A 2 MiB leaf is updated in place when the range covers its window (or the
/// flags already match), and split into a 4 KiB page table otherwise.
/// Fails only when that split cannot allocate a page-table frame.
fn update_present_ptes(vaddr_start: u64, len: u64, prot_flags: u32) -> Result<(), ()> {
    let end = vaddr_start.saturating_add(len);
    let flags = prot_to_pte_flags(prot_flags);
    let mut tlb = TlbBatch::new();
    let mut vaddr = vaddr_start & !(PAGE_SIZE - 1);
    while vaddr < end {
        let pd = match lookup_pd(vaddr) {
            Ok(pd) => pd,
            Err(next) => {
                vaddr = next;
                continue;
            }
        };
        let window = vaddr & !(HUGE_PAGE_SIZE - 1);
        let pde_ptr = (pd as *mut u64).wrapping_add(((vaddr >> 21) & 0x1ff) as usize);
        let pde = unsafe { core::ptr::read_volatile(pde_ptr) };
        if (pde & PTE_P) == 0 {
            vaddr = window + HUGE_PAGE_SIZE;
            continue;
        }
        if (pde & PTE_PS) != 0 {
            let covers = vaddr == window && end >= window + HUGE_PAGE_SIZE;
            let same = (pde & LEAF_FLAGS) == flags;
            if covers || same {
                if !same {
                    unsafe {
                        core::ptr::write_volatile(pde_ptr, (pde & HUGE_ADDR_MASK) | flags | PTE_PS);
                    }
                    tlb.leaf(window, HUGE_PAGE_SIZE);
                }
                vaddr = window + HUGE_PAGE_SIZE;
                continue;
            }
            let pt_gpa = alloc_frame_zeroed().ok_or(())?;
            unsafe { split_huge_pde(pde_ptr, pde, window, pt_gpa, None, &mut tlb) };
            // Re-read the PDE: now a 4 KiB page table.
            continue;
        }
        let pt = pde & ADDR_MASK;
        let pt_idx = ((vaddr >> 12) & 0x1ff) as usize;
        unsafe {
            let pte_ptr = (pt as *mut u64).add(pt_idx);
            let cur = core::ptr::read_volatile(pte_ptr);
            if (cur & PTE_P) != 0 {
                core::ptr::write_volatile(pte_ptr, (cur & ADDR_MASK) | flags);
                tlb.leaf(vaddr, PAGE_SIZE);
            }
        }
        vaddr += PAGE_SIZE;
    }
    Ok(())
}

/// Unmap `[vaddr_start, vaddr_start + len)` in the lazy zone and recycle its
/// frames. A 2 MiB leaf covered by the range goes back to `FREE_2M_HEAD`; a
/// partially covered one is split, reusing its first unmapped 4 KiB frame as
/// the page table (no allocation, so unmapping cannot fail). A 4 KiB page table
/// whose whole window is unmapped is freed too, so the window can take a
/// 2 MiB leaf again (e.g. a recreated `Store`'s GC heap).
fn unmap_range(vaddr_start: u64, len: u64) {
    let end = vaddr_start.saturating_add(len);
    if end <= LAZY_VMA_MIN {
        return;
    }
    // Never touch the boot identity map below the lazy zone.
    let mut vaddr = vaddr_start.max(LAZY_VMA_MIN) & !(PAGE_SIZE - 1);
    // Frames are recycled before the batch syncs the ring module's tables;
    // nothing reaches them through the unmapped addresses in between.
    let mut tlb = TlbBatch::new();
    while vaddr < end {
        let pd = match lookup_pd(vaddr) {
            Ok(pd) => pd,
            Err(next) => {
                vaddr = next;
                continue;
            }
        };
        let window = vaddr & !(HUGE_PAGE_SIZE - 1);
        let pde_ptr = (pd as *mut u64).wrapping_add(((vaddr >> 21) & 0x1ff) as usize);
        let pde = unsafe { core::ptr::read_volatile(pde_ptr) };
        if (pde & PTE_P) == 0 {
            vaddr = window + HUGE_PAGE_SIZE;
            continue;
        }
        let covers = vaddr == window && end >= window + HUGE_PAGE_SIZE;
        let pt_idx = ((vaddr >> 12) & 0x1ff) as usize;
        if (pde & PTE_PS) != 0 {
            if covers {
                unsafe {
                    core::ptr::write_volatile(pde_ptr, 0);
                    tlb.leaf(window, HUGE_PAGE_SIZE);
                    stack_push(&FREE_2M_HEAD, pde & HUGE_ADDR_MASK);
                }
                vaddr = window + HUGE_PAGE_SIZE;
                continue;
            }
            let pt_gpa = (pde & HUGE_ADDR_MASK) + (pt_idx as u64) * PAGE_SIZE;
            unsafe { split_huge_pde(pde_ptr, pde, window, pt_gpa, Some(pt_idx), &mut tlb) };
            vaddr += PAGE_SIZE;
            continue;
        }
        let pt = pde & ADDR_MASK;
        if covers {
            unsafe {
                for i in 0..512u64 {
                    let pte_ptr = (pt as *mut u64).add(i as usize);
                    let cur = core::ptr::read_volatile(pte_ptr);
                    if (cur & PTE_P) != 0 {
                        core::ptr::write_volatile(pte_ptr, 0);
                        tlb.leaf(window + i * PAGE_SIZE, PAGE_SIZE);
                        free_frame(cur & ADDR_MASK);
                    }
                }
                core::ptr::write_volatile(pde_ptr, 0);
                tlb.leaf(window, HUGE_PAGE_SIZE);
                free_frame(pt);
            }
            vaddr = window + HUGE_PAGE_SIZE;
            continue;
        }
        unsafe {
            let pte_ptr = (pt as *mut u64).add(pt_idx);
            let cur = core::ptr::read_volatile(pte_ptr);
            if (cur & PTE_P) != 0 {
                core::ptr::write_volatile(pte_ptr, 0);
                tlb.leaf(vaddr, PAGE_SIZE);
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

/// The GC heap (pre-guard + 4 GiB + guard), card table, and primary linear
/// memory 0 (`0x0200_0000_0000`): one `Store` per VM has up to three live
/// reservations, with room for a dropped-and-recreated set during teardown.
const MAX_FIXED_RESERVATIONS: usize = 8;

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
    if start < LAZY_VMA_MIN
        || end > VIRT_ARENA_BASE
        || (start < MMIO_WINDOW_END && end > MMIO_WINDOW_BASE)
    {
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
// Ring-0 Uncacheable PCIe MMIO Mapper (`PDPT0[3]`) & DMA `virt_to_phys`
// ---------------------------------------------------------------------------

/// Dedicated 1 GiB virtual window (`3..4 GiB`, `PDPT0[3]`) for Uncacheable
/// (`PTE_PCD | PTE_PWT | PTE_NX`) PCIe BAR MMIO mappings (NVMe BAR0, virtio-net).
pub const MMIO_WINDOW_BASE: u64 = 0x0000_0000_c000_0000;
pub const MMIO_WINDOW_END: u64 = 0x0000_0001_0000_0000;

static MMIO_NEXT: AtomicU64 = AtomicU64::new(MMIO_WINDOW_BASE);

/// Map physical MMIO range `[phys_addr, phys_addr + size)` into the Ring-0
/// page tables with hardware Uncacheable (`PTE_PCD | PTE_PWT | PTE_RW | PTE_NX`)
/// 4 KiB PTEs so PCIe BAR doorbell and register reads/writes bypass CPU caches.
pub fn map_mmio_uc(phys_addr: u64, size: usize) -> Option<*mut u8> {
    if size == 0 {
        return None;
    }
    let page_off = phys_addr & (PAGE_SIZE - 1);
    let phys_base = phys_addr & !(PAGE_SIZE - 1);
    let total = ((page_off + size as u64) + PAGE_SIZE - 1) & !(PAGE_SIZE - 1);
    // Pad each BAR mapping by one unmapped 4 KiB guard page.
    let span = total.checked_add(PAGE_SIZE)?;
    let vbase = MMIO_NEXT.fetch_add(span, Ordering::Relaxed);
    if vbase.checked_add(span)? > MMIO_WINDOW_END {
        return None;
    }
    let flags = PTE_P | PTE_RW | PTE_PWT | PTE_PCD | PTE_NX;
    let mut off = 0u64;
    while off < total {
        let vaddr = vbase + off;
        let paddr = phys_base + off;
        let pml4_idx = ((vaddr >> 39) & 0x1ff) as usize;
        let pdpt_idx = ((vaddr >> 30) & 0x1ff) as usize;
        let pd_idx = ((vaddr >> 21) & 0x1ff) as usize;
        let pt_idx = ((vaddr >> 12) & 0x1ff) as usize;
        unsafe {
            let pdpt = ensure_next_table(PML4_GPA, pml4_idx)?;
            let pd = ensure_next_table(pdpt, pdpt_idx)?;
            let pt = ensure_next_table(pd, pd_idx)?;
            let pte_ptr = (pt as *mut u64).add(pt_idx);
            core::ptr::write_volatile(pte_ptr, (paddr & ADDR_MASK) | flags);
            crate::ring::flush_one(vaddr, PAGE_SIZE);
        }
        off += PAGE_SIZE;
    }
    Some((vbase + page_off) as *mut u8)
}

/// Translate a present canonical virtual address `vaddr` to its physical
/// GPA/HPA by walking `CR3` (`PML4_GPA`), handling 1 GiB PDPTEs, 2 MiB `PTE_PS`
/// PDEs (Slot 3 identity map, 2 MiB Wasm linear memory / GC heap leaves), and
/// 4 KiB PTEs.
pub fn virt_to_phys(vaddr: u64) -> Option<u64> {
    if vaddr >= 0x0000_8000_0000_0000 {
        return None;
    }
    unsafe {
        let pml4_idx = ((vaddr >> 39) & 0x1ff) as usize;
        let pml4e = core::ptr::read_volatile((PML4_GPA as *const u64).add(pml4_idx));
        if (pml4e & PTE_P) == 0 {
            return None;
        }
        let pdpt = pml4e & ADDR_MASK;
        let pdpt_idx = ((vaddr >> 30) & 0x1ff) as usize;
        let pdpte = core::ptr::read_volatile((pdpt as *const u64).add(pdpt_idx));
        if (pdpte & PTE_P) == 0 {
            return None;
        }
        if (pdpte & PTE_PS) != 0 {
            return Some((pdpte & 0x000f_ffff_c000_0000) | (vaddr & 0x3fff_ffff));
        }
        let pd = pdpte & ADDR_MASK;
        let pd_idx = ((vaddr >> 21) & 0x1ff) as usize;
        let pde = core::ptr::read_volatile((pd as *const u64).add(pd_idx));
        if (pde & PTE_P) == 0 {
            return None;
        }
        if (pde & PTE_PS) != 0 {
            return Some((pde & HUGE_ADDR_MASK) | (vaddr & (HUGE_PAGE_SIZE - 1)));
        }
        let pt = pde & ADDR_MASK;
        let pt_idx = ((vaddr >> 12) & 0x1ff) as usize;
        let pte = core::ptr::read_volatile((pt as *const u64).add(pt_idx));
        if (pte & PTE_P) == 0 {
            return None;
        }
        Some((pte & ADDR_MASK) | (vaddr & (PAGE_SIZE - 1)))
    }
}

/// Resolve `vaddr` for hardware DMA (`for_device_write = true` when a DMA
/// engine like NVMe/virtio will write into guest RAM), demand-committing a
/// lazy VMA page first if it has not been touched by the CPU yet.
pub fn ensure_dma_phys(vaddr: u64, for_device_write: bool) -> Option<u64> {
    if let Some(pa) = virt_to_phys(vaddr) {
        if !for_device_write {
            return Some(pa);
        }
        // Verify writable if inside the lazy VMA region; Slot 3 identity map is always RW.
        if vaddr < LAZY_VMA_MIN || vma_lookup_span(vaddr).is_some_and(|v| (v.prot & WASMTIME_PROT_WRITE) != 0) {
            return Some(pa);
        }
        return None;
    }
    let err = if for_device_write { PF_ERR_WRITE } else { 0 };
    if try_demand_commit(vaddr, err) {
        virt_to_phys(vaddr)
    } else {
        None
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
        } else if update_present_ptes(start, len, prot).is_err() {
            return -1;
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

// ---------------------------------------------------------------------------
// Lazy-Memory Self-Test (`CALL_VM_SELFTEST`)
// ---------------------------------------------------------------------------

/// Leaf entry mapping `vaddr` and its page size, or `None` if not present.
fn leaf(vaddr: u64) -> Option<(u64, u64)> {
    let pd = lookup_pd(vaddr).ok()?;
    let pde = unsafe { core::ptr::read_volatile((pd as *const u64).add(((vaddr >> 21) & 0x1ff) as usize)) };
    if (pde & PTE_P) == 0 {
        return None;
    }
    if (pde & PTE_PS) != 0 {
        return Some((pde, HUGE_PAGE_SIZE));
    }
    let pt = pde & ADDR_MASK;
    let pte = unsafe { core::ptr::read_volatile((pt as *const u64).add(((vaddr >> 12) & 0x1ff) as usize)) };
    ((pte & PTE_P) != 0).then_some((pte, PAGE_SIZE))
}

fn stack_len(head_cell: &AtomicU64) -> usize {
    let mut n = 0;
    let mut cur = head_cell.load(Ordering::Acquire);
    while cur != 0 {
        n += 1;
        cur = unsafe { core::ptr::read_volatile(cur as *const u64) };
    }
    n
}

#[inline]
fn pattern(addr: u64) -> u64 {
    addr ^ 0x5a5a_0000_0000_0001
}

/// Write [`pattern`] into the first word of every 4 KiB page in `[from, to)`.
fn fill_pages(from: u64, to: u64) {
    let mut a = from;
    while a < to {
        unsafe { core::ptr::write_volatile(a as *mut u64, pattern(a)) };
        a += PAGE_SIZE;
    }
}

fn pages_hold_pattern(from: u64, to: u64) -> bool {
    let mut a = from;
    while a < to {
        if unsafe { core::ptr::read_volatile(a as *const u64) } != pattern(a) {
            return false;
        }
        a += PAGE_SIZE;
    }
    true
}

fn all_zero(from: u64, to: u64) -> bool {
    let mut a = from;
    while a < to {
        if unsafe { core::ptr::read_volatile(a as *const u64) } != 0 {
            return false;
        }
        a += 8;
    }
    true
}

/// Exercise the lazy arena through the same C ABI Wasmtime uses: 2 MiB stage-1
/// commits (or 4 KiB ones under `FLAG_DISABLE_STAGE1_2M`), the gap pool, PDE
/// splits on partial `mprotect` and `mmap_remap`, in-place whole-window
/// `mprotect`, 2 MiB frame recycling on `munmap`, page-table reclaim, and a
/// recreated mapping reusing (and zeroing) the recycled frame. Returns 0 or the
/// failing step.
/// One shared format site for every failed check, so the checks add no
/// per-site format data to `.data` (which would shift written statics).
#[cold]
#[inline(never)]
fn self_test_failed(step: u32, line: u32) -> u32 {
    use core::fmt::Write as _;
    let _ = writeln!(crate::ConsoleWriter, "vm self-test step {step} failed (vm_traps.rs:{line})");
    step
}

#[cold]
#[inline(never)]
pub fn self_test() -> u32 {
    use core::fmt::Write as _;
    const KIB: u64 = 1024;
    const LEN: u64 = 16 << 20;
    const RW: u32 = WASMTIME_PROT_READ | WASMTIME_PROT_WRITE;
    let huge = !STAGE1_2M_DISABLED.load(Ordering::Relaxed);
    let expect = Some(if huge { HUGE_PAGE_SIZE } else { PAGE_SIZE });
    let size_at = |v: u64| leaf(v).map(|(_, s)| s);
    let flags_at = |v: u64| leaf(v).map_or(0, |(e, _)| e);
    let mut out = crate::ConsoleWriter;
    macro_rules! check {
        ($step:expr, $cond:expr) => {
            if !$cond {
                return self_test_failed($step, line!());
            }
        };
    }
    unsafe {
        // 1. A 64 KiB spacer makes the next reservation start mid-window, like
        //    a linear memory in the 64 KiB-aligned arena; then reserve + expose.
        let mut spacer = ptr::null_mut();
        check!(1, wasmtime_mmap_new(64 * 1024, 0, &mut spacer) == 0);
        let mut p = ptr::null_mut();
        check!(1, wasmtime_mmap_new(LEN as usize, 0, &mut p) == 0);
        check!(1, wasmtime_mprotect(p, LEN as usize, RW) == 0);
        let base = p as u64;
        let a = (base + HUGE_PAGE_SIZE - 1) & !(HUGE_PAGE_SIZE - 1);
        check!(1, base != a);
        let (w0, w1, w2, w3) = (a, a + HUGE_PAGE_SIZE, a + 2 * HUGE_PAGE_SIZE, a + 3 * HUGE_PAGE_SIZE);

        // 2. One fault per fully covered 2 MiB window; the partially covered
        //    head window stays 4 KiB; frames are 2 MiB-aligned.
        let c0 = demand_commit_count();
        fill_pages(w0, w3);
        let faults = demand_commit_count() - c0;
        check!(2, faults == if huge { 3 } else { 3 * 512 });
        check!(2, size_at(w0) == expect && size_at(w1) == expect && size_at(w2) == expect);
        check!(2, !huge || (flags_at(w0) & ADDR_MASK & (HUGE_PAGE_SIZE - 1)) == 0);
        fill_pages(base, base + PAGE_SIZE);
        check!(2, size_at(base) == Some(PAGE_SIZE));
        // Small frames now come from the gap left below the first fresh 2 MiB frame.
        let frame0 = flags_at(w0) & HUGE_ADDR_MASK;
        let small = crate::alloc_pages_zeroed(PAGE_SIZE as usize).map_or(0, |p| p as u64);
        check!(2, small != 0 && (!huge || small < frame0));
        free_frame(small);

        // 3. Partial `mprotect` inside a 2 MiB leaf splits it in place.
        let frame0_4k = flags_at(w0) & ADDR_MASK;
        check!(3, wasmtime_mprotect((w0 + 64 * KIB) as *mut u8, (64 * KIB) as usize, WASMTIME_PROT_READ) == 0);
        check!(3, size_at(w0) == Some(PAGE_SIZE));
        check!(3, (flags_at(w0 + 64 * KIB) & PTE_RW) == 0 && (flags_at(w0) & PTE_RW) != 0);
        check!(3, (flags_at(w0 + 64 * KIB) & ADDR_MASK) == frame0_4k + 64 * KIB || !huge);
        check!(3, (flags_at(w0 + 128 * KIB) & PTE_RW) != 0);
        check!(3, pages_hold_pattern(w0, w1));
        check!(3, wasmtime_mprotect((w0 + 64 * KIB) as *mut u8, (64 * KIB) as usize, RW) == 0);
        fill_pages(w0 + 64 * KIB, w0 + 128 * KIB);
        check!(3, pages_hold_pattern(w0, w1));

        // 4. A partial `mprotect` that changes nothing keeps the 2 MiB leaf.
        check!(4, wasmtime_mprotect((w1 + 4 * KIB) as *mut u8, (4 * KIB) as usize, RW) == 0);
        check!(4, size_at(w1) == expect);

        // 5. Whole-window `mprotect` rewrites the 2 MiB leaf in place.
        check!(5, wasmtime_mprotect(w1 as *mut u8, HUGE_PAGE_SIZE as usize, WASMTIME_PROT_READ) == 0);
        check!(5, size_at(w1) == expect && (flags_at(w1) & PTE_RW) == 0);
        check!(5, pages_hold_pattern(w1, w2));
        check!(5, wasmtime_mprotect(w1 as *mut u8, HUGE_PAGE_SIZE as usize, RW) == 0);
        check!(5, size_at(w1) == expect && (flags_at(w1) & PTE_RW) != 0);

        // 6. Partial `mmap_remap` (decommit to zero) splits the leaf, reusing
        //    the first decommitted frame as the page table.
        let (r0, r1) = (w2 + 128 * KIB, w2 + 384 * KIB);
        check!(6, wasmtime_mmap_remap(r0 as *mut u8, (r1 - r0) as usize, RW) == 0);
        check!(6, size_at(w2) == Some(PAGE_SIZE) && leaf(r0).is_none() && leaf(r1 - PAGE_SIZE).is_none());
        check!(6, pages_hold_pattern(w2, r0) && pages_hold_pattern(r1, w3));
        check!(6, all_zero(r0, r1));
        fill_pages(r0, r1);
        check!(6, pages_hold_pattern(w2, w3));

        // 7. `munmap` recycles whole 2 MiB leaves and reclaims page tables of
        //    fully unmapped windows.
        let free_2m = stack_len(&FREE_2M_HEAD);
        check!(7, wasmtime_munmap(p, LEN as usize) == 0);
        check!(7, size_at(w0).is_none() && size_at(w1).is_none() && size_at(w2).is_none());
        let pd = lookup_pd(w0).unwrap_or(0);
        check!(7, pd != 0);
        for w in [w0, w1, w2] {
            let pde = core::ptr::read_volatile((pd as *const u64).add(((w >> 21) & 0x1ff) as usize));
            check!(7, (pde & PTE_P) == 0);
        }
        check!(7, stack_len(&FREE_2M_HEAD) == free_2m + usize::from(huge));

        // 8. A recreated mapping reuses the recycled 2 MiB frame, zeroed,
        //    without growing Slot 3.
        let mut q = ptr::null_mut();
        check!(8, wasmtime_mmap_new(LEN as usize, 0, &mut q) == 0);
        check!(8, wasmtime_mprotect(q, LEN as usize, RW) == 0);
        let b = ((q as u64) + HUGE_PAGE_SIZE - 1) & !(HUGE_PAGE_SIZE - 1);
        let hwm = crate::output_page_mut().heap_hwm_bytes;
        check!(8, all_zero(b, b + HUGE_PAGE_SIZE));
        check!(8, size_at(b) == expect);
        check!(8, !huge || stack_len(&FREE_2M_HEAD) == free_2m);
        check!(8, !huge || crate::output_page_mut().heap_hwm_bytes == hwm);
        check!(8, wasmtime_munmap(q, LEN as usize) == 0);
        let _ = writeln!(
            out,
            "vm self-test ok: stage1_2m={huge} faults(3 windows)={faults} free_2m={}",
            stack_len(&FREE_2M_HEAD)
        );
    }
    0
}
