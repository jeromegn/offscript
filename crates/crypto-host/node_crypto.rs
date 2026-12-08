//! Node.js `crypto` engine: hashes, MACs, KDFs, ciphers, keys and signatures.
//!
//! This module is the host-side, pure-Rust backend for the Node-compatible
//! `node:crypto` built-in. It never links OpenSSL or `ring`. Where a RustCrypto
//! crate already pinned by this package provides a primitive (SHA-1/SHA-2,
//! HMAC, HKDF, PBKDF2, AES, CBC/CTR modes, RSA, NIST curves, Ed25519/X25519)
//! it is used directly. The primitives Node exposes that have no pinned crate
//! are implemented here from their specifications, each small and
//! independently tested against the published vectors:
//!
//! * MD5 (RFC 1321) and BLAKE2b-512 (RFC 7693), streaming.
//! * HMAC (RFC 2104) over those two hashes.
//! * scrypt (RFC 7914): Salsa20/8, BlockMix and ROMix over library PBKDF2.
//! * GHASH (NIST SP 800-38D), constant time (BearSSL `ctmul64` technique), so
//!   AES-GCM can stream like OpenSSL: `update` returns output immediately and
//!   any IV length is accepted. Counter mode itself is the `ctr` crate.
//! * ChaCha20 and Poly1305 (RFC 8439) for `chacha20-poly1305`.
//!
//! Error values carry Node's `code` strings so the JavaScript glue can throw
//! the exact error Node would. All secret-bearing buffers owned here are
//! zeroized on drop, and every allocation sized by caller input is bounded.
#![allow(clippy::too_many_arguments)]

use aes::cipher::{
    BlockCipherDecrypt, BlockCipherEncrypt, BlockModeDecrypt, BlockModeEncrypt, KeyInit, KeyIvInit,
    StreamCipher,
};
use base64ct::{Base64, Base64UrlUnpadded, Encoding};
use core::hint::black_box;
use hmac::Mac;
use pkcs8::der::{
    Decode, Encode,
    asn1::{BitStringRef, OctetStringRef},
};
use pkcs8::{DecodePrivateKey, DecodePublicKey, EncodePrivateKey, EncodePublicKey};
use rsa::traits::{PrivateKeyParts, PublicKeyParts};
use sha2::Digest;
use std::fmt;
use zeroize::{Zeroize, Zeroizing};

// ---------------------------------------------------------------------------
// Errors and limits
// ---------------------------------------------------------------------------

/// Node.js error code strings used by this module.
pub mod codes {
    pub const INVALID_DIGEST: &str = "ERR_CRYPTO_INVALID_DIGEST";
    pub const HASH_FINALIZED: &str = "ERR_CRYPTO_HASH_FINALIZED";
    pub const INVALID_KEYLEN: &str = "ERR_CRYPTO_INVALID_KEYLEN";
    pub const INVALID_IV: &str = "ERR_CRYPTO_INVALID_IV";
    pub const INVALID_STATE: &str = "ERR_CRYPTO_INVALID_STATE";
    pub const INVALID_AUTH_TAG: &str = "ERR_CRYPTO_INVALID_AUTH_TAG";
    pub const UNKNOWN_CIPHER: &str = "ERR_CRYPTO_UNKNOWN_CIPHER";
    pub const CIPHER_ERROR: &str = "ERR_CRYPTO_CIPHER_ERROR";
    /// Node throws a plain `Error("Unsupported state or unable to
    /// authenticate data")` without a `code`; the glue should drop this code.
    pub const AUTH_FAILED: &str = "ERR_CRYPTO_AUTH_FAILED";
    pub const INVALID_SCRYPT_PARAMS: &str = "ERR_CRYPTO_INVALID_SCRYPT_PARAMS";
    pub const SCRYPT_INVALID_PARAMETER: &str = "ERR_CRYPTO_SCRYPT_INVALID_PARAMETER";
    pub const TIMING_SAFE_EQUAL_LENGTH: &str = "ERR_CRYPTO_TIMING_SAFE_EQUAL_LENGTH";
    pub const EVP_UNSUPPORTED: &str = "ERR_OSSL_EVP_UNSUPPORTED";
    pub const BAD_DECRYPT: &str = "ERR_OSSL_BAD_DECRYPT";
    pub const WRONG_FINAL_BLOCK_LENGTH: &str = "ERR_OSSL_WRONG_FINAL_BLOCK_LENGTH";
    pub const OSSL_UNSUPPORTED: &str = "ERR_OSSL_UNSUPPORTED";
    pub const DATA_TOO_LARGE_FOR_KEY_SIZE: &str = "ERR_OSSL_RSA_DATA_TOO_LARGE_FOR_KEY_SIZE";
    pub const OUT_OF_RANGE: &str = "ERR_OUT_OF_RANGE";
    pub const INVALID_ARG_VALUE: &str = "ERR_INVALID_ARG_VALUE";
    pub const INVALID_KEY_OBJECT_TYPE: &str = "ERR_CRYPTO_INVALID_KEY_OBJECT_TYPE";
    pub const INCOMPATIBLE_KEY: &str = "ERR_CRYPTO_INCOMPATIBLE_KEY";
    pub const INCOMPATIBLE_KEY_OPTIONS: &str = "ERR_CRYPTO_INCOMPATIBLE_KEY_OPTIONS";
    pub const INVALID_CURVE: &str = "ERR_CRYPTO_INVALID_CURVE";
    pub const INVALID_JWK: &str = "ERR_CRYPTO_INVALID_JWK";
    pub const JWK_UNSUPPORTED_KEY_TYPE: &str = "ERR_CRYPTO_JWK_UNSUPPORTED_KEY_TYPE";
    pub const MISSING_PASSPHRASE: &str = "ERR_MISSING_PASSPHRASE";
    pub const OPERATION_FAILED: &str = "ERR_CRYPTO_OPERATION_FAILED";
    pub const UNSUPPORTED_OPERATION: &str = "ERR_CRYPTO_UNSUPPORTED_OPERATION";
}

/// A Node-style crypto error: `code` is the Node error code, `message` the text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CryptoError {
    pub code: &'static str,
    pub message: String,
}

impl CryptoError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

impl fmt::Display for CryptoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for CryptoError {}

pub type Result<T> = std::result::Result<T, CryptoError>;

fn err<T>(code: &'static str, message: impl Into<String>) -> Result<T> {
    Err(CryptoError::new(code, message))
}

/// Largest output any KDF or `random_bytes` call produces (64 MiB).
pub const MAX_OUTPUT_BYTES: usize = 64 << 20;
/// Largest accepted PBKDF2 iteration count (bounds host CPU per call).
pub const PBKDF2_MAX_ITERATIONS: u32 = 10_000_000;
/// OpenSSL's default scrypt memory limit, used when `maxmem` is 0.
pub const SCRYPT_DEFAULT_MAXMEM: u64 = 32 << 20;
/// Hard cap on scrypt working memory regardless of the caller's `maxmem`.
pub const SCRYPT_MAX_MAXMEM: u64 = 256 << 20;
/// Largest encoded key document accepted by the importers.
const MAX_KEY_DOCUMENT: usize = 1 << 20;
/// Largest RSA modulus accepted on import (matches `rsa::PublicKey::MAX_SIZE`).
const MAX_RSA_BITS: usize = 8192;

/// Constant-time byte-slice equality for equal-length inputs.
fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    debug_assert_eq!(a.len(), b.len());
    let (a, b) = (black_box(a), black_box(b));
    let mut acc = 0u64;
    let mut ca = a.chunks_exact(8);
    let mut cb = b.chunks_exact(8);
    for (x, y) in (&mut ca).zip(&mut cb) {
        let x = u64::from_ne_bytes(x.try_into().unwrap_or_default());
        let y = u64::from_ne_bytes(y.try_into().unwrap_or_default());
        acc = black_box(acc | (x ^ y));
    }
    for (x, y) in ca.remainder().iter().zip(cb.remainder()) {
        acc = black_box(acc | u64::from(x ^ y));
    }
    black_box(acc) == 0
}

// ---------------------------------------------------------------------------
// Hash algorithms
// ---------------------------------------------------------------------------

/// Digest algorithms supported by `createHash`, `createHmac` and the KDFs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HashAlgorithm {
    Md5,
    Sha1,
    Sha224,
    Sha256,
    Sha384,
    Sha512,
    Sha512_224,
    Sha512_256,
    Blake2b512,
}

const SUPPORTED_HASHES: &[&str] = &[
    "blake2b512",
    "md5",
    "rsa-md5",
    "rsa-sha1",
    "rsa-sha224",
    "rsa-sha256",
    "rsa-sha384",
    "rsa-sha512",
    "rsa-sha512/224",
    "rsa-sha512/256",
    "sha1",
    "sha224",
    "sha256",
    "sha384",
    "sha512",
    "sha512-224",
    "sha512-256",
];

impl HashAlgorithm {
    /// Parses an OpenSSL/Node digest name. Matching ignores ASCII case and the
    /// separators `-`, `_` and `/`, and accepts the `RSA-` and `SHA2-` aliases
    /// (`sha256`, `SHA-256`, `sha2-256`, `RSA-SHA256` are all SHA-256).
    pub fn from_name(name: &str) -> Option<Self> {
        let mut buf = [0u8; 24];
        let mut n = 0;
        for b in name.bytes() {
            if matches!(b, b'-' | b'_' | b'/') {
                continue;
            }
            *buf.get_mut(n)? = b.to_ascii_lowercase();
            n += 1;
        }
        let s = &buf[..n];
        let s = s.strip_prefix(b"rsa").unwrap_or(s);
        Some(match s {
            b"md5" => Self::Md5,
            b"sha1" => Self::Sha1,
            b"sha224" | b"sha2224" => Self::Sha224,
            b"sha256" | b"sha2256" => Self::Sha256,
            b"sha384" | b"sha2384" => Self::Sha384,
            b"sha512" | b"sha2512" => Self::Sha512,
            b"sha512224" | b"sha2512224" => Self::Sha512_224,
            b"sha512256" | b"sha2512256" => Self::Sha512_256,
            b"blake2b512" => Self::Blake2b512,
            _ => return None,
        })
    }

    /// Canonical lower-case Node name.
    pub fn name(self) -> &'static str {
        match self {
            Self::Md5 => "md5",
            Self::Sha1 => "sha1",
            Self::Sha224 => "sha224",
            Self::Sha256 => "sha256",
            Self::Sha384 => "sha384",
            Self::Sha512 => "sha512",
            Self::Sha512_224 => "sha512-224",
            Self::Sha512_256 => "sha512-256",
            Self::Blake2b512 => "blake2b512",
        }
    }

    /// Digest size in bytes.
    pub fn output_len(self) -> usize {
        match self {
            Self::Md5 => 16,
            Self::Sha1 => 20,
            Self::Sha224 | Self::Sha512_224 => 28,
            Self::Sha256 | Self::Sha512_256 => 32,
            Self::Sha384 => 48,
            Self::Sha512 | Self::Blake2b512 => 64,
        }
    }

    /// Compression block size in bytes (the HMAC block size).
    pub fn block_len(self) -> usize {
        match self {
            Self::Md5 | Self::Sha1 | Self::Sha224 | Self::Sha256 => 64,
            _ => 128,
        }
    }
}

// --- MD5 (RFC 1321) --------------------------------------------------------

const MD5_INIT: [u32; 4] = [0x6745_2301, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476];
/// `K[i] = floor(abs(sin(i + 1)) * 2^32)`; checked against `f64::sin` in tests.
const MD5_K: [u32; 64] = [
    0xd76a_a478,
    0xe8c7_b756,
    0x2420_70db,
    0xc1bd_ceee,
    0xf57c_0faf,
    0x4787_c62a,
    0xa830_4613,
    0xfd46_9501,
    0x6980_98d8,
    0x8b44_f7af,
    0xffff_5bb1,
    0x895c_d7be,
    0x6b90_1122,
    0xfd98_7193,
    0xa679_438e,
    0x49b4_0821,
    0xf61e_2562,
    0xc040_b340,
    0x265e_5a51,
    0xe9b6_c7aa,
    0xd62f_105d,
    0x0244_1453,
    0xd8a1_e681,
    0xe7d3_fbc8,
    0x21e1_cde6,
    0xc337_07d6,
    0xf4d5_0d87,
    0x455a_14ed,
    0xa9e3_e905,
    0xfcef_a3f8,
    0x676f_02d9,
    0x8d2a_4c8a,
    0xfffa_3942,
    0x8771_f681,
    0x6d9d_6122,
    0xfde5_380c,
    0xa4be_ea44,
    0x4bde_cfa9,
    0xf6bb_4b60,
    0xbebf_bc70,
    0x289b_7ec6,
    0xeaa1_27fa,
    0xd4ef_3085,
    0x0488_1d05,
    0xd9d4_d039,
    0xe6db_99e5,
    0x1fa2_7cf8,
    0xc4ac_5665,
    0xf429_2244,
    0x432a_ff97,
    0xab94_23a7,
    0xfc93_a039,
    0x655b_59c3,
    0x8f0c_cc92,
    0xffef_f47d,
    0x8584_5dd1,
    0x6fa8_7e4f,
    0xfe2c_e6e0,
    0xa301_4314,
    0x4e08_11a1,
    0xf753_7e82,
    0xbd3a_f235,
    0x2ad7_d2bb,
    0xeb86_d391,
];
const MD5_S: [[u32; 4]; 4] = [
    [7, 12, 17, 22],
    [5, 9, 14, 20],
    [4, 11, 16, 23],
    [6, 10, 15, 21],
];

fn md5_compress(state: &mut [u32; 4], block: &[u8; 64]) {
    let mut m = [0u32; 16];
    for (w, c) in m.iter_mut().zip(block.chunks_exact(4)) {
        *w = u32::from_le_bytes([c[0], c[1], c[2], c[3]]);
    }
    let [mut a, mut b, mut c, mut d] = *state;
    macro_rules! step {
        ($i:expr, $f:expr, $g:expr) => {{
            let f = $f;
            let t = d;
            d = c;
            c = b;
            b = b.wrapping_add(
                a.wrapping_add(f)
                    .wrapping_add(MD5_K[$i])
                    .wrapping_add(m[$g])
                    .rotate_left(MD5_S[$i / 16][$i % 4]),
            );
            a = t;
        }};
    }
    for i in 0..16 {
        step!(i, (b & c) | (!b & d), i);
    }
    for i in 16..32 {
        step!(i, (d & b) | (!d & c), (5 * i + 1) % 16);
    }
    for i in 32..48 {
        step!(i, b ^ c ^ d, (3 * i + 5) % 16);
    }
    for i in 48..64 {
        step!(i, c ^ (b | !d), (7 * i) % 16);
    }
    state[0] = state[0].wrapping_add(a);
    state[1] = state[1].wrapping_add(b);
    state[2] = state[2].wrapping_add(c);
    state[3] = state[3].wrapping_add(d);
}

/// Streaming MD5. Only for Node compatibility; MD5 is not collision resistant.
#[derive(Clone)]
struct Md5 {
    state: [u32; 4],
    buf: [u8; 64],
    buf_len: usize,
    total: u64,
}

impl Md5 {
    fn new() -> Self {
        Self {
            state: MD5_INIT,
            buf: [0; 64],
            buf_len: 0,
            total: 0,
        }
    }

    fn update(&mut self, mut data: &[u8]) {
        self.total = self.total.wrapping_add(data.len() as u64);
        if self.buf_len > 0 {
            let take = (64 - self.buf_len).min(data.len());
            self.buf[self.buf_len..self.buf_len + take].copy_from_slice(&data[..take]);
            self.buf_len += take;
            data = &data[take..];
            if self.buf_len < 64 {
                return;
            }
            md5_compress(&mut self.state, &self.buf);
            self.buf_len = 0;
        }
        let mut blocks = data.chunks_exact(64);
        for block in &mut blocks {
            md5_compress(&mut self.state, block.try_into().unwrap_or(&[0; 64]));
        }
        let rest = blocks.remainder();
        self.buf[..rest.len()].copy_from_slice(rest);
        self.buf_len = rest.len();
    }

    /// Writes the digest. The state is spent afterwards (zeroized on drop).
    fn finalize_into(&mut self, out: &mut [u8]) {
        let bits = self.total.wrapping_mul(8);
        let mut pad = [0u8; 72];
        pad[0] = 0x80;
        let n = if self.buf_len < 56 {
            56 - self.buf_len
        } else {
            120 - self.buf_len
        };
        pad[n..n + 8].copy_from_slice(&bits.to_le_bytes());
        self.update(&pad[..n + 8]);
        debug_assert_eq!(self.buf_len, 0);
        for (o, w) in out.chunks_exact_mut(4).zip(self.state) {
            o.copy_from_slice(&w.to_le_bytes());
        }
    }
}

impl Drop for Md5 {
    fn drop(&mut self) {
        self.state.zeroize();
        self.buf.zeroize();
    }
}

// --- BLAKE2b-512 (RFC 7693) ------------------------------------------------

const BLAKE2B_IV: [u64; 8] = [
    0x6a09_e667_f3bc_c908,
    0xbb67_ae85_84ca_a73b,
    0x3c6e_f372_fe94_f82b,
    0xa54f_f53a_5f1d_36f1,
    0x510e_527f_ade6_82d1,
    0x9b05_688c_2b3e_6c1f,
    0x1f83_d9ab_fb41_bd6b,
    0x5be0_cd19_137e_2179,
];
const BLAKE2B_SIGMA: [[usize; 16]; 10] = [
    [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15],
    [14, 10, 4, 8, 9, 15, 13, 6, 1, 12, 0, 2, 11, 7, 5, 3],
    [11, 8, 12, 0, 5, 2, 15, 13, 10, 14, 3, 6, 7, 1, 9, 4],
    [7, 9, 3, 1, 13, 12, 11, 14, 2, 6, 5, 10, 4, 0, 15, 8],
    [9, 0, 5, 7, 2, 4, 10, 15, 14, 1, 11, 12, 6, 8, 3, 13],
    [2, 12, 6, 10, 0, 11, 8, 3, 4, 13, 7, 5, 15, 14, 1, 9],
    [12, 5, 1, 15, 14, 13, 4, 10, 0, 7, 6, 3, 9, 2, 8, 11],
    [13, 11, 7, 14, 12, 1, 3, 9, 5, 0, 15, 4, 8, 6, 2, 10],
    [6, 15, 14, 9, 11, 3, 0, 8, 12, 2, 13, 7, 1, 4, 10, 5],
    [10, 2, 8, 4, 7, 6, 1, 5, 15, 11, 9, 14, 3, 12, 13, 0],
];

#[inline(always)]
fn blake2b_g(v: &mut [u64; 16], a: usize, b: usize, c: usize, d: usize, x: u64, y: u64) {
    v[a] = v[a].wrapping_add(v[b]).wrapping_add(x);
    v[d] = (v[d] ^ v[a]).rotate_right(32);
    v[c] = v[c].wrapping_add(v[d]);
    v[b] = (v[b] ^ v[c]).rotate_right(24);
    v[a] = v[a].wrapping_add(v[b]).wrapping_add(y);
    v[d] = (v[d] ^ v[a]).rotate_right(16);
    v[c] = v[c].wrapping_add(v[d]);
    v[b] = (v[b] ^ v[c]).rotate_right(63);
}

fn blake2b_compress(h: &mut [u64; 8], block: &[u8; 128], t: u128, last: bool) {
    let mut m = [0u64; 16];
    for (w, c) in m.iter_mut().zip(block.chunks_exact(8)) {
        *w = u64::from_le_bytes([c[0], c[1], c[2], c[3], c[4], c[5], c[6], c[7]]);
    }
    let mut v = [0u64; 16];
    v[..8].copy_from_slice(h);
    v[8..].copy_from_slice(&BLAKE2B_IV);
    v[12] ^= t as u64;
    v[13] ^= (t >> 64) as u64;
    if last {
        v[14] = !v[14];
    }
    for round in 0..12 {
        let s = &BLAKE2B_SIGMA[round % 10];
        blake2b_g(&mut v, 0, 4, 8, 12, m[s[0]], m[s[1]]);
        blake2b_g(&mut v, 1, 5, 9, 13, m[s[2]], m[s[3]]);
        blake2b_g(&mut v, 2, 6, 10, 14, m[s[4]], m[s[5]]);
        blake2b_g(&mut v, 3, 7, 11, 15, m[s[6]], m[s[7]]);
        blake2b_g(&mut v, 0, 5, 10, 15, m[s[8]], m[s[9]]);
        blake2b_g(&mut v, 1, 6, 11, 12, m[s[10]], m[s[11]]);
        blake2b_g(&mut v, 2, 7, 8, 13, m[s[12]], m[s[13]]);
        blake2b_g(&mut v, 3, 4, 9, 14, m[s[14]], m[s[15]]);
    }
    for i in 0..8 {
        h[i] ^= v[i] ^ v[i + 8];
    }
}

/// Streaming unkeyed BLAKE2b with a 64-byte digest (OpenSSL `blake2b512`).
#[derive(Clone)]
struct Blake2b {
    h: [u64; 8],
    buf: [u8; 128],
    buf_len: usize,
    t: u128,
}

impl Blake2b {
    fn new() -> Self {
        Self::new_with_len(64)
    }

    fn new_with_len(out_len: usize) -> Self {
        debug_assert!((1..=64).contains(&out_len));
        let mut h = BLAKE2B_IV;
        // Parameter block: digest length `out_len`, key length 0, fanout 1, depth 1.
        h[0] ^= 0x0101_0000 | (out_len as u64);
        Self {
            h,
            buf: [0; 128],
            buf_len: 0,
            t: 0,
        }
    }

    fn update(&mut self, mut data: &[u8]) {
        // The final block must be compressed with the last-block flag, so a
        // full buffer is only compressed once more input is known to follow.
        let fill = 128 - self.buf_len;
        if data.len() > fill {
            self.buf[self.buf_len..].copy_from_slice(&data[..fill]);
            data = &data[fill..];
            self.t += 128;
            blake2b_compress(&mut self.h, &self.buf, self.t, false);
            self.buf_len = 0;
            while data.len() > 128 {
                self.t += 128;
                blake2b_compress(
                    &mut self.h,
                    data[..128].try_into().unwrap_or(&[0; 128]),
                    self.t,
                    false,
                );
                data = &data[128..];
            }
        }
        self.buf[self.buf_len..self.buf_len + data.len()].copy_from_slice(data);
        self.buf_len += data.len();
    }

    fn finalize_into(&mut self, out: &mut [u8]) {
        self.t += self.buf_len as u128;
        self.buf[self.buf_len..].fill(0);
        blake2b_compress(&mut self.h, &self.buf, self.t, true);
        let mut full = [0u8; 64];
        for (o, w) in full.chunks_exact_mut(8).zip(self.h) {
            o.copy_from_slice(&w.to_le_bytes());
        }
        let n = out.len().min(64);
        out[..n].copy_from_slice(&full[..n]);
        full.zeroize();
    }
}

impl Drop for Blake2b {
    fn drop(&mut self) {
        self.h.zeroize();
        self.buf.zeroize();
    }
}

// --- Hash dispatch ---------------------------------------------------------

#[derive(Clone)]
enum HashInner {
    Md5(Md5),
    Sha1(sha1::Sha1),
    Sha224(sha2::Sha224),
    Sha256(sha2::Sha256),
    Sha384(sha2::Sha384),
    Sha512(sha2::Sha512),
    Sha512_224(sha2::Sha512_224),
    Sha512_256(sha2::Sha512_256),
    Blake2b(Blake2b),
}

impl HashInner {
    fn new(alg: HashAlgorithm) -> Self {
        match alg {
            HashAlgorithm::Md5 => Self::Md5(Md5::new()),
            HashAlgorithm::Sha1 => Self::Sha1(sha1::Sha1::new()),
            HashAlgorithm::Sha224 => Self::Sha224(sha2::Sha224::new()),
            HashAlgorithm::Sha256 => Self::Sha256(sha2::Sha256::new()),
            HashAlgorithm::Sha384 => Self::Sha384(sha2::Sha384::new()),
            HashAlgorithm::Sha512 => Self::Sha512(sha2::Sha512::new()),
            HashAlgorithm::Sha512_224 => Self::Sha512_224(sha2::Sha512_224::new()),
            HashAlgorithm::Sha512_256 => Self::Sha512_256(sha2::Sha512_256::new()),
            HashAlgorithm::Blake2b512 => Self::Blake2b(Blake2b::new()),
        }
    }

    fn update(&mut self, data: &[u8]) {
        match self {
            Self::Md5(h) => h.update(data),
            Self::Sha1(h) => Digest::update(h, data),
            Self::Sha224(h) => Digest::update(h, data),
            Self::Sha256(h) => Digest::update(h, data),
            Self::Sha384(h) => Digest::update(h, data),
            Self::Sha512(h) => Digest::update(h, data),
            Self::Sha512_224(h) => Digest::update(h, data),
            Self::Sha512_256(h) => Digest::update(h, data),
            Self::Blake2b(h) => h.update(data),
        }
    }

    /// Writes the digest into `out` and returns its length. The state must not
    /// be updated again afterwards.
    fn finalize_into(&mut self, out: &mut [u8; 64]) -> usize {
        macro_rules! fin {
            ($h:expr) => {{
                let d = Digest::finalize_reset($h);
                out[..d.len()].copy_from_slice(&d);
                d.len()
            }};
        }
        match self {
            Self::Md5(h) => {
                h.finalize_into(&mut out[..16]);
                16
            }
            Self::Sha1(h) => fin!(h),
            Self::Sha224(h) => fin!(h),
            Self::Sha256(h) => fin!(h),
            Self::Sha384(h) => fin!(h),
            Self::Sha512(h) => fin!(h),
            Self::Sha512_224(h) => fin!(h),
            Self::Sha512_256(h) => fin!(h),
            Self::Blake2b(h) => {
                h.finalize_into(&mut out[..64]);
                64
            }
        }
    }
}

/// One-shot digest into a stack buffer; returns the digest length.
fn digest_into(alg: HashAlgorithm, data: &[u8], out: &mut [u8; 64]) -> usize {
    let mut h = HashInner::new(alg);
    h.update(data);
    h.finalize_into(out)
}

/// Streaming hash backing `crypto.createHash()`.
#[derive(Clone)]
pub struct HashState {
    alg: HashAlgorithm,
    inner: HashInner,
    finalized: bool,
}

impl HashState {
    /// Creates a hash; unknown names fail like Node's "Digest method not supported".
    pub fn new(alg: &str) -> Result<Self> {
        match HashAlgorithm::from_name(alg) {
            Some(a) => Ok(Self::with_algorithm(a)),
            None => err(codes::EVP_UNSUPPORTED, "Digest method not supported"),
        }
    }

    pub fn with_algorithm(alg: HashAlgorithm) -> Self {
        Self {
            alg,
            inner: HashInner::new(alg),
            finalized: false,
        }
    }

    pub fn algorithm(&self) -> HashAlgorithm {
        self.alg
    }

    pub fn update(&mut self, data: &[u8]) -> Result<()> {
        if self.finalized {
            return err(codes::HASH_FINALIZED, "Digest already called");
        }
        self.inner.update(data);
        Ok(())
    }

    /// Finalizes the hash. A second call fails with `ERR_CRYPTO_HASH_FINALIZED`.
    pub fn digest(&mut self) -> Result<Vec<u8>> {
        if self.finalized {
            return err(codes::HASH_FINALIZED, "Digest already called");
        }
        self.finalized = true;
        let mut out = [0u8; 64];
        let n = self.inner.finalize_into(&mut out);
        Ok(out[..n].to_vec())
    }

    /// Independent copy of the running state (`hash.copy()`).
    pub fn copy_state(&self) -> Result<Self> {
        if self.finalized {
            return err(codes::HASH_FINALIZED, "Digest already called");
        }
        Ok(self.clone())
    }

    /// Names reported by `crypto.getHashes()`.
    pub fn supported_hashes() -> &'static [&'static str] {
        SUPPORTED_HASHES
    }
}

/// One-shot `crypto.hash(algorithm, data)`.
pub fn hash(alg: &str, data: &[u8]) -> Result<Vec<u8>> {
    let mut h = HashState::new(alg)?;
    h.update(data)?;
    h.digest()
}

// ---------------------------------------------------------------------------
// HMAC
// ---------------------------------------------------------------------------

type HmacOf<D> = hmac::Hmac<D>;

#[derive(Clone)]
enum HmacInner {
    Sha1(HmacOf<sha1::Sha1>),
    Sha224(HmacOf<sha2::Sha224>),
    Sha256(HmacOf<sha2::Sha256>),
    Sha384(HmacOf<sha2::Sha384>),
    Sha512(HmacOf<sha2::Sha512>),
    Sha512_224(HmacOf<sha2::Sha512_224>),
    Sha512_256(HmacOf<sha2::Sha512_256>),
    /// RFC 2104 over a local hash (MD5, BLAKE2b): keyed inner/outer states.
    Generic {
        inner: HashInner,
        outer: HashInner,
    },
}

impl HmacInner {
    fn new(alg: HashAlgorithm, key: &[u8]) -> Self {
        macro_rules! lib {
            ($v:ident) => {
                // HMAC accepts keys of any length, so this cannot fail.
                match HmacOf::new_from_slice(key) {
                    Ok(m) => Self::$v(m),
                    Err(_) => unreachable!("HMAC accepts any key length"),
                }
            };
        }
        match alg {
            HashAlgorithm::Sha1 => lib!(Sha1),
            HashAlgorithm::Sha224 => lib!(Sha224),
            HashAlgorithm::Sha256 => lib!(Sha256),
            HashAlgorithm::Sha384 => lib!(Sha384),
            HashAlgorithm::Sha512 => lib!(Sha512),
            HashAlgorithm::Sha512_224 => lib!(Sha512_224),
            HashAlgorithm::Sha512_256 => lib!(Sha512_256),
            HashAlgorithm::Md5 | HashAlgorithm::Blake2b512 => {
                let block = alg.block_len();
                let mut k = Zeroizing::new([0u8; 128]);
                if key.len() > block {
                    let mut d = Zeroizing::new([0u8; 64]);
                    let n = digest_into(alg, key, &mut d);
                    k[..n].copy_from_slice(&d[..n]);
                } else {
                    k[..key.len()].copy_from_slice(key);
                }
                let mut pad = Zeroizing::new([0u8; 128]);
                let mut inner = HashInner::new(alg);
                let mut outer = HashInner::new(alg);
                for (p, k) in pad[..block].iter_mut().zip(k.iter()) {
                    *p = k ^ 0x36;
                }
                inner.update(&pad[..block]);
                for (p, k) in pad[..block].iter_mut().zip(k.iter()) {
                    *p = k ^ 0x5c;
                }
                outer.update(&pad[..block]);
                Self::Generic { inner, outer }
            }
        }
    }

    fn update(&mut self, data: &[u8]) {
        match self {
            Self::Sha1(m) => m.update(data),
            Self::Sha224(m) => m.update(data),
            Self::Sha256(m) => m.update(data),
            Self::Sha384(m) => m.update(data),
            Self::Sha512(m) => m.update(data),
            Self::Sha512_224(m) => m.update(data),
            Self::Sha512_256(m) => m.update(data),
            Self::Generic { inner, .. } => inner.update(data),
        }
    }

    /// Consumes the state, writes the tag and returns its length.
    fn finalize_into(self, out: &mut [u8; 64]) -> usize {
        macro_rules! fin {
            ($m:expr) => {{
                let t = $m.finalize().into_bytes();
                out[..t.len()].copy_from_slice(&t);
                t.len()
            }};
        }
        match self {
            Self::Sha1(m) => fin!(m),
            Self::Sha224(m) => fin!(m),
            Self::Sha256(m) => fin!(m),
            Self::Sha384(m) => fin!(m),
            Self::Sha512(m) => fin!(m),
            Self::Sha512_224(m) => fin!(m),
            Self::Sha512_256(m) => fin!(m),
            Self::Generic {
                mut inner,
                mut outer,
            } => {
                let mut d = Zeroizing::new([0u8; 64]);
                let n = inner.finalize_into(&mut d);
                outer.update(&d[..n]);
                outer.finalize_into(out)
            }
        }
    }
}

/// Streaming HMAC backing `crypto.createHmac()`.
#[derive(Clone)]
pub struct HmacState {
    alg: HashAlgorithm,
    /// `None` once `digest` has consumed the state.
    inner: Option<HmacInner>,
}

impl HmacState {
    pub fn new(alg: &str, key: &[u8]) -> Result<Self> {
        match HashAlgorithm::from_name(alg) {
            Some(a) => Ok(Self::with_algorithm(a, key)),
            None => err(codes::INVALID_DIGEST, format!("Invalid digest: {alg}")),
        }
    }

    pub fn with_algorithm(alg: HashAlgorithm, key: &[u8]) -> Self {
        Self {
            alg,
            inner: Some(HmacInner::new(alg, key)),
        }
    }

    pub fn algorithm(&self) -> HashAlgorithm {
        self.alg
    }

    pub fn update(&mut self, data: &[u8]) -> Result<()> {
        match &mut self.inner {
            Some(m) => {
                m.update(data);
                Ok(())
            }
            None => err(codes::HASH_FINALIZED, "Digest already called"),
        }
    }

