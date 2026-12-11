//! Ring-0 hardware silicon Web Crypto primitives (`RDRAND`, `SHA-NI`,
//! `AES-NI`, `PCLMULQDQ`) for the `#![no_std]` unikernel host bridge.
//!
//! `x86_64-unknown-none` is a soft-float target: LLVM cannot lower the
//! `core::arch` SSE intrinsics there (`__m128i` values are illegal types), so
//! every vector kernel below is a self-contained `asm!` / `global_asm!` block
//! that loads its operands from memory, declares its `xmm` clobbers, and stores
//! its results back. Rust code around the kernels never holds values in `xmm`
//! registers, and Wasm callers treat host calls as clobbering every
//! caller-saved SysV register, so the kernels need no extra save/restore.
//!
//! Feature detection runs `CPUID` once and caches the result in `.bss`;
//! [`invalidate_features`] drops the cache whenever the host bumps
//! `ControlPage::resume_generation` (snapshot restore, possibly on another host).
//!
//! Semantics mirror `crates/crypto-host` (RustCrypto adapters used by the
//! reference `offscript` CLI) byte for byte, including error codes:
//! `3` = OperationError / DataError, `28` = NotSupportedError, `30` = bad key.

use core::arch::{asm, global_asm};
use core::sync::atomic::{AtomicU32, Ordering, compiler_fence};

// ---------------------------------------------------------------------------
// Cached CPUID feature detection
// ---------------------------------------------------------------------------

const F_INIT: u32 = 1 << 31;
/// `RDRAND`.
pub const F_RDRAND: u32 = 1 << 0;
/// `AES-NI` + `PCLMULQDQ` + `SSSE3` + `SSE4.1` (AES modes and GHASH).
pub const F_AES: u32 = 1 << 1;
/// `SHA-NI` + `SSSE3` + `SSE4.1` (SHA-256 compression).
pub const F_SHA: u32 = 1 << 2;
/// `PCLMULQDQ` + `SSE4.1` (CRC-32 folding).
pub const F_CLMUL: u32 = 1 << 3;
/// `BMI1` + `BMI2` (`RORX` / `ANDN` in the scalar SHA-384/512 rounds).
pub const F_BMI2: u32 = 1 << 4;
/// `AVX2` with OS-enabled `YMM` state (`OSXSAVE` + `XCR0[2:1]`), plus `BMI1` +
/// `BMI2`: the SHA-384/512 `YMM` message-schedule kernel.
pub const F_AVX2: u32 = 1 << 5;

static FEATURES: AtomicU32 = AtomicU32::new(0);

#[inline]
pub fn features() -> u32 {
    let cached = FEATURES.load(Ordering::Relaxed);
    if cached & F_INIT != 0 {
        return cached;
    }
    let detected = detect() | F_INIT;
    FEATURES.store(detected, Ordering::Relaxed);
    detected
}

/// Forget cached `CPUID` results (called on snapshot restore / clone fork).
#[inline]
pub fn invalidate_features() {
    FEATURES.store(0, Ordering::Relaxed);
}

#[cold]
fn detect() -> u32 {
    use core::arch::x86_64::__cpuid_count;
    let max_leaf = __cpuid_count(0, 0).eax;
    let ecx = __cpuid_count(1, 0).ecx;
    let bit = |b: u32| ecx & (1 << b) != 0;
    let (pclmul, ssse3, sse41, aes, rdrand) = (bit(1), bit(9), bit(19), bit(25), bit(30));
    let (osxsave, avx) = (bit(27), bit(28));
    let mut f = 0;
    if rdrand {
        f |= F_RDRAND;
    }
    if pclmul && sse41 {
        f |= F_CLMUL;
        if aes && ssse3 {
            f |= F_AES;
        }
    }
    if max_leaf >= 7 {
        let ebx7 = __cpuid_count(7, 0).ebx;
        if ssse3 && sse41 && ebx7 & (1 << 29) != 0 {
            f |= F_SHA;
        }
        if ebx7 & (1 << 3) != 0 && ebx7 & (1 << 8) != 0 {
            f |= F_BMI2;
            // `XGETBV` is only defined once the OS set `CR4.OSXSAVE`; XCR0
            // bits 1 (SSE) and 2 (AVX) say the `YMM` state is enabled.
            if osxsave && avx && ebx7 & (1 << 5) != 0 && xcr0() & 0x6 == 0x6 {
                f |= F_AVX2;
            }
        }
    }
    f
}

/// `XGETBV(0)`; callers must have checked `CPUID.1:ECX.OSXSAVE`.
#[inline]
fn xcr0() -> u64 {
    let (lo, hi): (u32, u32);
    unsafe {
        asm!("xgetbv", in("ecx") 0u32, out("eax") lo, out("edx") hi, options(nomem, nostack, preserves_flags));
    }
    u64::from(lo) | (u64::from(hi) << 32)
}

// ---------------------------------------------------------------------------
// Hygiene helpers
// ---------------------------------------------------------------------------

/// Overwrite secret material in a way the optimizer cannot elide.
#[inline]
pub fn zeroize<T: Copy + Default>(buf: &mut [T]) {
    for v in buf.iter_mut() {
        unsafe { core::ptr::write_volatile(v, T::default()) };
    }
    compiler_fence(Ordering::SeqCst);
}

/// Constant-time equality (length is public).
#[inline]
pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b) {
        diff |= x ^ y;
    }
    core::hint::black_box(diff) == 0
}

#[inline]
fn xor_into(out: &mut [u8], a: &[u8], b: &[u8]) {
    let n = out.len();
    let mut i = 0;
    while i + 8 <= n {
        let x = u64::from_ne_bytes(a[i..i + 8].try_into().unwrap())
            ^ u64::from_ne_bytes(b[i..i + 8].try_into().unwrap());
        out[i..i + 8].copy_from_slice(&x.to_ne_bytes());
        i += 8;
    }
    while i < n {
        out[i] = a[i] ^ b[i];
        i += 1;
    }
}

// ---------------------------------------------------------------------------
// RDRAND hardware CSPRNG
// ---------------------------------------------------------------------------

#[inline]
fn rdrand64() -> Option<u64> {
    // Intel recommends 10 retries; all-ones is the signature of the known AMD
    // post-resume erratum (CF=1 with a stuck value), so treat it as a failure.
    for _ in 0..10 {
        let value: u64;
        let ok: u8;
        unsafe {
            asm!(
                "rdrand {v}",
                "setc {ok}",
                v = out(reg) value,
                ok = out(reg_byte) ok,
                options(nomem, nostack),
            );
        }
        if ok != 0 && value != u64::MAX {
            return Some(value);
        }
    }
    None
}

/// Fill `buf` from `RDRAND`; `false` if unsupported or the DRNG failed.
pub fn rdrand_fill(buf: &mut [u8]) -> bool {
    if features() & F_RDRAND == 0 {
        return false;
    }
    let mut chunks = buf.chunks_exact_mut(8);
    for chunk in &mut chunks {
        let Some(v) = rdrand64() else { return false };
        chunk.copy_from_slice(&v.to_le_bytes());
    }
    let rest = chunks.into_remainder();
    if !rest.is_empty() {
        let Some(v) = rdrand64() else { return false };
        rest.copy_from_slice(&v.to_le_bytes()[..rest.len()]);
    }
    true
}

/// `crypto.getRandomValues` fill. Bulk requests (>= 512 bytes) with AES-NI
/// expand a fresh 256-bit key and 128-bit counter drawn from `RDRAND` for this
/// call only into an AES-256-CTR keystream (CTR_DRBG-style, no state retained
/// between calls); shorter requests read `RDRAND` directly. `false` if
/// `RDRAND` is unavailable or failed (the caller falls back to the host).
pub fn random_fill(buf: &mut [u8]) -> bool {
    if buf.len() < 512 || features() & F_AES == 0 {
        return rdrand_fill(buf);
    }
    let mut seed = [0u8; 48];
    if !rdrand_fill(&mut seed) {
        return false;
    }
    let Some(aes) = Aes::new(&seed[..32]) else {
        zeroize(&mut seed);
        return false;
    };
    let mut counter = u128::from_le_bytes(seed[32..].try_into().unwrap());
    zeroize(&mut seed);
    let whole = buf.len() / 16 * 16;
    for block in buf[..whole].chunks_exact_mut(16) {
        block.copy_from_slice(&counter.to_le_bytes());
        counter = counter.wrapping_add(1);
    }
    aes.blocks(&mut buf[..whole]);
    let rest = buf.len() - whole;
    if rest > 0 {
        let mut last = counter.to_le_bytes();
        aes.blocks(&mut last);
        buf[whole..].copy_from_slice(&last[..rest]);
        zeroize(&mut last);
    }
    true
}

// ---------------------------------------------------------------------------
// SHA-1 / SHA-256 (SHA-NI) / SHA-384 / SHA-512 (FIPS 180-4)
// ---------------------------------------------------------------------------

#[repr(C, align(64))]
struct K256Table([u32; 64]);

static K256: K256Table = K256Table([
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
]);

