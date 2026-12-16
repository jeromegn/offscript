//! The guest's one cryptographically secure random generator.
//!
//! Every security-relevant consumer in the guest draws from [`fill`]: WASI
//! `random_get`, Web Crypto (`getRandomValues`, `randomUUID`, generated
//! keys), `node:crypto` `randomBytes` / `randomUUID` / `randomInt`, and the
//! Ring-0 network stack (TLS randoms and ephemeral key shares, TCP / DNS
//! seeds). `Math.random` keeps its own fast generator, seeded from here.
//!
//! **Construction.** ChaCha20 (the block function of `rand_chacha`, already
//! linked into the guest) in Bernstein's fast-key-erasure arrangement
//! (<https://blog.cr.yp.to/20170723-random.html>): one call of the block
//! function under the current 256-bit key yields [`BATCH`] bytes; the first
//! 32 replace the key and the rest are handed out once, each byte zeroed as it
//! is taken. Larger requests take a one-time 256-bit key from that buffer and
//! stream a keystream under it straight into the caller's buffer, like
//! Linux's `get_random_bytes`: AES-256-CTR on the `AES-NI` kernels of
//! [`hw_crypto`] (about 6x the throughput of the portable ChaCha20 lanes on
//! this soft-float target), or ChaCha20 without `AES-NI`. The state therefore
//! never holds a key that produced earlier output, nor output already handed
//! out (backtracking resistance).
//!
//! **Seeding.** The single seeding point is the host's `ControlPage`: the
//! kernel installs pointers to `resume_generation` and `rng_seed` once at
//! boot ([`install_seed_source`]); [`fill`] compares both on every call and,
//! when either changed (snapshot restore, reset to a template, clone; a
//! restore that keeps its generation, such as resuming a hibernated `L2`,
//! still gets a new seed), replaces the key with `SHA-256(domain || key || rng_seed)` and drops every
//! buffered byte, so no output prepared before a snapshot is ever handed out
//! after it. The host writes 256 bits from its operating system's generator
//! there on every restore and reset. The generation is only a "changed"
//! signal and is not mixed in: one state given one seed always continues the
//! same way, which keeps a deterministic VM possible. Only when no host seed
//! exists (bare-metal boot, or a host unit test without a control page) does
//! seeding fall back to `RDRAND` (and the `TSC`, which only adds uniqueness).
//! Nothing else in the guest reads hardware randomness.

use core::cell::UnsafeCell;
use core::ptr::{null_mut, read_volatile};
use core::sync::atomic::{AtomicBool, AtomicPtr, Ordering, compiler_fence};

use rand_chacha::ChaCha20Core;
use rand_chacha::rand_core::SeedableRng;
use rand_chacha::rand_core::block::BlockRngCore;

use crate::hw_crypto;

/// Bytes per ChaCha20 block-function call (`rand_chacha` computes 4 blocks).
pub const BATCH: usize = 256;
/// Bytes handed out per batch (the first 32 become the next key).
const OUT: usize = BATCH - 32;
/// Requests of at least this many bytes stream under a one-time key.
const BULK_MIN: usize = 128;

const RESEED_DOMAIN: &[u8; 32] = b"offscript guest csprng reseed v1";

/// ChaCha20 fast-key-erasure generator (no seeding policy; see [`fill`]).
#[cfg_attr(test, derive(Clone))]
pub struct FastKeyErasureRng {
    key: [u8; 32],
    buf: [u8; OUT],
    /// Bytes of `buf` already handed out (and zeroed).
    used: usize,
}

impl FastKeyErasureRng {
    /// A generator whose next batch is ChaCha20 under `key` (nonce 0,
    /// block counter 0..4).
    pub const fn from_key(key: [u8; 32]) -> Self {
        Self { key, buf: [0; OUT], used: OUT }
    }

    /// One block-function call: rekey and refill the output buffer.
    fn refill(&mut self) {
        let mut core = ChaCha20Core::from_seed(self.key);
        let mut words = <ChaCha20Core as BlockRngCore>::Results::default();
        core.generate(&mut words);
        let words = words.as_mut();
        for (i, w) in words.iter().enumerate() {
            let b = w.to_le_bytes();
            let at = i * 4;
            if at < 32 {
                self.key[at..at + 4].copy_from_slice(&b);
            } else {
                self.buf[at - 32..at - 28].copy_from_slice(&b);
            }
        }
        hw_crypto::zeroize(words);
        erase(&mut core);
        self.used = 0;
    }

