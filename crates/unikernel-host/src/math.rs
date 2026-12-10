//! `#![no_std]` bit-exact musl 1.2.3 ECMAScript `Math.*` port.
//!
//! Mirrors `src/musl_math.rs` operation-for-operation so Ring-0 unikernel
//! guests produce bit-identical IEEE-754 results to standard Offscript /
//! QuickJS-NG on musl (`exp`, `pow`, `log`, `log2`, `cbrt`, `sinh`, `cosh`,
//! `asinh`, `acosh`, `hypot`), plus ECMAScript `atan2` and `Number::exponentiate`.

use core::f64::consts::PI;

use crate::math_tables::*;

const INF_BITS: u64 = 0x7ff0_0000_0000_0000;
const NEG_INF_BITS: u64 = 0xfff0_0000_0000_0000;
const ONE_BITS: u64 = 0x3ff0_0000_0000_0000;
const SIGN_BIAS: u32 = 0x800 << 7; // 0x800 << EXP_TABLE_BITS
const EXPO2_KLN2: f64 = f64::from_bits(0x4096_2066_151a_dd8b); // 0x1.62066151add8bp+10
const LN2: f64 = 0.693_147_180_559_945_3; // 0x1.62e42fefa39efp-1

#[inline]
fn bits(x: f64) -> u64 {
    x.to_bits()
}

#[inline]
fn from_bits(u: u64) -> f64 {
    f64::from_bits(u)
}

#[inline]
fn fabs(x: f64) -> f64 {
    from_bits(x.to_bits() & 0x7fff_ffff_ffff_ffff)
}

/// Top 12 bits of a double: sign and exponent.
#[inline]
fn top12(x: f64) -> u32 {
    (x.to_bits() >> 52) as u32
}

/// 2^e for normal exponents, so that the literal 0x1pE of the C source is exact.
#[inline]
fn pow2(e: i32) -> f64 {
    from_bits(((e + 1023) as u64) << 52)
}

/// musl's __math_uflow(sign): a signed zero.
#[inline]
fn uflow(sign: u32) -> f64 {
    let y = pow2(-767);
    (if sign != 0 { -y } else { y }) * y
}

/// musl's __math_oflow(sign): a signed infinity.
#[inline]
fn oflow(sign: u32) -> f64 {
    let y = pow2(769);
    (if sign != 0 { -y } else { y }) * y
}

// ---------------------------------------------------------------------------
// exp (ARM optimized-routines, musl src/math/exp.c, wasi-libc variant)

fn exp_specialcase(tmp: f64, sbits: u64, ki: u64) -> f64 {
    if ki & 0x8000_0000 == 0 {
        let scale = from_bits(sbits.wrapping_sub(1009u64 << 52));
        return pow2(1009) * (scale + scale * tmp);
    }
    let scale = from_bits(sbits.wrapping_add(1022u64 << 52));
    let mut y = scale + scale * tmp;
    if y < 1.0 {
        let lo = scale - y + scale * tmp;
        let hi = 1.0 + y;
        let lo = 1.0 - hi + y + lo;
        y = (hi + lo) - 1.0;
    }
    pow2(-1022) * y
}

