//! The `name` section of the Wasm Offscript emits.
//!
//! The text format names every block, `if` and local, and the encoder turns
//! those identifiers into the name section. Wasmtime reads only the module and
//! function names (for backtraces); it reads local names only for native debug
//! info, which Offscript does not enable, and ignores labels. Labels and
//! locals are mostly machine-generated (`$fs_control_N` from the exception
//! adapter, `$temp-N`, the JS function ABI's `$scope`/`$this`/`$meta`) and were
//! about 40% of the minimal program. By default only those two subsections are
//! dropped; module, function, type, field, global and tag names stay.
//! `OFFSCRIPT_WASM_NAMES=all` keeps every name, for reading the output with a
//! disassembler. Runtime/whole-program images additionally omit global and
//! data-segment debug names; script units keep them for relocation diagnostics.
use anyhow::{Context, Result, ensure};
use std::ops::Range;
use wasmparser::BinaryReader;

const LOCAL_NAMES: u8 = 2;
const LABEL_NAMES: u8 = 3;

/// Whether to emit every name (`OFFSCRIPT_WASM_NAMES=all`).
pub(crate) fn keep_all() -> bool {
    std::env::var_os("OFFSCRIPT_WASM_NAMES").is_some_and(|value| value == "all")
}

/// Drop local and label names from an encoded module, unless all names are
/// requested. Other sections are untouched.
pub(crate) fn prune(module: Vec<u8>) -> Result<Vec<u8>> {
    if keep_all() {
        return Ok(module);
    }
    prune_names(module)
}

/// Runtime and whole-program images need function/type/field names for
/// diagnostics, but never inspect global/data debug names at execution time.
/// Script units retain those names for relocation diagnostics and tooling.
pub(crate) fn prune_runtime(module: Vec<u8>) -> Result<Vec<u8>> {
    if keep_all() { return Ok(module); }
    prune_selected_names(module, true)
}

fn prune_names(module: Vec<u8>) -> Result<Vec<u8>> {
    prune_selected_names(module, false)
}

fn prune_selected_names(mut module: Vec<u8>, runtime: bool) -> Result<Vec<u8>> {
    let Some((section, subsections)) = name_section(&module)? else {
        return Ok(module);
    };
    let mut payload = Vec::with_capacity(subsections.len() + 5);
    leb(&mut payload, 4);
    payload.extend_from_slice(b"name");
    let mut offset = subsections.start;
    let mut dropped = false;
    while offset < subsections.end {
        let start = offset;
        let id = module[offset];
        let (size, length) = read_u32(&module[offset + 1..subsections.end])?;
        offset += 1 + length + size as usize;
        ensure!(offset <= subsections.end, "truncated name subsection");
        if id == LOCAL_NAMES || id == LABEL_NAMES || (runtime && (id == 7 || id == 9)) {
            dropped = true;
        } else {
            payload.extend_from_slice(&module[start..offset]);
        }
    }
    if !dropped {
        return Ok(module);
    }
    let mut replacement = Vec::with_capacity(payload.len() + 6);
    replacement.push(0);
    leb(&mut replacement, payload.len() as u32);
    replacement.extend_from_slice(&payload);
    module.splice(section, replacement);
    Ok(module)
}