    /// Finalizes the MAC. Like Node's `Hmac.prototype.digest`, a repeated call
    /// returns an empty buffer rather than throwing.
    pub fn digest(&mut self) -> Result<Vec<u8>> {
        let Some(m) = self.inner.take() else {
            return Ok(Vec::new());
        };
        let mut out = [0u8; 64];
        let n = m.finalize_into(&mut out);
        Ok(out[..n].to_vec())
    }

    /// Internal: feeds a fresh (keyed) state; used by the generic KDFs.
    fn feed(&mut self, data: &[u8]) {
        if let Some(m) = &mut self.inner {
            m.update(data);
        }
    }

    fn tag_into(self, out: &mut [u8; 64]) -> usize {
        self.inner.map_or(0, |m| m.finalize_into(out))
    }
}

// ---------------------------------------------------------------------------
// Randomness and comparison
// ---------------------------------------------------------------------------

/// `crypto.randomBytes(len)`; `len` is capped at [`MAX_OUTPUT_BYTES`].
pub fn random_bytes(len: usize) -> Result<Vec<u8>> {
    if len > MAX_OUTPUT_BYTES {
        return err(
            codes::OUT_OF_RANGE,
            format!(
                "The value of \"size\" is out of range. It must be >= 0 && <= {MAX_OUTPUT_BYTES}. Received {len}"
            ),
        );
    }
    let mut out = vec![0u8; len];
    random_fill(&mut out)?;
    Ok(out)
}

/// `crypto.randomFillSync(buf)`: fills `buf` from the OS CSPRNG.
pub fn random_fill(buf: &mut [u8]) -> Result<()> {
    getrandom::fill(buf).or_else(|e| {
        err(
            codes::OPERATION_FAILED,
            format!("Random source failed: {e}"),
        )
    })
}

/// `crypto.timingSafeEqual(a, b)`: constant-time over all bytes.
pub fn timing_safe_equal(a: &[u8], b: &[u8]) -> Result<bool> {
    if a.len() != b.len() {
        return err(
            codes::TIMING_SAFE_EQUAL_LENGTH,
            "Input buffers must have the same byte length",
        );
    }
    Ok(ct_eq(a, b))
}

// ---------------------------------------------------------------------------
// Key derivation
// ---------------------------------------------------------------------------

fn kdf_digest(name: &str) -> Result<HashAlgorithm> {
    HashAlgorithm::from_name(name)
        .ok_or_else(|| CryptoError::new(codes::INVALID_DIGEST, format!("Invalid digest: {name}")))
}

fn check_output_len(name: &str, len: usize) -> Result<()> {
    if len > MAX_OUTPUT_BYTES {
        return err(
            codes::OUT_OF_RANGE,
            format!(
                "The value of \"{name}\" is out of range. It must be >= 0 && <= {MAX_OUTPUT_BYTES}. Received {len}"
            ),
        );
    }
    Ok(())
}

/// RFC 8018 PBKDF2 over a keyed [`HmacState`] (used for MD5 and BLAKE2b).
fn pbkdf2_generic(alg: HashAlgorithm, password: &[u8], salt: &[u8], c: u32, out: &mut [u8]) {
    let prf = HmacState::with_algorithm(alg, password);
    let hlen = alg.output_len();
    let mut u = Zeroizing::new([0u8; 64]);
    let mut t = Zeroizing::new([0u8; 64]);
    for (i, chunk) in out.chunks_mut(hlen).enumerate() {
        let mut mac = prf.clone();
        mac.feed(salt);
        mac.feed(&(i as u32 + 1).to_be_bytes());
        mac.tag_into(&mut u);
        t[..hlen].copy_from_slice(&u[..hlen]);
        for _ in 1..c {
            let mut mac = prf.clone();
            mac.feed(&u[..hlen]);
            mac.tag_into(&mut u);
            for (t, u) in t[..hlen].iter_mut().zip(u.iter()) {
                *t ^= u;
            }
        }
        chunk.copy_from_slice(&t[..chunk.len()]);
    }
}

/// `crypto.pbkdf2Sync(password, salt, iterations, keylen, digest)`.
pub fn pbkdf2(
    password: &[u8],
    salt: &[u8],
    iterations: u32,
    keylen: usize,
    digest: &str,
) -> Result<Vec<u8>> {
    let alg = kdf_digest(digest)?;
    if !(1..=PBKDF2_MAX_ITERATIONS).contains(&iterations) {
        return err(
            codes::OUT_OF_RANGE,
            format!(
                "The value of \"iterations\" is out of range. It must be >= 1 && <= {PBKDF2_MAX_ITERATIONS}. Received {iterations}"
            ),
        );
    }
    check_output_len("keylen", keylen)?;
    let mut out = vec![0u8; keylen];
    if keylen == 0 {
        return Ok(out);
    }
    macro_rules! lib {
        ($d:ty) => {
            pbkdf2::pbkdf2_hmac::<$d>(password, salt, iterations, &mut out)
        };
    }
    match alg {
        HashAlgorithm::Sha1 => lib!(sha1::Sha1),
        HashAlgorithm::Sha224 => lib!(sha2::Sha224),
        HashAlgorithm::Sha256 => lib!(sha2::Sha256),
        HashAlgorithm::Sha384 => lib!(sha2::Sha384),
        HashAlgorithm::Sha512 => lib!(sha2::Sha512),
        HashAlgorithm::Sha512_224 => lib!(sha2::Sha512_224),
        HashAlgorithm::Sha512_256 => lib!(sha2::Sha512_256),
        HashAlgorithm::Md5 | HashAlgorithm::Blake2b512 => {
            pbkdf2_generic(alg, password, salt, iterations, &mut out)
        }
    }
    Ok(out)
}

/// `crypto.hkdfSync(digest, ikm, salt, info, keylen)` (RFC 5869).
pub fn hkdf(digest: &str, ikm: &[u8], salt: &[u8], info: &[u8], keylen: usize) -> Result<Vec<u8>> {
    let alg = kdf_digest(digest)?;
    if info.len() > 1024 {
        return err(
            codes::OUT_OF_RANGE,
            format!(
                "The value of \"info\" is out of range. It must be <= 1024. Received {}",
                info.len()
            ),
        );
    }
    if keylen > 255 * alg.output_len() {
        return err(codes::INVALID_KEYLEN, "Invalid key length");
    }
    let mut out = vec![0u8; keylen];
    if keylen == 0 {
        return Ok(out);
    }
    macro_rules! lib {
        ($d:ty) => {
            hkdf::Hkdf::<$d>::new(Some(salt), ikm)
                .expand(info, &mut out)
                .or_else(|_| err(codes::INVALID_KEYLEN, "Invalid key length"))?
        };
    }
    match alg {
        HashAlgorithm::Sha1 => lib!(sha1::Sha1),
        HashAlgorithm::Sha224 => lib!(sha2::Sha224),
        HashAlgorithm::Sha256 => lib!(sha2::Sha256),
        HashAlgorithm::Sha384 => lib!(sha2::Sha384),
        HashAlgorithm::Sha512 => lib!(sha2::Sha512),
        HashAlgorithm::Sha512_224 => lib!(sha2::Sha512_224),
        HashAlgorithm::Sha512_256 => lib!(sha2::Sha512_256),
        HashAlgorithm::Md5 | HashAlgorithm::Blake2b512 => {
            // RFC 5869 composed from the HMAC above.
            let hlen = alg.output_len();
            let mut prk = Zeroizing::new([0u8; 64]);
            let mut m = HmacState::with_algorithm(alg, salt);
            m.feed(ikm);
            m.tag_into(&mut prk);
            let expander = HmacState::with_algorithm(alg, &prk[..hlen]);
            let mut t = Zeroizing::new([0u8; 64]);
            for (i, chunk) in out.chunks_mut(hlen).enumerate() {
                let mut m = expander.clone();
                if i > 0 {
                    m.feed(&t[..hlen]);
                }
                m.feed(info);
                m.feed(&[i as u8 + 1]);
                m.tag_into(&mut t);
                chunk.copy_from_slice(&t[..chunk.len()]);
            }
        }
    }
    Ok(out)
}

// --- scrypt (RFC 7914) -----------------------------------------------------

fn salsa20_8(b: &mut [u32; 16]) {
    let mut x = *b;
    macro_rules! qr {
        ($a:expr, $b:expr, $c:expr, $d:expr) => {
            x[$b] ^= x[$a].wrapping_add(x[$d]).rotate_left(7);
            x[$c] ^= x[$b].wrapping_add(x[$a]).rotate_left(9);
            x[$d] ^= x[$c].wrapping_add(x[$b]).rotate_left(13);
            x[$a] ^= x[$d].wrapping_add(x[$c]).rotate_left(18);
        };
    }
    for _ in 0..4 {
        qr!(0, 4, 8, 12);
        qr!(5, 9, 13, 1);
        qr!(10, 14, 2, 6);
        qr!(15, 3, 7, 11);
        qr!(0, 1, 2, 3);
        qr!(5, 6, 7, 4);
        qr!(10, 11, 8, 9);
        qr!(15, 12, 13, 14);
    }
    for (b, x) in b.iter_mut().zip(x.iter()) {
        *b = b.wrapping_add(*x);
    }
}

/// scryptBlockMix: `input` and `output` are `2r` 64-byte blocks as words.
fn scrypt_block_mix(input: &[u32], output: &mut [u32], r: usize) {
    let mut x = [0u32; 16];
    x.copy_from_slice(&input[(2 * r - 1) * 16..]);
    for i in 0..2 * r {
        for (x, b) in x.iter_mut().zip(&input[i * 16..(i + 1) * 16]) {
            *x ^= b;
        }
        salsa20_8(&mut x);
        let dst = if i % 2 == 0 { i / 2 } else { r + i / 2 } * 16;
        output[dst..dst + 16].copy_from_slice(&x);
    }
}

/// `crypto.scryptSync(password, salt, keylen, { N, r, p, maxmem })`.
///
/// Parameter validation follows OpenSSL's `EVP_PBE_scrypt_ex` exactly, so the
/// same inputs are rejected as in Node: memory is `128·r·p + 128·r·(N + 2)`
/// bytes and must not exceed `maxmem` (0 selects the 32 MiB default). The
/// limit is additionally clamped to [`SCRYPT_MAX_MAXMEM`].
pub fn scrypt(
    password: &[u8],
    salt: &[u8],
    keylen: usize,
    n: u64,
    r: u32,
    p: u32,
    maxmem: u64,
) -> Result<Vec<u8>> {
    let invalid = |why: &str| {
        CryptoError::new(
            codes::INVALID_SCRYPT_PARAMS,
            format!("Invalid scrypt params: {why}"),
        )
    };
    check_output_len("keylen", keylen)?;
    if r == 0 || p == 0 || n < 2 || !n.is_power_of_two() {
        return Err(invalid(
            "N must be a power of 2 greater than 1, r and p must be positive",
        ));
    }
    const PR_MAX: u32 = (1 << 30) - 1;
    if p > PR_MAX / r {
        return Err(invalid("r * p is too large"));
    }
    if 16 * u64::from(r) <= 63 && n >= 1u64 << (16 * r) {
        return Err(invalid("N is too large for r"));
    }
    let (r64, p64) = (u64::from(r), u64::from(p));
    let blen = 128 * r64 * p64; // < 2^37 by the r·p bound
    let vlen = n
        .checked_add(2)
        .and_then(|v| v.checked_mul(128))
        .and_then(|v| v.checked_mul(r64))
        .ok_or_else(|| invalid("memory limit exceeded"))?;
    let total = blen
        .checked_add(vlen)
        .ok_or_else(|| invalid("memory limit exceeded"))?;
    let limit = if maxmem == 0 {
        SCRYPT_DEFAULT_MAXMEM
    } else {
        maxmem
    }
    .min(SCRYPT_MAX_MAXMEM);
    if total > limit {
        return Err(invalid("memory limit exceeded"));
    }
    // All sizes below are bounded by `limit` (<= 256 MiB) and fit in usize.
    let (r, p, n) = (r as usize, p as usize, n as usize);
    let words = 32 * r;
    let mut b = Zeroizing::new(vec![0u8; 128 * r * p]);
    pbkdf2::pbkdf2_hmac::<sha2::Sha256>(password, salt, 1, &mut b);
    let mut v: Zeroizing<Vec<u32>> = Zeroizing::new(Vec::new());
    v.try_reserve_exact(words * n)
        .map_err(|_| invalid("memory allocation failed"))?;
    v.resize(words * n, 0);
    let mut x = Zeroizing::new(vec![0u32; words]);
    let mut t = Zeroizing::new(vec![0u32; words]);
    for chunk in b.chunks_exact_mut(128 * r) {
        for (w, c) in x.iter_mut().zip(chunk.chunks_exact(4)) {
            *w = u32::from_le_bytes([c[0], c[1], c[2], c[3]]);
        }
        for i in 0..n {
            let vi = &mut v[i * words..(i + 1) * words];
            vi.copy_from_slice(&x);
            scrypt_block_mix(vi, &mut x, r);
        }
        let last = (2 * r - 1) * 16;
        for _ in 0..n {
            let j = ((u64::from(x[last + 1]) << 32 | u64::from(x[last])) & (n as u64 - 1)) as usize;
            for ((t, x), v) in t
                .iter_mut()
                .zip(x.iter())
                .zip(&v[j * words..(j + 1) * words])
            {
                *t = x ^ v;
            }
            scrypt_block_mix(&t, &mut x, r);
        }
        for (c, w) in chunk.chunks_exact_mut(4).zip(x.iter()) {
            c.copy_from_slice(&w.to_le_bytes());
        }
    }
    drop(v);
    let mut out = vec![0u8; keylen];
    if keylen > 0 {
        pbkdf2::pbkdf2_hmac::<sha2::Sha256>(password, &b, 1, &mut out);
    }
    Ok(out)
}

/// Hard ceiling on Argon2 memory in KiB (256 MiB, matching scrypt's ceiling).
pub const ARGON2_MAX_MEMORY_KIB: u32 = 256 * 1024;
/// Hard ceiling on Argon2 passes.
pub const ARGON2_MAX_PASSES: u32 = 1024;
/// Hard ceiling on Argon2 parallelism lanes.
pub const ARGON2_MAX_PARALLELISM: u32 = 64;

#[inline]
fn argon2_gb(a: &mut u64, b: &mut u64, c: &mut u64, d: &mut u64) {
    let mul = |x: u64, y: u64| 2u64.wrapping_mul((x as u32 as u64).wrapping_mul(y as u32 as u64));
    *a = a.wrapping_add(*b).wrapping_add(mul(*a, *b));
    *d = (*d ^ *a).rotate_right(32);
    *c = c.wrapping_add(*d).wrapping_add(mul(*c, *d));
    *b = (*b ^ *c).rotate_right(24);
    *a = a.wrapping_add(*b).wrapping_add(mul(*a, *b));
    *d = (*d ^ *a).rotate_right(16);
    *c = c.wrapping_add(*d).wrapping_add(mul(*c, *d));
    *b = (*b ^ *c).rotate_right(63);
}

#[inline]
fn argon2_p(v: &mut [u64; 16]) {
    macro_rules! g {
        ($a:expr, $b:expr, $c:expr, $d:expr) => {{
            let (mut a, mut b, mut c, mut d) = (v[$a], v[$b], v[$c], v[$d]);
            argon2_gb(&mut a, &mut b, &mut c, &mut d);
            v[$a] = a;
            v[$b] = b;
            v[$c] = c;
            v[$d] = d;
        }};
    }
    g!(0, 4, 8, 12);
    g!(1, 5, 9, 13);
    g!(2, 6, 10, 14);
    g!(3, 7, 11, 15);
    g!(0, 5, 10, 15);
    g!(1, 6, 11, 12);
    g!(2, 7, 8, 13);
    g!(3, 4, 9, 14);
}

fn argon2_compress(x: &[u64; 128], y: &[u64; 128], out: &mut [u64; 128], xor_dest: bool) {
    let mut r = [0u64; 128];
    for i in 0..128 {
        r[i] = x[i] ^ y[i];
    }
    let mut z = r;
    // Row-wise P across 8 rows of 16 u64s.
    for row in 0..8 {
        let base = row * 16;
        let mut s = [0u64; 16];
        s.copy_from_slice(&z[base..base + 16]);
        argon2_p(&mut s);
        z[base..base + 16].copy_from_slice(&s);
    }
    // Column-wise P across 8 columns of 16 u64s (pairs of adjacent words per row).
    for col in 0..8 {
        let mut s = [0u64; 16];
        for row in 0..8 {
            let idx = row * 16 + col * 2;
            s[row * 2] = z[idx];
            s[row * 2 + 1] = z[idx + 1];
        }
        argon2_p(&mut s);
        for row in 0..8 {
            let idx = row * 16 + col * 2;
            z[idx] = s[row * 2];
            z[idx + 1] = s[row * 2 + 1];
        }
    }
    if xor_dest {
        for i in 0..128 {
            out[i] ^= z[i] ^ r[i];
        }
    } else {
        for i in 0..128 {
            out[i] = z[i] ^ r[i];
        }
    }
    r.zeroize();
    z.zeroize();
}

/// RFC 9106 variable-length hash `H'(input, out.len())`.
fn argon2_h_prime(chunks: &[&[u8]], out: &mut [u8]) {
    let tau = out.len();
    if tau <= 64 {
        let mut b = Blake2b::new_with_len(tau);
        b.update(&(tau as u32).to_le_bytes());
        for c in chunks {
            b.update(c);
        }
        b.finalize_into(out);
        return;
    }
    let r = tau.div_ceil(32) - 2;
    let mut v = Zeroizing::new([0u8; 64]);
    let mut b = Blake2b::new_with_len(64);
    b.update(&(tau as u32).to_le_bytes());
    for c in chunks {
        b.update(c);
    }
    b.finalize_into(&mut v[..]);
    out[..32].copy_from_slice(&v[..32]);
    let mut pos = 32;
    for _ in 2..=r {
        let mut next = Zeroizing::new([0u8; 64]);
        let mut h = Blake2b::new_with_len(64);
        h.update(&v[..]);
        h.finalize_into(&mut next[..]);
        out[pos..pos + 32].copy_from_slice(&next[..32]);
        pos += 32;
        v = next;
    }
    let rem = tau - pos;
    let mut h = Blake2b::new_with_len(rem);
    h.update(&v[..]);
    h.finalize_into(&mut out[pos..]);
}

/// RFC 9106 Argon2 (`argon2d`, `argon2i`, `argon2id`, version 0x13).
#[allow(clippy::too_many_arguments)]
pub fn argon2(
    algorithm: &str,
    message: &[u8],
    nonce: &[u8],
    parallelism: u32,
    tag_length: usize,
    memory_kib: u32,
    passes: u32,
    secret: &[u8],
    associated_data: &[u8],
) -> Result<Vec<u8>> {
    let alg_type: u32 = match algorithm {
        "argon2d" => 0,
        "argon2i" => 1,
        "argon2id" => 2,
        _ => {
            return err(
                codes::INVALID_ARG_VALUE,
                format!("Unsupported argon2 algorithm: {algorithm}"),
            );
        }
    };
    if tag_length < 4 || tag_length > MAX_OUTPUT_BYTES {
        return err(
            codes::OUT_OF_RANGE,
            format!("The value of \"tagLength\" is out of range. It must be >= 4 && <= {MAX_OUTPUT_BYTES}. Received {tag_length}"),
        );
    }
    if parallelism == 0 || parallelism > ARGON2_MAX_PARALLELISM {
        return err(
            codes::OUT_OF_RANGE,
            format!("The value of \"parallelism\" is out of range. It must be >= 1 && <= {ARGON2_MAX_PARALLELISM}. Received {parallelism}"),
        );
    }
    if passes == 0 || passes > ARGON2_MAX_PASSES {
        return err(
            codes::OUT_OF_RANGE,
            format!("The value of \"passes\" is out of range. It must be >= 1 && <= {ARGON2_MAX_PASSES}. Received {passes}"),
        );
    }
    if nonce.len() < 8 {
        return err(
            codes::OUT_OF_RANGE,
            format!("The value of \"nonce\" byte length must be >= 8. Received {}", nonce.len()),
        );
    }
    let min_mem = parallelism.saturating_mul(8);
    if memory_kib < min_mem || memory_kib > ARGON2_MAX_MEMORY_KIB {
        return err(
            codes::OUT_OF_RANGE,
            format!("The value of \"memory\" is out of range. It must be >= {min_mem} && <= {ARGON2_MAX_MEMORY_KIB}. Received {memory_kib}"),
        );
    }

    let p = parallelism as usize;
    let t = passes as usize;
    let m_prime = 4 * p * ((memory_kib as usize) / (4 * p));
    let q = m_prime / p;
    let segment_len = q / 4;

    // H_0 = BLAKE2b-512(...)
    let mut h0 = Zeroizing::new([0u8; 64]);
    {
        let mut b = Blake2b::new_with_len(64);
        b.update(&parallelism.to_le_bytes());
        b.update(&(tag_length as u32).to_le_bytes());
        b.update(&memory_kib.to_le_bytes());
        b.update(&passes.to_le_bytes());
        b.update(&0x13u32.to_le_bytes());
        b.update(&alg_type.to_le_bytes());
        b.update(&(message.len() as u32).to_le_bytes());
        b.update(message);
        b.update(&(nonce.len() as u32).to_le_bytes());
        b.update(nonce);
        b.update(&(secret.len() as u32).to_le_bytes());
        b.update(secret);
        b.update(&(associated_data.len() as u32).to_le_bytes());
        b.update(associated_data);
        b.finalize_into(&mut h0[..]);
    }

    // Allocate memory matrix: m_prime blocks of 128 u64s (1024 bytes each).
    let mut blocks: Vec<[u64; 128]> = Vec::new();
    blocks
        .try_reserve_exact(m_prime)
        .map_err(|_| CryptoError::new(codes::OPERATION_FAILED, "Argon2 memory allocation failed"))?;
    blocks.resize(m_prime, [0u64; 128]);

    let mut block_bytes = Zeroizing::new([0u8; 1024]);
    for lane in 0..p {
        for j in 0..2u32 {
            let j_le = j.to_le_bytes();
            let lane_le = (lane as u32).to_le_bytes();
            argon2_h_prime(&[&h0[..], &j_le, &lane_le], &mut block_bytes[..]);
            let dst = &mut blocks[lane * q + (j as usize)];
            for (w, c) in dst.iter_mut().zip(block_bytes.chunks_exact(8)) {
                *w = u64::from_le_bytes(c.try_into().unwrap());
            }
        }
    }

    let zero_block = [0u64; 128];
    let mut addr_input = [0u64; 128];
    let mut addr_tmp = [0u64; 128];
    let mut addr_block = [0u64; 128];

    for pass in 0..t {
        for slice in 0..4usize {
            let data_independent = alg_type == 1 || (alg_type == 2 && pass == 0 && slice < 2);
            for lane in 0..p {
                let start_index = if pass == 0 && slice == 0 { 2 } else { 0 };
                let mut addr_counter: u64 = 0;
                if data_independent {
                    addr_input.fill(0);
                    addr_input[0] = pass as u64;
                    addr_input[1] = lane as u64;
                    addr_input[2] = slice as u64;
                    addr_input[3] = m_prime as u64;
                    addr_input[4] = t as u64;
                    addr_input[5] = alg_type as u64;
                    // For pass 0 slice 0, indices 0 and 1 are skipped so pre-generate counter=1.
                    if start_index > 0 {
                        addr_counter = 1;
                        addr_input[6] = addr_counter;
                        argon2_compress(&zero_block, &addr_input, &mut addr_tmp, false);
                        argon2_compress(&zero_block, &addr_tmp, &mut addr_block, false);
                    }
                }
                for index in start_index..segment_len {
                    let cur_col = slice * segment_len + index;
                    let prev_col = if cur_col == 0 { q - 1 } else { cur_col - 1 };
                    let prev_idx = lane * q + prev_col;

                    let j_word = if data_independent {
                        let slot = index % 128;
                        if slot == 0 {
                            addr_counter += 1;
                            addr_input[6] = addr_counter;
                            argon2_compress(&zero_block, &addr_input, &mut addr_tmp, false);
                            argon2_compress(&zero_block, &addr_tmp, &mut addr_block, false);
                        }
                        addr_block[slot]
                    } else {
                        blocks[prev_idx][0]
                    };

                    let j1 = j_word & 0xFFFF_FFFF;
                    let j2 = j_word >> 32;
                    let ref_lane = if pass == 0 && slice == 0 {
                        lane
                    } else {
                        (j2 as usize) % p
                    };

                    let w = if pass == 0 {
                        if slice == 0 {
                            index - 1
                        } else if ref_lane == lane {
                            slice * segment_len + index - 1
                        } else {
                            slice * segment_len - usize::from(index == 0)
                        }
                    } else if ref_lane == lane {
                        q - segment_len + index - 1
                    } else {
                        q - segment_len - usize::from(index == 0)
                    };

                    let x = (j1 * j1) >> 32;
                    let y = ((w as u64) * x) >> 32;
                    let rel_pos = w - 1 - (y as usize);
                    let start_pos = if pass == 0 || slice == 3 {
                        0
                    } else {
                        (slice + 1) * segment_len
                    };
                    let ref_col = (start_pos + rel_pos) % q;
                    let ref_idx = ref_lane * q + ref_col;
                    let cur_idx = lane * q + cur_col;

                    let prev_copy = blocks[prev_idx];
                    let ref_copy = blocks[ref_idx];
                    argon2_compress(&prev_copy, &ref_copy, &mut blocks[cur_idx], pass > 0);
                }
            }
        }
    }

    // Final block C = XOR of last column across all lanes.
    let mut final_block = [0u64; 128];
    for lane in 0..p {
        let last = &blocks[lane * q + (q - 1)];
        for i in 0..128 {
            final_block[i] ^= last[i];
        }
    }
    for (c, w) in block_bytes.chunks_exact_mut(8).zip(final_block.iter()) {
        c.copy_from_slice(&w.to_le_bytes());
    }

    // Zeroize memory matrix & temporaries before returning tag.
    for blk in &mut blocks {
        blk.zeroize();
    }
    final_block.zeroize();
    addr_input.zeroize();
    addr_tmp.zeroize();
    addr_block.zeroize();

    let mut out = vec![0u8; tag_length];
    argon2_h_prime(&[&block_bytes[..]], &mut out);
    Ok(out)
}

// ---------------------------------------------------------------------------
// Symmetric ciphers
// ---------------------------------------------------------------------------

/// Ciphers supported by `createCipheriv` / `createDecipheriv`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CipherAlgorithm {
    Aes128Cbc,
    Aes192Cbc,
    Aes256Cbc,
    Aes128Ctr,
    Aes192Ctr,
    Aes256Ctr,
    Aes128Gcm,
    Aes192Gcm,
    Aes256Gcm,
    ChaCha20Poly1305,
    Aes128Wrap,
    Aes192Wrap,
    Aes256Wrap,
}

const SUPPORTED_CIPHERS: &[&str] = &[
    "aes-128-cbc",
    "aes-128-ctr",
    "aes-128-gcm",
    "aes-192-cbc",
    "aes-192-ctr",
    "aes-192-gcm",
    "aes-256-cbc",
    "aes-256-ctr",
    "aes-256-gcm",
    "aes128",
    "aes128-wrap",
    "aes192",
    "aes192-wrap",
    "aes256",
    "aes256-wrap",
    "chacha20-poly1305",
    "id-aes128-gcm",
    "id-aes128-wrap",
    "id-aes192-gcm",
    "id-aes192-wrap",
    "id-aes256-gcm",
    "id-aes256-wrap",
];

impl CipherAlgorithm {
    /// Parses an OpenSSL cipher name, ignoring ASCII case.
    pub fn from_name(name: &str) -> Option<Self> {
        const NAMES: &[(&str, CipherAlgorithm)] = &[
            ("aes-128-cbc", CipherAlgorithm::Aes128Cbc),
            ("aes128", CipherAlgorithm::Aes128Cbc),
            ("aes-192-cbc", CipherAlgorithm::Aes192Cbc),
            ("aes192", CipherAlgorithm::Aes192Cbc),
            ("aes-256-cbc", CipherAlgorithm::Aes256Cbc),
            ("aes256", CipherAlgorithm::Aes256Cbc),
            ("aes-128-ctr", CipherAlgorithm::Aes128Ctr),
            ("aes-192-ctr", CipherAlgorithm::Aes192Ctr),
            ("aes-256-ctr", CipherAlgorithm::Aes256Ctr),
            ("aes-128-gcm", CipherAlgorithm::Aes128Gcm),
            ("id-aes128-gcm", CipherAlgorithm::Aes128Gcm),
            ("aes-192-gcm", CipherAlgorithm::Aes192Gcm),
            ("id-aes192-gcm", CipherAlgorithm::Aes192Gcm),
            ("aes-256-gcm", CipherAlgorithm::Aes256Gcm),
            ("id-aes256-gcm", CipherAlgorithm::Aes256Gcm),
            ("chacha20-poly1305", CipherAlgorithm::ChaCha20Poly1305),
            ("aes128-wrap", CipherAlgorithm::Aes128Wrap),
            ("id-aes128-wrap", CipherAlgorithm::Aes128Wrap),
            ("aes-128-wrap", CipherAlgorithm::Aes128Wrap),
            ("aes192-wrap", CipherAlgorithm::Aes192Wrap),
            ("id-aes192-wrap", CipherAlgorithm::Aes192Wrap),
            ("aes-192-wrap", CipherAlgorithm::Aes192Wrap),
            ("aes256-wrap", CipherAlgorithm::Aes256Wrap),
            ("id-aes256-wrap", CipherAlgorithm::Aes256Wrap),
            ("aes-256-wrap", CipherAlgorithm::Aes256Wrap),
        ];
        NAMES
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, a)| *a)
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Aes128Cbc => "aes-128-cbc",
            Self::Aes192Cbc => "aes-192-cbc",
            Self::Aes256Cbc => "aes-256-cbc",
            Self::Aes128Ctr => "aes-128-ctr",
            Self::Aes192Ctr => "aes-192-ctr",
            Self::Aes256Ctr => "aes-256-ctr",
            Self::Aes128Gcm => "aes-128-gcm",
            Self::Aes192Gcm => "aes-192-gcm",
            Self::Aes256Gcm => "aes-256-gcm",
            Self::ChaCha20Poly1305 => "chacha20-poly1305",
            Self::Aes128Wrap => "id-aes128-wrap",
            Self::Aes192Wrap => "id-aes192-wrap",
            Self::Aes256Wrap => "id-aes256-wrap",
        }
    }

    pub fn key_len(self) -> usize {
        match self {
            Self::Aes128Cbc | Self::Aes128Ctr | Self::Aes128Gcm | Self::Aes128Wrap => 16,
            Self::Aes192Cbc | Self::Aes192Ctr | Self::Aes192Gcm | Self::Aes192Wrap => 24,
            _ => 32,
        }
    }

    /// Default IV length (`getCipherInfo().ivLength`).
    pub fn iv_len(self) -> usize {
        match self {
            Self::Aes128Gcm | Self::Aes192Gcm | Self::Aes256Gcm | Self::ChaCha20Poly1305 => 12,
            Self::Aes128Wrap | Self::Aes192Wrap | Self::Aes256Wrap => 8,
            _ => 16,
        }
    }

    /// Block size reported by `getCipherInfo()` (1 for stream modes).
    pub fn block_size(self) -> usize {
        match self {
            Self::Aes128Cbc | Self::Aes192Cbc | Self::Aes256Cbc => 16,
            Self::Aes128Wrap | Self::Aes192Wrap | Self::Aes256Wrap => 8,
            _ => 1,
        }
    }

    /// Mode reported by `getCipherInfo()`.
    pub fn mode(self) -> &'static str {
        match self {
            Self::Aes128Cbc | Self::Aes192Cbc | Self::Aes256Cbc => "cbc",
            Self::Aes128Ctr | Self::Aes192Ctr | Self::Aes256Ctr => "ctr",
            Self::Aes128Gcm | Self::Aes192Gcm | Self::Aes256Gcm => "gcm",
            Self::ChaCha20Poly1305 => "stream",
            Self::Aes128Wrap | Self::Aes192Wrap | Self::Aes256Wrap => "wrap",
        }
    }

    pub fn is_aead(self) -> bool {
        matches!(
            self,
            Self::Aes128Gcm | Self::Aes192Gcm | Self::Aes256Gcm | Self::ChaCha20Poly1305
        )
    }

    /// Names reported by `crypto.getCiphers()`.
    pub fn supported_ciphers() -> &'static [&'static str] {
        SUPPORTED_CIPHERS
    }
}

fn invalid_key_len() -> CryptoError {
    CryptoError::new(codes::INVALID_KEYLEN, "Invalid key length")
}

fn keystream_exhausted() -> CryptoError {
    CryptoError::new(codes::CIPHER_ERROR, "Cipher keystream exhausted")
}

/// Encrypts one block in place with a freshly expanded AES key.
fn aes_encrypt_block(key: &[u8], block: &mut [u8; 16]) -> Result<()> {
    let mut b = aes::Block::from(*block);
    match key.len() {
        16 => aes::Aes128::new_from_slice(key)
            .map_err(|_| invalid_key_len())?
            .encrypt_block(&mut b),
        24 => aes::Aes192::new_from_slice(key)
            .map_err(|_| invalid_key_len())?
            .encrypt_block(&mut b),
        32 => aes::Aes256::new_from_slice(key)
            .map_err(|_| invalid_key_len())?
            .encrypt_block(&mut b),
        _ => return Err(invalid_key_len()),
    }
    block.copy_from_slice(&b);
    b.as_mut_slice().zeroize();
    Ok(())
}