pub fn exp(x: f64) -> f64 {
    let mut abstop = top12(x) & 0x7ff;
    let tiny = top12(pow2(-54));
    if abstop.wrapping_sub(tiny) >= top12(512.0).wrapping_sub(tiny) {
        if abstop.wrapping_sub(tiny) >= 0x8000_0000 {
            return 1.0;
        }
        if abstop >= top12(1024.0) {
            if bits(x) == NEG_INF_BITS {
                return 0.0;
            }
            if abstop >= top12(f64::INFINITY) {
                return 1.0 + x;
            }
            return if bits(x) >> 63 != 0 { uflow(0) } else { oflow(0) };
        }
        abstop = 0;
    }

    let z = EXP_INVLN2N * x;
    let kd_shifted = z + EXP_SHIFT;
    let ki = kd_shifted.to_bits();
    let kd = kd_shifted - EXP_SHIFT;
    let r = x + kd * EXP_NEGLN2HIN + kd * EXP_NEGLN2LON;
    let idx = (2 * (ki % 128)) as usize;
    let top = ki << 45;
    let tail = from_bits(EXP_TAB[idx]);
    let sbits = EXP_TAB[idx + 1].wrapping_add(top);
    let r2 = r * r;
    let tmp = tail
        + r
        + r2 * (EXP_POLY[0] + r * EXP_POLY[1])
        + r2 * r2 * (EXP_POLY[2] + r * EXP_POLY[3]);
    if abstop == 0 {
        return exp_specialcase(tmp, sbits, ki);
    }
    let scale = from_bits(sbits);
    scale + scale * tmp
}

// ---------------------------------------------------------------------------
// pow (ARM optimized-routines, musl src/math/pow.c, wasi-libc variant)

fn pow_specialcase(tmp: f64, sbits: u64, ki: u64) -> f64 {
    if ki & 0x8000_0000 == 0 {
        let scale = from_bits(sbits.wrapping_sub(1009u64 << 52));
        return pow2(1009) * (scale + scale * tmp);
    }
    let sbits = sbits.wrapping_add(1022u64 << 52);
    let scale = from_bits(sbits);
    let mut y = scale + scale * tmp;
    if fabs(y) < 1.0 {
        let one = if y < 0.0 { -1.0 } else { 1.0 };
        let lo = scale - y + scale * tmp;
        let hi = one + y;
        let lo = one - hi + y + lo;
        y = (hi + lo) - one;
        if y == 0.0 {
            y = from_bits(sbits & 0x8000_0000_0000_0000);
        }
    }
    pow2(-1022) * y
}

fn pow_exp_inline(x: f64, xtail: f64, sign_bias: u32) -> f64 {
    let mut abstop = top12(x) & 0x7ff;
    let tiny = top12(pow2(-54));
    if abstop.wrapping_sub(tiny) >= top12(512.0).wrapping_sub(tiny) {
        if abstop.wrapping_sub(tiny) >= 0x8000_0000 {
            return if sign_bias != 0 { -1.0 } else { 1.0 };
        }
        if abstop >= top12(1024.0) {
            return if bits(x) >> 63 != 0 {
                uflow(sign_bias)
            } else {
                oflow(sign_bias)
            };
        }
        abstop = 0;
    }

    let z = EXP_INVLN2N * x;
    let kd_shifted = z + EXP_SHIFT;
    let ki = kd_shifted.to_bits();
    let kd = kd_shifted - EXP_SHIFT;
    let mut r = x + kd * EXP_NEGLN2HIN + kd * EXP_NEGLN2LON;
    r += xtail;
    let idx = (2 * (ki % 128)) as usize;
    let top = ki.wrapping_add(sign_bias as u64) << 45;
    let tail = from_bits(EXP_TAB[idx]);
    let sbits = EXP_TAB[idx + 1].wrapping_add(top);
    let r2 = r * r;
    let tmp = tail
        + r
        + r2 * (EXP_POLY[0] + r * EXP_POLY[1])
        + r2 * r2 * (EXP_POLY[2] + r * EXP_POLY[3]);
    if abstop == 0 {
        return pow_specialcase(tmp, sbits, ki);
    }
    let scale = from_bits(sbits);
    scale + scale * tmp
}

