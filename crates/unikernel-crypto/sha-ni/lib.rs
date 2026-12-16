//! Freestanding SHA-NI compression. x86_sha.rs and the SHA-256 constants
//! from consts.rs are verbatim RustCrypto sha2 0.11.3 (see LICENSE-MIT).
#![no_std]

mod consts;
mod x86_sha;

/// # Safety
/// The vCPU has SHA, SSSE3 and SSE4.1. The caller owns the eight state
/// words and supplies count complete input blocks disjoint from them.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn offscript_sha256_ni(
    state: &mut [u32; 8],
    blocks: *const [u8; 64],
    count: usize,
) {
    unsafe { x86_sha::compress(state, core::slice::from_raw_parts(blocks, count)) }
}