macro_rules! aes_ctr_enum {
    ($name:ident, $flavor:ident) => {
        enum $name {
            A128(ctr::$flavor<aes::Aes128>),
            A192(ctr::$flavor<aes::Aes192>),
            A256(ctr::$flavor<aes::Aes256>),
        }
        impl $name {
            fn new(key: &[u8], iv: &[u8; 16]) -> Result<Self> {
                let bad = |_| invalid_key_len();
                Ok(match key.len() {
                    16 => Self::A128(ctr::$flavor::new_from_slices(key, iv).map_err(bad)?),
                    24 => Self::A192(ctr::$flavor::new_from_slices(key, iv).map_err(bad)?),
                    32 => Self::A256(ctr::$flavor::new_from_slices(key, iv).map_err(bad)?),
                    _ => return Err(invalid_key_len()),
                })
            }
            fn apply(&mut self, buf: &mut [u8]) -> Result<()> {
                match self {
                    Self::A128(c) => c.try_apply_keystream(buf),
                    Self::A192(c) => c.try_apply_keystream(buf),
                    Self::A256(c) => c.try_apply_keystream(buf),
                }
                .map_err(|_| keystream_exhausted())
            }
        }
    };
}
aes_ctr_enum!(AesCtr128, Ctr128BE);
aes_ctr_enum!(AesCtr32, Ctr32BE);

enum CbcCore {
    E128(cbc::Encryptor<aes::Aes128>),
    E192(cbc::Encryptor<aes::Aes192>),
    E256(cbc::Encryptor<aes::Aes256>),
    D128(cbc::Decryptor<aes::Aes128>),
    D192(cbc::Decryptor<aes::Aes192>),
    D256(cbc::Decryptor<aes::Aes256>),
}

impl CbcCore {
    fn new(key: &[u8], iv: &[u8], encrypt: bool) -> Result<Self> {
        let bad = |_| invalid_key_len();
        Ok(match (key.len(), encrypt) {
            (16, true) => Self::E128(cbc::Encryptor::new_from_slices(key, iv).map_err(bad)?),
            (24, true) => Self::E192(cbc::Encryptor::new_from_slices(key, iv).map_err(bad)?),
            (32, true) => Self::E256(cbc::Encryptor::new_from_slices(key, iv).map_err(bad)?),
            (16, false) => Self::D128(cbc::Decryptor::new_from_slices(key, iv).map_err(bad)?),
            (24, false) => Self::D192(cbc::Decryptor::new_from_slices(key, iv).map_err(bad)?),
            (32, false) => Self::D256(cbc::Decryptor::new_from_slices(key, iv).map_err(bad)?),
            _ => return Err(invalid_key_len()),
        })
    }

    /// Processes whole blocks in place; `data.len()` must be a multiple of 16.
    fn process(&mut self, data: &mut [u8]) {
        let (blocks, rest) = aes::Block::slice_as_chunks_mut(data);
        debug_assert!(rest.is_empty());
        match self {
            Self::E128(c) => c.encrypt_blocks(blocks),
            Self::E192(c) => c.encrypt_blocks(blocks),
            Self::E256(c) => c.encrypt_blocks(blocks),
            Self::D128(c) => c.decrypt_blocks(blocks),
            Self::D192(c) => c.decrypt_blocks(blocks),
            Self::D256(c) => c.decrypt_blocks(blocks),
        }
    }
}

struct Cbc {
    core: CbcCore,
    /// Pending bytes; up to one held-back full block when decrypting with padding.
    buf: [u8; 16],
    buf_len: usize,
    padding: bool,
}

impl Drop for Cbc {
    fn drop(&mut self) {
        self.buf.zeroize();
    }
}

impl Cbc {
    fn update(&mut self, data: &[u8], encrypt: bool) -> Vec<u8> {
        let total = self.buf_len + data.len();
        let mut emit = total - total % 16;
        // With padding, decryption keeps the last full block for `final`.
        if !encrypt && self.padding && emit == total && emit > 0 {
            emit -= 16;
        }
        let mut out = Vec::with_capacity(emit);
        let from_buf = self.buf_len.min(emit);
        out.extend_from_slice(&self.buf[..from_buf]);
        out.extend_from_slice(&data[..emit - from_buf]);
        self.core.process(&mut out);
        // Remaining bytes (at most 16) become the new pending buffer.
        let mut pending = [0u8; 16];
        let mut len = 0;
        for &byte in self.buf[from_buf..self.buf_len]
            .iter()
            .chain(&data[emit - from_buf..])
        {
            pending[len] = byte;
            len += 1;
        }
        self.buf = pending;
        self.buf_len = len;
        pending.zeroize();
        out
    }

    fn finish(&mut self, encrypt: bool) -> Result<Vec<u8>> {
        if encrypt {
            if !self.padding {
                if self.buf_len != 0 {
                    return err(codes::WRONG_FINAL_BLOCK_LENGTH, "wrong final block length");
                }
                return Ok(Vec::new());
            }
            let pad = (16 - self.buf_len) as u8;
            let mut out = self.buf.to_vec();
            out[self.buf_len..].fill(pad);
            self.core.process(&mut out);
            return Ok(out);
        }
        if !self.padding {
            if self.buf_len != 0 {
                return err(codes::WRONG_FINAL_BLOCK_LENGTH, "wrong final block length");
            }
            return Ok(Vec::new());
        }
        if self.buf_len != 16 {
            return err(codes::WRONG_FINAL_BLOCK_LENGTH, "wrong final block length");
        }
        let mut block = self.buf;
        self.core.process(&mut block);
        let result = pkcs7_unpadded_len(&block).map(|n| block[..n].to_vec());
        block.zeroize();
        result.ok_or_else(|| CryptoError::new(codes::BAD_DECRYPT, "bad decrypt"))
    }
}

/// Constant-time PKCS#7 check of one final block; returns the payload length.
fn pkcs7_unpadded_len(block: &[u8; 16]) -> Option<usize> {
    let pad = u32::from(block[15]);
    // bad != 0 if pad == 0 or pad > 16.
    let mut bad = (pad.wrapping_sub(1) >> 31) | (16u32.wrapping_sub(pad) >> 31);
    for (i, &b) in block.iter().enumerate() {
        // in_pad = 1 if i >= 16 - pad, i.e. (15 - i) < pad.
        let in_pad = ((15 - i as u32).wrapping_sub(pad) >> 31) & 1;
        let diff = u32::from(b) ^ pad;
        let nonzero = (diff | diff.wrapping_neg()) >> 31;
        bad |= in_pad & nonzero;
    }
    if black_box(bad) == 0 {
        Some(16 - pad as usize)
    } else {
        None
    }
}

// --- GHASH (NIST SP 800-38D) -----------------------------------------------

/// Carry-less 64x64 multiply, low 64 bits, constant time (BearSSL `bmul64`):
/// operands are split into four bit-interleaved masks so integer-multiply
/// carries land only in masked-out "holes".
#[inline(always)]
fn bmul64(x: u64, y: u64) -> u64 {
    const M0: u64 = 0x1111_1111_1111_1111;
    const M1: u64 = 0x2222_2222_2222_2222;
    const M2: u64 = 0x4444_4444_4444_4444;
    const M3: u64 = 0x8888_8888_8888_8888;
    let (x0, x1, x2, x3) = (x & M0, x & M1, x & M2, x & M3);
    let (y0, y1, y2, y3) = (y & M0, y & M1, y & M2, y & M3);
    let m = u64::wrapping_mul;
    let z0 = m(x0, y0) ^ m(x1, y3) ^ m(x2, y2) ^ m(x3, y1);
    let z1 = m(x0, y1) ^ m(x1, y0) ^ m(x2, y3) ^ m(x3, y2);
    let z2 = m(x0, y2) ^ m(x1, y1) ^ m(x2, y0) ^ m(x3, y3);
    let z3 = m(x0, y3) ^ m(x1, y2) ^ m(x2, y1) ^ m(x3, y0);
    (z0 & M0) | (z1 & M1) | (z2 & M2) | (z3 & M3)
}

/// `(y1:y0) · (h1:h0)` in GF(2^128) with GCM's bit order, portable and
/// constant time (BearSSL `ghash_ctmul64`). Each operand is the block read
/// as a big-endian u128 split into high (`*1`) and low (`*0`) halves.
fn gf128_mul_soft(y0: u64, y1: u64, h0: u64, h1: u64) -> (u64, u64) {
    let (h0r, h1r) = (h0.reverse_bits(), h1.reverse_bits());
    let (y0r, y1r) = (y0.reverse_bits(), y1.reverse_bits());
    // Karatsuba over the low halves, and over bit-reversed operands for
    // the high halves of the 128x128 carry-less product.
    let z0 = bmul64(y0, h0);
    let z1 = bmul64(y1, h1);
    let mut z2 = bmul64(y0 ^ y1, h0 ^ h1);
    let mut z0h = bmul64(y0r, h0r);
    let mut z1h = bmul64(y1r, h1r);
    let mut z2h = bmul64(y0r ^ y1r, h0r ^ h1r);
    z2 ^= z0 ^ z1;
    z2h ^= z0h ^ z1h;
    z0h = z0h.reverse_bits() >> 1;
    z1h = z1h.reverse_bits() >> 1;
    z2h = z2h.reverse_bits() >> 1;
    let mut v0 = z0;
    let mut v1 = z0h ^ z2;
    let mut v2 = z1 ^ z2h;
    let mut v3 = z1h;
    // Shift left by one (GCM's reflected bit order), then reduce modulo
    // x^128 + x^7 + x^2 + x + 1.
    v3 = (v3 << 1) | (v2 >> 63);
    v2 = (v2 << 1) | (v1 >> 63);
    v1 = (v1 << 1) | (v0 >> 63);
    v0 <<= 1;
    v2 ^= v0 ^ (v0 >> 1) ^ (v0 >> 2) ^ (v0 >> 7);
    v1 ^= (v0 << 63) ^ (v0 << 62) ^ (v0 << 57);
    v3 ^= v1 ^ (v1 >> 1) ^ (v1 >> 2) ^ (v1 >> 7);
    v2 ^= (v1 << 63) ^ (v1 << 62) ^ (v1 << 57);
    (v2, v3)
}

/// Splits a 16-byte block into big-endian (low, high) halves.
#[inline(always)]
fn be_halves(b: &[u8]) -> (u64, u64) {
    let hi = u64::from_be_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]);
    let lo = u64::from_be_bytes([b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]]);
    (lo, hi)
}

/// Hardware GHASH with PCLMULQDQ (constant time). The multiply is the
/// shift-and-reduce `gfmul` from Intel's "Carry-Less Multiplication and Its
/// Usage for Computing the GCM Mode" white paper, on blocks loaded as
/// big-endian 128-bit integers.
#[cfg(target_arch = "x86_64")]
mod clmul {
    use core::arch::x86_64::*;

    pub(super) fn available() -> bool {
        std::arch::is_x86_feature_detected!("pclmulqdq")
    }

    #[inline]
    #[target_feature(enable = "pclmulqdq,sse2")]
    fn gfmul(a: __m128i, b: __m128i) -> __m128i {
        let mut t3 = _mm_clmulepi64_si128(a, b, 0x00);
        let mut t4 = _mm_clmulepi64_si128(a, b, 0x10);
        let mut t5 = _mm_clmulepi64_si128(a, b, 0x01);
        let mut t6 = _mm_clmulepi64_si128(a, b, 0x11);
        t4 = _mm_xor_si128(t4, t5);
        t5 = _mm_slli_si128(t4, 8);
        t4 = _mm_srli_si128(t4, 8);
        t3 = _mm_xor_si128(t3, t5);
        t6 = _mm_xor_si128(t6, t4);
        // Shift the 256-bit product left by one bit.
        let mut t7 = _mm_srli_epi32(t3, 31);
        let mut t8 = _mm_srli_epi32(t6, 31);
        t3 = _mm_slli_epi32(t3, 1);
        t6 = _mm_slli_epi32(t6, 1);
        let mut t9 = _mm_srli_si128(t7, 12);
        t8 = _mm_slli_si128(t8, 4);
        t7 = _mm_slli_si128(t7, 4);
        t3 = _mm_or_si128(t3, t7);
        t6 = _mm_or_si128(t6, t8);
        t6 = _mm_or_si128(t6, t9);
        // Reduce modulo x^128 + x^7 + x^2 + x + 1.
        t7 = _mm_slli_epi32(t3, 31);
        t8 = _mm_slli_epi32(t3, 30);
        t9 = _mm_slli_epi32(t3, 25);
        t7 = _mm_xor_si128(t7, t8);
        t7 = _mm_xor_si128(t7, t9);
        t8 = _mm_srli_si128(t7, 4);
        t7 = _mm_slli_si128(t7, 12);
        t3 = _mm_xor_si128(t3, t7);
        let mut t2 = _mm_srli_epi32(t3, 1);
        t4 = _mm_srli_epi32(t3, 2);
        t5 = _mm_srli_epi32(t3, 7);
        t2 = _mm_xor_si128(t2, t4);
        t2 = _mm_xor_si128(t2, t5);
        t2 = _mm_xor_si128(t2, t8);
        t3 = _mm_xor_si128(t3, t2);
        _mm_xor_si128(t6, t3)
    }

    #[inline]
    #[target_feature(enable = "sse2")]
    fn pack(lo: u64, hi: u64) -> __m128i {
        _mm_set_epi64x(hi as i64, lo as i64)
    }

    #[inline]
    #[target_feature(enable = "sse2")]
    fn unpack(v: __m128i) -> (u64, u64) {
        (
            _mm_cvtsi128_si64(v) as u64,
            _mm_cvtsi128_si64(_mm_unpackhi_epi64(v, v)) as u64,
        )
    }

    /// Absorbs whole 16-byte blocks into `y`.
    #[target_feature(enable = "pclmulqdq,sse2")]
    pub(super) fn blocks(y: &mut (u64, u64), h: (u64, u64), data: &[u8]) {
        let hv = pack(h.0, h.1);
        let mut yv = pack(y.0, y.1);
        for b in data.chunks_exact(16) {
            let (lo, hi) = super::be_halves(b);
            yv = gfmul(_mm_xor_si128(yv, pack(lo, hi)), hv);
        }
        *y = unpack(yv);
    }

    /// One multiplication, for tests against the portable path.
    #[cfg(test)]
    #[target_feature(enable = "pclmulqdq,sse2")]
    pub(super) fn mul(y: (u64, u64), h: (u64, u64)) -> (u64, u64) {
        unpack(gfmul(pack(y.0, y.1), pack(h.0, h.1)))
    }
}

/// Streaming GHASH: hardware carry-less multiply when the CPU has it, else
/// the portable constant-time multiply.
struct GHash {
    /// H as big-endian (low, high) halves.
    h: (u64, u64),
    /// Running hash as big-endian (low, high) halves.
    y: (u64, u64),
    buf: [u8; 16],
    buf_len: usize,
    clmul: bool,
}

impl GHash {
    fn new(h: &[u8; 16]) -> Self {
        Self {
            h: be_halves(h),
            y: (0, 0),
            buf: [0; 16],
            buf_len: 0,
            #[cfg(target_arch = "x86_64")]
            clmul: clmul::available(),
            #[cfg(not(target_arch = "x86_64"))]
            clmul: false,
        }
    }

    /// Absorbs whole blocks; `data.len()` must be a multiple of 16.
    fn blocks(&mut self, data: &[u8]) {
        debug_assert_eq!(data.len() % 16, 0);
        #[cfg(target_arch = "x86_64")]
        if self.clmul {
            // SAFETY: `clmul` is set only when the CPU reports PCLMULQDQ;
            // SSE2 is part of the x86_64 baseline.
            unsafe { clmul::blocks(&mut self.y, self.h, data) };
            return;
        }
        for b in data.chunks_exact(16) {
            let (lo, hi) = be_halves(b);
            self.y = gf128_mul_soft(self.y.0 ^ lo, self.y.1 ^ hi, self.h.0, self.h.1);
        }
    }

    fn update(&mut self, mut data: &[u8]) {
        if self.buf_len > 0 {
            let take = (16 - self.buf_len).min(data.len());
            self.buf[self.buf_len..self.buf_len + take].copy_from_slice(&data[..take]);
            self.buf_len += take;
            data = &data[take..];
            if self.buf_len < 16 {
                return;
            }
            let b = self.buf;
            self.blocks(&b);
            self.buf_len = 0;
        }
        let whole = data.len() - data.len() % 16;
        self.blocks(&data[..whole]);
        let rest = &data[whole..];
        self.buf[..rest.len()].copy_from_slice(rest);
        self.buf_len = rest.len();
    }

    /// Zero-pads any partial block (between AAD and ciphertext, and at the end).
    fn pad(&mut self) {
        if self.buf_len > 0 {
            let mut b = self.buf;
            b[self.buf_len..].fill(0);
            self.blocks(&b);
            self.buf_len = 0;
        }
    }

    fn output(&self) -> [u8; 16] {
        let mut out = [0u8; 16];
        out[..8].copy_from_slice(&self.y.1.to_be_bytes());
        out[8..].copy_from_slice(&self.y.0.to_be_bytes());
        out
    }
}

impl Drop for GHash {
    fn drop(&mut self) {
        for w in [&mut self.h.0, &mut self.h.1, &mut self.y.0, &mut self.y.1] {
            w.zeroize();
        }
        self.buf.zeroize();
    }
}

/// Streaming AES-GCM: `ctr` keystream from the `ctr` crate, local GHASH.
struct Gcm {
    ctr: AesCtr32,
    ghash: GHash,
    ek_j0: [u8; 16],
    aad_len: u64,
    ct_len: u64,
    in_data: bool,
}

impl Drop for Gcm {
    fn drop(&mut self) {
        self.ek_j0.zeroize();
    }
}

impl Gcm {
    fn new(key: &[u8], iv: &[u8]) -> Result<Self> {
        let mut h = [0u8; 16];
        aes_encrypt_block(key, &mut h)?;
        let ghash = GHash::new(&h);
        let mut j0 = [0u8; 16];
        if iv.len() == 12 {
            j0[..12].copy_from_slice(iv);
            j0[15] = 1;
        } else {
            let mut g = GHash::new(&h);
            g.update(iv);
            g.pad();
            let mut lens = [0u8; 16];
            lens[8..].copy_from_slice(&(iv.len() as u64).wrapping_mul(8).to_be_bytes());
            g.update(&lens);
            j0 = g.output();
        }
        h.zeroize();
        let mut ek_j0 = j0;
        aes_encrypt_block(key, &mut ek_j0)?;
        let mut ctr0 = j0;
        let c = u32::from_be_bytes([j0[12], j0[13], j0[14], j0[15]]).wrapping_add(1);
        ctr0[12..].copy_from_slice(&c.to_be_bytes());
        let ctr = AesCtr32::new(key, &ctr0)?;
        Ok(Self {
            ctr,
            ghash,
            ek_j0,
            aad_len: 0,
            ct_len: 0,
            in_data: false,
        })
    }

    fn aad(&mut self, aad: &[u8]) {
        self.ghash.update(aad);
        self.aad_len = self.aad_len.wrapping_add(aad.len() as u64);
    }

    fn start_data(&mut self) {
        if !self.in_data {
            self.ghash.pad();
            self.in_data = true;
        }
    }

    fn update(&mut self, data: &[u8], encrypt: bool) -> Result<Vec<u8>> {
        self.start_data();
        let mut out = data.to_vec();
        self.ctr.apply(&mut out)?;
        self.ghash.update(if encrypt { &out } else { data });
        self.ct_len = self.ct_len.wrapping_add(data.len() as u64);
        Ok(out)
    }

    fn tag(&mut self) -> [u8; 16] {
        self.start_data();
        self.ghash.pad();
        let mut lens = [0u8; 16];
        lens[..8].copy_from_slice(&self.aad_len.wrapping_mul(8).to_be_bytes());
        lens[8..].copy_from_slice(&self.ct_len.wrapping_mul(8).to_be_bytes());
        self.ghash.update(&lens);
        let mut tag = self.ghash.output();
        for (t, e) in tag.iter_mut().zip(self.ek_j0) {
            *t ^= e;
        }
        tag
    }
}

// --- ChaCha20 and Poly1305 (RFC 8439) --------------------------------------

struct ChaCha20 {
    state: [u32; 16],
    keystream: [u8; 64],
    pos: usize,
    blocks_left: u64,
}

impl ChaCha20 {
    fn new(key: &[u8; 32], nonce: &[u8; 12], counter: u32) -> Self {
        let mut state = [0u32; 16];
        state[..4].copy_from_slice(&[0x6170_7865, 0x3320_646e, 0x7962_2d32, 0x6b20_6574]);
        for (s, c) in state[4..12].iter_mut().zip(key.chunks_exact(4)) {
            *s = u32::from_le_bytes([c[0], c[1], c[2], c[3]]);
        }
        state[12] = counter;
        for (s, c) in state[13..].iter_mut().zip(nonce.chunks_exact(4)) {
            *s = u32::from_le_bytes([c[0], c[1], c[2], c[3]]);
        }
        Self {
            state,
            keystream: [0; 64],
            pos: 64,
            blocks_left: (1u64 << 32) - u64::from(counter),
        }
    }

    fn block(&self, out: &mut [u8; 64]) {
        Self::block_of(&self.state, out);
    }

    fn block_of(state: &[u32; 16], out: &mut [u8; 64]) {
        let mut x = *state;
        macro_rules! qr {
            ($a:expr, $b:expr, $c:expr, $d:expr) => {
                x[$a] = x[$a].wrapping_add(x[$b]);
                x[$d] = (x[$d] ^ x[$a]).rotate_left(16);
                x[$c] = x[$c].wrapping_add(x[$d]);
                x[$b] = (x[$b] ^ x[$c]).rotate_left(12);
                x[$a] = x[$a].wrapping_add(x[$b]);
                x[$d] = (x[$d] ^ x[$a]).rotate_left(8);
                x[$c] = x[$c].wrapping_add(x[$d]);
                x[$b] = (x[$b] ^ x[$c]).rotate_left(7);
            };
        }
        for _ in 0..10 {
            qr!(0, 4, 8, 12);
            qr!(1, 5, 9, 13);
            qr!(2, 6, 10, 14);
            qr!(3, 7, 11, 15);
            qr!(0, 5, 10, 15);
            qr!(1, 6, 11, 12);
            qr!(2, 7, 8, 13);
            qr!(3, 4, 9, 14);
        }
        for ((o, x), s) in out.chunks_exact_mut(4).zip(x.iter()).zip(state.iter()) {
            o.copy_from_slice(&x.wrapping_add(*s).to_le_bytes());
        }
    }

    fn apply(&mut self, data: &mut [u8]) -> Result<()> {
        let mut i = 0;
        while i < data.len() {
            if self.pos == 64 {
                if self.blocks_left == 0 {
                    return Err(keystream_exhausted());
                }
                Self::block_of(&self.state, &mut self.keystream);
                self.state[12] = self.state[12].wrapping_add(1);
                self.blocks_left -= 1;
                self.pos = 0;
            }
            let n = (64 - self.pos).min(data.len() - i);
            for (d, k) in data[i..i + n].iter_mut().zip(&self.keystream[self.pos..]) {
                *d ^= k;
            }
            self.pos += n;
            i += n;
        }
        Ok(())
    }
}

impl Drop for ChaCha20 {
    fn drop(&mut self) {
        self.state.zeroize();
        self.keystream.zeroize();
    }
}

/// Poly1305 one-time authenticator, 44/44/42-bit limbs (poly1305-donna-64).
struct Poly1305 {
    r: [u64; 3],
    pad: [u64; 2],
    h: [u64; 3],
    buf: [u8; 16],
    buf_len: usize,
}

const MASK44: u64 = 0xfff_ffff_ffff;
const MASK42: u64 = 0x3ff_ffff_ffff;

impl Poly1305 {
    fn new(key: &[u8; 32]) -> Self {
        let le = |b: &[u8]| u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]);
        let (t0, t1) = (le(&key[0..8]), le(&key[8..16]));
        Self {
            // Clamp r per RFC 8439 section 2.5.
            r: [
                t0 & 0xffc_0fff_ffff,
                ((t0 >> 44) | (t1 << 20)) & 0xfff_ffc0_ffff,
                (t1 >> 24) & 0x00f_ffff_fc0f,
            ],
            pad: [le(&key[16..24]), le(&key[24..32])],
            h: [0; 3],
            buf: [0; 16],
            buf_len: 0,
        }
    }

    fn block(&mut self, m: &[u8; 16], hibit: u64) {
        let [r0, r1, r2] = self.r;
        let (s1, s2) = (r1 * (5 << 2), r2 * (5 << 2));
        let t0 = u64::from_le_bytes([m[0], m[1], m[2], m[3], m[4], m[5], m[6], m[7]]);
        let t1 = u64::from_le_bytes([m[8], m[9], m[10], m[11], m[12], m[13], m[14], m[15]]);
        let mut h0 = self.h[0] + (t0 & MASK44);
        let mut h1 = self.h[1] + (((t0 >> 44) | (t1 << 20)) & MASK44);
        let mut h2 = self.h[2] + (((t1 >> 24) & MASK42) | hibit);
        let w = |a: u64, b: u64| u128::from(a) * u128::from(b);
        let d0 = w(h0, r0) + w(h1, s2) + w(h2, s1);
        let mut d1 = w(h0, r1) + w(h1, r0) + w(h2, s2);
        let mut d2 = w(h0, r2) + w(h1, r1) + w(h2, r0);
        let mut c = (d0 >> 44) as u64;
        h0 = d0 as u64 & MASK44;
        d1 += u128::from(c);
        c = (d1 >> 44) as u64;
        h1 = d1 as u64 & MASK44;
        d2 += u128::from(c);
        c = (d2 >> 42) as u64;
        h2 = d2 as u64 & MASK42;
        h0 += c * 5;
        c = h0 >> 44;
        h0 &= MASK44;
        h1 += c;
        self.h = [h0, h1, h2];
    }

    fn update(&mut self, mut data: &[u8]) {
        if self.buf_len > 0 {
            let take = (16 - self.buf_len).min(data.len());
            self.buf[self.buf_len..self.buf_len + take].copy_from_slice(&data[..take]);
            self.buf_len += take;
            data = &data[take..];
            if self.buf_len < 16 {
                return;
            }
            let b = self.buf;
            self.block(&b, 1 << 40);
            self.buf_len = 0;
        }
        let mut blocks = data.chunks_exact(16);
        for b in &mut blocks {
            self.block(b.try_into().unwrap_or(&[0; 16]), 1 << 40);
        }
        let rest = blocks.remainder();
        self.buf[..rest.len()].copy_from_slice(rest);
        self.buf_len = rest.len();
    }

    /// AEAD construction: zero-pads the message to a 16-byte boundary.
    fn pad16(&mut self) {
        if self.buf_len > 0 {
            let mut b = self.buf;
            b[self.buf_len..].fill(0);
            self.block(&b, 1 << 40);
            self.buf_len = 0;
        }
    }

    fn finish(&mut self) -> [u8; 16] {
        if self.buf_len > 0 {
            let mut b = [0u8; 16];
            b[..self.buf_len].copy_from_slice(&self.buf[..self.buf_len]);
            b[self.buf_len] = 1;
            self.block(&b, 0);
            self.buf_len = 0;
        }
        let [mut h0, mut h1, mut h2] = self.h;
        let mut c = h1 >> 44;
        h1 &= MASK44;
        h2 += c;
        c = h2 >> 42;
        h2 &= MASK42;
        h0 += c * 5;
        c = h0 >> 44;
        h0 &= MASK44;
        h1 += c;
        c = h1 >> 44;
        h1 &= MASK44;
        h2 += c;
        c = h2 >> 42;
        h2 &= MASK42;
        h0 += c * 5;
        c = h0 >> 44;
        h0 &= MASK44;
        h1 += c;
        // g = h + 5 - 2^130; select g when h >= p, in constant time.
        let mut g0 = h0 + 5;
        c = g0 >> 44;
        g0 &= MASK44;
        let mut g1 = h1 + c;
        c = g1 >> 44;
        g1 &= MASK44;
        let mut g2 = (h2 + c).wrapping_sub(1 << 42);
        let mask = (g2 >> 63).wrapping_sub(1);
        g0 &= mask;
        g1 &= mask;
        g2 &= mask;
        let keep = !mask;
        h0 = (h0 & keep) | g0;
        h1 = (h1 & keep) | g1;
        h2 = (h2 & keep) | g2;
        // h += s (mod 2^128)
        let [t0, t1] = self.pad;
        h0 += t0 & MASK44;
        c = h0 >> 44;
        h0 &= MASK44;
        h1 += (((t0 >> 44) | (t1 << 20)) & MASK44) + c;
        c = h1 >> 44;
        h1 &= MASK44;
        h2 += ((t1 >> 24) & MASK42) + c;
        h2 &= MASK42;
        let lo = h0 | (h1 << 44);
        let hi = (h1 >> 20) | (h2 << 24);
        let mut out = [0u8; 16];
        out[..8].copy_from_slice(&lo.to_le_bytes());
        out[8..].copy_from_slice(&hi.to_le_bytes());
        out
    }
}

impl Drop for Poly1305 {
    fn drop(&mut self) {
        self.r.zeroize();
        self.pad.zeroize();
        self.h.zeroize();
        self.buf.zeroize();
    }
}

struct ChaChaPoly {
    chacha: ChaCha20,
    poly: Poly1305,
    aad_len: u64,
    ct_len: u64,
    in_data: bool,
}

impl ChaChaPoly {
    fn new(key: &[u8], nonce: &[u8]) -> Result<Self> {
        let key: &[u8; 32] = key.try_into().map_err(|_| invalid_key_len())?;
        let nonce: &[u8; 12] = nonce
            .try_into()
            .map_err(|_| CryptoError::new(codes::INVALID_IV, "Invalid initialization vector"))?;
        let mut block0 = Zeroizing::new([0u8; 64]);
        ChaCha20::new(key, nonce, 0).block(&mut block0);
        let mut poly_key = Zeroizing::new([0u8; 32]);
        poly_key.copy_from_slice(&block0[..32]);
        Ok(Self {
            chacha: ChaCha20::new(key, nonce, 1),
            poly: Poly1305::new(&poly_key),
            aad_len: 0,
            ct_len: 0,
            in_data: false,
        })
    }

    fn aad(&mut self, aad: &[u8]) {
        self.poly.update(aad);
        self.aad_len = self.aad_len.wrapping_add(aad.len() as u64);
    }

    fn start_data(&mut self) {
        if !self.in_data {
            self.poly.pad16();
            self.in_data = true;
        }
    }

    fn update(&mut self, data: &[u8], encrypt: bool) -> Result<Vec<u8>> {
        self.start_data();
        let mut out = data.to_vec();
        self.chacha.apply(&mut out)?;
        self.poly.update(if encrypt { &out } else { data });
        self.ct_len = self.ct_len.wrapping_add(data.len() as u64);
        Ok(out)
    }

    fn tag(&mut self) -> [u8; 16] {
        self.start_data();
        self.poly.pad16();
        let mut lens = [0u8; 16];
        lens[..8].copy_from_slice(&self.aad_len.to_le_bytes());
        lens[8..].copy_from_slice(&self.ct_len.to_le_bytes());
        self.poly.update(&lens);
        self.poly.finish()
    }
}

/// RFC 3394 AES Key Wrap (`aes{128,192,256}-wrap` / `id-aes*-wrap`).
enum AesKey {
    A128(aes::Aes128),
    A192(aes::Aes192),
    A256(aes::Aes256),
}

impl AesKey {
    fn new(key: &[u8]) -> Result<Self> {
        let bad = |_| invalid_key_len();
        match key.len() {
            16 => Ok(Self::A128(aes::Aes128::new_from_slice(key).map_err(bad)?)),
            24 => Ok(Self::A192(aes::Aes192::new_from_slice(key).map_err(bad)?)),
            32 => Ok(Self::A256(aes::Aes256::new_from_slice(key).map_err(bad)?)),
            _ => Err(invalid_key_len()),
        }
    }

    fn encrypt_block(&self, block: &mut aes::Block) {
        match self {
            Self::A128(c) => c.encrypt_block(block),
            Self::A192(c) => c.encrypt_block(block),
            Self::A256(c) => c.encrypt_block(block),
        }
    }

    fn decrypt_block(&self, block: &mut aes::Block) {
        match self {
            Self::A128(c) => c.decrypt_block(block),
            Self::A192(c) => c.decrypt_block(block),
            Self::A256(c) => c.decrypt_block(block),
        }
    }
}

struct AesKw {
    cipher: AesKey,
    iv: [u8; 8],
}

impl Drop for AesKw {
    fn drop(&mut self) {
        self.iv.zeroize();
    }
}

impl AesKw {
    fn new(key: &[u8], iv: &[u8]) -> Result<Self> {
        let iv_arr: [u8; 8] = if iv.is_empty() {
            [0xa6; 8]
        } else {
            iv.try_into()
                .map_err(|_| CryptoError::new(codes::INVALID_IV, "Invalid initialization vector"))?
        };
        Ok(Self {
            cipher: AesKey::new(key)?,
            iv: iv_arr,
        })
    }