    /// Fill `out` with fresh output.
    pub fn fill(&mut self, out: &mut [u8]) {
        if out.len() >= BULK_MIN {
            return self.fill_bulk(out);
        }
        let mut at = 0;
        while at < out.len() {
            if self.used == OUT {
                self.refill();
            }
            let n = (out.len() - at).min(OUT - self.used);
            let src = &mut self.buf[self.used..self.used + n];
            out[at..at + n].copy_from_slice(src);
            hw_crypto::zeroize(src);
            self.used += n;
            at += n;
        }
    }

    /// AES-256-CTR (or ChaCha20 without `AES-NI`) under a one-time key
    /// drawn from the buffered stream.
    #[inline(never)]
    fn fill_bulk(&mut self, out: &mut [u8]) {
        let mut one_time = [0u8; 32];
        self.fill(&mut one_time);
        if let Some(aes) = hw_crypto::Aes::new(&one_time) {
            hw_crypto::zeroize(&mut one_time);
            // Counter blocks 0, 1, ... (little-endian), encrypted in place.
            let whole = out.len() / 16 * 16;
            for (i, block) in out[..whole].chunks_exact_mut(16).enumerate() {
                block.copy_from_slice(&(i as u128).to_le_bytes());
            }
            aes.blocks(&mut out[..whole]);
            let tail = out.len() - whole;
            if tail > 0 {
                let mut last = ((whole / 16) as u128).to_le_bytes();
                aes.blocks(&mut last);
                out[whole..].copy_from_slice(&last[..tail]);
                hw_crypto::zeroize(&mut last);
            }
            // `Aes` zeroizes its key schedule on drop.
            return;
        }
        let mut core = ChaCha20Core::from_seed(one_time);
        hw_crypto::zeroize(&mut one_time);
        let mut words = <ChaCha20Core as BlockRngCore>::Results::default();
        for chunk in out.chunks_mut(BATCH) {
            core.generate(&mut words);
            for (dst, w) in chunk.chunks_mut(4).zip(words.as_ref()) {
                dst.copy_from_slice(&w.to_le_bytes()[..dst.len()]);
            }
        }
        hw_crypto::zeroize(words.as_mut());
        erase(&mut core);
    }

    /// Mix `material` into the key and drop every buffered byte.
    pub fn reseed(&mut self, material: &[u8]) {
        let mut h = hw_crypto::Hasher::new(2).expect("SHA-256");
        h.update(RESEED_DOMAIN);
        h.update(&self.key);
        h.update(material);
        let mut digest = [0u8; 64];
        h.finalize(&mut digest);
        self.key.copy_from_slice(&digest[..32]);
        hw_crypto::zeroize(&mut digest);
        hw_crypto::zeroize(&mut self.buf);
        self.used = OUT;
    }
}

/// Overwrite a block-function state (which holds its key) in place.
fn erase(core: &mut ChaCha20Core) {
    // SAFETY: `core` is a valid, exclusively borrowed `ChaCha20Core`; the old
    // value has no `Drop` and is overwritten with another valid value.
    unsafe { core::ptr::write_volatile(core, ChaCha20Core::from_seed([0; 32])) };
    compiler_fence(Ordering::SeqCst);
}

// ---------------------------------------------------------------------------
// The guest-wide instance and its seed source
// ---------------------------------------------------------------------------

#[cfg_attr(test, derive(Clone))]
struct Guest {
    rng: FastKeyErasureRng,
    seen_generation: u64,
    seen_seed: [u64; 4],
    seeded: bool,
}

struct GuestCell(UnsafeCell<Guest>);
// SAFETY: `LOCK` serializes every access (one vCPU in the guest; host unit
// tests run on several threads).
unsafe impl Sync for GuestCell {}

static GUEST: GuestCell = GuestCell(UnsafeCell::new(Guest {
    rng: FastKeyErasureRng::from_key([0; 32]),
    seen_generation: 0,
    seen_seed: [0; 4],
    seeded: false,
}));
static LOCK: AtomicBool = AtomicBool::new(false);
static SEED_GENERATION: AtomicPtr<u64> = AtomicPtr::new(null_mut());
static SEED_WORDS: AtomicPtr<[u64; 4]> = AtomicPtr::new(null_mut());

