//! Differential tests of the Ring-0 kernels against RustCrypto (the crates the
//! reference `offscript` CLI uses). They run natively on the build host, so the
//! `SHA-NI` / `AES-NI` paths are exercised when the host CPU has them, and the
//! software fallbacks are exercised directly.

extern crate std;

use crate::hw_crypto::{self, F_SHA};
use hmac::{Hmac, Mac};
use sha1::Digest;
use std::vec::Vec;

fn pattern(n: usize, seed: u32) -> Vec<u8> {
    (0..n as u32)
        .map(|i| (i.wrapping_add(seed).wrapping_mul(0x9e37_79b1) >> 23) as u8)
        .collect()
}

fn reference_digest(alg: u8, data: &[u8]) -> Vec<u8> {
    match alg {
        1 => sha1::Sha1::digest(data).to_vec(),
        2 => sha2::Sha256::digest(data).to_vec(),
        3 => sha2::Sha384::digest(data).to_vec(),
        _ => sha2::Sha512::digest(data).to_vec(),
    }
}

const LENGTHS: &[usize] = &[0, 1, 3, 55, 56, 63, 64, 65, 111, 112, 127, 128, 129, 1000, 4097];

#[test]
fn digests_match_rustcrypto() {
    for alg in 1..=4u8 {
        for &n in LENGTHS {
            let data = pattern(n, n as u32 + u32::from(alg));
            let mut out = [0u8; 64];
            let len = hw_crypto::digest(alg, &data, &mut out).unwrap();
            assert_eq!(&out[..len], &reference_digest(alg, &data)[..], "alg {alg} len {n}");
            // Streaming in odd-sized pieces.
            let mut h = hw_crypto::Hasher::new(alg).unwrap();
            for piece in data.chunks(37) {
                h.update(piece);
            }
            let mut out2 = [0u8; 64];
            assert_eq!(h.finalize(&mut out2), len);
            assert_eq!(out[..len], out2[..len], "streaming alg {alg} len {n}");
        }
    }
}

#[test]
fn sha_ni_and_software_agree() {
    if hw_crypto::features() & F_SHA == 0 {
        return;
    }
    // A known answer the SHA-NI path must reproduce (FIPS 180-2 B.3 / C.3).
    let million = std::vec![b'a'; 1_000_000];
    let mut out = [0u8; 64];
    let n = hw_crypto::digest(1, &million, &mut out).unwrap();
    assert_eq!(&out[..n], &reference_digest(1, &million)[..]);
    let n = hw_crypto::digest(4, &million, &mut out).unwrap();
    assert_eq!(&out[..n], &reference_digest(4, &million)[..]);
}