fn pow_log_inline(ix: u64) -> (f64, f64) {
    const OFF: u64 = 0x3fe6_9555_0000_0000;
    let tmp = ix.wrapping_sub(OFF);
    let i = ((tmp >> 45) % 128) as usize;
    let k = ((tmp as i64) >> 52) as i32;
    let iz = ix.wrapping_sub(tmp & (0xfffu64 << 52));
    let z = from_bits(iz);
    let kd = k as f64;
    let invc = POW_LOG_TAB[4 * i];
    let logc = POW_LOG_TAB[4 * i + 2];
    let logctail = POW_LOG_TAB[4 * i + 3];

    let zhi = from_bits(iz.wrapping_add(1u64 << 31) & (u64::MAX << 32));
    let zlo = z - zhi;
    let rhi = zhi * invc - 1.0;
    let rlo = zlo * invc;
    let r = rhi + rlo;

    let t1 = kd * POW_LN2HI + logc;
    let t2 = t1 + r;
    let lo1 = kd * POW_LN2LO + logctail;
    let lo2 = t1 - t2 + r;

    let ar = POW_LOG_POLY[0] * r;
    let ar2 = r * ar;
    let ar3 = r * ar2;
    let arhi = POW_LOG_POLY[0] * rhi;
    let arhi2 = rhi * arhi;
    let hi = t2 + arhi2;
    let lo3 = rlo * (ar + arhi);
    let lo4 = t2 - hi + arhi2;

    let p = ar3
        * (POW_LOG_POLY[1]
            + r * POW_LOG_POLY[2]
            + ar2
                * (POW_LOG_POLY[3]
                    + r * POW_LOG_POLY[4]
                    + ar2 * (POW_LOG_POLY[5] + r * POW_LOG_POLY[6])));
    let lo = lo1 + lo2 + lo3 + lo4 + p;
    let y = hi + lo;
    let tail = hi - y + lo;
    (y, tail)
}

fn checkint(iy: u64) -> i32 {
    let e = ((iy >> 52) & 0x7ff) as i32;
    if e < 0x3ff {
        return 0;
    }
    if e > 0x3ff + 52 {
        return 2;
    }
    if iy & ((1u64 << (0x3ff + 52 - e)) - 1) != 0 {
        return 0;
    }
    if iy & (1u64 << (0x3ff + 52 - e)) != 0 {
        return 1;
    }
    2
}

fn zeroinfnan(i: u64) -> bool {
    2u64.wrapping_mul(i).wrapping_sub(1) >= 2u64.wrapping_mul(INF_BITS).wrapping_sub(1)
}

fn issignaling(x: f64) -> bool {
    2u64.wrapping_mul(x.to_bits() ^ 0x0008_0000_0000_0000)
        > 2u64.wrapping_mul(0x7ff8_0000_0000_0000)
}

pub fn pow(x: f64, y: f64) -> f64 {
    let mut sign_bias: u32 = 0;
    let mut ix = bits(x);
    let iy = bits(y);
    let mut topx = top12(x);
    let topy = top12(y);

    if topx.wrapping_sub(0x001) >= 0x7ff - 0x001
        || (topy & 0x7ff).wrapping_sub(0x3be) >= 0x43e - 0x3be
    {
        if zeroinfnan(iy) {
            if 2u64.wrapping_mul(iy) == 0 {
                return if issignaling(x) { x + y } else { 1.0 };
            }
            if ix == ONE_BITS {
                return if issignaling(y) { x + y } else { 1.0 };
            }
            if 2u64.wrapping_mul(ix) > 2u64.wrapping_mul(INF_BITS)
                || 2u64.wrapping_mul(iy) > 2u64.wrapping_mul(INF_BITS)
            {
                return x + y;
            }
            if 2u64.wrapping_mul(ix) == 2u64.wrapping_mul(ONE_BITS) {
                return 1.0;
            }
            if (2u64.wrapping_mul(ix) < 2u64.wrapping_mul(ONE_BITS)) == (iy >> 63 == 0) {
                return 0.0;
            }
            return y * y;
        }
        if zeroinfnan(ix) {
            let mut x2 = x * x;
            if ix >> 63 != 0 && checkint(iy) == 1 {
                x2 = -x2;
            }
            return if iy >> 63 != 0 { 1.0 / x2 } else { x2 };
        }
        if ix >> 63 != 0 {
            let yint = checkint(iy);
            if yint == 0 {
                return f64::NAN;
            }
            if yint == 1 {
                sign_bias = SIGN_BIAS;
            }
            ix &= 0x7fff_ffff_ffff_ffff;
            topx &= 0x7ff;
        }
        if (topy & 0x7ff).wrapping_sub(0x3be) >= 0x43e - 0x3be {
            if ix == ONE_BITS {
                return 1.0;
            }
            if (topy & 0x7ff) < 0x3be {
                return 1.0;
            }
            return if (ix > ONE_BITS) == (topy < 0x800) {
                oflow(0)
            } else {
                uflow(0)
            };
        }
        if topx == 0 {
            ix = (x * pow2(52)).to_bits();
            ix &= 0x7fff_ffff_ffff_ffff;
            ix = ix.wrapping_sub(52u64 << 52);
        }
    }

    let (hi, lo) = pow_log_inline(ix);
    let yhi = from_bits(iy & (u64::MAX << 27));
    let ylo = y - yhi;
    let lhi = from_bits(hi.to_bits() & (u64::MAX << 27));
    let llo = hi - lhi + lo;
    let ehi = yhi * lhi;
    let elo = ylo * lhi + y * llo;
    pow_exp_inline(ehi, elo, sign_bias)
}

