//! Freestanding C memory primitives for `x86_64-unknown-none`.
//!
//! Everything here is general-purpose-register code: the target is soft-float,
//! so no `xmm`/`ymm` state is touched and the primitives stay safe to call from
//! the Ring-0 `#PF` / interrupt paths.
//!
//! - Sizes up to 128 bytes (64 for overlapping moves) use overlapping
//!   head/tail unaligned `u16`/`u32`/`u64` accesses: a few instructions
//!   instead of the microcode startup of `rep movsb` / `rep stosb`. Every load
//!   of a small move is issued before its first store, so the same code is a
//!   correct `memmove` for any overlap.
//! - Larger non-overlapping copies and fills use `rep movsb` / `rep stosb`
//!   (ERMS / FSRM). Larger overlapping moves use 32-byte forward or backward
//!   steps.
//! - `bcmp` compares 32 bytes per step; `memcmp` compares 8 bytes per step
//!   through big-endian (`MOVBE`) loads, so one integer compare orders a
//!   whole word.
//!
//! LLVM must never turn these bodies back into calls to themselves: the bulk
//! paths are inline `asm!`, every access is a scalar load or store, and loops
//! route their loaded words through [`opaque`] so loop-idiom recognition
//! cannot see a plain copy.

#![allow(unknown_lints, builtin_clashes, suspicious_runtime_symbol_definition)]

use core::arch::asm;
use core::ffi::c_void;
use core::ptr::{read_unaligned as ld, write_unaligned as st};

/// Hides a value from the optimizer at zero runtime cost, so a loop of loads
/// and stores is never recognized as `memcpy`/`memmove`/`bcmp`.
#[inline(always)]
fn opaque(mut x: u64) -> u64 {
    unsafe { asm!("/* {0} */", inout(reg) x, options(pure, nomem, nostack, preserves_flags)) };
    x
}

#[inline(always)]
unsafe fn ld8(p: *const u8, i: usize) -> u64 {
    unsafe { ld(p.add(i).cast::<u64>()) }
}

#[inline(always)]
unsafe fn st8(p: *mut u8, i: usize, v: u64) {
    unsafe { st(p.add(i).cast::<u64>(), v) }
}

#[inline(always)]
unsafe fn ld32(p: *const u8, i: usize) -> [u64; 4] {
    unsafe { [ld8(p, i), ld8(p, i + 8), ld8(p, i + 16), ld8(p, i + 24)] }
}

#[inline(always)]
unsafe fn st32(p: *mut u8, i: usize, v: [u64; 4]) {
    unsafe {
        st8(p, i, v[0]);
        st8(p, i + 8, v[1]);
        st8(p, i + 16, v[2]);
        st8(p, i + 24, v[3]);
    }
}

