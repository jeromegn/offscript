use super::*;
use std::{eprintln, string::String, vec, vec::Vec};

fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

fn run(source: &[u16], form: u32) -> Vec<u16> {
    let mut out = Vec::new();
    match normalize(source, form, &mut out) {
        Outcome::Unchanged => source.to_vec(),
        Outcome::Changed => out,
        Outcome::TooLong => panic!("too long"),
    }
}

fn forms(text: &str) -> [String; 4] {
    let source = units(text);
    [NFC, NFD, NFKC, NFKD].map(|form| String::from_utf16(&run(&source, form)).unwrap())
}

#[test]
fn test262_return_normalized_string() {
    let [nfc, nfd, nfkc, nfkd] = forms("\u{1E9B}\u{0323}");
    assert_eq!(nfc, "\u{1E9B}\u{0323}");
    assert_eq!(nfd, "\u{017F}\u{0323}\u{0307}");
    assert_eq!(nfkc, "\u{1E69}");
    assert_eq!(nfkd, "\u{0073}\u{0323}\u{0307}");
    let [nfc, nfd, nfkc, nfkd] = forms("\u{00C5}\u{2ADC}\u{0958}\u{2126}\u{0344}");
    assert_eq!(
        nfc,
        "\u{C5}\u{2ADD}\u{0338}\u{0915}\u{093C}\u{03A9}\u{0308}\u{0301}"
    );
    assert_eq!(
        nfd,
        "A\u{030A}\u{2ADD}\u{0338}\u{0915}\u{093C}\u{03A9}\u{0308}\u{0301}"
    );
    assert_eq!(nfkc, nfc);
    assert_eq!(nfkd, nfd);
}

#[test]
fn hangul() {
    let [nfc, nfd, ..] = forms("\u{AC01}\u{1100}\u{1161}\u{11A8}");
    assert_eq!(nfc, "\u{AC01}\u{AC01}");
    assert_eq!(nfd, "\u{1100}\u{1161}\u{11A8}\u{1100}\u{1161}\u{11A8}");
}

#[test]
fn unchanged_text_does_not_touch_the_output() {
    let mut out = vec![1, 2, 3];
    let source = units("caf\u{E9} \u{4E2D}\u{6587} \u{1F600}");
    assert_eq!(normalize(&source, NFC, &mut out), Outcome::Unchanged);
    assert_eq!(out, [1, 2, 3]);
    let decomposed = units("cafe\u{301}");
    assert_eq!(normalize(&decomposed, NFD, &mut out), Outcome::Unchanged);
}

#[test]
fn lone_surrogates_pass_through() {
    for form in [NFC, NFD, NFKC, NFKD] {
        let source = [
            0xD800u16, 0x61, 0x301, 0xDC00, 0xDBFF, 0xD834, 0xDD5E, 0xDFFF, 0x63, 0x327,
        ];
        let result = run(&source, form);
        let expected: Vec<u16> = match form {
            NFC | NFKC => vec![
                0xD800, 0xE1, 0xDC00, 0xDBFF, 0xD834, 0xDD57, 0xD834, 0xDD65, 0xDFFF, 0xE7,
            ],
            _ => vec![
                0xD800, 0x61, 0x301, 0xDC00, 0xDBFF, 0xD834, 0xDD57, 0xD834, 0xDD65, 0xDFFF, 0x63,
                0x327,
            ],
        };
        assert_eq!(result, expected, "form {form}");
    }
}

#[test]
fn shorter_output_is_a_changed_prefix() {
    // The normalized text is a proper prefix of the source.
    let source = units("e\u{301}\u{0}");
    assert_eq!(run(&source, NFC), units("\u{E9}\u{0}"));
    let source = units("a\u{300}");
    let mut out = Vec::new();
    assert_eq!(normalize(&source, NFC, &mut out), Outcome::Changed);
    assert_eq!(out, units("\u{E0}"));
}

#[test]
fn passthrough_bounds() {
    // The runtime skips the engine for text below these bounds.
    for (form, bound) in [(NFC, 0x300), (NFD, 0xC0), (NFKC, 0xA0), (NFKD, 0xA0)] {
        let all: Vec<u16> = (0..bound).collect();
        assert_eq!(run(&all, form), all, "form {form}");
        // Neighbours inside the bound never combine.
        for first in 0..bound {
            for second in [0u16, 0x41, 0x7F, (bound - 1)] {
                let pair = [first, second];
                assert_eq!(run(&pair, form), pair);
                let pair = [second, first];
                assert_eq!(run(&pair, form), pair);
            }
        }
    }
    // The bounds are tight: the first code point past each one changes.
    assert_ne!(run(&[0xC0], NFD), [0xC0]);
    assert_ne!(run(&[0xA0], NFKD), [0xA0]);
    assert_ne!(run(&[0xA0], NFKC), [0xA0]);
    assert_ne!(run(&[0x41, 0x300], NFC), [0x41, 0x300]);
}