fn with_guest<R>(f: impl FnOnce(&mut Guest) -> R) -> R {
    while LOCK
        .compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed)
        .is_err()
    {
        core::hint::spin_loop();
    }
    // SAFETY: `LOCK` grants exclusive access.
    let r = f(unsafe { &mut *GUEST.0.get() });
    LOCK.store(false, Ordering::Release);
    r
}

/// Make the host's `ControlPage` (`resume_generation`, `rng_seed`) the seed
/// source, and seed from it now.
///
/// # Safety
/// Both pointers must stay valid for reads for the life of the guest.
pub unsafe fn install_seed_source(generation: *const u64, seed: *const [u64; 4]) {
    SEED_GENERATION.store(generation.cast_mut(), Ordering::Relaxed);
    SEED_WORDS.store(seed.cast_mut(), Ordering::Relaxed);
    with_guest(|g| {
        // SAFETY: the caller's contract.
        let (generation, seed) = unsafe { (read_volatile(generation), read_volatile(seed)) };
        reseed_from_source(g, generation, seed);
    });
}

/// What [`FastKeyErasureRng::reseed`] mixes in for `rng_seed` (little-endian
/// words; 32 more bytes of `RDRAND` / `TSC` only when the host gave none).
fn seed_material(seed: [u64; 4], material: &mut [u8; 64]) -> usize {
    for (dst, w) in material.chunks_exact_mut(8).zip(seed) {
        dst.copy_from_slice(&w.to_le_bytes());
    }
    if seed != [0; 4] {
        return 32;
    }
    // No host seed: the one place hardware randomness is read.
    let _ = hw_crypto::rdrand_fill(&mut material[32..64]);
    #[allow(unused_unsafe)]
    // SAFETY: `RDTSC` has no preconditions.
    let tsc = unsafe { core::arch::x86_64::_rdtsc() };
    for (b, t) in material[32..40].iter_mut().zip(tsc.to_le_bytes()) {
        *b ^= t;
    }
    64
}

#[cold]
#[inline(never)]
fn reseed_from_source(g: &mut Guest, generation: u64, seed: [u64; 4]) {
    let mut material = [0u8; 64];
    let n = seed_material(seed, &mut material);
    g.rng.reseed(&material[..n]);
    hw_crypto::zeroize(&mut material);
    g.seen_generation = generation;
    g.seen_seed = seed;
    g.seeded = true;
}

/// `a != b` without a `memcmp` call (the soft-float kernel's is bytewise).
#[inline(always)]
pub fn seed_differs(a: &[u64; 4], b: &[u64; 4]) -> bool {
    ((a[0] ^ b[0]) | (a[1] ^ b[1]) | (a[2] ^ b[2]) | (a[3] ^ b[3])) != 0
}

/// The host's current `(resume_generation, rng_seed)`, zero without a
/// control page.
#[inline(always)]
fn read_source() -> (u64, [u64; 4]) {
    let gen_ptr = SEED_GENERATION.load(Ordering::Relaxed);
    let seed_ptr = SEED_WORDS.load(Ordering::Relaxed);
    if gen_ptr.is_null() || seed_ptr.is_null() {
        return (0, [0; 4]);
    }
    // SAFETY: `install_seed_source`'s contract.
    unsafe { (read_volatile(gen_ptr), read_volatile(seed_ptr)) }
}

/// Fill `out` from the guest generator (reseeding first if the host changed
/// `ControlPage::resume_generation` or `rng_seed` since the last call).
pub fn fill(out: &mut [u8]) {
    if out.is_empty() {
        return;
    }
    with_guest(|g| {
        let (generation, seed) = read_source();
        if !g.seeded || generation != g.seen_generation || seed_differs(&seed, &g.seen_seed) {
            reseed_from_source(g, generation, seed);
        }
        g.rng.fill(out);
    });
}

/// A uniformly random `u64` from [`fill`].
pub fn next_u64() -> u64 {
    let mut b = [0u8; 8];
    fill(&mut b);
    u64::from_le_bytes(b)
}

#[cfg(test)]
mod tests {
    extern crate std;

    use super::*;
    use rand_chacha::rand_core::RngCore;
    use std::boxed::Box;
    use std::vec;

