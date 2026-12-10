//! Standard WebAssembly branch hints (`metadata.code.branch_hint`) for the
//! branches whose rare side is evident from the code: the side that goes
//! straight to a slow path, an inline-cache miss, an error or a buffer's
//! growth.
//!
//! A hint marks one side of an `if` or `br_if` unlikely. Wasmtime with
//! `Config::wasm_branch_hinting` makes the first block of that side cold
//! (for an `if` without an `else` whose consequent cannot fall through, the
//! code after it: crates/cranelift `code_translator.rs` in the Wasmtime fork);
//! Cranelift lays cold blocks out after the function's hot code and lets
//! calls in them keep the caller's registers (the fork's cranelift/codegen
//! `CallInfo::cold_saves`). Engines that do not read the section, Wasmtime
//! by default among them, ignore it: it is an ordinary custom section, and
//! hints never change what the module does.
//!
//! The rule: a side is cold when, before any other branch or merge, it calls
//! a function whose name says it is a slow path (`cold_callee`). Code that
//! always calls such a function runs at most as often as the function does,
//! whichever branches lead to it. Errors that end in `unreachable` need no
//! hint (Cranelift already treats a block ending in a trap as cold), and a
//! bare `throw` is not taken as cold: generators return by throwing.
//!
//! Off unless `OFFSCRIPT_BRANCH_HINTS=1`. Measured 2026-11-26 with
//! Wasmtime's hinting enabled (`Config::wasm_branch_hinting(true)`, which
//! `host::runtime_config` does not set): no Zoo workload's instruction count
//! moved by more than 0.01%, while `compile` took 2.2% more instructions
//! (before the call pre-scan in `function`) and its output grew 0.3%. The
//! errors they mark already end in traps, which Cranelift treats as cold, and
//! most inline-cache misses are tail calls at the end of their function,
//! already out of the way and no call that returns. Calls in the cold blocks
//! Wasmtime makes itself (allocation slow paths) carry the measured gain
//! (cranelift/codegen/OFFSCRIPT.md in the Wasmtime fork).
use std::cell::Cell;
use wast::core::{BranchHint, Instruction as I};
use wast::token::Index;

thread_local! {
    /// A test's choice, for encodes started on its thread (`with_hints`).
    static FORCED: Cell<Option<bool>> = const { Cell::new(None) };
}

/// Whether an encode starting on this thread emits hints
/// (`OFFSCRIPT_BRANCH_HINTS=1`). Read once per encode and passed to its
/// workers.
pub(crate) fn enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    FORCED.get().unwrap_or_else(|| {
        *ON.get_or_init(|| std::env::var_os("OFFSCRIPT_BRANCH_HINTS").is_some_and(|value| value != "0"))
    })
}

/// Run `task` with hints on for the encodes it starts on this thread.
#[cfg(test)]
pub(crate) fn with_hints<R>(task: impl FnOnce() -> R) -> R {
    let previous = FORCED.replace(Some(true));
    let result = task();
    FORCED.set(previous);
    result
}

/// The custom section's name.
pub(crate) const SECTION: &str = "metadata.code.branch_hint";

/// The longest straight run `cold_from` follows. A slow path calls its
/// function within a few instructions (after building its arguments); the
/// bound keeps the analysis linear in very long bodies.
const SCAN_LIMIT: usize = 192;

/// Whether `name` (a function name without `$`) is a slow path by the
/// runtime's naming: inline-cache misses and slow paths, error construction
/// and throwing, and amortized growth. Predicates about errors (`fs_is_error`)
/// are not.
pub(crate) fn cold_callee(name: &str) -> bool {
    if name.starts_with("is_") || name.contains("_is_") {
        return false;
    }
    name.ends_with("_slow")
        || name.contains("_slow_")
        || name.ends_with("_miss")
        || name.contains("_miss_")
        || name.ends_with("_throw")
        || name.starts_with("throw_")
        || name.ends_with("_error")
        || name.ends_with("_resize")
        || name.ends_with("_rehash")
        || name.ends_with("_grow")
        || name.ends_with("_engine_missing")
}

