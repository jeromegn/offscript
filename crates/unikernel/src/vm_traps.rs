//! Ring-0 virtual memory manager for Wasmtime's `custom-virtual-memory` C ABI
//! (+ `wasmtime_init_traps` when `vm-traps` is enabled).
//!
//! Virtual reservations (`prot_flags == 0`) carve canonical 64 KiB-aligned
//! virtual ranges out of `PML4[1..255]` (`0x0000_0080_0000_0000..`) without
//! allocating page tables or physical frames. Physical 4 KiB frames from Slot 3
//! are committed only when Wasmtime marks a sub-range accessible (`PROT_READ` /
//! `PROT_WRITE`), and recycled onto an intrusive free-frame stack on `munmap`.

use core::arch::asm;
use core::ptr;
use core::sync::atomic::{AtomicU64, Ordering};
#[cfg(feature = "vm-traps")]
use core::sync::atomic::AtomicUsize;
use offscript_unikernel_abi::{PAGE_SIZE, PML4_GPA};

const PTE_P: u64 = 1 << 0;
const PTE_RW: u64 = 1 << 1;
const PTE_NX: u64 = 1 << 63;
const ADDR_MASK: u64 = 0x000f_ffff_ffff_f000;

const WASMTIME_PROT_READ: u32 = 1 << 0;
const WASMTIME_PROT_WRITE: u32 = 1 << 1;
const WASMTIME_PROT_EXEC: u32 = 1 << 2;

/// Base of the virtual reservation arena (`PML4[1]`, 512 GiB).
const VIRT_ARENA_BASE: u64 = 0x0000_0080_0000_0000;
/// 64 KiB alignment satisfies both 4 KiB paging and Generational GC `CARD_SIZE`.
const VIRT_ALIGN: u64 = 64 * 1024;

static VIRT_NEXT: AtomicU64 = AtomicU64::new(VIRT_ARENA_BASE);
/// Intrusive singly-linked stack of recycled 4 KiB physical frames in Slot 3.
static FREE_FRAME_HEAD: AtomicU64 = AtomicU64::new(0);

fn alloc_frame_zeroed() -> Option<u64> {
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

fn commit_or_protect_range(vaddr_start: u64, size: usize, prot_flags: u32) -> Result<(), ()> {
    if size == 0 {
        return Ok(());
    }
    let len = (size as u64 + PAGE_SIZE - 1) & !(PAGE_SIZE - 1);
    let end = vaddr_start.checked_add(len).ok_or(())?;

    if prot_flags == 0 {
        // Guard / inaccessible transition: unmap any committed PTEs in range.
        unmap_range(vaddr_start, len);
        return Ok(());
    }

    let mut flags = PTE_P;
    if (prot_flags & WASMTIME_PROT_WRITE) != 0 {
        flags |= PTE_RW;
    }
    if (prot_flags & WASMTIME_PROT_EXEC) == 0 {
        flags |= PTE_NX;
    }

    let mut vaddr = vaddr_start & !(PAGE_SIZE - 1);
    while vaddr < end {
        let pml4_idx = ((vaddr >> 39) & 0x1ff) as usize;
        let pdpt_idx = ((vaddr >> 30) & 0x1ff) as usize;
        let pd_idx = ((vaddr >> 21) & 0x1ff) as usize;
        let pt_idx = ((vaddr >> 12) & 0x1ff) as usize;

        unsafe {
            let pdpt = ensure_next_table(PML4_GPA, pml4_idx).ok_or(())?;
            let pd = ensure_next_table(pdpt, pdpt_idx).ok_or(())?;
            let pt = ensure_next_table(pd, pd_idx).ok_or(())?;
            let pte_ptr = (pt as *mut u64).add(pt_idx);
            let cur = core::ptr::read_volatile(pte_ptr);
            if (cur & PTE_P) == 0 {
                let frame = alloc_frame_zeroed().ok_or(())?;
                core::ptr::write_volatile(pte_ptr, frame | flags);
            } else {
                let frame = cur & ADDR_MASK;
                core::ptr::write_volatile(pte_ptr, frame | flags);
                asm!("invlpg [{}]", in(reg) vaddr, options(nostack, preserves_flags));
            }
        }
        vaddr += PAGE_SIZE;
    }
    Ok(())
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
    let span = ((size.max(PAGE_SIZE as usize) as u64) + VIRT_ALIGN - 1) & !(VIRT_ALIGN - 1);
    let vaddr = VIRT_NEXT.fetch_add(span, Ordering::Relaxed);
    if (prot_flags & (WASMTIME_PROT_READ | WASMTIME_PROT_WRITE | WASMTIME_PROT_EXEC)) != 0 {
        if commit_or_protect_range(vaddr, size, prot_flags).is_err() {
            return -1;
        }
    }
    *ret = vaddr as *mut u8;
    0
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
    let len = (size as u64 + PAGE_SIZE - 1) & !(PAGE_SIZE - 1);
    unmap_range(addr as u64, len);
    if prot_flags != 0 && commit_or_protect_range(addr as u64, size, prot_flags).is_err() {
        return -1;
    }
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wasmtime_munmap(ptr: *mut u8, size: usize) -> i32 {
    if !ptr.is_null() && size > 0 {
        let len = (size as u64 + PAGE_SIZE - 1) & !(PAGE_SIZE - 1);
        unmap_range(ptr as u64, len);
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
    let vaddr = ptr as u64;
    if vaddr >= VIRT_ARENA_BASE {
        match commit_or_protect_range(vaddr, size, prot_flags) {
            Ok(()) => 0,
            Err(()) => -1,
        }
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

#[cfg(feature = "vm-traps")]
pub type WasmtimeTrapHandler =
    extern "C" fn(ip: usize, fp: usize, has_faulting_addr: bool, faulting_addr: usize);

#[cfg(feature = "vm-traps")]
static TRAP_HANDLER: AtomicUsize = AtomicUsize::new(0);

#[cfg(feature = "vm-traps")]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wasmtime_init_traps(handler: WasmtimeTrapHandler) -> i32 {
    TRAP_HANDLER.store(handler as usize, Ordering::Release);
    0
}
