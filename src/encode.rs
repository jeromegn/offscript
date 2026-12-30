//! Binary Wasm from the Tarnik AST without printing and parsing its code.
//!
//! The text path prints the module as WAT, rewrites its legacy `try` blocks
//! (`exceptions::modernize`) and parses the text with `wat`; that took about
//! half of every compile. Here only the module's declarations (imports,
//! memories, tags, types, tables and their element segments, globals,
//! exports) are printed and parsed, exactly as the text path prints them.
//! Function bodies and data segments become `wast` syntax trees directly,
//! with legacy `try` blocks built as the adapter rewrites them, and `wast`
//! resolves and encodes the module. Large units instead resolve the interface
//! once and stream function conversion/encoding on bounded workers. The
//! binary is the one the text path produces (`OFFSCRIPT_CHECK_ENCODE=1` compares them on every
//! compile). Anything the conversion does not expect, such as a numeric
//! branch label or a legacy exception instruction in raw text, is an error,
//! and callers then take the text path.
use anyhow::{Context, Result, bail, ensure};
use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashSet;
use tarnik_ast::{Name, InstructionsList, Nullable, WasmType as T, WatFunction, WatInstruction as W};
use wast::core::{self as ast, Instruction as I};
use wast::token::{F32, F64, Id, Index, Span};

/// A data segment.
pub(crate) enum Segment<'a> {
    /// Copied to memory 0 at `offset` when the module is instantiated.
    Active { offset: usize, bytes: Cow<'a, [u8]> },
    /// Named `$name` (`name` without the `$`), copied by `memory.init`.
    Passive { name: &'a str, bytes: &'a [u8] },
}

/// Whether to encode modules without printing their code (on unless
/// `OFFSCRIPT_ENCODE=text`, or when every name is kept: label names
/// differ, since the text path names every block).
pub(crate) fn enabled() -> bool {
    use std::sync::atomic::{AtomicU8, Ordering};
    static STATE: AtomicU8 = AtomicU8::new(0);
    match STATE.load(Ordering::Relaxed) {
        1 => false,
        2 => true,
        _ => {
            let on = std::env::var_os("OFFSCRIPT_ENCODE").is_none_or(|value| value != "text")
                && !crate::wasm_names::keep_all();
            STATE.store(if on { 2 } else { 1 }, Ordering::Relaxed);
            on
        }
    }
}

/// Whether to also take the text path and require the same bytes
/// (`OFFSCRIPT_CHECK_ENCODE=1`).
pub(crate) fn check() -> bool {
    std::env::var_os("OFFSCRIPT_CHECK_ENCODE").is_some_and(|value| value != "0")
}

/// Report why a module took the text path (`OFFSCRIPT_ENCODE_DEBUG=1`).
pub(crate) fn report(error: &anyhow::Error) {
    if std::env::var_os("OFFSCRIPT_ENCODE_DEBUG").is_some() {
        eprintln!("offscript: encoding through text: {error:#}");
    }
}

/// Require the text path's bytes (`check`); with `OFFSCRIPT_ENCODE_DEBUG`
/// set, a mismatch writes both modules to the temporary directory.
/// Label names differ (the text path names every block), and local and
/// label names are dropped from both (`wasm_names::prune`).
pub(crate) fn compare(encoded: &[u8], text: &[u8]) -> Result<()> {
    // The text path emits no branch hints (`branch_hints`).
    let encoded = crate::wasm_names::prune(crate::branch_hints::strip(encoded)?.into_owned())?;
    let text = crate::wasm_names::prune(crate::branch_hints::strip(text)?.into_owned())?;
    if encoded != text {
        if std::env::var_os("OFFSCRIPT_ENCODE_DEBUG").is_some() {
            let directory = std::env::temp_dir();
            let _ = std::fs::write(directory.join("offscript-encoded.wasm"), &encoded);
            let _ = std::fs::write(directory.join("offscript-text.wasm"), &text);
        }
        bail!("the encoded module differs from its text ({} and {} bytes)", encoded.len(), text.len());
    }
    Ok(())
}

fn span() -> Span {
    Span::from_offset(0)
}

/// The module's names, each stored once for the syntax tree to borrow.
#[derive(Default)]
struct Names {
    stored: RefCell<HashSet<Name, foldhash::fast::RandomState>>,
}

impl Names {
    /// A name is retained once so the syntax tree can borrow its stable bytes.
    fn identifier(&self, name: &Name, strip: bool) -> Result<Id<'_>> {
        let text = if strip { name.strip_prefix('$').context("definition without $")? } else { name.as_str() };
        ensure!(!text.is_empty(), "empty WAT identifier");
        let mut stored = self.stored.borrow_mut();
        if !stored.contains(name) {
            ensure!(text.bytes().all(|byte| byte.is_ascii_alphanumeric()
                || b"!#$%&'*+-./:<=>?@\\^_`|~".contains(&byte)),
                "identifier ${text} is not a WAT identifier");
            stored.insert(name.clone());
        }
        let text: *const str = text;
        // SAFETY: the set retains the canonical allocation until self dies;
        // neither rehashing nor other interner users move or mutate its bytes.
        Ok(Id::new(unsafe { &*text }, span()))
    }
    fn id(&self, name: &str) -> Result<Id<'_>> {
        self.identifier(&Name::from(name), false)
    }
    fn index_name(&self, name: &Name) -> Result<Index<'_>> {
        if name.starts_with('$') { Ok(Index::Id(self.identifier(name, true)?)) }
        else { Ok(Index::Num(name.parse().with_context(||format!("invalid index {name}"))?, span())) }
    }
    fn index(&self, name: &str) -> Result<Index<'_>> { self.index_name(&Name::from(name)) }
    fn definition(&self, name: &str) -> Result<Id<'_>> { self.identifier(&Name::from(name), true) }

    fn heap(&self, name: &Name) -> Result<ast::HeapType<'_>> {
        use ast::AbstractHeapType as A;
        let ty = match name.as_str() {
            "func" => A::Func, "extern" => A::Extern, "any" => A::Any,
            "eq" => A::Eq, "struct" => A::Struct, "array" => A::Array,
            "i31" => A::I31, "none" => A::None, "nofunc" => A::NoFunc,
            "noextern" => A::NoExtern, "exn" => A::Exn, "noexn" => A::NoExn,
            _ if name.starts_with('$') => return Ok(ast::HeapType::Concrete(self.index_name(name)?)),
            _ => bail!("unknown heap type {name}"),
        };
        Ok(ast::HeapType::Abstract { shared: false, ty })
    }

    fn reference(&self, ty: &T) -> Result<ast::RefType<'_>> {
        let abstract_type = |nullable, ty| ast::RefType {
            nullable,
            heap: ast::HeapType::Abstract { shared: false, ty },
        };
        Ok(match ty {
            T::Anyref => abstract_type(true, ast::AbstractHeapType::Any),
            T::NullRef => abstract_type(true, ast::AbstractHeapType::None),
            T::I31Ref => abstract_type(true, ast::AbstractHeapType::I31),
            T::Ref(name, nullable) => ast::RefType {
                nullable: *nullable == Nullable::True,
                heap: self.heap(name)?,
            },
            other => bail!("not a reference type: {other:?}"),
        })
    }

    fn value(&self, ty: &T) -> Result<ast::ValType<'_>> {
        Ok(match ty {
            T::I32 => ast::ValType::I32,
            T::I64 => ast::ValType::I64,
            T::F32 => ast::ValType::F32,
            T::F64 => ast::ValType::F64,
            other => ast::ValType::Ref(self.reference(other)?),
        })
    }
}