/// Copies `n <= 64` bytes. All loads precede all stores, so `d` and `s` may
/// overlap in either direction.
#[inline(always)]
unsafe fn move_le64(d: *mut u8, s: *const u8, n: usize) {
    unsafe {
        if n <= 16 {
            if n >= 8 {
                let (a, b) = (ld8(s, 0), ld8(s, n - 8));
                st8(d, 0, a);
                st8(d, n - 8, b);
            } else if n >= 4 {
                let (a, b) = (ld(s.cast::<u32>()), ld(s.add(n - 4).cast::<u32>()));
                st(d.cast::<u32>(), a);
                st(d.add(n - 4).cast::<u32>(), b);
            } else if n >= 2 {
                let (a, b) = (ld(s.cast::<u16>()), ld(s.add(n - 2).cast::<u16>()));
                st(d.cast::<u16>(), a);
                st(d.add(n - 2).cast::<u16>(), b);
            } else if n == 1 {
                st(d, ld(s));
            }
        } else if n <= 32 {
            let t = n - 16;
            let (a0, a1, b0, b1) = (ld8(s, 0), ld8(s, 8), ld8(s, t), ld8(s, t + 8));
            st8(d, 0, a0);
            st8(d, 8, a1);
            st8(d, t, b0);
            st8(d, t + 8, b1);
        } else {
            let t = n - 32;
            let (a, b) = (ld32(s, 0), ld32(s, t));
            st32(d, 0, a);
            st32(d, t, b);
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn memcpy(dest: *mut c_void, src: *const c_void, n: usize) -> *mut c_void {
    let (d, s) = (dest.cast::<u8>(), src.cast::<u8>());
    unsafe {
        if n <= 64 {
            move_le64(d, s, n);
        } else if n <= 128 {
            // `dest` and `src` do not overlap: head 64 then tail 64.
            let t = n - 64;
            st32(d, 0, ld32(s, 0));
            st32(d, 32, ld32(s, 32));
            st32(d, t, ld32(s, t));
            st32(d, t + 32, ld32(s, t + 32));
        } else {
            asm!(
                "rep movsb",
                inout("rdi") d => _,
                inout("rsi") s => _,
                inout("rcx") n => _,
                options(nostack, preserves_flags),
            );
        }
    }
    dest
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn memmove(dest: *mut c_void, src: *const c_void, n: usize) -> *mut c_void {
    let (d, s) = (dest.cast::<u8>(), src.cast::<u8>());
    unsafe {
        if n <= 64 {
            move_le64(d, s, n);
            return dest;
        }
        let (da, sa) = (d as usize, s as usize);
        if da.wrapping_sub(sa) >= n && sa.wrapping_sub(da) >= n {
            // Disjoint ranges (`rep movsb` only runs here).
            memcpy(dest, src, n);
        } else if da < sa {
            // Overlapping, forward: each 32-byte block is loaded before it is
            // stored, and stores stay below the unread source.
            let (mut d, mut s, mut r) = (d, s, n);
            while r > 32 {
                st32(d, 0, ld32(s, 0).map(opaque));
                (d, s, r) = (d.add(32), s.add(32), r - 32);
            }
            move_le64(d, s, r);
        } else if da > sa {
            // Overlapping, backward: stores stay above the unread source.
            let mut r = n;
            while r > 32 {
                r -= 32;
                st32(d, r, ld32(s, r).map(opaque));
            }
            move_le64(d, s, r);
        }
    }
    dest
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn memset(dest: *mut c_void, c: i32, n: usize) -> *mut c_void {
    let d = dest.cast::<u8>();
    let v = 0x0101_0101_0101_0101u64.wrapping_mul(u64::from(c as u8));
    unsafe {
        if n <= 16 {
            if n >= 8 {
                st8(d, 0, v);
                st8(d, n - 8, v);
            } else if n >= 4 {
                st(d.cast::<u32>(), v as u32);
                st(d.add(n - 4).cast::<u32>(), v as u32);
            } else if n >= 2 {
                st(d.cast::<u16>(), v as u16);
                st(d.add(n - 2).cast::<u16>(), v as u16);
            } else if n == 1 {
                st(d, v as u8);
            }
        } else if n <= 32 {
            st8(d, 0, v);
            st8(d, 8, v);
            st8(d, n - 16, v);
            st8(d, n - 8, v);
        } else if n <= 64 {
            st32(d, 0, [v; 4]);
            st32(d, n - 32, [v; 4]);
        } else if n <= 128 {
            st32(d, 0, [v; 4]);
            st32(d, 32, [v; 4]);
            st32(d, n - 64, [v; 4]);
            st32(d, n - 32, [v; 4]);
        } else {
            asm!(
                "rep stosb",
                inout("rdi") d => _,
                in("al") v as u8,
                inout("rcx") n => _,
                options(nostack, preserves_flags),
            );
        }
    }
    dest
}

/// XOR of 32 bytes folded into one word (zero iff equal).
#[inline(always)]
unsafe fn diff32(a: *const u8, b: *const u8, i: usize) -> u64 {
    unsafe {
        let (x, y) = (ld32(a, i), ld32(b, i));
        opaque((x[0] ^ y[0]) | (x[1] ^ y[1]) | (x[2] ^ y[2]) | (x[3] ^ y[3]))
    }
}

/// Equality only: zero iff the `n` bytes are equal.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bcmp(s1: *const c_void, s2: *const c_void, n: usize) -> i32 {
    let (a, b) = (s1.cast::<u8>(), s2.cast::<u8>());
    let diff = unsafe {
        if n <= 16 {
            if n >= 8 {
                (ld8(a, 0) ^ ld8(b, 0)) | (ld8(a, n - 8) ^ ld8(b, n - 8))
            } else if n >= 4 {
                let x = ld(a.cast::<u32>()) ^ ld(b.cast::<u32>());
                let y = ld(a.add(n - 4).cast::<u32>()) ^ ld(b.add(n - 4).cast::<u32>());
                u64::from(x | y)
            } else if n >= 2 {
                let x = ld(a.cast::<u16>()) ^ ld(b.cast::<u16>());
                let y = ld(a.add(n - 2).cast::<u16>()) ^ ld(b.add(n - 2).cast::<u16>());
                u64::from(x | y)
            } else if n == 1 {
                u64::from(ld(a) ^ ld(b))
            } else {
                0
            }
        } else if n <= 32 {
            let t = n - 16;
            (ld8(a, 0) ^ ld8(b, 0))
                | (ld8(a, 8) ^ ld8(b, 8))
                | (ld8(a, t) ^ ld8(b, t))
                | (ld8(a, t + 8) ^ ld8(b, t + 8))
        } else {
            // 32 bytes per step, then the (overlapping) last 32 bytes.
            let end = n - 32;
            let mut i = 0;
            loop {
                if i >= end {
                    break diff32(a, b, end);
                }
                let x = diff32(a, b, i);
                if x != 0 {
                    break x;
                }
                i = i.wrapping_add(32);
            }
        }
    };
    (diff != 0) as i32
}

/// Difference of the first differing bytes of two unequal big-endian words.
#[inline(always)]
fn first_byte_diff(x: u64, y: u64) -> i32 {
    // `x != y`, so the leading-zero count is at most 63 and `shift` is one of
    // 0, 8, .., 56.
    let shift = 56 ^ ((x ^ y).leading_zeros() & 56);
    (x.wrapping_shr(shift) & 0xff) as i32 - (y.wrapping_shr(shift) & 0xff) as i32
}

/// Lexicographic unsigned byte order; returns the difference of the first
/// differing bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn memcmp(s1: *const c_void, s2: *const c_void, n: usize) -> i32 {
    let (a, b) = (s1.cast::<u8>(), s2.cast::<u8>());
    // Big-endian words: integer order is byte-lexicographic order. LLVM
    // compares the native loads and byte-swaps (`MOVBE`/`BSWAP`) only once a
    // word differs.
    let be64 = |p: *const u8, i: usize| u64::from_be(unsafe { ld8(p, i) });
    let be32 = |p: *const u8, i: usize| {
        u64::from(u32::from_be(unsafe { ld(p.add(i).cast::<u32>()) }))
    };
    unsafe {
        if n >= 8 {
            let end = n - 8;
            let mut i = 0;
            // Skip equal 32-byte blocks (slice equality lowers to `memcmp`:
            // this target has no `bcmp` in LLVM's library info).
            // `i <= end` throughout, so the wrapping ops are exact (and keep
            // the debug-profile overflow checks out of the loop).
            while end.wrapping_sub(i) >= 32 {
                if diff32(a, b, i) != 0 {
                    break;
                }
                i = i.wrapping_add(32);
            }
            while i < end {
                let (x, y) = (be64(a, i), be64(b, i));
                if x != y {
                    return first_byte_diff(x, y);
                }
                i += 8;
            }
            // The last 8 bytes; any overlap with the loop is known equal.
            let (x, y) = (be64(a, end), be64(b, end));
            if x != y {
                return first_byte_diff(x, y);
            }
        } else if n >= 4 {
            for i in [0, n - 4] {
                let (x, y) = (be32(a, i), be32(b, i));
                if x != y {
                    return first_byte_diff(x, y);
                }
            }
        } else {
            for i in 0..n {
                let (x, y) = (ld(a.add(i)), ld(b.add(i)));
                if x != y {
                    return i32::from(x) - i32::from(y);
                }
            }
        }
    }
    0
}