    /// RFC 8439 A.1 test vectors #1 and #2: ChaCha20, all-zero key and
    /// nonce, block counters 0 and 1.
    const TV1: [u8; 64] = [
        0x76, 0xb8, 0xe0, 0xad, 0xa0, 0xf1, 0x3d, 0x90, 0x40, 0x5d, 0x6a, 0xe5, 0x53, 0x86, 0xbd, 0x28,
        0xbd, 0xd2, 0x19, 0xb8, 0xa0, 0x8d, 0xed, 0x1a, 0xa8, 0x36, 0xef, 0xcc, 0x8b, 0x77, 0x0d, 0xc7,
        0xda, 0x41, 0x59, 0x7c, 0x51, 0x57, 0x48, 0x8d, 0x77, 0x24, 0xe0, 0x3f, 0xb8, 0xd8, 0x4a, 0x37,
        0x6a, 0x43, 0xb8, 0xf4, 0x15, 0x18, 0xa1, 0x1c, 0xc3, 0x87, 0xb6, 0x69, 0xb2, 0xee, 0x65, 0x86,
    ];
    const TV2: [u8; 64] = [
        0x9f, 0x07, 0xe7, 0xbe, 0x55, 0x51, 0x38, 0x7a, 0x98, 0xba, 0x97, 0x7c, 0x73, 0x2d, 0x08, 0x0d,
        0xcb, 0x0f, 0x29, 0xa0, 0x48, 0xe3, 0x65, 0x69, 0x12, 0xc6, 0x53, 0x3e, 0x32, 0xee, 0x7a, 0xed,
        0x29, 0xb7, 0x21, 0x76, 0x9c, 0xe6, 0x4e, 0x43, 0xd5, 0x71, 0x33, 0xb0, 0x74, 0xd8, 0x39, 0xd5,
        0x31, 0xed, 0x1f, 0x28, 0x51, 0x0a, 0xfb, 0x45, 0xac, 0xe1, 0x0a, 0x1f, 0x4b, 0x79, 0x4d, 0x6f,
    ];

    fn chacha20(key: [u8; 32], len: usize) -> vec::Vec<u8> {
        let mut out = vec![0u8; len];
        rand_chacha::ChaCha20Rng::from_seed(key).fill_bytes(&mut out);
        out
    }

    #[test]
    fn known_answer_and_key_erasure() {
        let mut rng = FastKeyErasureRng::from_key([0; 32]);
        let mut out = [0u8; 96];
        rng.fill(&mut out[..32]);
        rng.fill(&mut out[32..]);
        // The first 32 bytes of the batch became the key; output starts after.
        assert_eq!(out[..32], TV1[32..]);
        assert_eq!(out[32..], TV2);
        assert_eq!(rng.key, TV1[..32]);
        // Handed-out bytes are gone from the state.
        assert!(rng.buf[..96].iter().all(|&b| b == 0));
        // Draining the batch moves to the next key (ChaCha20 under TV1[..32]).
        let mut rest = [0u8; OUT - 96];
        rng.fill(&mut rest[..100]);
        rng.fill(&mut rest[100..]);
        assert_eq!(rest[..], chacha20([0; 32], BATCH)[128..]);
        let mut next = [0u8; 16];
        rng.fill(&mut next);
        let second = chacha20(TV1[..32].try_into().unwrap(), BATCH);
        assert_eq!(next, second[32..48]);
        assert_eq!(rng.key, second[..32]);
    }

    /// AES-256-CTR, counter blocks 0, 1, ... little-endian (the bulk path
    /// with `AES-NI`).
    fn aes256_ctr(key: [u8; 32], len: usize) -> vec::Vec<u8> {
        let aes = hw_crypto::Aes::new(&key).unwrap();
        let mut out = vec![0u8; len.div_ceil(16) * 16];
        for (i, b) in out.chunks_exact_mut(16).enumerate() {
            b.copy_from_slice(&(i as u128).to_le_bytes());
        }
        aes.blocks(&mut out);
        out.truncate(len);
        out
    }

    #[test]
    fn aes256_known_answer() {
        if hw_crypto::features() & hw_crypto::F_AES == 0 {
            return;
        }
        // FIPS-197 C.3.
        let key: [u8; 32] = core::array::from_fn(|i| i as u8);
        let mut block: [u8; 16] = core::array::from_fn(|i| (i as u8) * 0x11);
        hw_crypto::Aes::new(&key).unwrap().blocks(&mut block);
        assert_eq!(
            block,
            [0x8e, 0xa2, 0xb7, 0xca, 0x51, 0x67, 0x45, 0xbf, 0xea, 0xfc, 0x49, 0x90, 0x4b, 0x49, 0x60, 0x89]
        );
    }

