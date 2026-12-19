//! Convert Tier-2 profile markers into standard Wasm branch hints. Do this
//! after specialization and frame location, both of which can move branches.

use wasm_encoder::{BranchHint, BranchHints, Section};
use wasmparser::{Operator, Parser, Payload, TypeRef};

// Outside the call-site marker space stripped by wasm_names::locate_frames.
pub(super) const LIKELY: i32 = 0x6bc5_fd11;
pub(super) const UNLIKELY: i32 = 0x6bc5_fd10;

// A guard miss is inferred from a specialized property or call cache, not
// counted directly. Track it separately from measured source directions.
pub(super) const GUARD_MISS: i32 = 0x6bc5_fd12;

/// Match markers only at instruction boundaries before an if or guard br_if. The
/// condition stays on the stack below the marker. Even a coincidental match
/// can only affect layout, never the branch's result.
pub(super) fn apply(wasm: &mut Vec<u8>) -> anyhow::Result<(usize, usize)> {
    let mut section = BranchHints::new();
    let mut hints = Vec::new();
    let mut markers = Vec::new();
    let mut func = 0;
    let mut guards = 0;
    for payload in Parser::new(0).parse_all(wasm) {
        match payload? {
            Payload::ImportSection(imports) => {
                for import in imports.into_imports() {
                    if matches!(import?.ty, TypeRef::Func(_) | TypeRef::FuncExact(_)) {
                        func += 1;
                    }
                }
            }
            Payload::CodeSectionEntry(body) => {
                // Wasmtime counts from the start of the local declarations,
                // not the first instruction or the function's size prefix.
                let base = body.range().start;
                let mut reader = body.get_operators_reader()?;
                let mut marker = None;
                let mut dropped = None;
                while !reader.eof() {
                    let (op, pos) = reader.read_with_offset()?;
                    if let Some((start, kind)) = dropped.take()
                        && matches!(
                            (&op, kind),
                            (Operator::If { .. }, LIKELY | UNLIKELY)
                                | (Operator::BrIf { .. }, GUARD_MISS)
                        )
                    {
                        guards += usize::from(kind == GUARD_MISS);
                        markers.push(start..pos as usize);
                        hints.push(BranchHint {
                            branch_func_offset: u32::try_from(pos - base)?,
                            branch_hint_value: u32::from(kind == LIKELY),
                        });
                    }
                    dropped = if matches!(op, Operator::Drop) {
                        marker
                    } else {
                        None
                    };
                    marker = match op {
                        Operator::I32Const {
                            value: value @ (LIKELY | UNLIKELY | GUARD_MISS),
                        } => Some((pos as usize, value)),
                        _ => None,
                    };
                }
                if !hints.is_empty() {
                    section.function_hints(func, hints.drain(..));
                }
                func += 1;
            }
            _ => {}
        }
    }
    let count = markers.len();
    if count > 0 {
        // Nops keep function-relative call-site offsets in the name section
        // valid. Cranelift emits no machine instructions for them.
        for range in markers {
            wasm[range].fill(0x01);
        }
        // Wasmtime consumes one hint section. Profile data takes precedence
        // over the optional static slow-path heuristics.
        if let std::borrow::Cow::Owned(stripped) = crate::branch_hints::strip(wasm)? {
            *wasm = stripped;
        }
        let mut bytes = Vec::new();
        section.append_to(&mut bytes);
        wasm.splice(8..8, bytes);
    }
    Ok((count - guards, guards))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_hints_use_final_offsets_and_change_native_layout() -> anyhow::Result<()> {
        fn module(outer: i32, inner: i32) -> anyhow::Result<Vec<u8>> {
            let wasm = wat::parse_str(format!(
                r#"(module
                    (import "m" "g" (global i32))
                    (import "m" "a" (func $a))
                    (import "m" "b" (func $b))
                    (func (export "run") (param i32 i32) (local i32 i64)
                        local.get 0 i32.const {outer} drop if
                            call $a i32.const {site} drop
                            local.get 1 i32.const {inner} drop if
                                call $b
                            else
                                call $a
                            end
                        else
                            call $b
                        end)
                    (func nop)
                    (func (param i32)
                        local.get 0 i32.const {outer} drop if call $a end))"#,
                site = jawsm::SITE_MARKER | 7
            ))?;
            crate::wasm_names::locate_frames(wasm, &Default::default())
        }

        let mut wasm = module(LIKELY, UNLIKELY)?;
        // Simulate an earlier static hint section. A duplicate would hide
        // the profile from Wasmtime, which keeps the last section it sees.
        let mut previous = Vec::new();
        BranchHints::new().append_to(&mut previous);
        wasm.splice(8..8, previous);
        let mut before = Vec::new();
        for payload in Parser::new(0).parse_all(&wasm) {
            if let Payload::CodeSectionEntry(body) = payload? {
                before.push(body.as_bytes().to_vec());
            }
        }
        assert_eq!(apply(&mut wasm)?, (3, 0));
        let mut actual = Vec::new();
        let mut expected = Vec::new();
        let mut index = 0;
        for payload in Parser::new(0).parse_all(&wasm) {
            match payload? {
                Payload::CustomSection(section) => {
                    if let wasmparser::KnownCustom::BranchHints(functions) = section.as_known() {
                        for function in functions {
                            let function = function?;
                            for hint in function.hints {
                                let hint = hint?;
                                actual.push((function.func, hint.func_offset, hint.taken));
                            }
                        }
                    }
                }
                Payload::CodeSectionEntry(body) => {
                    let mut reader = body.get_operators_reader()?;
                    while !reader.eof() {
                        let (op, pos) = reader.read_with_offset()?;
                        let offset = (pos - body.range().start) as usize;
                        match op {
                            Operator::If { .. } => {
                                assert_eq!(before[index][offset], 0x04);
                                expected.push((
                                    index as u32 + 2,
                                    offset as u32,
                                    [true, false, true][expected.len()],
                                ));
                            }
                            Operator::Call { .. } => assert_eq!(before[index][offset], 0x10),
                            Operator::I32Const { .. } => panic!("unremoved marker"),
                            _ => {}
                        }
                    }
                    index += 1;
                }
                _ => {}
            }
        }
        assert_eq!(actual, expected);
        assert_eq!(apply(&mut wasm)?, (0, 0));

        // The same instruction stream with opposite hints must reach the
        // compiler with different cold blocks. Imported calls keep both arms.
        let mut reversed = module(UNLIKELY, LIKELY)?;
        assert_eq!(apply(&mut reversed)?, (3, 0));
        assert_eq!(
            crate::branch_hints::strip(&wasm)?,
            crate::branch_hints::strip(&reversed)?
        );
        let engine = wasmtime::Engine::new(&crate::runtime_config()).unwrap();
        let compile = |input: &[u8]| -> anyhow::Result<wasmtime::Module> {
            let bytes = super::super::precompile(&engine, input)?;
            // SAFETY: these bytes came from the local Tier-2 compiler above.
            Ok(unsafe { wasmtime::Module::deserialize(&engine, &bytes) }.unwrap())
        };
        let normal = compile(&wasm)?;
        let opposite = compile(&reversed)?;
        assert!(normal.text() != opposite.text());
        Ok(())
    }

    #[test]
    fn only_guard_markers_can_cool_a_branch_target() -> anyhow::Result<()> {
        let mut wasm = wat::parse_str(format!(
            "(module (func (param i32)
                block
                    local.get 0 i32.const {GUARD_MISS} drop br_if 0
                    local.get 0 i32.const {UNLIKELY} drop br_if 0
                    local.get 0 i32.const {GUARD_MISS} drop if nop end
                end))"
        ))?;
        assert_eq!(apply(&mut wasm)?, (0, 1));
        let mut found = 0;
        for payload in Parser::new(0).parse_all(&wasm) {
            if let Payload::CustomSection(section) = payload?
                && let wasmparser::KnownCustom::BranchHints(functions) = section.as_known()
            {
                for function in functions {
                    for hint in function?.hints {
                        assert!(!hint?.taken);
                        found += 1;
                    }
                }
            }
        }
        assert_eq!(found, 1);
        Ok(())
    }

    #[test]
    fn other_uses_of_marker_values_are_untouched() -> anyhow::Result<()> {
        let mut wasm = wat::parse_str(format!(
            "(module (func
                i32.const {LIKELY} if nop end
                i32.const 0 i32.const {UNLIKELY} drop nop if nop end
                i32.const {LIKELY} drop))"
        ))?;
        let before = wasm.clone();
        assert_eq!(apply(&mut wasm)?, (0, 0));
        assert_eq!(wasm, before);
        Ok(())
    }
}
