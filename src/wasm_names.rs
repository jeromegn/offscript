//! The `name` section of the Wasm Ferroscript emits.
//!
//! The text format names every block, `if` and local, and the encoder turns
//! those identifiers into the name section. Wasmtime reads only the module and
//! function names (for backtraces); it reads local names only for native debug
//! info, which Ferroscript does not enable, and ignores labels. Labels and
//! locals are mostly machine-generated (`$fs_control_N` from the exception
//! adapter, `$temp-N`, the JS function ABI's `$scope`/`$this`/`$meta`) and were
//! about 40% of the minimal program. By default only those two subsections are
//! dropped; module, function, type, field, global and tag names stay.
//! `FERROSCRIPT_WASM_NAMES=all` keeps every name, for reading the output with a
//! disassembler.
use anyhow::{Context, Result, ensure};
use std::ops::Range;
use wasmparser::BinaryReader;

const LOCAL_NAMES: u8 = 2;
const LABEL_NAMES: u8 = 3;

/// Whether to emit every name (`FERROSCRIPT_WASM_NAMES=all`).
pub(crate) fn keep_all() -> bool {
    std::env::var_os("FERROSCRIPT_WASM_NAMES").is_some_and(|value| value == "all")
}

/// Drop local and label names from an encoded module, unless all names are
/// requested. Other sections are untouched.
pub(crate) fn prune(module: Vec<u8>) -> Result<Vec<u8>> {
    if keep_all() {
        return Ok(module);
    }
    prune_names(module)
}

fn prune_names(mut module: Vec<u8>) -> Result<Vec<u8>> {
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
        if id == LOCAL_NAMES || id == LABEL_NAMES {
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