    fn update(&self, data: &[u8], encrypt: bool) -> Result<Vec<u8>> {
        if data.is_empty() {
            return Ok(Vec::new());
        }
        if encrypt {
            if data.len() < 16 || data.len() % 8 != 0 {
                return err(codes::CIPHER_ERROR, "Invalid AES key wrap input length");
            }
            let n = data.len() / 8;
            let mut out = vec![0u8; data.len() + 8];
            let mut a = self.iv;
            out[8..].copy_from_slice(data);
            let mut b = aes::Block::default();
            for j in 0..6u64 {
                for i in 1..=n {
                    b[..8].copy_from_slice(&a);
                    b[8..].copy_from_slice(&out[i * 8..(i + 1) * 8]);
                    self.cipher.encrypt_block(&mut b);
                    let t = (n as u64) * j + (i as u64);
                    let t_bytes = t.to_be_bytes();
                    for k in 0..8 {
                        a[k] = b[k] ^ t_bytes[k];
                    }
                    out[i * 8..(i + 1) * 8].copy_from_slice(&b[8..]);
                }
            }
            b.as_mut_slice().zeroize();
            out[..8].copy_from_slice(&a);
            a.zeroize();
            Ok(out)
        } else {
            if data.len() < 24 || data.len() % 8 != 0 {
                return err(codes::CIPHER_ERROR, "Invalid AES key unwrap input length");
            }
            let n = data.len() / 8 - 1;
            let mut a = [0u8; 8];
            a.copy_from_slice(&data[..8]);
            let mut r = Zeroizing::new(data[8..].to_vec());
            let mut b = aes::Block::default();
            for j in (0..6u64).rev() {
                for i in (1..=n).rev() {
                    let t = (n as u64) * j + (i as u64);
                    let t_bytes = t.to_be_bytes();
                    for k in 0..8 {
                        b[k] = a[k] ^ t_bytes[k];
                    }
                    b[8..].copy_from_slice(&r[(i - 1) * 8..i * 8]);
                    self.cipher.decrypt_block(&mut b);
                    a.copy_from_slice(&b[..8]);
                    r[(i - 1) * 8..i * 8].copy_from_slice(&b[8..]);
                }
            }
            b.as_mut_slice().zeroize();
            let ok = ct_eq(&a, &self.iv);
            a.zeroize();
            if !ok {
                return err(codes::CIPHER_ERROR, "bad decrypt");
            }
            Ok(std::mem::take(&mut *r))
        }
    }
}

enum CipherMode {
    Cbc(Box<Cbc>),
    Ctr(Box<AesCtr128>),
    Gcm(Box<Gcm>),
    ChaCha(Box<ChaChaPoly>),
    Kw(Box<AesKw>),
}

/// Streaming cipher backing `createCipheriv` / `createDecipheriv`.
pub struct CipherState {
    alg: CipherAlgorithm,
    encrypt: bool,
    mode: CipherMode,
    finished: bool,
    /// AEAD tag length: requested (`authTagLength`) or default 16.
    tag_len: usize,
    tag_len_explicit: bool,
    /// Computed tag after encryption, or the expected tag for decryption.
    tag: [u8; 16],
    tag_set: bool,
}

impl Drop for CipherState {
    fn drop(&mut self) {
        self.tag.zeroize();
    }
}

fn valid_tag_len(alg: CipherAlgorithm, len: usize) -> bool {
    match alg {
        CipherAlgorithm::ChaCha20Poly1305 => (1..=16).contains(&len),
        _ => matches!(len, 4 | 8 | 12..=16),
    }
}

fn invalid_state(op: &str) -> CryptoError {
    CryptoError::new(
        codes::INVALID_STATE,
        format!("Invalid state for operation {op}"),
    )
}

impl CipherState {
    /// `createCipheriv` (`is_encrypt`) or `createDecipheriv`.
    ///
    /// AES-CBC/CTR take a 16-byte IV, ChaCha20-Poly1305 a 12-byte nonce and
    /// AES-GCM any non-empty IV (12 bytes is the standard fast path).
    pub fn new(
        alg: &str,
        key: &[u8],
        iv: &[u8],
        is_encrypt: bool,
        auth_tag_len: Option<usize>,
    ) -> Result<Self> {
        let Some(a) = CipherAlgorithm::from_name(alg) else {
            return err(codes::UNKNOWN_CIPHER, "Unknown cipher");
        };
        if key.len() != a.key_len() {
            return Err(invalid_key_len());
        }
        let bad_iv = || CryptoError::new(codes::INVALID_IV, "Invalid initialization vector");
        let mut tag_len = 16;
        let mut tag_len_explicit = false;
        if a.is_aead() {
            if let Some(n) = auth_tag_len {
                if !valid_tag_len(a, n) {
                    return err(
                        codes::INVALID_AUTH_TAG,
                        format!("Invalid authentication tag length: {n}"),
                    );
                }
                tag_len = n;
                tag_len_explicit = true;
            }
        }
        let mode = match a {
            CipherAlgorithm::Aes128Cbc
            | CipherAlgorithm::Aes192Cbc
            | CipherAlgorithm::Aes256Cbc => {
                if iv.len() != 16 {
                    return Err(bad_iv());
                }
                CipherMode::Cbc(Box::new(Cbc {
                    core: CbcCore::new(key, iv, is_encrypt)?,
                    buf: [0; 16],
                    buf_len: 0,
                    padding: true,
                }))
            }
            CipherAlgorithm::Aes128Ctr
            | CipherAlgorithm::Aes192Ctr
            | CipherAlgorithm::Aes256Ctr => {
                let iv: &[u8; 16] = iv.try_into().map_err(|_| bad_iv())?;
                CipherMode::Ctr(Box::new(AesCtr128::new(key, iv)?))
            }
            CipherAlgorithm::Aes128Gcm
            | CipherAlgorithm::Aes192Gcm
            | CipherAlgorithm::Aes256Gcm => {
                // Bound the IV so its GHASH length block cannot overflow.
                if iv.is_empty() || iv.len() > (1 << 20) {
                    return Err(bad_iv());
                }
                CipherMode::Gcm(Box::new(Gcm::new(key, iv)?))
            }
            CipherAlgorithm::ChaCha20Poly1305 => {
                if iv.len() != 12 {
                    return Err(bad_iv());
                }
                CipherMode::ChaCha(Box::new(ChaChaPoly::new(key, iv)?))
            }
            CipherAlgorithm::Aes128Wrap
            | CipherAlgorithm::Aes192Wrap
            | CipherAlgorithm::Aes256Wrap => {
                CipherMode::Kw(Box::new(AesKw::new(key, iv)?))
            }
        };
        Ok(Self {
            alg: a,
            encrypt: is_encrypt,
            mode,
            finished: false,
            tag_len,
            tag_len_explicit,
            tag: [0; 16],
            tag_set: false,
        })
    }

    pub fn algorithm(&self) -> CipherAlgorithm {
        self.alg
    }

    /// Adds additional authenticated data; only before the first `update`.
    pub fn set_aad(&mut self, aad: &[u8]) -> Result<()> {
        if self.finished {
            return Err(invalid_state("setAAD"));
        }
        match &mut self.mode {
            CipherMode::Gcm(g) if !g.in_data => g.aad(aad),
            CipherMode::ChaCha(c) if !c.in_data => c.aad(aad),
            _ => return Err(invalid_state("setAAD")),
        }
        Ok(())
    }

    /// Sets the expected tag for decryption (once, before `finish`).
    pub fn set_auth_tag(&mut self, tag: &[u8]) -> Result<()> {
        if !self.alg.is_aead() || self.encrypt || self.finished || self.tag_set {
            return Err(invalid_state("setAuthTag"));
        }
        let ok = if self.tag_len_explicit {
            tag.len() == self.tag_len
        } else {
            valid_tag_len(self.alg, tag.len())
        };
        if !ok {
            return err(
                codes::INVALID_AUTH_TAG,
                format!("Invalid authentication tag length: {}", tag.len()),
            );
        }
        self.tag_len = tag.len();
        self.tag[..tag.len()].copy_from_slice(tag);
        self.tag_set = true;
        Ok(())
    }

    /// `setAutoPadding`; only meaningful for CBC.
    pub fn set_auto_padding(&mut self, auto: bool) -> Result<()> {
        if self.finished {
            return Err(invalid_state("setAutoPadding"));
        }
        if let CipherMode::Cbc(c) = &mut self.mode {
            c.padding = auto;
        }
        Ok(())
    }

    pub fn update(&mut self, data: &[u8]) -> Result<Vec<u8>> {
        if self.finished {
            return Err(invalid_state("update"));
        }
        let encrypt = self.encrypt;
        match &mut self.mode {
            CipherMode::Cbc(c) => Ok(c.update(data, encrypt)),
            CipherMode::Ctr(c) => {
                let mut out = data.to_vec();
                c.apply(&mut out)?;
                Ok(out)
            }
            CipherMode::Gcm(g) => g.update(data, encrypt),
            CipherMode::ChaCha(c) => c.update(data, encrypt),
            CipherMode::Kw(kw) => kw.update(data, encrypt),
        }
    }

    /// `final()`: flushes padding and computes or verifies the AEAD tag.
    pub fn finish(&mut self) -> Result<Vec<u8>> {
        if self.finished {
            return Err(invalid_state("final"));
        }
        self.finished = true;
        let encrypt = self.encrypt;
        let mut tag = match &mut self.mode {
            CipherMode::Cbc(c) => return c.finish(encrypt),
            CipherMode::Ctr(_) | CipherMode::Kw(_) => return Ok(Vec::new()),
            CipherMode::Gcm(g) => g.tag(),
            CipherMode::ChaCha(c) => c.tag(),
        };
        let result = if encrypt {
            self.tag = tag;
            Ok(Vec::new())
        } else if self.tag_set && ct_eq(&tag[..self.tag_len], &self.tag[..self.tag_len]) {
            Ok(Vec::new())
        } else {
            err(
                codes::AUTH_FAILED,
                "Unsupported state or unable to authenticate data",
            )
        };
        tag.zeroize();
        result
    }

    /// The tag produced by an AEAD encryption, available after `finish`.
    pub fn get_auth_tag(&self) -> Result<Vec<u8>> {
        if !self.alg.is_aead() || !self.encrypt || !self.finished {
            return Err(invalid_state("getAuthTag"));
        }
        Ok(self.tag[..self.tag_len].to_vec())
    }
}

// ---------------------------------------------------------------------------
// Keys
// ---------------------------------------------------------------------------

const OID_RSA: pkcs8::ObjectIdentifier =
    pkcs8::ObjectIdentifier::new_unwrap("1.2.840.113549.1.1.1");
const OID_RSA_PSS: pkcs8::ObjectIdentifier =
    pkcs8::ObjectIdentifier::new_unwrap("1.2.840.113549.1.1.10");
const OID_EC: pkcs8::ObjectIdentifier = pkcs8::ObjectIdentifier::new_unwrap("1.2.840.10045.2.1");
const OID_P256: pkcs8::ObjectIdentifier =
    pkcs8::ObjectIdentifier::new_unwrap("1.2.840.10045.3.1.7");
const OID_P384: pkcs8::ObjectIdentifier = pkcs8::ObjectIdentifier::new_unwrap("1.3.132.0.34");
const OID_P521: pkcs8::ObjectIdentifier = pkcs8::ObjectIdentifier::new_unwrap("1.3.132.0.35");
const OID_ED25519: pkcs8::ObjectIdentifier = pkcs8::ObjectIdentifier::new_unwrap("1.3.101.112");
const OID_X25519: pkcs8::ObjectIdentifier = pkcs8::ObjectIdentifier::new_unwrap("1.3.101.110");

/// NIST curves supported for `ec` keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Curve {
    P256,
    P384,
    P521,
}

impl Curve {
    /// Accepts OpenSSL (`prime256v1`, `secp384r1`, ...) and JWK (`P-256`) names.
    pub fn from_name(name: &str) -> Option<Self> {
        const NAMES: &[(&str, Curve)] = &[
            ("prime256v1", Curve::P256),
            ("secp256r1", Curve::P256),
            ("P-256", Curve::P256),
            ("secp384r1", Curve::P384),
            ("P-384", Curve::P384),
            ("secp521r1", Curve::P521),
            ("P-521", Curve::P521),
        ];
        NAMES
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, c)| *c)
    }

    /// Node's `asymmetricKeyDetails.namedCurve`.
    pub fn node_name(self) -> &'static str {
        match self {
            Self::P256 => "prime256v1",
            Self::P384 => "secp384r1",
            Self::P521 => "secp521r1",
        }
    }

    pub fn jwk_name(self) -> &'static str {
        match self {
            Self::P256 => "P-256",
            Self::P384 => "P-384",
            Self::P521 => "P-521",
        }
    }

    fn from_oid(oid: pkcs8::ObjectIdentifier) -> Result<Self> {
        match oid {
            OID_P256 => Ok(Self::P256),
            OID_P384 => Ok(Self::P384),
            OID_P521 => Ok(Self::P521),
            _ => err(codes::INVALID_CURVE, "Unsupported EC curve"),
        }
    }

    fn field_len(self) -> usize {
        match self {
            Self::P256 => 32,
            Self::P384 => 48,
            Self::P521 => 66,
        }
    }
}

#[derive(Clone)]
enum EcPublic {
    P256(p256::PublicKey),
    P384(p384::PublicKey),
    P521(p521::PublicKey),
}

#[derive(Clone)]
enum EcPrivate {
    P256(p256::SecretKey),
    P384(p384::SecretKey),
    P521(p521::SecretKey),
}

macro_rules! ec_dispatch {
    ($v:expr, $ty:ident, $k:ident, $c:ident => $body:expr) => {
        match $v {
            $ty::P256($k) => {
                #[allow(unused_imports)]
                use p256 as $c;
                $body
            }
            $ty::P384($k) => {
                #[allow(unused_imports)]
                use p384 as $c;
                $body
            }
            $ty::P521($k) => {
                #[allow(unused_imports)]
                use p521 as $c;
                $body
            }
        }
    };
}

impl EcPublic {
    fn curve(&self) -> Curve {
        match self {
            Self::P256(_) => Curve::P256,
            Self::P384(_) => Curve::P384,
            Self::P521(_) => Curve::P521,
        }
    }
}

impl EcPrivate {
    fn curve(&self) -> Curve {
        match self {
            Self::P256(_) => Curve::P256,
            Self::P384(_) => Curve::P384,
            Self::P521(_) => Curve::P521,
        }
    }

    fn public(&self) -> EcPublic {
        match self {
            Self::P256(k) => EcPublic::P256(k.public_key()),
            Self::P384(k) => EcPublic::P384(k.public_key()),
            Self::P521(k) => EcPublic::P521(k.public_key()),
        }
    }
}

#[derive(Clone)]
enum Material {
    Secret(Zeroizing<Vec<u8>>),
    RsaPublic {
        key: Box<rsa::PublicKey>,
        pss: bool,
    },
    RsaPrivate {
        key: Box<rsa::PrivateKey>,
        pss: bool,
    },
    EcPublic(EcPublic),
    EcPrivate(EcPrivate),
    Ed25519Public([u8; 32]),
    Ed25519Private(Box<ed25519_dalek::SigningKey>),
    X25519Public([u8; 32]),
    X25519Private(Box<x25519_dalek::StaticSecret>),
}

/// Details reported by `KeyObject.type`, `.asymmetricKeyType`,
/// `.symmetricKeySize` and `.asymmetricKeyDetails`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyInfo {
    /// `"secret"`, `"public"` or `"private"`.
    pub kind: &'static str,
    pub asymmetric_key_type: Option<&'static str>,
    pub symmetric_key_size: Option<usize>,
    pub named_curve: Option<&'static str>,
    pub modulus_length: Option<usize>,
    pub public_exponent: Option<u64>,
}

/// A Node `KeyObject`: a secret, public or private key.
#[derive(Clone)]
pub struct KeyObject {
    material: Material,
}

fn encode_failed<E>(_: E) -> CryptoError {
    CryptoError::new(codes::OPERATION_FAILED, "Key encoding failed")
}

fn sign_failed<E>(_: E) -> CryptoError {
    CryptoError::new(codes::OPERATION_FAILED, "Signing failed")
}

fn bad_key() -> CryptoError {
    CryptoError::new(
        codes::OSSL_UNSUPPORTED,
        "error:1E08010C:DECODER routines::unsupported",
    )
}

fn invalid_jwk(what: &str) -> CryptoError {
    CryptoError::new(codes::INVALID_JWK, format!("Invalid JWK {what}"))
}

fn b64url(s: &str, what: &str) -> Result<Zeroizing<Vec<u8>>> {
    Base64UrlUnpadded::decode_vec(s.trim_end_matches('='))
        .map(Zeroizing::new)
        .map_err(|_| invalid_jwk(what))
}

fn b64url_encode(bytes: &[u8]) -> String {
    Base64UrlUnpadded::encode_string(bytes)
}

// --- PEM -------------------------------------------------------------------

fn pem_encode(label: &str, der: &[u8]) -> Vec<u8> {
    let b64 = Zeroizing::new(Base64::encode_string(der));
    let mut out = Vec::with_capacity(b64.len() + b64.len() / 64 + 2 * label.len() + 34);
    out.extend_from_slice(b"-----BEGIN ");
    out.extend_from_slice(label.as_bytes());
    out.extend_from_slice(b"-----\n");
    for line in b64.as_bytes().chunks(64) {
        out.extend_from_slice(line);
        out.push(b'\n');
    }
    out.extend_from_slice(b"-----END ");
    out.extend_from_slice(label.as_bytes());
    out.extend_from_slice(b"-----\n");
    out
}

/// Finds the first PEM block whose label satisfies `accept` and decodes it.
fn pem_decode<'a>(
    text: &'a str,
    accept: impl Fn(&str) -> bool,
) -> Result<(&'a str, Zeroizing<Vec<u8>>)> {
    let mut rest = text;
    while let Some(start) = rest.find("-----BEGIN ") {
        let after = &rest[start + 11..];
        let label_end = after.find("-----").ok_or_else(bad_key)?;
        let label = &after[..label_end];
        let body = &after[label_end + 5..];
        let end_marker = format!("-----END {label}-----");
        let body_end = body.find(&end_marker).ok_or_else(bad_key)?;
        if accept(label) {
            let body = &body[..body_end];
            if label == "ENCRYPTED PRIVATE KEY" || body.contains("Proc-Type:") {
                return err(
                    codes::MISSING_PASSPHRASE,
                    "Passphrase required for encrypted key",
                );
            }
            let mut compact = Zeroizing::new(String::with_capacity(body.len()));
            compact.extend(body.chars().filter(|c| !c.is_ascii_whitespace()));
            let der = Base64::decode_vec(&compact).map_err(|_| bad_key())?;
            return Ok((label, Zeroizing::new(der)));
        }
        rest = &body[body_end + end_marker.len()..];
    }
    Err(bad_key())
}

fn as_text(data: &[u8]) -> Result<&str> {
    if data.len() > MAX_KEY_DOCUMENT {
        return Err(bad_key());
    }
    std::str::from_utf8(data).map_err(|_| bad_key())
}

// --- DER parsers -----------------------------------------------------------

fn ed_x_public(bytes: Option<&[u8]>) -> Result<[u8; 32]> {
    bytes.and_then(|b| b.try_into().ok()).ok_or_else(bad_key)
}

fn parse_spki(der: &[u8]) -> Result<Material> {
    let info = pkcs8::SubjectPublicKeyInfoRef::from_der(der).map_err(|_| bad_key())?;
    let oid = info.algorithm.oid;
    if oid == OID_RSA || oid == OID_RSA_PSS {
        let key = rsa::PublicKey::try_from(info).map_err(|_| bad_key())?;
        return Ok(Material::RsaPublic {
            key: Box::new(key),
            pss: oid == OID_RSA_PSS,
        });
    }
    if oid == OID_EC {
        let curve = Curve::from_oid(info.algorithm.parameters_oid().map_err(|_| bad_key())?)?;
        return Ok(Material::EcPublic(match curve {
            Curve::P256 => {
                EcPublic::P256(p256::PublicKey::from_public_key_der(der).map_err(|_| bad_key())?)
            }
            Curve::P384 => {
                EcPublic::P384(p384::PublicKey::from_public_key_der(der).map_err(|_| bad_key())?)
            }
            Curve::P521 => {
                EcPublic::P521(p521::PublicKey::from_public_key_der(der).map_err(|_| bad_key())?)
            }
        }));
    }
    if (oid == OID_ED25519 || oid == OID_X25519) && info.algorithm.parameters.is_none() {
        let public = ed_x_public(info.subject_public_key.as_bytes())?;
        return Ok(if oid == OID_ED25519 {
            Material::Ed25519Public(public)
        } else {
            Material::X25519Public(public)
        });
    }
    Err(bad_key())
}

fn parse_pkcs8(der: &[u8]) -> Result<Material> {
    let info = pkcs8::PrivateKeyInfoRef::from_der(der).map_err(|_| bad_key())?;
    let oid = info.algorithm.oid;
    if oid == OID_RSA || oid == OID_RSA_PSS {
        let key = rsa::PrivateKey::from_pkcs8_der(der).map_err(|_| bad_key())?;
        return Ok(Material::RsaPrivate {
            key: Box::new(key),
            pss: oid == OID_RSA_PSS,
        });
    }
    if oid == OID_EC {
        let curve = Curve::from_oid(info.algorithm.parameters_oid().map_err(|_| bad_key())?)?;
        return Ok(Material::EcPrivate(match curve {
            Curve::P256 => {
                EcPrivate::P256(p256::SecretKey::from_pkcs8_der(der).map_err(|_| bad_key())?)
            }
            Curve::P384 => {
                EcPrivate::P384(p384::SecretKey::from_pkcs8_der(der).map_err(|_| bad_key())?)
            }
            Curve::P521 => {
                EcPrivate::P521(p521::SecretKey::from_pkcs8_der(der).map_err(|_| bad_key())?)
            }
        }));
    }
    if (oid == OID_ED25519 || oid == OID_X25519) && info.algorithm.parameters.is_none() {
        let inner =
            <&OctetStringRef>::from_der(info.private_key.as_bytes()).map_err(|_| bad_key())?;
        let seed: Zeroizing<[u8; 32]> =
            Zeroizing::new(inner.as_bytes().try_into().map_err(|_| bad_key())?);
        let material = if oid == OID_ED25519 {
            Material::Ed25519Private(Box::new(ed25519_dalek::SigningKey::from_bytes(&seed)))
        } else {
            Material::X25519Private(Box::new(x25519_dalek::StaticSecret::from(*seed)))
        };
        // OneAsymmetricKey (v2) may embed the public key; it must match.
        if let Some(public) = &info.public_key {
            let given = ed_x_public(public.as_bytes())?;
            if public_bytes_okp(&material) != Some(given) {
                return Err(bad_key());
            }
        }
        return Ok(material);
    }
    Err(bad_key())
}

fn parse_sec1(der: &[u8]) -> Result<Material> {
    let key = sec1::EcPrivateKey::from_der(der).map_err(|_| bad_key())?;
    let curve = match key.parameters.and_then(|p| p.named_curve()) {
        Some(oid) => Curve::from_oid(oid)?,
        None => match key.private_key.len() {
            32 => Curve::P256,
            48 => Curve::P384,
            66 => Curve::P521,
            _ => return Err(bad_key()),
        },
    };
    Ok(Material::EcPrivate(match curve {
        Curve::P256 => EcPrivate::P256(p256::SecretKey::from_sec1_der(der).map_err(|_| bad_key())?),
        Curve::P384 => EcPrivate::P384(p384::SecretKey::from_sec1_der(der).map_err(|_| bad_key())?),
        Curve::P521 => EcPrivate::P521(p521::SecretKey::from_sec1_der(der).map_err(|_| bad_key())?),
    }))
}

fn parse_pkcs1_public(der: &[u8]) -> Result<Material> {
    let key = <rsa::PublicKey as rsa::pkcs1::DecodeRsaPublicKey>::from_pkcs1_der(der)
        .map_err(|_| bad_key())?;
    Ok(Material::RsaPublic {
        key: Box::new(key),
        pss: false,
    })
}

fn parse_pkcs1_private(der: &[u8]) -> Result<Material> {
    let key = <rsa::PrivateKey as rsa::pkcs1::DecodeRsaPrivateKey>::from_pkcs1_der(der)
        .map_err(|_| bad_key())?;
    Ok(Material::RsaPrivate {
        key: Box::new(key),
        pss: false,
    })
}

fn public_bytes_okp(m: &Material) -> Option<[u8; 32]> {
    match m {
        Material::Ed25519Public(p) | Material::X25519Public(p) => Some(*p),
        Material::Ed25519Private(k) => Some(k.verifying_key().to_bytes()),
        Material::X25519Private(k) => Some(x25519_dalek::PublicKey::from(k.as_ref()).to_bytes()),
        _ => None,
    }
}

// --- JWK -------------------------------------------------------------------

#[derive(serde::Deserialize)]
struct JwkIn<'a> {
    #[serde(borrow)]
    kty: &'a str,
    crv: Option<&'a str>,
    x: Option<&'a str>,
    y: Option<&'a str>,
    d: Option<&'a str>,
    n: Option<&'a str>,
    e: Option<&'a str>,
    p: Option<&'a str>,
    q: Option<&'a str>,
    k: Option<&'a str>,
}

/// Writes a JWK object with members in the order Node emits them. Values are
/// fixed names or base64url text, so no JSON escaping is needed. Private
/// members are written into the returned buffer only.
fn jwk_json(members: &[(&str, &str)]) -> Vec<u8> {
    let len = members
        .iter()
        .map(|(k, v)| k.len() + v.len() + 6)
        .sum::<usize>()
        + 2;
    let mut out = Vec::with_capacity(len);
    out.push(b'{');
    for (i, (k, v)) in members.iter().enumerate() {
        if i > 0 {
            out.push(b',');
        }
        out.push(b'"');
        out.extend_from_slice(k.as_bytes());
        out.extend_from_slice(b"\":\"");
        out.extend_from_slice(v.as_bytes());
        out.push(b'"');
    }
    out.push(b'}');
    out
}

fn rsa_uint(bytes: &[u8], bits: u32) -> Result<rsa::BoxedUint> {
    rsa::BoxedUint::from_be_slice(bytes, bits).map_err(|_| invalid_jwk("RSA key"))
}

fn parse_jwk(data: &[u8]) -> Result<Material> {
    if data.len() > MAX_KEY_DOCUMENT {
        return Err(invalid_jwk("key"));
    }
    let j: JwkIn = serde_json::from_slice(data).map_err(|_| invalid_jwk("key"))?;
    match j.kty {
        "oct" => {
            let k = b64url(j.k.ok_or_else(|| invalid_jwk("secret key"))?, "secret key")?;
            Ok(Material::Secret(k))
        }
        "RSA" => {
            let n = b64url(j.n.ok_or_else(|| invalid_jwk("RSA key"))?, "RSA key")?;
            let e = b64url(j.e.ok_or_else(|| invalid_jwk("RSA key"))?, "RSA key")?;
            let n = &n[n.iter().position(|&b| b != 0).unwrap_or(n.len())..];
            if n.is_empty() || n.len() > MAX_RSA_BITS / 8 || e.is_empty() || e.len() > 8 {
                return Err(invalid_jwk("RSA key"));
            }
            let n_uint = rsa::BoxedUint::from_be_slice_vartime(n);
            let e_uint = rsa::BoxedUint::from_be_slice_vartime(&e);
            let Some(d) = j.d else {
                let key =
                    rsa::PublicKey::new(n_uint, e_uint).map_err(|_| invalid_jwk("RSA key"))?;
                return Ok(Material::RsaPublic {
                    key: Box::new(key),
                    pss: false,
                });
            };
            // The CRT values (dp, dq, qi) are recomputed from p and q rather
            // than trusted, so an inconsistent JWK cannot produce bad output.
            let bits = (n.len() * 8) as u32;
            let d = b64url(d, "RSA key")?;
            let p = b64url(j.p.ok_or_else(|| invalid_jwk("RSA key"))?, "RSA key")?;
            let q = b64url(j.q.ok_or_else(|| invalid_jwk("RSA key"))?, "RSA key")?;
            let key = rsa::PrivateKey::from_components(
                rsa::BoxedUint::from_be_slice(n, bits).map_err(|_| invalid_jwk("RSA key"))?,
                e_uint,
                rsa_uint(&d, bits)?,
                vec![rsa_uint(&p, bits)?, rsa_uint(&q, bits)?],
            )
            .map_err(|_| invalid_jwk("RSA key"))?;
            Ok(Material::RsaPrivate {
                key: Box::new(key),
                pss: false,
            })
        }
        "EC" => {
            let curve = j
                .crv
                .and_then(Curve::from_name)
                .ok_or_else(|| invalid_jwk("EC key"))?;
            let len = curve.field_len();
            let x = b64url(j.x.ok_or_else(|| invalid_jwk("EC key"))?, "EC key")?;
            let y = b64url(j.y.ok_or_else(|| invalid_jwk("EC key"))?, "EC key")?;
            if x.len() != len || y.len() != len {
                return Err(invalid_jwk("EC key"));
            }
            let mut point = Vec::with_capacity(1 + 2 * len);
            point.push(4);
            point.extend_from_slice(&x);
            point.extend_from_slice(&y);
            let d = j.d.map(|d| b64url(d, "EC key")).transpose()?;
            macro_rules! ec {
                ($c:ident, $v:ident) => {{
                    let public = $c::PublicKey::from_sec1_bytes(&point)
                        .map_err(|_| invalid_jwk("EC key"))?;
                    match d {
                        None => Material::EcPublic(EcPublic::$v(public)),
                        Some(d) => {
                            if d.len() != len {
                                return Err(invalid_jwk("EC key"));
                            }
                            let secret =
                                $c::SecretKey::from_slice(&d).map_err(|_| invalid_jwk("EC key"))?;
                            if secret.public_key() != public {
                                return Err(invalid_jwk("EC key"));
                            }
                            Material::EcPrivate(EcPrivate::$v(secret))
                        }
                    }
                }};
            }
            Ok(match curve {
                Curve::P256 => ec!(p256, P256),
                Curve::P384 => ec!(p384, P384),
                Curve::P521 => ec!(p521, P521),
            })
        }
        "OKP" => {
            let ed = match j.crv {
                Some("Ed25519") => true,
                Some("X25519") => false,
                _ => return Err(invalid_jwk("OKP key")),
            };
            let x = b64url(j.x.ok_or_else(|| invalid_jwk("OKP key"))?, "OKP key")?;
            let x: [u8; 32] = x
                .as_slice()
                .try_into()
                .map_err(|_| invalid_jwk("OKP key"))?;
            let material = match j.d {
                None if ed => Material::Ed25519Public(x),
                None => Material::X25519Public(x),
                Some(d) => {
                    let d = b64url(d, "OKP key")?;
                    let seed: Zeroizing<[u8; 32]> = Zeroizing::new(
                        d.as_slice()
                            .try_into()
                            .map_err(|_| invalid_jwk("OKP key"))?,
                    );
                    let m = if ed {
                        Material::Ed25519Private(Box::new(ed25519_dalek::SigningKey::from_bytes(
                            &seed,
                        )))
                    } else {
                        Material::X25519Private(Box::new(x25519_dalek::StaticSecret::from(*seed)))
                    };
                    if public_bytes_okp(&m) != Some(x) {
                        return Err(invalid_jwk("OKP key"));
                    }
                    m
                }
            };
            Ok(material)
        }
        _ => Err(CryptoError::new(
            codes::JWK_UNSUPPORTED_KEY_TYPE,
            "Unsupported JWK key type",
        )),
    }
}

// --- KeyObject -------------------------------------------------------------

fn is_private(m: &Material) -> bool {
    matches!(
        m,
        Material::RsaPrivate { .. }
            | Material::EcPrivate(_)
            | Material::Ed25519Private(_)
            | Material::X25519Private(_)
    )
}

fn rsa_bits(key: &rsa::PublicKey) -> usize {
    key.n().bit_width_vartime() as usize
}

fn rsa_exponent(key: &rsa::PublicKey) -> u64 {
    key.e_bytes()
        .iter()
        .fold(0u64, |acc, &b| (acc << 8) | u64::from(b))
}

impl KeyObject {
    /// `crypto.createSecretKey(bytes)`.
    pub fn from_secret(bytes: &[u8]) -> Self {
        Self {
            material: Material::Secret(Zeroizing::new(bytes.to_vec())),
        }
    }

    /// The raw bytes of a secret key (`export({ format: 'buffer' })`).
    pub fn secret_bytes(&self) -> Option<&[u8]> {
        match &self.material {
            Material::Secret(b) => Some(b),
            _ => None,
        }
    }

