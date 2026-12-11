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