// ---------------------------------------------------------------------------
// log and log2 (ARM optimized-routines, musl src/math/log.c and log2.c)

pub fn log(x: f64) -> f64 {
    let mut ix = bits(x);
    let top = (ix >> 48) as u32;

    let lo_bits = (1.0f64 - 0.0625).to_bits();
    let hi_bits = (1.0f64 + 265.0 / 4096.0).to_bits();
    if ix.wrapping_sub(lo_bits) < hi_bits.wrapping_sub(lo_bits) {
        let b = &LOG_POLY1;
        let r = x - 1.0;
        let r2 = r * r;
        let r3 = r * r2;
        let mut y = r3
            * (b[1]
                + r * b[2]
                + r2 * b[3]
                + r3 * (b[4]
                    + r * b[5]
                    + r2 * b[6]
                    + r3 * (b[7] + r * b[8] + r2 * b[9] + r3 * b[10])));
        let w = r * pow2(27);
        let rhi = r + w - w;
        let rlo = r - rhi;
        let w = rhi * rhi * b[0];
        let hi = r + w;
        let mut lo = r - hi + w;
        lo += b[0] * rlo * (rhi + r);
        y += lo;
        y += hi;
        return y;
    }

    if top.wrapping_sub(0x0010) >= 0x7ff0 - 0x0010 {
        if ix.wrapping_mul(2) == 0 {
            return -1.0 / 0.0;
        }
        if ix == INF_BITS {
            return x;
        }
        if top & 0x8000 != 0 || (top & 0x7ff0) == 0x7ff0 {
            return f64::NAN;
        }
        ix = (x * pow2(52)).to_bits();
        ix = ix.wrapping_sub(52u64 << 52);
    }

    let tmp = ix.wrapping_sub(0x3fe6_0000_0000_0000);
    let i = ((tmp >> 45) % 128) as usize;
    let k = ((tmp as i64) >> 52) as i32;
    let iz = ix.wrapping_sub(tmp & (0xfffu64 << 52));
    let invc = LOG_TAB[2 * i];
    let logc = LOG_TAB[2 * i + 1];
    let z = from_bits(iz);
    let kd = k as f64;

    let r = (z - LOG_TAB2[2 * i] - LOG_TAB2[2 * i + 1]) * invc;
    let w = kd * LOG_LN2HI + logc;
    let hi = w + r;
    let lo = w - hi + r + kd * LOG_LN2LO;
    let r2 = r * r;
    lo + r2 * LOG_POLY[0]
        + r * r2 * (LOG_POLY[1] + r * LOG_POLY[2] + r2 * (LOG_POLY[3] + r * LOG_POLY[4]))
        + hi
}