    /// `crypto.createPublicKey()`.
    ///
    /// `format` is `"pem"`, `"der"` or `"jwk"` (JSON text). For DER,
    /// `key_type` is `"spki"` (default) or `"pkcs1"`; `"pkcs8"`/`"sec1"`
    /// private documents are also accepted and yield their public key, as do
    /// private PEM blocks and private JWKs, matching Node.
    pub fn from_public_pem_or_der(
        data: &[u8],
        format: &str,
        key_type: Option<&str>,
    ) -> Result<Self> {
        let material = if format.eq_ignore_ascii_case("pem") {
            let text = as_text(data)?;
            let (label, der) = pem_decode(text, |l| {
                matches!(
                    l,
                    "PUBLIC KEY"
                        | "RSA PUBLIC KEY"
                        | "PRIVATE KEY"
                        | "RSA PRIVATE KEY"
                        | "EC PRIVATE KEY"
                        | "ENCRYPTED PRIVATE KEY"
                )
            })?;
            match label {
                "PUBLIC KEY" => parse_spki(&der)?,
                "RSA PUBLIC KEY" => parse_pkcs1_public(&der)?,
                "PRIVATE KEY" => parse_pkcs8(&der)?,
                "RSA PRIVATE KEY" => parse_pkcs1_private(&der)?,
                _ => parse_sec1(&der)?,
            }
        } else if format.eq_ignore_ascii_case("der") {
            if data.len() > MAX_KEY_DOCUMENT {
                return Err(bad_key());
            }
            match key_type {
                None | Some("spki") => parse_spki(data)?,
                Some("pkcs1") => parse_pkcs1_public(data).or_else(|_| parse_pkcs1_private(data))?,
                Some("pkcs8") => parse_pkcs8(data)?,
                Some("sec1") => parse_sec1(data)?,
                Some(t) => return err(codes::INVALID_ARG_VALUE, format!("Invalid key type: {t}")),
            }
        } else if format.eq_ignore_ascii_case("jwk") {
            parse_jwk(data)?
        } else {
            return err(
                codes::INVALID_ARG_VALUE,
                format!("Invalid key format: {format}"),
            );
        };
        let key = Self { material };
        match key.material {
            Material::Secret(_) => err(
                codes::INVALID_KEY_OBJECT_TYPE,
                "Invalid key object type secret, expected public.",
            ),
            ref m if is_private(m) => key.derive_public(),
            _ => Ok(key),
        }
    }

    /// `crypto.createPrivateKey()`.
    ///
    /// `format` is `"pem"`, `"der"` or `"jwk"`. For DER, `key_type` is
    /// `"pkcs8"` (default), `"pkcs1"` (RSA) or `"sec1"` (EC). Encrypted
    /// documents fail with `ERR_MISSING_PASSPHRASE`.
    pub fn from_private_pem_or_der(
        data: &[u8],
        format: &str,
        key_type: Option<&str>,
    ) -> Result<Self> {
        let material = if format.eq_ignore_ascii_case("pem") {
            let text = as_text(data)?;
            let (label, der) = pem_decode(text, |l| {
                matches!(
                    l,
                    "PRIVATE KEY" | "RSA PRIVATE KEY" | "EC PRIVATE KEY" | "ENCRYPTED PRIVATE KEY"
                )
            })?;
            match label {
                "PRIVATE KEY" => parse_pkcs8(&der)?,
                "RSA PRIVATE KEY" => parse_pkcs1_private(&der)?,
                _ => parse_sec1(&der)?,
            }
        } else if format.eq_ignore_ascii_case("der") {
            if data.len() > MAX_KEY_DOCUMENT {
                return Err(bad_key());
            }
            match key_type {
                None | Some("pkcs8") => parse_pkcs8(data)?,
                Some("pkcs1") => parse_pkcs1_private(data)?,
                Some("sec1") => parse_sec1(data)?,
                Some(t) => return err(codes::INVALID_ARG_VALUE, format!("Invalid key type: {t}")),
            }
        } else if format.eq_ignore_ascii_case("jwk") {
            parse_jwk(data)?
        } else {
            return err(
                codes::INVALID_ARG_VALUE,
                format!("Invalid key format: {format}"),
            );
        };
        if !is_private(&material) {
            return err(
                codes::INVALID_ARG_VALUE,
                "The provided key is not a private key",
            );
        }
        Ok(Self { material })
    }

    /// The public half of a private key (public keys are returned as copies).
    pub fn derive_public(&self) -> Result<Self> {
        let material = match &self.material {
            Material::Secret(_) => {
                return err(
                    codes::INVALID_KEY_OBJECT_TYPE,
                    "Invalid key object type secret, expected private.",
                );
            }
            Material::RsaPrivate { key, pss } => Material::RsaPublic {
                key: Box::new(key.to_public_key()),
                pss: *pss,
            },
            Material::EcPrivate(k) => Material::EcPublic(k.public()),
            Material::Ed25519Private(k) => Material::Ed25519Public(k.verifying_key().to_bytes()),
            Material::X25519Private(k) => {
                Material::X25519Public(x25519_dalek::PublicKey::from(k.as_ref()).to_bytes())
            }
            other => other.clone(),
        };
        Ok(Self { material })
    }

    pub fn info(&self) -> KeyInfo {
        let mut info = KeyInfo {
            kind: if is_private(&self.material) {
                "private"
            } else {
                "public"
            },
            asymmetric_key_type: None,
            symmetric_key_size: None,
            named_curve: None,
            modulus_length: None,
            public_exponent: None,
        };
        match &self.material {
            Material::Secret(b) => {
                info.kind = "secret";
                info.symmetric_key_size = Some(b.len());
            }
            Material::RsaPublic { key, pss } => {
                info.asymmetric_key_type = Some(if *pss { "rsa-pss" } else { "rsa" });
                info.modulus_length = Some(rsa_bits(key));
                info.public_exponent = Some(rsa_exponent(key));
            }
            Material::RsaPrivate { key, pss } => {
                info.asymmetric_key_type = Some(if *pss { "rsa-pss" } else { "rsa" });
                info.modulus_length = Some(rsa_bits(key.as_public_key()));
                info.public_exponent = Some(rsa_exponent(key.as_public_key()));
            }
            Material::EcPublic(k) => {
                info.asymmetric_key_type = Some("ec");
                info.named_curve = Some(k.curve().node_name());
            }
            Material::EcPrivate(k) => {
                info.asymmetric_key_type = Some("ec");
                info.named_curve = Some(k.curve().node_name());
            }
            Material::Ed25519Public(_) | Material::Ed25519Private(_) => {
                info.asymmetric_key_type = Some("ed25519");
            }
            Material::X25519Public(_) | Material::X25519Private(_) => {
                info.asymmetric_key_type = Some("x25519");
            }
        }
        info
    }

    /// `keyObject.equals(other)`: same kind and same key material.
    pub fn equals(&self, other: &KeyObject) -> bool {
        match (&self.material, &other.material) {
            (Material::Secret(a), Material::Secret(b)) => a.len() == b.len() && ct_eq(a, b),
            (a, b) if is_private(a) != is_private(b) => false,
            (a, _) => {
                let ty = if is_private(a) { "pkcs8" } else { "spki" };
                match (self.export_der(ty), other.export_der(ty)) {
                    (Ok(x), Ok(y)) => x.len() == y.len() && ct_eq(&x, &y),
                    _ => false,
                }
            }
        }
    }

    /// `keyObject.export({ format, type })`.
    ///
    /// Secret keys: `"buffer"` or `"jwk"`. Asymmetric keys: `"pem"` / `"der"`
    /// with `key_type` `"spki"` / `"pkcs1"` (public, default spki) or
    /// `"pkcs8"` / `"pkcs1"` / `"sec1"` (private, default pkcs8), or `"jwk"`.
    pub fn export(&self, format: &str, key_type: Option<&str>) -> Result<Vec<u8>> {
        if format.eq_ignore_ascii_case("jwk") {
            return self.export_jwk();
        }
        if let Material::Secret(b) = &self.material {
            if format.eq_ignore_ascii_case("buffer") {
                return Ok(b.to_vec());
            }
            return err(
                codes::INVALID_ARG_VALUE,
                format!("Invalid export format: {format}"),
            );
        }
        let private = is_private(&self.material);
        let ty = key_type.unwrap_or(if private { "pkcs8" } else { "spki" });
        let mut der = self.export_der(ty)?;
        if format.eq_ignore_ascii_case("der") {
            Ok(std::mem::take(&mut *der))
        } else if format.eq_ignore_ascii_case("pem") {
            let label = match (ty, private) {
                ("spki", false) => "PUBLIC KEY",
                ("pkcs1", false) => "RSA PUBLIC KEY",
                ("pkcs1", true) => "RSA PRIVATE KEY",
                ("sec1", true) => "EC PRIVATE KEY",
                _ => "PRIVATE KEY",
            };
            Ok(pem_encode(label, &der))
        } else {
            err(
                codes::INVALID_ARG_VALUE,
                format!("Invalid export format: {format}"),
            )
        }
    }

    fn export_der(&self, ty: &str) -> Result<Zeroizing<Vec<u8>>> {
        let incompatible = || {
            CryptoError::new(
                codes::INCOMPATIBLE_KEY_OPTIONS,
                format!("The selected key encoding {ty} is not supported for this key"),
            )
        };
        let pss_alg = pkcs8::AlgorithmIdentifierRef {
            oid: OID_RSA_PSS,
            parameters: None,
        };
        let okp_alg = |ed: bool| pkcs8::AlgorithmIdentifierRef {
            oid: if ed { OID_ED25519 } else { OID_X25519 },
            parameters: None,
        };
        let der = match (&self.material, ty) {
            (Material::RsaPublic { key, pss: false }, "spki") => key
                .to_public_key_der()
                .map_err(encode_failed)?
                .as_bytes()
                .to_vec(),
            (Material::RsaPublic { key, pss: true }, "spki") => {
                let pkcs1 =
                    rsa::pkcs1::EncodeRsaPublicKey::to_pkcs1_der(&**key).map_err(encode_failed)?;
                pkcs8::SubjectPublicKeyInfoRef {
                    algorithm: pss_alg,
                    subject_public_key: BitStringRef::from_bytes(pkcs1.as_bytes())
                        .map_err(encode_failed)?,
                }
                .to_der()
                .map_err(encode_failed)?
            }
            (Material::RsaPublic { key, pss: false }, "pkcs1") => {
                rsa::pkcs1::EncodeRsaPublicKey::to_pkcs1_der(&**key)
                    .map_err(encode_failed)?
                    .as_bytes()
                    .to_vec()
            }
            (Material::RsaPrivate { key, pss: false }, "pkcs8") => key
                .to_pkcs8_der()
                .map_err(encode_failed)?
                .as_bytes()
                .to_vec(),
            (Material::RsaPrivate { key, pss: true }, "pkcs8") => {
                let pkcs1 =
                    rsa::pkcs1::EncodeRsaPrivateKey::to_pkcs1_der(&**key).map_err(encode_failed)?;
                let info: pkcs8::PrivateKeyInfoRef<'_> = pkcs8::PrivateKeyInfo::new(
                    pss_alg,
                    OctetStringRef::new(pkcs1.as_bytes()).map_err(encode_failed)?,
                );
                info.to_der().map_err(encode_failed)?
            }
            (Material::RsaPrivate { key, pss: false }, "pkcs1") => {
                rsa::pkcs1::EncodeRsaPrivateKey::to_pkcs1_der(&**key)
                    .map_err(encode_failed)?
                    .as_bytes()
                    .to_vec()
            }
            (Material::EcPublic(k), "spki") => {
                ec_dispatch!(k, EcPublic, k, _c => k.to_public_key_der().map_err(encode_failed)?.as_bytes().to_vec())
            }
            (Material::EcPrivate(k), "pkcs8") => {
                ec_dispatch!(k, EcPrivate, k, _c => k.to_pkcs8_der().map_err(encode_failed)?.as_bytes().to_vec())
            }
            (Material::EcPrivate(k), "sec1") => {
                ec_dispatch!(k, EcPrivate, k, _c => k.to_sec1_der().map_err(encode_failed)?.to_vec())
            }
            (Material::Ed25519Public(p), "spki") | (Material::X25519Public(p), "spki") => {
                let ed = matches!(self.material, Material::Ed25519Public(_));
                pkcs8::SubjectPublicKeyInfoRef {
                    algorithm: okp_alg(ed),
                    subject_public_key: BitStringRef::from_bytes(p).map_err(encode_failed)?,
                }
                .to_der()
                .map_err(encode_failed)?
            }
            (Material::Ed25519Private(_), "pkcs8") | (Material::X25519Private(_), "pkcs8") => {
                let (ed, seed) = match &self.material {
                    Material::Ed25519Private(k) => (true, Zeroizing::new(k.to_bytes())),
                    Material::X25519Private(k) => (false, Zeroizing::new(k.to_bytes())),
                    _ => return Err(incompatible()),
                };
                let inner = Zeroizing::new(
                    OctetStringRef::new(seed.as_ref())
                        .map_err(encode_failed)?
                        .to_der()
                        .map_err(encode_failed)?,
                );
                let info: pkcs8::PrivateKeyInfoRef<'_> = pkcs8::PrivateKeyInfo::new(
                    okp_alg(ed),
                    OctetStringRef::new(&inner).map_err(encode_failed)?,
                );
                info.to_der().map_err(encode_failed)?
            }
            _ => return Err(incompatible()),
        };
        Ok(Zeroizing::new(der))
    }

    /// JWK export with Node's member order: `{kty,k}`, `{kty,n,e,d,p,q,dp,dq,qi}`,
    /// `{kty,x,y,crv,d}` and `{crv,d,x,kty}`.
    fn export_jwk(&self) -> Result<Vec<u8>> {
        let enc_uint = |x: &rsa::BoxedUint| {
            let b = Zeroizing::new(x.to_be_bytes_trimmed_vartime());
            Zeroizing::new(b64url_encode(&b))
        };
        match &self.material {
            Material::Secret(b) => {
                let k = Zeroizing::new(b64url_encode(b));
                Ok(jwk_json(&[("kty", "oct"), ("k", &k)]))
            }
            Material::RsaPublic { pss: true, .. } | Material::RsaPrivate { pss: true, .. } => {
                err(codes::JWK_UNSUPPORTED_KEY_TYPE, "Unsupported JWK Key Type.")
            }
            Material::RsaPublic { key, .. } => {
                let n = b64url_encode(&key.n_bytes());
                let e = b64url_encode(&key.e_bytes());
                Ok(jwk_json(&[("kty", "RSA"), ("n", &n), ("e", &e)]))
            }
            Material::RsaPrivate { key, .. } => {
                let public = key.as_public_key();
                let n = b64url_encode(&public.n_bytes());
                let e = b64url_encode(&public.e_bytes());
                let missing =
                    || CryptoError::new(codes::OPERATION_FAILED, "RSA key lacks CRT values");
                let d = enc_uint(key.d());
                let p = enc_uint(key.primes()[0].as_ref());
                let q = enc_uint(key.primes()[1].as_ref());
                let dp = enc_uint(key.dp().ok_or_else(missing)?);
                let dq = enc_uint(key.dq().ok_or_else(missing)?);
                let qi = enc_uint(&Zeroizing::new(key.qinv().ok_or_else(missing)?.retrieve()));
                Ok(jwk_json(&[
                    ("kty", "RSA"),
                    ("n", &n),
                    ("e", &e),
                    ("d", &d),
                    ("p", &p),
                    ("q", &q),
                    ("dp", &dp),
                    ("dq", &dq),
                    ("qi", &qi),
                ]))
            }
            Material::EcPublic(_) | Material::EcPrivate(_) => {
                let (public, curve) = match &self.material {
                    Material::EcPublic(k) => (k.clone(), k.curve()),
                    Material::EcPrivate(k) => (k.public(), k.curve()),
                    _ => return Err(encode_failed(())),
                };
                use p256::elliptic_curve::sec1::ToSec1Point;
                let (x, y) = ec_dispatch!(&public, EcPublic, k, _c => {
                    let point = k.to_sec1_point(false);
                    (
                        b64url_encode(point.x().ok_or_else(|| encode_failed(()))?),
                        b64url_encode(point.y().ok_or_else(|| encode_failed(()))?),
                    )
                });
                let mut members = vec![
                    ("kty", "EC"),
                    ("x", x.as_str()),
                    ("y", y.as_str()),
                    ("crv", curve.jwk_name()),
                ];
                let d;
                if let Material::EcPrivate(k) = &self.material {
                    let raw =
                        ec_dispatch!(k, EcPrivate, k, _c => Zeroizing::new(k.to_bytes().to_vec()));
                    d = Zeroizing::new(b64url_encode(&raw));
                    members.push(("d", d.as_str()));
                }
                Ok(jwk_json(&members))
            }
            Material::Ed25519Public(_)
            | Material::Ed25519Private(_)
            | Material::X25519Public(_)
            | Material::X25519Private(_) => {
                let crv = match &self.material {
                    Material::Ed25519Public(_) | Material::Ed25519Private(_) => "Ed25519",
                    _ => "X25519",
                };
                let x = b64url_encode(
                    &public_bytes_okp(&self.material).ok_or_else(|| encode_failed(()))?,
                );
                let seed = match &self.material {
                    Material::Ed25519Private(k) => Some(Zeroizing::new(k.to_bytes())),
                    Material::X25519Private(k) => Some(Zeroizing::new(k.to_bytes())),
                    _ => None,
                };
                Ok(match seed {
                    Some(seed) => {
                        let d = Zeroizing::new(b64url_encode(&seed[..]));
                        jwk_json(&[("crv", crv), ("d", &d), ("x", &x), ("kty", "OKP")])
                    }
                    None => jwk_json(&[("crv", crv), ("x", &x), ("kty", "OKP")]),
                })
            }
        }
    }
}

// --- Key generation --------------------------------------------------------

/// `crypto.generateKeyPairSync(type, options)`; returns `(public, private)`.
///
/// * `"rsa"` / `"rsa-pss"`: `modulus_length` 1024..=4096 (default 2048), e = 65537.
/// * `"ec"`: `named_curve` is required (P-256, P-384 or P-521 by any alias).
/// * `"ed25519"`, `"x25519"`.
pub fn generate_key_pair(
    key_type: &str,
    modulus_length: Option<u32>,
    named_curve: Option<&str>,
) -> Result<(KeyObject, KeyObject)> {
    match key_type {
        "rsa" | "rsa-pss" => {
            generate_rsa_key_pair(modulus_length.unwrap_or(2048), 65537, key_type == "rsa-pss")
        }
        "ec" => {
            let curve = named_curve
                .and_then(Curve::from_name)
                .ok_or_else(|| CryptoError::new(codes::INVALID_CURVE, "Invalid EC curve name"))?;
            let gen_err = |_| CryptoError::new(codes::OPERATION_FAILED, "Key generation failed");
            use p256::elliptic_curve::Generate;
            let private = match curve {
                Curve::P256 => EcPrivate::P256(
                    p256::SecretKey::try_generate_from_rng(&mut getrandom::SysRng)
                        .map_err(gen_err)?,
                ),
                Curve::P384 => EcPrivate::P384(
                    p384::SecretKey::try_generate_from_rng(&mut getrandom::SysRng)
                        .map_err(gen_err)?,
                ),
                Curve::P521 => EcPrivate::P521(
                    p521::SecretKey::try_generate_from_rng(&mut getrandom::SysRng)
                        .map_err(gen_err)?,
                ),
            };
            let private = KeyObject {
                material: Material::EcPrivate(private),
            };
            Ok((private.derive_public()?, private))
        }
        "ed25519" | "x25519" => {
            let mut seed = Zeroizing::new([0u8; 32]);
            random_fill(seed.as_mut())?;
            let material = if key_type == "ed25519" {
                Material::Ed25519Private(Box::new(ed25519_dalek::SigningKey::from_bytes(&seed)))
            } else {
                Material::X25519Private(Box::new(x25519_dalek::StaticSecret::from(*seed)))
            };
            let private = KeyObject { material };
            Ok((private.derive_public()?, private))
        }
        _ => err(
            codes::INVALID_ARG_VALUE,
            format!("The argument 'type' must be a supported key type. Received '{key_type}'"),
        ),
    }
}

/// RSA key pair generation with an explicit public exponent.
pub fn generate_rsa_key_pair(
    modulus_length: u32,
    public_exponent: u64,
    pss: bool,
) -> Result<(KeyObject, KeyObject)> {
    if !(1024..=4096).contains(&modulus_length) {
        return err(
            codes::OUT_OF_RANGE,
            format!(
                "The value of \"options.modulusLength\" is out of range. It must be >= 1024 && <= 4096. Received {modulus_length}"
            ),
        );
    }
    if public_exponent < 3
        || public_exponent & 1 == 0
        || public_exponent > rsa::PublicKey::MAX_PUB_EXPONENT
    {
        return err(codes::INVALID_ARG_VALUE, "Invalid RSA public exponent");
    }
    let key = rsa::PrivateKey::new_with_exp(
        &mut getrandom::SysRng,
        modulus_length as usize,
        rsa::BoxedUint::from(public_exponent),
    )
    .map_err(|_| CryptoError::new(codes::OPERATION_FAILED, "Key generation failed"))?;
    let private = KeyObject {
        material: Material::RsaPrivate {
            key: Box::new(key),
            pss,
        },
    };
    Ok((private.derive_public()?, private))
}

/// `crypto.diffieHellman({ privateKey, publicKey })` for X25519 and ECDH.
pub fn diffie_hellman(private: &KeyObject, public: &KeyObject) -> Result<Vec<u8>> {
    let incompatible = || {
        CryptoError::new(
            codes::INCOMPATIBLE_KEY,
            "Incompatible key types for Diffie-Hellman",
        )
    };
    match (&private.material, &public.material) {
        (Material::X25519Private(s), Material::X25519Public(_) | Material::X25519Private(_)) => {
            let p = x25519_dalek::PublicKey::from(
                public_bytes_okp(&public.material).ok_or_else(incompatible)?,
            );
            let shared = s.diffie_hellman(&p);
            if !shared.was_contributory() {
                return err(codes::OPERATION_FAILED, "Failed to derive shared secret");
            }
            Ok(shared.as_bytes().to_vec())
        }
        (Material::EcPrivate(s), _) => {
            let p = match &public.material {
                Material::EcPublic(p) => p.clone(),
                Material::EcPrivate(k) => k.public(),
                _ => return Err(incompatible()),
            };
            macro_rules! dh {
                ($c:ident, $s:expr, $p:expr) => {{
                    let shared = $c::ecdh::diffie_hellman($s.to_nonzero_scalar(), $p.as_affine());
                    Ok(shared.raw_secret_bytes().to_vec())
                }};
            }
            match (s, &p) {
                (EcPrivate::P256(s), EcPublic::P256(p)) => dh!(p256, s, p),
                (EcPrivate::P384(s), EcPublic::P384(p)) => dh!(p384, s, p),
                (EcPrivate::P521(s), EcPublic::P521(p)) => dh!(p521, s, p),
                _ => Err(incompatible()),
            }
        }
        _ => Err(incompatible()),
    }
}

// --- Sign / verify ---------------------------------------------------------

/// `crypto.constants.RSA_PKCS1_PADDING`.
pub const RSA_PKCS1_PADDING: u32 = 1;
/// `crypto.constants.RSA_NO_PADDING`.
pub const RSA_NO_PADDING: u32 = 3;
/// `crypto.constants.RSA_PKCS1_OAEP_PADDING`.
pub const RSA_PKCS1_OAEP_PADDING: u32 = 4;
/// `crypto.constants.RSA_PKCS1_PSS_PADDING`.
pub const RSA_PKCS1_PSS_PADDING: u32 = 6;
/// `crypto.constants.RSA_PSS_SALTLEN_DIGEST`.
pub const RSA_PSS_SALTLEN_DIGEST: i32 = -1;
/// `crypto.constants.RSA_PSS_SALTLEN_MAX_SIGN` (= `RSA_PSS_SALTLEN_AUTO`).
pub const RSA_PSS_SALTLEN_MAX_SIGN: i32 = -2;
/// `crypto.constants.RSA_PSS_SALTLEN_AUTO`.
pub const RSA_PSS_SALTLEN_AUTO: i32 = -2;

#[derive(Clone, Copy, PartialEq, Eq)]
enum DsaEncoding {
    Der,
    P1363,
}

fn dsa_encoding(v: Option<&str>) -> Result<DsaEncoding> {
    match v {
        None | Some("der") => Ok(DsaEncoding::Der),
        Some("ieee-p1363") => Ok(DsaEncoding::P1363),
        Some(other) => err(
            codes::INVALID_ARG_VALUE,
            format!("The property 'options.dsaEncoding' is invalid. Received '{other}'"),
        ),
    }
}

/// Signature digest; Node/OpenSSL default to SHA-256 for RSA and ECDSA.
fn sign_digest(alg: Option<&str>) -> Result<HashAlgorithm> {
    match alg {
        None => Ok(HashAlgorithm::Sha256),
        Some(name) => kdf_digest(name),
    }
}

fn rsa_padding(padding: Option<u32>, pss_key: bool) -> Result<bool> {
    match padding {
        None => Ok(pss_key),
        Some(RSA_PKCS1_PSS_PADDING) => Ok(true),
        Some(RSA_PKCS1_PADDING) if !pss_key => Ok(false),
        Some(p) => err(
            codes::INVALID_ARG_VALUE,
            format!("Unsupported RSA padding mode for signatures: {p}"),
        ),
    }
}

/// Largest PSS salt for this key and digest: `emLen - hLen - 2`.
fn pss_max_salt(key: &rsa::PublicKey, hlen: usize) -> Option<usize> {
    let em_len = (rsa_bits(key) - 1).div_ceil(8);
    em_len.checked_sub(hlen + 2)
}

fn invalid_sign_digest(alg: HashAlgorithm) -> CryptoError {
    CryptoError::new(
        codes::INVALID_DIGEST,
        format!(
            "Invalid digest: {} is not supported for this key",
            alg.name()
        ),
    )
}

/// DigestInfo prefix for MD5 (RFC 8017 section 9.2, note 1).
const MD5_DIGEST_INFO: [u8; 18] = [
    0x30, 0x20, 0x30, 0x0c, 0x06, 0x08, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x02, 0x05, 0x05, 0x00,
    0x04, 0x10,
];

macro_rules! with_rsa_digest {
    ($alg:expr, $d:ident => $body:expr) => {
        match $alg {
            HashAlgorithm::Sha1 => {
                type $d = sha1_crypto::Sha1;
                $body
            }
            HashAlgorithm::Sha224 => {
                type $d = sha2_crypto::Sha224;
                $body
            }
            HashAlgorithm::Sha256 => {
                type $d = sha2_crypto::Sha256;
                $body
            }
            HashAlgorithm::Sha384 => {
                type $d = sha2_crypto::Sha384;
                $body
            }
            HashAlgorithm::Sha512 => {
                type $d = sha2_crypto::Sha512;
                $body
            }
            HashAlgorithm::Sha512_224 => {
                type $d = sha2_crypto::Sha512_224;
                $body
            }
            HashAlgorithm::Sha512_256 => {
                type $d = sha2_crypto::Sha512_256;
                $body
            }
            other => Err(invalid_sign_digest(other)),
        }
    };
}

fn pkcs1v15_scheme(alg: HashAlgorithm) -> Result<rsa::Pkcs1v15Sign> {
    if alg == HashAlgorithm::Md5 {
        return Ok(rsa::Pkcs1v15Sign {
            hash_len: Some(16),
            prefix: Box::new(MD5_DIGEST_INFO),
        });
    }
    with_rsa_digest!(alg, D => Ok(rsa::Pkcs1v15Sign::new::<D>()))
}

/// Pads a short digest on the left so ECDSA's bits2field accepts it, as
/// OpenSSL does for e.g. SHA-1 with P-384/P-521.
fn ecdsa_prehash<'a>(digest: &'a [u8], curve: Curve, padded: &'a mut [u8; 66]) -> &'a [u8] {
    let min = curve.field_len().div_ceil(2);
    if digest.len() >= min {
        digest
    } else {
        padded[min - digest.len()..min].copy_from_slice(digest);
        &padded[..min]
    }
}

/// `crypto.sign(algorithm, data, key)` / `Sign.sign(key)`.
///
/// RSA (PKCS#1 v1.5 or PSS via `rsa_padding`/`salt_len`), ECDSA (`dsa_encoding`
/// `"der"` or `"ieee-p1363"`) and Ed25519 (`alg` must be `None`).
pub fn sign_data(
    alg: Option<&str>,
    key: &KeyObject,
    data: &[u8],
    rsa_padding_mode: Option<u32>,
    salt_len: Option<i32>,
    dsa_enc: Option<&str>,
) -> Result<Vec<u8>> {
    let encoding = dsa_encoding(dsa_enc)?;
    match &key.material {
        Material::Ed25519Private(k) => {
            if let Some(a) = alg {
                return err(codes::INVALID_DIGEST, format!("Invalid digest: {a}"));
            }
            use ed25519_dalek::Signer;
            Ok(k.sign(data).to_bytes().to_vec())
        }
        Material::RsaPrivate { key: k, pss } => {
            let hash = sign_digest(alg)?;
            let use_pss = rsa_padding(rsa_padding_mode, *pss)?;
            let mut d = [0u8; 64];
            let n = digest_into(hash, data, &mut d);
            if !use_pss {
                let scheme = pkcs1v15_scheme(hash)?;
                return k
                    .sign_with_rng(&mut getrandom::SysRng, scheme, &d[..n])
                    .map_err(|_| {
                        CryptoError::new(
                            codes::DATA_TOO_LARGE_FOR_KEY_SIZE,
                            "digest too big for rsa key",
                        )
                    });
            }
            let max = pss_max_salt(k.as_public_key(), n).ok_or_else(|| {
                CryptoError::new(
                    codes::DATA_TOO_LARGE_FOR_KEY_SIZE,
                    "data too large for key size",
                )
            })?;
            let salt = match salt_len {
                None | Some(RSA_PSS_SALTLEN_MAX_SIGN) | Some(-3) => max,
                Some(RSA_PSS_SALTLEN_DIGEST) => n,
                Some(s) if s >= 0 => s as usize,
                Some(s) => {
                    return err(
                        codes::INVALID_ARG_VALUE,
                        format!("Invalid PSS salt length: {s}"),
                    );
                }
            };
            if salt > max {
                return err(
                    codes::DATA_TOO_LARGE_FOR_KEY_SIZE,
                    "data too large for key size",
                );
            }
            with_rsa_digest!(hash, D => k
                .sign_with_rng(&mut getrandom::SysRng, rsa::Pss::<D>::new_with_salt(salt), &d[..n])
                .map_err(sign_failed))
        }
        Material::EcPrivate(k) => {
            let hash = sign_digest(alg)?;
            let mut d = [0u8; 64];
            let n = digest_into(hash, data, &mut d);
            let mut padded = [0u8; 66];
            let prehash = ecdsa_prehash(&d[..n], k.curve(), &mut padded);
            use p256::ecdsa::signature::hazmat::RandomizedPrehashSigner;
            ec_dispatch!(k, EcPrivate, k, c => {
                let signer = c::ecdsa::SigningKey::from(k);
                let sig: c::ecdsa::Signature = signer
                    .sign_prehash_with_rng(&mut getrandom::SysRng, prehash)
                    .map_err(sign_failed)?;
                Ok(match encoding {
                    DsaEncoding::Der => sig.to_der().as_bytes().to_vec(),
                    DsaEncoding::P1363 => sig.to_bytes().to_vec(),
                })
            })
        }
        Material::Secret(_) => err(
            codes::INVALID_KEY_OBJECT_TYPE,
            "Invalid key object type secret, expected private.",
        ),
        Material::X25519Private(_) => err(
            codes::UNSUPPORTED_OPERATION,
            "operation not supported for this keytype",
        ),
        _ => err(
            codes::INVALID_KEY_OBJECT_TYPE,
            "Invalid key object type public, expected private.",
        ),
    }
}

/// `crypto.verify(algorithm, data, key, signature)` / `Verify.verify()`.
///
/// Private keys are accepted and their public half is used, as in Node.
/// Malformed signatures verify as `false` rather than erroring.
pub fn verify_data(
    alg: Option<&str>,
    key: &KeyObject,
    data: &[u8],
    signature: &[u8],
    rsa_padding_mode: Option<u32>,
    salt_len: Option<i32>,
    dsa_enc: Option<&str>,
) -> Result<bool> {
    let encoding = dsa_encoding(dsa_enc)?;
    let public;
    let material = if is_private(&key.material) {
        public = key.derive_public()?;
        &public.material
    } else {
        &key.material
    };
    match material {
        Material::Ed25519Public(p) => {
            if let Some(a) = alg {
                return err(codes::INVALID_DIGEST, format!("Invalid digest: {a}"));
            }
            let Ok(vk) = ed25519_dalek::VerifyingKey::from_bytes(p) else {
                return Ok(false);
            };
            Ok(ed25519_dalek::Signature::from_slice(signature)
                .is_ok_and(|s| vk.verify_strict(data, &s).is_ok()))
        }
        Material::RsaPublic { key: k, pss } => {
            let hash = sign_digest(alg)?;
            let use_pss = rsa_padding(rsa_padding_mode, *pss)?;
            let mut d = [0u8; 64];
            let n = digest_into(hash, data, &mut d);
            if !use_pss {
                let scheme = pkcs1v15_scheme(hash)?;
                return Ok(k.verify(scheme, &d[..n], signature).is_ok());
            }
            let Some(max) = pss_max_salt(k, n) else {
                return Ok(false);
            };
            let salt = match salt_len {
                None | Some(RSA_PSS_SALTLEN_AUTO) => None,
                Some(RSA_PSS_SALTLEN_DIGEST) => Some(n),
                Some(-3) => Some(max),
                Some(s) if s >= 0 => Some(s as usize),
                Some(s) => {
                    return err(
                        codes::INVALID_ARG_VALUE,
                        format!("Invalid PSS salt length: {s}"),
                    );
                }
            };
            if salt.is_some_and(|s| s > max) {
                return Ok(false);
            }
            with_rsa_digest!(hash, D => {
                let mut scheme = rsa::Pss::<D>::new_with_salt(0);
                scheme.salt_len = salt;
                Ok(k.verify(scheme, &d[..n], signature).is_ok())
            })
        }
        Material::EcPublic(k) => {
            let hash = sign_digest(alg)?;
            let mut d = [0u8; 64];
            let n = digest_into(hash, data, &mut d);
            let mut padded = [0u8; 66];
            let prehash = ecdsa_prehash(&d[..n], k.curve(), &mut padded);
            use p256::ecdsa::signature::hazmat::PrehashVerifier;
            ec_dispatch!(k, EcPublic, k, c => {
                let verifier = c::ecdsa::VerifyingKey::from(k);
                let sig = match encoding {
                    DsaEncoding::Der => c::ecdsa::Signature::from_der(signature),
                    DsaEncoding::P1363 => c::ecdsa::Signature::from_slice(signature),
                };
                Ok(sig.is_ok_and(|s| verifier.verify_prehash(prehash, &s).is_ok()))
            })
        }
        Material::Secret(_) => err(
            codes::INVALID_KEY_OBJECT_TYPE,
            "Invalid key object type secret, expected public.",
        ),
        _ => err(
            codes::UNSUPPORTED_OPERATION,
            "operation not supported for this keytype",
        ),
    }
}