static K512: [u64; 80] = [
    0x428a2f98d728ae22,
    0x7137449123ef65cd,
    0xb5c0fbcfec4d3b2f,
    0xe9b5dba58189dbbc,
    0x3956c25bf348b538,
    0x59f111f1b605d019,
    0x923f82a4af194f9b,
    0xab1c5ed5da6d8118,
    0xd807aa98a3030242,
    0x12835b0145706fbe,
    0x243185be4ee4b28c,
    0x550c7dc3d5ffb4e2,
    0x72be5d74f27b896f,
    0x80deb1fe3b1696b1,
    0x9bdc06a725c71235,
    0xc19bf174cf692694,
    0xe49b69c19ef14ad2,
    0xefbe4786384f25e3,
    0x0fc19dc68b8cd5b5,
    0x240ca1cc77ac9c65,
    0x2de92c6f592b0275,
    0x4a7484aa6ea6e483,
    0x5cb0a9dcbd41fbd4,
    0x76f988da831153b5,
    0x983e5152ee66dfab,
    0xa831c66d2db43210,
    0xb00327c898fb213f,
    0xbf597fc7beef0ee4,
    0xc6e00bf33da88fc2,
    0xd5a79147930aa725,
    0x06ca6351e003826f,
    0x142929670a0e6e70,
    0x27b70a8546d22ffc,
    0x2e1b21385c26c926,
    0x4d2c6dfc5ac42aed,
    0x53380d139d95b3df,
    0x650a73548baf63de,
    0x766a0abb3c77b2a8,
    0x81c2c92e47edaee6,
    0x92722c851482353b,
    0xa2bfe8a14cf10364,
    0xa81a664bbc423001,
    0xc24b8b70d0f89791,
    0xc76c51a30654be30,
    0xd192e819d6ef5218,
    0xd69906245565a910,
    0xf40e35855771202a,
    0x106aa07032bbd1b8,
    0x19a4c116b8d2d0c8,
    0x1e376c085141ab53,
    0x2748774cdf8eeb99,
    0x34b0bcb5e19b48a8,
    0x391c0cb3c5c95a63,
    0x4ed8aa4ae3418acb,
    0x5b9cca4f7763e373,
    0x682e6ff3d6b2b8a3,
    0x748f82ee5defb2fc,
    0x78a5636f43172f60,
    0x84c87814a1f0ab72,
    0x8cc702081a6439ec,
    0x90befffa23631e28,
    0xa4506cebde82bde9,
    0xbef9a3f7b2c67915,
    0xc67178f2e372532b,
    0xca273eceea26619c,
    0xd186b8c721c0c207,
    0xeada7dd6cde0eb1e,
    0xf57d4f7fee6ed178,
    0x06f067aa72176fba,
    0x0a637dc5a2c898a6,
    0x113f9804bef90dae,
    0x1b710b35131c471b,
    0x28db77f523047d84,
    0x32caab7b40c72493,
    0x3c9ebe0a15c9bebc,
    0x431d67c49c100d4c,
    0x4cc5d4becb3e42b6,
    0x597f299cfc657e2a,
    0x5fcb6fab3ad6faec,
    0x6c44198c4a475817,
];

const H1: [u32; 5] = [0x67452301, 0xefcdab89, 0x98badcfe, 0x10325476, 0xc3d2e1f0];
const H256: [u32; 8] = [
    0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
];
const H384: [u64; 8] = [
    0xcbbb9d5dc1059ed8,
    0x629a292a367cd507,
    0x9159015a3070dd17,
    0x152fecd8f70e5939,
    0x67332667ffc00b31,
    0x8eb44a8768581511,
    0xdb0c2e0d64f98fa7,
    0x47b5481dbefa4fa4,
];
const H512: [u64; 8] = [
    0x6a09e667f3bcc908,
    0xbb67ae8584caa73b,
    0x3c6ef372fe94f82b,
    0xa54ff53a5f1d36f1,
    0x510e527fade682d1,
    0x9b05688c2b3e6c1f,
    0x1f83d9abfb41bd6b,
    0x5be0cd19137e2179,
];

// SHA-NI SHA-256 block function (port of Linux `arch/x86/crypto/sha256_ni_asm.S`).
// `extern "C" fn(state: *mut [u32; 8], data: *const u8, blocks: usize)`.
global_asm!(
    ".pushsection .text.offscript_sha256_ni,\"ax\",@progbits",
    ".macro offscript_sha256_4r i, m0, m1, m2, m3",
    ".if \\i < 16",
    "movdqu \\i*4(%rsi), \\m0",
    "pshufb %xmm8, \\m0",
    ".endif",
    "movdqu (\\i-32)*4(%rax), %xmm0",
    "paddd \\m0, %xmm0",
    "sha256rnds2 %xmm1, %xmm2",
    ".if \\i >= 12 && \\i < 60",
    "movdqa \\m0, %xmm7",
    "palignr $4, \\m3, %xmm7",
    "paddd %xmm7, \\m1",
    "sha256msg2 \\m0, \\m1",
    ".endif",
    "punpckhqdq %xmm0, %xmm0",
    "sha256rnds2 %xmm2, %xmm1",
    ".if \\i >= 4 && \\i < 52",
    "sha256msg1 \\m0, \\m3",
    ".endif",
    ".endm",
    ".globl offscript_sha256_ni_blocks",
    ".p2align 4",
    "offscript_sha256_ni_blocks:",
    "shl $6, %rdx",
    "jz 9f",
    "add %rsi, %rdx",
    "movdqu {mask}(%rip), %xmm8",
    "lea {k}+32*4(%rip), %rax",
    "movdqu 0*16(%rdi), %xmm1",
    "movdqu 1*16(%rdi), %xmm2",
    "movdqa %xmm1, %xmm7",
    "punpcklqdq %xmm2, %xmm1",
    "punpckhqdq %xmm7, %xmm2",
    "pshufd $0x1B, %xmm1, %xmm1",
    "pshufd $0xB1, %xmm2, %xmm2",
    "2:",
    "movdqa %xmm1, %xmm9",
    "movdqa %xmm2, %xmm10",
    ".irp i, 0, 16, 32, 48",
    "offscript_sha256_4r (\\i + 0), %xmm3, %xmm4, %xmm5, %xmm6",
    "offscript_sha256_4r (\\i + 4), %xmm4, %xmm5, %xmm6, %xmm3",
    "offscript_sha256_4r (\\i + 8), %xmm5, %xmm6, %xmm3, %xmm4",
    "offscript_sha256_4r (\\i + 12), %xmm6, %xmm3, %xmm4, %xmm5",
    ".endr",
    "paddd %xmm9, %xmm1",
    "paddd %xmm10, %xmm2",
    "add $64, %rsi",
    "cmp %rdx, %rsi",
    "jne 2b",
    "movdqa %xmm1, %xmm7",
    "punpcklqdq %xmm2, %xmm1",
    "punpckhqdq %xmm7, %xmm2",
    "pshufd $0xB1, %xmm1, %xmm1",
    "pshufd $0x1B, %xmm2, %xmm2",
    "movdqu %xmm2, 0*16(%rdi)",
    "movdqu %xmm1, 1*16(%rdi)",
    "9:",
    "ret",
    ".purgem offscript_sha256_4r",
    ".popsection",
    k = sym K256,
    mask = sym SHA256_FLIP_MASK,
    options(att_syntax),
);

static SHA256_FLIP_MASK: [u8; 16] = [3, 2, 1, 0, 7, 6, 5, 4, 11, 10, 9, 8, 15, 14, 13, 12];

unsafe extern "C" {
    fn offscript_sha256_ni_blocks(state: *mut u32, data: *const u8, blocks: usize);
}

// SHA-NI SHA-1 block function (port of Linux `arch/x86/crypto/sha1_ni_asm.S`).
// `extern "C" fn(state: *mut [u32; 5], data: *const u8, blocks: usize)`.
global_asm!(
    ".pushsection .text.offscript_sha1_ni,\"ax\",@progbits",
    ".macro offscript_sha1_4r i, m0, m1, m2, m3, e0, e1",
    ".if \\i < 16",
    "movdqu \\i*4(%rsi), \\m0",
    "pshufb %xmm7, \\m0",
    ".endif",
    ".if \\i == 0",
    "paddd \\m0, \\e0",
    ".else",
    "sha1nexte \\m0, \\e0",
    ".endif",
    "movdqa %xmm0, \\e1",
    ".if \\i >= 12 && \\i < 76",
    "sha1msg2 \\m0, \\m1",
    ".endif",
    "sha1rnds4 $(\\i / 20), \\e0, %xmm0",
    ".if \\i >= 4 && \\i < 68",
    "sha1msg1 \\m0, \\m3",
    ".endif",
    ".if \\i >= 8 && \\i < 72",
    "pxor \\m0, \\m2",
    ".endif",
    ".endm",
    ".globl offscript_sha1_ni_blocks",
    ".p2align 4",
    "offscript_sha1_ni_blocks:",
    "shl $6, %rdx",
    "jz 9f",
    "add %rsi, %rdx",
    "movd 16(%rdi), %xmm1",
    "pslldq $12, %xmm1",
    "movdqu (%rdi), %xmm0",
    "pshufd $0x1B, %xmm0, %xmm0",
    "movdqu {mask}(%rip), %xmm7",
    "2:",
    "movdqa %xmm1, %xmm9",
    "movdqa %xmm0, %xmm8",
    ".irp i, 0, 16, 32, 48, 64",
    "offscript_sha1_4r (\\i + 0), %xmm3, %xmm4, %xmm5, %xmm6, %xmm1, %xmm2",
    "offscript_sha1_4r (\\i + 4), %xmm4, %xmm5, %xmm6, %xmm3, %xmm2, %xmm1",
    "offscript_sha1_4r (\\i + 8), %xmm5, %xmm6, %xmm3, %xmm4, %xmm1, %xmm2",
    "offscript_sha1_4r (\\i + 12), %xmm6, %xmm3, %xmm4, %xmm5, %xmm2, %xmm1",
    ".endr",
    "sha1nexte %xmm9, %xmm1",
    "paddd %xmm8, %xmm0",
    "add $64, %rsi",
    "cmp %rdx, %rsi",
    "jne 2b",
    "pshufd $0x1B, %xmm0, %xmm0",
    "movdqu %xmm0, (%rdi)",
    "pextrd $3, %xmm1, 16(%rdi)",
    "9:",
    "ret",
    ".purgem offscript_sha1_4r",
    ".popsection",
    mask = sym BSWAP_MASK,
    options(att_syntax),
);