/// The name of the Wasm function whose JavaScript body `name` runs part of,
/// for the functions the compiler derives from a body: the scalar entry
/// (`fs_scalar_body_f-1`), the pieces of an async function
/// (`fs_async_f-1_b3`, `fs_async_f-1_b0_resume`, `fs_async_f-1_settle`) and
/// the continuations of an await (`fc-f-1-2`).
pub(crate) fn derived_base(name: &str) -> Option<&str> {
    let name = if let Some(scalar) = name.strip_prefix("fs_scalar_body_") {
        let scalar = scalar.strip_suffix("_numbers").unwrap_or(scalar);
        scalar.strip_suffix("_numeric_return").unwrap_or(scalar)
    } else {
        name
    };
    // Only the copied source body is a JS frame. Its budget/strictness
    // wrapper remains internal, avoiding a duplicate frame if not inlined.
    let name = name.strip_suffix("_wasm_numbers_body").unwrap_or(name);
    if let Some(rest) = name.strip_prefix("fs_async_") {
        // `f-1` then `_b<digits>` or `_settle`.
        let cut = rest.rfind("_settle").filter(|&at| at + 7 == rest.len()).or_else(|| {
            let at = rest.find("_b")?;
            rest[at + 2..].starts_with(|c: char| c.is_ascii_digit()).then_some(at)
        })?;
        return Some(&rest[..cut]);
    }
    if let Some(rest) = name.strip_prefix("fc-") {
        let (base, counter) = rest.rsplit_once('-')?;
        return counter.bytes().all(|b| b.is_ascii_digit()).then_some(base);
    }
    Some(name)
}

/// The call sites of each function (by function index): the offset of each
/// call instruction from the start of the function's body, and the byte
/// offset of the call in the function's text, ascending by instruction.
/// Per function: its calls' (instruction offset, text offset, callee + 1 or
/// 0 for an indirect call).
type CallSites = std::collections::HashMap<u32, Vec<(u32, u32, u32)>>;

/// Remove the call-site markers the front end leaves after every call and
/// `new` (`i32.const jawsm::SITE_MARKER | offset; drop`, a no-op) and give
/// the calls before each marker, back to the previous marker, its offset.
/// A marker with `jawsm::SITE_RESET` (a statement's end) gives none.
/// Scan any edited bodies in place of their originals. This way we record
/// final offsets and emit the changed code section only once.
fn strip_call_sites(module: Vec<u8>, edits: inline_helpers::Edits) -> Result<(Vec<u8>, CallSites)> {
    use wasmparser::{Operator, Parser, Payload};
    let mut sites = CallSites::new();
    let mut imported = 0_u32;
    let mut code: Option<Range<usize>> = None;
    fn leb_size(value: usize) -> usize {
        (usize::BITS - (value | 1).leading_zeros()).div_ceil(7) as usize
    }
    let mut bodies = Vec::new();
    let mut encoded = 0;
    let mut any = !edits.is_empty();
    for payload in Parser::new(0).parse_all(&module) {
        match payload? {
            Payload::ImportSection(reader) => {
                for import in reader.into_imports() {
                    if matches!(import?.ty, wasmparser::TypeRef::Func(_) | wasmparser::TypeRef::FuncExact(_)) {
                        imported += 1;
                    }
                }
            }
            Payload::CodeSectionStart { unchecked_range, .. } => code = Some(unchecked_range.start as usize..unchecked_range.end as usize),
            Payload::CodeSectionEntry(body) => {
                let index = imported + bodies.len() as u32;
                let body = match edits.get(&index) {
                    Some(bytes) => wasmparser::FunctionBody::new(BinaryReader::new(bytes, 0)),
                    None => body,
                };
                let start = body.range().start as usize;
                let mut markers = Vec::new();
                let mut pending: Vec<(u32, u32)> = Vec::new();
                let mut found = Vec::new();
                let mut removed = 0_u32;
                let mut previous: Option<(i32, usize)> = None;
                let mut reader = body.get_operators_reader()?;
                while !reader.eof() {
                    let (operator, offset) = reader.read_with_offset()?;
                    let offset = offset as usize - start;
                    match operator {
                        Operator::Drop => {
                            if let Some((value, at)) = previous.filter(|(value, _)| value & !0x00FF_FFFF == jawsm::SITE_MARKER) {
                                let end = reader.original_position() as usize - start;
                                markers.push(at..end);
                                removed += (end - at) as u32;
                                let delta = (value & 0x00FF_FFFF) as u32;
                                if delta != jawsm::SITE_RESET as u32 {
                                    found.extend(pending.drain(..).map(|(call, callee)| (call, delta, callee)));
                                } else {
                                    pending.clear();
                                }
                                previous = None;
                                continue;
                            }
                        }
                        Operator::Call { function_index } | Operator::ReturnCall { function_index } => {
                            pending.push((offset as u32 - removed, function_index + 1));
                        }
                        Operator::CallRef { .. } | Operator::CallIndirect { .. }
                        | Operator::ReturnCallRef { .. } | Operator::ReturnCallIndirect { .. } => {
                            pending.push((offset as u32 - removed, 0));
                        }
                        _ => {}
                    }
                    previous = match operator {
                        Operator::I32Const { value } => Some((value, offset)),
                        _ => None,
                    };
                }
                any |= !markers.is_empty();
                if !found.is_empty() {
                    sites.insert(index, found);
                }
                let size = body.as_bytes().len() - removed as usize;
                encoded += leb_size(size) + size;
                bodies.push((body.as_bytes(), size, markers));
            }
            _ => {}
        }
    }
    if !any {
        return Ok((module, sites));
    }
    let code = code.context("code section")?;
    let header_start = section_header_start(&module, code.start)?;
    encoded += leb_size(bodies.len());
    let mut out = Vec::with_capacity(module.len() - code.len() + encoded + 4);
    out.extend_from_slice(&module[..header_start]);
    out.push(10);
    leb(&mut out, encoded as u32);
    leb(&mut out, bodies.len() as u32);
    for (body, size, markers) in bodies {
        leb(&mut out, size as u32);
        let mut at = 0;
        for marker in markers {
            out.extend_from_slice(&body[at..marker.start]);
            at = marker.end;
        }
        out.extend_from_slice(&body[at..]);
    }
    out.extend_from_slice(&module[code.end..]);
    Ok((out, sites))
}