/// Raw instruction text in `list` and the lists nested in it, in order.
fn raw_text(list: &[W], out: &mut Vec<String>) {
    each_raw_text(list, &mut |text| out.push(text.to_owned()));
}

/// Visit the raw instruction text in `list` and the lists nested in it, in
/// the order the conversion (`Body`) consumes it.
fn each_raw_text(list: &[W], visit: &mut impl FnMut(&str)) {
    for instruction in list {
        match instruction {
            W::Identifier(text) => visit(text),
            W::Block { instructions, .. } | W::Loop { instructions, .. } => each_raw_text(&instructions.borrow(), visit),
            W::If { then, r#else } => {
                each_raw_text(&then.borrow(), visit);
                if let Some(list) = r#else {
                    each_raw_text(&list.borrow(), visit);
                }
            }
            W::Try { try_block, catches, catch_all } => {
                each_raw_text(&try_block.borrow(), visit);
                for (_, list) in catches {
                    each_raw_text(&list.borrow(), visit);
                }
                if let Some(list) = catch_all {
                    each_raw_text(&list.borrow(), visit);
                }
            }
            _ => {}
        }
    }
}

/// Whether raw text may hold a block type with parameters or several
/// results, which needs a function type in the module (`streaming`). Only
/// raw text can write one. Structured blocks use at most one result. A false
/// positive costs a parse; a miss fails the encoding, never its output.
fn may_need_block_type(text: &str) -> bool {
    if text.contains("(param") {
        return true;
    }
    let mut rest = text;
    while let Some(start) = rest.find("(result") {
        rest = &rest[start + "(result".len()..];
        // Count the result types up to the closing parenthesis: an atom
        // (`i32`) or a parenthesized one (`(ref null $T)`).
        let (mut depth, mut types, mut atom, mut end) = (0usize, 0usize, false, rest.len());
        for (offset, byte) in rest.bytes().enumerate() {
            match byte {
                b'(' => {
                    if depth == 0 { types += 1; }
                    depth += 1;
                    atom = false;
                }
                b')' if depth == 0 => {
                    end = offset + 1;
                    break;
                }
                b')' => depth -= 1,
                b' ' | b'\t' | b'\n' | b'\r' => atom = false,
                _ => {
                    if depth == 0 && !atom { types += 1; }
                    atom = true;
                }
            }
        }
        if types > 1 {
            return true;
        }
        rest = &rest[end..];
        // `(result a) (result b)` lists several results too.
        if rest.trim_start().starts_with("(result") {
            return true;
        }
    }
    false
}

