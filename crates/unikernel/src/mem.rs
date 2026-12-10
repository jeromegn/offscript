//! Freestanding C memory primitives for `x86_64-unknown-none`.
//!
//! Inline `rep movsb` / `rep stosb` uses hardware ERMS/FSRM and guarantees
//! LLVM never lowers these implementations into recursive self-calls.

#![allow(unknown_lints, builtin_clashes, suspicious_runtime_symbol_definition)]

use core::arch::asm;
use core::ffi::c_void;

#[unsafe(no_mangle)]
pub unsafe extern "C" fn memcpy(dest: *mut c_void, src: *const c_void, n: usize) -> *mut c_void {
    unsafe {
        asm!(
            "rep movsb",
            inout("rdi") dest => _,
            inout("rsi") src => _,
            inout("rcx") n => _,
            options(nostack, preserves_flags),
        );
    }
    dest
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn memmove(dest: *mut c_void, src: *const c_void, n: usize) -> *mut c_void {
    if n == 0 || (dest as *const c_void) == src {
        return dest;
    }
    let d = dest as usize;
    let s = src as usize;
    if d < s || d >= s + n {
        unsafe { memcpy(dest, src, n) }
    } else {
        let dst_bytes = dest.cast::<u8>();
        let src_bytes = src.cast::<u8>();
        let mut i = n;
        while i > 0 {
            i -= 1;
            unsafe {
                let byte = core::ptr::read_volatile(src_bytes.add(i));
                core::ptr::write_volatile(dst_bytes.add(i), byte);
            }
        }
        dest
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn memset(dest: *mut c_void, c: i32, n: usize) -> *mut c_void {
    unsafe {
        asm!(
            "rep stosb",
            inout("rdi") dest => _,
            in("al") c as u8,
            inout("rcx") n => _,
            options(nostack, preserves_flags),
        );
    }
    dest
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn memcmp(s1: *const c_void, s2: *const c_void, n: usize) -> i32 {
    let a_ptr = s1.cast::<u8>();
    let b_ptr = s2.cast::<u8>();
    let mut i = 0;
    while i < n {
        let a = unsafe { *a_ptr.add(i) };
        let b = unsafe { *b_ptr.add(i) };
        if a != b {
            return (a as i32) - (b as i32);
        }
        i += 1;
    }
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn bcmp(s1: *const c_void, s2: *const c_void, n: usize) -> i32 {
    unsafe { memcmp(s1, s2, n) }
}