/// Where the header (id and size) of the section whose contents start at
/// `contents` begins.
fn section_header_start(module: &[u8], contents: usize) -> Result<usize> {
    let mut offset = 8;
    while offset < module.len() {
        let (size, length) = read_u32(&module[offset + 1..])?;
        let start = offset + 1 + length;
        if start == contents {
            return Ok(offset);
        }
        offset = start + size as usize;
    }
    anyhow::bail!("code section header")
}

/// Base64 VLQ, as source maps write numbers: five bits a digit, low bits
/// first, continuation in the sixth; the first digit's lowest bit is the sign.
fn vlq(out: &mut String, value: i64) {
    const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut rest = if value < 0 { ((-value) << 1) | 1 } else { value << 1 } as u64;
    loop {
        let mut digit = (rest & 31) as usize;
        rest >>= 5;
        if rest != 0 {
            digit |= 32;
        }
        out.push(DIGITS[digit] as char);
        if rest == 0 {
            return;
        }
    }
}

mod inline_helpers;

/// Whole-program code is fully linked and final here. Run before recording
/// byte offsets so relocated calls have the locations of their source sites.
pub(crate) fn locate_whole_frames(
    module: Vec<u8>,
    sites: &std::collections::HashMap<&str, ((u64, u32), u32)>,
) -> Result<Vec<u8>> {
    locate_optimized_frames(module, sites, false)
}

/// Eager ESM units can inline their private helpers before frame locations
/// are fixed. Runtime imports have no definition here and remain calls.
pub(crate) fn locate_optimized_frames(
    module: Vec<u8>,
    sites: &std::collections::HashMap<&str, ((u64, u32), u32)>,
    unit: bool,
) -> Result<Vec<u8>> {
    // Full label names and branch hints use original instruction indices
    // and offsets. Leave their bodies untouched.
    // Split units have already saved their Tier 2 templates from the AST.
    // Their counters use data addresses and function indices, both unchanged
    // by these private body edits. Keep the whole-program tiering policy.
    let edits = if sites.is_empty() || keep_all() || (!unit && crate::tier2::enabled()) || crate::branch_hints::enabled() {
        Default::default()
    } else {
        crate::timings::time("inline runtime helpers", || inline_helpers::run(&module, sites, unit))?
    };
    locate(module, sites, &Default::default(), edits)
}