unsafe extern "C" {
    fn offscript_sha1_ni_blocks(state: *mut u32, data: *const u8, blocks: usize);
}

fn sha1_compress(h: &mut [u32; 8], blocks: &[u8]) {
    if blocks.len() >= 64 && features() & F_SHA != 0 {
        // The kernel reads 16 bytes at `h` (h[0..4]) plus h[4]; `h` is [u32; 8].
        unsafe { offscript_sha1_ni_blocks(h.as_mut_ptr(), blocks.as_ptr(), blocks.len() / 64) };
        return;
    }
    for block in blocks.chunks_exact(64) {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes(block[i * 4..i * 4 + 4].try_into().unwrap());
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let (mut a, mut b, mut c, mut d, mut e) = (h[0], h[1], h[2], h[3], h[4]);
        for (i, wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | (!b & d), 0x5a82_7999),
                20..=39 => (b ^ c ^ d, 0x6ed9_eba1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8f1b_bcdc),
                _ => (b ^ c ^ d, 0xca62_c1d6),
            };
            let t = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(*wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = t;
        }
        for (s, v) in h.iter_mut().zip([a, b, c, d, e]) {
            *s = s.wrapping_add(v);
        }
        zeroize(&mut w);
    }
}

fn sha256_soft(h: &mut [u32; 8], blocks: &[u8]) {
    for block in blocks.chunks_exact(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes(block[i * 4..i * 4 + 4].try_into().unwrap());
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let mut s = *h;
        for i in 0..64 {
            let e = s[4];
            let a = s[0];
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & s[5]) ^ (!e & s[6]);
            let t1 = s[7]
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K256.0[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & s[1]) ^ (a & s[2]) ^ (s[1] & s[2]);
            s = [
                t1.wrapping_add(s0.wrapping_add(maj)),
                a,
                s[1],
                s[2],
                s[3].wrapping_add(t1),
                e,
                s[5],
                s[6],
            ];
        }
        for (hv, v) in h.iter_mut().zip(s) {
            *hv = hv.wrapping_add(v);
        }
        zeroize(&mut w);
    }
}

#[inline]
fn sha256_compress(h: &mut [u32; 8], blocks: &[u8]) {
    if blocks.is_empty() {
        return;
    }
    if features() & F_SHA != 0 {
        unsafe { offscript_sha256_ni_blocks(h.as_mut_ptr(), blocks.as_ptr(), blocks.len() / 64) };
    } else {
        sha256_soft(h, blocks);
    }
}

fn sha512_compress(h: &mut [u64; 8], blocks: &[u8]) {
    let n = blocks.len() / 128;
    if n == 0 {
        return;
    }
    let f = features();
    if f & F_AVX2 != 0 {
        // SAFETY: AVX2 (with OS-enabled YMM state), BMI1 and BMI2 were just
        // checked via CPUID/XGETBV; the kernel reads `n` whole blocks.
        unsafe { offscript_sha512_avx2_blocks(h.as_mut_ptr(), blocks.as_ptr(), n) };
    } else if f & F_BMI2 != 0 {
        // SAFETY: BMI1/BMI2 presence was just checked via CPUID.
        unsafe { sha512_blocks_bmi2(h, blocks) }
    } else {
        sha512_blocks(h, blocks)
    }
}

// AVX2 + BMI2 SHA-512 block function.
// `extern "C" fn(state: *mut [u64; 8], data: *const u8, blocks: usize)`, `blocks > 0`.
//
// The message schedule runs four words at a time in `ymm4..ymm7` (one 256-bit
// register holds W[t..t+4]); each group of four rounds first stores
// `W[t..t+4] + K[t..t+4]` (one `vpaddq`) to a 128-byte stack ring, then
// expands the next four words while the scalar rounds consume the ring:
// independent instruction streams that out-of-order cores overlap. The rounds
// keep a..h in r8..r15 (renamed per round by the macro arguments) and use
// `RORX` for the Σ rotations, `ANDN` for Ch, and Maj = b ^ ((a ^ b) & (b ^ c))
// with `a ^ b` carried into the next round (rax/rsi alternate).
//
// σ0/σ1 rotates are shift pairs (AVX2 has no 64-bit vector rotate). The
// σ1 terms of W[t], W[t+1] need W[t-2], W[t-1] (the high lane of the newest
// register) and those of W[t+2], W[t+3] need the just-computed W[t], W[t+1],
// so σ1 is applied twice to lane-isolated copies (`vperm2i128` zeroing).
//
// Interrupt safety: only this function touches `ymm` state. Ring-0 handlers
// save `xmm0..15` with legacy-SSE `movaps` (which preserves `ymm[255:128]`)
// and are otherwise integer-only. The exit path zeroes the stack ring and all
// vector registers (`vzeroall`, which also avoids AVX→SSE transition costs).
global_asm!(
    ".pushsection .text.offscript_sha512_avx2,\"ax\",@progbits",
    // σ1(x) = ror19 ^ ror61 ^ shr6 into \out (clobbers ymm8).
    ".macro offscript_sha512_sigma1 x, out",
    "vpsrlq $19, \\x, \\out",
    "vpsllq $45, \\x, %ymm8",
    "vpxor %ymm8, \\out, \\out",
    "vpsrlq $61, \\x, %ymm8",
    "vpxor %ymm8, \\out, \\out",
    "vpsllq $3, \\x, %ymm8",
    "vpxor %ymm8, \\out, \\out",
    "vpsrlq $6, \\x, %ymm8",
    "vpxor %ymm8, \\out, \\out",
    ".endm",
    // \ya..\yd = W[t-16..t-12], W[t-12..t-8], W[t-8..t-4], W[t-4..t];
    // \ya becomes W[t..t+4].
    ".macro offscript_sha512_sched ya, yb, yc, yd",
    "vperm2i128 $0x21, \\yb, \\ya, %ymm1",
    "vpalignr $8, \\ya, %ymm1, %ymm1", // W[t-15..t-11]
    "vperm2i128 $0x21, \\yd, \\yc, %ymm2",
    "vpalignr $8, \\yc, %ymm2, %ymm2", // W[t-7..t-3]
    "vpaddq \\ya, %ymm2, %ymm2",
    "vpsrlq $1, %ymm1, %ymm3", // σ0
    "vpsllq $63, %ymm1, %ymm8",
    "vpxor %ymm8, %ymm3, %ymm3",
    "vpsrlq $8, %ymm1, %ymm8",
    "vpxor %ymm8, %ymm3, %ymm3",
    "vpsllq $56, %ymm1, %ymm8",
    "vpxor %ymm8, %ymm3, %ymm3",
    "vpsrlq $7, %ymm1, %ymm8",
    "vpxor %ymm8, %ymm3, %ymm3",
    "vpaddq %ymm3, %ymm2, \\ya",
    "vperm2i128 $0x81, \\yd, \\yd, %ymm1", // [W[t-2], W[t-1], 0, 0]
    "offscript_sha512_sigma1 %ymm1, %ymm3",
    "vpaddq %ymm3, \\ya, \\ya", // W[t], W[t+1] final
    "vperm2i128 $0x08, \\ya, \\ya, %ymm1", // [0, 0, W[t], W[t+1]]
    "offscript_sha512_sigma1 %ymm1, %ymm3",
    "vpaddq %ymm3, \\ya, \\ya",
    ".endm",
    // One round; \off is the W+K ring offset. \xbc holds b ^ c on entry,
    // \xab receives a ^ b.
    ".macro offscript_sha512_r a, b, c, d, e, f, g, h, off, xab, xbc",
    "add \\off(%rsp), \\h",
    "andn \\g, \\e, %rcx",
    "mov \\f, %rdx",
    "and \\e, %rdx",
    "rorx $14, \\e, %rbx",
    "rorx $18, \\e, %rdi",
    "lea (%rcx,%rdx), %rcx", // Ch: the two terms are disjoint
    "xor %rdi, %rbx",
    "rorx $41, \\e, %rdi",
    "add %rcx, \\h",
    "xor %rdi, %rbx", // Σ1(e)
    "add %rbx, \\h", // T1
    "mov \\a, \\xab",
    "rorx $28, \\a, %rbx",
    "rorx $34, \\a, %rdi",
    "xor \\b, \\xab",
    "add \\h, \\d",
    "xor %rdi, %rbx",
    "rorx $39, \\a, %rdi",
    "and \\xab, \\xbc",
    "xor %rdi, %rbx", // Σ0(a)
    "xor \\b, \\xbc", // Maj(a, b, c)
    "add %rbx, \\h",
    "add \\xbc, \\h",
    ".endm",
    // Four rounds on W[t..t+4] = \ya (ring slot \j, K at 32*\j(%rbp)),
    // optionally expanding the next four schedule words into \ya.
    ".macro offscript_sha512_4r j, sched, ya, yb, yc, yd, a, b, c, d, e, f, g, h",
    "vpaddq 32*\\j(%rbp), \\ya, %ymm0",
    "vmovdqa %ymm0, 32*\\j(%rsp)",
    ".if \\sched",
    "offscript_sha512_sched \\ya, \\yb, \\yc, \\yd",
    ".endif",
    "offscript_sha512_r \\a, \\b, \\c, \\d, \\e, \\f, \\g, \\h, 32*\\j+0, %rax, %rsi",
    "offscript_sha512_r \\h, \\a, \\b, \\c, \\d, \\e, \\f, \\g, 32*\\j+8, %rsi, %rax",
    "offscript_sha512_r \\g, \\h, \\a, \\b, \\c, \\d, \\e, \\f, 32*\\j+16, %rax, %rsi",
    "offscript_sha512_r \\f, \\g, \\h, \\a, \\b, \\c, \\d, \\e, 32*\\j+24, %rsi, %rax",
    ".endm",
    ".macro offscript_sha512_16r sched",
    "offscript_sha512_4r 0, \\sched, %ymm4, %ymm5, %ymm6, %ymm7, %r8, %r9, %r10, %r11, %r12, %r13, %r14, %r15",
    "offscript_sha512_4r 1, \\sched, %ymm5, %ymm6, %ymm7, %ymm4, %r12, %r13, %r14, %r15, %r8, %r9, %r10, %r11",
    "offscript_sha512_4r 2, \\sched, %ymm6, %ymm7, %ymm4, %ymm5, %r8, %r9, %r10, %r11, %r12, %r13, %r14, %r15",
    "offscript_sha512_4r 3, \\sched, %ymm7, %ymm4, %ymm5, %ymm6, %r12, %r13, %r14, %r15, %r8, %r9, %r10, %r11",
    ".endm",
    ".globl offscript_sha512_avx2_blocks",
    ".p2align 4",
    "offscript_sha512_avx2_blocks:",
    "push %rbx",
    "push %rbp",
    "push %r12",
    "push %r13",
    "push %r14",
    "push %r15",
    // Frame (32-byte aligned): [0, 128) W+K ring, 128 state, 136 data,
    // 144 end, 152 caller rsp.
    "mov %rsp, %rax",
    "sub $160, %rsp",
    "and $-32, %rsp",
    "mov %rax, 152(%rsp)",
    "shl $7, %rdx",
    "add %rsi, %rdx",
    "mov %rdi, 128(%rsp)",
    "mov %rdx, 144(%rsp)",
    "vmovdqu {flip}(%rip), %ymm9",
    "mov 0(%rdi), %r8",
    "mov 8(%rdi), %r9",
    "mov 16(%rdi), %r10",
    "mov 24(%rdi), %r11",
    "mov 32(%rdi), %r12",
    "mov 40(%rdi), %r13",
    "mov 48(%rdi), %r14",
    "mov 56(%rdi), %r15",
    "2:",
    "vmovdqu 0(%rsi), %ymm4",
    "vmovdqu 32(%rsi), %ymm5",
    "vmovdqu 64(%rsi), %ymm6",
    "vmovdqu 96(%rsi), %ymm7",
    "vpshufb %ymm9, %ymm4, %ymm4",
    "vpshufb %ymm9, %ymm5, %ymm5",
    "vpshufb %ymm9, %ymm6, %ymm6",
    "vpshufb %ymm9, %ymm7, %ymm7",
    "mov %rsi, 136(%rsp)",
    "lea {k}(%rip), %rbp",
    "mov %r9, %rsi",
    "xor %r10, %rsi", // b ^ c for round 0
    // Rounds 0..64 with the schedule for W[16..80].
    "3:",
    "offscript_sha512_16r 1",
    "add $128, %rbp",
    "lea {k}+512(%rip), %rax", // rax is free between round groups
    "cmp %rax, %rbp",
    "jne 3b",
    // Rounds 64..80.
    "offscript_sha512_16r 0",
    "mov 128(%rsp), %rdi",
    "add 0(%rdi), %r8",
    "add 8(%rdi), %r9",
    "add 16(%rdi), %r10",
    "add 24(%rdi), %r11",
    "add 32(%rdi), %r12",
    "add 40(%rdi), %r13",
    "add 48(%rdi), %r14",
    "add 56(%rdi), %r15",
    "mov %r8, 0(%rdi)",
    "mov %r9, 8(%rdi)",
    "mov %r10, 16(%rdi)",
    "mov %r11, 24(%rdi)",
    "mov %r12, 32(%rdi)",
    "mov %r13, 40(%rdi)",
    "mov %r14, 48(%rdi)",
    "mov %r15, 56(%rdi)",
    "mov 136(%rsp), %rsi",
    "add $128, %rsi",
    "cmp 144(%rsp), %rsi",
    "jne 2b",
    // Scrub the W+K ring and every vector register.
    "vpxor %xmm0, %xmm0, %xmm0",
    "vmovdqa %ymm0, 0(%rsp)",
    "vmovdqa %ymm0, 32(%rsp)",
    "vmovdqa %ymm0, 64(%rsp)",
    "vmovdqa %ymm0, 96(%rsp)",
    "vzeroall",
    "mov 152(%rsp), %rsp",
    "pop %r15",
    "pop %r14",
    "pop %r13",
    "pop %r12",
    "pop %rbp",
    "pop %rbx",
    "ret",
    ".purgem offscript_sha512_sigma1",
    ".purgem offscript_sha512_sched",
    ".purgem offscript_sha512_r",
    ".purgem offscript_sha512_4r",
    ".purgem offscript_sha512_16r",
    ".popsection",
    k = sym K512,
    flip = sym SHA512_FLIP_MASK,
    options(att_syntax),
);