pub fn log2(x: f64) -> f64 {
    let mut ix = bits(x);
    let top = (ix >> 48) as u32;

    let lo_bits = (1.0f64 - 0x15b51 as f64 / 2_097_152.0).to_bits();
    let hi_bits = (1.0f64 + 92850.0 / 2_097_152.0).to_bits();
    if ix.wrapping_sub(lo_bits) < hi_bits.wrapping_sub(lo_bits) {
        let b = &LOG2_POLY1;
        let r = x - 1.0;
        let rhi = from_bits(r.to_bits() & (u64::MAX << 32));
        let rlo = r - rhi;
        let hi = rhi * LOG2_INVLN2HI;
        let mut lo = rlo * LOG2_INVLN2HI + r * LOG2_INVLN2LO;
        let r2 = r * r;
        let r4 = r2 * r2;
        let p = r2 * (b[0] + r * b[1]);
        let mut y = hi + p;
        lo += hi - y + p;
        lo += r4
            * (b[2]
                + r * b[3]
                + r2 * (b[4] + r * b[5])
                + r4 * (b[6] + r * b[7] + r2 * (b[8] + r * b[9])));
        y += lo;
        return y;
    }

    if top.wrapping_sub(0x0010) >= 0x7ff0 - 0x0010 {
        if ix.wrapping_mul(2) == 0 {
            return -1.0 / 0.0;
        }
        if ix == INF_BITS {
            return x;
        }
        if top & 0x8000 != 0 || (top & 0x7ff0) == 0x7ff0 {
            return f64::NAN;
        }
        ix = (x * pow2(52)).to_bits();
        ix = ix.wrapping_sub(52u64 << 52);
    }

    let tmp = ix.wrapping_sub(0x3fe6_0000_0000_0000);
    let i = ((tmp >> 46) % 64) as usize;
    let k = ((tmp as i64) >> 52) as i32;
    let iz = ix.wrapping_sub(tmp & (0xfffu64 << 52));
    let invc = LOG2_TAB[2 * i];
    let logc = LOG2_TAB[2 * i + 1];
    let z = from_bits(iz);
    let kd = k as f64;

    let r = (z - LOG2_TAB2[2 * i] - LOG2_TAB2[2 * i + 1]) * invc;
    let rhi = from_bits(r.to_bits() & (u64::MAX << 32));
    let rlo = r - rhi;
    let t1 = rhi * LOG2_INVLN2HI;
    let t2 = rlo * LOG2_INVLN2HI + r * LOG2_INVLN2LO;
    let t3 = kd + logc;
    let hi = t3 + t1;
    let lo = t3 - hi + t1 + t2;
    let r2 = r * r;
    let r4 = r2 * r2;
    let p = LOG2_POLY[0]
        + r * LOG2_POLY[1]
        + r2 * (LOG2_POLY[2] + r * LOG2_POLY[3])
        + r4 * (LOG2_POLY[4] + r * LOG2_POLY[5]);
    lo + r2 * p + hi
}

// ---------------------------------------------------------------------------
// cosh, sinh, asinh, acosh (musl src/math, wasi-libc variants)

fn expo2(x: f64) -> f64 {
    let scale = pow2(2043 / 2);
    exp(x - EXPO2_KLN2) * scale * scale
}

pub fn cosh(x: f64) -> f64 {
    let ix = bits(x) & (u64::MAX >> 1);
    let x = from_bits(ix);
    let w = (ix >> 32) as u32;
    if w < 0x3fe6_2e42 {
        if w < 0x3ff0_0000 - (26 << 20) {
            return 1.0;
        }
        let t = libm::expm1(x);
        return 1.0 + t * t / (2.0 * (1.0 + t));
    }
    if w < 0x4086_2e42 {
        let t = exp(x);
        return 0.5 * (t + 1.0 / t);
    }
    expo2(x)
}