/// Locate source-defined functions for stack traces:
/// each function whose Wasm name is a key of `sites` (or a derived name of
/// one) gets `@<script>.<start>` appended in the name section, `<script>`
/// indexing the scripts the module name lists
/// (`offscript:<hash>.<length>+...`, hash in hexadecimal) and `<start>`
/// being the UTF-16 offset of the function's text. Only the name section
/// changes; a module without sites, or without a name section, is returned
/// as it is.
pub(crate) fn locate_frames(
    module: Vec<u8>,
    sites: &std::collections::HashMap<&str, ((u64, u32), u32)>,
) -> Result<Vec<u8>> {
    locate_batch_frames(module, sites, &std::collections::HashMap::new())
}

pub(crate) fn locate_batch_frames(
    module: Vec<u8>,
    sites: &std::collections::HashMap<&str, ((u64, u32), u32)>,
    class_prefixes: &std::collections::HashMap<String, u32>,
) -> Result<Vec<u8>> {
    locate(module, sites, class_prefixes, Default::default())
}

fn locate(
    module: Vec<u8>,
    sites: &std::collections::HashMap<&str, ((u64, u32), u32)>,
    class_prefixes: &std::collections::HashMap<String, u32>,
    edits: inline_helpers::Edits,
) -> Result<Vec<u8>> {
    let (mut module, calls) = strip_call_sites(module, edits)?;
    if sites.is_empty() {
        return Ok(module);
    }
    let Some((section, subsections)) = name_section(&module)? else {
        return Ok(module);
    };
    let mut scripts: Vec<(u64, u32)> = Vec::new();
    let mut functions = Vec::new();
    let mut rest = Vec::new();
    let mut offset = subsections.start;
    let mut located = 0_usize;
    while offset < subsections.end {
        let start = offset;
        let id = module[offset];
        let (size, length) = read_u32(&module[offset + 1..subsections.end])?;
        let body = offset + 1 + length;
        offset = body + size as usize;
        ensure!(offset <= subsections.end, "truncated name subsection");
        match id {
            // The module name is replaced below.
            0 => {}
            1 => {
                let bytes = &module[body..offset];
                let names = wasmparser::NameMap::new(wasmparser::BinaryReader::new(bytes, body as u64))?;
                let mut boxed = std::collections::HashMap::new();
                for name in names.clone() {
                    let name = name?;
                    if let Some(adapter) = name.name.strip_suffix("_numeric_return")
                        && adapter.starts_with("fs_scalar_body_")
                    {
                        boxed.insert(adapter, None);
                    }
                }
                if !boxed.is_empty() {
                    for name in names.clone() {
                        let name = name?;
                        if let Some(index) = boxed.get_mut(name.name) {
                            *index = Some(name.index);
                        }
                    }
                }
                leb(&mut functions, read_u32(bytes)?.0);
                for named in names {
                    let wasmparser::Naming { index, name } = named?;
                    leb(&mut functions, index);
                    // The boxed entry just invokes the moved body and boxes
                    // its result. It isn't another JavaScript activation.
                    let site = (!boxed.contains_key(name)).then(|| sites.get_key_value(name).or_else(|| {
                        let base = derived_base(name)?;
                        // A continuation of a piece: `fc-fs_async_f-1_b2-1`.
                        sites.get_key_value(base).or_else(|| sites.get_key_value(derived_base(base)?))
                    })).flatten();
                    match site {
                        Some((&owner, &(identity, position))) => {
                            let script = scripts.iter().position(|known| *known == identity).unwrap_or_else(|| {
                                scripts.push(identity);
                                scripts.len() - 1
                            });
                            let mut located_name = format!("{name}@{script}.{position}");
                            if let Some(Some(adapter)) = name.strip_suffix("_numeric_return").and_then(|name| boxed.get(name)) {
                                // Native inlining can fold the boxed entry
                                // and its body together into the caller.
                                located_name.push_str(&format!("#{adapter}"));
                            }
                            // The function's call sites: `~` and triples of
                            // VLQ numbers: differences of the instruction
                            // offset and of the text offset, and the callee
                            // plus one (0 for an indirect call), by which a
                            // call Cranelift inlined is found.
                            if let Some(calls) = calls.get(&index) {
                                located_name.push('~');
                                let (mut offset, mut text) = (0_i64, 0_i64);
                                let prefix = class_prefixes.get(owner).copied().unwrap_or(0);
                                for &(call, at, callee) in calls {
                                    let at = at.checked_add(prefix).context("constructor call site overflow")?;
                                    vlq(&mut located_name, i64::from(call) - offset);
                                    vlq(&mut located_name, i64::from(at) - text);
                                    vlq(&mut located_name, i64::from(callee));
                                    (offset, text) = (i64::from(call), i64::from(at));
                                }
                            }
                            leb(&mut functions, located_name.len() as u32);
                            functions.extend_from_slice(located_name.as_bytes());
                            located += 1;
                        }
                        None => {
                            leb(&mut functions, name.len() as u32);
                            functions.extend_from_slice(name.as_bytes());
                        }
                    }
                }
            }
            _ => rest.extend_from_slice(&module[start..offset]),
        }
    }
    if located == 0 {
        return Ok(module);
    }
    let mut payload = Vec::with_capacity(subsections.len() + 64 + located * 8);
    leb(&mut payload, 4);
    payload.extend_from_slice(b"name");
    let mut module_name = String::from("offscript:");
    for (index, (hash, length)) in scripts.iter().enumerate() {
        if index > 0 {
            module_name.push('+');
        }
        let _ = std::fmt::Write::write_fmt(&mut module_name, format_args!("{hash:016x}.{length}"));
    }
    let mut name = Vec::with_capacity(module_name.len() + 5);
    leb(&mut name, module_name.len() as u32);
    name.extend_from_slice(module_name.as_bytes());
    payload.push(0);
    leb(&mut payload, name.len() as u32);
    payload.extend_from_slice(&name);
    payload.push(1);
    leb(&mut payload, functions.len() as u32);
    payload.extend_from_slice(&functions);
    payload.extend_from_slice(&rest);
    let mut replacement = Vec::with_capacity(payload.len() + 6);
    replacement.push(0);
    leb(&mut replacement, payload.len() as u32);
    replacement.extend_from_slice(&payload);
    module.splice(section, replacement);
    Ok(module)
}

