//! Split a core Wasm module's bytes by section and its code by Rust crate.
//!
//! `wasm-sizes MODULE.wasm` prints JSON: the file size, each section's size,
//! code bytes (function bodies), data bytes (segment contents), and the body
//! bytes of each crate, attributed by the demangled function name in the
//! name section (the crate of the outermost path, or of `T` for drop glue and
//! `<T as Trait>` impls). Deserialization code (`is_serde`) is also summed as
//! `serde_bytes`. `wasm-sizes MODULE.wasm N` also lists the N largest bodies.

use std::collections::BTreeMap;
use wasmparser::{KnownCustom, Name, Parser, Payload, TypeRef};

fn crate_of(name: &str) -> String {
    let mut s = name;
    loop {
        let trimmed = s
            .trim_start_matches('<')
            .trim_start_matches('&')
            .trim_start_matches("mut ")
            .trim_start_matches("dyn ")
            .trim_start_matches("const ")
            .trim_start_matches('[')
            .trim_start_matches('(')
            .trim_start_matches("*const ")
            .trim_start_matches("*mut ");
        let trimmed = trimmed
            .strip_prefix("core::ptr::drop_in_place<")
            .unwrap_or(trimmed);
        if trimmed.len() == s.len() {
            break;
        }
        s = trimmed;
    }
    let end = s
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .unwrap_or(s.len());
    if end == 0 {
        return "?".into();
    }
    s[..end].to_string()
}

/// Deserialization code proper: serde and postcard functions and the
/// `Deserialize` impls and visitors of data structs. (Constructors that are
/// merely monomorphized over `DeserializingBufferProvider` do not count.)
fn is_serde(name: &str) -> bool {
    name.starts_with("postcard::")
        || name.starts_with("serde_core::")
        || name.starts_with("<postcard::")
        || name.contains("serde_core::de::Deserialize>::deserialize")
        || name.contains("serde_core::de::Visitor>")
        || name.contains("serde_core::de::DeserializeSeed>")
        || name.contains(" as serde_core::de::")
}

fn main() {
    let path = std::env::args().nth(1).expect("usage: wasm-sizes MODULE.wasm [TOP]");
    let top: usize = std::env::args().nth(2).map_or(0, |n| n.parse().expect("TOP"));
    let mut largest: Vec<(u64, String)> = Vec::new();
    let bytes = std::fs::read(&path).expect("read module");
    let mut sections: BTreeMap<String, u64> = BTreeMap::new();
    let mut imported_functions = 0u32;
    let mut imports = Vec::new();
    let mut bodies: Vec<u64> = Vec::new();
    let mut names: BTreeMap<u32, String> = BTreeMap::new();
    let mut data_bytes = 0u64;
    let mut data_segments = 0u64;
    let mut exports = Vec::new();
    for payload in Parser::new(0).parse_all(&bytes) {
        let payload = payload.expect("parse");
        let mut add = |name: &str, range: std::ops::Range<u64>| {
            *sections.entry(name.to_string()).or_default() += range.end - range.start;
        };
        match payload {
            Payload::TypeSection(r) => add("type", r.range()),
            Payload::ImportSection(r) => {
                add("import", r.range());
                for import in r.into_imports() {
                    let import = import.expect("import");
                    if matches!(import.ty, TypeRef::Func(_)) {
                        imported_functions += 1;
                    }
                    imports.push(format!("{}::{}", import.module, import.name));
                }
            }
            Payload::FunctionSection(r) => add("function", r.range()),
            Payload::TableSection(r) => add("table", r.range()),
            Payload::MemorySection(r) => add("memory", r.range()),
            Payload::GlobalSection(r) => add("global", r.range()),
            Payload::ExportSection(r) => {
                add("export", r.range());
                for export in r {
                    exports.push(export.expect("export").name.to_string());
                }
            }
            Payload::ElementSection(r) => add("element", r.range()),
            Payload::DataSection(r) => {
                add("data", r.range());
                for segment in r {
                    data_bytes += segment.expect("data").data.len() as u64;
                    data_segments += 1;
                }
            }
            Payload::CodeSectionStart { unchecked_range, .. } => add("code", unchecked_range),
            Payload::CodeSectionEntry(body) => {
                let range = body.range();
                bodies.push(range.end - range.start);
            }
            Payload::CustomSection(r) => {
                add(&format!("custom:{}", r.name()), r.range());
                if let KnownCustom::Name(reader) = r.as_known() {
                    for name in reader {
                        if let Ok(Name::Function(map)) = name {
                            for naming in map {
                                let naming = naming.expect("name");
                                names.insert(naming.index, naming.name.to_string());
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    let code_bytes: u64 = bodies.iter().sum();
    let mut crates: BTreeMap<String, u64> = BTreeMap::new();
    let mut serde_bytes = 0u64;
    for (i, size) in bodies.iter().enumerate() {
        let index = imported_functions + i as u32;
        let name = names
            .get(&index)
            .map(|raw| format!("{:#}", rustc_demangle::demangle(raw)))
            .unwrap_or_else(|| "?".into());
        // LTO inlines most of a component into the exported entry point that
        // calls it, so entry points get their own bucket; other unmangled
        // functions (memcpy, ...) are named as they are.
        let bucket = if exports.contains(&name) {
            "(entry points)".to_string()
        } else if !name.contains("::") {
            name.clone()
        } else {
            crate_of(&name)
        };
        *crates.entry(bucket).or_default() += size;
        if is_serde(&name) {
            serde_bytes += size;
        }
        largest.push((*size, name));
    }
    let file = bytes.len() as u64;
    let custom: u64 = sections
        .iter()
        .filter(|(k, _)| k.starts_with("custom:"))
        .map(|(_, v)| v)
        .sum();
    let mut crates: Vec<_> = crates.into_iter().collect();
    crates.sort_by(|a, b| b.1.cmp(&a.1));
    largest.sort_by(|a, b| b.0.cmp(&a.0));
    largest.truncate(top);
    let largest: Vec<_> = largest.into_iter().map(|(n, name)| serde_json::json!([n, name])).collect();
    let report = serde_json::json!({
        "file": path,
        "file_bytes": file,
        "without_custom_bytes": file - custom,
        "code_bytes": code_bytes,
        "data_bytes": data_bytes,
        "data_segments": data_segments,
        "functions": bodies.len(),
        "imports": imports,
        "exports": exports,
        "sections": sections,
        "serde_bytes": serde_bytes,
        "largest": largest,
        "crates": crates.into_iter().map(|(k, v)| serde_json::json!([k, v])).collect::<Vec<_>>(),
    });
    println!("{}", serde_json::to_string_pretty(&report).unwrap());
}