#[test]
fn hmac_hkdf_pbkdf2_match_rustcrypto() {
    for &klen in &[0usize, 20, 64, 65, 128, 200] {
        let key = pattern(klen, 7);
        let data = pattern(300, 9);
        let mut out = [0u8; 64];
        let n = hw_crypto::hmac_sign(1, &key, &data, &mut out).unwrap();
        let mut r = <Hmac<sha1::Sha1>>::new_from_slice(&key).unwrap();
        r.update(&data);
        assert_eq!(&out[..n], &r.finalize().into_bytes()[..]);
        let n = hw_crypto::hmac_sign(4, &key, &data, &mut out).unwrap();
        let mut r = <Hmac<sha2::Sha512>>::new_from_slice(&key).unwrap();
        r.update(&data);
        assert_eq!(&out[..n], &r.finalize().into_bytes()[..]);
        assert_eq!(hw_crypto::hmac_verify(4, &key, &data, &out[..n]), Some(true));
        assert_eq!(hw_crypto::hmac_verify(4, &key, &data, &out[..n - 1]), Some(false));
    }

    let (ikm, salt, info) = (pattern(22, 1), pattern(13, 2), pattern(10, 3));
    let mut ours = [0u8; 100];
    let mut theirs = [0u8; 100];
    hw_crypto::hkdf(2, &ikm, &salt, &info, &mut ours).unwrap();
    hkdf::Hkdf::<sha2::Sha256>::new(Some(&salt), &ikm)
        .expand(&info, &mut theirs)
        .unwrap();
    assert_eq!(ours, theirs);

    for &(alg, iters, len) in &[(1u8, 1u32, 20usize), (1, 4096, 25), (2, 1, 64), (2, 1000, 70), (3, 50, 48), (4, 3, 100)] {
        let (pw, salt) = (pattern(11, iters), pattern(17, len as u32));
        let mut ours = std::vec![0u8; len];
        let mut theirs = std::vec![0u8; len];
        hw_crypto::pbkdf2(alg, &pw, &salt, iters, &mut ours).unwrap();
        match alg {
            1 => pbkdf2::pbkdf2_hmac::<sha1::Sha1>(&pw, &salt, iters, &mut theirs),
            2 => pbkdf2::pbkdf2_hmac::<sha2::Sha256>(&pw, &salt, iters, &mut theirs),
            3 => pbkdf2::pbkdf2_hmac::<sha2::Sha384>(&pw, &salt, iters, &mut theirs),
            _ => pbkdf2::pbkdf2_hmac::<sha2::Sha512>(&pw, &salt, iters, &mut theirs),
        }
        assert_eq!(ours, theirs, "pbkdf2 alg {alg} iters {iters} len {len}");
    }
    // RFC 6070 vector.
    let mut dk = [0u8; 20];
    hw_crypto::pbkdf2(1, b"password", b"salt", 4096, &mut dk).unwrap();
    assert_eq!(dk[..4], [0x4b, 0x00, 0x79, 0x01]);
}

#[test]
fn random_fill_covers_bulk_and_tail() {
    for &n in &[1usize, 16, 511, 512, 513, 4099, 65536] {
        let mut a = std::vec![0u8; n];
        let mut b = std::vec![0u8; n];
        if !hw_crypto::random_fill(&mut a) {
            return; // no RDRAND on this host
        }
        assert!(hw_crypto::random_fill(&mut b));
        if n >= 16 {
            assert_ne!(a, b);
            // Every 16-byte block of a bulk fill is distinct (fresh key + counter).
            let mut blocks: Vec<&[u8]> = a.chunks(16).collect();
            blocks.sort();
            blocks.dedup();
            assert_eq!(blocks.len(), n.div_ceil(16));
        }
    }
}

/// Native throughput of the kernels (`cargo test --release -- --ignored --nocapture`).
#[test]
#[ignore]
fn bench_kernels() {
    use std::time::Instant;
    let data = pattern(1 << 20, 5);
    let mut out = [0u8; 64];
    for alg in 1..=4u8 {
        let t = Instant::now();
        for _ in 0..32 {
            hw_crypto::digest(alg, &data, &mut out).unwrap();
        }
        let s = t.elapsed().as_secs_f64();
        std::println!("sha alg {alg}: {:.0} MiB/s", 32.0 / s);
    }
    for (name, path) in [("avx2", hw_crypto::F_AVX2), ("bmi2", hw_crypto::F_BMI2), ("portable", 0)] {
        let mut h = [0u64; 8];
        let t = Instant::now();
        for _ in 0..32 {
            if !hw_crypto::sha512_compress_path(path, &mut h, &data) {
                break;
            }
        }
        std::println!("sha512 compress {name}: {:.0} MiB/s", 32.0 / t.elapsed().as_secs_f64());
    }
    let t = Instant::now();
    for _ in 0..32 {
        core::hint::black_box(sha2::Sha512::digest(&data));
    }
    std::println!("sha512 RustCrypto sha2 (reference CLI): {:.0} MiB/s", 32.0 / t.elapsed().as_secs_f64());
    let mut dk = [0u8; 32];
    let t = Instant::now();
    hw_crypto::pbkdf2(2, b"pw", b"salt", 100_000, &mut dk).unwrap();
    std::println!("pbkdf2-sha256 100k: {:.2} ms", t.elapsed().as_secs_f64() * 1e3);
    let mut buf = std::vec![0u8; 65536];
    let t = Instant::now();
    for _ in 0..256 {
        hw_crypto::random_fill(&mut buf);
    }
    std::println!("random_fill 64 KiB: {:.0} MiB/s", 16.0 / t.elapsed().as_secs_f64());
}

