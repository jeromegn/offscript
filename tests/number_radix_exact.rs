//! Independent exact-rational checks for nondecimal binary64 formatting.
use ferroscript::{compile_javascript, execute_javascript};
use num_bigint::BigUint;

struct Interval {
    lower: BigUint,
    upper: BigUint,
    denominator: BigUint,
    inclusive: bool,
}

impl Interval {
    fn for_number(value: f64) -> Self {
        let bits = value.to_bits() & !(1_u64 << 63);
        let exponent_bits = (bits >> 52) & 0x7ff;
        let fraction = bits & ((1_u64 << 52) - 1);
        let (mantissa, exponent) = if exponent_bits == 0 {
            (fraction, -1074_i32)
        } else {
            ((1_u64 << 52) | fraction, exponent_bits as i32 - 1023 - 52)
        };
        let lower_margin: u32 = if mantissa == 1_u64 << 52 && exponent > -1074 {
            1
        } else {
            2
        };
        let center = BigUint::from(mantissa) * 4_u8;
        let mut lower = &center - lower_margin;
        let mut upper = &center + 2_u8;
        let mut denominator = BigUint::from(1_u8);
        if exponent >= 2 {
            lower <<= (exponent - 2) as usize;
            upper <<= (exponent - 2) as usize;
        } else {
            denominator <<= (2 - exponent) as usize;
        }
        Self {
            lower,
            upper,
            denominator,
            inclusive: mantissa % 2 == 0,
        }
    }

    fn contains(&self, numerator: &BigUint, denominator: &BigUint) -> bool {
        let value = numerator * &self.denominator;
        let low = &self.lower * denominator;
        let high = &self.upper * denominator;
        (value > low || (self.inclusive && value == low))
            && (value < high || (self.inclusive && value == high))
    }
}

fn rational_at_scale(significand: &BigUint, radix: u32, exponent: i32) -> (BigUint, BigUint) {
    let power = BigUint::from(radix).pow(exponent.unsigned_abs());
    if exponent >= 0 {
        (significand * power, BigUint::from(1_u8))
    } else {
        (significand.clone(), power)
    }
}

fn assert_shortest(value: f64, radix: u32, output: &str) {
    assert!(
        !output.contains(['e', 'E']) || radix > 14,
        "unexpected exponent: {output}"
    );
    let (negative, text) = output
        .strip_prefix('-')
        .map_or((false, output), |v| (true, v));
    assert_eq!(
        negative,
        value.is_sign_negative(),
        "sign for {value} base {radix}"
    );
    let (integer, fractional) = text.split_once('.').unwrap_or((text, ""));
    assert!(!integer.is_empty() && !(integer.len() > 1 && integer.starts_with('0')));
    assert!(!text.contains('.') || !fractional.is_empty());
    let all_digits = format!("{integer}{fractional}");
    assert!(
        all_digits
            .bytes()
            .all(|b| b.is_ascii_digit() || b.is_ascii_lowercase())
    );
    let numerator = BigUint::parse_bytes(all_digits.as_bytes(), radix).expect("valid radix digits");
    let denominator = BigUint::from(radix).pow(fractional.len() as u32);
    let interval = Interval::for_number(value);
    assert!(
        interval.contains(&numerator, &denominator),
        "{value} base {radix}: {output} does not round back"
    );

    let leading = all_digits.len() - all_digits.trim_start_matches('0').len();
    let significant = all_digits.trim_start_matches('0').trim_end_matches('0');
    assert!(!significant.is_empty());
    let k = significant.len();
    let n = integer.len() as i32 - leading as i32;
    if k > 1 {
        let prefix = BigUint::parse_bytes(&significant.as_bytes()[..k - 1], radix).unwrap();
        for candidate in [prefix.clone(), prefix + 1_u8] {
            let (num, den) = rational_at_scale(&candidate, radix, n - k as i32 + 1);
            assert!(
                !interval.contains(&num, &den),
                "{value} base {radix}: {output} is not shortest"
            );
        }
    }
}

#[test]
fn nondecimal_outputs_are_shortest_and_round_trip_at_boundaries() {
    let mut values = vec![
        f64::from_bits(1),
        -f64::from_bits(1),
        f64::from_bits((1_u64 << 52) - 1),
        f64::MIN_POSITIVE,
        f64::from_bits(f64::MIN_POSITIVE.to_bits() + 1),
        f64::from_bits(1_f64.to_bits() - 1),
        1.0,
        f64::from_bits(1_f64.to_bits() + 1),
        0.1,
        -0.1,
        0.5,
        1.5,
        1.0 / 3.0,
        9007199254740991.0,
        9007199254740992.0,
        9007199254740994.0,
        1e21,
        f64::MAX,
        -f64::MAX,
    ];
    let mut state = 0x235b_9431_1029_fa18_u64;
    while values.len() < 51 {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let x = f64::from_bits(state);
        if x.is_finite() && x != 0.0 {
            values.push(x);
        }
    }
    let radices = [2_u32, 3, 5, 8, 16, 25, 36];
    let mut source = String::new();
    for &value in &values {
        for &radix in &radices {
            source.push_str(&format!("print(({value:.17e}).toString({radix}));\n"));
        }
    }
    let output = execute_javascript(&compile_javascript(&source).unwrap().wasm).unwrap();
    let lines: Vec<_> = output.lines().collect();
    assert_eq!(lines.len(), values.len() * radices.len());
    for (i, &value) in values.iter().enumerate() {
        let interval = Interval::for_number(value);
        // Exact midpoint membership is controlled by the binary significand's
        // parity, including the subnormal and overflow boundaries.
        assert_eq!(
            interval.contains(&interval.lower, &interval.denominator),
            interval.inclusive
        );
        assert_eq!(
            interval.contains(&interval.upper, &interval.denominator),
            interval.inclusive
        );
        for (j, &radix) in radices.iter().enumerate() {
            assert_shortest(value, radix, lines[i * radices.len() + j]);
        }
    }
}
