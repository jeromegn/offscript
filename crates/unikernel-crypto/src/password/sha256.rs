//! RustCrypto's fixed-output SHA-256 digest interface with guest CPU detection.
//! Adapted from sha2 0.10.9 core_api.rs (see ../../sha-ni/LICENSE-MIT).
//! Keep the HMAC and PBKDF2 implementations identical on both paths.

use crate::hw_crypto::{self, F_SHA};
use sha2::digest::{
    HashMarker, Output,
    block_buffer::Eager,
    core_api::{
        Block, BlockSizeUser, Buffer, BufferKindUser, CoreWrapper, FixedOutputCore, OutputSizeUser,
        UpdateCore,
    },
    typenum::{U32, U64},
};

pub(super) type Sha256 = CoreWrapper<GuestSha256>;

/// The HMAC pads are prepared once per derivation. Cloning a pad
/// carries its choice of backend through all subsequent rounds.
#[derive(Clone)]
pub(super) struct GuestSha256 {
    state: [u32; 8],
    // Each message is at most 4096 input bytes plus HMAC and PBKDF2 framing.
    blocks: u32,
    sha_ni: bool,
}

impl Default for GuestSha256 {
    fn default() -> Self {
        Self {
            state: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
                0x5be0cd19,
            ],
            blocks: 0,
            sha_ni: hw_crypto::features() & F_SHA != 0,
        }
    }
}

impl HashMarker for GuestSha256 {}
impl BlockSizeUser for GuestSha256 {
    type BlockSize = U64;
}
impl BufferKindUser for GuestSha256 {
    type BufferKind = Eager;
}
impl OutputSizeUser for GuestSha256 {
    type OutputSize = U32;
}

impl UpdateCore for GuestSha256 {
    #[inline]
    fn update_blocks(&mut self, blocks: &[Block<Self>]) {
        unsafe extern "C" {
            fn offscript_sha256_ni(state: &mut [u32; 8], blocks: *const [u8; 64], count: usize);
        }
        self.blocks += blocks.len() as u32;
        if self.sha_ni {
            // SAFETY: only Default can set sha_ni after checking the
            // guest CPUID. Block<Self> has the layout of [u8; 64], as
            // in sha2::compress256. It cannot alias the mutable state.
            unsafe { offscript_sha256_ni(&mut self.state, blocks.as_ptr().cast(), blocks.len()) }
        } else {
            sha2::compress256(&mut self.state, blocks);
        }
    }
}

impl FixedOutputCore for GuestSha256 {
    #[inline]
    fn finalize_fixed_core(&mut self, buffer: &mut Buffer<Self>, out: &mut Output<Self>) {
        let bits = 8 * (buffer.get_pos() as u64 + 64 * u64::from(self.blocks));
        buffer.len64_padding_be(bits, |b| self.update_blocks(core::slice::from_ref(b)));
        for (chunk, word) in out.chunks_exact_mut(4).zip(&self.state) {
            chunk.copy_from_slice(&word.to_be_bytes());
        }
    }
}