/// The module without its `name` section, for comparing two encodings of a
/// module whose names were rewritten afterwards (`locate_frames`).
#[cfg(test)]
pub(crate) fn without_names(mut module: Vec<u8>) -> Result<Vec<u8>> {
    if let Some((section, _)) = name_section(&module)? {
        module.drain(section);
    }
    Ok(module)
}

/// The range of the whole `name` custom section and of its subsections.
fn name_section(module: &[u8]) -> Result<Option<(Range<usize>, Range<usize>)>> {
    ensure!(
        module.len() >= 8 && module.starts_with(b"\0asm"),
        "not a Wasm module"
    );
    let mut offset = 8;
    while offset < module.len() {
        let start = offset;
        let id = module[offset];
        let (size, length) = read_u32(&module[offset + 1..])?;
        let contents = offset + 1 + length;
        let end = contents + size as usize;
        ensure!(end <= module.len(), "truncated section");
        if id == 0 {
            let (name_length, length) = read_u32(&module[contents..end])?;
            let name_start = contents + length;
            let name_end = name_start + name_length as usize;
            ensure!(name_end <= end, "truncated custom section name");
            if &module[name_start..name_end] == b"name" {
                return Ok(Some((start..end, name_end..end)));
            }
        }
        offset = end;
    }
    Ok(None)
}