/// `vpshufb` mask byte-swapping each 64-bit lane of a `ymm` register.
static SHA512_FLIP_MASK: [u8; 32] = [
    7, 6, 5, 4, 3, 2, 1, 0, 15, 14, 13, 12, 11, 10, 9, 8, 7, 6, 5, 4, 3, 2, 1, 0, 15, 14, 13, 12, 11, 10,
    9, 8,
];

unsafe extern "C" {
    fn offscript_sha512_avx2_blocks(state: *mut u64, data: *const u8, blocks: usize);
}

/// Test hook: run one SHA-384/512 compression path (`F_AVX2`, `F_BMI2`, or `0`
/// for the portable rounds). Returns `false` when the CPU lacks it.
#[cfg(test)]
pub(crate) fn sha512_compress_path(path: u32, h: &mut [u64; 8], blocks: &[u8]) -> bool {
    if path & !features() != 0 {
        return false;
    }
    match path {
        F_AVX2 => {
            if blocks.len() >= 128 {
                unsafe { offscript_sha512_avx2_blocks(h.as_mut_ptr(), blocks.as_ptr(), blocks.len() / 128) }
            }
        }
        F_BMI2 => unsafe { sha512_blocks_bmi2(h, blocks) },
        _ => sha512_blocks(h, blocks),
    }
    true
}

/// The same rounds compiled with `RORX` (non-destructive rotates) and `ANDN`:
/// integer-only instructions, so usable on the soft-float target.
#[target_feature(enable = "bmi1,bmi2")]
unsafe fn sha512_blocks_bmi2(h: &mut [u64; 8], blocks: &[u8]) {
    sha512_blocks(h, blocks)
}

#[inline(always)]
fn sha512_blocks(h: &mut [u64; 8], blocks: &[u8]) {
    // Fully unrolled 16-round groups with register renaming and a rolling
    // 16-word schedule: no per-round state shuffles, no 80-word array.
    macro_rules! round {
        ($w:ident, $k:expr, $i:expr, $sched:expr,
         $a:ident, $b:ident, $c:ident, $d:ident, $e:ident, $f:ident, $g:ident, $h:ident) => {{
            if $sched {
                let x = $w[($i + 1) & 15];
                let y = $w[($i + 14) & 15];
                let s0 = x.rotate_right(1) ^ x.rotate_right(8) ^ (x >> 7);
                let s1 = y.rotate_right(19) ^ y.rotate_right(61) ^ (y >> 6);
                $w[$i] = $w[$i]
                    .wrapping_add(s0)
                    .wrapping_add($w[($i + 9) & 15])
                    .wrapping_add(s1);
            }
            let t1 = $h
                .wrapping_add($e.rotate_right(14) ^ $e.rotate_right(18) ^ $e.rotate_right(41))
                .wrapping_add(($e & $f) ^ (!$e & $g))
                .wrapping_add($k[$i])
                .wrapping_add($w[$i]);
            let t2 = ($a.rotate_right(28) ^ $a.rotate_right(34) ^ $a.rotate_right(39))
                .wrapping_add(($a & $b) ^ ($a & $c) ^ ($b & $c));
            $d = $d.wrapping_add(t1);
            $h = t1.wrapping_add(t2);
        }};
    }
    macro_rules! group {
        ($w:ident, $k:expr, $sched:expr, $a:ident, $b:ident, $c:ident, $d:ident,
         $e:ident, $f:ident, $g:ident, $h:ident) => {{
            round!($w, $k, 0, $sched, $a, $b, $c, $d, $e, $f, $g, $h);
            round!($w, $k, 1, $sched, $h, $a, $b, $c, $d, $e, $f, $g);
            round!($w, $k, 2, $sched, $g, $h, $a, $b, $c, $d, $e, $f);
            round!($w, $k, 3, $sched, $f, $g, $h, $a, $b, $c, $d, $e);
            round!($w, $k, 4, $sched, $e, $f, $g, $h, $a, $b, $c, $d);
            round!($w, $k, 5, $sched, $d, $e, $f, $g, $h, $a, $b, $c);
            round!($w, $k, 6, $sched, $c, $d, $e, $f, $g, $h, $a, $b);
            round!($w, $k, 7, $sched, $b, $c, $d, $e, $f, $g, $h, $a);
            round!($w, $k, 8, $sched, $a, $b, $c, $d, $e, $f, $g, $h);
            round!($w, $k, 9, $sched, $h, $a, $b, $c, $d, $e, $f, $g);
            round!($w, $k, 10, $sched, $g, $h, $a, $b, $c, $d, $e, $f);
            round!($w, $k, 11, $sched, $f, $g, $h, $a, $b, $c, $d, $e);
            round!($w, $k, 12, $sched, $e, $f, $g, $h, $a, $b, $c, $d);
            round!($w, $k, 13, $sched, $d, $e, $f, $g, $h, $a, $b, $c);
            round!($w, $k, 14, $sched, $c, $d, $e, $f, $g, $h, $a, $b);
            round!($w, $k, 15, $sched, $b, $c, $d, $e, $f, $g, $h, $a);
        }};
    }
    let mut w = [0u64; 16];
    for block in blocks.chunks_exact(128) {
        for (i, wi) in w.iter_mut().enumerate() {
            *wi = u64::from_be_bytes(block[i * 8..i * 8 + 8].try_into().unwrap());
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = *h;
        group!(w, K512[0..16], false, a, b, c, d, e, f, g, hh);
        for r in 1..5 {
            let k = &K512[r * 16..r * 16 + 16];
            group!(w, k, true, a, b, c, d, e, f, g, hh);
        }
        for (hv, v) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *hv = hv.wrapping_add(v);
        }
    }
    zeroize(&mut w);
}

