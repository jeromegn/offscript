//! Wasmtime's custom-platform symbols (`wasmtime/custom-virtual-memory`).
//!
//! `offscript` links Wasmtime's runtime, but the compiler never creates a
//! `Store` or loads native code: it only translates and compiles. Thread-local
//! slots work; every virtual-memory request fails cleanly.

use std::cell::Cell;

const TLS_SLOTS: usize = 4;

thread_local! {
    static TLS: [Cell<*mut u8>; TLS_SLOTS] = const { [const { Cell::new(std::ptr::null_mut()) }; TLS_SLOTS] };
}

#[unsafe(no_mangle)]
pub extern "C" fn wasmtime_tls_get(slot: usize) -> *mut u8 {
    TLS.with(|tls| tls.get(slot).map_or(std::ptr::null_mut(), Cell::get))
}

#[unsafe(no_mangle)]
pub extern "C" fn wasmtime_tls_set(slot: usize, ptr: *mut u8) {
    TLS.with(|tls| {
        if let Some(cell) = tls.get(slot) {
            cell.set(ptr);
        }
    });
}

const UNSUPPORTED: i32 = -1;

#[unsafe(no_mangle)]
pub extern "C" fn wasmtime_mmap_new(_size: usize, _prot_flags: u32, _ret: &mut *mut u8) -> i32 {
    UNSUPPORTED
}

#[unsafe(no_mangle)]
pub extern "C" fn wasmtime_mmap_new_at(_addr: *mut u8, _size: usize, _prot_flags: u32) -> i32 {
    UNSUPPORTED
}

#[unsafe(no_mangle)]
pub extern "C" fn wasmtime_mmap_remap(_addr: *mut u8, _size: usize, _prot_flags: u32) -> i32 {
    UNSUPPORTED
}

#[unsafe(no_mangle)]
pub extern "C" fn wasmtime_munmap(_ptr: *mut u8, _size: usize) -> i32 {
    UNSUPPORTED
}

#[unsafe(no_mangle)]
pub extern "C" fn wasmtime_mprotect(_ptr: *mut u8, _size: usize, _prot_flags: u32) -> i32 {
    UNSUPPORTED
}

#[unsafe(no_mangle)]
pub extern "C" fn wasmtime_page_size() -> usize {
    65536
}

#[unsafe(no_mangle)]
pub extern "C" fn wasmtime_memory_image_new(_ptr: *const u8, _len: usize, ret: &mut *mut u8) -> i32 {
    // No image: Wasmtime copies data segments instead.
    *ret = std::ptr::null_mut();
    0
}

#[unsafe(no_mangle)]
pub extern "C" fn wasmtime_memory_image_map_at(_image: *mut u8, _addr: *mut u8, _len: usize) -> i32 {
    UNSUPPORTED
}

#[unsafe(no_mangle)]
pub extern "C" fn wasmtime_memory_image_free(_image: *mut u8) {}