/// A LEB128 u32 and its encoded length.
fn read_u32(bytes: &[u8]) -> Result<(u32, usize)> {
    let mut reader = BinaryReader::new(bytes, 0);
    let value = reader.read_var_u32().context("malformed LEB128")?;
    Ok((value, reader.original_position() as usize))
}

fn leb(out: &mut Vec<u8>, mut value: u32) {
    loop {
        let byte = (value & 0x7f) as u8;
        value >>= 7;
        if value == 0 {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wasmparser::{KnownCustom, Name, Parser, Payload};

    fn subsections(module: &[u8]) -> Vec<&'static str> {
        let mut kinds = Vec::new();
        for payload in Parser::new(0).parse_all(module) {
            if let Payload::CustomSection(reader) = payload.unwrap()
                && let KnownCustom::Name(names) = reader.as_known()
            {
                for name in names {
                    kinds.push(match name.unwrap() {
                        Name::Module { .. } => "module",
                        Name::Function(_) => "function",
                        Name::Local(_) => "local",
                        Name::Label(_) => "label",
                        Name::Type(_) => "type",
                        Name::Global(_) => "global",
                        Name::Field(_) => "field",
                        _ => "other",
                    });
                }
            }
        }
        kinds
    }

    #[test]
    fn local_and_label_names_are_dropped_and_the_rest_is_kept() {
        let wasm = wat::parse_str(
            r#"(module $m
                (type $pair (struct (field $left i32) (field $right i32)))
                (global $counter (mut i32) (i32.const 0))
                (func $add (export "add") (param $a i32) (param $b i32) (result i32)
                  (local $sum i32)
                  block $done
                    local.get $a
                    local.get $b
                    i32.add
                    local.set $sum
                  end
                  global.get $counter
                  drop
                  local.get $sum))"#,
        )
        .unwrap();
        assert_eq!(
            subsections(&wasm),
            [
                "module", "function", "local", "label", "type", "global", "field"
            ]
        );
        let pruned = prune_names(wasm.clone()).unwrap();
        assert_eq!(
            subsections(&pruned),
            ["module", "function", "type", "global", "field"]
        );
        assert!(pruned.len() < wasm.len());
        let runtime = prune_selected_names(wasm.clone(), true).unwrap();
        assert_eq!(subsections(&runtime), ["module", "function", "type", "field"]);
        assert!(runtime.len() < pruned.len());

        // Wasmtime validates the module and still reads its module name.
        let engine = wasmtime::Engine::default();
        let module = wasmtime::Module::new(&engine, &pruned).unwrap();
        assert_eq!(module.name(), Some("m"));
        let mut store = wasmtime::Store::new(&engine, ());
        let instance = wasmtime::Instance::new(&mut store, &module, &[]).unwrap();
        let add = instance
            .get_typed_func::<(i32, i32), i32>(&mut store, "add")
            .unwrap();
        assert_eq!(add.call(&mut store, (2, 3)).unwrap(), 5);

        // A module without those names, or without a name section, is unchanged.
        assert_eq!(prune_names(pruned.clone()).unwrap(), pruned);
        let bare = wat::parse_str("(module (func (export \"f\")))").unwrap();
        assert_eq!(prune_names(bare.clone()).unwrap(), bare);
    }

    #[test]
    fn backtraces_keep_function_names() {
        let wasm = prune_names(
            wat::parse_str(
                r#"(module
                    (func $inner (local $x i32) unreachable)
                    (func $outer (export "run") block $b call $inner end))"#,
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(subsections(&wasm), ["function"]);
        let engine = wasmtime::Engine::default();
        let module = wasmtime::Module::new(&engine, &wasm).unwrap();
        let mut store = wasmtime::Store::new(&engine, ());
        let instance = wasmtime::Instance::new(&mut store, &module, &[]).unwrap();
        let run = instance
            .get_typed_func::<(), ()>(&mut store, "run")
            .unwrap();
        let error = format!("{:?}", run.call(&mut store, ()).unwrap_err());
        assert!(
            error.contains("inner") && error.contains("outer"),
            "{error}"
        );
    }
}