/// Digest length for Web Crypto hash ids (`1` = SHA-1 .. `4` = SHA-512).
#[inline]
pub fn digest_len(alg: u8) -> usize {
    match alg {
        1 => 20,
        2 => 32,
        3 => 48,
        4 => 64,
        _ => 0,
    }
}

#[inline]
fn block_len(alg: u8) -> usize {
    if alg >= 3 { 128 } else { 64 }
}

/// Streaming FIPS 180-4 hasher for Web Crypto hash ids `1..=4`.
#[derive(Clone)]
pub struct Hasher {
    alg: u8,
    buf_len: usize,
    total: u64,
    h32: [u32; 8],
    h64: [u64; 8],
    buf: [u8; 128],
}

impl Drop for Hasher {
    fn drop(&mut self) {
        zeroize(&mut self.buf);
        zeroize(&mut self.h32);
        zeroize(&mut self.h64);
    }
}

impl Hasher {
    pub fn new(alg: u8) -> Option<Self> {
        let mut h32 = [0u32; 8];
        let mut h64 = [0u64; 8];
        match alg {
            1 => h32[..5].copy_from_slice(&H1),
            2 => h32 = H256,
            3 => h64 = H384,
            4 => h64 = H512,
            _ => return None,
        }
        Some(Self {
            alg,
            buf_len: 0,
            total: 0,
            h32,
            h64,
            buf: [0; 128],
        })
    }

    fn compress(&mut self, blocks: &[u8]) {
        match self.alg {
            1 => sha1_compress(&mut self.h32, blocks),
            2 => sha256_compress(&mut self.h32, blocks),
            _ => sha512_compress(&mut self.h64, blocks),
        }
    }

    fn absorb(&mut self, mut data: &[u8]) {
        let bl = block_len(self.alg);
        if self.buf_len > 0 {
            let take = (bl - self.buf_len).min(data.len());
            self.buf[self.buf_len..self.buf_len + take].copy_from_slice(&data[..take]);
            self.buf_len += take;
            data = &data[take..];
            if self.buf_len < bl {
                return;
            }
            let block = self.buf;
            self.compress(&block[..bl]);
            self.buf_len = 0;
        }
        let full = data.len() / bl * bl;
        if full > 0 {
            self.compress(&data[..full]);
        }
        let rest = &data[full..];
        self.buf[..rest.len()].copy_from_slice(rest);
        self.buf_len = rest.len();
    }

    pub fn update(&mut self, data: &[u8]) {
        self.total = self.total.wrapping_add(data.len() as u64);
        self.absorb(data);
    }

    /// Write the digest into `out` and return its length.
    pub fn finalize(mut self, out: &mut [u8; 64]) -> usize {
        let bl = block_len(self.alg);
        let len_field = if bl == 128 { 16 } else { 8 };
        let mut pad = [0u8; 256];
        pad[0] = 0x80;
        let pad_len = if self.buf_len + 1 + len_field <= bl {
            bl - self.buf_len
        } else {
            2 * bl - self.buf_len
        };
        pad[pad_len - 8..pad_len].copy_from_slice(&self.total.wrapping_mul(8).to_be_bytes());
        // Inputs are bounded far below 2^61 bytes, so the upper 64 bits of
        // SHA-384/512's 128-bit length field stay zero.
        self.absorb(&pad[..pad_len]);
        let n = digest_len(self.alg);
        match self.alg {
            1 | 2 => {
                for (i, w) in self.h32[..n / 4].iter().enumerate() {
                    out[i * 4..i * 4 + 4].copy_from_slice(&w.to_be_bytes());
                }
            }
            _ => {
                for (i, w) in self.h64[..n / 8].iter().enumerate() {
                    out[i * 8..i * 8 + 8].copy_from_slice(&w.to_be_bytes());
                }
            }
        }
        n
    }
}

/// One-shot digest (`crypto.subtle.digest`).
pub fn digest(alg: u8, data: &[u8], out: &mut [u8; 64]) -> Option<usize> {
    let mut h = Hasher::new(alg)?;
    h.update(data);
    Some(h.finalize(out))
}

/// Keyed HMAC (RFC 2104) with precomputed inner/outer pad states.
#[derive(Clone)]
pub struct Hmac {
    inner: Hasher,
    outer: Hasher,
}

impl Hmac {
    pub fn new(alg: u8, key: &[u8]) -> Option<Self> {
        let bl = block_len(alg);
        let mut inner = Hasher::new(alg)?;
        let mut outer = Hasher::new(alg)?;
        let mut k = [0u8; 128];
        if key.len() > bl {
            let mut d = [0u8; 64];
            let n = digest(alg, key, &mut d)?;
            k[..n].copy_from_slice(&d[..n]);
            zeroize(&mut d);
        } else {
            k[..key.len()].copy_from_slice(key);
        }
        let mut pad = [0u8; 128];
        for (p, b) in pad[..bl].iter_mut().zip(&k[..bl]) {
            *p = b ^ 0x36;
        }
        inner.update(&pad[..bl]);
        for (p, b) in pad[..bl].iter_mut().zip(&k[..bl]) {
            *p = b ^ 0x5c;
        }
        outer.update(&pad[..bl]);
        zeroize(&mut k);
        zeroize(&mut pad);
        Some(Self { inner, outer })
    }

    #[inline]
    pub fn update(&mut self, data: &[u8]) {
        self.inner.update(data);
    }

    pub fn finalize(self, out: &mut [u8; 64]) -> usize {
        let Self { inner, mut outer } = self;
        let mut ih = [0u8; 64];
        let n = inner.finalize(&mut ih);
        outer.update(&ih[..n]);
        zeroize(&mut ih);
        outer.finalize(out)
    }
}

pub fn hmac_sign(alg: u8, key: &[u8], data: &[u8], out: &mut [u8; 64]) -> Option<usize> {
    let mut mac = Hmac::new(alg, key)?;
    mac.update(data);
    Some(mac.finalize(out))
}

/// `hmac::Mac::verify_slice` semantics: exact length match + constant-time compare.
pub fn hmac_verify(alg: u8, key: &[u8], data: &[u8], sig: &[u8]) -> Option<bool> {
    let mut expected = [0u8; 64];
    let n = hmac_sign(alg, key, data, &mut expected)?;
    let ok = ct_eq(&expected[..n], sig);
    zeroize(&mut expected);
    Some(ok)
}

/// HKDF (RFC 5869) extract + expand into `out`.
pub fn hkdf(alg: u8, ikm: &[u8], salt: &[u8], info: &[u8], out: &mut [u8]) -> Result<(), i32> {
    let hl = digest_len(alg);
    if hl == 0 {
        return Err(28);
    }
    if out.len() > 255 * hl {
        return Err(3);
    }
    let mut prk = [0u8; 64];
    hmac_sign(alg, salt, ikm, &mut prk).ok_or(28)?;
    let keyed = Hmac::new(alg, &prk[..hl]).ok_or(28)?;
    zeroize(&mut prk);
    let mut t = [0u8; 64];
    let mut t_len = 0usize;
    for (i, chunk) in out.chunks_mut(hl).enumerate() {
        let mut mac = keyed.clone();
        mac.update(&t[..t_len]);
        mac.update(info);
        mac.update(&[(i + 1) as u8]);
        t_len = mac.finalize(&mut t);
        chunk.copy_from_slice(&t[..chunk.len()]);
    }
    zeroize(&mut t);
    Ok(())
}

/// PBKDF2-HMAC (RFC 8018) into `out` (`iterations > 0`).
pub fn pbkdf2(
    alg: u8,
    password: &[u8],
    salt: &[u8],
    iterations: u32,
    out: &mut [u8],
) -> Result<(), i32> {
    let hl = digest_len(alg);
    if hl == 0 {
        return Err(28);
    }
    if iterations == 0 {
        return Err(3);
    }
    let keyed = Hmac::new(alg, password).ok_or(28)?;
    let mut u = [0u8; 64];
    let mut t = [0u8; 64];
    if alg <= 2 {
        pbkdf2_fast32(&keyed, hl, salt, iterations, out);
        return Ok(());
    }
    for (i, chunk) in out.chunks_mut(hl).enumerate() {
        let mut mac = keyed.clone();
        mac.update(salt);
        mac.update(&((i + 1) as u32).to_be_bytes());
        mac.finalize(&mut u);
        t[..hl].copy_from_slice(&u[..hl]);
        for _ in 1..iterations {
            let mut mac = keyed.clone();
            mac.update(&u[..hl]);
            mac.finalize(&mut u);
            for (tv, uv) in t[..hl].iter_mut().zip(&u[..hl]) {
                *tv ^= uv;
            }
        }
        chunk.copy_from_slice(&t[..chunk.len()]);
    }
    zeroize(&mut u);
    zeroize(&mut t);
    Ok(())
}