#[test]
fn compare_uses_canonical_equivalence() {
    let compare = |left: &str, right: &str| {
        let state = state();
        let (a, b) = (units(left), units(right));
        let pointer = fs_norm_input((a.len() + b.len()) as u32);
        let buffer = unsafe { std::slice::from_raw_parts_mut(pointer, a.len() + b.len()) };
        buffer[..a.len()].copy_from_slice(&a);
        buffer[a.len()..].copy_from_slice(&b);
        let _ = state;
        fs_norm_compare(a.len() as u32, (a.len() + b.len()) as u32)
    };
    assert_eq!(compare("o\u{308}", "\u{F6}"), 0);
    assert_eq!(compare("\u{1111}\u{1171}\u{11B6}", "\u{D4DB}"), 0);
    assert_eq!(compare("\u{E9}", "f"), -1);
    assert_eq!(compare("f", "\u{E9}"), 1);
    assert_eq!(compare("a", "a\u{301}"), -1);
    assert_eq!(compare("", ""), 0);
}

/// Part 0 of NormalizationTest.txt, when FERROSCRIPT_NORMALIZATION_TEST names it.
#[test]
fn normalization_test_file() {
    let Ok(path) = std::env::var("FERROSCRIPT_NORMALIZATION_TEST") else {
        eprintln!("FERROSCRIPT_NORMALIZATION_TEST is not set; skipping");
        return;
    };
    let text = std::fs::read_to_string(path).unwrap();
    let mut listed = std::collections::HashSet::new();
    let mut single = false;
    let mut cases = 0;
    for line in text.lines() {
        if line.starts_with("@Part1") {
            single = true;
        } else if line.starts_with("@Part") {
            single = false;
        }
        let line = line.split('#').next().unwrap().trim();
        if line.is_empty() || line.starts_with('@') {
            continue;
        }
        let fields: Vec<Vec<u16>> = line
            .split(';')
            .take(5)
            .map(|field| {
                field
                    .split_whitespace()
                    .map(|c| u32::from_str_radix(c, 16).unwrap())
                    .map(|c| char::from_u32(c).unwrap())
                    .collect::<String>()
                    .encode_utf16()
                    .collect()
            })
            .collect();
        if single {
            let c = char::decode_utf16(fields[0].iter().copied())
                .next()
                .unwrap()
                .unwrap();
            listed.insert(c);
        }
        let (c1, c2, c3, c4, c5) = (&fields[0], &fields[1], &fields[2], &fields[3], &fields[4]);
        for c in [c1, c2, c3] {
            assert_eq!(&run(c, NFC), c2, "NFC {line}");
            assert_eq!(&run(c, NFD), c3, "NFD {line}");
        }
        for c in [c4, c5] {
            assert_eq!(&run(c, NFC), c4, "NFC {line}");
            assert_eq!(&run(c, NFD), c5, "NFD {line}");
        }
        for c in [c1, c2, c3, c4, c5] {
            assert_eq!(&run(c, NFKC), c4, "NFKC {line}");
            assert_eq!(&run(c, NFKD), c5, "NFKD {line}");
        }
        cases += 1;
    }
    assert!(cases > 19000, "only {cases} cases");
    // Every scalar value not listed in Part 1 is unchanged in all forms.
    for c in (0..=0x10FFFFu32).filter_map(char::from_u32) {
        if listed.contains(&c) {
            continue;
        }
        let mut units = [0u16; 2];
        let units = c.encode_utf16(&mut units).to_vec();
        for form in [NFC, NFD, NFKC, NFKD] {
            assert_eq!(run(&units, form), units, "U+{:04X} form {form}", c as u32);
        }
    }
}

/// A checksum of every code point's normalization in context. The compiled
/// runtime computes the same one in JavaScript (checksum.js), which checks
/// its copying and offsets against this crate for all of Unicode: FNV-1a over
/// the UTF-16 units of each form of `s`, `a` + `s`, `s` + U+0301 and
/// `xy` + `s` + U+0323 + `z`, with 0xFFFF after each result.
#[test]
#[ignore = "prints a checksum; run with --ignored --nocapture"]
fn exhaustive_checksum() {
    let mut hash = 0x811c9dc5u32;
    let mut mix = |units: &[u16]| {
        for &unit in units {
            hash = (hash ^ u32::from(unit)).wrapping_mul(16777619);
        }
        hash = (hash ^ 0xffff).wrapping_mul(16777619);
    };
    for point in 0..=0x10FFFFu32 {
        let mut s = Vec::new();
        match char::from_u32(point) {
            Some(c) => {
                let mut buffer = [0u16; 2];
                s.extend_from_slice(c.encode_utf16(&mut buffer));
            }
            None => s.push(point as u16),
        }
        let contexts: [(&[u16], &[u16]); 4] = [
            (&[], &[]),
            (&[0x61], &[]),
            (&[], &[0x301]),
            (&[0x78, 0x79], &[0x323, 0x7a]),
        ];
        for (before, after) in contexts {
            let text: Vec<u16> = [before, &s, after].concat();
            for form in [NFC, NFD, NFKC, NFKD] {
                mix(&run(&text, form));
            }
        }
    }
    std::println!("hash {hash:x}");
}