/// Digest through each SHA-384/512 compression path with the same padding as
/// `Hasher::finalize`.
fn sha512_family_via(path: u32, alg: u8, data: &[u8]) -> Option<Vec<u8>> {
    let mut h: [u64; 8] = if alg == 3 {
        [
            0xcbbb9d5dc1059ed8, 0x629a292a367cd507, 0x9159015a3070dd17, 0x152fecd8f70e5939,
            0x67332667ffc00b31, 0x8eb44a8768581511, 0xdb0c2e0d64f98fa7, 0x47b5481dbefa4fa4,
        ]
    } else {
        [
            0x6a09e667f3bcc908, 0xbb67ae8584caa73b, 0x3c6ef372fe94f82b, 0xa54ff53a5f1d36f1,
            0x510e527fade682d1, 0x9b05688c2b3e6c1f, 0x1f83d9abfb41bd6b, 0x5be0cd19137e2179,
        ]
    };
    let mut padded = data.to_vec();
    padded.push(0x80);
    while padded.len() % 128 != 112 {
        padded.push(0);
    }
    padded.extend_from_slice(&(data.len() as u128 * 8).to_be_bytes());
    if !hw_crypto::sha512_compress_path(path, &mut h, &padded) {
        return None;
    }
    let n = if alg == 3 { 6 } else { 8 };
    Some(h[..n].iter().flat_map(|w| w.to_be_bytes()).collect())
}

#[test]
fn sha384_512_avx2_bmi2_and_portable_match_rustcrypto() {
    let paths = [hw_crypto::F_AVX2, hw_crypto::F_BMI2, 0];
    let mut ran = [0usize; 3];
    let lengths = [0usize, 1, 111, 112, 127, 128, 129, 239, 240, 255, 256, 257, 1000, 4096, 4097, 65_536 + 77];
    for alg in [3u8, 4] {
        for &n in &lengths {
            // Unaligned input (the kernel uses unaligned `vmovdqu` loads).
            for misalign in [0usize, 1, 7] {
                let buf = pattern(n + misalign, n as u32 ^ u32::from(alg) << 8 ^ misalign as u32);
                let data = &buf[misalign..];
                let want = reference_digest(alg, data);
                for (i, &path) in paths.iter().enumerate() {
                    if let Some(got) = sha512_family_via(path, alg, data) {
                        assert_eq!(got, want, "path {path:#x} alg {alg} len {n} misalign {misalign}");
                        ran[i] += 1;
                    }
                }
                let mut out = [0u8; 64];
                let len = hw_crypto::digest(alg, data, &mut out).unwrap();
                assert_eq!(&out[..len], &want[..], "dispatch alg {alg} len {n}");
            }
        }
    }
    assert!(ran[2] > 0);
    std::println!(
        "SHA-384/512 paths checked: avx2={} bmi2={} portable={} (features {:#x})",
        ran[0],
        ran[1],
        ran[2],
        hw_crypto::features()
    );
}

#[test]
fn sha512_paths_agree_on_arbitrary_states_and_block_counts() {
    // Raw compression from non-standard chaining values over 1..=9 blocks.
    let mut seed = 0x0123_4567_89ab_cdefu64;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    for blocks in 1..=9usize {
        for _ in 0..8 {
            let state: [u64; 8] = core::array::from_fn(|_| next());
            let data: Vec<u8> = (0..blocks * 128).map(|_| next() as u8).collect();
            let mut want = state;
            assert!(hw_crypto::sha512_compress_path(0, &mut want, &data));
            for path in [hw_crypto::F_AVX2, hw_crypto::F_BMI2] {
                let mut got = state;
                if hw_crypto::sha512_compress_path(path, &mut got, &data) {
                    assert_eq!(got, want, "path {path:#x} blocks {blocks}");
                }
            }
        }
    }
}