/// PBKDF2 inner loop for SHA-1 / SHA-256: each iteration is exactly two
/// single-block compressions (inner, outer) from the cached pad states over a
/// prebuilt padded block `U || 0x80 || 0.. || bitlen(64 + hl)`, instead of
/// cloning and finalizing two streaming [`Hasher`]s.
fn pbkdf2_fast32(keyed: &Hmac, hl: usize, salt: &[u8], iterations: u32, out: &mut [u8]) {
    let words = hl / 4;
    let compress = if keyed.inner.alg == 1 { sha1_compress } else { sha256_compress };
    let (ih, oh) = (keyed.inner.h32, keyed.outer.h32);
    let mut block = [0u8; 64];
    block[hl] = 0x80;
    block[56..].copy_from_slice(&(((64 + hl) * 8) as u64).to_be_bytes());
    let mut t = [0u8; 64];
    let mut st = [0u32; 8];
    for (i, chunk) in out.chunks_mut(hl).enumerate() {
        let mut mac = keyed.clone();
        mac.update(salt);
        mac.update(&((i + 1) as u32).to_be_bytes());
        mac.finalize(&mut t);
        block[..hl].copy_from_slice(&t[..hl]);
        for _ in 1..iterations {
            st = ih;
            compress(&mut st, &block);
            for w in 0..words {
                block[w * 4..w * 4 + 4].copy_from_slice(&st[w].to_be_bytes());
            }
            st = oh;
            compress(&mut st, &block);
            for w in 0..words {
                block[w * 4..w * 4 + 4].copy_from_slice(&st[w].to_be_bytes());
                let o = &mut t[w * 4..w * 4 + 4];
                let x = u32::from_ne_bytes((&*o).try_into().unwrap()) ^ st[w].to_be();
                o.copy_from_slice(&x.to_ne_bytes());
            }
        }
        chunk.copy_from_slice(&t[..chunk.len()]);
    }
    zeroize(&mut block);
    zeroize(&mut t);
    zeroize(&mut st);
}

// ---------------------------------------------------------------------------
// AES-NI block cipher (FIPS 197) with constant-time key schedule
// ---------------------------------------------------------------------------

/// `SubWord` through `AESENCLAST` with a zero round key: with the word
/// broadcast to all four columns `ShiftRows` is the identity, so lane 0 holds
/// `SubBytes(w)` — no table lookups, no secret-dependent memory access.
#[inline]
fn sub_word(w: u32) -> u32 {
    let r: u32;
    unsafe {
        asm!(
            "movd xmm0, {w:e}",
            "pshufd xmm0, xmm0, 0",
            "pxor xmm1, xmm1",
            "aesenclast xmm0, xmm1",
            "movd {r:e}, xmm0",
            w = in(reg) w,
            r = lateout(reg) r,
            out("xmm0") _,
            out("xmm1") _,
            options(pure, nomem, nostack, preserves_flags),
        );
    }
    r
}

macro_rules! aes_blocks_kernel {
    ($name:ident, $round:literal, $last:literal) => {
        /// ECB-transform `n > 0` contiguous 16-byte blocks in place
        /// (4-way interleaved, then single blocks). `last = rounds * 16`.
        #[inline(never)]
        unsafe fn $name(rk: *const u8, last: usize, buf: *mut u8, n: usize) {
            unsafe {
                asm!(
                    "cmp {n}, 4",
                    "jb 5f",
                    "2:",
                    "movdqu xmm8, [{rk}]",
                    "movdqu xmm0, [{buf}]",
                    "movdqu xmm1, [{buf} + 16]",
                    "movdqu xmm2, [{buf} + 32]",
                    "movdqu xmm3, [{buf} + 48]",
                    "pxor xmm0, xmm8",
                    "pxor xmm1, xmm8",
                    "pxor xmm2, xmm8",
                    "pxor xmm3, xmm8",
                    "mov {i}, 16",
                    "3:",
                    "movdqu xmm8, [{rk} + {i}]",
                    concat!($round, " xmm0, xmm8"),
                    concat!($round, " xmm1, xmm8"),
                    concat!($round, " xmm2, xmm8"),
                    concat!($round, " xmm3, xmm8"),
                    "add {i}, 16",
                    "cmp {i}, {last}",
                    "jb 3b",
                    "movdqu xmm8, [{rk} + {last}]",
                    concat!($last, " xmm0, xmm8"),
                    concat!($last, " xmm1, xmm8"),
                    concat!($last, " xmm2, xmm8"),
                    concat!($last, " xmm3, xmm8"),
                    "movdqu [{buf}], xmm0",
                    "movdqu [{buf} + 16], xmm1",
                    "movdqu [{buf} + 32], xmm2",
                    "movdqu [{buf} + 48], xmm3",
                    "add {buf}, 64",
                    "sub {n}, 4",
                    "cmp {n}, 4",
                    "jae 2b",
                    "5:",
                    "test {n}, {n}",
                    "jz 7f",
                    "6:",
                    "movdqu xmm8, [{rk}]",
                    "movdqu xmm0, [{buf}]",
                    "pxor xmm0, xmm8",
                    "mov {i}, 16",
                    "4:",
                    "movdqu xmm8, [{rk} + {i}]",
                    concat!($round, " xmm0, xmm8"),
                    "add {i}, 16",
                    "cmp {i}, {last}",
                    "jb 4b",
                    "movdqu xmm8, [{rk} + {last}]",
                    concat!($last, " xmm0, xmm8"),
                    "movdqu [{buf}], xmm0",
                    "add {buf}, 16",
                    "dec {n}",
                    "jnz 6b",
                    "7:",
                    rk = in(reg) rk,
                    last = in(reg) last,
                    buf = inout(reg) buf => _,
                    n = inout(reg) n => _,
                    i = out(reg) _,
                    out("xmm0") _,
                    out("xmm1") _,
                    out("xmm2") _,
                    out("xmm3") _,
                    out("xmm8") _,
                    options(nostack),
                );
            }
        }
    };
}

aes_blocks_kernel!(aes_enc_blocks, "aesenc", "aesenclast");
aes_blocks_kernel!(aes_dec_blocks, "aesdec", "aesdeclast");

/// Expanded AES-128/192/256 schedule; zeroized on drop.
pub struct Aes {
    rk: [u8; 240],
    rounds: usize,
    decrypt: bool,
}

impl Drop for Aes {
    fn drop(&mut self) {
        zeroize(&mut self.rk);
    }
}

impl Aes {
    /// Expand an encryption schedule (`None` for bad key sizes or no AES-NI).
    pub fn new(key: &[u8]) -> Option<Self> {
        if features() & F_AES == 0 || !matches!(key.len(), 16 | 24 | 32) {
            return None;
        }
        let nk = key.len() / 4;
        let rounds = nk + 6;
        let total = 4 * (rounds + 1);
        let mut w = [0u32; 60];
        for i in 0..nk {
            w[i] = u32::from_le_bytes(key[i * 4..i * 4 + 4].try_into().unwrap());
        }
        let mut rcon = 1u32;
        for i in nk..total {
            let mut t = w[i - 1];
            if i % nk == 0 {
                t = sub_word(t.rotate_right(8)) ^ rcon;
                rcon = (rcon << 1) ^ if rcon & 0x80 != 0 { 0x11b } else { 0 };
            } else if nk > 6 && i % nk == 4 {
                t = sub_word(t);
            }
            w[i] = w[i - nk] ^ t;
        }
        let mut rk = [0u8; 240];
        for i in 0..total {
            rk[i * 4..i * 4 + 4].copy_from_slice(&w[i].to_le_bytes());
        }
        zeroize(&mut w);
        Some(Self {
            rk,
            rounds,
            decrypt: false,
        })
    }

    /// Equivalent-inverse-cipher schedule for `AESDEC` (`AESIMC` on the
    /// middle round keys, reversed).
    pub fn decryptor(&self) -> Self {
        let nr = self.rounds;
        let mut dk = Self {
            rk: [0; 240],
            rounds: nr,
            decrypt: true,
        };
        dk.rk[..16].copy_from_slice(&self.rk[nr * 16..nr * 16 + 16]);
        dk.rk[nr * 16..nr * 16 + 16].copy_from_slice(&self.rk[..16]);
        for i in 1..nr {
            unsafe {
                asm!(
                    "movdqu xmm0, [{s}]",
                    "aesimc xmm0, xmm0",
                    "movdqu [{d}], xmm0",
                    s = in(reg) self.rk.as_ptr().add((nr - i) * 16),
                    d = in(reg) dk.rk.as_mut_ptr().add(i * 16),
                    out("xmm0") _,
                    options(nostack, preserves_flags),
                );
            }
        }
        dk
    }

    /// Encrypt (or, for a [`Aes::decryptor`], decrypt) whole blocks in place.
    #[inline]
    pub fn blocks(&self, buf: &mut [u8]) {
        debug_assert!(buf.len() % 16 == 0);
        let n = buf.len() / 16;
        if n == 0 {
            return;
        }
        unsafe {
            if self.decrypt {
                aes_dec_blocks(self.rk.as_ptr(), self.rounds * 16, buf.as_mut_ptr(), n);
            } else {
                aes_enc_blocks(self.rk.as_ptr(), self.rounds * 16, buf.as_mut_ptr(), n);
            }
        }
    }
}

/// Counter-mode keystream XOR. `mask` selects the incrementing counter bits
/// (`u32::MAX` for GCM's `inc32`, `2^m - 1` for AES-CTR `length = m`).
fn ctr_xor(aes: &Aes, mut counter: u128, mask: u128, input: &[u8], out: &mut [u8]) {
    const CHUNK: usize = 512;
    let mut ks = [0u8; CHUNK];
    let mut off = 0;
    while off < input.len() {
        let n = (input.len() - off).min(CHUNK);
        let nb = n.div_ceil(16);
        for b in 0..nb {
            ks[b * 16..b * 16 + 16].copy_from_slice(&counter.to_be_bytes());
            counter = (counter & !mask) | (counter.wrapping_add(1) & mask);
        }
        aes.blocks(&mut ks[..nb * 16]);
        xor_into(&mut out[off..off + n], &input[off..off + n], &ks[..n]);
        off += n;
    }
    zeroize(&mut ks);
}

// ---------------------------------------------------------------------------
// GHASH (PCLMULQDQ, Intel CLMUL white paper Fig. 5 on byte-reflected operands)
// ---------------------------------------------------------------------------