pub fn sinh(x: f64) -> f64 {
    let u = bits(x);
    let mut h = 0.5;
    if u >> 63 != 0 {
        h = -h;
    }
    let ix = u & (u64::MAX >> 1);
    let absx = from_bits(ix);
    let w = (ix >> 32) as u32;
    if w < 0x4086_2e42 {
        let t = libm::expm1(absx);
        if w < 0x3ff0_0000 {
            if w < 0x3ff0_0000 - (26 << 20) {
                return x;
            }
            return h * (2.0 * t - t * t / (t + 1.0));
        }
        return h * (t + t / (t + 1.0));
    }
    2.0 * h * expo2(absx)
}

pub fn asinh(x: f64) -> f64 {
    let u = x.to_bits();
    let e = ((u >> 52) & 0x7ff) as u32;
    let s = (u >> 63) as u32;
    let mut y = from_bits(u & (u64::MAX >> 1));
    if e >= 0x3ff + 26 {
        y = log(y) + LN2;
    } else if e >= 0x3ff + 1 {
        y = log(2.0 * y + 1.0 / (libm::sqrt(y * y + 1.0) + y));
    } else if e >= 0x3ff - 26 {
        y = libm::log1p(y + y * y / (libm::sqrt(y * y + 1.0) + 1.0));
    }
    if s != 0 { -y } else { y }
}

pub fn acosh(x: f64) -> f64 {
    let e = ((x.to_bits() >> 52) & 0x7ff) as u32;
    if e < 0x3ff + 1 {
        let t = x - 1.0;
        return libm::log1p(t + libm::sqrt(t * t + 2.0 * t));
    }
    if e < 0x3ff + 26 {
        return log(2.0 * x - 1.0 / (x + libm::sqrt(x * x - 1.0)));
    }
    log(x) + LN2
}

// ---------------------------------------------------------------------------
// cbrt (musl src/math/cbrt.c)

const CBRT_B1: u32 = 715_094_163;
const CBRT_B2: u32 = 696_219_795;
const CBRT_P0: f64 = 1.875_951_824_271_770_096_43;
const CBRT_P1: f64 = -1.884_979_795_433_771_698_75;
const CBRT_P2: f64 = 1.621_429_720_105_354_466_14;
const CBRT_P3: f64 = -0.758_397_934_778_766_047_437;
const CBRT_P4: f64 = 0.145_996_192_886_612_446_982;

pub fn cbrt(x: f64) -> f64 {
    let mut u = bits(x);
    let mut hx = ((u >> 32) as u32) & 0x7fff_ffff;
    if hx >= 0x7ff0_0000 {
        return x + x;
    }
    if hx < 0x0010_0000 {
        u = (x * pow2(54)).to_bits();
        hx = ((u >> 32) as u32) & 0x7fff_ffff;
        if hx == 0 {
            return x;
        }
        hx = hx / 3 + CBRT_B2;
    } else {
        hx = hx / 3 + CBRT_B1;
    }
    u &= 1u64 << 63;
    u |= (hx as u64) << 32;
    let mut t = from_bits(u);

    let mut r = (t * t) * (t / x);
    t = t * ((CBRT_P0 + r * (CBRT_P1 + r * CBRT_P2)) + ((r * r) * r) * (CBRT_P3 + r * CBRT_P4));

    u = (t.to_bits().wrapping_add(0x8000_0000)) & 0xffff_ffff_c000_0000;
    t = from_bits(u);

    let s = t * t;
    r = x / s;
    let w = t + t;
    r = (r - t) / (w + r);
    t + t * r
}

// ---------------------------------------------------------------------------
// hypot (musl src/math/hypot.c)

const HYPOT_SPLIT: f64 = 134_217_729.0; // 0x1p27 + 1

fn hypot_sq(x: f64) -> (f64, f64) {
    let xc = x * HYPOT_SPLIT;
    let xh = x - xc + xc;
    let xl = x - xh;
    let hi = x * x;
    let lo = xh * xh - hi + 2.0 * xh * xl + xl * xl;
    (hi, lo)
}

