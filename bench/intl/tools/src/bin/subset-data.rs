//! Write an `ICU4X_DATA_DIR` that keeps only some locales of ICU4X's compiled
//! data, and report how many data bytes each marker has per locale.
//!
//! ```text
//! subset-data --out DIR --locales und,en,ja,pl [--report FILE] [--keys FILE] DATA_DIR...
//! ```
//!
//! Each `DATA_DIR` is the `data/` directory of an `icu_*_data` crate. Every
//! `*.rs.data` file keyed by a zerotrie keeps the identifiers whose locale is
//! one of `--locales` (`und`, the root, should be among them, since lookups
//! fall back to it), with a rebuilt trie and only the values those
//! identifiers reach; singleton and empty markers are copied unchanged. With
//! `--locales all` nothing is dropped. `DIR/mod.rs` includes every file, as
//! the `icu_*_data` crates expect when `ICU4X_DATA_DIR` is set; all data
//! crates in one build read the same directory, so pass all of theirs.
//!
//! `--keys` writes each marker's kept identifiers with their value's bytes.
//! A value's bytes are the decoded lengths of its string, byte-string and
//! char literals: the zero-copy data a payload carries, without the
//! pointers and lengths of the Rust structs (or of a postcard encoding).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use zerotrie::ZeroTrieSimpleAscii;

/// Decode one escape sequence at `s[i..]` (after the backslash). Returns the
/// decoded bytes and the index after the sequence.
fn escape(s: &[u8], mut i: usize, out: &mut Vec<u8>) -> usize {
    let c = s[i];
    i += 1;
    match c {
        b'n' => out.push(b'\n'),
        b'r' => out.push(b'\r'),
        b't' => out.push(b'\t'),
        b'0' => out.push(0),
        b'\\' => out.push(b'\\'),
        b'\'' => out.push(b'\''),
        b'"' => out.push(b'"'),
        b'x' => {
            let hex = std::str::from_utf8(&s[i..i + 2]).unwrap();
            out.push(u8::from_str_radix(hex, 16).unwrap());
            i += 2;
        }
        b'u' => {
            assert_eq!(s[i], b'{');
            let end = i + s[i..].iter().position(|&b| b == b'}').unwrap();
            let hex = std::str::from_utf8(&s[i + 1..end]).unwrap().replace('_', "");
            let ch = char::from_u32(u32::from_str_radix(&hex, 16).unwrap()).unwrap();
            let mut buf = [0; 4];
            out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
            i = end + 1;
        }
        b'\n' => {
            while i < s.len() && s[i].is_ascii_whitespace() {
                i += 1;
            }
        }
        other => panic!("unknown escape \\{}", other as char),
    }
    i
}

/// A literal starting at `s[i]`, if any: (decoded bytes, end index).
fn literal(s: &[u8], i: usize) -> Option<(Vec<u8>, usize)> {
    let start = i;
    let mut j = i;
    if s[j] == b'b' {
        j += 1;
    }
    let raw = j < s.len() && s[j] == b'r';
    if raw {
        j += 1;
    }
    // A literal must not be the tail of an identifier.
    if start > 0 && (s[start - 1].is_ascii_alphanumeric() || s[start - 1] == b'_') {
        return None;
    }
    if raw {
        let mut hashes = 0;
        while j < s.len() && s[j] == b'#' {
            hashes += 1;
            j += 1;
        }
        if j >= s.len() || s[j] != b'"' {
            return None;
        }
        let body = j + 1;
        let mut k = body;
        loop {
            if s[k] == b'"' && s[k + 1..].iter().take(hashes).filter(|&&b| b == b'#').count() == hashes {
                return Some((s[body..k].to_vec(), k + 1 + hashes));
            }
            k += 1;
        }
    }
    if j < s.len() && s[j] == b'"' {
        let mut out = Vec::new();
        let mut k = j + 1;
        while s[k] != b'"' {
            if s[k] == b'\\' {
                k = escape(s, k + 1, &mut out);
            } else {
                out.push(s[k]);
                k += 1;
            }
        }
        return Some((out, k + 1));
    }
    if j == start && s[j] == b'\'' {
        // A char literal ('x', '\n', '\u{..}'), not a lifetime ('static).
        let mut out = Vec::new();
        let mut k = j + 1;
        if s[k] == b'\\' {
            k = escape(s, k + 1, &mut out);
        } else {
            let ch = std::str::from_utf8(&s[k..]).ok().or_else(|| {
                // Find a valid UTF-8 prefix of up to 4 bytes.
                (1..=4).rev().find_map(|n| std::str::from_utf8(&s[k..k + n]).ok())
            })?;
            let c = ch.chars().next()?;
            out.extend_from_slice(c.to_string().as_bytes());
            k += c.len_utf8();
        }
        if k < s.len() && s[k] == b'\'' {
            return Some((out, k + 1));
        }
        return None;
    }
    None
}