static BSWAP_MASK: [u8; 16] = [15, 14, 13, 12, 11, 10, 9, 8, 7, 6, 5, 4, 3, 2, 1, 0];

/// `y = (y ^ X_i) * H` over `n > 0` blocks (all operands in GCM byte order).
#[inline(never)]
unsafe fn ghash_blocks(h: *const u8, y: *mut u8, data: *const u8, n: usize) {
    unsafe {
        asm!(
            "movdqu xmm15, [{mask}]",
            "movdqu xmm1, [{h}]",
            "pshufb xmm1, xmm15",
            "movdqu xmm0, [{y}]",
            "pshufb xmm0, xmm15",
            "2:",
            "movdqu xmm2, [{data}]",
            "pshufb xmm2, xmm15",
            "pxor xmm0, xmm2",
            "movdqa xmm3, xmm0",
            "pclmulqdq xmm3, xmm1, 0x00",
            "movdqa xmm4, xmm0",
            "pclmulqdq xmm4, xmm1, 0x10",
            "movdqa xmm5, xmm0",
            "pclmulqdq xmm5, xmm1, 0x01",
            "movdqa xmm6, xmm0",
            "pclmulqdq xmm6, xmm1, 0x11",
            "pxor xmm4, xmm5",
            "movdqa xmm5, xmm4",
            "pslldq xmm5, 8",
            "psrldq xmm4, 8",
            "pxor xmm3, xmm5",
            "pxor xmm6, xmm4",
            "movdqa xmm7, xmm3",
            "psrld xmm7, 31",
            "movdqa xmm8, xmm6",
            "psrld xmm8, 31",
            "pslld xmm3, 1",
            "pslld xmm6, 1",
            "movdqa xmm9, xmm7",
            "psrldq xmm9, 12",
            "pslldq xmm8, 4",
            "pslldq xmm7, 4",
            "por xmm3, xmm7",
            "por xmm6, xmm8",
            "por xmm6, xmm9",
            "movdqa xmm7, xmm3",
            "pslld xmm7, 31",
            "movdqa xmm8, xmm3",
            "pslld xmm8, 30",
            "movdqa xmm9, xmm3",
            "pslld xmm9, 25",
            "pxor xmm7, xmm8",
            "pxor xmm7, xmm9",
            "movdqa xmm8, xmm7",
            "psrldq xmm8, 4",
            "pslldq xmm7, 12",
            "pxor xmm3, xmm7",
            "movdqa xmm2, xmm3",
            "psrld xmm2, 1",
            "movdqa xmm4, xmm3",
            "psrld xmm4, 2",
            "movdqa xmm5, xmm3",
            "psrld xmm5, 7",
            "pxor xmm2, xmm4",
            "pxor xmm2, xmm5",
            "pxor xmm2, xmm8",
            "pxor xmm3, xmm2",
            "pxor xmm6, xmm3",
            "movdqa xmm0, xmm6",
            "add {data}, 16",
            "dec {n}",
            "jnz 2b",
            "pshufb xmm0, xmm15",
            "movdqu [{y}], xmm0",
            mask = in(reg) BSWAP_MASK.as_ptr(),
            h = in(reg) h,
            y = in(reg) y,
            data = inout(reg) data => _,
            n = inout(reg) n => _,
            out("xmm0") _, out("xmm1") _, out("xmm2") _, out("xmm3") _,
            out("xmm4") _, out("xmm5") _, out("xmm6") _, out("xmm7") _,
            out("xmm8") _, out("xmm9") _, out("xmm15") _,
            options(nostack),
        );
    }
}

/// GHASH `data` zero-padded to a block multiple.
fn ghash(h: &[u8; 16], y: &mut [u8; 16], data: &[u8]) {
    let full = data.len() / 16;
    if full > 0 {
        unsafe { ghash_blocks(h.as_ptr(), y.as_mut_ptr(), data.as_ptr(), full) };
    }
    let rest = &data[full * 16..];
    if !rest.is_empty() {
        let mut block = [0u8; 16];
        block[..rest.len()].copy_from_slice(rest);
        unsafe { ghash_blocks(h.as_ptr(), y.as_mut_ptr(), block.as_ptr(), 1) };
        zeroize(&mut block);
    }
}

fn ghash_lengths(h: &[u8; 16], y: &mut [u8; 16], a_bytes: usize, c_bytes: usize) {
    let mut block = [0u8; 16];
    block[..8].copy_from_slice(&((a_bytes as u64) * 8).to_be_bytes());
    block[8..].copy_from_slice(&((c_bytes as u64) * 8).to_be_bytes());
    unsafe { ghash_blocks(h.as_ptr(), y.as_mut_ptr(), block.as_ptr(), 1) };
}

// ---------------------------------------------------------------------------
// Web Crypto AES modes (`crates/crypto-host/web_crypto_{gcm,cipher}.rs` parity)
// ---------------------------------------------------------------------------

/// Matches the reference CLI's bounded nonce dispatch (`MAX_IV_BYTES`).
pub const GCM_MAX_IV_BYTES: usize = 32;

/// AES-GCM (SP 800-38D): any `1..=32`-byte IV (96-bit fast `J0`, GHASH `J0`
/// otherwise), arbitrary AAD, `32..=128`-bit tags verified in constant time
/// before any plaintext is produced. Returns the output length.
pub fn aes_gcm(
    key: &[u8],
    decrypt: bool,
    data: &[u8],
    iv: &[u8],
    aad: &[u8],
    tag_bits: u32,
    out: &mut [u8],
) -> Result<usize, i32> {
    if iv.is_empty()
        || iv.len() > GCM_MAX_IV_BYTES
        || !matches!(tag_bits, 32 | 64 | 96 | 104 | 112 | 120 | 128)
    {
        return Err(3);
    }
    let tag_len = tag_bits as usize / 8;
    let length = if decrypt {
        data.len().checked_sub(tag_len).ok_or(3)?
    } else {
        data.len()
    };
    let result_len = if decrypt {
        length
    } else {
        length.checked_add(tag_len).ok_or(3)?
    };
    if out.len() < result_len {
        return Err(3);
    }
    let aes = Aes::new(key).ok_or(30)?;
    let mut h = [0u8; 16];
    aes.blocks(&mut h);
    let mut j0 = [0u8; 16];
    if iv.len() == 12 {
        j0[..12].copy_from_slice(iv);
        j0[15] = 1;
    } else {
        ghash(&h, &mut j0, iv);
        ghash_lengths(&h, &mut j0, 0, iv.len());
    }
    let counter0 = u128::from_be_bytes(j0);
    let counter1 = (counter0 & !0xffff_ffff) | (counter0.wrapping_add(1) & 0xffff_ffff);
    let mut s = [0u8; 16];
    ghash(&h, &mut s, aad);
    let mut tag = j0;
    aes.blocks(&mut tag);
    if decrypt {
        let ciphertext = &data[..length];
        ghash(&h, &mut s, ciphertext);
        ghash_lengths(&h, &mut s, aad.len(), length);
        for (t, v) in tag.iter_mut().zip(s) {
            *t ^= v;
        }
        let ok = ct_eq(&tag[..tag_len], &data[length..]);
        zeroize(&mut tag);
        zeroize(&mut h);
        if !ok {
            return Err(3);
        }
        ctr_xor(&aes, counter1, 0xffff_ffff, ciphertext, &mut out[..length]);
    } else {
        ctr_xor(&aes, counter1, 0xffff_ffff, data, &mut out[..length]);
        ghash(&h, &mut s, &out[..length]);
        ghash_lengths(&h, &mut s, aad.len(), length);
        for (t, v) in tag.iter_mut().zip(s) {
            *t ^= v;
        }
        out[length..result_len].copy_from_slice(&tag[..tag_len]);
        zeroize(&mut tag);
        zeroize(&mut h);
    }
    Ok(result_len)
}

/// AES-CBC with PKCS#7 padding.
pub fn aes_cbc(
    key: &[u8],
    decrypt: bool,
    data: &[u8],
    iv: &[u8],
    out: &mut [u8],
) -> Result<usize, i32> {
    if iv.len() != 16 || (decrypt && (data.is_empty() || data.len() % 16 != 0)) {
        return Err(3);
    }
    let aes = Aes::new(key).ok_or(30)?;
    if decrypt {
        if out.len() < data.len() {
            return Err(3);
        }
        let out = &mut out[..data.len()];
        out.copy_from_slice(data);
        aes.decryptor().blocks(out);
        // P_i = D(C_i) ^ C_{i-1}, with C_{-1} = IV.
        for (b, p) in out[..16].iter_mut().zip(iv) {
            *b ^= p;
        }
        for (block, prev) in out[16..].chunks_exact_mut(16).zip(data.chunks_exact(16)) {
            for (b, p) in block.iter_mut().zip(prev) {
                *b ^= p;
            }
        }
        let pad = out[data.len() - 1] as usize;
        if pad == 0 || pad > 16 || out[data.len() - pad..].iter().any(|&b| b as usize != pad) {
            return Err(3);
        }
        Ok(data.len() - pad)
    } else {
        let padded = (data.len() / 16 + 1) * 16;
        if out.len() < padded {
            return Err(3);
        }
        let pad = (padded - data.len()) as u8;
        let mut prev: [u8; 16] = iv.try_into().map_err(|_| 3)?;
        for (i, chunk) in out[..padded].chunks_exact_mut(16).enumerate() {
            let start = i * 16;
            for (j, b) in chunk.iter_mut().enumerate() {
                let p = data.get(start + j).copied().unwrap_or(pad);
                *b = p ^ prev[j];
            }
            aes.blocks(chunk);
            prev.copy_from_slice(chunk);
        }
        Ok(padded)
    }
}

