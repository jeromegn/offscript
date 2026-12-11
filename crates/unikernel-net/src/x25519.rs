//! RFC 7748 X25519 in constant-time integer arithmetic.
//!
//! Field elements mod `p = 2^255 - 19` are five 51-bit limbs (`u64`), with
//! products accumulated in `u128`. It uses no floating point, SIMD or
//! lookup tables, so it builds for the soft-float `x86_64-unknown-none`
//! guest target. `curve25519-dalek` cannot be used there because it picks an
//! AVX2 backend on x86_64.
//!
//! The scalar ladder runs exactly 255 iterations with a branch-free
//! conditional swap, and inversion is a fixed addition chain, so the
//! sequence of operations does not depend on secret data.

type Fe = [u64; 5];

const MASK: u64 = (1 << 51) - 1;
/// `(A - 2) / 4` for curve25519.
const A24: u64 = 121_665;
/// `4p`, added before subtracting so limbs never underflow.
const FOUR_P: Fe = [
    0x1f_ffff_ffff_ffb4,
    0x1f_ffff_ffff_fffc,
    0x1f_ffff_ffff_fffc,
    0x1f_ffff_ffff_fffc,
    0x1f_ffff_ffff_fffc,
];

/// The base point `u = 9`.
pub const BASEPOINT: [u8; 32] = {
    let mut b = [0u8; 32];
    b[0] = 9;
    b
};

#[inline(always)]
fn load8(b: &[u8; 32], i: usize) -> u64 {
    let mut w = [0u8; 8];
    w.copy_from_slice(&b[i..i + 8]);
    u64::from_le_bytes(w)
}

/// Decode a little-endian `u` coordinate, ignoring the top bit (RFC 7748 §5).
fn fe_from_bytes(b: &[u8; 32]) -> Fe {
    [
        load8(b, 0) & MASK,
        (load8(b, 6) >> 3) & MASK,
        (load8(b, 12) >> 6) & MASK,
        (load8(b, 19) >> 1) & MASK,
        (load8(b, 24) >> 12) & MASK,
    ]
}

#[inline(always)]
fn carry(mut h: Fe) -> Fe {
    let mut c;
    c = h[0] >> 51;
    h[0] &= MASK;
    h[1] += c;
    c = h[1] >> 51;
    h[1] &= MASK;
    h[2] += c;
    c = h[2] >> 51;
    h[2] &= MASK;
    h[3] += c;
    c = h[3] >> 51;
    h[3] &= MASK;
    h[4] += c;
    c = h[4] >> 51;
    h[4] &= MASK;
    h[0] += c * 19;
    h
}

/// Canonical little-endian encoding (fully reduced mod `p`).
fn fe_to_bytes(h: &Fe) -> [u8; 32] {
    let mut h = carry(carry(*h));
    // `q` = 1 iff h >= p.
    let mut q = (h[0] + 19) >> 51;
    q = (h[1] + q) >> 51;
    q = (h[2] + q) >> 51;
    q = (h[3] + q) >> 51;
    q = (h[4] + q) >> 51;
    h[0] += 19 * q;
    let mut c = h[0] >> 51;
    h[0] &= MASK;
    h[1] += c;
    c = h[1] >> 51;
    h[1] &= MASK;
    h[2] += c;
    c = h[2] >> 51;
    h[2] &= MASK;
    h[3] += c;
    c = h[3] >> 51;
    h[3] &= MASK;
    h[4] += c;
    h[4] &= MASK;
    let mut out = [0u8; 32];
    let (mut acc, mut bits, mut i) = (0u128, 0u32, 0usize);
    for limb in h {
        acc |= u128::from(limb) << bits;
        bits += 51;
        while bits >= 8 {
            out[i] = acc as u8;
            acc >>= 8;
            bits -= 8;
            i += 1;
        }
    }
    out[31] = acc as u8;
    out
}

#[inline(always)]
fn add(a: &Fe, b: &Fe) -> Fe {
    carry([a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3], a[4] + b[4]])
}

#[inline(always)]
fn sub(a: &Fe, b: &Fe) -> Fe {
    carry([
        a[0] + FOUR_P[0] - b[0],
        a[1] + FOUR_P[1] - b[1],
        a[2] + FOUR_P[2] - b[2],
        a[3] + FOUR_P[3] - b[3],
        a[4] + FOUR_P[4] - b[4],
    ])
}

#[inline(always)]
fn m(a: u64, b: u64) -> u128 {
    u128::from(a) * u128::from(b)
}