    #[test]
    fn bulk_requests_stream_under_a_one_time_key() {
        let aes = hw_crypto::features() & hw_crypto::F_AES != 0;
        for len in [BULK_MIN, 300, 4099, 65536] {
            let mut a = FastKeyErasureRng::from_key([7; 32]);
            let mut b = a.clone();
            let mut big = vec![0u8; len];
            a.fill(&mut big);
            let mut one_time = [0u8; 32];
            b.fill(&mut one_time);
            let expected = if aes { aes256_ctr(one_time, len) } else { chacha20(one_time, len) };
            assert_eq!(big, expected, "len {len}");
            // Both continue identically: the bulk path consumed only the key.
            let (mut x, mut y) = ([0u8; 40], [0u8; 40]);
            a.fill(&mut x);
            b.fill(&mut y);
            assert_eq!(x, y);
        }
    }

    #[test]
    fn reseed_replaces_the_key_and_drops_buffered_output() {
        let mut base = FastKeyErasureRng::from_key([1; 32]);
        let mut warm = [0u8; 8];
        base.fill(&mut warm);
        let mut cont = base.clone();
        let mut expected_buffered = [0u8; 32];
        cont.fill(&mut expected_buffered);

        let draw = |material: &[u8]| {
            let mut r = base.clone();
            r.reseed(material);
            assert_eq!(r.used, OUT);
            let mut out = [0u8; 32];
            r.fill(&mut out);
            out
        };
        assert_eq!(draw(b"seed one"), draw(b"seed one"));
        assert_ne!(draw(b"seed one"), draw(b"seed two"));
        assert_ne!(draw(b"seed one"), expected_buffered);
    }

    #[test]
    fn control_page_seed_drives_the_guest_generator() {
        let generation: &'static mut u64 = Box::leak(Box::new(7));
        let seed: &'static mut [u64; 4] = Box::leak(Box::new([1, 2, 3, 4]));
        let (gen_ptr, seed_ptr) = (generation as *mut u64, seed as *mut [u64; 4]);
        let set = |g: u64, s: [u64; 4]| unsafe {
            core::ptr::write_volatile(gen_ptr, g);
            core::ptr::write_volatile(seed_ptr, s);
        };
        let draw = || {
            let mut out = [0u8; 32];
            fill(&mut out);
            out
        };
        unsafe { install_seed_source(gen_ptr, seed_ptr) };

        // Known answer for the seeding path: the installed state is the
        // all-zero key reseeded with the little-endian seed words.
        let mut model = FastKeyErasureRng::from_key([0; 32]);
        let mut words = [0u8; 32];
        for (d, w) in words.chunks_exact_mut(8).zip([1u64, 2, 3, 4]) {
            d.copy_from_slice(&w.to_le_bytes());
        }
        model.reseed(&words);
        let mut expected = [0u8; 32];
        model.fill(&mut expected);
        let snapshot = with_guest(|g| g.clone());
        let restore = || with_guest(|g| *g = snapshot.clone());
        assert_eq!(draw(), expected);
        let after = draw();

        // A restore the host did not announce repeats the stream: a new
        // generation or seed is what makes the guest reseed.
        restore();
        assert_eq!(draw(), expected);

        // Announced restores with a fresh seed diverge, and only the seed
        // matters: the same seed gives the same values whatever the
        // generation number.
        restore();
        set(8, [5, 6, 7, 8]);
        let with_seed_b = draw();
        assert_ne!(with_seed_b, expected);
        assert_ne!(with_seed_b, after);
        restore();
        set(9, [5, 6, 7, 8]);
        assert_eq!(draw(), with_seed_b);
        // A new seed alone (the snapshot's own generation, as when a
        // hibernated `L2` resumes) reseeds too.
        restore();
        set(7, [5, 6, 7, 8]);
        assert_eq!(draw(), with_seed_b);
        restore();
        set(10, [9, 9, 9, 9]);
        assert_ne!(draw(), with_seed_b);

        // No host seed (bare metal): RDRAND / TSC seeding still diverges.
        restore();
        set(11, [0; 4]);
        let a = draw();
        restore();
        set(12, [0; 4]);
        assert_ne!(draw(), a);
    }
}