/// Hints for one function body, as `wast` encodes them (`Expression::
/// branch_hints`): instruction indices in increasing order, value 0 for an
/// unlikely and 1 for a likely branch. `instrs` is the body before name
/// resolution, without its final `end`.
///
/// Bodies with call-site markers get none: `wasm_names::locate_frames`
/// removes the markers after encoding, which moves the code after them.
pub(crate) fn function(instrs: &[I<'_>]) -> Vec<BranchHint> {
    // Most bodies call no slow path at all.
    let calls_cold = instrs.iter().any(|instruction| {
        matches!(instruction, I::call(Index::Id(id)) | I::return_call(Index::Id(id)) if cold_callee(id.name()))
    });
    if !calls_cold || has_site_markers(instrs) {
        return Vec::new();
    }
    let Some(shape) = Shape::new(instrs) else { return Vec::new() };
    let mut hints = Vec::new();
    // Open constructs: (opening index, label).
    let mut stack: Vec<(usize, Option<&str>)> = Vec::new();
    for (index, instruction) in instrs.iter().enumerate() {
        match instruction {
            I::if_(_) => {
                let (otherwise, end) = (shape.otherwise[index], shape.end[index]);
                let then_cold = shape.cold_from(index + 1, otherwise.unwrap_or(end));
                // Without an `else`, a consequent that cannot fall through
                // leaves the code after the `if` to the false edge alone (an
                // inline cache: `if hit { ...; return } <miss>`); Wasmtime
                // makes that code cold for a likely hint.
                let else_cold = match otherwise {
                    Some(at) => shape.cold_from(at + 1, end),
                    None => {
                        end > index + 1
                            && ends_abnormally(&instrs[end - 1])
                            && shape.cold_from(end + 1, stack.last().map_or(instrs.len(), |&(open, _)| shape.end[open]))
                    }
                };
                if then_cold != else_cold {
                    hints.push(BranchHint { instr_index: index, value: u32::from(else_cold) });
                }
            }
            I::br_if(label) => {
                let limit = stack.last().map_or(instrs.len(), |&(open, _)| shape.end[open]);
                let fallthrough_cold = shape.cold_from(index + 1, limit);
                // A branch to a block (not a loop, not the function) goes to
                // the code after the block's `end`.
                let target_cold = shape.target(&stack, label).is_some_and(|depth| {
                    let open = stack[depth].0;
                    !matches!(instrs[open], I::loop_(_)) && {
                        let limit = depth.checked_sub(1).map_or(instrs.len(), |outer| shape.end[stack[outer].0]);
                        shape.cold_from(shape.end[open] + 1, limit)
                    }
                });
                if fallthrough_cold != target_cold {
                    hints.push(BranchHint { instr_index: index, value: u32::from(fallthrough_cold) });
                }
            }
            _ => {}
        }
        match instruction {
            I::block(block) | I::loop_(block) | I::if_(block) => stack.push((index, block.label.map(|id| id.name()))),
            I::try_table(table) => stack.push((index, table.block.label.map(|id| id.name()))),
            I::end(_) => {
                stack.pop();
            }
            _ => {}
        }
    }
    hints
}

/// Whether control never continues after `instruction`.
fn ends_abnormally(instruction: &I<'_>) -> bool {
    matches!(
        instruction,
        I::return_ | I::return_call(_) | I::return_call_ref(_) | I::return_call_indirect(_) | I::unreachable
            | I::throw(_) | I::throw_ref | I::rethrow(_) | I::br(_) | I::br_table(_)
    )
}

/// Whether the body holds `i32.const SITE_MARKER | delta; drop`.
fn has_site_markers(instrs: &[I<'_>]) -> bool {
    instrs.windows(2).any(|pair| {
        matches!(pair, [I::i32_const(value), I::drop] if value & !0x00FF_FFFF == jawsm::SITE_MARKER)
    })
}

/// The nesting of a body: for each construct's opening index, its `end` and
/// (for an `if`) its `else`.
struct Shape<'a, 'b> {
    instrs: &'b [I<'a>],
    end: Vec<usize>,
    otherwise: Vec<Option<usize>>,
}

impl<'a, 'b> Shape<'a, 'b> {
    fn new(instrs: &'b [I<'a>]) -> Option<Self> {
        let mut end = vec![usize::MAX; instrs.len()];
        let mut otherwise = vec![None; instrs.len()];
        let mut open = Vec::new();
        for (index, instruction) in instrs.iter().enumerate() {
            match instruction {
                I::block(_) | I::loop_(_) | I::if_(_) | I::try_table(_) => open.push(index),
                I::else_(_) => otherwise[*open.last()?] = Some(index),
                I::end(_) => end[open.pop()?] = index,
                // Legacy exception handling never reaches the conversion's
                // output (`encode::check_raw`); give up rather than guess.
                I::try_(_) | I::catch(_) | I::catch_all | I::delegate(_) => return None,
                _ => {}
            }
        }
        open.is_empty().then_some(Shape { instrs, end, otherwise })
    }

    /// The index in `stack` of the construct `label` names, or `None` for the
    /// function itself or a label not found.
    fn target(&self, stack: &[(usize, Option<&str>)], label: &Index<'_>) -> Option<usize> {
        match label {
            Index::Num(depth, _) => stack.len().checked_sub(1)?.checked_sub(*depth as usize),
            Index::Id(id) => stack.iter().rposition(|(_, name)| *name == Some(id.name())),
        }
    }

    /// Whether the code from `start` (up to `limit`, the end of its list)
    /// calls a slow path before it can branch elsewhere or merge. Nested
    /// blocks and `if`s that cannot leave themselves except at their end are
    /// stepped over.
    fn cold_from(&self, start: usize, limit: usize) -> bool {
        let mut index = start;
        while index < limit && index - start < SCAN_LIMIT {
            match &self.instrs[index] {
                I::call(Index::Id(id)) | I::return_call(Index::Id(id)) if cold_callee(id.name()) => return true,
                I::block(_) | I::if_(_) | I::try_table(_) => {
                    let end = self.end[index];
                    if !self.contained(index, end) {
                        return false;
                    }
                    index = end + 1;
                    continue;
                }
                I::loop_(_) | I::else_(_) | I::end(_) | I::unreachable | I::return_ | I::throw(_) | I::throw_ref
                | I::rethrow(_) | I::return_call(_) | I::return_call_ref(_) | I::return_call_indirect(_)
                | I::br_table(_) => return false,
                instruction if may_branch(instruction) => return false,
                _ => {}
            }
            index += 1;
        }
        false
    }

    /// Whether every way out of the construct opened at `open` (ending at
    /// `end`) is its end: no return and no branch to a label outside it.
    fn contained(&self, open: usize, end: usize) -> bool {
        if end - open > SCAN_LIMIT {
            return false;
        }
        let mut labels: Vec<Option<&str>> = Vec::new();
        for instruction in &self.instrs[open..end] {
            match instruction {
                I::block(block) | I::loop_(block) | I::if_(block) => labels.push(block.label.map(|id| id.name())),
                I::try_table(table) => {
                    // Its catches branch to labels like a `br`.
                    for catch in table.catches.iter() {
                        if !inside(&labels, &catch.label) {
                            return false;
                        }
                    }
                    labels.push(table.block.label.map(|id| id.name()));
                }
                I::end(_) => {
                    labels.pop();
                }
                I::return_ | I::return_call(_) | I::return_call_ref(_) | I::return_call_indirect(_) => return false,
                I::br_table(table) => {
                    if !table.labels.iter().chain([&table.default]).all(|label| inside(&labels, label)) {
                        return false;
                    }
                }
                instruction => match branch_label(instruction) {
                    Some(label) if !inside(&labels, label) => return false,
                    None if may_branch(instruction) => return false,
                    _ => {}
                },
            }
        }
        true
    }
}