fn reduce_wide(r: [u128; 5]) -> Fe {
    let [mut r0, mut r1, mut r2, mut r3, mut r4] = r;
    r1 += r0 >> 51;
    r2 += r1 >> 51;
    r3 += r2 >> 51;
    r4 += r3 >> 51;
    let c = (r4 >> 51) as u64;
    r0 = (r0 as u64 & MASK) as u128 + u128::from(c) * 19;
    let mut h = [
        r0 as u64 & MASK,
        r1 as u64 & MASK,
        r2 as u64 & MASK,
        r3 as u64 & MASK,
        r4 as u64 & MASK,
    ];
    h[1] += (r0 >> 51) as u64;
    h
}

fn mul(a: &Fe, b: &Fe) -> Fe {
    let (b1, b2, b3, b4) = (b[1] * 19, b[2] * 19, b[3] * 19, b[4] * 19);
    reduce_wide([
        m(a[0], b[0]) + m(a[1], b4) + m(a[2], b3) + m(a[3], b2) + m(a[4], b1),
        m(a[0], b[1]) + m(a[1], b[0]) + m(a[2], b4) + m(a[3], b3) + m(a[4], b2),
        m(a[0], b[2]) + m(a[1], b[1]) + m(a[2], b[0]) + m(a[3], b4) + m(a[4], b3),
        m(a[0], b[3]) + m(a[1], b[2]) + m(a[2], b[1]) + m(a[3], b[0]) + m(a[4], b4),
        m(a[0], b[4]) + m(a[1], b[3]) + m(a[2], b[2]) + m(a[3], b[1]) + m(a[4], b[0]),
    ])
}

#[inline(always)]
fn sq(a: &Fe) -> Fe {
    mul(a, a)
}

fn sq_n(a: &Fe, n: u32) -> Fe {
    let mut r = sq(a);
    for _ in 1..n {
        r = sq(&r);
    }
    r
}

fn mul_small(a: &Fe, k: u64) -> Fe {
    reduce_wide([m(a[0], k), m(a[1], k), m(a[2], k), m(a[3], k), m(a[4], k)])
}

/// `z^(p-2)` through the fixed ref10 addition chain.
fn invert(z: &Fe) -> Fe {
    let z2 = sq(z);
    let z9 = mul(&sq_n(&z2, 2), z);
    let z11 = mul(&z9, &z2);
    let z_5_0 = mul(&sq(&z11), &z9);
    let z_10_0 = mul(&sq_n(&z_5_0, 5), &z_5_0);
    let z_20_0 = mul(&sq_n(&z_10_0, 10), &z_10_0);
    let z_40_0 = mul(&sq_n(&z_20_0, 20), &z_20_0);
    let z_50_0 = mul(&sq_n(&z_40_0, 10), &z_10_0);
    let z_100_0 = mul(&sq_n(&z_50_0, 50), &z_50_0);
    let z_200_0 = mul(&sq_n(&z_100_0, 100), &z_100_0);
    let z_250_0 = mul(&sq_n(&z_200_0, 50), &z_50_0);
    mul(&sq_n(&z_250_0, 5), &z11)
}

#[inline(always)]
fn cswap(swap: u64, a: &mut Fe, b: &mut Fe) {
    let mask = 0u64.wrapping_sub(swap);
    for i in 0..5 {
        let t = mask & (a[i] ^ b[i]);
        a[i] ^= t;
        b[i] ^= t;
    }
}

/// Clamp a 32-byte secret scalar (RFC 7748 `decodeScalar25519`).
pub fn clamp(k: &mut [u8; 32]) {
    k[0] &= 248;
    k[31] &= 127;
    k[31] |= 64;
}

