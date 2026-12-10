//! Compiler-worker transfers: portable owned trees, or checked exclusive Rc trees.
//! Consuming a unique tree moves strings and vectors; shared lists are detached.
use super::{InstructionsList, InstructionsListWrapped, WatInstruction as W, WasmType, Signature};
use std::{rc::Rc, cell::RefCell};
use crate::Name;

/// Move-only trees keep strings as they are. Encoding trees can instead use
/// dense function-scoped symbols; neither format contains Rc or RefCell.
pub type OwnedInstructions = InstructionTree<Name>;
pub type CompactInstructions = InstructionTree<Symbol>;
#[derive(Clone, Debug)]
pub struct InstructionTree<N: Operand> { body: OwnedBody<N>, names: N::Table }
#[derive(Clone, Debug)]
struct OwnedBody<N: Operand>(Vec<OwnedInstruction<N>>);
#[doc(hidden)]
#[derive(Clone, Copy, Debug)]
pub struct Symbol(u32);
#[doc(hidden)]
#[derive(Default, Clone, Debug)]
pub struct Symbols {
    index: std::collections::HashMap<Name, (u32, u32), foldhash::fast::RandomState>,
    names: Vec<Option<(Name, u32)>>,
    local_slots: Vec<Option<u32>>,
}
/// Operand storage for detached worker jobs. The table belongs to one tree.
pub trait Operand: Clone + std::fmt::Debug {
    type Table: Default + Clone + std::fmt::Debug;
    fn intern(name: Name, table: &mut Self::Table) -> Self;
    fn finish(table: &mut Self::Table);
    fn restore(self, table: &mut Self::Table) -> Name;
    fn symbol_count(table: &Self::Table) -> usize;
    fn local_slot(&self, _: &Self::Table) -> Option<u32> { None }
}
impl Operand for Name {
    type Table = ();
    fn intern(name: Name, _: &mut ()) -> Self { name }
    fn finish(_: &mut ()) {}
    fn restore(self, _: &mut ()) -> Name { self }
    fn symbol_count(_: &()) -> usize { 0 }
}
impl Operand for Symbol {
    type Table = Symbols;
    fn intern(name: Name, table: &mut Symbols) -> Self {
        let next = u32::try_from(table.index.len()).expect("too many instruction symbols");
        let entry = table.index.entry(name).or_insert((next, 0));
        entry.1 = entry.1.checked_add(1).expect("too many references to instruction symbol");
        Self(entry.0)
    }
    fn finish(table: &mut Symbols) {
        table.names = vec![None; table.index.len()];
        for (name, (id, count)) in table.index.drain() { table.names[id as usize] = Some((name, count)); }
        // Drop the hashing allocation before the tree enters the worker queue.
        table.index = Default::default();
    }
    fn restore(self, table: &mut Symbols) -> Name {
        let entry = &mut table.names[self.0 as usize];
        let (name, remaining) = entry.as_mut().expect("live instruction symbol");
        if *remaining == 1 { entry.take().unwrap().0 }
        else { *remaining -= 1; name.clone() }
    }
    fn symbol_count(table: &Symbols) -> usize { table.names.len() }
    fn local_slot(&self, table: &Symbols) -> Option<u32> { table.local_slots.get(self.0 as usize).copied().flatten() }
}
impl InstructionTree<Symbol> {
    /// Resolve named local operands once per distinct symbol. This belongs to
    /// the emission copy only; its untouched input remains available on failure.
    pub fn resolve_locals(&mut self, locals: impl IntoIterator<Item = (Name, u32)>) {
        let locals: std::collections::HashMap<_,_,foldhash::fast::RandomState> = locals.into_iter().collect();
        self.names.local_slots = self.names.names.iter().map(|entry| entry.as_ref().and_then(|(name,_)| locals.get(name).copied())).collect();
    }
}
fn unwrap(list: InstructionsListWrapped) -> InstructionsList {
    match Rc::try_unwrap(list) {
        Ok(list) => list.into_inner(),
        Err(shared) => super::deep_clone_instructions(&shared.borrow()),
    }
}
impl<N: Operand> InstructionTree<N> {
    pub fn take(list: InstructionsListWrapped) -> Self { Self::from_list(unwrap(list)) }
    pub fn from_list(list: InstructionsList) -> Self {
        let mut names = N::Table::default();
        let body = OwnedBody::from_list(list, &mut names);
        N::finish(&mut names);
        Self { body, names }
    }
    /// Number of distinct symbolic operands retained by this tree.
    pub fn symbol_count(&self) -> usize { N::symbol_count(&self.names) }
    pub fn into_list(mut self) -> InstructionsList { self.body.into_list(&mut self.names) }
    pub fn into_wrapped(self) -> InstructionsListWrapped { Rc::new(RefCell::new(self.into_list())) }
}
impl<N: Operand> OwnedBody<N> {
    fn take_box(list: InstructionsListWrapped, names: &mut N::Table) -> Box<Self> { Box::new(Self::from_list(unwrap(list), names)) }
    fn unwrap_box(list: Box<Self>, names: &mut N::Table) -> InstructionsListWrapped { Rc::new(RefCell::new(list.into_list(names))) }
    fn from_list(list: InstructionsList, names: &mut N::Table) -> Self { Self(list.into_iter().map(|w|OwnedInstruction::from_instruction(w, names)).collect()) }
    fn into_list(self, names: &mut N::Table) -> InstructionsList { self.0.into_iter().map(|w|w.into_instruction(names)).collect() }
}
#[derive(Clone, Debug)]
enum OwnedInstruction<N: Operand> {
    Nop,
    Local { name: N, ty: Box<WasmType> },
    GlobalGet(N),
    GlobalSet(N),
    LocalGet(N),
    LocalSet(N),
    LocalGetSlot(u32),
    LocalSetSlot(u32),
    LocalTeeSlot(u32),
    Call(N),
    CallRef(N),
    CallIndirect { table: N, signature: N },
    I32Const(i32),
    I64Const(i64),
    F32Const(f32),
    F64Const(f64),
    F64Inf,
    F64NegInf,
    F64Nan,
    F32Floor,
    F64Floor,
    F32Trunc,
    F64Trunc,
    F32Neg,
    F64Neg,
    I32Eqz,
    I64Eqz,
    F32Eqz,
    F64Eqz,
    I32Eq,
    I64Eq,
    F32Eq,
    F64Eq,
    I32Ne,
    I64Ne,
    F32Ne,
    F64Ne,
    I32Add,
    I64Add,
    F32Add,
    F64Add,
    I32Sub,
    I64Sub,
    F32Sub,
    F64Sub,
    I32Mul,
    I64Mul,
    F32Mul,
    F64Mul,
    I32DivS,
    I64DivS,
    I32DivU,
    I64DivU,
    F32Div,
    F64Div,
    I32RemS,
    I64RemS,
    I32RemU,
    I64RemU,
    I32And,
    I64And,
    I32Or,
    I64Or,
    I32Xor,
    I64Xor,
    I32LtS,
    I64LtS,
    I32LtU,
    I64LtU,
    F32Lt,
    F64Lt,
    I32LeS,
    I64LeS,
    I32LeU,
    I64LeU,
    F32Le,
    F64Le,
    I32GeS,
    I64GeS,
    I32GeU,
    I64GeU,
    F32Ge,
    F64Ge,
    I32GtS,
    I64GtS,
    I32GtU,
    I64GtU,
    F32Gt,
    F64Gt,
    I32Shl,
    I64Shl,
    I32ShrS,
    I64ShrS,
    I32ShrU,
    I64ShrU,
    I64ExtendI32S,
    I32WrapI64,
    F64PromoteF32,
    F32DemoteF64,
    F32ConvertI32S,
    F32ConvertI32U,
    F32ConvertI64S,
    F32ConvertI64U,
    F64ConvertI32S,
    F64ConvertI32U,
    F64ConvertI64S,
    F64ConvertI64U,
    I32TruncF32S,
    I32TruncF32U,
    I32TruncF64S,
    I32TruncF64U,
    I64TruncF32S,
    I64TruncF32U,
    I64TruncF64S,
    I64TruncF64U,
    I32ReinterpretF32,
    F32ReinterpretI32,
    I64ReinterpretF64,
    F64ReinterpretI64,
    I31GetS,
    I31GetU,
    I32Store(Option<N>),
    I64Store(Option<N>),
    F32Store(Option<N>),
    F64Store(Option<N>),
    I32Store8(Option<N>),
    I32Store16(Option<N>),
    I64Store8(Option<N>),
    I64Store16(Option<N>),
    I64Store32(Option<N>),
    I32Load(Option<N>),
    I64Load(Option<N>),
    F32Load(Option<N>),
    F64Load(Option<N>),
    I32Load8S(Option<N>),
    I32Load8U(Option<N>),
    I32Load16S(Option<N>),
    I32Load16U(Option<N>),
    I64Load8S(Option<N>),
    I64Load8U(Option<N>),
    I64Load16S(Option<N>),
    I64Load16U(Option<N>),
    I64Load32S(Option<N>),
    I64Load32U(Option<N>),
    StructNew(N),
    StructGet(N, N),
    StructSet(N, N),
    ArrayNew(N),
    ArrayNewFixed(N, u16),
    ArrayLen,
    ArrayGet(N),
    ArrayGetU(N),
    ArraySet(N),
    ArrayCopy(N, N),
    ArrayFill(N),
    RefNull(WasmType),
    RefCast(WasmType),
    RefTest(WasmType),
    RefAsNonNull,
    Ref(N),
    RefFunc(N),
    Type(N),
    Return,
    ReturnCall(N),
    Block { label: N, signature: Box<Signature>, instructions: Box<OwnedBody<N>> },
    Loop { label: N, instructions: Box<OwnedBody<N>> },
    If { then: Box<OwnedBody<N>>, r#else: Option<Box<OwnedBody<N>>> },
    BrIf(N),
    Br(N),
    Empty,
    Log,
    Identifier(Box<str>),
    Drop,
    LocalTee(N),
    RefI31,
    Throw(N),
    Try { try_block: Box<OwnedBody<N>>, catches: Vec<(N, Box<OwnedBody<N>>)>, catch_all: Option<Box<OwnedBody<N>>> },
    RefEq,
}

impl<N: Operand> OwnedInstruction<N> {
    fn from_instruction(instruction: W, names: &mut N::Table) -> Self {
        match instruction {
            W::Nop => Self::Nop,
            W::Local { name, ty } => Self::Local { name: N::intern(name, names), ty: ty },
            W::GlobalGet(v0) => Self::GlobalGet(N::intern(v0, names)),
            W::GlobalSet(v0) => Self::GlobalSet(N::intern(v0, names)),
            W::LocalGet(v0) => Self::LocalGet(N::intern(v0, names)),
            W::LocalSet(v0) => Self::LocalSet(N::intern(v0, names)),
            W::LocalGetSlot(v0) => Self::LocalGetSlot(v0),
            W::LocalSetSlot(v0) => Self::LocalSetSlot(v0),
            W::LocalTeeSlot(v0) => Self::LocalTeeSlot(v0),
            W::Call(v0) => Self::Call(N::intern(v0, names)),
            W::CallRef(v0) => Self::CallRef(N::intern(v0, names)),
            W::CallIndirect { table, signature } => Self::CallIndirect { table: N::intern(table, names), signature: N::intern(signature, names) },
            W::I32Const(v0) => Self::I32Const(v0),
            W::I64Const(v0) => Self::I64Const(v0),
            W::F32Const(v0) => Self::F32Const(v0),
            W::F64Const(v0) => Self::F64Const(v0),
            W::F64Inf => Self::F64Inf,
            W::F64NegInf => Self::F64NegInf,
            W::F64Nan => Self::F64Nan,
            W::F32Floor => Self::F32Floor,
            W::F64Floor => Self::F64Floor,
            W::F32Trunc => Self::F32Trunc,
            W::F64Trunc => Self::F64Trunc,
            W::F32Neg => Self::F32Neg,
            W::F64Neg => Self::F64Neg,
            W::I32Eqz => Self::I32Eqz,
            W::I64Eqz => Self::I64Eqz,
            W::F32Eqz => Self::F32Eqz,
            W::F64Eqz => Self::F64Eqz,
            W::I32Eq => Self::I32Eq,
            W::I64Eq => Self::I64Eq,
            W::F32Eq => Self::F32Eq,
            W::F64Eq => Self::F64Eq,
            W::I32Ne => Self::I32Ne,
            W::I64Ne => Self::I64Ne,
            W::F32Ne => Self::F32Ne,
            W::F64Ne => Self::F64Ne,
            W::I32Add => Self::I32Add,
            W::I64Add => Self::I64Add,
            W::F32Add => Self::F32Add,
            W::F64Add => Self::F64Add,
            W::I32Sub => Self::I32Sub,
            W::I64Sub => Self::I64Sub,
            W::F32Sub => Self::F32Sub,
            W::F64Sub => Self::F64Sub,
            W::I32Mul => Self::I32Mul,
            W::I64Mul => Self::I64Mul,
            W::F32Mul => Self::F32Mul,
            W::F64Mul => Self::F64Mul,
            W::I32DivS => Self::I32DivS,
            W::I64DivS => Self::I64DivS,
            W::I32DivU => Self::I32DivU,
            W::I64DivU => Self::I64DivU,
            W::F32Div => Self::F32Div,
            W::F64Div => Self::F64Div,
            W::I32RemS => Self::I32RemS,
            W::I64RemS => Self::I64RemS,
            W::I32RemU => Self::I32RemU,
            W::I64RemU => Self::I64RemU,
            W::I32And => Self::I32And,
            W::I64And => Self::I64And,
            W::I32Or => Self::I32Or,
            W::I64Or => Self::I64Or,
            W::I32Xor => Self::I32Xor,
            W::I64Xor => Self::I64Xor,
            W::I32LtS => Self::I32LtS,
            W::I64LtS => Self::I64LtS,
            W::I32LtU => Self::I32LtU,
            W::I64LtU => Self::I64LtU,
            W::F32Lt => Self::F32Lt,
            W::F64Lt => Self::F64Lt,
            W::I32LeS => Self::I32LeS,
            W::I64LeS => Self::I64LeS,
            W::I32LeU => Self::I32LeU,
            W::I64LeU => Self::I64LeU,
            W::F32Le => Self::F32Le,
            W::F64Le => Self::F64Le,
            W::I32GeS => Self::I32GeS,
            W::I64GeS => Self::I64GeS,
            W::I32GeU => Self::I32GeU,
            W::I64GeU => Self::I64GeU,
            W::F32Ge => Self::F32Ge,
            W::F64Ge => Self::F64Ge,
            W::I32GtS => Self::I32GtS,
            W::I64GtS => Self::I64GtS,
            W::I32GtU => Self::I32GtU,
            W::I64GtU => Self::I64GtU,
            W::F32Gt => Self::F32Gt,
            W::F64Gt => Self::F64Gt,
            W::I32Shl => Self::I32Shl,
            W::I64Shl => Self::I64Shl,
            W::I32ShrS => Self::I32ShrS,
            W::I64ShrS => Self::I64ShrS,
            W::I32ShrU => Self::I32ShrU,
            W::I64ShrU => Self::I64ShrU,
            W::I64ExtendI32S => Self::I64ExtendI32S,
            W::I32WrapI64 => Self::I32WrapI64,
            W::F64PromoteF32 => Self::F64PromoteF32,
            W::F32DemoteF64 => Self::F32DemoteF64,
            W::F32ConvertI32S => Self::F32ConvertI32S,
            W::F32ConvertI32U => Self::F32ConvertI32U,
            W::F32ConvertI64S => Self::F32ConvertI64S,
            W::F32ConvertI64U => Self::F32ConvertI64U,
            W::F64ConvertI32S => Self::F64ConvertI32S,
            W::F64ConvertI32U => Self::F64ConvertI32U,
            W::F64ConvertI64S => Self::F64ConvertI64S,
            W::F64ConvertI64U => Self::F64ConvertI64U,
            W::I32TruncF32S => Self::I32TruncF32S,
            W::I32TruncF32U => Self::I32TruncF32U,
            W::I32TruncF64S => Self::I32TruncF64S,
            W::I32TruncF64U => Self::I32TruncF64U,
            W::I64TruncF32S => Self::I64TruncF32S,
            W::I64TruncF32U => Self::I64TruncF32U,
            W::I64TruncF64S => Self::I64TruncF64S,
            W::I64TruncF64U => Self::I64TruncF64U,
            W::I32ReinterpretF32 => Self::I32ReinterpretF32,
            W::F32ReinterpretI32 => Self::F32ReinterpretI32,
            W::I64ReinterpretF64 => Self::I64ReinterpretF64,
            W::F64ReinterpretI64 => Self::F64ReinterpretI64,
            W::I31GetS => Self::I31GetS,
            W::I31GetU => Self::I31GetU,
            W::I32Store(v0) => Self::I32Store(v0.map(|name| N::intern(name, names))),
            W::I64Store(v0) => Self::I64Store(v0.map(|name| N::intern(name, names))),
            W::F32Store(v0) => Self::F32Store(v0.map(|name| N::intern(name, names))),
            W::F64Store(v0) => Self::F64Store(v0.map(|name| N::intern(name, names))),
            W::I32Store8(v0) => Self::I32Store8(v0.map(|name| N::intern(name, names))),
            W::I32Store16(v0) => Self::I32Store16(v0.map(|name| N::intern(name, names))),
            W::I64Store8(v0) => Self::I64Store8(v0.map(|name| N::intern(name, names))),
            W::I64Store16(v0) => Self::I64Store16(v0.map(|name| N::intern(name, names))),
            W::I64Store32(v0) => Self::I64Store32(v0.map(|name| N::intern(name, names))),
            W::I32Load(v0) => Self::I32Load(v0.map(|name| N::intern(name, names))),
            W::I64Load(v0) => Self::I64Load(v0.map(|name| N::intern(name, names))),
            W::F32Load(v0) => Self::F32Load(v0.map(|name| N::intern(name, names))),
            W::F64Load(v0) => Self::F64Load(v0.map(|name| N::intern(name, names))),
            W::I32Load8S(v0) => Self::I32Load8S(v0.map(|name| N::intern(name, names))),
            W::I32Load8U(v0) => Self::I32Load8U(v0.map(|name| N::intern(name, names))),
            W::I32Load16S(v0) => Self::I32Load16S(v0.map(|name| N::intern(name, names))),
            W::I32Load16U(v0) => Self::I32Load16U(v0.map(|name| N::intern(name, names))),
            W::I64Load8S(v0) => Self::I64Load8S(v0.map(|name| N::intern(name, names))),
            W::I64Load8U(v0) => Self::I64Load8U(v0.map(|name| N::intern(name, names))),
            W::I64Load16S(v0) => Self::I64Load16S(v0.map(|name| N::intern(name, names))),
            W::I64Load16U(v0) => Self::I64Load16U(v0.map(|name| N::intern(name, names))),
            W::I64Load32S(v0) => Self::I64Load32S(v0.map(|name| N::intern(name, names))),
            W::I64Load32U(v0) => Self::I64Load32U(v0.map(|name| N::intern(name, names))),
            W::StructNew(v0) => Self::StructNew(N::intern(v0, names)),
            W::StructGet(v0, v1) => Self::StructGet(N::intern(v0, names), N::intern(v1, names)),
            W::StructSet(v0, v1) => Self::StructSet(N::intern(v0, names), N::intern(v1, names)),
            W::ArrayNew(v0) => Self::ArrayNew(N::intern(v0, names)),
            W::ArrayNewFixed(v0, v1) => Self::ArrayNewFixed(N::intern(v0, names), v1),
            W::ArrayLen => Self::ArrayLen,
            W::ArrayGet(v0) => Self::ArrayGet(N::intern(v0, names)),
            W::ArrayGetU(v0) => Self::ArrayGetU(N::intern(v0, names)),
            W::ArraySet(v0) => Self::ArraySet(N::intern(v0, names)),
            W::ArrayCopy(v0, v1) => Self::ArrayCopy(N::intern(v0, names), N::intern(v1, names)),
            W::ArrayFill(v0) => Self::ArrayFill(N::intern(v0, names)),
            W::RefNull(v0) => Self::RefNull(v0),
            W::RefCast(v0) => Self::RefCast(v0),
            W::RefTest(v0) => Self::RefTest(v0),
            W::RefAsNonNull => Self::RefAsNonNull,
            W::Ref(v0) => Self::Ref(N::intern(v0, names)),
            W::RefFunc(v0) => Self::RefFunc(N::intern(v0, names)),
            W::Type(v0) => Self::Type(N::intern(v0, names)),
            W::Return => Self::Return,
            W::ReturnCall(v0) => Self::ReturnCall(N::intern(v0, names)),
            W::Block { label, signature, instructions } => Self::Block { label: N::intern(label, names), signature: signature, instructions: OwnedBody::take_box(instructions, names) },
            W::Loop { label, instructions } => Self::Loop { label: N::intern(label, names), instructions: OwnedBody::take_box(instructions, names) },
            W::If { then, r#else } => Self::If { then: OwnedBody::take_box(then, names), r#else: r#else.map(|body| OwnedBody::take_box(body, names)) },
            W::BrIf(v0) => Self::BrIf(N::intern(v0, names)),
            W::Br(v0) => Self::Br(N::intern(v0, names)),
            W::Empty => Self::Empty,
            W::Log => Self::Log,
            W::Identifier(v0) => Self::Identifier(v0.into_boxed_str()),
            W::Drop => Self::Drop,
            W::LocalTee(v0) => Self::LocalTee(N::intern(v0, names)),
            W::RefI31 => Self::RefI31,
            W::Throw(v0) => Self::Throw(N::intern(v0, names)),
            W::Try { try_block, catches, catch_all } => Self::Try { try_block: OwnedBody::take_box(try_block, names), catches: catches.into_iter().map(|(tag, list)| (N::intern(tag, names), OwnedBody::take_box(list, names))).collect(), catch_all: catch_all.map(|body| OwnedBody::take_box(body, names)) },
            W::RefEq => Self::RefEq,
        }
    }
    fn into_instruction(self, names: &mut N::Table) -> W {
        match self {
            Self::Nop => W::Nop,
            Self::Local { name, ty } => W::Local { name: N::restore(name, names), ty: ty },
            Self::GlobalGet(v0) => W::GlobalGet(N::restore(v0, names)),
            Self::GlobalSet(v0) => W::GlobalSet(N::restore(v0, names)),
            Self::LocalGet(v0) => match v0.local_slot(names) {
                Some(slot) => W::LocalGetSlot(slot),
                None => W::LocalGet(N::restore(v0, names)),
            },
            Self::LocalGetSlot(v0) => W::LocalGetSlot(v0),
            Self::LocalSetSlot(v0) => W::LocalSetSlot(v0),
            Self::LocalTeeSlot(v0) => W::LocalTeeSlot(v0),
            Self::LocalSet(v0) => match v0.local_slot(names) {
                Some(slot) => W::LocalSetSlot(slot),
                None => W::LocalSet(N::restore(v0, names)),
            },
            Self::Call(v0) => W::Call(N::restore(v0, names)),
            Self::CallRef(v0) => W::CallRef(N::restore(v0, names)),
            Self::CallIndirect { table, signature } => W::CallIndirect { table: N::restore(table, names), signature: N::restore(signature, names) },
            Self::I32Const(v0) => W::I32Const(v0),
            Self::I64Const(v0) => W::I64Const(v0),
            Self::F32Const(v0) => W::F32Const(v0),
            Self::F64Const(v0) => W::F64Const(v0),
            Self::F64Inf => W::F64Inf,
            Self::F64NegInf => W::F64NegInf,
            Self::F64Nan => W::F64Nan,
            Self::F32Floor => W::F32Floor,
            Self::F64Floor => W::F64Floor,
            Self::F32Trunc => W::F32Trunc,
            Self::F64Trunc => W::F64Trunc,
            Self::F32Neg => W::F32Neg,
            Self::F64Neg => W::F64Neg,
            Self::I32Eqz => W::I32Eqz,
            Self::I64Eqz => W::I64Eqz,
            Self::F32Eqz => W::F32Eqz,
            Self::F64Eqz => W::F64Eqz,
            Self::I32Eq => W::I32Eq,
            Self::I64Eq => W::I64Eq,
            Self::F32Eq => W::F32Eq,
            Self::F64Eq => W::F64Eq,
            Self::I32Ne => W::I32Ne,
            Self::I64Ne => W::I64Ne,
            Self::F32Ne => W::F32Ne,
            Self::F64Ne => W::F64Ne,
            Self::I32Add => W::I32Add,
            Self::I64Add => W::I64Add,
            Self::F32Add => W::F32Add,
            Self::F64Add => W::F64Add,
            Self::I32Sub => W::I32Sub,
            Self::I64Sub => W::I64Sub,
            Self::F32Sub => W::F32Sub,
            Self::F64Sub => W::F64Sub,
            Self::I32Mul => W::I32Mul,
            Self::I64Mul => W::I64Mul,
            Self::F32Mul => W::F32Mul,
            Self::F64Mul => W::F64Mul,
            Self::I32DivS => W::I32DivS,
            Self::I64DivS => W::I64DivS,
            Self::I32DivU => W::I32DivU,
            Self::I64DivU => W::I64DivU,
            Self::F32Div => W::F32Div,
            Self::F64Div => W::F64Div,
            Self::I32RemS => W::I32RemS,
            Self::I64RemS => W::I64RemS,
            Self::I32RemU => W::I32RemU,
            Self::I64RemU => W::I64RemU,
            Self::I32And => W::I32And,
            Self::I64And => W::I64And,
            Self::I32Or => W::I32Or,
            Self::I64Or => W::I64Or,
            Self::I32Xor => W::I32Xor,
            Self::I64Xor => W::I64Xor,
            Self::I32LtS => W::I32LtS,
            Self::I64LtS => W::I64LtS,
            Self::I32LtU => W::I32LtU,
            Self::I64LtU => W::I64LtU,
            Self::F32Lt => W::F32Lt,
            Self::F64Lt => W::F64Lt,
            Self::I32LeS => W::I32LeS,
            Self::I64LeS => W::I64LeS,
            Self::I32LeU => W::I32LeU,
            Self::I64LeU => W::I64LeU,
            Self::F32Le => W::F32Le,
            Self::F64Le => W::F64Le,
            Self::I32GeS => W::I32GeS,
            Self::I64GeS => W::I64GeS,
            Self::I32GeU => W::I32GeU,
            Self::I64GeU => W::I64GeU,
            Self::F32Ge => W::F32Ge,
            Self::F64Ge => W::F64Ge,
            Self::I32GtS => W::I32GtS,
            Self::I64GtS => W::I64GtS,
            Self::I32GtU => W::I32GtU,
            Self::I64GtU => W::I64GtU,
            Self::F32Gt => W::F32Gt,
            Self::F64Gt => W::F64Gt,
            Self::I32Shl => W::I32Shl,
            Self::I64Shl => W::I64Shl,
            Self::I32ShrS => W::I32ShrS,
            Self::I64ShrS => W::I64ShrS,
            Self::I32ShrU => W::I32ShrU,
            Self::I64ShrU => W::I64ShrU,
            Self::I64ExtendI32S => W::I64ExtendI32S,
            Self::I32WrapI64 => W::I32WrapI64,
            Self::F64PromoteF32 => W::F64PromoteF32,
            Self::F32DemoteF64 => W::F32DemoteF64,
            Self::F32ConvertI32S => W::F32ConvertI32S,
            Self::F32ConvertI32U => W::F32ConvertI32U,
            Self::F32ConvertI64S => W::F32ConvertI64S,
            Self::F32ConvertI64U => W::F32ConvertI64U,
            Self::F64ConvertI32S => W::F64ConvertI32S,
            Self::F64ConvertI32U => W::F64ConvertI32U,
            Self::F64ConvertI64S => W::F64ConvertI64S,
            Self::F64ConvertI64U => W::F64ConvertI64U,
            Self::I32TruncF32S => W::I32TruncF32S,
            Self::I32TruncF32U => W::I32TruncF32U,
            Self::I32TruncF64S => W::I32TruncF64S,
            Self::I32TruncF64U => W::I32TruncF64U,
            Self::I64TruncF32S => W::I64TruncF32S,
            Self::I64TruncF32U => W::I64TruncF32U,
            Self::I64TruncF64S => W::I64TruncF64S,
            Self::I64TruncF64U => W::I64TruncF64U,
            Self::I32ReinterpretF32 => W::I32ReinterpretF32,
            Self::F32ReinterpretI32 => W::F32ReinterpretI32,
            Self::I64ReinterpretF64 => W::I64ReinterpretF64,
            Self::F64ReinterpretI64 => W::F64ReinterpretI64,
            Self::I31GetS => W::I31GetS,
            Self::I31GetU => W::I31GetU,
            Self::I32Store(v0) => W::I32Store(v0.map(|name| N::restore(name, names))),
            Self::I64Store(v0) => W::I64Store(v0.map(|name| N::restore(name, names))),
            Self::F32Store(v0) => W::F32Store(v0.map(|name| N::restore(name, names))),
            Self::F64Store(v0) => W::F64Store(v0.map(|name| N::restore(name, names))),
            Self::I32Store8(v0) => W::I32Store8(v0.map(|name| N::restore(name, names))),
            Self::I32Store16(v0) => W::I32Store16(v0.map(|name| N::restore(name, names))),
            Self::I64Store8(v0) => W::I64Store8(v0.map(|name| N::restore(name, names))),
            Self::I64Store16(v0) => W::I64Store16(v0.map(|name| N::restore(name, names))),
            Self::I64Store32(v0) => W::I64Store32(v0.map(|name| N::restore(name, names))),
            Self::I32Load(v0) => W::I32Load(v0.map(|name| N::restore(name, names))),
            Self::I64Load(v0) => W::I64Load(v0.map(|name| N::restore(name, names))),
            Self::F32Load(v0) => W::F32Load(v0.map(|name| N::restore(name, names))),
            Self::F64Load(v0) => W::F64Load(v0.map(|name| N::restore(name, names))),
            Self::I32Load8S(v0) => W::I32Load8S(v0.map(|name| N::restore(name, names))),
            Self::I32Load8U(v0) => W::I32Load8U(v0.map(|name| N::restore(name, names))),
            Self::I32Load16S(v0) => W::I32Load16S(v0.map(|name| N::restore(name, names))),
            Self::I32Load16U(v0) => W::I32Load16U(v0.map(|name| N::restore(name, names))),
            Self::I64Load8S(v0) => W::I64Load8S(v0.map(|name| N::restore(name, names))),
            Self::I64Load8U(v0) => W::I64Load8U(v0.map(|name| N::restore(name, names))),
            Self::I64Load16S(v0) => W::I64Load16S(v0.map(|name| N::restore(name, names))),
            Self::I64Load16U(v0) => W::I64Load16U(v0.map(|name| N::restore(name, names))),
            Self::I64Load32S(v0) => W::I64Load32S(v0.map(|name| N::restore(name, names))),
            Self::I64Load32U(v0) => W::I64Load32U(v0.map(|name| N::restore(name, names))),
            Self::StructNew(v0) => W::StructNew(N::restore(v0, names)),
            Self::StructGet(v0, v1) => W::StructGet(N::restore(v0, names), N::restore(v1, names)),
            Self::StructSet(v0, v1) => W::StructSet(N::restore(v0, names), N::restore(v1, names)),
            Self::ArrayNew(v0) => W::ArrayNew(N::restore(v0, names)),
            Self::ArrayNewFixed(v0, v1) => W::ArrayNewFixed(N::restore(v0, names), v1),
            Self::ArrayLen => W::ArrayLen,
            Self::ArrayGet(v0) => W::ArrayGet(N::restore(v0, names)),
            Self::ArrayGetU(v0) => W::ArrayGetU(N::restore(v0, names)),
            Self::ArraySet(v0) => W::ArraySet(N::restore(v0, names)),
            Self::ArrayCopy(v0, v1) => W::ArrayCopy(N::restore(v0, names), N::restore(v1, names)),
            Self::ArrayFill(v0) => W::ArrayFill(N::restore(v0, names)),
            Self::RefNull(v0) => W::RefNull(v0),
            Self::RefCast(v0) => W::RefCast(v0),
            Self::RefTest(v0) => W::RefTest(v0),
            Self::RefAsNonNull => W::RefAsNonNull,
            Self::Ref(v0) => W::Ref(N::restore(v0, names)),
            Self::RefFunc(v0) => W::RefFunc(N::restore(v0, names)),
            Self::Type(v0) => W::Type(N::restore(v0, names)),
            Self::Return => W::Return,
            Self::ReturnCall(v0) => W::ReturnCall(N::restore(v0, names)),
            Self::Block { label, signature, instructions } => W::Block { label: N::restore(label, names), signature: signature, instructions: OwnedBody::unwrap_box(instructions, names) },
            Self::Loop { label, instructions } => W::Loop { label: N::restore(label, names), instructions: OwnedBody::unwrap_box(instructions, names) },
            Self::If { then, r#else } => W::If { then: OwnedBody::unwrap_box(then, names), r#else: r#else.map(|body| OwnedBody::unwrap_box(body, names)) },
            Self::BrIf(v0) => W::BrIf(N::restore(v0, names)),
            Self::Br(v0) => W::Br(N::restore(v0, names)),
            Self::Empty => W::Empty,
            Self::Log => W::Log,
            Self::Identifier(v0) => W::Identifier(v0.into_string()),
            Self::Drop => W::Drop,
            Self::LocalTee(v0) => match v0.local_slot(names) {
                Some(slot) => W::LocalTeeSlot(slot),
                None => W::LocalTee(N::restore(v0, names)),
            },
            Self::RefI31 => W::RefI31,
            Self::Throw(v0) => W::Throw(N::restore(v0, names)),
            Self::Try { try_block, catches, catch_all } => W::Try { try_block: OwnedBody::unwrap_box(try_block, names), catches: catches.into_iter().map(|(tag, list)| (N::restore(tag, names), OwnedBody::unwrap_box(list, names))).collect(), catch_all: catch_all.map(|body| OwnedBody::unwrap_box(body, names)) },
            Self::RefEq => W::RefEq,
        }
    }
}

const _: () = assert!(std::mem::size_of::<OwnedInstruction<Name>>() <= 56);
const _: () = assert!(std::mem::size_of::<OwnedInstruction<Symbol>>() <= 48);

/// A function detached from the module for a local compiler pass. Signatures
/// stay in the source module while locals and the instruction tree move.
#[derive(Clone)]
pub struct OwnedFunction {
    pub name: Name,
    params: Vec<(Option<Name>, WasmType)>,
    results: Vec<WasmType>,
    locals: super::Locals,
    counters: std::collections::HashMap<Name, u32>,
    body: OwnedInstructions,
}
impl OwnedFunction {
    pub fn take(function: &mut super::WatFunction) -> Self {
        Self { name: function.name.clone(), params: function.params.clone(), results: function.results.clone(),
            locals: std::mem::take(&mut function.locals), counters: std::mem::take(&mut function.locals_counters),
            body: OwnedInstructions::take(std::mem::replace(&mut function.body, Rc::new(RefCell::new(Vec::new())))) }
    }
    pub fn into_function(self) -> super::WatFunction {
        super::WatFunction { name: self.name, params: self.params, results: self.results,
            locals: self.locals, locals_counters: self.counters, body: self.body.into_wrapped() }
    }
}

/// A compiler tree with exclusive ownership of every Rc allocation. Unlike
/// `OwnedInstructions`, this preserves the representation while moving it.
/// Sharing is detached at the boundary, including Weak handles. The worker
/// releases this wrapper before inspecting the tree and rechecks ownership
/// before returning it; ordinary Rc trees remain neither Send nor Sync.
pub struct ExclusiveInstructions(InstructionsListWrapped);

// SAFETY: constructors recursively establish strong_count == 1 and weak_count
// == 0 for every Rc in the instruction graph. No reference to those allocations
// remains outside this wrapper, so their non-atomic counts and RefCells are
// accessed on only one thread at a time. All other instruction operands are
// owned Send values (strings, WasmType/Signature, numbers). Do not add an Rc or
// another non-Send operand to WatInstruction without updating this boundary.
// This type intentionally does not implement Clone, Deref, or Sync.
unsafe impl Send for ExclusiveInstructions {}

fn send_operand<T: Send>(_: &T) {}

fn make_exclusive(list: &mut InstructionsListWrapped) {
    if Rc::get_mut(list).is_none() {
        // Deep cloning makes fresh allocations even for aliases inside the
        // same tree. A Weak reference also prevents get_mut from succeeding.
        let detached = super::deep_clone_instructions(&list.borrow());
        *list = Rc::new(RefCell::new(detached));
        return;
    }
    for instruction in Rc::get_mut(list).unwrap().get_mut() {
        match instruction {
            W::Block { label, signature, instructions } => {
                send_operand(label); send_operand(signature); make_exclusive(instructions);
            }
            W::Loop { label, instructions } => { send_operand(label); make_exclusive(instructions); }
            W::If { then, r#else } => {
                make_exclusive(then);
                if let Some(body) = r#else { make_exclusive(body); }
            }
            W::Try { try_block, catches, catch_all } => {
                make_exclusive(try_block);
                for (tag, body) in catches { send_operand(tag); make_exclusive(body); }
                if let Some(body) = catch_all { make_exclusive(body); }
            }
            W::Local { name, ty } => { send_operand(name); send_operand(ty); }
            W::GlobalGet(v0) => { send_operand(v0); }
            W::GlobalSet(v0) => { send_operand(v0); }
            W::LocalGet(v0) => { send_operand(v0); }
            W::LocalSet(v0) => { send_operand(v0); }
            W::LocalGetSlot(v0) => { send_operand(v0); }
            W::LocalSetSlot(v0) => { send_operand(v0); }
            W::LocalTeeSlot(v0) => { send_operand(v0); }
            W::Call(v0) => { send_operand(v0); }
            W::CallRef(v0) => { send_operand(v0); }
            W::CallIndirect { table, signature } => { send_operand(table); send_operand(signature); }
            W::I32Const(v0) => { send_operand(v0); }
            W::I64Const(v0) => { send_operand(v0); }
            W::F32Const(v0) => { send_operand(v0); }
            W::F64Const(v0) => { send_operand(v0); }
            W::I32Store(v0) => { send_operand(v0); }
            W::I64Store(v0) => { send_operand(v0); }
            W::F32Store(v0) => { send_operand(v0); }
            W::F64Store(v0) => { send_operand(v0); }
            W::I32Store8(v0) => { send_operand(v0); }
            W::I32Store16(v0) => { send_operand(v0); }
            W::I64Store8(v0) => { send_operand(v0); }
            W::I64Store16(v0) => { send_operand(v0); }
            W::I64Store32(v0) => { send_operand(v0); }
            W::I32Load(v0) => { send_operand(v0); }
            W::I64Load(v0) => { send_operand(v0); }
            W::F32Load(v0) => { send_operand(v0); }
            W::F64Load(v0) => { send_operand(v0); }
            W::I32Load8S(v0) => { send_operand(v0); }
            W::I32Load8U(v0) => { send_operand(v0); }
            W::I32Load16S(v0) => { send_operand(v0); }
            W::I32Load16U(v0) => { send_operand(v0); }
            W::I64Load8S(v0) => { send_operand(v0); }
            W::I64Load8U(v0) => { send_operand(v0); }
            W::I64Load16S(v0) => { send_operand(v0); }
            W::I64Load16U(v0) => { send_operand(v0); }
            W::I64Load32S(v0) => { send_operand(v0); }
            W::I64Load32U(v0) => { send_operand(v0); }
            W::StructNew(v0) => { send_operand(v0); }
            W::StructGet(v0, v1) => { send_operand(v0); send_operand(v1); }
            W::StructSet(v0, v1) => { send_operand(v0); send_operand(v1); }
            W::ArrayNew(v0) => { send_operand(v0); }
            W::ArrayNewFixed(v0, v1) => { send_operand(v0); send_operand(v1); }
            W::ArrayGet(v0) => { send_operand(v0); }
            W::ArrayGetU(v0) => { send_operand(v0); }
            W::ArraySet(v0) => { send_operand(v0); }
            W::ArrayCopy(v0, v1) => { send_operand(v0); send_operand(v1); }
            W::ArrayFill(v0) => { send_operand(v0); }
            W::RefNull(v0) => { send_operand(v0); }
            W::RefCast(v0) => { send_operand(v0); }
            W::RefTest(v0) => { send_operand(v0); }
            W::Ref(v0) => { send_operand(v0); }
            W::RefFunc(v0) => { send_operand(v0); }
            W::Type(v0) => { send_operand(v0); }
            W::ReturnCall(v0) => { send_operand(v0); }
            W::BrIf(v0) => { send_operand(v0); }
            W::Br(v0) => { send_operand(v0); }
            W::Identifier(v0) => { send_operand(v0); }
            W::LocalTee(v0) => { send_operand(v0); }
            W::Throw(v0) => { send_operand(v0); }
            W::Nop | W::F64Inf | W::F64NegInf | W::F64Nan | W::F32Floor
            | W::F64Floor | W::F32Trunc | W::F64Trunc | W::F32Neg | W::F64Neg
            | W::I32Eqz | W::I64Eqz | W::F32Eqz | W::F64Eqz | W::I32Eq
            | W::I64Eq | W::F32Eq | W::F64Eq | W::I32Ne | W::I64Ne
            | W::F32Ne | W::F64Ne | W::I32Add | W::I64Add | W::F32Add
            | W::F64Add | W::I32Sub | W::I64Sub | W::F32Sub | W::F64Sub
            | W::I32Mul | W::I64Mul | W::F32Mul | W::F64Mul | W::I32DivS
            | W::I64DivS | W::I32DivU | W::I64DivU | W::F32Div | W::F64Div
            | W::I32RemS | W::I64RemS | W::I32RemU | W::I64RemU | W::I32And
            | W::I64And | W::I32Or | W::I64Or | W::I32Xor | W::I64Xor
            | W::I32LtS | W::I64LtS | W::I32LtU | W::I64LtU | W::F32Lt
            | W::F64Lt | W::I32LeS | W::I64LeS | W::I32LeU | W::I64LeU
            | W::F32Le | W::F64Le | W::I32GeS | W::I64GeS | W::I32GeU
            | W::I64GeU | W::F32Ge | W::F64Ge | W::I32GtS | W::I64GtS
            | W::I32GtU | W::I64GtU | W::F32Gt | W::F64Gt | W::I32Shl
            | W::I64Shl | W::I32ShrS | W::I64ShrS | W::I32ShrU | W::I64ShrU
            | W::I64ExtendI32S | W::I32WrapI64 | W::F64PromoteF32 | W::F32DemoteF64 | W::F32ConvertI32S
            | W::F32ConvertI32U | W::F32ConvertI64S | W::F32ConvertI64U | W::F64ConvertI32S | W::F64ConvertI32U
            | W::F64ConvertI64S | W::F64ConvertI64U | W::I32TruncF32S | W::I32TruncF32U | W::I32TruncF64S
            | W::I32TruncF64U | W::I64TruncF32S | W::I64TruncF32U | W::I64TruncF64S | W::I64TruncF64U
            | W::I32ReinterpretF32 | W::F32ReinterpretI32 | W::I64ReinterpretF64 | W::F64ReinterpretI64 | W::I31GetS
            | W::I31GetU | W::ArrayLen | W::RefAsNonNull | W::Return | W::Empty
            | W::Log | W::Drop | W::RefI31 | W::RefEq => {}
        }
    }
}
impl ExclusiveInstructions {
    pub fn take(mut list: InstructionsListWrapped) -> Self {
        make_exclusive(&mut list);
        Self(list)
    }
    pub fn from_list(list: InstructionsList) -> Self { Self::take(Rc::new(RefCell::new(list))) }
    pub fn into_wrapped(self) -> InstructionsListWrapped { self.0 }
    pub fn into_list(self) -> InstructionsList { Rc::try_unwrap(self.0).expect("exclusive compiler tree").into_inner() }
}

/// A function whose sole non-Send member has been checked by
/// ExclusiveInstructions. All other fields are owned Send metadata.
pub struct ExclusiveFunction {
    header: FunctionHeader,
    body: ExclusiveInstructions,
}
struct FunctionHeader {
    name: Name,
    params: Vec<(Option<Name>, WasmType)>,
    results: Vec<WasmType>,
    locals: super::Locals,
    counters: std::collections::HashMap<Name, u32>,
}
impl ExclusiveFunction {
    pub fn take(function: &mut super::WatFunction) -> Self {
        Self {
            header: FunctionHeader { name: function.name.clone(), params: function.params.clone(), results: function.results.clone(),
                locals: std::mem::take(&mut function.locals), counters: std::mem::take(&mut function.locals_counters) },
            body: ExclusiveInstructions::take(std::mem::replace(&mut function.body, Rc::new(RefCell::new(Vec::new())))),
        }
    }
    pub fn into_function(self) -> super::WatFunction {
        let header = self.header;
        super::WatFunction { name: header.name, params: header.params, results: header.results,
            locals: header.locals, locals_counters: header.counters, body: self.body.into_wrapped() }
    }
    pub fn name(&self) -> &str { &self.header.name }
}
