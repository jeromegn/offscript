use offscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn nullish_equality_and_property_resolution_preserve_observable_behavior() {
    for optimize_lookups in [false, true] {
        let artifact = compile_javascript_with_options(
            include_str!("../fixtures/runtime-fast-paths.js"),
            JavascriptOptions {
                optimize_lookups,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            execute_javascript(&artifact.wasm).unwrap(),
            "runtime paths ok\n"
        );
    }
}

#[test]
fn integer_conversions_cover_binary64_boundaries_and_random_values() {
    // The oracle follows mathematical truncation/modulo, independently of the
    // runtime's guarded i64 cast. Include adjacent floats at each boundary.
    let mut values = vec![0.0, -0.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY];
    for pivot in [
        f64::MIN_POSITIVE,
        0.5,
        1.0,
        2147483648.0,
        4294967296.0,
        9007199254740992.0,
        9223372036854775808.0,
        19342813113834066795298816.0,
        f64::MAX,
    ] {
        for delta in [-2i64, -1, 0, 1, 2] {
            let value = f64::from_bits(pivot.to_bits().wrapping_add_signed(delta));
            values.extend([value, -value]);
        }
    }
    let mut bits = 0x82a2_b175_229d_6a5bu64;
    for _ in 0..300 {
        bits ^= bits << 13;
        bits ^= bits >> 7;
        bits ^= bits << 17;
        values.push(f64::from_bits(bits));
    }
    let mut source = String::from(
        r#"
function eq(actual, expected) {
    if (actual !== expected) throw new Error(actual + ' != ' + expected);
}
function unboxedSigned(value) { var n = value * 1; return n | 0; }
function unboxedUnsigned(value) { var n = value * 1; return n >>> 0; }
function check(value, signed, unsigned) {
    eq(value | 0, signed); eq(value >>> 0, unsigned);
    eq(unboxedSigned(value), signed); eq(unboxedUnsigned(value), unsigned);
}
"#,
    );
    for value in values {
        let unsigned = if value.is_finite() {
            value.trunc().rem_euclid(4294967296.0) as u32
        } else {
            0
        };
        let literal = if value.is_nan() {
            "NaN".into()
        } else if value == f64::INFINITY {
            "(1/0)".into()
        } else if value == f64::NEG_INFINITY {
            "(-1/0)".into()
        } else {
            format!("{value:e}")
        };
        source.push_str(&format!(
            "check({literal}, {}, {unsigned});\n",
            unsigned as i32
        ));
    }
    source.push_str("print('integer conversions ok');");
    for optimize_numbers in [false, true] {
        let artifact = compile_javascript_with_options(
            &source,
            JavascriptOptions {
                optimize_numbers,
                ..Default::default()
            },
        )
        .unwrap();
        if optimize_numbers {
            let start = artifact
                .wat
                .find("    (func $fs_scalar_body_unboxedSigned-")
                .or_else(|| artifact.wat.find("    (func $unboxedSigned-"))
                .unwrap();
            let body = artifact.wat[start..].split("\n    (func ").next().unwrap();
            assert!(body.contains("call $fs_number_to_int32"), "{body}");
        }
        assert_eq!(
            execute_javascript(&artifact.wasm).unwrap(),
            "integer conversions ok\n"
        );
    }
}
