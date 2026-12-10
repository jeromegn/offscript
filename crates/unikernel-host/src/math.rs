//! `#![no_std]` ECMAScript `Math.*` host helpers backed by `libm`.

use core::f64::consts::PI;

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
        && libm::fabs(exponent) < 9_007_199_254_740_992.0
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
        let magnitude = libm::fabs(base);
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
    libm::pow(base, exponent)
}