/// Computes `input^e mod n` (exact modulus byte length, big-endian) for public
/// RSA operations (`publicDecrypt` and `publicEncrypt` with `RSA_NO_PADDING`).
fn rsa_public_raw(pub_key: &rsa::PublicKey, input: &[u8]) -> Result<Vec<u8>> {
    let k_len = pub_key.size();
    if input.len() != k_len {
        return err(
            codes::DATA_TOO_LARGE_FOR_KEY_SIZE,
            "data length does not match modulus size",
        );
    }
    let n_nz = pub_key.n();
    let n_bits = n_nz.bits_precision();
    let c = rsa::BoxedUint::from_be_slice(input, n_bits)
        .map_err(|_| CryptoError::new(codes::OPERATION_FAILED, "RSA input conversion failed"))?;
    if c >= **n_nz {
        return err(codes::DATA_TOO_LARGE_FOR_KEY_SIZE, "data greater than mod len");
    }
    let e_bytes = pub_key.e_bytes();
    let mut acc = rsa::BoxedUint::one_with_precision(n_bits);
    let base = c;
    for &byte in e_bytes.iter() {
        for bit in (0..8).rev() {
            #[allow(deprecated)]
            {
                acc = acc.mul(&acc).rem_vartime(n_nz);
                if (byte >> bit) & 1 != 0 {
                    acc = acc.mul(&base).rem_vartime(n_nz);
                }
            }
        }
    }
    let be = acc.to_be_bytes();
    let mut out = vec![0u8; k_len];
    if be.len() >= k_len {
        out.copy_from_slice(&be[be.len() - k_len..]);
    } else {
        out[k_len - be.len()..].copy_from_slice(&be);
    }
    Ok(out)
}

fn rsa_public_from_key(key: &KeyObject) -> Result<std::borrow::Cow<'_, rsa::PublicKey>> {
    match &key.material {
        Material::RsaPublic { key: k, .. } => Ok(std::borrow::Cow::Borrowed(k)),
        Material::RsaPrivate { key: k, .. } => Ok(std::borrow::Cow::Owned(k.to_public_key())),
        _ => err(codes::UNSUPPORTED_OPERATION, "operation not supported for this keytype"),
    }
}

fn oaep_digest(name: Option<&str>) -> Result<HashAlgorithm> {
    let alg = name.unwrap_or("sha1");
    HashAlgorithm::from_name(alg)
        .ok_or_else(|| CryptoError::new(codes::INVALID_DIGEST, format!("Invalid digest: {alg}")))
}

/// `crypto.publicEncrypt(key, buffer)`.
pub fn public_encrypt(
    key: &KeyObject,
    data: &[u8],
    padding: Option<u32>,
    oaep_hash: Option<&str>,
    oaep_label: Option<&[u8]>,
) -> Result<Vec<u8>> {
    let pub_key = rsa_public_from_key(key)?;
    match padding.unwrap_or(RSA_PKCS1_OAEP_PADDING) {
        RSA_PKCS1_OAEP_PADDING => {
            let hash = oaep_digest(oaep_hash)?;
            let label = oaep_label.unwrap_or(&[]);
            with_rsa_digest!(hash, D => {
                let scheme = rsa::Oaep::<D>::new_with_label(label.to_vec());
                pub_key
                    .encrypt(&mut getrandom::SysRng, scheme, data)
                    .map_err(|_| CryptoError::new(codes::DATA_TOO_LARGE_FOR_KEY_SIZE, "data too large for key size"))
            })
        }
        RSA_PKCS1_PADDING => pub_key
            .encrypt(&mut getrandom::SysRng, rsa::Pkcs1v15Encrypt, data)
            .map_err(|_| CryptoError::new(codes::DATA_TOO_LARGE_FOR_KEY_SIZE, "data too large for key size")),
        RSA_NO_PADDING => rsa_public_raw(&pub_key, data),
        other => err(
            codes::INVALID_ARG_VALUE,
            format!("Unsupported RSA padding mode: {other}"),
        ),
    }
}

/// `crypto.privateDecrypt(key, buffer)`.
pub fn private_decrypt(
    key: &KeyObject,
    data: &[u8],
    padding: Option<u32>,
    oaep_hash: Option<&str>,
    oaep_label: Option<&[u8]>,
) -> Result<Vec<u8>> {
    let Material::RsaPrivate { key: priv_key, .. } = &key.material else {
        return err(
            codes::UNSUPPORTED_OPERATION,
            "operation not supported for this keytype",
        );
    };
    match padding.unwrap_or(RSA_PKCS1_OAEP_PADDING) {
        RSA_PKCS1_OAEP_PADDING => {
            let hash = oaep_digest(oaep_hash)?;
            let label = oaep_label.unwrap_or(&[]);
            with_rsa_digest!(hash, D => {
                let scheme = rsa::Oaep::<D>::new_with_label(label.to_vec());
                priv_key
                    .decrypt_blinded(&mut getrandom::SysRng, scheme, data)
                    .map_err(|_| CryptoError::new(codes::OPERATION_FAILED, "oaep decoding error"))
            })
        }
        RSA_PKCS1_PADDING => priv_key
            .decrypt_blinded(&mut getrandom::SysRng, rsa::Pkcs1v15Encrypt, data)
            .map_err(|_| CryptoError::new(codes::OPERATION_FAILED, "pkcs1 decoding error")),
        other => err(
            codes::INVALID_ARG_VALUE,
            format!("Unsupported RSA padding mode: {other}"),
        ),
    }
}

/// `crypto.privateEncrypt(key, buffer)`.
pub fn private_encrypt(
    key: &KeyObject,
    data: &[u8],
    padding: Option<u32>,
) -> Result<Vec<u8>> {
    let Material::RsaPrivate { key: priv_key, .. } = &key.material else {
        return err(
            codes::UNSUPPORTED_OPERATION,
            "operation not supported for this keytype",
        );
    };
    match padding.unwrap_or(RSA_PKCS1_PADDING) {
        RSA_PKCS1_PADDING => priv_key
            .sign_with_rng(&mut getrandom::SysRng, rsa::Pkcs1v15Sign::new_unprefixed(), data)
            .map_err(|_| {
                CryptoError::new(
                    codes::DATA_TOO_LARGE_FOR_KEY_SIZE,
                    "data too large for key size",
                )
            }),
        other => err(
            codes::INVALID_ARG_VALUE,
            format!("Unsupported RSA padding mode: {other}"),
        ),
    }
}