/// AES-CTR with a `bits`-wide big-endian counter in the low bits of `iv`.
pub fn aes_ctr(
    key: &[u8],
    data: &[u8],
    iv: &[u8],
    bits: u32,
    out: &mut [u8],
) -> Result<usize, i32> {
    if iv.len() != 16 || bits == 0 || bits > 128 || out.len() < data.len() {
        return Err(3);
    }
    let counter = u128::from_be_bytes(iv.try_into().map_err(|_| 3)?);
    let mask = if bits == 128 {
        u128::MAX
    } else {
        (1u128 << bits) - 1
    };
    if bits < 128 && data.len().div_ceil(16) as u128 > (1u128 << bits) {
        return Err(3);
    }
    let aes = Aes::new(key).ok_or(30)?;
    ctr_xor(&aes, counter, mask, data, &mut out[..data.len()]);
    Ok(data.len())
}

const KW_IV: u64 = 0xa6a6_a6a6_a6a6_a6a6;

/// AES Key Wrap (RFC 3394).
pub fn aes_kw(key: &[u8], decrypt: bool, data: &[u8], out: &mut [u8]) -> Result<usize, i32> {
    if data.len() % 8 != 0 || data.len() < if decrypt { 24 } else { 16 } {
        return Err(3);
    }
    let aes = Aes::new(key).ok_or(30)?;
    let mut block = [0u8; 16];
    if decrypt {
        let n = data.len() / 8 - 1;
        if out.len() < n * 8 {
            return Err(3);
        }
        let dec = aes.decryptor();
        let mut a = u64::from_be_bytes(data[..8].try_into().unwrap());
        let r = &mut out[..n * 8];
        r.copy_from_slice(&data[8..]);
        for j in (0..6).rev() {
            for i in (1..=n).rev() {
                let t = (n * j + i) as u64;
                block[..8].copy_from_slice(&(a ^ t).to_be_bytes());
                block[8..].copy_from_slice(&r[(i - 1) * 8..i * 8]);
                dec.blocks(&mut block);
                a = u64::from_be_bytes(block[..8].try_into().unwrap());
                r[(i - 1) * 8..i * 8].copy_from_slice(&block[8..]);
            }
        }
        zeroize(&mut block);
        if !ct_eq(&a.to_be_bytes(), &KW_IV.to_be_bytes()) {
            return Err(3);
        }
        Ok(n * 8)
    } else {
        let n = data.len() / 8;
        if out.len() < (n + 1) * 8 {
            return Err(3);
        }
        let mut a = KW_IV;
        let (head, r) = out[..(n + 1) * 8].split_at_mut(8);
        r.copy_from_slice(data);
        for j in 0..6 {
            for i in 1..=n {
                block[..8].copy_from_slice(&a.to_be_bytes());
                block[8..].copy_from_slice(&r[(i - 1) * 8..i * 8]);
                aes.blocks(&mut block);
                a = u64::from_be_bytes(block[..8].try_into().unwrap()) ^ (n * j + i) as u64;
                r[(i - 1) * 8..i * 8].copy_from_slice(&block[8..]);
            }
        }
        head.copy_from_slice(&a.to_be_bytes());
        zeroize(&mut block);
        Ok((n + 1) * 8)
    }
}

// ---------------------------------------------------------------------------
// CRC-32 (IEEE 802.3, gzip) — PCLMULQDQ folding + byte table tail
// ---------------------------------------------------------------------------
//
// Note: SSE4.2 `crc32` computes CRC-32C (Castagnoli), which gzip cannot use;
// IEEE CRC-32 is folded with carry-less multiplies instead (Intel "Fast CRC
// Computation for Generic Polynomials Using PCLMULQDQ", constants as in
// crc32fast/zlib/Linux).

const fn crc_table() -> [u32; 256] {
    let mut table = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 {
                0xedb8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
            k += 1;
        }
        table[i] = c;
        i += 1;
    }
    table
}

static CRC_TABLE: [u32; 256] = crc_table();
static CRC_K1K2: [u64; 2] = [0x1_5444_2bd4, 0x1_c6e4_1596];
static CRC_K3K4: [u64; 2] = [0x1_7519_97d0, 0x0_ccaa_009e];
static CRC_K5: [u64; 2] = [0x1_63cd_6124, 0];
static CRC_PU: [u64; 2] = [0x1_db71_0641, 0x1_f701_1641];
static CRC_MASK32: [u64; 2] = [0xffff_ffff, 0];

/// Fold `len >= 64` (multiple of 16) bytes into the raw CRC register.
#[inline(never)]
unsafe fn crc32_fold(reg: u32, data: *const u8, len: usize) -> u32 {
    let out: u32;
    unsafe {
        asm!(
            "movdqu xmm3, [{p}]",
            "movdqu xmm2, [{p} + 16]",
            "movdqu xmm1, [{p} + 32]",
            "movdqu xmm0, [{p} + 48]",
            "add {p}, 64",
            "sub {len}, 64",
            "movd xmm4, {reg:e}",
            "pxor xmm3, xmm4",
            "movdqu xmm7, [{k1k2}]",
            "2:",
            "cmp {len}, 64",
            "jb 3f",
            "movdqa xmm4, xmm3",
            "pclmulqdq xmm4, xmm7, 0x00",
            "pclmulqdq xmm3, xmm7, 0x11",
            "pxor xmm3, xmm4",
            "movdqu xmm4, [{p}]",
            "pxor xmm3, xmm4",
            "movdqa xmm4, xmm2",
            "pclmulqdq xmm4, xmm7, 0x00",
            "pclmulqdq xmm2, xmm7, 0x11",
            "pxor xmm2, xmm4",
            "movdqu xmm4, [{p} + 16]",
            "pxor xmm2, xmm4",
            "movdqa xmm4, xmm1",
            "pclmulqdq xmm4, xmm7, 0x00",
            "pclmulqdq xmm1, xmm7, 0x11",
            "pxor xmm1, xmm4",
            "movdqu xmm4, [{p} + 32]",
            "pxor xmm1, xmm4",
            "movdqa xmm4, xmm0",
            "pclmulqdq xmm4, xmm7, 0x00",
            "pclmulqdq xmm0, xmm7, 0x11",
            "pxor xmm0, xmm4",
            "movdqu xmm4, [{p} + 48]",
            "pxor xmm0, xmm4",
            "add {p}, 64",
            "sub {len}, 64",
            "jmp 2b",
            "3:",
            "movdqu xmm7, [{k3k4}]",
            "movdqa xmm4, xmm3",
            "pclmulqdq xmm4, xmm7, 0x00",
            "pclmulqdq xmm3, xmm7, 0x11",
            "pxor xmm3, xmm4",
            "pxor xmm3, xmm2",
            "movdqa xmm4, xmm3",
            "pclmulqdq xmm4, xmm7, 0x00",
            "pclmulqdq xmm3, xmm7, 0x11",
            "pxor xmm3, xmm4",
            "pxor xmm3, xmm1",
            "movdqa xmm4, xmm3",
            "pclmulqdq xmm4, xmm7, 0x00",
            "pclmulqdq xmm3, xmm7, 0x11",
            "pxor xmm3, xmm4",
            "pxor xmm3, xmm0",
            "4:",
            "cmp {len}, 16",
            "jb 5f",
            "movdqa xmm4, xmm3",
            "pclmulqdq xmm4, xmm7, 0x00",
            "pclmulqdq xmm3, xmm7, 0x11",
            "pxor xmm3, xmm4",
            "movdqu xmm4, [{p}]",
            "pxor xmm3, xmm4",
            "add {p}, 16",
            "sub {len}, 16",
            "jmp 4b",
            "5:",
            "movdqa xmm4, xmm3",
            "pclmulqdq xmm4, xmm7, 0x10",
            "psrldq xmm3, 8",
            "pxor xmm3, xmm4",
            "movdqu xmm6, [{m32}]",
            "movdqu xmm5, [{k5}]",
            "movdqa xmm4, xmm3",
            "pand xmm4, xmm6",
            "pclmulqdq xmm4, xmm5, 0x00",
            "psrldq xmm3, 4",
            "pxor xmm3, xmm4",
            "movdqu xmm5, [{pu}]",
            "movdqa xmm4, xmm3",
            "pand xmm4, xmm6",
            "pclmulqdq xmm4, xmm5, 0x10",
            "pand xmm4, xmm6",
            "pclmulqdq xmm4, xmm5, 0x00",
            "pxor xmm3, xmm4",
            "pextrd {out:e}, xmm3, 1",
            p = inout(reg) data => _,
            len = inout(reg) len => _,
            reg = in(reg) reg,
            out = lateout(reg) out,
            k1k2 = in(reg) CRC_K1K2.as_ptr(),
            k3k4 = in(reg) CRC_K3K4.as_ptr(),
            k5 = in(reg) CRC_K5.as_ptr(),
            pu = in(reg) CRC_PU.as_ptr(),
            m32 = in(reg) CRC_MASK32.as_ptr(),
            out("xmm0") _, out("xmm1") _, out("xmm2") _, out("xmm3") _,
            out("xmm4") _, out("xmm5") _, out("xmm6") _, out("xmm7") _,
            options(nostack, readonly),
        );
    }
    out
}

/// zlib/crc32fast-compatible running CRC-32: `crc32(crc32(0, a), b) == crc32(0, a ++ b)`.
pub fn crc32(crc: u32, data: &[u8]) -> u32 {
    let mut reg = !crc;
    let mut rest = data;
    if data.len() >= 64 && features() & F_CLMUL != 0 {
        let bulk = data.len() & !15;
        reg = unsafe { crc32_fold(reg, data.as_ptr(), bulk) };
        rest = &data[bulk..];
    }
    for &b in rest {
        reg = CRC_TABLE[((reg ^ u32::from(b)) & 0xff) as usize] ^ (reg >> 8);
    }
    !reg
}