/// The label of a branch other than `br_table`.
fn branch_label<'x, 'a>(instruction: &'x I<'a>) -> Option<&'x Index<'a>> {
    match instruction {
        I::br(label) | I::br_if(label) | I::br_on_null(label) | I::br_on_non_null(label) => Some(label),
        I::br_on_cast(cast) => Some(&cast.label),
        I::br_on_cast_fail(cast) => Some(&cast.label),
        _ => None,
    }
}

/// Whether control may leave `instruction` other than to the next one:
/// a branch, or a continuation instruction with handlers or a switch.
fn may_branch(instruction: &I<'_>) -> bool {
    branch_label(instruction).is_some()
        || matches!(
            instruction,
            I::br_table(_) | I::br_on_cast_desc_eq(_) | I::br_on_cast_desc_eq_fail(_) | I::resume(_)
                | I::resume_throw(_) | I::resume_throw_ref(_) | I::switch(_) | I::suspend(_)
        )
}

/// Whether `label` names one of `labels` (the constructs open inside the
/// region, innermost last).
fn inside(labels: &[Option<&str>], label: &Index<'_>) -> bool {
    match label {
        Index::Num(depth, _) => (*depth as usize) < labels.len(),
        Index::Id(id) => labels.contains(&Some(id.name())),
    }
}