/// `crypto.publicDecrypt(key, buffer)`.
pub fn public_decrypt(
    key: &KeyObject,
    data: &[u8],
    padding: Option<u32>,
) -> Result<Vec<u8>> {
    let pub_key = rsa_public_from_key(key)?;
    match padding.unwrap_or(RSA_PKCS1_PADDING) {
        RSA_PKCS1_PADDING => {
            let em = rsa_public_raw(&pub_key, data)?;
            // RFC 8017 PKCS#1 v1.5 block type 1: 0x00 0x01 (0xFF >= 8) 0x00 M
            if em.len() < 11 || em[0] != 0x00 || em[1] != 0x01 {
                return err(codes::OPERATION_FAILED, "block type is not 01");
            }
            let mut i = 2;
            while i < em.len() && em[i] == 0xff {
                i += 1;
            }
            if i - 2 < 8 || i >= em.len() || em[i] != 0x00 {
                return err(codes::OPERATION_FAILED, "bad pad byte count");
            }
            Ok(em[i + 1..].to_vec())
        }
        RSA_NO_PADDING => rsa_public_raw(&pub_key, data),
        other => err(
            codes::INVALID_ARG_VALUE,
            format!("Unsupported RSA padding mode: {other}"),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Fixtures generated with OpenSSL 3.6 (`openssl genpkey`, `openssl dgst`).
    const RSA_PKCS8_PEM: &str = "\
-----BEGIN PRIVATE KEY-----\n\
MIIEvAIBADANBgkqhkiG9w0BAQEFAASCBKYwggSiAgEAAoIBAQCh1Rx1CHA0cbWX\n\
kvpoMcDATu/pSNwAOeCBBw370nqwxzAT9lmZugp2F1W9OlmR31wkMhbq/fFZcdoL\n\
7Z7zzHg4L1IN3fQYDZBod3YdnkwjwGuin/5uIF8HPPSRciH/RZkR9az7oQT+6zD/\n\
BYIEAWGkCy/PiAMJpdMFploOttCpHPXFIGQGBipchBJWIbCkvMTlnd7mPv6caT4S\n\
i0ycmE39HzivPpqSN6EehbN3nvM/aJkVHP5BSS8Ucalr4u6rkt0dzF3Zo1Nw12lR\n\
PMTdJpokvkKc5RJ6QKoEahQPyf0HKEiEzkrSb2FRbnVroiRWccWCi8ojFpsvTuk+\n\
WRin53WFAgMBAAECggEAJ8Toi50hf83Sx5cruLfDS68KV4ybXeXbNTIP3mrM0kz8\n\
1GcFgVjd8cPNwuUINmgKq21wwtpZeXbYU/aWyYhdoccFNdmtvsx0iKuUx/YK9X03\n\
pj0FqDgFylBRNL30u1f15Bs44ZRiFygigAUxPH0/arICE5Cz2GbbCwgkmPmVoP0T\n\
47hBAJWCqudNl5SBaPI6iabXh2V2JM1mwxnhQ321RentfY5Vo08YmQPmSEsco0/h\n\
HpVWda5mGwhJmeaoua8eLzs5xikItxNinmyYhR2+ft+VEPOf2rTB52dj8gvsAEhw\n\
8e6Ho3VmlsBMj5kR/CkJDl8iiIF9WimxUvUdJBlkOQKBgQDaL2BvE/TzhsxLs8SI\n\
YPPyI+Q/c/7Zm/UOj8sosreb5sP0fJrROh111hoFVNkkvNX1SsiYVmHqUm9HBUEV\n\
gsy+oTi6u1Lyl4ubNVpBVHWMAgdjn9i5z/ifh4xMJVESG9Zj3rNiX1Wp01vBmmL8\n\
lMz4bRjEUiNEnR9FFDGVUqzz/QKBgQC94W8FjAW1uLaQX3+JCXdDl6ffaefWOEQX\n\
yWlVXs0QhzP2ZNUZWPsPKHqRy5BlJv60vlFACNQscWGjv37ZNqMgm2pQHDsSjNRb\n\
EpxCxccOg+XWzDz+Unkl7sGl/PPwjAMDLJCk9zkDngZQnZaicA5eAgiyF7uJF56g\n\
nRZZLcaKKQKBgECThyI5MOWm/u5k/YUz1N/U+ahCJ6q2exhdPM8F3kwZR+QjwRqt\n\
7axDux3a2A4Eifr4sFhOMNrOnTrS9klsljbRtt2ltc4xRlOgvd7aJZRTwWYeGGIe\n\
iMKGtuKOpOkMLi8O6d7ywoLqGJ07mZKSY/wfJhZtDR0wt+GVMXu1pZTtAoGAJClH\n\
nHXTLI117z7QqgdseCnspYakyU5D4YfREJoSUaB+C+GeF8qzXWqnFRcAc9MeVMud\n\
66UCy0f4gVfZz4IxROd0Mrd9pIW/d2yu56SEyUXjQqn4v7JzMf8rT/JBfsEbXcJh\n\
9ZjDeeXha/7nDh5rDgozH7+XTn96DTp9ZBRsqCkCgYAPiRVRNwlK00IwIWFpBP3B\n\
P9ek3Xv0w05ONYRP4xBidCxeJJB4+mUQxW2UMpZWpXw5UwRamf1qHwDF1mKrYbqf\n\
cvO3rW3WHF8p13H/jnNdMRwKxpABl809rS1hIcsDQHXPUp1HdvHPHPOqf5GyJlal\n\
Ta/v96XWknLZaaLqhQ/ZfA==\n\
-----END PRIVATE KEY-----\n\
";
    const RSA_SPKI_PEM: &str = "\
-----BEGIN PUBLIC KEY-----\n\
MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEAodUcdQhwNHG1l5L6aDHA\n\
wE7v6UjcADnggQcN+9J6sMcwE/ZZmboKdhdVvTpZkd9cJDIW6v3xWXHaC+2e88x4\n\
OC9SDd30GA2QaHd2HZ5MI8Brop/+biBfBzz0kXIh/0WZEfWs+6EE/usw/wWCBAFh\n\
pAsvz4gDCaXTBaZaDrbQqRz1xSBkBgYqXIQSViGwpLzE5Z3e5j7+nGk+EotMnJhN\n\
/R84rz6akjehHoWzd57zP2iZFRz+QUkvFHGpa+Luq5LdHcxd2aNTcNdpUTzE3Saa\n\
JL5CnOUSekCqBGoUD8n9ByhIhM5K0m9hUW51a6IkVnHFgovKIxabL07pPlkYp+d1\n\
hQIDAQAB\n\
-----END PUBLIC KEY-----\n\
";
    const RSA_PKCS1_PEM: &str = "\
-----BEGIN RSA PRIVATE KEY-----\n\
MIIEogIBAAKCAQEAodUcdQhwNHG1l5L6aDHAwE7v6UjcADnggQcN+9J6sMcwE/ZZ\n\
mboKdhdVvTpZkd9cJDIW6v3xWXHaC+2e88x4OC9SDd30GA2QaHd2HZ5MI8Brop/+\n\
biBfBzz0kXIh/0WZEfWs+6EE/usw/wWCBAFhpAsvz4gDCaXTBaZaDrbQqRz1xSBk\n\
BgYqXIQSViGwpLzE5Z3e5j7+nGk+EotMnJhN/R84rz6akjehHoWzd57zP2iZFRz+\n\
QUkvFHGpa+Luq5LdHcxd2aNTcNdpUTzE3SaaJL5CnOUSekCqBGoUD8n9ByhIhM5K\n\
0m9hUW51a6IkVnHFgovKIxabL07pPlkYp+d1hQIDAQABAoIBACfE6IudIX/N0seX\n\
K7i3w0uvCleMm13l2zUyD95qzNJM/NRnBYFY3fHDzcLlCDZoCqttcMLaWXl22FP2\n\
lsmIXaHHBTXZrb7MdIirlMf2CvV9N6Y9Bag4BcpQUTS99LtX9eQbOOGUYhcoIoAF\n\
MTx9P2qyAhOQs9hm2wsIJJj5laD9E+O4QQCVgqrnTZeUgWjyOomm14dldiTNZsMZ\n\
4UN9tUXp7X2OVaNPGJkD5khLHKNP4R6VVnWuZhsISZnmqLmvHi87OcYpCLcTYp5s\n\
mIUdvn7flRDzn9q0wednY/IL7ABIcPHuh6N1ZpbATI+ZEfwpCQ5fIoiBfVopsVL1\n\
HSQZZDkCgYEA2i9gbxP084bMS7PEiGDz8iPkP3P+2Zv1Do/LKLK3m+bD9Hya0Tod\n\
ddYaBVTZJLzV9UrImFZh6lJvRwVBFYLMvqE4urtS8peLmzVaQVR1jAIHY5/Yuc/4\n\
n4eMTCVREhvWY96zYl9VqdNbwZpi/JTM+G0YxFIjRJ0fRRQxlVKs8/0CgYEAveFv\n\
BYwFtbi2kF9/iQl3Q5en32nn1jhEF8lpVV7NEIcz9mTVGVj7Dyh6kcuQZSb+tL5R\n\
QAjULHFho79+2TajIJtqUBw7EozUWxKcQsXHDoPl1sw8/lJ5Je7Bpfzz8IwDAyyQ\n\
pPc5A54GUJ2WonAOXgIIshe7iReeoJ0WWS3GiikCgYBAk4ciOTDlpv7uZP2FM9Tf\n\
1PmoQieqtnsYXTzPBd5MGUfkI8Eare2sQ7sd2tgOBIn6+LBYTjDazp060vZJbJY2\n\
0bbdpbXOMUZToL3e2iWUU8FmHhhiHojChrbijqTpDC4vDune8sKC6hidO5mSkmP8\n\
HyYWbQ0dMLfhlTF7taWU7QKBgCQpR5x10yyNde8+0KoHbHgp7KWGpMlOQ+GH0RCa\n\
ElGgfgvhnhfKs11qpxUXAHPTHlTLneulAstH+IFX2c+CMUTndDK3faSFv3dsruek\n\
hMlF40Kp+L+yczH/K0/yQX7BG13CYfWYw3nl4Wv+5w4eaw4KMx+/l05/eg06fWQU\n\
bKgpAoGAD4kVUTcJStNCMCFhaQT9wT/XpN179MNOTjWET+MQYnQsXiSQePplEMVt\n\
lDKWVqV8OVMEWpn9ah8AxdZiq2G6n3Lzt61t1hxfKddx/45zXTEcCsaQAZfNPa0t\n\
YSHLA0B1z1KdR3bxzxzzqn+RsiZWpU2v7/el1pJy2Wmi6oUP2Xw=\n\
-----END RSA PRIVATE KEY-----\n\
";
    const RSA_PKCS1_PUB_PEM: &str = "\
-----BEGIN RSA PUBLIC KEY-----\n\
MIIBCgKCAQEAodUcdQhwNHG1l5L6aDHAwE7v6UjcADnggQcN+9J6sMcwE/ZZmboK\n\
dhdVvTpZkd9cJDIW6v3xWXHaC+2e88x4OC9SDd30GA2QaHd2HZ5MI8Brop/+biBf\n\
Bzz0kXIh/0WZEfWs+6EE/usw/wWCBAFhpAsvz4gDCaXTBaZaDrbQqRz1xSBkBgYq\n\
XIQSViGwpLzE5Z3e5j7+nGk+EotMnJhN/R84rz6akjehHoWzd57zP2iZFRz+QUkv\n\
FHGpa+Luq5LdHcxd2aNTcNdpUTzE3SaaJL5CnOUSekCqBGoUD8n9ByhIhM5K0m9h\n\
UW51a6IkVnHFgovKIxabL07pPlkYp+d1hQIDAQAB\n\
-----END RSA PUBLIC KEY-----\n\
";
    const RSA_PSS_KEY_PEM: &str = "\
-----BEGIN PRIVATE KEY-----\n\
MIIEuwIBADALBgkqhkiG9w0BAQoEggSnMIIEowIBAAKCAQEA1j6r7wjfSx8G5ge9\n\
iFnHVDd5Ygw4eOTYlAgmzros1LijNEYAyK0qv3nWXAS0pwmTzFzwY7Ze4TEEgq7W\n\
bEwqkJtyvvPZKzF/xoTz3MYcfSwMgbbvWUDI7Qx20oeLQxFg8w0FmdFzIfyM5cer\n\
KRyuKt/DdKMWrCDdPWk9VsvFUjoLPHI1fwQ/0fPfVBEDJf3sXDD1UEZ/prldrNyP\n\
byxuMvP5i0jpAf72OK0lHFoga8D6ZS/5b1XSsY2uN7nOMJMBQgR8zOr7Oj/aQHm/\n\
7F74DPjFYcH5nC9mp5omM0D5GC4LHDUZ5ZQuZ9s39E8lSvT92ucETYO4yKfSPVxT\n\
Yy0LywIDAQABAoIBAETiVqae7Ch7m9y3DWX7M78srO7s7fVU4xvJeSzLqGFm0jaa\n\
8WKUZuO0mUrxymHQjwBMu4/b0arG92PLMi8U2DSxflXOEnu0SRh7o+rOmddXI9hL\n\
CK7iSRgKg2PSZ+DTBCBxheT8dm+tg2HX7nzj903arz3fuAj08h1uKmYvU0zJvQ5r\n\
ceqRZAWp9zu8y+e1zpasudqmo39HxduufnxG1QTqaz8Kqeg6Y4ceapQgyYmAMbzg\n\
d55Wzr+dK+POIIYzeWad1Rp3juV8CNFHyY5UrO0lUT+7wOFuIZoygCbRXXPk1QYB\n\
4Yh+YCLNjHhqgITv8uAXEml4+YIzRCTu4wHJbX0CgYEA9fqTNXxKSI7vlTv/D0It\n\
6d6okp7Hl5Dcl6aXwOHyNhiu/hbRO6Qb9bRxEIN5KDR9dU6MyLvphXjtwc9C3SSD\n\
aOhwi+qOrBfjlwq0w6xqRmF2HTwGNVE3Qo4R2WLZMBM9EpMR2lyQQv9s3MtF7qR1\n\
f89ukZWp/zKPtszbQTc16fcCgYEA3vkg1ouq4CW+XdDNloFzZLdVm6NBzpEyZ6UJ\n\
ADU3JE8HGUmeYPsDf26gz/p8gz2gh9PCm58ZNnqgL0PRDbooXzrR0E8OhR/Vj8nD\n\
Ocicv+L31haxXaFwwcqMv5tvYZc8yETr7T0YvEkSbTCkRG2fUblwujJpf20nhrtf\n\
aaAAl80CgYEAmRAEvHqMCtyO7zE3RPpscaQxB5OwJXtqGR/8PHUc8FapxcjTCCbV\n\
ky5mUN1O7hrDmtR3PI3aAUk/waNEOzH2Z7iEGDyr7SCsaZeq5jwKoaMSCZ0JS/Iu\n\
zcZ0Cu68sXK3RTCpIlUJG/eveTEwYhCKYS7l4cfc0cVXsmuFX+6IKP8CgYBP2A42\n\
RZVO5rUgiyDTgE9+BViWfwOVoNDX5HUwqd2xFsuH9qDMQZajD05uq1fi9zKA8QeD\n\
CpnQtGCgDDzUGZFTaJCxc13Tte6XqrxJ+NiIrhHpi/6/dIwYGRwFkPd1jt6pKGUD\n\
cxlkcxYyG3T3O/oNHcaMJnk4tDGvQXGNNUqBEQKBgHvT/CEMogwHpDwjKZJCSMIi\n\
N6N32uqeobinh0b442FDAyStxTVUCxqUX2wf9d1HmRu4g9fWWvHdUbABHRzASIwq\n\
S1PzShvY340Nw+5/vjmGrhW5yjGm6aiGKrbX56T3x0VnlRdEgEcO4LgYOPrypd9Q\n\
XeAHTjP3nS5shnYxTnGL\n\
-----END PRIVATE KEY-----\n\
";
    const EC_P256_SEC1_PEM: &str = "\
-----BEGIN EC PRIVATE KEY-----\n\
MHcCAQEEIAjH9Lh+OcrLFVfP4VFTefwEPKS2q+7Lb9zIC6Z0iNXpoAoGCCqGSM49\n\
AwEHoUQDQgAEhcWZ3Hw3tY9hpfmM24xV0VGim/PqITveEp0bOO28++o/8gmD+iNw\n\
/P3SsXnFaqdQqpcPbkY9qn+M1AsyMXXD5Q==\n\
-----END EC PRIVATE KEY-----\n\
";
    const EC_P256_SPKI_PEM: &str = "\
-----BEGIN PUBLIC KEY-----\n\
MFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEhcWZ3Hw3tY9hpfmM24xV0VGim/Pq\n\
ITveEp0bOO28++o/8gmD+iNw/P3SsXnFaqdQqpcPbkY9qn+M1AsyMXXD5Q==\n\
-----END PUBLIC KEY-----\n\
";
    const EC_P384_PKCS8_PEM: &str = "\
-----BEGIN PRIVATE KEY-----\n\
MIG2AgEAMBAGByqGSM49AgEGBSuBBAAiBIGeMIGbAgEBBDC6ZJpq6IeSSR3wjlqe\n\
gPThyUaruoxwNjXfMbqqReVpzSqgTRpbb4oLesrJabv4ZSihZANiAAQStdgTQx61\n\
oKe/Vz4/TSYgs5eOh/rZgkrZzZw7xSGmL/6JyzgnD8au+niNZir2JRvigCe3pEHz\n\
du0OWGPk0pC/e5DJQxSSV3C2b8xfwkgerJkkTD//VXV/VFktdyzWnmQ=\n\
-----END PRIVATE KEY-----\n\
";
    const ED25519_PKCS8_PEM: &str = "\
-----BEGIN PRIVATE KEY-----\n\
MC4CAQAwBQYDK2VwBCIEIA8XhKyxb8Y5pG633QUaUelrO1Qtv9xTpaIqnSKrck67\n\
-----END PRIVATE KEY-----\n\
";
    const ED25519_SPKI_PEM: &str = "\
-----BEGIN PUBLIC KEY-----\n\
MCowBQYDK2VwAyEAoziT7vGyFXQ8QVY0UDr5UAQiSfy8pwwFU8d0nOOMqRc=\n\
-----END PUBLIC KEY-----\n\
";
    const X25519_PKCS8_PEM: &str = "\
-----BEGIN PRIVATE KEY-----\n\
MC4CAQAwBQYDK2VuBCIEIHA1YduBiJ9/FVxKejZsfhsHRrjUSGTncE2hwF7YDk5s\n\
-----END PRIVATE KEY-----\n\
";
    const X25519_PEER_SPKI_PEM: &str = "\
-----BEGIN PUBLIC KEY-----\n\
MCowBQYDK2VuAyEAtd7FRlK5Tcgbl3tinbc77yb9S+yCMPE4G/uxrqgfA3s=\n\
-----END PUBLIC KEY-----\n\
";
    const RSA_SHA256_PKCS1_SIG: &str = "02a2139834aeee357416075e3c24b3fdfa48af11cf5f4b924fc7ad79811f618bd6483fe778a75fdbbde5c7f811f2d5032376e62fc78f00b3821573b5eeada3f3ad939a91ceef516f8e3b0431b8d306edfbe8b0dcd31abafb9fa9224b24dbcc91bb334d54bd5433673c3cd6dde68d323a3bb27eff5747ab3d50dc813e37d5b7e2cd57085e8d5ec94da718ca85fea6138e1735ed6ffe2f5fd57767fedabd5099c300d405e78992377fd112c10779eb9567d9c209bdf859f2e0b253ea15aae985ad3047e2b5826027fb34ca0239c1728e3abe5e79876521dce56be4037cf50d62537b72b3d353cd20354939676d2dbecc01c9fcf5efbd2a08a41c43f755484c7d3b";
    const RSA_SHA256_PSS_MAX_SIG: &str = "3c54a02bf9b4b8c37f5c256d00c885fa122c8e21957dd80c5d32732247fc88cd166c9c956469c547d5f1de5d42d717121876187b4b531049005d51bbc63ac041cd2b320650f07195c8560d644c86070db2113787ed500879a51dca4e02d49d3ae7f469e0252f5f14e669d85bd4ebb12d2ef63f88b0705823ef65e223fcddc918662f795b134016bc7794a05713c9c58b57583611fca6869752719cf13a52cee2271ecdadc6cfffef470708f697adfd9ea1c6eb2b1b1452086d455167762e4ea874091d486385629897690f7b4f10d6eb860d708e8b0ce5251ce2c63934f550a9900cb754fa44c2cc8d6da19d08f738f126e9199e3c17d1b0ca24721fbf3d5a9f";
    const EC_P256_SHA256_DER_SIG: &str = "3045022100d7590b1f8b0e005d0a889011d5815b81cf7ae75f6ebf1b7d7c0cf3bf6347b42702202c458f25fa572af28062bf70a63b9406bcd92caaae3fb225232245d2bcdfe141";
    const EC_P384_SHA384_DER_SIG: &str = "306502310094914739edd3485a50db8550a185f1b7d1e8d21f09f76cf804d2e58698bf39dffe6852f8174b5969d797b8148c4af2a60230138acf2b50e1178d857bb339773ab6222577a7237bb984fd6a87920b4adb7af8f4c63dd231a8459a3fb89d642ca28786";
    const ED25519_SIG: &str = "db963ffde57c530ba388ef337bf61caa071f99583a2cc5abfce4f6ccd1751942685e6acd3e50c7c3f073ffda6c70fbde288f33e98ea57e94075c2c82269e0e00";
    const X25519_SHARED: &str = "a763d93f463be9ccf51e6a9589dff078e4bc82311ae4040e10a5591d88a61754";
    const MSG: &[u8] = b"hello node crypto";

    fn hex(s: &str) -> Vec<u8> {
        assert!(s.len() % 2 == 0, "odd hex length");
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).expect("hex"))
            .collect()
    }

    fn to_hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    fn digest_hex(alg: &str, data: &[u8]) -> String {
        to_hex(&hash(alg, data).expect("hash"))
    }

    /// Deterministic xorshift for test data (not cryptographic).
    struct TestRng(u64);
    impl TestRng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
        fn bytes(&mut self, n: usize) -> Vec<u8> {
            (0..n).map(|_| self.next() as u8).collect()
        }
    }

    // ----- Hashes -----

    #[test]
    fn md5_k_table_matches_sine_definition() {
        for (i, k) in MD5_K.iter().enumerate() {
            let expected = (((i + 1) as f64).sin().abs() * 4_294_967_296.0).floor() as u32;
            assert_eq!(*k, expected, "MD5 K[{i}]");
        }
    }

    #[test]
    fn md5_rfc1321_vectors() {
        let cases: &[(&[u8], &str)] = &[
            (b"", "d41d8cd98f00b204e9800998ecf8427e"),
            (b"a", "0cc175b9c0f1b6a831c399e269772661"),
            (b"abc", "900150983cd24fb0d6963f7d28e17f72"),
            (b"message digest", "f96b697d7cb7938d525a2f31aaf161d0"),
            (
                b"abcdefghijklmnopqrstuvwxyz",
                "c3fcd3d76192e4007dfb496cca67e13b",
            ),
            (
                b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789",
                "d174ab98d277d9f5a5611c2c9f419d9f",
            ),
            (
                b"12345678901234567890123456789012345678901234567890123456789012345678901234567890",
                "57edf4a22be3c955ac49da2e2107b67a",
            ),
        ];
        for (input, expected) in cases {
            assert_eq!(digest_hex("md5", input), *expected);
        }
        // Streaming across block boundaries in uneven chunks.
        let data = vec![b'a'; 1000];
        for chunk in [1, 3, 55, 56, 63, 64, 65, 999] {
            let mut h = HashState::new("MD5").unwrap();
            for c in data.chunks(chunk) {
                h.update(c).unwrap();
            }
            assert_eq!(
                to_hex(&h.digest().unwrap()),
                "cabe45dcc9ae5b66ba86600cca6b8ba8"
            );
        }
    }

    #[test]
    fn blake2b512_rfc7693_vectors_and_streaming() {
        assert_eq!(
            digest_hex("blake2b512", b""),
            "786a02f742015903c6c6fd852552d272912f4740e15847618a86e217f71f5419d25e1031afee585313896444934eb04b903a685b1448b755d56f701afe9be2ce"
        );
        // RFC 7693 Appendix A.
        assert_eq!(
            digest_hex("BLAKE2b512", b"abc"),
            "ba80a53f981c4d0d6a2797b69f12f6e94c212f14685ac4b74b12bb6fdbffa2d17d87c5392aab792dc252d5de4533cc9518d38aa8dbf1925ab92386edd4009923"
        );
        assert_eq!(
            digest_hex("blake2b512", &[b'a'; 128]),
            "fc6c71f688f43ea7d60817478808f3cac753e61571865c95adbc2d9122c943a76b92c2cb1047ef3fe7bf6e436ec1d0a99a9e5b216780bf7fed9d7ca91d3a8f3b"
        );
        assert_eq!(
            digest_hex("blake2b512", &[b'a'; 129]),
            "55e6e0eb418149a8af92fd9ddc99254781b2f522a131b4f4d984404b71a00e1167b8124d5dcddd4c6977b299392335d6edd303da6d344d74bbef2d38101b232b"
        );
        let data = vec![b'a'; 1000];
        for chunk in [1, 7, 127, 128, 129, 256, 1000] {
            let mut h = HashState::new("blake2b512").unwrap();
            for c in data.chunks(chunk) {
                h.update(c).unwrap();
            }
            assert_eq!(
                to_hex(&h.digest().unwrap()),
                "d6a69459fe93fc6b9537ed4336e5099e0dcca3e97290a412500ed7a0daffb03d80cf3650a20e0591f748e10c3c534945ee83d5f2c9722f1a68d98b8c01af23fd",
                "chunk {chunk}"
            );
        }
    }

    #[test]
    fn sha_family_vectors_aliases_and_copy() {
        let cases = [
            ("sha1", "a9993e364706816aba3e25717850c26c9cd0d89d"),
            (
                "sha224",
                "23097d223405d8228642a477bda255b32aadbce4bda0b3f7e36c9da7",
            ),
            (
                "sha256",
                "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            ),
            (
                "sha384",
                "cb00753f45a35e8bb5a03d699ac65007272c32ab0eded1631a8b605a43ff5bed8086072ba1e7cc2358baeca134c825a7",
            ),
            (
                "sha512",
                "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f",
            ),
            (
                "sha512-224",
                "4634270f707b6a54daae7530460842e20e37ed265ceee9a43e8924aa",
            ),
            (
                "sha512-256",
                "53048e2681941ef99b2e29b76b4c7dabe4c2d0c634fc6d46e0e2f13107e7af23",
            ),
        ];
        for (alg, expected) in cases {
            assert_eq!(digest_hex(alg, b"abc"), expected, "{alg}");
            // Streaming plus copy(): the copy and the original diverge independently.
            let mut h = HashState::new(alg).unwrap();
            h.update(b"a").unwrap();
            let mut copy = h.copy_state().unwrap();
            copy.update(b"bc").unwrap();
            h.update(b"b").unwrap();
            h.update(b"c").unwrap();
            assert_eq!(to_hex(&copy.digest().unwrap()), expected);
            assert_eq!(to_hex(&h.digest().unwrap()), expected);
            assert_eq!(h.digest().unwrap_err().code, codes::HASH_FINALIZED);
            assert_eq!(h.update(b"x").unwrap_err().code, codes::HASH_FINALIZED);
            assert_eq!(
                h.copy_state().err().map(|e| e.code),
                Some(codes::HASH_FINALIZED)
            );
        }
        let abc_256 = digest_hex("sha256", b"abc");
        for alias in ["SHA256", "sha-256", "SHA2-256", "RSA-SHA256", "sha_256"] {
            assert_eq!(digest_hex(alias, b"abc"), abc_256, "{alias}");
        }
        assert_eq!(
            HashAlgorithm::from_name("sha512/256"),
            Some(HashAlgorithm::Sha512_256)
        );
        assert_eq!(HashAlgorithm::from_name("sha3-256"), None);
        assert_eq!(
            HashState::new("whirlpool").err().unwrap().code,
            codes::EVP_UNSUPPORTED
        );
        let big = b"abc".repeat(1000);
        let mut h = HashState::new("sha512").unwrap();
        for c in big.chunks(97) {
            h.update(c).unwrap();
        }
        assert_eq!(h.digest().unwrap(), hash("sha512", &big).unwrap());
        for name in HashState::supported_hashes() {
            assert!(HashAlgorithm::from_name(name).is_some(), "{name}");
        }
    }

    // ----- HMAC -----

    fn hmac_hex(alg: &str, key: &[u8], data: &[u8]) -> String {
        let mut m = HmacState::new(alg, key).unwrap();
        m.update(data).unwrap();
        to_hex(&m.digest().unwrap())
    }

    #[test]
    fn hmac_rfc2104_rfc4231_vectors() {
        let long_msg = b"Test Using Larger Than Block-Size Key - Hash Key First";
        let jefe = b"what do ya want for nothing?";
        // RFC 2104 / RFC 2202 HMAC-MD5.
        assert_eq!(
            hmac_hex("md5", &[0x0b; 16], b"Hi There"),
            "9294727a3638bb1c13f48ef8158bfc9d"
        );
        assert_eq!(
            hmac_hex("md5", b"Jefe", jefe),
            "750c783e6ab0b503eaa86e310a5db738"
        );
        assert_eq!(
            hmac_hex("md5", &[0xaa; 80], long_msg),
            "6b1ab7fe4bd7bf8f0b62e6ce61b9d0cd"
        );
        // RFC 4231 test cases 1, 2 and 6.
        assert_eq!(
            hmac_hex("sha256", &[0x0b; 20], b"Hi There"),
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
        );
        assert_eq!(
            hmac_hex("sha256", b"Jefe", jefe),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
        assert_eq!(
            hmac_hex("sha256", &[0xaa; 131], long_msg),
            "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
        );
        assert_eq!(
            hmac_hex("sha512", &[0x0b; 20], b"Hi There"),
            "87aa7cdea5ef619d4ff0b4241a1d6cb02379f4e2ce4ec2787ad0b30545e17cdedaa833b7d6b8a702038b274eaea3f4e4be9d914eeb61f1702e696c203a126854"
        );
        assert_eq!(
            hmac_hex("sha512", b"Jefe", jefe),
            "164b7a7bfcf819e2e395fbe73b56e0a387bd64222e831fd610270cd7ea2505549758bf75c05a994a6d034f65f8f0e6fdcaeab1a34d4a6b4b636e070a38bce737"
        );
        // HMAC-BLAKE2b512 (block size 128), checked against Python's hmac.
        assert_eq!(
            hmac_hex("blake2b512", b"Jefe", jefe),
            "6ff884f8ddc2a6586b3c98a4cd6ebdf14ec10204b6710073eb5865ade37a2643b8807c1335d107ecdb9ffeaeb6828c4625ba172c66379efcd222c2de11727ab4"
        );
        assert_eq!(
            hmac_hex("blake2b512", &[0xaa; 131], long_msg),
            "a54b2943b2a20227d41ca46c0945af09bc1faefb2f49894c23aebc557fb79c4889dca74408dc865086667aedee4a3185c53a49c80b814c4c5813ea0c8b38a8f8"
        );
    }

    #[test]
    fn hmac_streaming_and_state_errors() {
        for alg in ["md5", "sha1", "sha256", "sha512", "blake2b512"] {
            let data = b"The quick brown fox jumps over the lazy dog".repeat(9);
            let expected = hmac_hex(alg, b"key", &data);
            let mut m = HmacState::new(alg, b"key").unwrap();
            for c in data.chunks(13) {
                m.update(c).unwrap();
            }
            assert_eq!(to_hex(&m.digest().unwrap()), expected);
            // Node: a second digest() returns an empty buffer; update() throws.
            assert!(m.digest().unwrap().is_empty());
            assert_eq!(m.update(b"x").unwrap_err().code, codes::HASH_FINALIZED);
        }
        assert_eq!(
            hmac_hex("md5", b"key", b"abc"),
            "d2fe98063f876b03193afb49b4979591",
            "matches `openssl dgst -md5 -hmac key`"
        );
        let e = HmacState::new("nope", b"k").err().unwrap();
        assert_eq!(e.code, codes::INVALID_DIGEST);
        assert_eq!(e.message, "Invalid digest: nope");
    }

    // ----- Random and comparison -----

    #[test]
    fn random_bytes_and_timing_safe_equal() {
        assert!(random_bytes(0).unwrap().is_empty());
        let a = random_bytes(64).unwrap();
        let b = random_bytes(64).unwrap();
        assert_eq!(a.len(), 64);
        assert_ne!(a, b);
        assert_eq!(
            random_bytes(MAX_OUTPUT_BYTES + 1).unwrap_err().code,
            codes::OUT_OF_RANGE
        );

        assert!(timing_safe_equal(b"", b"").unwrap());
        assert!(timing_safe_equal(&a, &a.clone()).unwrap());
        for i in [0, 7, 8, 63] {
            let mut c = a.clone();
            c[i] ^= 0x80;
            assert!(!timing_safe_equal(&a, &c).unwrap(), "flip at {i}");
        }
        assert!(!timing_safe_equal(b"abcdefghi", b"abcdefghj").unwrap());
        assert_eq!(
            timing_safe_equal(b"ab", b"abc").unwrap_err().code,
            codes::TIMING_SAFE_EQUAL_LENGTH
        );
    }

    // ----- KDFs -----

    #[test]
    fn pbkdf2_vectors_and_limits() {
        let p =
            |d: &str, c: u32, len: usize| to_hex(&pbkdf2(b"password", b"salt", c, len, d).unwrap());
        // RFC 6070 (SHA-1) and the widely published SHA-256/SHA-512 vectors.
        assert_eq!(p("sha1", 1, 20), "0c60c80f961f0e71f3a9b524af6012062fe037a6");
        assert_eq!(
            p("sha1", 4096, 20),
            "4b007901b765489abead49d926f721d065a429c1"
        );
        assert_eq!(
            p("sha256", 1, 32),
            "120fb6cffcf8b32c43e7225256c4f837a86548c92ccc35480805987cb70be17b"
        );
        assert_eq!(
            p("sha256", 4096, 32),
            "c5e478d59288c841aa530db6845c4c8d962893a001ce4e11a4963873aa98134a"
        );
        assert_eq!(
            p("sha512", 1, 64),
            "867f70cf1ade02cff3752599a3a53dc4af34c7a669815ae5d513554e1c8cf252c02d470a285a0501bad999bfe943c08f050235d7d68b1da55e63f73b60a57fce"
        );
        // Local RFC 8018 path (checked against Python's hashlib.pbkdf2_hmac).
        assert_eq!(
            p("md5", 1000, 40),
            "8d189946a32d883622a16ae18af0632f5791d5e7b1abb0ab1757d28ce34056140335105994495f91"
        );
        assert_eq!(
            p("blake2b512", 3, 100),
            "0543fd2a48f0d9ecdec59863cf9234bfbb1d35cc76df3ae571a069591f95f29c1c4e14d8c194c951678478d714c55544bc5c9db6a9bc19388404c00b9d77a1ce910511ec915cd39cc42fdb3c3686dcd952c911fe94ca0d410da52652fbd71e87d4678a7b"
        );
        assert!(pbkdf2(b"p", b"s", 1, 0, "sha256").unwrap().is_empty());
        assert_eq!(
            pbkdf2(b"p", b"s", 0, 32, "sha256").unwrap_err().code,
            codes::OUT_OF_RANGE
        );
        assert_eq!(
            pbkdf2(b"p", b"s", PBKDF2_MAX_ITERATIONS + 1, 32, "sha256")
                .unwrap_err()
                .code,
            codes::OUT_OF_RANGE
        );
        assert_eq!(
            pbkdf2(b"p", b"s", 1, MAX_OUTPUT_BYTES + 1, "sha256")
                .unwrap_err()
                .code,
            codes::OUT_OF_RANGE
        );
        assert_eq!(
            pbkdf2(b"p", b"s", 1, 32, "sha3").unwrap_err().code,
            codes::INVALID_DIGEST
        );
    }

    #[test]
    fn hkdf_rfc5869_vectors_and_limits() {
        let ikm22 = [0x0b; 22];
        let salt: Vec<u8> = (0u8..=0x0c).collect();
        let info: Vec<u8> = (0xf0u8..=0xf9).collect();
        // RFC 5869 A.1 (SHA-256) and A.4 (SHA-1).
        assert_eq!(
            to_hex(&hkdf("sha256", &ikm22, &salt, &info, 42).unwrap()),
            "3cb25f25faacd57a90434f64d0362f2a2d2d0a90cf1a5a4c5db02d56ecc4c5bf34007208d5b887185865"
        );
        assert_eq!(
            to_hex(&hkdf("sha1", &[0x0b; 11], &salt, &info, 42).unwrap()),
            "085a01ea1b10f36933068b56efa5ad81a4f14b822f5b091568a9cdd4f155fda2c22e422478d305f3f896"
        );
        // RFC 5869 A.3: empty salt and info.
        assert_eq!(
            to_hex(&hkdf("sha256", &ikm22, b"", b"", 42).unwrap()),
            "8da4e775a563c18f715f802a063c5a31b8a11f5c5ee1879ec3454e5f3c738d2d9d201395faa4b61a96c8"
        );
        // Local composition for MD5/BLAKE2b (checked against Python).
        assert_eq!(
            to_hex(&hkdf("md5", b"ikm", b"salt", b"info", 40).unwrap()),
            "5c12d4b902235278c26f174a54ff1b11008883a56baac283c730b869b7dffac494876f007e8bd088"
        );
        assert_eq!(
            to_hex(&hkdf("blake2b512", b"ikm", b"salt", b"info", 100).unwrap()),
            "809e2bfeb8fbf5b8d9a3c74f8947246fb09e5b54fe044814b74d241673b4ca556ec3a76f945ea377ca341116f8e918a15f59210b91297d508032325745ca5419494d02590a47c7538bf2c051f81ae1e7107310a2d6a3ceb58996e3c3c6677e21cb92215a"
        );
        assert_eq!(
            hkdf("sha256", b"k", b"", b"", 255 * 32).unwrap().len(),
            255 * 32
        );
        assert_eq!(
            hkdf("sha256", b"k", b"", b"", 255 * 32 + 1)
                .unwrap_err()
                .code,
            codes::INVALID_KEYLEN
        );
        assert_eq!(
            hkdf("sha256", b"k", b"", &[0; 1025], 32).unwrap_err().code,
            codes::OUT_OF_RANGE
        );
        assert_eq!(
            hkdf("bogus", b"k", b"", b"", 32).unwrap_err().code,
            codes::INVALID_DIGEST
        );
    }

    #[test]
    fn scrypt_rfc7914_vectors_and_limits() {
        assert_eq!(
            to_hex(&scrypt(b"", b"", 64, 16, 1, 1, 0).unwrap()),
            "77d6576238657b203b19ca42c18a0497f16b4844e3074ae8dfdffa3fede21442fcd0069ded0948f8326a753a0fc81f17e8d3e0fb2e0d3628cf35e20c38d18906"
        );
        assert_eq!(
            to_hex(&scrypt(b"password", b"NaCl", 64, 1024, 8, 16, 0).unwrap()),
            "fdbabe1c9d3472007856e7190d01e9fe7c6ad7cbc8237830e77376634b3731622eaf30d92e22a3886ff109279d9830dac727afb94a83ee6d8360cbdfa2cc0640"
        );
        // Node's defaults (N=16384, r=8, p=1) fit the default 32 MiB limit.
        assert_eq!(
            to_hex(&scrypt(b"pw", b"salt", 32, 16384, 8, 1, SCRYPT_DEFAULT_MAXMEM).unwrap()),
            "c0b515908e61334cae6d6003c00be60e2e675878c9ac8ba282e1d70c335d3012"
        );
        let code = |r: Result<Vec<u8>>| r.unwrap_err().code;
        // 128 * 8 * (16384 + 2) + 128 * 8 = 16,778,240 bytes exceeds 16 MiB.
        assert_eq!(
            code(scrypt(b"pw", b"salt", 32, 16384, 8, 1, 16 << 20)),
            codes::INVALID_SCRYPT_PARAMS
        );
        // Exactly the OpenSSL requirement is accepted.
        assert!(scrypt(b"pw", b"salt", 16, 1024, 1, 1, 128 * (1024 + 2) + 128).is_ok());
        assert_eq!(
            code(scrypt(
                b"pw",
                b"salt",
                16,
                1024,
                1,
                1,
                128 * (1024 + 2) + 127
            )),
            codes::INVALID_SCRYPT_PARAMS
        );
        // The 256 MiB hard cap applies even when maxmem allows more.
        assert_eq!(
            code(scrypt(b"pw", b"salt", 32, 1 << 20, 8, 1, u64::MAX)),
            codes::INVALID_SCRYPT_PARAMS
        );
        for (n, r, p) in [
            (0, 8, 1),
            (1, 8, 1),
            (3, 8, 1),
            (1000, 8, 1),
            (16, 0, 1),
            (16, 8, 0),
        ] {
            assert_eq!(
                code(scrypt(b"", b"", 16, n, r, p, 0)),
                codes::INVALID_SCRYPT_PARAMS
            );
        }
        // N must be below 2^(16 r); with r = 1 that is 65536.
        assert_eq!(
            code(scrypt(b"", b"", 16, 1 << 16, 1, 1, 0)),
            codes::INVALID_SCRYPT_PARAMS
        );
        // r * p must stay below 2^30, checked without overflow.
        assert_eq!(
            code(scrypt(b"", b"", 16, 2, u32::MAX, u32::MAX, 0)),
            codes::INVALID_SCRYPT_PARAMS
        );
        assert_eq!(
            code(scrypt(b"", b"", 16, 1 << 62, 1 << 20, 1, 0)),
            codes::INVALID_SCRYPT_PARAMS
        );
        assert!(scrypt(b"", b"", 0, 16, 1, 1, 0).unwrap().is_empty());
    }

    // ----- AES-GCM -----

    /// SP 800-38D Algorithm 1, bit by bit (reference only).
    fn gf128_mul_reference(x: u128, y: u128) -> u128 {
        let r = 0xe1u128 << 120;
        let (mut z, mut v) = (0u128, y);
        for i in 0..128 {
            if (x >> (127 - i)) & 1 == 1 {
                z ^= v;
            }
            v = if v & 1 == 1 { (v >> 1) ^ r } else { v >> 1 };
        }
        z
    }

    #[test]
    fn ghash_matches_reference_multiplication() {
        let halves = |v: u128| (v as u64, (v >> 64) as u64);
        let join = |(lo, hi): (u64, u64)| u128::from(hi) << 64 | u128::from(lo);
        let mut rng = TestRng(0x9e37_79b9_7f4a_7c15);
        let mut cases: Vec<(u128, u128)> = (0..500)
            .map(|_| {
                let a = u128::from(rng.next()) << 64 | u128::from(rng.next());
                let b = u128::from(rng.next()) << 64 | u128::from(rng.next());
                (a, b)
            })
            .collect();
        // Dense and sparse operands exercise the carry "holes" in bmul64.
        cases.extend([
            (u128::MAX, u128::MAX),
            (1, u128::MAX),
            (1 << 127, 1 << 127),
            (0, 5),
        ]);
        for (x, h) in cases {
            let expected = gf128_mul_reference(x, h);
            let (lo, hi) = halves(x);
            let (h0, h1) = halves(h);
            assert_eq!(
                join(gf128_mul_soft(lo, hi, h0, h1)),
                expected,
                "soft {x:x} {h:x}"
            );
            #[cfg(target_arch = "x86_64")]
            if clmul::available() {
                // SAFETY: guarded by runtime detection.
                let got = unsafe { clmul::mul(halves(x), halves(h)) };
                assert_eq!(join(got), expected, "clmul {x:x} {h:x}");
            }
        }
        // Streaming with partial blocks, on both the portable and hardware paths.
        let h = rng.bytes(16);
        let data = rng.bytes(16 * 9 + 5);
        let mut expected = 0u128;
        for block in data.chunks(16) {
            let mut b = [0u8; 16];
            b[..block.len()].copy_from_slice(block);
            expected = gf128_mul_reference(
                expected ^ u128::from_be_bytes(b),
                u128::from_be_bytes(h[..].try_into().unwrap()),
            );
        }
        for hardware in [false, true] {
            let mut g = GHash::new(h[..].try_into().unwrap());
            if hardware && !g.clmul {
                continue;
            }
            g.clmul = hardware;
            for part in data.chunks(7) {
                g.update(part);
            }
            g.pad();
            assert_eq!(
                u128::from_be_bytes(g.output()),
                expected,
                "hardware={hardware}"
            );
        }
    }

    fn aead_encrypt(
        alg: &str,
        key: &[u8],
        iv: &[u8],
        aad: &[u8],
        pt: &[u8],
        tag_len: Option<usize>,
        chunk: usize,
    ) -> (Vec<u8>, Vec<u8>) {
        let mut c = CipherState::new(alg, key, iv, true, tag_len).unwrap();
        c.set_aad(aad).unwrap();
        let mut out = Vec::new();
        for part in pt.chunks(chunk.max(1)) {
            out.extend(c.update(part).unwrap());
        }
        out.extend(c.finish().unwrap());
        (out, c.get_auth_tag().unwrap())
    }

    fn aead_decrypt(
        alg: &str,
        key: &[u8],
        iv: &[u8],
        aad: &[u8],
        ct: &[u8],
        tag: &[u8],
    ) -> Result<Vec<u8>> {
        let mut d = CipherState::new(alg, key, iv, false, None)?;
        d.set_aad(aad)?;
        d.set_auth_tag(tag)?;
        let mut out = d.update(ct)?;
        out.extend(d.finish()?);
        Ok(out)
    }

    #[test]
    fn aes_gcm_nist_vectors() {
        // GCM spec test cases 1-4 (AES-128) and 13-14 (AES-256).
        let (ct, tag) = aead_encrypt("aes-128-gcm", &[0; 16], &[0; 12], b"", b"", None, 16);
        assert!(ct.is_empty());
        assert_eq!(to_hex(&tag), "58e2fccefa7e3061367f1d57a4e7455a");
        let (ct, tag) = aead_encrypt("aes-128-gcm", &[0; 16], &[0; 12], b"", &[0; 16], None, 16);
        assert_eq!(to_hex(&ct), "0388dace60b6a392f328c2b971b2fe78");
        assert_eq!(to_hex(&tag), "ab6e47d42cec13bdf53a67b21257bddf");
        let key = hex("feffe9928665731c6d6a8f9467308308");
        let iv = hex("cafebabefacedbaddecaf888");
        let pt = hex(
            "d9313225f88406e5a55909c5aff5269a86a7a9531534f7da2e4c303d8a318a721c3c0c95956809532fcf0e2449a6b525b16aedf5aa0de657ba637b391aafd255",
        );
        let ct3 = "42831ec2217774244b7221b784d0d49ce3aa212f2c02a4e035c17e2329aca12e21d514b25466931c7d8f6a5aac84aa051ba30b396a0aac973d58e091473f5985";
        for chunk in [1, 5, 16, 17, 64] {
            let (ct, tag) = aead_encrypt("aes-128-gcm", &key, &iv, b"", &pt, None, chunk);
            assert_eq!(to_hex(&ct), ct3);
            assert_eq!(to_hex(&tag), "4d5c2af327cd64a62cf35abd2ba6fab4");
        }
        let aad = hex("feedfacedeadbeeffeedfacedeadbeefabaddad2");
        let (ct, tag) = aead_encrypt("AES-128-GCM", &key, &iv, &aad, &pt[..60], None, 7);
        assert_eq!(to_hex(&ct), &ct3[..120]);
        assert_eq!(to_hex(&tag), "5bc94fbc3221a5db94fae95ae7121a47");
        assert_eq!(
            aead_decrypt("aes-128-gcm", &key, &iv, &aad, &ct, &tag).unwrap(),
            &pt[..60]
        );

        let (ct, tag) = aead_encrypt("aes-256-gcm", &[0; 32], &[0; 12], b"", b"", None, 16);
        assert!(ct.is_empty());
        assert_eq!(to_hex(&tag), "530f8afbc74536b9a963b4f1c4cb738b");
        let (ct, tag) = aead_encrypt("aes-256-gcm", &[0; 32], &[0; 12], b"", &[0; 16], None, 16);
        assert_eq!(to_hex(&ct), "cea7403d4d606b6e074ec5d3baf39d18");
        assert_eq!(to_hex(&tag), "d0d1c8a799996bf0265b98b5d48ab919");
    }

    fn gcm_crate_reference<A, N>(key: &[u8], iv: &[u8], aad: &[u8], pt: &[u8]) -> (Vec<u8>, Vec<u8>)
    where
        A: aes::cipher::BlockCipherEncrypt
            + aes::cipher::BlockSizeUser<BlockSize = aes::cipher::consts::U16>
            + aes_gcm::KeyInit,
        N: aes::cipher::array::ArraySize,
    {
        use aes_gcm::AeadInOut;
        let cipher = aes_gcm::AesGcm::<A, N>::new_from_slice(key).unwrap();
        let nonce = aes_gcm::Nonce::<N>::try_from(iv).unwrap();
        let mut out = vec![0u8; pt.len()];
        let buf = aes_gcm::aead::inout::InOutBuf::new(pt, &mut out).unwrap();
        let tag = cipher.encrypt_inout_detached(&nonce, aad, buf).unwrap();
        (out, tag.to_vec())
    }

    #[test]
    fn aes_gcm_matches_aes_gcm_crate_for_any_iv_length() {
        use aes::cipher::consts::{U1, U8, U12, U16, U32, U60};
        let mut rng = TestRng(0x1234_5678_9abc_def1);
        for &len in &[0usize, 1, 15, 16, 17, 63, 64, 65, 200] {
            let pt = rng.bytes(len);
            let aad = rng.bytes(len % 37);
            let k128 = rng.bytes(16);
            let k256 = rng.bytes(32);
            macro_rules! check {
                ($a:ty, $alg:expr, $key:expr, $n:ty, $ivlen:expr) => {{
                    let iv = rng.bytes($ivlen);
                    let expected = gcm_crate_reference::<$a, $n>(&$key, &iv, &aad, &pt);
                    let got = aead_encrypt($alg, &$key, &iv, &aad, &pt, None, 13);
                    assert_eq!(got, expected, "{} iv {} len {}", $alg, $ivlen, len);
                    let back = aead_decrypt($alg, &$key, &iv, &aad, &got.0, &got.1).unwrap();
                    assert_eq!(back, pt);
                }};
            }
            check!(aes::Aes128, "aes-128-gcm", k128, U12, 12);
            check!(aes::Aes128, "aes-128-gcm", k128, U1, 1);
            check!(aes::Aes128, "aes-128-gcm", k128, U8, 8);
            check!(aes::Aes128, "aes-128-gcm", k128, U16, 16);
            check!(aes::Aes256, "aes-256-gcm", k256, U32, 32);
            check!(aes::Aes256, "aes-256-gcm", k256, U60, 60);
            check!(aes::Aes256, "aes-256-gcm", k256, U12, 12);
        }
        // AES-192 round trip.
        let key = rng.bytes(24);
        let (ct, tag) = aead_encrypt("aes-192-gcm", &key, &[7; 12], b"a", b"secret", None, 3);
        assert_eq!(
            aead_decrypt("aes-192-gcm", &key, &[7; 12], b"a", &ct, &tag).unwrap(),
            b"secret"
        );
    }

    #[test]
    fn aes_gcm_rejects_tampering_and_misuse() {
        let key = [0x42; 32];
        let iv = [0x24; 12];
        let (ct, tag) = aead_encrypt(
            "aes-256-gcm",
            &key,
            &iv,
            b"header",
            b"attack at dawn",
            None,
            4,
        );
        assert_eq!(
            aead_decrypt("aes-256-gcm", &key, &iv, b"header", &ct, &tag).unwrap(),
            b"attack at dawn"
        );
        let mut bad_tag = tag.clone();
        bad_tag[15] ^= 1;
        assert_eq!(
            aead_decrypt("aes-256-gcm", &key, &iv, b"header", &ct, &bad_tag)
                .unwrap_err()
                .code,
            codes::AUTH_FAILED
        );
        let mut bad_ct = ct.clone();
        bad_ct[0] ^= 1;
        assert_eq!(
            aead_decrypt("aes-256-gcm", &key, &iv, b"header", &bad_ct, &tag)
                .unwrap_err()
                .code,
            codes::AUTH_FAILED
        );
        assert_eq!(
            aead_decrypt("aes-256-gcm", &key, &iv, b"headeR", &ct, &tag)
                .unwrap_err()
                .code,
            codes::AUTH_FAILED
        );
        // Truncated tags: authTagLength 8 on both sides, and a 12-byte tag.
        let (ct8, tag8) = aead_encrypt("aes-256-gcm", &key, &iv, b"", b"short tag", Some(8), 4);
        assert_eq!(tag8.len(), 8);
        let mut d = CipherState::new("aes-256-gcm", &key, &iv, false, Some(8)).unwrap();
        assert_eq!(
            d.set_auth_tag(&tag).unwrap_err().code,
            codes::INVALID_AUTH_TAG
        );
        d.set_auth_tag(&tag8).unwrap();
        assert_eq!(d.update(&ct8).unwrap(), b"short tag");
        d.finish().unwrap();
        assert_eq!(
            aead_decrypt("aes-256-gcm", &key, &iv, b"", &ct8, &tag8).unwrap(),
            b"short tag"
        );
        // Missing tag on decrypt fails at final().
        let mut d = CipherState::new("aes-256-gcm", &key, &iv, false, None).unwrap();
        d.update(&ct).unwrap();
        assert_eq!(d.finish().unwrap_err().code, codes::AUTH_FAILED);
        assert_eq!(d.update(b"x").unwrap_err().code, codes::INVALID_STATE);
        // State machine errors.
        let mut e = CipherState::new("aes-256-gcm", &key, &iv, true, None).unwrap();
        assert_eq!(e.get_auth_tag().unwrap_err().code, codes::INVALID_STATE);
        assert_eq!(e.set_auth_tag(&tag).unwrap_err().code, codes::INVALID_STATE);
        e.update(b"data").unwrap();
        assert_eq!(e.set_aad(b"late").unwrap_err().code, codes::INVALID_STATE);
        e.finish().unwrap();
        assert_eq!(e.finish().unwrap_err().code, codes::INVALID_STATE);
        assert_eq!(e.get_auth_tag().unwrap().len(), 16);
        for bad in [0, 3, 5, 11, 17] {
            assert_eq!(
                CipherState::new("aes-256-gcm", &key, &iv, true, Some(bad))
                    .err()
                    .unwrap()
                    .code,
                codes::INVALID_AUTH_TAG,
                "tag length {bad}"
            );
        }
        assert_eq!(
            CipherState::new("aes-256-gcm", &key, &[], true, None)
                .err()
                .unwrap()
                .code,
            codes::INVALID_IV
        );
        assert_eq!(
            CipherState::new("aes-256-gcm", &key[..16], &iv, true, None)
                .err()
                .unwrap()
                .code,
            codes::INVALID_KEYLEN
        );
    }

    // ----- AES-CBC / CTR -----

    fn run_cipher(
        alg: &str,
        key: &[u8],
        iv: &[u8],
        encrypt: bool,
        padding: bool,
        data: &[u8],
        chunk: usize,
    ) -> Result<Vec<u8>> {
        let mut c = CipherState::new(alg, key, iv, encrypt, None)?;
        c.set_auto_padding(padding)?;
        let mut out = Vec::new();
        for part in data.chunks(chunk.max(1)) {
            out.extend(c.update(part)?);
        }
        out.extend(c.finish()?);
        Ok(out)
    }

    #[test]
    fn aes_cbc_vectors_streaming_and_padding() {
        let key = hex("000102030405060708090a0b0c0d0e0f");
        let key256 = [key.clone(), key.clone()].concat();
        let iv = hex("f0f1f2f3f4f5f6f7f8f9fafbfcfdfeff");
        let pt = b"The quick brown fox jumps over the lazy dog";
        // Expected values from `openssl enc -aes-{128,256}-cbc`.
        let ct128 = "639dd4c509b902e13dd2ee7500cf3af9be0e128e87ffefd09f0b8132b71d1d5750d0ced90c1f47388114f14250d31b88";
        let ct256 = "969245b1c7ed7dabaf35ae421d4f8c063c6f21779ce0296c16f6443d40b1bc16fa42ff6f61f46d4dbdfe1e9750108a68";
        for chunk in [1, 5, 15, 16, 17, 100] {
            assert_eq!(
                to_hex(&run_cipher("aes-128-cbc", &key, &iv, true, true, pt, chunk).unwrap()),
                ct128
            );
            assert_eq!(
                to_hex(&run_cipher("aes-256-cbc", &key256, &iv, true, true, pt, chunk).unwrap()),
                ct256
            );
            assert_eq!(
                run_cipher("aes-128-cbc", &key, &iv, false, true, &hex(ct128), chunk).unwrap(),
                pt
            );
            assert_eq!(
                run_cipher("aes256", &key256, &iv, false, true, &hex(ct256), chunk).unwrap(),
                pt
            );
        }
        // Block-aligned input gains a full padding block and round-trips.
        for len in [0, 16, 32] {
            let data = vec![0x5a; len];
            let ct = run_cipher("aes-192-cbc", &[1; 24], &iv, true, true, &data, 7).unwrap();
            assert_eq!(ct.len(), len + 16);
            assert_eq!(
                run_cipher("aes-192-cbc", &[1; 24], &iv, false, true, &ct, 16).unwrap(),
                data
            );
        }
        // autoPadding = false.
        let nopad = run_cipher(
            "aes-128-cbc",
            &key,
            &iv,
            true,
            false,
            b"0123456789abcdef0123456789abcdef",
            3,
        )
        .unwrap();
        assert_eq!(
            to_hex(&nopad),
            "71e21619aa870db1922c69f851b5160f5adca316ac4f5df730c577b11b73c558"
        );
        assert_eq!(
            run_cipher("aes-128-cbc", &key, &iv, false, false, &nopad, 5).unwrap(),
            b"0123456789abcdef0123456789abcdef"
        );
        assert_eq!(
            run_cipher("aes-128-cbc", &key, &iv, true, false, b"not aligned", 4)
                .unwrap_err()
                .code,
            codes::WRONG_FINAL_BLOCK_LENGTH
        );
        assert_eq!(
            run_cipher("aes-128-cbc", &key, &iv, false, true, &hex(ct128)[..40], 4)
                .unwrap_err()
                .code,
            codes::WRONG_FINAL_BLOCK_LENGTH
        );
        // Wrong key: the final block's padding is (overwhelmingly) invalid.
        assert_eq!(
            run_cipher("aes-128-cbc", &[9; 16], &iv, false, true, &hex(ct128), 16)
                .unwrap_err()
                .code,
            codes::BAD_DECRYPT
        );
        assert_eq!(
            CipherState::new("aes-128-cbc", &key, &iv[..12], true, None)
                .err()
                .unwrap()
                .code,
            codes::INVALID_IV
        );
        assert_eq!(
            CipherState::new("aes-128-cbc", &key256, &iv, true, None)
                .err()
                .unwrap()
                .code,
            codes::INVALID_KEYLEN
        );
        assert_eq!(
            CipherState::new("des-ede3-cbc", &key, &iv, true, None)
                .err()
                .unwrap()
                .code,
            codes::UNKNOWN_CIPHER
        );
        let mut c = CipherState::new("aes-128-cbc", &key, &iv, true, None).unwrap();
        assert_eq!(c.set_aad(b"x").unwrap_err().code, codes::INVALID_STATE);
        c.finish().unwrap();
        assert_eq!(
            c.set_auto_padding(false).unwrap_err().code,
            codes::INVALID_STATE
        );
    }

    #[test]
    fn pkcs7_check_is_strict() {
        let mut block = [0u8; 16];
        block[15] = 1;
        assert_eq!(pkcs7_unpadded_len(&block), Some(15));
        let full = [16u8; 16];
        assert_eq!(pkcs7_unpadded_len(&full), Some(0));
        let mut bad = [4u8; 16];
        bad[12] = 3;
        assert_eq!(pkcs7_unpadded_len(&bad), None);
        assert_eq!(pkcs7_unpadded_len(&[0u8; 16]), None);
        assert_eq!(pkcs7_unpadded_len(&[17u8; 16]), None);
    }

    #[test]
    fn aes_ctr_vectors_and_counter_wrap() {
        // NIST SP 800-38A F.5.5 (CTR-AES256.Encrypt), blocks 1-2.
        let key = hex("603deb1015ca71be2b73aef0857d77811f352c073b6108d72d9810a30914dff4");
        let iv = hex("f0f1f2f3f4f5f6f7f8f9fafbfcfdfeff");
        let pt = hex("6bc1bee22e409f96e93d7e117393172aae2d8a571e03ac9c9eb76fac45af8e51");
        let expected = "601ec313775789a5b7a7f504bbf3d228f443e3ca4d62b59aca84e990cacaf5c5";
        for chunk in [1, 7, 16, 32] {
            assert_eq!(
                to_hex(&run_cipher("aes-256-ctr", &key, &iv, true, true, &pt, chunk).unwrap()),
                expected
            );
            assert_eq!(
                run_cipher("aes-256-ctr", &key, &iv, false, true, &hex(expected), chunk).unwrap(),
                pt
            );
        }
        // The full 128-bit counter wraps like OpenSSL (`openssl enc -aes-128-ctr`).
        let key = hex("000102030405060708090a0b0c0d0e0f");
        let out = run_cipher(
            "aes-128-ctr",
            &key,
            &[0xff; 16],
            true,
            true,
            b"abcdefghijklmnopqrstuvwxyz0123456789",
            5,
        )
        .unwrap();
        assert_eq!(
            to_hex(&out),
            "5d267c56ab61e54b0dbdc9f5633ed463b7d34843f2f92cfa1635b15393fbec4c45712bac"
        );
        assert_eq!(
            CipherAlgorithm::from_name("AES-192-CTR"),
            Some(CipherAlgorithm::Aes192Ctr)
        );
        for name in CipherAlgorithm::supported_ciphers() {
            assert!(CipherAlgorithm::from_name(name).is_some(), "{name}");
        }
    }

    // ----- ChaCha20-Poly1305 -----

    #[test]
    fn poly1305_rfc8439_vector() {
        let key = hex("85d6be7857556d337f4452fe42d506a80103808afb0db2fd4abff6af4149f51b");
        let mut p = Poly1305::new(key.as_slice().try_into().unwrap());
        p.update(b"Cryptographic Forum ");
        p.update(b"Research Group");
        assert_eq!(to_hex(&p.finish()), "a8061dc1305136c6c22b8baf0c0127a9");
    }

    #[test]
    fn chacha20_poly1305_rfc8439_aead_vector() {
        let key: Vec<u8> = (0x80u8..=0x9f).collect();
        let nonce = hex("070000004041424344454647");
        let aad = hex("50515253c0c1c2c3c4c5c6c7");
        let pt = b"Ladies and Gentlemen of the class of '99: If I could offer you only one tip for the future, sunscreen would be it.";
        let expected_ct = "d31a8d34648e60db7b86afbc53ef7ec2a4aded51296e08fea9e2b5a736ee62d63dbea45e8ca9671282fafb69da92728b1a71de0a9e060b2905d6a5b67ecd3b3692ddbd7f2d778b8c9803aee328091b58fab324e4fad675945585808b4831d7bc3ff4def08e4b7a9de576d26586cec64b6116";
        let expected_tag = "1ae10b594f09e26a7e902ecbd0600691";
        for chunk in [1, 13, 64, 65, 200] {
            let (ct, tag) = aead_encrypt("chacha20-poly1305", &key, &nonce, &aad, pt, None, chunk);
            assert_eq!(to_hex(&ct), expected_ct, "chunk {chunk}");
            assert_eq!(to_hex(&tag), expected_tag);
        }
        let ct = hex(expected_ct);
        let tag = hex(expected_tag);
        assert_eq!(
            aead_decrypt("chacha20-poly1305", &key, &nonce, &aad, &ct, &tag).unwrap(),
            pt
        );
        let mut bad_tag = tag.clone();
        bad_tag[0] ^= 0x80;
        assert_eq!(
            aead_decrypt("chacha20-poly1305", &key, &nonce, &aad, &ct, &bad_tag)
                .unwrap_err()
                .code,
            codes::AUTH_FAILED
        );
        let mut bad_ct = ct.clone();
        bad_ct[100] ^= 1;
        assert_eq!(
            aead_decrypt("chacha20-poly1305", &key, &nonce, &aad, &bad_ct, &tag)
                .unwrap_err()
                .code,
            codes::AUTH_FAILED
        );
        assert_eq!(
            aead_decrypt("chacha20-poly1305", &key, &nonce, b"", &ct, &tag)
                .unwrap_err()
                .code,
            codes::AUTH_FAILED
        );
        // Empty message, AAD only, and truncated tags.
        let (ct0, tag0) = aead_encrypt(
            "chacha20-poly1305",
            &key,
            &nonce,
            b"only aad",
            b"",
            Some(10),
            1,
        );
        assert!(ct0.is_empty());
        assert_eq!(tag0.len(), 10);
        assert_eq!(
            aead_decrypt("chacha20-poly1305", &key, &nonce, b"only aad", b"", &tag0).unwrap(),
            b""
        );
        assert_eq!(
            CipherState::new("chacha20-poly1305", &key, &nonce[..8], true, None)
                .err()
                .unwrap()
                .code,
            codes::INVALID_IV
        );
        assert_eq!(
            CipherState::new("chacha20-poly1305", &key[..16], &nonce, true, None)
                .err()
                .unwrap()
                .code,
            codes::INVALID_KEYLEN
        );
    }

    // ----- Keys, signatures, key agreement -----

    fn private_pem(pem: &str) -> KeyObject {
        KeyObject::from_private_pem_or_der(pem.as_bytes(), "pem", None).unwrap()
    }

    fn public_pem(pem: &str) -> KeyObject {
        KeyObject::from_public_pem_or_der(pem.as_bytes(), "pem", None).unwrap()
    }

    fn pem_text(key: &KeyObject, ty: &str) -> String {
        String::from_utf8(key.export("pem", Some(ty)).unwrap()).unwrap()
    }

    fn sign(
        alg: Option<&str>,
        key: &KeyObject,
        padding: Option<u32>,
        salt: Option<i32>,
        enc: Option<&str>,
    ) -> Vec<u8> {
        sign_data(alg, key, MSG, padding, salt, enc).unwrap()
    }

    fn verify(
        alg: Option<&str>,
        key: &KeyObject,
        sig: &[u8],
        padding: Option<u32>,
        salt: Option<i32>,
        enc: Option<&str>,
    ) -> bool {
        verify_data(alg, key, MSG, sig, padding, salt, enc).unwrap()
    }

    #[test]
    fn rsa_2048_import_export_matches_openssl() {
        let private = private_pem(RSA_PKCS8_PEM);
        let info = private.info();
        assert_eq!(info.kind, "private");
        assert_eq!(info.asymmetric_key_type, Some("rsa"));
        assert_eq!(info.modulus_length, Some(2048));
        assert_eq!(info.public_exponent, Some(65537));
        // Byte-identical PEM output to OpenSSL for every encoding.
        assert_eq!(pem_text(&private, "pkcs8"), RSA_PKCS8_PEM);
        assert_eq!(pem_text(&private, "pkcs1"), RSA_PKCS1_PEM);
        let public = private.derive_public().unwrap();
        assert_eq!(public.info().kind, "public");
        assert_eq!(pem_text(&public, "spki"), RSA_SPKI_PEM);
        assert_eq!(pem_text(&public, "pkcs1"), RSA_PKCS1_PUB_PEM);
        // Every import path yields the same key.
        assert!(private_pem(RSA_PKCS1_PEM).equals(&private));
        assert!(public_pem(RSA_SPKI_PEM).equals(&public));
        assert!(public_pem(RSA_PKCS1_PUB_PEM).equals(&public));
        assert!(
            public_pem(RSA_PKCS8_PEM).equals(&public),
            "createPublicKey(private PEM)"
        );
        let der = private.export("der", Some("pkcs8")).unwrap();
        assert!(
            KeyObject::from_private_pem_or_der(&der, "der", Some("pkcs8"))
                .unwrap()
                .equals(&private)
        );
        let der1 = private.export("der", Some("pkcs1")).unwrap();
        assert!(
            KeyObject::from_private_pem_or_der(&der1, "der", Some("pkcs1"))
                .unwrap()
                .equals(&private)
        );
        let spki = public.export("der", Some("spki")).unwrap();
        assert!(
            KeyObject::from_public_pem_or_der(&spki, "der", Some("spki"))
                .unwrap()
                .equals(&public)
        );
        // JWK round trip.
        let jwk = private.export("jwk", None).unwrap();
        let text = std::str::from_utf8(&jwk).unwrap();
        assert!(
            text.starts_with(r#"{"kty":"RSA","n":""#),
            "Node member order"
        );
        let order: Vec<usize> = [
            r#""e":"#, r#""d":"#, r#""p":"#, r#""q":"#, r#""dp":"#, r#""dq":"#, r#""qi":"#,
        ]
        .iter()
        .map(|m| text.find(m).unwrap())
        .collect();
        assert!(order.windows(2).all(|w| w[0] < w[1]), "{text}");
        let v: serde_json::Value = serde_json::from_slice(&jwk).unwrap();
        assert_eq!(v["kty"], "RSA");
        assert_eq!(v["e"], "AQAB");
        for field in ["n", "d", "p", "q", "dp", "dq", "qi"] {
            assert!(v[field].is_string(), "{field}");
        }
        assert!(
            KeyObject::from_private_pem_or_der(&jwk, "jwk", None)
                .unwrap()
                .equals(&private)
        );
        let pub_jwk = public.export("jwk", None).unwrap();
        assert!(
            serde_json::from_slice::<serde_json::Value>(&pub_jwk)
                .unwrap()
                .get("d")
                .is_none()
        );
        assert!(
            KeyObject::from_public_pem_or_der(&pub_jwk, "jwk", None)
                .unwrap()
                .equals(&public)
        );
        assert!(!public.equals(&private));
    }

    #[test]
    fn rsa_pkcs1v15_and_pss_sign_verify() {
        let private = private_pem(RSA_PKCS8_PEM);
        let public = public_pem(RSA_SPKI_PEM);
        // PKCS#1 v1.5 is deterministic: identical to `openssl dgst -sha256 -sign`.
        let sig = sign(Some("sha256"), &private, None, None, None);
        assert_eq!(to_hex(&sig), RSA_SHA256_PKCS1_SIG);
        assert_eq!(
            sign(None, &private, Some(RSA_PKCS1_PADDING), None, None),
            sig,
            "default digest is SHA-256"
        );
        assert!(verify(Some("RSA-SHA256"), &public, &sig, None, None, None));
        assert!(
            verify(Some("sha256"), &private, &sig, None, None, None),
            "verify with a private key"
        );
        assert!(!verify(Some("sha384"), &public, &sig, None, None, None));
        let mut bad = sig.clone();
        bad[10] ^= 1;
        assert!(!verify(Some("sha256"), &public, &bad, None, None, None));
        assert!(!verify(
            Some("sha256"),
            &public,
            &sig[..100],
            None,
            None,
            None
        ));
        for alg in ["md5", "sha1", "sha224", "sha384", "sha512", "sha512-256"] {
            let s = sign(Some(alg), &private, None, None, None);
            assert!(verify(Some(alg), &public, &s, None, None, None), "{alg}");
        }
        // PSS: OpenSSL's max-salt signature verifies with auto-detected salt.
        let pss = RSA_PKCS1_PSS_PADDING;
        let openssl_pss = hex(RSA_SHA256_PSS_MAX_SIG);
        assert!(verify(
            Some("sha256"),
            &public,
            &openssl_pss,
            Some(pss),
            None,
            None
        ));
        assert!(verify(
            Some("sha256"),
            &public,
            &openssl_pss,
            Some(pss),
            Some(RSA_PSS_SALTLEN_AUTO),
            None
        ));
        assert!(verify(
            Some("sha256"),
            &public,
            &openssl_pss,
            Some(pss),
            Some(256 - 32 - 2),
            None
        ));
        assert!(!verify(
            Some("sha256"),
            &public,
            &openssl_pss,
            Some(pss),
            Some(RSA_PSS_SALTLEN_DIGEST),
            None
        ));
        assert!(
            !verify(Some("sha256"), &public, &openssl_pss, None, None, None),
            "PKCS#1 padding"
        );
        for (alg, salt) in [
            ("sha256", None),
            ("sha256", Some(RSA_PSS_SALTLEN_DIGEST)),
            ("sha1", Some(0)),
            ("sha512", Some(20)),
        ] {
            let s = sign(Some(alg), &private, Some(pss), salt, None);
            if salt != Some(0) {
                assert_ne!(
                    s,
                    sign(Some(alg), &private, Some(pss), salt, None),
                    "salted PSS is randomized"
                );
            }
            assert!(
                verify(Some(alg), &public, &s, Some(pss), salt, None),
                "{alg} {salt:?}"
            );
            assert!(
                verify(Some(alg), &public, &s, Some(pss), None, None),
                "{alg} auto"
            );
        }
        assert_eq!(
            sign_data(
                Some("sha256"),
                &private,
                MSG,
                Some(pss),
                Some(256 - 32 - 1),
                None
            )
            .unwrap_err()
            .code,
            codes::DATA_TOO_LARGE_FOR_KEY_SIZE
        );
        assert_eq!(
            sign_data(Some("blake2b512"), &private, MSG, Some(pss), None, None)
                .unwrap_err()
                .code,
            codes::INVALID_DIGEST
        );
        assert_eq!(
            sign_data(Some("sha256"), &private, MSG, Some(3), None, None)
                .unwrap_err()
                .code,
            codes::INVALID_ARG_VALUE
        );
        assert_eq!(
            sign_data(Some("sha256"), &public, MSG, None, None, None)
                .unwrap_err()
                .code,
            codes::INVALID_KEY_OBJECT_TYPE
        );
    }

    #[test]
    fn rsa_keygen_and_rsa_pss_keys() {
        let (public, private) = generate_key_pair("rsa", Some(2048), None).unwrap();
        assert_eq!(private.info().modulus_length, Some(2048));
        assert_eq!(public.info().public_exponent, Some(65537));
        let sig = sign(Some("sha256"), &private, None, None, None);
        assert!(verify(Some("sha256"), &public, &sig, None, None, None));
        assert_eq!(
            generate_key_pair("rsa", Some(512), None)
                .err()
                .unwrap()
                .code,
            codes::OUT_OF_RANGE
        );
        assert_eq!(
            generate_key_pair("rsa", Some(8192), None)
                .err()
                .unwrap()
                .code,
            codes::OUT_OF_RANGE
        );
        // RSA-PSS keys: PSS by default, PKCS#1 v1.5 refused, OID preserved.
        let (public, private) = generate_key_pair("rsa-pss", Some(1024), None).unwrap();
        assert_eq!(private.info().asymmetric_key_type, Some("rsa-pss"));
        let sig = sign(Some("sha256"), &private, None, None, None);
        assert!(verify(Some("sha256"), &public, &sig, None, None, None));
        assert!(verify(
            Some("sha256"),
            &public,
            &sig,
            Some(RSA_PKCS1_PSS_PADDING),
            None,
            None
        ));
        assert_eq!(
            sign_data(
                Some("sha256"),
                &private,
                MSG,
                Some(RSA_PKCS1_PADDING),
                None,
                None
            )
            .unwrap_err()
            .code,
            codes::INVALID_ARG_VALUE
        );
        let pkcs8 = private.export("pem", Some("pkcs8")).unwrap();
        let reimported = KeyObject::from_private_pem_or_der(&pkcs8, "pem", None).unwrap();
        assert_eq!(reimported.info().asymmetric_key_type, Some("rsa-pss"));
        assert!(reimported.equals(&private));
        let spki = public.export("der", Some("spki")).unwrap();
        let reimported = KeyObject::from_public_pem_or_der(&spki, "der", Some("spki")).unwrap();
        assert_eq!(reimported.info().asymmetric_key_type, Some("rsa-pss"));
        assert_eq!(
            private.export("pem", Some("pkcs1")).unwrap_err().code,
            codes::INCOMPATIBLE_KEY_OPTIONS
        );
        assert_eq!(
            private.export("jwk", None).unwrap_err().code,
            codes::JWK_UNSUPPORTED_KEY_TYPE
        );
        // An OpenSSL-generated RSASSA-PSS key (OID without parameters).
        let openssl_pss = private_pem(RSA_PSS_KEY_PEM);
        assert_eq!(openssl_pss.info().asymmetric_key_type, Some("rsa-pss"));
        assert_eq!(pem_text(&openssl_pss, "pkcs8"), RSA_PSS_KEY_PEM);
    }

    #[test]
    fn ec_p256_p384_p521_sign_verify_and_formats() {
        // P-256 from a SEC1 "EC PRIVATE KEY" PEM.
        let private = private_pem(EC_P256_SEC1_PEM);
        let public = public_pem(EC_P256_SPKI_PEM);
        assert_eq!(private.info().asymmetric_key_type, Some("ec"));
        assert_eq!(private.info().named_curve, Some("prime256v1"));
        assert_eq!(pem_text(&private, "sec1"), EC_P256_SEC1_PEM);
        assert_eq!(
            pem_text(&private.derive_public().unwrap(), "spki"),
            EC_P256_SPKI_PEM
        );
        let openssl_sig = hex(EC_P256_SHA256_DER_SIG);
        assert!(verify(
            Some("sha256"),
            &public,
            &openssl_sig,
            None,
            None,
            None
        ));
        assert!(verify(
            Some("sha256"),
            &private,
            &openssl_sig,
            None,
            None,
            None
        ));
        assert!(!verify(
            Some("sha256"),
            &public,
            &openssl_sig,
            None,
            None,
            Some("ieee-p1363")
        ));
        let der = sign(Some("sha256"), &private, None, None, None);
        assert!(der[0] == 0x30 && der.len() <= 72);
        assert!(verify(None, &public, &der, None, None, Some("der")));
        let p1363 = sign(Some("sha256"), &private, None, None, Some("ieee-p1363"));
        assert_eq!(p1363.len(), 64);
        assert!(verify(
            Some("sha256"),
            &public,
            &p1363,
            None,
            None,
            Some("ieee-p1363")
        ));
        assert!(!verify(Some("sha256"), &public, &p1363, None, None, None));
        assert!(!verify(Some("sha512"), &public, &der, None, None, None));
        assert_eq!(
            sign_data(None, &private, MSG, None, None, Some("raw"))
                .unwrap_err()
                .code,
            codes::INVALID_ARG_VALUE
        );
        // JWK and PKCS#8 round trips.
        let jwk = private.export("jwk", None).unwrap();
        let text = std::str::from_utf8(&jwk).unwrap();
        assert!(text.starts_with(r#"{"kty":"EC","x":""#), "{text}");
        assert!(text.contains(r#"","crv":"P-256","d":""#), "{text}");
        let v: serde_json::Value = serde_json::from_slice(&jwk).unwrap();
        assert_eq!(
            (v["kty"].as_str(), v["crv"].as_str()),
            (Some("EC"), Some("P-256"))
        );
        assert!(
            KeyObject::from_private_pem_or_der(&jwk, "jwk", None)
                .unwrap()
                .equals(&private)
        );
        let pkcs8 = private.export("der", Some("pkcs8")).unwrap();
        assert!(
            KeyObject::from_private_pem_or_der(&pkcs8, "der", None)
                .unwrap()
                .equals(&private)
        );
        let sec1 = private.export("der", Some("sec1")).unwrap();
        assert!(
            KeyObject::from_private_pem_or_der(&sec1, "der", Some("sec1"))
                .unwrap()
                .equals(&private)
        );
        assert_eq!(
            public.export("der", Some("pkcs1")).unwrap_err().code,
            codes::INCOMPATIBLE_KEY_OPTIONS
        );

        // P-384 from PKCS#8, including a short (SHA-1) digest.
        let p384 = private_pem(EC_P384_PKCS8_PEM);
        assert_eq!(p384.info().named_curve, Some("secp384r1"));
        assert_eq!(pem_text(&p384, "pkcs8"), EC_P384_PKCS8_PEM);
        let p384_pub = p384.derive_public().unwrap();
        assert!(verify(
            Some("sha384"),
            &p384_pub,
            &hex(EC_P384_SHA384_DER_SIG),
            None,
            None,
            None
        ));
        for alg in ["sha1", "sha256", "sha384", "sha512"] {
            let sig = sign(Some(alg), &p384, None, None, Some("ieee-p1363"));
            assert_eq!(sig.len(), 96);
            assert!(
                verify(Some(alg), &p384_pub, &sig, None, None, Some("ieee-p1363")),
                "{alg}"
            );
        }

        // P-521 key generation.
        let (public, private) = generate_key_pair("ec", None, Some("P-521")).unwrap();
        assert_eq!(public.info().named_curve, Some("secp521r1"));
        for alg in ["sha1", "sha512"] {
            let sig = sign(Some(alg), &private, None, None, Some("ieee-p1363"));
            assert_eq!(sig.len(), 132);
            assert!(verify(
                Some(alg),
                &public,
                &sig,
                None,
                None,
                Some("ieee-p1363")
            ));
            let der = sign(Some(alg), &private, None, None, None);
            assert!(verify(Some(alg), &public, &der, None, None, None));
        }
        let (public, private) = generate_key_pair("ec", None, Some("secp256r1")).unwrap();
        let sig = sign(None, &private, None, None, None);
        assert!(verify(None, &public, &sig, None, None, None));
        assert_eq!(
            generate_key_pair("ec", None, Some("secp256k1"))
                .err()
                .unwrap()
                .code,
            codes::INVALID_CURVE
        );
        assert_eq!(
            generate_key_pair("ec", None, None).err().unwrap().code,
            codes::INVALID_CURVE
        );
    }

    #[test]
    fn ed25519_matches_openssl_and_round_trips() {
        let private = private_pem(ED25519_PKCS8_PEM);
        let public = public_pem(ED25519_SPKI_PEM);
        assert_eq!(private.info().asymmetric_key_type, Some("ed25519"));
        assert_eq!(pem_text(&private, "pkcs8"), ED25519_PKCS8_PEM);
        assert_eq!(pem_text(&public, "spki"), ED25519_SPKI_PEM);
        // Ed25519 is deterministic: identical to `openssl pkeyutl -sign -rawin`.
        let sig = sign(None, &private, None, None, None);
        assert_eq!(to_hex(&sig), ED25519_SIG);
        assert!(verify(None, &public, &sig, None, None, None));
        assert!(verify(None, &private, &sig, None, None, None));
        let mut bad = sig.clone();
        bad[63] ^= 1;
        assert!(!verify(None, &public, &bad, None, None, None));
        assert!(!verify(None, &public, &sig[..63], None, None, None));
        assert_eq!(
            sign_data(Some("sha256"), &private, MSG, None, None, None)
                .unwrap_err()
                .code,
            codes::INVALID_DIGEST
        );
        let jwk = private.export("jwk", None).unwrap();
        let text = std::str::from_utf8(&jwk).unwrap();
        assert!(text.starts_with(r#"{"crv":"Ed25519","d":""#), "{text}");
        assert!(text.ends_with(r#"","kty":"OKP"}"#), "{text}");
        let v: serde_json::Value = serde_json::from_slice(&jwk).unwrap();
        assert_eq!(
            (v["kty"].as_str(), v["crv"].as_str()),
            (Some("OKP"), Some("Ed25519"))
        );
        assert!(
            KeyObject::from_private_pem_or_der(&jwk, "jwk", None)
                .unwrap()
                .equals(&private)
        );
        let pub_jwk = public.export("jwk", None).unwrap();
        assert!(
            KeyObject::from_public_pem_or_der(&pub_jwk, "jwk", None)
                .unwrap()
                .equals(&public)
        );
        let (public, private) = generate_key_pair("ed25519", None, None).unwrap();
        let sig = sign(None, &private, None, None, None);
        assert_eq!(sig.len(), 64);
        assert!(verify(None, &public, &sig, None, None, None));
        let der = private.export("der", Some("pkcs8")).unwrap();
        assert!(
            KeyObject::from_private_pem_or_der(&der, "der", Some("pkcs8"))
                .unwrap()
                .equals(&private)
        );
    }

    #[test]
    fn x25519_key_agreement_matches_openssl() {
        let private = private_pem(X25519_PKCS8_PEM);
        let peer = public_pem(X25519_PEER_SPKI_PEM);
        assert_eq!(private.info().asymmetric_key_type, Some("x25519"));
        assert_eq!(pem_text(&private, "pkcs8"), X25519_PKCS8_PEM);
        assert_eq!(
            to_hex(&diffie_hellman(&private, &peer).unwrap()),
            X25519_SHARED
        );
        let (a_pub, a) = generate_key_pair("x25519", None, None).unwrap();
        let (b_pub, b) = generate_key_pair("x25519", None, None).unwrap();
        assert_eq!(
            diffie_hellman(&a, &b_pub).unwrap(),
            diffie_hellman(&b, &a_pub).unwrap()
        );
        assert_eq!(
            sign_data(None, &a, MSG, None, None, None).unwrap_err().code,
            codes::UNSUPPORTED_OPERATION
        );
        // ECDH on P-384.
        let (e_pub, e) = generate_key_pair("ec", None, Some("P-384")).unwrap();
        let (f_pub, f) = generate_key_pair("ec", None, Some("P-384")).unwrap();
        assert_eq!(
            diffie_hellman(&e, &f_pub).unwrap(),
            diffie_hellman(&f, &e_pub).unwrap()
        );
        assert_eq!(
            diffie_hellman(&e, &a_pub).unwrap_err().code,
            codes::INCOMPATIBLE_KEY
        );
        let jwk = a.export("jwk", None).unwrap();
        assert!(
            KeyObject::from_private_pem_or_der(&jwk, "jwk", None)
                .unwrap()
                .equals(&a)
        );
    }

    #[test]
    fn secret_keys_and_import_errors() {
        let key = KeyObject::from_secret(b"0123456789abcdef");
        let info = key.info();
        assert_eq!((info.kind, info.symmetric_key_size), ("secret", Some(16)));
        assert_eq!(key.secret_bytes(), Some(&b"0123456789abcdef"[..]));
        assert_eq!(key.export("buffer", None).unwrap(), b"0123456789abcdef");
        assert_eq!(
            key.export("jwk", None).unwrap(),
            br#"{"kty":"oct","k":"MDEyMzQ1Njc4OWFiY2RlZg"}"#
        );
        assert!(key.equals(&KeyObject::from_secret(b"0123456789abcdef")));
        assert!(!key.equals(&KeyObject::from_secret(b"0123456789abcdeF")));
        assert_eq!(
            key.derive_public().err().unwrap().code,
            codes::INVALID_KEY_OBJECT_TYPE
        );
        assert_eq!(
            sign_data(None, &key, MSG, None, None, None)
                .unwrap_err()
                .code,
            codes::INVALID_KEY_OBJECT_TYPE
        );

        let garbage = KeyObject::from_private_pem_or_der(
            b"-----BEGIN PRIVATE KEY-----\nAAAA\n-----END PRIVATE KEY-----\n",
            "pem",
            None,
        );
        assert_eq!(garbage.err().unwrap().code, codes::OSSL_UNSUPPORTED);
        assert_eq!(
            KeyObject::from_private_pem_or_der(b"\x30\x03\x02\x01\x00", "der", None)
                .err()
                .unwrap()
                .code,
            codes::OSSL_UNSUPPORTED
        );
        let encrypted =
            b"-----BEGIN ENCRYPTED PRIVATE KEY-----\nMIIB\n-----END ENCRYPTED PRIVATE KEY-----\n";
        assert_eq!(
            KeyObject::from_private_pem_or_der(encrypted, "pem", None)
                .err()
                .unwrap()
                .code,
            codes::MISSING_PASSPHRASE
        );
        assert_eq!(
            KeyObject::from_private_pem_or_der(RSA_SPKI_PEM.as_bytes(), "pem", None)
                .err()
                .unwrap()
                .code,
            codes::OSSL_UNSUPPORTED
        );
        assert_eq!(
            KeyObject::from_private_pem_or_der(br#"{"kty":"oct","k":"AA"}"#, "jwk", None)
                .err()
                .unwrap()
                .code,
            codes::INVALID_ARG_VALUE
        );
        assert_eq!(
            KeyObject::from_public_pem_or_der(
                br#"{"kty":"EC","crv":"P-256","x":"AA","y":"AA"}"#,
                "jwk",
                None
            )
            .err()
            .unwrap()
            .code,
            codes::INVALID_JWK
        );
        assert_eq!(
            KeyObject::from_public_pem_or_der(br#"{"kty":"DSA"}"#, "jwk", None)
                .err()
                .unwrap()
                .code,
            codes::JWK_UNSUPPORTED_KEY_TYPE
        );
        // Leading text and an EC PARAMETERS block before the key are skipped.
        let with_params = format!(
            "comment\n-----BEGIN EC PARAMETERS-----\nBggqhkjOPQMBBw==\n-----END EC PARAMETERS-----\n{EC_P256_SEC1_PEM}"
        );
        assert!(private_pem(&with_params).equals(&private_pem(EC_P256_SEC1_PEM)));
    }

    #[test]
    fn argon2_rfc9106_vectors_and_limits() {
        // Basic vectors matching Node 24.22.2 crypto.argon2Sync
        assert_eq!(
            argon2("argon2d", b"password", b"somesalt", 1, 32, 64, 2, b"", b"").unwrap(),
            hex("f920d95538648465abeeba6ae06ea532ed26df314aff60150237d8fe116f62cd")
        );
        assert_eq!(
            argon2("argon2i", b"password", b"somesalt", 1, 32, 64, 2, b"", b"").unwrap(),
            hex("989da65458e8be1440ae555d0b3c8ac3a6584e0d2290b9dcc915a68a71e41c1e")
        );
        assert_eq!(
            argon2("argon2id", b"password", b"somesalt", 1, 32, 64, 2, b"", b"").unwrap(),
            hex("16a1a498734609dd01456da406de9f3d9da93e6c86c300a12fc1465214ce4922")
        );

        // RFC 9106 Section 5 official test vectors (p=4, m=32, t=3, secret, associatedData)
        let msg = [0x01u8; 32];
        let nonce = [0x02u8; 16];
        let secret = [0x03u8; 8];
        let ad = [0x04u8; 12];
        assert_eq!(
            argon2("argon2d", &msg, &nonce, 4, 32, 32, 3, &secret, &ad).unwrap(),
            hex("512b391b6f1162975371d30919734294f868e3be3984f3c1a13a4db9fabe4acb")
        );
        assert_eq!(
            argon2("argon2i", &msg, &nonce, 4, 32, 32, 3, &secret, &ad).unwrap(),
            hex("c814d9d1dc7f37aa13f0d77f2494bda1c8de6b016dd388d29952a4c4672b6ce8")
        );
        assert_eq!(
            argon2("argon2id", &msg, &nonce, 4, 32, 32, 3, &secret, &ad).unwrap(),
            hex("0d640df58d78766c08c037a34a8b53c9d01ef0452d75b65eb52520e96b01e659")
        );

        // Bounds checks
        assert_eq!(
            argon2("argon2x", b"pw", b"12345678", 1, 32, 64, 1, b"", b"").unwrap_err().code,
            codes::INVALID_ARG_VALUE
        );
        assert_eq!(
            argon2("argon2id", b"pw", b"short", 1, 32, 64, 1, b"", b"").unwrap_err().code,
            codes::OUT_OF_RANGE
        );
        assert_eq!(
            argon2("argon2id", b"pw", b"12345678", 1, 32, 4, 1, b"", b"").unwrap_err().code,
            codes::OUT_OF_RANGE
        );
        assert_eq!(
            argon2("argon2id", b"pw", b"12345678", 1, 32, ARGON2_MAX_MEMORY_KIB + 1, 1, b"", b"").unwrap_err().code,
            codes::OUT_OF_RANGE
        );
    }
}