pub fn hypot(x: f64, y: f64) -> f64 {
    let mut ux = x.to_bits() & (u64::MAX >> 1);
    let mut uy = y.to_bits() & (u64::MAX >> 1);
    if ux < uy {
        core::mem::swap(&mut ux, &mut uy);
    }
    let ex = (ux >> 52) as i32;
    let ey = (uy >> 52) as i32;
    let mut x = from_bits(ux);
    let mut y = from_bits(uy);
    if ey == 0x7ff {
        return y;
    }
    if ex == 0x7ff || uy == 0 {
        return x;
    }
    if ex - ey > 64 {
        return x + y;
    }
    let mut z = 1.0;
    if ex > 0x3ff + 510 {
        z = pow2(700);
        x *= pow2(-700);
        y *= pow2(-700);
    } else if ey < 0x3ff - 450 {
        z = pow2(-700);
        x *= pow2(700);
        y *= pow2(700);
    }
    let (hx, lx) = hypot_sq(x);
    let (hy, ly) = hypot_sq(y);
    z * libm::sqrt(ly + lx + hy + hx)
}

// ---------------------------------------------------------------------------
// ECMAScript atan2 & Number::exponentiate

/// ECMAScript `Math.atan2(y, x)` preserving exact signed-zero and infinity edge cases.
pub fn ecmascript_atan2(y: f64, x: f64) -> f64 {
    if y.is_nan() || x.is_nan() {
        return f64::NAN;
    }
    let negative_y = y.is_sign_negative();
    let signed = |magnitude: f64| if negative_y { -magnitude } else { magnitude };
    if y == 0.0 {
        return if x.is_sign_negative() { signed(PI) } else { y };
    }
    if x == 0.0 {
        return signed(PI / 2.0);
    }
    if y.is_infinite() {
        return if x.is_infinite() {
            signed(if x.is_sign_negative() {
                3.0 * PI / 4.0
            } else {
                PI / 4.0
            })
        } else {
            signed(PI / 2.0)
        };
    }
    if x.is_infinite() {
        return if x.is_sign_negative() {
            signed(PI)
        } else {
            signed(0.0)
        };
    }
    libm::atan2(y, x)
}

/// ECMAScript `Number::exponentiate(base, exponent)` (`Math.pow` / `**`).
pub fn ecma_number_exponentiate(base: f64, exponent: f64) -> f64 {
    if exponent.is_nan() {
        return f64::NAN;
    }
    if exponent == 0.0 {
        return 1.0;
    }
    if base.is_nan() {
        return f64::NAN;
    }
    let exp_fract_zero = exponent - libm::trunc(exponent) == 0.0;
    let odd_integer = exponent.is_finite()
        && exp_fract_zero
        && fabs(exponent) < 9_007_199_254_740_992.0
        && ((exponent as i64) & 1) != 0;

    if base.is_infinite() {
        let negative_result = base.is_sign_negative() && odd_integer;
        if exponent > 0.0 {
            return if negative_result {
                f64::NEG_INFINITY
            } else {
                f64::INFINITY
            };
        }
        return if negative_result { -0.0 } else { 0.0 };
    }
    if base == 0.0 {
        let negative_result = base.is_sign_negative() && odd_integer;
        if exponent > 0.0 {
            return if negative_result { -0.0 } else { 0.0 };
        }
        return if negative_result {
            f64::NEG_INFINITY
        } else {
            f64::INFINITY
        };
    }
    if exponent.is_infinite() {
        let magnitude = fabs(base);
        if magnitude == 1.0 {
            return f64::NAN;
        }
        if exponent.is_sign_positive() {
            return if magnitude > 1.0 {
                f64::INFINITY
            } else {
                0.0
            };
        }
        return if magnitude > 1.0 {
            0.0
        } else {
            f64::INFINITY
        };
    }
    if base < 0.0 && !exp_fract_zero {
        return f64::NAN;
    }
    pow(base, exponent)
}