/// RFC 7748 `X25519(k, u)`; the scalar is clamped internally.
pub fn x25519(scalar: &[u8; 32], u: &[u8; 32]) -> [u8; 32] {
    let mut k = *scalar;
    clamp(&mut k);
    let x1 = fe_from_bytes(u);
    let (mut x2, mut z2): (Fe, Fe) = ([1, 0, 0, 0, 0], [0; 5]);
    let (mut x3, mut z3): (Fe, Fe) = (x1, [1, 0, 0, 0, 0]);
    let mut swap = 0u64;
    for t in (0..255).rev() {
        let bit = u64::from((k[t >> 3] >> (t & 7)) & 1);
        swap ^= bit;
        cswap(swap, &mut x2, &mut x3);
        cswap(swap, &mut z2, &mut z3);
        swap = bit;
        let a = add(&x2, &z2);
        let aa = sq(&a);
        let b = sub(&x2, &z2);
        let bb = sq(&b);
        let e = sub(&aa, &bb);
        let c = add(&x3, &z3);
        let d = sub(&x3, &z3);
        let da = mul(&d, &a);
        let cb = mul(&c, &b);
        x3 = sq(&add(&da, &cb));
        z3 = mul(&x1, &sq(&sub(&da, &cb)));
        x2 = mul(&aa, &bb);
        z2 = mul(&e, &add(&aa, &mul_small(&e, A24)));
    }
    cswap(swap, &mut x2, &mut x3);
    cswap(swap, &mut z2, &mut z3);
    let out = fe_to_bytes(&mul(&x2, &invert(&z2)));
    for b in k.iter_mut() {
        // Best-effort scrub of the clamped copy.
        unsafe { core::ptr::write_volatile(b, 0) };
    }
    out
}

/// The public key for `secret` (`X25519(secret, 9)`).
pub fn public_key(secret: &[u8; 32]) -> [u8; 32] {
    x25519(secret, &BASEPOINT)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex32(s: &str) -> [u8; 32] {
        let mut out = [0u8; 32];
        for (i, b) in out.iter_mut().enumerate() {
            *b = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap();
        }
        out
    }

    #[test]
    fn rfc7748_section_5_2_vectors() {
        assert_eq!(
            x25519(
                &hex32("a546e36bf0527c9d3b16154b82465edd62144c0ac1fc5a18506a2244ba449ac4"),
                &hex32("e6db6867583030db3594c1a424b15f7c726624ec26b3353b10a903a6d0ab1c4c"),
            ),
            hex32("c3da55379de9c6908e94ea4df28d084f32eccf03491c71f754b4075577a28552")
        );
        assert_eq!(
            x25519(
                &hex32("4b66e9d4d1b4673c5ad22691957d6af5c11b6421e0ea01d42ca4169e7918ba0d"),
                &hex32("e5210f12786811d3f4b7959d0538ae2c31dbe7106fc03c3efc4cd549c715a493"),
            ),
            hex32("95cbde9476e8907d7aade45cb4b873f88b595a68799fa152e6f8f7647aac7957")
        );
    }

    #[test]
    fn rfc7748_iterated_1_and_1000() {
        let (mut k, mut u) = (BASEPOINT, BASEPOINT);
        for i in 1..=1000 {
            let r = x25519(&k, &u);
            u = k;
            k = r;
            if i == 1 {
                assert_eq!(
                    k,
                    hex32("422c8e7a6227d7bca1350b3e2bb7279f7897b87bb6854b783c60e80311ae3079")
                );
            }
        }
        assert_eq!(
            k,
            hex32("684cf59ba83309552800ef566f2f4d3c1c3887c49360e3875f2eb94d99532c51")
        );
    }

    #[test]
    fn rfc7748_section_6_1_diffie_hellman() {
        let a = hex32("77076d0a7318a57d3c16c17251b26645df4c2f87ebc0992ab177fba51db92c2a");
        let b = hex32("5dab087e624a8a4b79e17f8b83800ee66f3bb1292618b6fd1c2f8b27ff88e0eb");
        let a_pub = public_key(&a);
        let b_pub = public_key(&b);
        assert_eq!(
            a_pub,
            hex32("8520f0098930a754748b7ddcb43ef75a0dbf3a0d26381af4eba4a98eaa9b4e6a")
        );
        assert_eq!(
            b_pub,
            hex32("de9edb7d7b7dc1b4d35b61c2ece435373f8343c85b78674dadfc7e146f882b4f")
        );
        let k = hex32("4a5d9d5ba4ce2de1728e3bf480350f25e07e21c947d19e3376f09b3c1e161742");
        assert_eq!(x25519(&a, &b_pub), k);
        assert_eq!(x25519(&b, &a_pub), k);
    }

    #[test]
    fn non_canonical_u_and_high_bit_are_reduced() {
        // u = p + 9 (non-canonical encoding of 9) and 9 with the top bit set.
        let mut p9 = [0xffu8; 32];
        p9[0] = 0xed + 9;
        p9[31] = 0x7f;
        let mut hi = BASEPOINT;
        hi[31] |= 0x80;
        let k = [0x42u8; 32];
        let want = public_key(&k);
        assert_eq!(x25519(&k, &p9), want);
        assert_eq!(x25519(&k, &hi), want);
    }
}