/// Raw text the conversion supports: the text path names numeric branch
/// targets line by line, and rewrites legacy exception handling.
fn check_raw(instructions: &[I<'_>]) -> Result<()> {
    let numeric = |index: &Index<'_>| matches!(index, Index::Num(..));
    for instruction in instructions {
        let supported = match instruction {
            I::br(label) | I::br_if(label) | I::br_on_null(label) | I::br_on_non_null(label) => !numeric(label),
            I::br_table(table) => !table.labels.iter().any(numeric) && !numeric(&table.default),
            I::br_on_cast(cast) => !numeric(&cast.label),
            I::br_on_cast_fail(cast) => !numeric(&cast.label),
            I::try_table(table) => !table.catches.iter().any(|catch| numeric(&catch.label)),
            I::try_(_) | I::catch(_) | I::catch_all | I::delegate(_) | I::rethrow(_) => false,
            _ => true,
        };
        ensure!(supported, "unsupported raw instruction {instruction:?}");
    }
    Ok(())
}

struct Body<'a, 'r> {
    names: &'a Names,
    /// The parsed raw text, in order; `None` to only check the conversion.
    raw: Option<&'r mut std::vec::IntoIter<ast::Expression<'a>>>,
    out: Vec<I<'a>>,
}

impl<'a> Body<'a, '_> {
    fn block_type(&self, label: &str) -> Result<Box<ast::BlockType<'a>>> {
        let label = match label {
            "" => None,
            label => Some(self.names.definition(label)?),
        };
        Ok(Box::new(ast::BlockType {
            label,
            label_name: None,
            ty: ast::TypeUse { index: None, inline: None },
        }))
    }

    fn memory(&self, label: &Option<tarnik_ast::Name>, align: u64) -> Result<ast::MemArg<'a>> {
        Ok(ast::MemArg {
            align,
            offset: 0,
            memory: match label {
                Some(label) => self.names.index_name(label)?,
                None => Index::Num(0, span()),
            },
        })
    }

    fn list(&mut self, list: &InstructionsList) -> Result<()> {
        list.iter().try_for_each(|instruction| self.instruction(instruction))
    }

    /// A legacy `try` as `exceptions::modernize` rewrites it: a block for
    /// the whole, one block per handler (innermost first) receiving its
    /// payload, and a `try_table` branching to them.
    fn r#try(
        &mut self,
        body: &InstructionsList,
        handlers: &[(Option<&str>, &InstructionsList)],
    ) -> Result<()> {
        ensure!(!handlers.is_empty(), "unterminated try or try without catches");
        let count = handlers.len();
        let empty = || Box::new(ast::BlockType { label: None, label_name: None, ty: ast::TypeUse { index: None, inline: None } });
        self.out.push(I::block(empty()));
        for (tag, _) in handlers.iter().rev() {
            let payload = match *tag {
                Some("$JSException" | "$GeneratorReturn") => Some(ast::ValType::Ref(self.names.reference(&T::Anyref)?)),
                Some("$InternalException") => Some(ast::ValType::I32),
                None => None,
                Some(tag) => bail!("unknown exception tag {tag}"),
            };
            self.out.push(I::block(Box::new(ast::BlockType {
                label: None,
                label_name: None,
                ty: ast::TypeUse {
                    index: None,
                    inline: payload.map(|ty| ast::FunctionType { params: Box::new([]), results: Box::new([ty]) }),
                },
            })));
        }
        let catches = handlers
            .iter()
            .enumerate()
            .map(|(depth, (tag, _))| {
                Ok(ast::TryTableCatch {
                    kind: match tag {
                        Some(tag) => ast::TryTableCatchKind::Catch(self.names.index(tag)?),
                        None => ast::TryTableCatchKind::CatchAll,
                    },
                    label: Index::Num(depth as u32, span()),
                })
            })
            .collect::<Result<_>>()?;
        self.out.push(I::try_table(ast::TryTable { block: empty(), catches }));
        self.list(body)?;
        // Inside the try_table: it, the handler blocks, then the whole.
        self.out.push(I::br(Index::Num(count as u32 + 1, span())));
        self.out.push(I::end(None));
        self.out.push(I::unreachable);
        for (index, (_, handler)) in handlers.iter().enumerate() {
            self.out.push(I::end(None));
            self.list(handler)?;
            self.out.push(I::br(Index::Num((count - 1 - index) as u32, span())));
        }
        self.out.push(I::end(None));
        Ok(())
    }

    fn instruction(&mut self, instruction: &W) -> Result<()> {
        let names = self.names;
        let index = |name: &Name| names.index_name(name);
        let converted = match instruction {
            W::Block { label, signature, instructions } => {
                let mut block = self.block_type(label)?;
                if let Some(result) = &signature.result {
                    block.ty.inline = Some(ast::FunctionType {
                        params: Box::new([]),
                        results: Box::new([names.value(result)?]),
                    });
                }
                self.out.push(I::block(block));
                self.list(&instructions.borrow())?;
                I::end(None)
            }
            W::Loop { label, instructions } => {
                self.out.push(I::loop_(self.block_type(label)?));
                self.list(&instructions.borrow())?;
                I::end(None)
            }
            W::If { then, r#else } => {
                self.out.push(I::if_(self.block_type("")?));
                self.list(&then.borrow())?;
                if let Some(list) = r#else {
                    self.out.push(I::else_(None));
                    self.list(&list.borrow())?;
                }
                I::end(None)
            }
            W::Try { try_block, catches, catch_all } => {
                let catches: Vec<_> = catches.iter().map(|(tag, list)| (tag, list.borrow())).collect();
                let catch_all = catch_all.as_ref().map(|list| list.borrow());
                let mut handlers: Vec<(Option<&str>, &InstructionsList)> =
                    catches.iter().map(|(tag, list)| (Some(tag.as_str()), &**list)).collect();
                if let Some(list) = &catch_all {
                    handlers.push((None, &**list));
                }
                return self.r#try(&try_block.borrow(), &handlers);
            }
            W::Identifier(_) => {
                if let Some(raw) = &mut self.raw {
                    let expression = raw.next().context("raw text out of order")?;
                    self.out.extend(expression.instrs.into_vec());
                }
                return Ok(());
            }
            W::Empty => return Ok(()),
            W::Nop => I::nop,
            W::GlobalGet(name) => I::global_get(index(name)?),
            W::GlobalSet(name) => I::global_set(index(name)?),
            W::LocalGet(name) => I::local_get(index(name)?),
            W::LocalSet(name) => I::local_set(index(name)?),
            W::LocalTee(name) => I::local_tee(index(name)?),
            W::LocalGetSlot(slot) => I::local_get(Index::Num(*slot,span())),
            W::LocalSetSlot(slot) => I::local_set(Index::Num(*slot,span())),
            W::LocalTeeSlot(slot) => I::local_tee(Index::Num(*slot,span())),
            W::Call(name) => I::call(index(name)?),
            W::Log => I::call(names.index("$log")?),
            W::CallRef(name) => I::call_ref(index(name)?),
            W::CallIndirect { table, signature } => I::call_indirect(Box::new(ast::CallIndirect {
                table: index(table)?,
                ty: ast::TypeUse { index: Some(index(signature)?), inline: None },
            })),
            W::Return => I::return_,
            W::ReturnCall(name) => I::return_call(index(name)?),
            W::Br(label) | W::BrIf(label) => {
                ensure!(label.starts_with('$'), "numeric branch label {label}");
                if matches!(instruction, W::Br(_)) { I::br(index(label)?) } else { I::br_if(index(label)?) }
            }
            W::Throw(tag) => I::throw(index(tag)?),
            W::Drop => I::drop,
            W::I32Const(value) => I::i32_const(*value),
            W::I64Const(value) => I::i64_const(*value),
            W::F32Const(value) => {
                ensure!(!value.is_nan(), "f32 NaN constant");
                I::f32_const(F32 { bits: value.to_bits() })
            }
            W::F64Const(value) => {
                ensure!(!value.is_nan(), "f64 NaN constant");
                I::f64_const(F64 { bits: value.to_bits() })
            }
            W::F64Inf => I::f64_const(F64 { bits: f64::INFINITY.to_bits() }),
            W::F64NegInf => I::f64_const(F64 { bits: f64::NEG_INFINITY.to_bits() }),
            W::F64Nan => I::f64_const(F64 { bits: 0x7ff8_0000_0000_0000 }),
            W::F32Floor => I::f32_floor,
            W::F64Floor => I::f64_floor,
            W::F32Trunc => I::f32_trunc,
            W::F64Trunc => I::f64_trunc,
            W::F32Neg => I::f32_neg,
            W::F64Neg => I::f64_neg,
            W::I32Eqz => I::i32_eqz,
            W::I64Eqz => I::i64_eqz,
            W::I32Eq => I::i32_eq,
            W::I64Eq => I::i64_eq,
            W::F32Eq => I::f32_eq,
            W::F64Eq => I::f64_eq,
            W::I32Ne => I::i32_ne,
            W::I64Ne => I::i64_ne,
            W::F32Ne => I::f32_ne,
            W::F64Ne => I::f64_ne,
            W::I32Add => I::i32_add,
            W::I64Add => I::i64_add,
            W::F32Add => I::f32_add,
            W::F64Add => I::f64_add,
            W::I32Sub => I::i32_sub,
            W::I64Sub => I::i64_sub,
            W::F32Sub => I::f32_sub,
            W::F64Sub => I::f64_sub,
            W::I32Mul => I::i32_mul,
            W::I64Mul => I::i64_mul,
            W::F32Mul => I::f32_mul,
            W::F64Mul => I::f64_mul,
            W::I32DivS => I::i32_div_s,
            W::I64DivS => I::i64_div_s,
            W::I32DivU => I::i32_div_u,
            W::I64DivU => I::i64_div_u,
            W::F32Div => I::f32_div,
            W::F64Div => I::f64_div,
            W::I32RemS => I::i32_rem_s,
            W::I64RemS => I::i64_rem_s,
            W::I32RemU => I::i32_rem_u,
            W::I64RemU => I::i64_rem_u,
            W::I32And => I::i32_and,
            W::I64And => I::i64_and,
            W::I32Or => I::i32_or,
            W::I64Or => I::i64_or,
            W::I32Xor => I::i32_xor,
            W::I64Xor => I::i64_xor,
            W::I32LtS => I::i32_lt_s,
            W::I64LtS => I::i64_lt_s,
            W::I32LtU => I::i32_lt_u,
            W::I64LtU => I::i64_lt_u,
            W::F32Lt => I::f32_lt,
            W::F64Lt => I::f64_lt,
            W::I32LeS => I::i32_le_s,
            W::I64LeS => I::i64_le_s,
            W::I32LeU => I::i32_le_u,
            W::I64LeU => I::i64_le_u,
            W::F32Le => I::f32_le,
            W::F64Le => I::f64_le,
            W::I32GeS => I::i32_ge_s,
            W::I64GeS => I::i64_ge_s,
            W::I32GeU => I::i32_ge_u,
            W::I64GeU => I::i64_ge_u,
            W::F32Ge => I::f32_ge,
            W::F64Ge => I::f64_ge,
            W::I32GtS => I::i32_gt_s,
            W::I64GtS => I::i64_gt_s,
            W::I32GtU => I::i32_gt_u,
            W::I64GtU => I::i64_gt_u,
            W::F32Gt => I::f32_gt,
            W::F64Gt => I::f64_gt,
            W::I32Shl => I::i32_shl,
            W::I64Shl => I::i64_shl,
            W::I32ShrS => I::i32_shr_s,
            W::I64ShrS => I::i64_shr_s,
            W::I32ShrU => I::i32_shr_u,
            W::I64ShrU => I::i64_shr_u,
            W::I64ExtendI32S => I::i64_extend_i32_s,
            W::I32WrapI64 => I::i32_wrap_i64,
            W::F64PromoteF32 => I::f64_promote_f32,
            W::F32DemoteF64 => I::f32_demote_f64,
            W::F32ConvertI32S => I::f32_convert_i32_s,
            W::F32ConvertI32U => I::f32_convert_i32_u,
            W::F32ConvertI64S => I::f32_convert_i64_s,
            W::F32ConvertI64U => I::f32_convert_i64_u,
            W::F64ConvertI32S => I::f64_convert_i32_s,
            W::F64ConvertI32U => I::f64_convert_i32_u,
            W::F64ConvertI64S => I::f64_convert_i64_s,
            W::F64ConvertI64U => I::f64_convert_i64_u,
            W::I32TruncF32S => I::i32_trunc_f32_s,
            W::I32TruncF32U => I::i32_trunc_f32_u,
            W::I32TruncF64S => I::i32_trunc_f64_s,
            W::I32TruncF64U => I::i32_trunc_f64_u,
            W::I64TruncF32S => I::i64_trunc_f32_s,
            W::I64TruncF32U => I::i64_trunc_f32_u,
            W::I64TruncF64S => I::i64_trunc_f64_s,
            W::I64TruncF64U => I::i64_trunc_f64_u,
            W::I32ReinterpretF32 => I::i32_reinterpret_f32,
            W::F32ReinterpretI32 => I::f32_reinterpret_i32,
            W::I64ReinterpretF64 => I::i64_reinterpret_f64,
            W::F64ReinterpretI64 => I::f64_reinterpret_i64,
            W::I31GetS => I::i31_get_s,
            W::I31GetU => I::i31_get_u,
            W::I32Store(label) => I::i32_store(self.memory(label, 4)?),
            W::I64Store(label) => I::i64_store(self.memory(label, 8)?),
            W::F32Store(label) => I::f32_store(self.memory(label, 4)?),
            W::F64Store(label) => I::f64_store(self.memory(label, 8)?),
            W::I32Store8(label) => I::i32_store8(self.memory(label, 1)?),
            W::I32Store16(label) => I::i32_store16(self.memory(label, 2)?),
            W::I64Store8(label) => I::i64_store8(self.memory(label, 1)?),
            W::I64Store16(label) => I::i64_store16(self.memory(label, 2)?),
            W::I64Store32(label) => I::i64_store32(self.memory(label, 4)?),
            W::I32Load(label) => I::i32_load(self.memory(label, 4)?),
            W::I64Load(label) => I::i64_load(self.memory(label, 8)?),
            W::F32Load(label) => I::f32_load(self.memory(label, 4)?),
            W::F64Load(label) => I::f64_load(self.memory(label, 8)?),
            W::I32Load8S(label) => I::i32_load8_s(self.memory(label, 1)?),
            W::I32Load8U(label) => I::i32_load8_u(self.memory(label, 1)?),
            W::I32Load16S(label) => I::i32_load16_s(self.memory(label, 2)?),
            W::I32Load16U(label) => I::i32_load16_u(self.memory(label, 2)?),
            W::I64Load8S(label) => I::i64_load8_s(self.memory(label, 1)?),
            W::I64Load8U(label) => I::i64_load8_u(self.memory(label, 1)?),
            W::I64Load16S(label) => I::i64_load16_s(self.memory(label, 2)?),
            W::I64Load16U(label) => I::i64_load16_u(self.memory(label, 2)?),
            W::I64Load32S(label) => I::i64_load32_s(self.memory(label, 4)?),
            W::I64Load32U(label) => I::i64_load32_u(self.memory(label, 4)?),
            W::StructNew(name) => I::struct_new(index(name)?),
            W::StructGet(name, field) => I::struct_get(ast::StructAccess { r#struct: index(name)?, field: index(field)? }),
            W::StructSet(name, field) => I::struct_set(ast::StructAccess { r#struct: index(name)?, field: index(field)? }),
            W::ArrayNew(name) => I::array_new(index(name)?),
            W::ArrayNewFixed(name, length) => {
                I::array_new_fixed(ast::ArrayNewFixed { array: index(name)?, length: u32::from(*length) })
            }
            W::ArrayLen => I::array_len,
            W::ArrayGet(name) => I::array_get(index(name)?),
            W::ArrayGetU(name) => I::array_get_u(index(name)?),
            W::ArraySet(name) => I::array_set(index(name)?),
            W::ArrayCopy(destination, source) => {
                I::array_copy(ast::ArrayCopy { dest_array: index(destination)?, src_array: index(source)? })
            }
            W::ArrayFill(name) => I::array_fill(ast::ArrayFill { array: index(name)? }),
            W::RefNull(ty) => I::ref_null(match ty {
                T::I31Ref => names.heap(&Name::from("i31"))?,
                T::Anyref => names.heap(&Name::from("any"))?,
                T::Ref(name, _) => names.heap(name)?,
                other => bail!("ref.null of {other:?}"),
            }),
            W::RefCast(ty) => I::ref_cast(ast::RefCast { r#type: names.reference(ty)? }),
            W::RefTest(ty) => I::ref_test(ast::RefTest { r#type: names.reference(ty)? }),
            W::RefAsNonNull => I::ref_as_non_null,
            W::RefFunc(name) => I::ref_func(index(name)?),
            W::RefI31 => I::ref_i31,
            W::RefEq => I::ref_eq,
            W::Local { .. } | W::Ref(_) | W::Type(_) | W::F32Eqz | W::F64Eqz => {
                bail!("no binary form for {instruction:?}")
            }
        };
        self.out.push(converted);
        Ok(())
    }
}

/// A function as the text path prints it, with its body converted.
/// With `hints`, its branch hints too (`branch_hints`).
fn function<'a>(
    names: &'a Names,
    raw: Option<&mut std::vec::IntoIter<ast::Expression<'a>>>,
    function: &WatFunction,
    hints: bool,
) -> Result<ast::Func<'a>> {
    function_inner(names, raw, function, true, hints)
}
fn function_inner<'a>(names: &'a Names, raw: Option<&mut std::vec::IntoIter<ast::Expression<'a>>>, function: &WatFunction, body: bool, hints: bool) -> Result<ast::Func<'a>> {
    let params = function
        .params
        .iter()
        .map(|(name, ty)| {
            let id = name.as_deref().map(|name| names.definition(name)).transpose()?;
            Ok((id, None, names.value(ty)?))
        })
        .collect::<Result<Box<[_]>>>()?;
    let results = function.results.iter().map(|ty| names.value(ty)).collect::<Result<Box<[_]>>>()?;
    let locals = function
        .locals
        .iter()
        .map(|(name, ty)| Ok(ast::Local { id: Some(names.identifier(name, true)?), name: None, ty: names.value(ty)? }))
        .collect::<Result<Box<[_]>>>()?;
    // Hints need the whole body, raw text included.
    let hinted = hints && body && raw.is_some();
    let mut converted = Body { names, raw, out: Vec::new() };
    if body { converted.list(&function.body.borrow())?; }
    let branch_hints = if hinted { crate::branch_hints::function(&converted.out) } else { Vec::new() };
    // As parsed: without parameters or results there is no inline type.
    let inline = (!params.is_empty() || !results.is_empty()).then_some(ast::FunctionType { params, results });
    Ok(ast::Func {
        span: span(),
        id: Some(names.identifier(&function.name, false)?),
        name: None,
        exports: ast::InlineExport { names: Vec::new() },
        kind: ast::FuncKind::Inline {
            locals,
            expression: ast::Expression {
                instrs: converted.out.into_boxed_slice(),
                branch_hints: branch_hints.into_boxed_slice(),
                instr_spans: None,
            },
        },
        ty: ast::TypeUse { index: None, inline },
    })
}

/// Encode a module: `declarations` is its text without functions and data
/// (`(module ...)`), `functions` its functions in order, `data` its data
/// segments in order. With `release`, each function's body is emptied once
/// converted, so that the Tarnik and `wast` trees are not both whole at
/// once (for a module dropped afterwards); every function is first checked
/// to convert, so a failure leaves the bodies for the text path.
pub(crate) fn encode(
    declarations: &str,
    functions: &[&WatFunction],
    data: &[Segment<'_>],
    release: bool,
) -> Result<Vec<u8>> {
    encode_mode(declarations, functions, data, release, false)
}

/// The unit owner will discard its compiler trees after a successful encode.
/// Failed streaming attempts still restore every body for the text fallback.
pub(crate) fn encode_consuming_stream(
    declarations: &str, functions: &[&WatFunction], data: &[Segment<'_>], release: bool,
) -> Result<Vec<u8>> {
    encode_mode(declarations, functions, data, release, true)
}

fn encode_mode(declarations: &str, functions: &[&WatFunction], data: &[Segment<'_>], release: bool, consume_stream: bool) -> Result<Vec<u8>> {
    let hints = crate::branch_hints::enabled();
    if (functions.len() >= 16_384 || crate::parallel::eligible(functions.len()) && functions.len() >= 4096) && !check() && !crate::wasm_names::keep_all()
        && std::env::var_os("OFFSCRIPT_STREAM_ENCODE").is_none_or(|v| v != "0")
        // Its declarations define no functions.
        && !declarations.contains(crate::units::DIRECT_ONLY)
    {
        return streaming(declarations, functions, data, consume_stream, hints);
    }
    let mut texts = Vec::new();
    for function in functions {
        raw_text(&function.body.borrow(), &mut texts);
    }
    let buffers = texts
        .iter()
        .map(|text| wast::parser::ParseBuffer::new(text))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let mut raw = Vec::with_capacity(buffers.len());
    for buffer in &buffers {
        let expression = wast::parser::parse::<ast::Expression>(buffer)?;
        check_raw(&expression.instrs)?;
        raw.push(expression);
    }
    let mut raw = raw.into_iter();
    let names = Names::default();
    let buffer = wast::parser::ParseBuffer::new(declarations)?;
    let wast::Wat::Module(mut module) = wast::parser::parse::<wast::Wat>(&buffer)? else {
        bail!("declarations are not a module");
    };
    let ast::ModuleKind::Text(fields) = &mut module.kind else {
        bail!("declarations are not a text module");
    };
    // Appended after the declarations: the relative order of each index
    // space, and of the uses that create implicit types, is the text's.
    if release {
        for item in functions {
            function(&names, None, item, false)?;
        }
    }
    for item in functions {
        fields.push(ast::ModuleField::Func(function(&names, Some(&mut raw), item, hints)?));
        // Only a body no other function shares.
        if release && std::rc::Rc::strong_count(&item.body) == 1 {
            *item.body.borrow_mut() = Vec::new();
        }
    }
    ensure!(raw.next().is_none(), "raw text out of order");
    for segment in data {
        let (id, kind, bytes) = match segment {
            Segment::Active { offset, bytes } => (
                None,
                ast::DataKind::Active {
                    memory: Index::Num(0, span()),
                    offset: ast::Expression::one(I::i32_const(i32::try_from(*offset)?)),
                },
                &**bytes,
            ),
            Segment::Passive { name, bytes } => (Some(names.id(name)?), ast::DataKind::Passive, *bytes),
        };
        fields.push(ast::ModuleField::Data(ast::Data {
            span: span(),
            id,
            name: None,
            kind,
            data: vec![ast::DataVal::String(bytes)],
        }));
    }
    Ok(module.encode()?)
}

/// Freeze the module interface once, then convert, resolve and encode each
/// function independently. Only the original owned IR and a bounded number of
/// temporary function ASTs coexist. Failed attempts always restore their input
/// trees. A unit owner may discard them after success instead of rebuilding
/// compiler data that would immediately be dropped.
fn streaming(declarations: &str, functions: &[&WatFunction], data: &[Segment<'_>], consume: bool, hints: bool) -> Result<Vec<u8>> {
    use tarnik_ast::owned::CompactInstructions as OwnedInstructions;
    let header_names = Names::default();
    // Block types with parameters or several results are function types the
    // text path appends to the module as its expansion meets them, function
    // by function. Each function is resolved here against a frozen interface,
    // so the header declares them in that order: its functions' bodies are
    // only those blocks (the template's code is replaced below).
    let mut typed_texts = Vec::new();
    crate::timings::time("block types", || {
        for (index, item) in functions.iter().enumerate() {
            each_raw_text(&item.body.borrow(), &mut |text| {
                if may_need_block_type(text) {
                    typed_texts.push((index, text.to_owned()));
                }
            });
        }
    });
    let typed_buffers = typed_texts
        .iter()
        .map(|(_, text)| wast::parser::ParseBuffer::new(text))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let mut typed_blocks: Vec<Vec<I<'_>>> = (0..functions.len()).map(|_| Vec::new()).collect();
    for ((index, _), buffer) in typed_texts.iter().zip(&typed_buffers) {
        let expression = wast::parser::parse::<ast::Expression>(buffer)?;
        for instruction in expression.instrs.into_vec() {
            let (I::block(block) | I::loop_(block) | I::if_(block) | I::try_table(ast::TryTable { block, .. })) = instruction else { continue };
            let needs_type = block.ty.index.is_none()
                && block.ty.inline.as_ref().is_some_and(|ty| !ty.params.is_empty() || ty.results.len() > 1);
            if needs_type {
                typed_blocks[*index].push(I::block(Box::new(ast::BlockType { label: None, label_name: None, ty: block.ty })));
                typed_blocks[*index].push(I::end(None));
            }
        }
    }
    let buffer = wast::parser::ParseBuffer::new(declarations)?;
    let wast::Wat::Module(mut module) = wast::parser::parse::<wast::Wat>(&buffer)? else { bail!("expected module") };
    let ast::ModuleKind::Text(fields) = &mut module.kind else { bail!("expected text module") };
    for (item, blocks) in functions.iter().zip(typed_blocks) {
        let mut function = function_inner(&header_names, None, item, false, false)?;
        if !blocks.is_empty() && let ast::FuncKind::Inline { expression, .. } = &mut function.kind {
            expression.instrs = blocks.into_boxed_slice();
        }
        fields.push(ast::ModuleField::Func(function));
    }
    for segment in data {
        let (id, kind, bytes) = match segment {
            Segment::Active { offset, bytes } => (None, ast::DataKind::Active {
                memory: Index::Num(0, span()), offset: ast::Expression::one(I::i32_const(i32::try_from(*offset)?)),
            }, &**bytes),
            Segment::Passive { name, bytes } => (Some(header_names.id(name)?), ast::DataKind::Passive, *bytes),
        };
        fields.push(ast::ModuleField::Data(ast::Data { span: span(), id, name: None, kind,
            data: vec![ast::DataVal::String(bytes)] }));
    }
    let interface = module.resolve()?;
    let ast::ModuleKind::Text(fields) = &module.kind else { unreachable!() };
    let indices: Vec<u32> = fields.iter().filter_map(|field| match field {
        ast::ModuleField::Func(function) => Some(match function.ty.index.as_ref() {
            Some(Index::Num(index, _)) => Ok(*index), _ => Err(anyhow::anyhow!("unresolved function type")),
        }), _ => None,
    }).collect::<Result<_>>()?;
    ensure!(indices.len() == functions.len(), "interface function order changed");
    let template = module.encode()?;
    let mut sections = Vec::new();
    let mut data_count = 0; let mut has_data_count = false;
    let mut imported_functions = 0u32;
    for payload in wasmparser::Parser::new(0).parse_all(&template) {
        let payload = payload?;
        if let wasmparser::Payload::DataSection(ref data) = payload { data_count = data.count(); }
        if let wasmparser::Payload::ImportSection(ref imports) = payload {
            for import in imports.clone().into_imports() {
                if matches!(import?.ty, wasmparser::TypeRef::Func(_) | wasmparser::TypeRef::FuncExact(_)) { imported_functions += 1; }
            }
        }
        if let Some((id, range)) = payload.as_section() { has_data_count |= id == 12; sections.push((id,range)); }
    }
    let mut detached = Vec::with_capacity(functions.len());
    let jobs = functions.iter().zip(indices).map(|(function, index)| {
        let unique = std::rc::Rc::strong_count(&function.body) == 1;
        detached.push(unique);
        let body = if unique { std::mem::take(&mut *function.body.borrow_mut()) }
            else { tarnik_ast::deep_clone_instructions(&function.body.borrow()) };
        (index, function.name.clone(), function.params.clone(), function.results.clone(),
            function.locals.clone(), OwnedInstructions::from_list(body))
    }).collect();
    let results = crate::parallel::map(jobs, |(index, name, params, results, locals, body)| {
        let mut item = WatFunction::new(name);
        item.params = params; item.results = results; item.locals = locals;
        let mut emission = body.clone();
        let named = item.params.iter().enumerate().filter_map(|(slot,(name,_))| name.clone().map(|name|(name,slot as u32)))
            .chain(item.locals.keys().enumerate().map(|(slot,name)|(name.clone(),(item.params.len()+slot) as u32)));
        emission.resolve_locals(named);
        item.body = emission.into_wrapped();
        let encoded = (|| -> Result<(Vec<u8>,bool,Vec<wasm_encoder::BranchHint>)> {
            let names = Names::default();
            let mut texts = Vec::new(); raw_text(&item.body.borrow(), &mut texts);
            let buffers = texts.iter().map(|text| wast::parser::ParseBuffer::new(text)).collect::<std::result::Result<Vec<_>,_>>()?;
            let mut raw = Vec::with_capacity(buffers.len());
            for buffer in &buffers {
                let expression = wast::parser::parse::<ast::Expression>(buffer)?;
                check_raw(&expression.instrs)?; raw.push(expression);
            }
            let mut raw = raw.into_iter();
            let mut function = function(&names, Some(&mut raw), &item, hints)?;
            ensure!(raw.next().is_none(), "raw text out of order");
            // `encode_resolved_body` encodes no hints: locate them in its bytes.
            let hints = match &mut function.kind {
                ast::FuncKind::Inline { expression, .. } => std::mem::take(&mut expression.branch_hints),
                _ => Box::default(),
            };
            function.ty.index = Some(Index::Num(index, span()));
            let function = interface.resolve_function(function)?;
            let needs_data_count = data_count != 0 && match &function.kind {
                ast::FuncKind::Inline {expression,..} => expression.instrs.iter().any(|instruction| matches!(instruction,I::memory_init(_) | I::data_drop(_))),
                _ => false,
            };
            let body = function.encode_resolved_body()?;
            // A body whose hints do not land on branches gets none.
            let located = if hints.is_empty() { Vec::new() } else { crate::branch_hints::offsets(&body, &hints).unwrap_or_default() };
            Ok((body,needs_data_count,located))
        })();
        (body, encoded)
    })?;
    let failed = results.iter().any(|(_, encoded)| encoded.is_err());
    let mut code = wasm_encoder::CodeSection::new();
    let mut hint_section = wasm_encoder::BranchHints::new();
    let mut error = None; let mut needs_data_count = false;
    for (position, (((body, encoded), function), detached)) in results.into_iter().zip(functions).zip(detached).enumerate() {
        if detached && (!consume || failed) { *function.body.borrow_mut() = body.into_list(); }
        match encoded {
            Ok((body,needs_count,located)) => {
                code.raw(&body); needs_data_count |= needs_count;
                if !located.is_empty() { hint_section.function_hints(imported_functions + position as u32, located); }
            }
            Err(e) if error.is_none() => error = Some(e), _ => {}
        }
    }
    if let Some(error) = error { return Err(error); }
    let mut output = wasm_encoder::Module::new();
    for (id,range) in sections {
        if id == 10 {
            if needs_data_count && !has_data_count { output.section(&wasm_encoder::DataCountSection { count: data_count }); }
            // As `wast` places it: just before the code it describes.
            if !hint_section.is_empty() { output.section(&hint_section); }
            output.section(&code);
        } else { output.section(&wasm_encoder::RawSection { id, data: &template[range.start as usize..range.end as usize] }); }
    }
    Ok(output.finish())
}

/// A whole module's declarations as `WatModule`'s `Display` prints them,
/// without functions and data.
fn declarations(module: &tarnik_ast::WatModule) -> String {
    use std::fmt::Write as _;
    let mut f = String::from("(module\n");
    for (namespace, name, ty) in &module.imports {
        let ty = match ty {
            T::Func { name, signature } => {
                let params = signature
                    .params
                    .iter()
                    .map(|(_, ty)| format!("(param {ty})"))
                    .collect::<Vec<String>>()
                    .join(" ");
                let result = signature.result.as_ref().map(|result| format!("(result {result})"));
                let signature = [name.as_ref().map(ToString::to_string), Some(params), result]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<String>>()
                    .join(" ");
                format!("(func {signature})")
            }
            _ => ty.to_string(),
        };
        let _ = writeln!(f, "  (import \"{namespace}\" \"{name}\" {ty})");
    }
    let mut memories: Vec<_> = module.memories.iter().collect();
    memories.sort_unstable_by_key(|(label, _)| (label.as_str() != "$memory", label.as_str()));
    for (label, (size, max_size)) in memories {
        let max_size = max_size.map(|size| size.to_string()).unwrap_or_default();
        let _ = writeln!(f, "  (memory {label} {size} {max_size})");
    }
    for (label, typeidx) in &module.tags {
        let _ = writeln!(f, "  (tag {label} (type {typeidx}))");
    }
    for ty in &module.types {
        let _ = writeln!(f, "  {ty}");
    }
    for (name, table) in &module.function_tables {
        let count = table.functions.len();
        if module.growable_tables || table.growable {
            let _ = writeln!(f, "  (table {name} {count} (ref null {}))", table.signature);
        } else {
            let _ = writeln!(f, "  (table {name} {count} {count} (ref null {}))", table.signature);
        }
        let _ = write!(f, "  (elem (table {name}) (i32.const 0) (ref {})", table.signature);
        for function in &table.functions {
            let _ = write!(f, " (ref.func {function})");
        }
        f.push_str(")\n");
    }
    for (name, (initial, maximum)) in &module.reference_tables {
        let _ = writeln!(f, "  (table {name} {initial} {maximum} anyref)");
    }
    for (name, global) in module.globals_in_definition_order() {
        let ty = &global.ty;
        let init = global.init.iter().map(|i| i.to_string()).collect::<Vec<String>>().join(" ");
        let ty = if global.mutable { format!("(mut {ty})") } else { format!("{ty}") };
        let _ = writeln!(f, "  (global {name} {ty} {init})");
    }
    for function in &module.functions() {
        if module.declares_funcref(function) {
            let _ = writeln!(f, "  (elem declare func ${})", function.name);
        }
    }
    for (name, export_type, internal_name) in &module.exports {
        let _ = writeln!(f, "  (export \"{name}\" ({export_type} {internal_name}))");
    }
    f.push_str(")\n");
    f
}

/// Encode a whole module as `wat::parse_str(&exceptions::modernize(&module.to_string()))` would.
pub(crate) fn module(module: &tarnik_ast::WatModule) -> Result<Vec<u8>> {
    let declarations = crate::timings::time("print declarations", || declarations(module));
    let functions = module.functions();
    let data: Vec<_> = tarnik_ast::merged_data_segments(&module.data)
        .into_iter()
        .map(|(offset, bytes)| Segment::Active { offset, bytes })
        .collect();
    crate::timings::time("encode", || encode(&declarations, &functions, &data, false))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn block_result_reaches_the_branch_target_in_both_encoders() {
        use tarnik_ast::{Signature, WatFunction};
        let mut f = WatFunction::new("choose");
        f.add_result(T::I32);
        f.set_body(vec![W::block(
            "$value",
            Signature { params: vec![], result: Some(T::I32) },
            vec![W::i32_const(7), W::br("$value")],
        )]);
        let text = wat::parse_str(format!("(module {f})")).unwrap();
        let binary = super::encode("(module)", &[&f], &[], false).unwrap();
        let streamed = super::streaming("(module)", &[&f], &[], false, false).unwrap();
        super::compare(&binary, &text).unwrap();
        super::compare(&streamed, &text).unwrap();
        wasmtime::Module::validate(crate::units::testing::engine(), &binary).unwrap();
    }

    #[test]
    fn streaming_functions_match_legacy_encoding_and_restore_input() {
        use tarnik_ast::{Signature, WatFunction};
        let declarations = "(module (type $S (struct (field $x i32))) (type $exc (func (param anyref))) (tag $JSException (type $exc)) (memory 1) (global $g (mut i32) (i32.const 0)) (elem declare func $first $second))";
        let mut first = WatFunction::new("first"); first.params.push((None,T::I32)); first.add_param("$input", &T::I32); first.add_local_exact("$x", T::I32);
        first.set_body(vec![W::Identifier("i32.const 3 local.set $x".into()), W::local_get("$input"), W::local_tee("$x"), W::Drop,
            W::block("$exit", Signature::default(), vec![W::r#try(vec![W::local_get("$x"), W::Drop], vec![("$JSException".into(),vec![W::Drop])],None)]),
            W::i32_const(9), W::struct_new("$S"), W::struct_get("$S","$x"), W::Drop,
            W::RefFunc("$second".into()), W::Drop, W::call("$second")]);
        let mut second = WatFunction::new("second"); second.set_body(vec![W::Nop]);
        let functions = [&first, &second];
        first.body.borrow_mut().push(W::Identifier("i32.const 0 i32.const 0 i32.const 1 memory.init $payload data.drop $payload".into()));
        let data = [super::Segment::Passive {name: "payload", bytes: b"x"}];
        let before = first.to_string();
        let reference = super::encode(declarations, &functions, &data, false).unwrap();
        for threads in [1,4] {
            let encoded = crate::parallel::with_threads(threads, || super::streaming(declarations, &functions, &data, false, false)).unwrap();
            super::compare(&encoded,&reference).unwrap();
            wasmtime::Module::validate(crate::units::testing::engine(), &encoded).unwrap();
            assert_eq!(first.to_string(), before);
        }
        first.set_body(vec![W::call("$does_not_exist")]);
        let before = first.to_string();
        assert!(crate::parallel::with_threads(4,||super::streaming(declarations,&[&first,&second],&[],false,false)).is_err());
        assert_eq!(first.to_string(),before,"failed streaming preserves text fallback");
        // Block types with parameters or several results stream as the text
        // path encodes them: a new type appended in the order the functions
        // use them, shared by later uses, or the declared type of the same
        // signature ($exc), in raw text nested anywhere in the body.
        first.set_body(vec![
            W::Identifier("i32.const 3 block (param i32) (result i32) end drop".into()),
            W::block("$outer", Signature::default(), vec![W::Identifier(
                "block (result i32 i32) i32.const 1 i32.const 2 end drop drop
                 ref.null any (block $exc_like (param anyref) drop)".into())]),
        ]);
        let mut third = WatFunction::new("third");
        third.set_body(vec![W::Identifier("i32.const 4 block $again (param i32) (result i32) end drop
            i32.const 5 i64.const 6 loop (param i32 i64) drop drop end".into())]);
        let typed = [&first, &second, &third];
        let reference = super::encode(declarations, &typed, &[], false).unwrap();
        for threads in [1, 4] {
            let encoded = crate::parallel::with_threads(threads, || super::streaming(declarations, &typed, &[], false, false)).unwrap();
            super::compare(&encoded, &reference).unwrap();
            wasmtime::Module::validate(crate::units::testing::engine(), &encoded).unwrap();
        }
        first.set_body(vec![W::call("$does_not_exist")]);
        let before=first.to_string();
        assert!(super::streaming(declarations,&[&first,&second],&[],true,false).is_err());
        assert_eq!(first.to_string(),before,"consuming failures also restore the text fallback");
        first.set_body(vec![W::local_get("$missing"),W::Drop]);
        let before=first.to_string();
        assert!(super::streaming(declarations,&[&first,&second],&[],true,false).is_err());
        assert_eq!(first.to_string(),before,"unresolved locals preserve their named fallback");
        first.set_body(vec![W::Nop]);
        super::streaming(declarations,&[&first,&second],&[],true,false).unwrap();
        assert!(first.body.borrow().is_empty(),"finished units need no rehydrated compiler body");

    }

    /// Streamed bodies get the branch hints `wast` encodes for whole modules:
    /// the same section, byte for byte, from offsets located in each encoded
    /// body (`branch_hints::offsets`).
    #[test]
    fn streaming_branch_hints_match_module_encoding() {
        use tarnik_ast::WatFunction;
        let declarations = "(module (elem declare func $fs_x_slow))";
        let mut slow = WatFunction::new("fs_x_slow");
        slow.set_body(vec![W::Nop]);
        let mut guarded = WatFunction::new("guarded");
        guarded.add_param("$p", &T::I32);
        guarded.set_body(vec![
            W::Identifier("block $miss local.get $p br_if $miss local.get $p if call $fs_x_slow end return end".into()),
            W::call("$fs_x_slow"),
        ]);
        let functions = [&slow, &guarded];
        let section = |wasm: &[u8]| {
            wasmparser::Parser::new(0).parse_all(wasm).find_map(|payload| match payload.unwrap() {
                wasmparser::Payload::CustomSection(reader) if reader.name() == crate::branch_hints::SECTION => {
                    Some(reader.data().to_vec())
                }
                _ => None,
            })
        };
        let reference = crate::branch_hints::with_hints(|| super::encode(declarations, &functions, &[], false)).unwrap();
        let expected = section(&reference).expect("hints in the module encoding");
        for threads in [1, 4] {
            let streamed = crate::parallel::with_threads(threads, || {
                super::streaming(declarations, &functions, &[], false, true)
            })
            .unwrap();
            assert_eq!(section(&streamed).as_deref(), Some(&expected[..]));
            super::compare(&streamed, &reference).unwrap();
            wasmtime::Module::validate(crate::units::testing::engine(), &streamed).unwrap();
        }
        // Without hints there is no section, and the rest is the same.
        let plain = super::streaming(declarations, &functions, &[], false, false).unwrap();
        assert_eq!(section(&plain), None);
        super::compare(&plain, &reference).unwrap();
    }

    #[test]
    fn block_type_filter_finds_every_multi_value_signature() {
        for text in ["block (param i32) end", "block $x (result i32 i32) end", "block (result i32)(result i32) end",
            "block (result (ref null $T) anyref) end", "if (result i32) \n (result f64) end", "call_indirect (param i32)"] {
            assert!(super::may_need_block_type(text), "{text}");
        }
        for text in ["block (result i32) end", "block (result (ref null $T)) i32.const 1 end", "(block $b (result anyref) (ref.null any))
            (result_like)", "local.get $resultx"] {
            assert!(!super::may_need_block_type(text), "{text}");
        }
    }

    #[test]
    fn detached_instructions_use_dense_scoped_symbols_and_round_trip() {
        use tarnik_ast::owned::CompactInstructions as OwnedInstructions;
        let mut original=Vec::new();
        for _ in 0..1024 { original.extend([W::local_get("$value"),W::local_set("$value"),W::call("$same"),W::struct_get("$Object","$value")]); }
        let before=original.clone();
        let compact=OwnedInstructions::from_list(original);
        assert_eq!(compact.symbol_count(),3,"names are stored once per detached tree");
        assert_eq!(std::thread::spawn(move||OwnedInstructions::from_list(compact.into_list())).join().unwrap().into_list(),before);
    }

    #[test]
    fn owned_instruction_transfer_detaches_shared_children() {
        use tarnik_ast::{Signature, owned::OwnedInstructions};
        let original = W::block("$shared",Signature::default(),vec![W::i32_const(7)]);
        let shared = original.clone();
        let transfer = OwnedInstructions::from_list(vec![original]);
        let changed = std::thread::spawn(move || {
            let list=transfer.into_list();
            if let W::Block {instructions,..}=&list[0] {instructions.borrow_mut().push(W::Drop);}
            OwnedInstructions::from_list(list)
        }).join().unwrap().into_list();
        if let W::Block {instructions,..}=shared {assert_eq!(&*instructions.borrow(), &[W::i32_const(7)]);}
        if let W::Block {instructions,..}=&changed[0] {assert_eq!(instructions.borrow().len(),2);}
    }

    #[test]
    fn instruction_slots_keep_uncommon_payloads_out_of_line() {
        let slot = std::mem::size_of::<W>();
        let inline = std::mem::size_of::<String>() + std::mem::size_of::<tarnik_ast::Signature>()
            + std::mem::size_of::<tarnik_ast::InstructionsListWrapped>();
        eprintln!("instruction slot {slot} bytes; previous block payload {inline} bytes before enum tag");
        assert!(slot <= 56, "uncommon payload inflated every instruction slot: {slot}");
        assert!(slot < inline);
    }

    #[test]
    fn borrowed_operands_preserve_boundaries_without_cloning_instruction_trees() {
        use tarnik_ast::{WatModule, Signature};
        let mut module = WatModule::new();
        let mut f = WatFunction::new("operand_target");
        for i in 0..3 { f.add_param(format!("$p{i}"), &T::I32); }
        f.add_result(T::I32); module.add_function(f);
        let code = vec![W::i32_const(1), W::i32_const(2), W::I32Add,
            W::local_get("$v"), W::local_tee("$copy"),
            W::block("$value", Signature { params: vec![], result: Some(T::I32) }, vec![W::i32_const(3)])];
        let borrowed = tarnik_ast::cursor::argument_slices_before(&module, &code, 3);
        let owned = tarnik_ast::cursor::arguments_before(&module, &code, 3);
        assert_eq!(borrowed, owned.iter().map(Vec::as_slice).collect::<Vec<_>>());
        assert_eq!(borrowed[0].as_ptr(), code.as_ptr());
        assert_eq!(borrowed[1].as_ptr(), code[3..].as_ptr());
        assert_eq!(borrowed[2].as_ptr(), code[5..].as_ptr());
    }

    /// A whole module (the runtime with a program) encodes to the bytes its
    /// printed text parses to: both paths run in every library compile that
    /// keeps the text, and this compares them.
    #[test]
    fn whole_modules_encode_as_their_text_does() {
        std::thread::Builder::new()
            .stack_size(16 * 1024 * 1024)
            .spawn(|| {
                for source in [
                    "print(1);",
                    "class A { #x = 1; get x() { return this.#x; } static s() { return new A().x; } }
                     function* g() { try { yield 1; } finally { print('done'); } }
                     async function h(v) { try { return await v; } catch (e) { return e; } }
                     label: for (const k of g()) { if (k) break label; }
                     h(Promise.resolve(A.s())).then(print);
                     print(/a+b/.exec('aab')[0], JSON.stringify({ a: [1, -0, 1.5e300] }));",
                ] {
                    let artifact = crate::compile_javascript(source).unwrap();
                    assert!(super::enabled());
                    let text = wat::parse_str(&artifact.wat).unwrap();
                    let text = crate::regex_engine::link(text).and_then(crate::wasm_names::prune).unwrap();
                    // The artifact's function names carry source locations
                    // and call sites (`wasm_names::locate_frames`), which the
                    // text does not, and its call-site markers are removed.
                    let text = crate::wasm_names::locate_frames(text, &Default::default()).unwrap();
                    let names = crate::wasm_names::without_names;
                    let wasm = crate::branch_hints::strip(&artifact.wasm).unwrap().into_owned();
                    assert!(names(wasm).unwrap() == names(text).unwrap(), "{source}");
                }
            })
            .unwrap()
            .join()
            .unwrap();
    }
}