/// The byte offset, from the start of the encoded `body` (its local
/// declarations included, as the section counts), of each hinted
/// instruction, with its value; `None` if the body does not have the hinted
/// instructions where the hints say. Each instruction of a `wast` body
/// encodes as one operator.
pub(crate) fn offsets(body: &[u8], hints: &[BranchHint]) -> Option<Vec<wasm_encoder::BranchHint>> {
    let body = wasmparser::FunctionBody::new(wasmparser::BinaryReader::new(body, 0));
    let mut reader = body.get_operators_reader().ok()?;
    let mut out = Vec::with_capacity(hints.len());
    let mut index = 0;
    for hint in hints {
        let (operator, offset) = loop {
            let (operator, offset) = reader.read_with_offset().ok()?;
            index += 1;
            if index - 1 == hint.instr_index {
                break (operator, offset);
            }
        };
        if !matches!(operator, wasmparser::Operator::If { .. } | wasmparser::Operator::BrIf { .. }) {
            return None;
        }
        out.push(wasm_encoder::BranchHint {
            branch_func_offset: u32::try_from(offset).ok()?,
            branch_hint_value: hint.value,
        });
    }
    Some(out)
}

/// `module` without its branch-hint section: the text path emits none, and
/// `encode::compare` compares the rest.
pub(crate) fn strip(module: &[u8]) -> anyhow::Result<std::borrow::Cow<'_, [u8]>> {
    use anyhow::{Context, ensure};
    fn leb(bytes: &[u8], at: &mut usize) -> anyhow::Result<usize> {
        let (mut value, mut shift) = (0usize, 0);
        loop {
            let byte = *bytes.get(*at).context("truncated module")?;
            *at += 1;
            value |= usize::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Ok(value);
            }
            shift += 7;
            ensure!(shift < 35, "malformed LEB128");
        }
    }
    ensure!(module.len() >= 8, "truncated module");
    let mut at = 8;
    while at < module.len() {
        let start = at;
        let id = module[at];
        at += 1;
        let size = leb(module, &mut at)?;
        let contents = at;
        let end = contents.checked_add(size).filter(|&end| end <= module.len()).context("truncated section")?;
        if id == 0 {
            let mut name_at = contents;
            let length = leb(module, &mut name_at)?;
            if module.get(name_at..name_at + length) == Some(SECTION.as_bytes()) {
                let mut out = Vec::with_capacity(module.len() - (end - start));
                out.extend_from_slice(&module[..start]);
                out.extend_from_slice(&module[end..]);
                return Ok(std::borrow::Cow::Owned(out));
            }
        }
        at = end;
    }
    Ok(std::borrow::Cow::Borrowed(module))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hints(text: &str) -> Vec<(usize, u32)> {
        let buffer = wast::parser::ParseBuffer::new(text).unwrap();
        let expression = wast::parser::parse::<wast::core::Expression>(&buffer).unwrap();
        function(&expression.instrs).into_iter().map(|hint| (hint.instr_index, hint.value)).collect()
    }

    #[test]
    fn slow_path_names() {
        for name in ["fs_read_named_property_slow", "fs_read_named_property_miss", "fs_pair_add_ln_split_slow",
            "create_error", "fs_private_type_error", "fs_shared_throw", "fs_array_resize", "fs_collection_rehash",
            "fs_regex_engine_missing", "fs_pair_sub_sr_value_slow", "fs_miss_handler"] {
            assert!(cold_callee(name), "{name}");
        }
        for name in ["fs_is_error", "is_error", "fs_property_split_at", "create_object", "fs_slowly",
            "fs_error_to_string", "fs_missing_value"] {
            assert!(!cold_callee(name), "{name}");
        }
    }

    #[test]
    fn if_arms() {
        // The then-arm calls a slow path: unlikely.
        assert_eq!(hints("local.get 0 if local.get 0 call $fs_get_slow drop end"), [(1, 0)]);
        // The else-arm does: likely.
        assert_eq!(hints("local.get 0 if nop else i32.const 1 call $create_error drop end"), [(1, 1)]);
        // Both or neither: no hint.
        assert_eq!(hints("local.get 0 if call $a_slow else call $b_miss end"), []);
        assert_eq!(hints("local.get 0 if call $fast end"), []);
        // A branch before the call may skip it.
        assert_eq!(hints("block $out local.get 0 if br $out call $x_slow end end"), []);
        // A nested `if` that only falls through is stepped over.
        assert_eq!(hints("local.get 0 if local.get 1 if nop end call $x_slow end"), [(1, 0)]);
        // An inline cache: the hit returns, the miss follows the `if`.
        assert_eq!(hints("local.get 0 if local.get 1 return end local.get 0 return_call $fs_read_compact_miss"), [(1, 1)]);
        // A consequent that falls through shares the code after the `if`.
        assert_eq!(hints("local.get 0 if nop end call $fs_read_compact_miss"), []);
        // A trap or a throw alone is no hint.
        assert_eq!(hints("local.get 0 if unreachable end local.get 0 if ref.null any throw $e end"), []);
    }

    #[test]
    fn guard_branches() {
        // An inline-cache shape: guards leave to the miss path after the block.
        let text = "block $miss local.get 0 i32.eqz br_if $miss local.get 1 br_if 0 local.get 2 return end
            local.get 0 call $fs_read_named_property_miss";
        assert_eq!(hints(text), [(3, 0), (5, 0)]);
        // The fallthrough is the slow path: the branch is likely.
        assert_eq!(hints("block $done local.get 0 br_if $done call $fs_array_resize end"), [(2, 1)]);
        // Loops and the function's own label are never cold targets.
        assert_eq!(hints("loop $again local.get 0 br_if $again end call $x_slow"), []);
        assert_eq!(hints("local.get 0 br_if 0 call $fast"), []);
    }

    #[test]
    fn site_markers_disable_hints() {
        let marker = jawsm::SITE_MARKER | 5;
        let text = format!("local.get 0 if call $x_slow end i32.const {marker} drop");
        assert_eq!(hints(&text), []);
    }

    #[test]
    fn offsets_and_strip_round_trip() {
        let wat = "(module (func $x_slow) (func (param i32)
            block $miss local.get 0 br_if $miss return end call $x_slow))";
        let mut module = wat::parse_str(wat).unwrap();
        let plain = module.clone();
        // Encode the second body and locate its `br_if` by hand.
        let mut body = None;
        for payload in wasmparser::Parser::new(0).parse_all(&module) {
            if let wasmparser::Payload::CodeSectionEntry(entry) = payload.unwrap() {
                body = Some(entry.as_bytes().to_vec());
            }
        }
        let body = body.unwrap();
        let located = offsets(&body, &[BranchHint { instr_index: 2, value: 0 }]).unwrap();
        assert_eq!(body[located[0].branch_func_offset as usize], 0x0d, "br_if opcode");
        assert!(offsets(&body, &[BranchHint { instr_index: 1, value: 0 }]).is_none(), "local.get is no branch");
        let mut section = wasm_encoder::BranchHints::new();
        section.function_hints(1, located);
        let mut bytes = Vec::new();
        wasm_encoder::Section::append_to(&section, &mut bytes);
        module.splice(8..8, bytes);
        assert_ne!(module, plain);
        assert_eq!(&*strip(&module).unwrap(), &plain[..]);
        assert_eq!(&*strip(&plain).unwrap(), &plain[..]);
    }

    /// Every hint of `wasm` lands on an `if` or `br_if` of its function;
    /// returns how many there are.
    fn check_hint_offsets(wasm: &[u8]) -> usize {
        let mut bodies = Vec::new();
        let mut imported = 0u32;
        let mut sections = Vec::new();
        for payload in wasmparser::Parser::new(0).parse_all(wasm) {
            match payload.unwrap() {
                wasmparser::Payload::ImportSection(reader) => {
                    for import in reader.into_imports() {
                        if matches!(import.unwrap().ty, wasmparser::TypeRef::Func(_) | wasmparser::TypeRef::FuncExact(_)) {
                            imported += 1;
                        }
                    }
                }
                wasmparser::Payload::CodeSectionEntry(body) => {
                    let range = body.range();
                    bodies.push(range.start as usize..range.end as usize);
                }
                wasmparser::Payload::CustomSection(reader) if reader.name() == SECTION => sections.push(reader),
                _ => {}
            }
        }
        assert!(sections.len() <= 1, "one branch-hint section at most");
        let mut count = 0;
        for section in sections {
            let wasmparser::KnownCustom::BranchHints(reader) = section.as_known() else { panic!("unparsed hints") };
            let mut previous = None;
            for function in reader {
                let function = function.unwrap();
                assert!(previous < Some(function.func), "functions in increasing order");
                previous = Some(function.func);
                let body = bodies[(function.func - imported) as usize].clone();
                let mut last = None;
                for hint in function.hints {
                    let hint = hint.unwrap();
                    assert!(last < Some(hint.func_offset), "offsets in increasing order");
                    last = Some(hint.func_offset);
                    let at = body.start + hint.func_offset as usize;
                    assert!(at < body.end);
                    assert!(matches!(wasm[at], 0x04 | 0x0d), "hint at {at:#x} is on opcode {:#04x}", wasm[at]);
                    count += 1;
                }
            }
        }
        count
    }

    fn engine(hinting: bool) -> wasmtime::Engine {
        let mut config = crate::runtime_config();
        config.wasm_branch_hinting(hinting).gc_heap_initial_size(1 << 20);
        wasmtime::Engine::new(&config).unwrap()
    }

    /// The hints of a whole compiled program (the runtime with a script),
    /// classified over its real functions and encoded by `wast` as the
    /// module path does, land on branches and validate everywhere: in
    /// `wasmparser` with every feature, and in Wasmtime with branch hinting
    /// off (an unknown custom section) or on. (`encode`'s streaming test
    /// checks that streamed bodies get the same bytes.)
    #[test]
    fn compiled_programs_carry_valid_hints() {
        std::thread::Builder::new()
            .stack_size(16 * 1024 * 1024)
            .spawn(|| {
                let artifact = crate::compile_javascript("const o = { a: 1 }; print(o.a + [1, 2].length);").unwrap();
                let buffer = wast::parser::ParseBuffer::new(&artifact.wat).unwrap();
                let mut wat = wast::parser::parse::<wast::Wat>(&buffer).unwrap();
                let wast::Wat::Module(module) = &mut wat else { panic!("not a module") };
                let wast::core::ModuleKind::Text(fields) = &mut module.kind else { panic!("not text") };
                for field in fields.iter_mut() {
                    if let wast::core::ModuleField::Func(func) = field
                        && let wast::core::FuncKind::Inline { expression, .. } = &mut func.kind
                    {
                        expression.branch_hints = function(&expression.instrs).into_boxed_slice();
                    }
                }
                let wasm = wat.encode().unwrap();
                let hints = check_hint_offsets(&wasm);
                assert!(hints > 100, "the runtime's slow paths are hinted: {hints}");
                wasmparser_runtime::Validator::new_with_features(wasmparser_runtime::WasmFeatures::all())
                    .validate_all(&wasm)
                    .unwrap();
                for hinting in [false, true] {
                    wasmtime::Module::validate(&engine(hinting), &wasm).unwrap();
                }
                let stripped = strip(&wasm).unwrap();
                assert!(stripped.len() < wasm.len());
                assert_eq!(check_hint_offsets(&stripped), 0);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    /// A loop that keeps integers, floats and a GC list live across an
    /// allocation (whose slow path is a cold block) and across a hinted cold
    /// call that allocates enough to collect, throws through the loop's
    /// frame, or traps under it. Calls in cold blocks keep the caller's
    /// registers by saving the live ones around the call
    /// (the Wasmtime fork's cranelift/codegen `CallInfo::cold_saves`); the collector moves
    /// the list's nodes while the loop's values sit in caller-saved
    /// registers, and unwinding discards the frame without restoring them.
    const COLD_CALLS: &str = r#"(module
        (type $node (struct (field $v i64) (field $f f64) (field $next (ref null $node))))
        (tag $e (param i64))
        (func $slow (param $x i64) (result i64)
            (local $i i32) (local $junk (ref null $node))
            (loop $l
                (local.set $junk (struct.new $node (i64.extend_i32_u (local.get $i)) (f64.const 1) (local.get $junk)))
                (local.set $i (i32.add (local.get $i) (i32.const 1)))
                (br_if $l (i32.lt_u (local.get $i) (i32.const 2000))))
            (i64.add (local.get $x) (i64.const 1)))
        (func $thrower (param $x i64) (result i64) (throw $e (local.get $x)))
        (func $trapper (param $x i64) (result i64) unreachable)
        (func $run (export "run") (param $n i32) (param $mode i32) (result i64)
            (local $i i32) (local $list (ref null $node)) (local $a i64) (local $b i64)
            (local $c f64) (local $d f64) (local $acc i64)
            (local.set $a (i64.const 3)) (local.set $b (i64.const 5))
            (local.set $c (f64.const 0.5)) (local.set $d (f64.const 0.25))
            (loop $l
                (local.set $list (struct.new $node (i64.extend_i32_u (local.get $i))
                    (f64.convert_i32_u (local.get $i)) (local.get $list)))
                (local.set $a (i64.add (local.get $a) (local.get $b)))
                (local.set $b (i64.xor (local.get $b) (i64.extend_i32_u (local.get $i))))
                (local.set $c (f64.add (local.get $c) (local.get $d)))
                (local.set $d (f64.mul (local.get $d) (f64.const 1.0000001)))
                (i32.eq (i32.rem_u (local.get $i) (i32.const 97)) (i32.const 96))
                (@metadata.code.branch_hint "\00")
                (if (then
                    (local.set $acc (i64.add (local.get $acc)
                        (if (result i64) (i32.eqz (local.get $mode))
                            (then (call $slow (local.get $a)))
                            (else (if (result i64) (i32.eq (local.get $mode) (i32.const 1))
                                (then (call $thrower (local.get $a)))
                                (else (call $trapper (local.get $a))))))))))
                (local.set $i (i32.add (local.get $i) (i32.const 1)))
                (br_if $l (i32.lt_u (local.get $i) (local.get $n))))
            (loop $w
                (local.set $acc (i64.add (local.get $acc) (struct.get $node $v (ref.as_non_null (local.get $list)))))
                (local.set $acc (i64.add (local.get $acc)
                    (i64.trunc_f64_s (struct.get $node $f (ref.as_non_null (local.get $list))))))
                (local.set $list (struct.get $node $next (ref.as_non_null (local.get $list))))
                (br_if $w (i32.eqz (ref.is_null (local.get $list)))))
            (i64.add (i64.add (local.get $acc) (local.get $a))
                (i64.add (local.get $b) (i64.trunc_f64_s (f64.mul (f64.add (local.get $c) (local.get $d)) (f64.const 1000))))))
        (func (export "catching") (param $n i32) (result i64)
            (block $h (result i64)
                (try_table (result i64) (catch $e $h)
                    (call $run (local.get $n) (i32.const 1))))))"#;

    /// What `run` computes for mode 0, and what `catching` returns.
    fn cold_calls_expected(n: u32) -> (i64, i64) {
        let (mut a, mut b, mut c, mut d, mut acc) = (3i64, 5i64, 0.5f64, 0.25f64, 0i64);
        let mut thrown = None;
        for i in 0..n {
            a = a.wrapping_add(b);
            b ^= i64::from(i);
            c += d;
            d *= 1.0000001;
            if i % 97 == 96 {
                thrown.get_or_insert(a);
                acc = acc.wrapping_add(a + 1);
            }
        }
        for i in 0..n {
            acc = acc.wrapping_add(i64::from(i)).wrapping_add(i64::from(i));
        }
        (acc.wrapping_add(a).wrapping_add(b.wrapping_add(((c + d) * 1000.0) as i64)), thrown.unwrap())
    }

    #[test]
    fn cold_calls_keep_registers_across_collection_exceptions_and_traps() {
        let wasm = wat::parse_str(COLD_CALLS).unwrap();
        assert_eq!(check_hint_offsets(&wasm), 1);
        let n = 20_000;
        let (expected, thrown) = cold_calls_expected(n);
        let mut texts = Vec::new();
        for hinting in [false, true] {
            let engine = engine(hinting);
            let module = wasmtime::Module::new(&engine, &wasm).unwrap();
            texts.push(module.text().to_vec());
            let mut store = wasmtime::Store::new(&engine, ());
            let instance = wasmtime::Instance::new(&mut store, &module, &[]).unwrap();
            let run = instance.get_typed_func::<(u32, u32), i64>(&mut store, "run").unwrap();
            // Repeated, so later runs start with a heap full of garbage.
            for _ in 0..3 {
                assert_eq!(run.call(&mut store, (n, 0)).unwrap(), expected, "hinting {hinting}");
            }
            let catching = instance.get_typed_func::<u32, i64>(&mut store, "catching").unwrap();
            assert_eq!(catching.call(&mut store, n).unwrap(), thrown, "hinting {hinting}");
            // The store still runs normally after the exception.
            assert_eq!(run.call(&mut store, (n, 0)).unwrap(), expected, "hinting {hinting}");
            let error = run.call(&mut store, (n, 2)).unwrap_err();
            assert_eq!(error.downcast_ref::<wasmtime::Trap>(), Some(&wasmtime::Trap::UnreachableCodeReached));
            let trace = error.downcast_ref::<wasmtime::WasmBacktrace>().expect("a backtrace");
            let names: Vec<_> = trace.frames().iter().filter_map(|frame| frame.func_name()).collect();
            assert_eq!(&names[..2], ["trapper", "run"], "hinting {hinting}");
            assert_eq!(run.call(&mut store, (n, 0)).unwrap(), expected, "hinting {hinting}");
        }
        assert_ne!(texts[0], texts[1], "the hint changes the code");
    }
}