/// Split the elements of the array literal whose `[` is at `open`. Returns the
/// index of the closing `]` and each element's range and literal bytes.
fn elements(s: &[u8], open: usize) -> (usize, Vec<(usize, usize, usize)>) {
    let mut depth = 0i32;
    let mut i = open + 1;
    let mut start = i;
    let mut bytes = 0usize;
    let mut out = Vec::new();
    loop {
        if let Some((decoded, end)) = literal(s, i) {
            bytes += decoded.len();
            i = end;
            continue;
        }
        match s[i] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b'}' => depth -= 1,
            b']' => {
                if depth == 0 {
                    if s[start..i].iter().any(|b| !b.is_ascii_whitespace()) {
                        out.push((start, i, bytes));
                    }
                    return (i, out);
                }
                depth -= 1;
            }
            b',' if depth == 0 => {
                out.push((start, i, bytes));
                bytes = 0;
                start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
}

fn find(s: &[u8], needle: &str, from: usize) -> Option<usize> {
    s[from..].windows(needle.len()).position(|w| w == needle.as_bytes()).map(|p| p + from)
}

fn escape_bytes(bytes: &[u8]) -> String {
    let mut out = String::from("b\"");
    for &b in bytes {
        match b {
            b'"' => out.push_str("\\\""),
            b'\\' => out.push_str("\\\\"),
            0x20..=0x7e => out.push(b as char),
            _ => write!(out, "\\x{b:02X}").unwrap(),
        }
    }
    out.push('"');
    out
}

struct MarkerReport {
    file: String,
    identifiers: usize,
    kept_identifiers: usize,
    values: usize,
    kept_values: usize,
    value_bytes: usize,
    kept_value_bytes: usize,
    trie_bytes: usize,
    kept_trie_bytes: usize,
    /// Per kept locale: bytes of the distinct values its identifiers reach.
    per_locale: BTreeMap<String, usize>,
    /// Per kept identifier (`locale/attributes`): its value's bytes.
    keys: BTreeMap<String, usize>,
}

fn subset(text: &str, keep: Option<&BTreeSet<String>>) -> Option<(String, MarkerReport)> {
    let s = text.as_bytes();
    let trie_at = find(s, "const TRIE", 0)?;
    let store_at = find(s, "store", trie_at)?;
    let lit_at = find(s, "b\"", store_at)?;
    let (trie_bytes, trie_end) = literal(s, lit_at)?;
    let values_at = find(s, "const VALUES", trie_end)?;
    let eq = find(s, "=", values_at)?;
    let open = eq + s[eq..].iter().position(|&b| b == b'[')?;
    let (close, items) = elements(s, open);

    let trie = ZeroTrieSimpleAscii::from_store(&trie_bytes[..]);
    let entries: Vec<(String, usize)> = trie.iter().collect();
    let kept: Vec<&(String, usize)> = entries
        .iter()
        .filter(|(key, _)| {
            let locale = key.split('\x1e').next().unwrap();
            keep.is_none_or(|keep| keep.contains(locale))
        })
        .collect();
    let mut remap: BTreeMap<usize, usize> = BTreeMap::new();
    for (_, index) in &kept {
        let next = remap.len();
        remap.entry(*index).or_insert(next);
    }
    // Keep values in their original order.
    let order: Vec<usize> = remap.keys().copied().collect();
    let remap: BTreeMap<usize, usize> = order.iter().enumerate().map(|(new, &old)| (old, new)).collect();
    let new_trie: ZeroTrieSimpleAscii<Vec<u8>> =
        kept.iter().map(|(key, index)| (key.as_bytes(), remap[index])).collect();

    let mut per_locale: BTreeMap<String, BTreeSet<usize>> = BTreeMap::new();
    for (key, index) in &kept {
        let locale = key.split('\x1e').next().unwrap().to_string();
        per_locale.entry(locale).or_default().insert(*index);
    }
    let report = MarkerReport {
        file: String::new(),
        identifiers: entries.len(),
        kept_identifiers: kept.len(),
        values: items.len(),
        kept_values: order.len(),
        value_bytes: items.iter().map(|item| item.2).sum(),
        kept_value_bytes: order.iter().map(|&i| items[i].2).sum(),
        trie_bytes: trie_bytes.len(),
        kept_trie_bytes: new_trie.as_bytes().len(),
        per_locale: per_locale
            .into_iter()
            .map(|(locale, indices)| (locale, indices.iter().map(|&i| items[i].2).sum()))
            .collect(),
        keys: kept.iter().map(|(key, index)| (key.replace('\x1e', "/"), items[*index].2)).collect(),
    };

    let mut out = String::with_capacity(text.len());
    out.push_str(&text[..lit_at]);
    out.push_str(&escape_bytes(new_trie.as_bytes()));
    out.push_str(&text[trie_end..open + 1]);
    for (n, &old) in order.iter().enumerate() {
        if n > 0 {
            out.push(',');
        }
        let (start, end, _) = items[old];
        out.push_str(&text[start..end]);
    }
    out.push_str(&text[close..]);
    Some((out, report))
}

/// The literal bytes of a singleton marker's one value (kept unchanged).
fn singleton(text: &str) -> Option<MarkerReport> {
    let s = text.as_bytes();
    let at = find(s, "const SINGLETON", 0)?;
    let mut i = find(s, "=", at)? + 1;
    let mut depth = 0i32;
    let mut bytes = 0;
    loop {
        if let Some((decoded, end)) = literal(s, i) {
            bytes += decoded.len();
            i = end;
            continue;
        }
        match s[i] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            b';' if depth == 0 => break,
            _ => {}
        }
        i += 1;
    }
    Some(MarkerReport {
        file: String::new(),
        identifiers: 1,
        kept_identifiers: 1,
        values: 1,
        kept_values: 1,
        value_bytes: bytes,
        kept_value_bytes: bytes,
        trie_bytes: 0,
        kept_trie_bytes: 0,
        per_locale: [("und".to_string(), bytes)].into(),
        keys: [("und".to_string(), bytes)].into(),
    })
}

fn main() {
    let mut args = std::env::args().skip(1);
    let mut out_dir: Option<PathBuf> = None;
    let mut locales: Option<BTreeSet<String>> = None;
    let mut report_path: Option<PathBuf> = None;
    let mut keys_path: Option<PathBuf> = None;
    let mut inputs = Vec::new();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--out" => out_dir = Some(args.next().unwrap().into()),
            "--report" => report_path = Some(args.next().unwrap().into()),
            "--keys" => keys_path = Some(args.next().unwrap().into()),
            "--locales" => {
                let list = args.next().unwrap();
                locales = (list != "all").then(|| list.split(',').map(str::to_string).collect());
            }
            _ => inputs.push(PathBuf::from(arg)),
        }
    }
    let out_dir = out_dir.expect("--out DIR");
    std::fs::create_dir_all(&out_dir).unwrap();
    let mut includes = Vec::new();
    let mut make_provider = None;
    let mut reports = Vec::new();
    for input in &inputs {
        let mod_rs = std::fs::read_to_string(input.join("mod.rs")).unwrap();
        if make_provider.is_none() {
            let start = mod_rs.find("/// Marks a type as a data provider").unwrap();
            let end = mod_rs.find("pub use __make_provider as make_provider;").unwrap();
            make_provider = Some(mod_rs[start..end + "pub use __make_provider as make_provider;".len()].to_string());
        }
        for line in mod_rs.lines().filter(|l| l.starts_with("include!(")) {
            let file = line.trim_start_matches("include!(\"").trim_end_matches("\");");
            includes.push(line.to_string());
            let text = std::fs::read_to_string(input.join(file)).unwrap();
            let written = match subset(&text, locales.as_ref()) {
                Some((subset_text, mut report)) => {
                    report.file = format!("{}/{}", crate_name(input), file);
                    reports.push(report);
                    subset_text
                }
                None => {
                    if let Some(mut report) = singleton(&text) {
                        report.file = format!("{}/{}", crate_name(input), file);
                        reports.push(report);
                    }
                    text
                }
            };
            std::fs::write(out_dir.join(file), written).unwrap();
        }
    }
    let mut mod_rs = String::from("// @generated by bench/intl/tools subset-data\n");
    mod_rs.push_str(make_provider.as_deref().unwrap_or(""));
    mod_rs.push('\n');
    for line in includes {
        mod_rs.push_str(&line);
        mod_rs.push('\n');
    }
    std::fs::write(out_dir.join("mod.rs"), mod_rs).unwrap();

    if let Some(path) = keys_path {
        let keys: serde_json::Map<String, serde_json::Value> = reports
            .iter()
            .map(|r| {
                let stem = r.file.rsplit('/').next().unwrap().trim_end_matches(".rs.data").to_string();
                (stem, serde_json::to_value(&r.keys).unwrap())
            })
            .collect();
        std::fs::write(path, serde_json::to_string(&keys).unwrap()).unwrap();
    }
    if let Some(path) = report_path {
        let json: Vec<_> = reports
            .iter()
            .map(|r| {
                serde_json::json!({
                    "file": r.file,
                    "identifiers": r.identifiers,
                    "kept_identifiers": r.kept_identifiers,
                    "values": r.values,
                    "kept_values": r.kept_values,
                    "value_bytes": r.value_bytes,
                    "kept_value_bytes": r.kept_value_bytes,
                    "trie_bytes": r.trie_bytes,
                    "kept_trie_bytes": r.kept_trie_bytes,
                    "per_locale": r.per_locale,
                })
            })
            .collect();
        std::fs::write(path, serde_json::to_string_pretty(&json).unwrap()).unwrap();
    }
}

fn crate_name(data_dir: &Path) -> String {
    data_dir
        .parent()
        .and_then(Path::file_name)
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}
