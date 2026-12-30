pub mod owned;
pub mod dsl;
mod name;
mod shared;
mod overlay;
pub use overlay::OverlayMap;
pub type Globals = OverlayMap<Global>;
mod runtime_view;
pub use runtime_view::RuntimeView;
mod relocations;
pub use relocations::DataRelocations;
pub use shared::Shared;
pub use name::{Name, NameText};
use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt::{self, Formatter, Write as _};
use std::rc::Rc;
use std::str::FromStr;

pub use indexmap::IndexMap;
/// A function's locals by name, in declaration order. Looked up for every
/// local an instruction names, so hashed with foldhash rather than SipHash
/// (the order is the insertion order either way).
pub type Locals = IndexMap<Name, WasmType, foldhash::fast::RandomState>;
use slotmap::SlotMap;

slotmap::new_key_type! {
    pub struct FunctionKey;
}

pub type InstructionsList = Vec<WatInstruction>;
pub type InstructionsListWrapped = Rc<RefCell<InstructionsList>>;

thread_local! {
    static BODY_FILTER: std::cell::Cell<Option<fn(&str) -> bool>> = const { std::cell::Cell::new(None) };
}

/// Run `build` with `wasm!`-generated functions getting their locals and
/// bodies only when `keep` accepts their name; the others keep their
/// signatures with empty bodies. For callers that need a module's
/// interface rather than its code.
pub fn with_body_filter<T>(keep: fn(&str) -> bool, build: impl FnOnce() -> T) -> T {
    struct Reset(Option<fn(&str) -> bool>);
    impl Drop for Reset {
        fn drop(&mut self) {
            BODY_FILTER.with(|filter| filter.set(self.0));
        }
    }
    let _reset = Reset(BODY_FILTER.with(|filter| filter.replace(Some(keep))));
    build()
}

/// Whether a `wasm!`-generated function gets its body (`with_body_filter`).
#[doc(hidden)]
pub fn keep_body(name: &str) -> bool {
    BODY_FILTER.with(|filter| filter.get().is_none_or(|keep| keep(name)))
}

/// Data contents' offsets (`WatModule::data_offsets`). The keys can be long
/// (a large literal's JSON text, megabytes), and every lookup hashes them, so
/// they use foldhash, which reads eight bytes a step, instead of SipHash.
pub type DataOffsets = HashMap<Vec<u8>, usize, foldhash::fast::RandomState>;

/// Immutable canonical data stored without one owned byte vector per key.
pub trait SharedDataLookup: std::fmt::Debug + Send + Sync {
    fn offset(&self, content: &[u8]) -> Option<usize>;
}
impl SharedDataLookup for DataOffsets {
    fn offset(&self, content: &[u8]) -> Option<usize> { self.get(content).copied() }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Nullable {
    True,
    False,
}

impl fmt::Display for Nullable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Nullable::True => write!(f, "null"),
            Nullable::False => write!(f, ""),
        }
    }
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub struct StructField {
    pub name: Option<Name>,
    pub ty: WasmType,
    pub mutable: bool,
}

impl fmt::Display for StructField {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut name = self.name.clone().unwrap_or_default();
        let ty = if self.mutable {
            format!("(mut {})", self.ty)
        } else {
            format!("{}", self.ty)
        };
        // TODO: it would be nice to actually fix it downstream
        if !name.starts_with("$") {
            name = format!("${name}").into();
        }
        write!(f, "(field {name} {ty})")
    }
}

#[derive(Debug, Clone, Eq, PartialEq, Default)]
pub struct Signature {
    pub params: Vec<(Option<Name>, WasmType)>,
    pub result: Option<WasmType>,
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub enum WasmType {
    I32,
    I64,
    F32,
    F64,
    I8,
    I16,
    I31Ref,
    Anyref,
    NullRef,
    Ref(Name, Nullable),
    Array {
        mutable: bool,
        ty: Box<WasmType>,
    },
    Struct(Vec<StructField>),
    Func {
        name: Option<Name>,
        signature: Box<Signature>,
    },
    Tag {
        name: Name,
        signature: Box<Signature>,
    },
    /// An import result list. Never a local, parameter or field type.
    Results(Box<[WasmType]>),
}

impl WasmType {
    pub fn is_numeric(&self) -> bool {
        use WasmType::*;
        matches!(self, I32 | I64 | F32 | I8 | I16 | I31Ref)
    }

    pub fn r#ref(name: impl Into<Name>) -> Self {
        Self::Ref(name.into(), Nullable::False)
    }

    pub fn ref_null(name: impl Into<Name>) -> Self {
        Self::Ref(name.into(), Nullable::True)
    }

    pub fn compatible_numeric_types(left: &Self, right: &Self) -> bool {
        use WasmType::*;
        matches!(
            (left, right),
            (I32, I32)
                | (I32, I64)
                | (I32, I8)
                | (I32, I31Ref)
                | (I64, I32)
                | (I64, I64)
                | (I64, I8)
                | (I64, I31Ref)
                | (I8, I32)
                | (I8, I64)
                | (I8, I8)
                | (I8, I31Ref)
                | (I31Ref, I32)
                | (I31Ref, I64)
                | (I31Ref, I8)
                | (I31Ref, I31Ref)
                | (F32, F32)
                | (F32, F64)
                | (F64, F32)
                | (F64, F64)
        )
    }

    pub fn broader_numeric_type(left: &Self, right: &Self) -> Self {
        use WasmType::*;
        match (left, right) {
            (I32, I32) => I32,
            (I32, I64) => I64,
            (I32, I8) => I32,
            (I32, I31Ref) => I32,
            (I64, I32) => I64,
            (I64, I64) => I64,
            (I64, I8) => I64,
            (I64, I31Ref) => I64,
            (I8, I32) => I32,
            (I8, I64) => I64,
            (I8, I8) => I8,
            (I8, I31Ref) => I31Ref,
            (I31Ref, I32) => I32,
            (I31Ref, I64) => I64,
            (I31Ref, I8) => I31Ref,
            (I31Ref, I31Ref) => I31Ref,
            (F32, F32) => F32,
            (F32, F64) => F64,
            (F64, F32) => F64,
            (F64, F64) => F64,
            _ => panic!("Both types need to be numeric. Left: {left:?}, Right: {right:?}."),
        }
    }

    pub fn convert_to_instruction(&self, to_type: &Self) -> InstructionsList {
        use WasmType::*;
        match (self, to_type) {
            (I32, I32) => vec![],
            (I32, I64) => vec![WatInstruction::I64ExtendI32S],
            (I32, I31Ref) => vec![WatInstruction::RefI31],
            (I64, I32) => vec![WatInstruction::I32WrapI64],
            (I64, I64) => vec![],
            (I64, I31Ref) => vec![WatInstruction::I32WrapI64, WatInstruction::RefI31],
            (I31Ref, I32) => vec![WatInstruction::I31GetS],
            (I31Ref, I64) => vec![WatInstruction::I31GetS, WatInstruction::I64ExtendI32S],
            (I31Ref, I31Ref) => vec![],
            (F32, F32) => vec![],
            (F32, F64) => vec![WatInstruction::F64PromoteF32],
            (F64, F32) => vec![WatInstruction::F32DemoteF64],
            (F64, F64) => vec![],
            _ => panic!("Can't convert {self:?} to {to_type:?}"),
        }
    }

    pub fn func(
        name: Option<Name>,
        params: Vec<(Option<Name>, WasmType)>,
        result: Option<WasmType>,
    ) -> WasmType {
        WasmType::Func {
            name,
            signature: Box::new(Signature { params, result }),
        }
    }
}

impl fmt::Display for WasmType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WasmType::Results(results) => {
                for (i, ty) in results.iter().enumerate() {
                    if i != 0 { write!(f, " ")?; }
                    write!(f, "{ty}")?;
                }
                Ok(())
            }
            WasmType::I32 => write!(f, "i32"),
            WasmType::I64 => write!(f, "i64"),
            WasmType::F32 => write!(f, "f32"),
            WasmType::F64 => write!(f, "f64"),
            WasmType::I8 => write!(f, "i8"),
            WasmType::I16 => write!(f, "i16"),
            WasmType::Anyref => write!(f, "anyref"),
            WasmType::NullRef => write!(f, "nullref"),
            WasmType::I31Ref => write!(f, "i31ref"),
            WasmType::Ref(name, nullable) => write!(f, "(ref {nullable} {name})"),
            WasmType::Array { mutable, ty } => {
                let m = if *mutable {
                    format!("(mut {ty})")
                } else {
                    ty.to_string()
                };
                write!(f, "(array {m})")
            }
            WasmType::Struct(fields) => {
                writeln!(f, "(struct")?;
                for field in fields {
                    writeln!(f, "  {field}")?;
                }
                writeln!(f, ")")
            }
            WasmType::Func { name, signature } => {
                let name = name.clone().unwrap_or_default();
                write!(f, "(func {name}")?;
                for (name, ty) in &signature.params {
                    let param_name = name.clone().unwrap_or_default();
                    write!(f, " (param {param_name} {ty})")?;
                }
                if let Some(result) = &signature.result {
                    write!(f, " (result {result})")?;
                }
                writeln!(f, ")")
            }
            WasmType::Tag { name, signature } => {
                write!(f, "(tag {name}")?;
                for (name, ty) in &signature.params {
                    let param_name = name.clone().unwrap_or_default();
                    write!(f, " (param {param_name} {ty})")?;
                }
                if let Some(result) = &signature.result {
                    write!(f, " (result {result})")?;
                }
                writeln!(f, ")")
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct WasmError;

impl FromStr for WasmType {
    // TODO:implement error handling
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let str = match s {
            "i32" => Self::I32,
            "i64" => Self::I64,
            "f32" => Self::F32,
            "f64" => Self::F64,
            "i8" => Self::I8,
            "i16" => Self::I16,
            "i31ref" => Self::I31Ref,
            "anyref" => Self::Anyref,
            "nullref" => Self::NullRef,
            "null" => Self::NullRef,
            // this should not go here, as this crate is supposed to not
            // be tied to a certain implementation, but for now I'm leaving it here
            // TODO: fix this
            "bool" => Self::I32,
            _ => {
                // for now just handle custom types
                Self::Ref(format!("${s}").into(), Nullable::False)
            }
        };

        Ok(str)
    }

    type Err = WasmError;
}

#[derive(Debug, Clone, PartialEq)]
pub enum WatInstruction {
    Nop,
    Local {
        name: Name,
        ty: Box<WasmType>,
    },
    GlobalGet(Name),
    GlobalSet(Name),
    LocalGet(Name),
    LocalSet(Name),
    /// Resolved local operands used after all named-local compiler passes.
    LocalGetSlot(u32),
    LocalSetSlot(u32),
    LocalTeeSlot(u32),
    Call(Name),
    CallRef(Name),
    CallIndirect { table: Name, signature: Name },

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

    I32Store(Option<Name>),
    I64Store(Option<Name>),
    F32Store(Option<Name>),
    F64Store(Option<Name>),
    I32Store8(Option<Name>),
    I32Store16(Option<Name>),
    I64Store8(Option<Name>),
    I64Store16(Option<Name>),
    I64Store32(Option<Name>),

    I32Load(Option<Name>),
    I64Load(Option<Name>),
    F32Load(Option<Name>),
    F64Load(Option<Name>),
    I32Load8S(Option<Name>),
    I32Load8U(Option<Name>),
    I32Load16S(Option<Name>),
    I32Load16U(Option<Name>),
    I64Load8S(Option<Name>),
    I64Load8U(Option<Name>),
    I64Load16S(Option<Name>),
    I64Load16U(Option<Name>),
    I64Load32S(Option<Name>),
    I64Load32U(Option<Name>),

    StructNew(Name),
    StructGet(Name, Name),
    StructSet(Name, Name),
    ArrayNew(Name),
    ArrayNewFixed(Name, u16),
    ArrayLen,
    ArrayGet(Name),
    ArrayGetU(Name),
    ArraySet(Name),
    ArrayCopy(Name, Name),
    ArrayFill(Name),
    RefNull(WasmType),
    RefCast(WasmType),
    RefTest(WasmType),
    /// `ref.as_non_null`. Emitted only by the last cleanup before encoding
    /// (Offscript's `late_cleanup`), so passes that model the stack need
    /// not know it.
    RefAsNonNull,
    Ref(Name),
    RefFunc(Name),
    Type(Name),
    Return,
    ReturnCall(Name),
    Block {
        label: Name,
        // A signature is much larger than the ordinary instruction payloads.
        // Boxing it (and the rarely emitted Local's type) keeps every slot in
        // the instruction vectors small, including constants and local reads.
        signature: Box<Signature>,
        instructions: InstructionsListWrapped,
    },
    Loop {
        label: Name,
        instructions: InstructionsListWrapped,
    },
    If {
        then: InstructionsListWrapped,
        r#else: Option<InstructionsListWrapped>,
    },
    BrIf(Name),
    Br(Name),
    Empty,
    Log,
    Identifier(String),
    Drop,
    LocalTee(Name),
    RefI31,
    Throw(Name),
    Try {
        try_block: InstructionsListWrapped,
        catches: Vec<(Name, InstructionsListWrapped)>,
        catch_all: Option<InstructionsListWrapped>,
    },
    RefEq,
}

/// The number of instructions in `list`, counting nested ones.
pub fn instruction_count(list: &[WatInstruction]) -> usize {
    list.iter()
        .map(|instruction| {
            1 + match instruction {
                WatInstruction::Block { instructions, .. }
                | WatInstruction::Loop { instructions, .. } => instruction_count(&instructions.borrow()),
                WatInstruction::If { then, r#else } => {
                    instruction_count(&then.borrow())
                        + r#else.as_ref().map_or(0, |list| instruction_count(&list.borrow()))
                }
                WatInstruction::Try { try_block, catches, catch_all } => {
                    instruction_count(&try_block.borrow())
                        + catches.iter().map(|(_, arm)| instruction_count(&arm.borrow())).sum::<usize>()
                        + catch_all.as_ref().map_or(0, |list| instruction_count(&list.borrow()))
                }
                _ => 0,
            }
        })
        .sum()
}

/// Copy instructions with fresh nested lists. `Clone` shares the nested
/// `Rc` lists, so mutating one copy of a block would also change the other.
pub fn deep_clone_instructions(list: &[WatInstruction]) -> InstructionsList {
    list.iter().map(WatInstruction::deep_clone).collect()
}

impl WatInstruction {
    pub fn deep_clone(&self) -> WatInstruction {
        let copy = |list: &InstructionsListWrapped| {
            Rc::new(RefCell::new(deep_clone_instructions(&list.borrow())))
        };
        match self {
            WatInstruction::Block { label, signature, instructions } => WatInstruction::Block {
                label: label.clone(),
                signature: signature.clone(),
                instructions: copy(instructions),
            },
            WatInstruction::Loop { label, instructions } => WatInstruction::Loop {
                label: label.clone(),
                instructions: copy(instructions),
            },
            WatInstruction::If { then, r#else } => WatInstruction::If {
                then: copy(then),
                r#else: r#else.as_ref().map(copy),
            },
            WatInstruction::Try { try_block, catches, catch_all } => WatInstruction::Try {
                try_block: copy(try_block),
                catches: catches.iter().map(|(tag, arm)| (tag.clone(), copy(arm))).collect(),
                catch_all: catch_all.as_ref().map(copy),
            },
            other => other.clone(),
        }
    }

    pub fn local(name: impl Into<Name>, ty: WasmType) -> Self {
        Self::Local {
            name: name.into(),
            ty: Box::new(ty),
        }
    }

    pub fn global_get(name: impl Into<Name>) -> Self {
        Self::GlobalGet(name.into())
    }

    pub fn global_set(name: impl Into<Name>) -> Self {
        Self::GlobalSet(name.into())
    }

    pub fn local_get(name: impl Into<Name>) -> Self {
        Self::LocalGet(name.into())
    }

    pub fn local_set(name: impl Into<Name>) -> Self {
        Self::LocalSet(name.into())
    }

    pub fn local_tee(name: impl Into<Name>) -> Self {
        Self::LocalTee(name.into())
    }

    pub fn call(name: impl Into<Name>) -> Self {
        Self::Call(name.into())
    }

    pub fn call_ref(name: impl Into<Name>) -> Self {
        Self::CallRef(name.into())
    }

    /// A compiler may compare identities within a single translation. When
    /// emitting code it must preserve the operand, since a linker may place
    /// a name, source descriptor or function at a different address.
    pub fn i32_identity(&self) -> Option<i32> {
        match self {
            Self::I32Const(value) => Some(*value),
            Self::GlobalGet(name) => name.strip_prefix("$fs_unit_code_")
                .and_then(|suffix| suffix.parse().ok()).or_else(|| self.data_identity()),
            _ => None,
        }
    }

    /// Identities that can be recorded as data relocations; a code index
    /// belongs to a different address space even when its number is equal.
    pub fn data_identity(&self) -> Option<i32> {
        match self {
            Self::I32Const(value) => Some(*value),
            Self::GlobalGet(name) => name.strip_prefix("$fs_unit_data_")
                .or_else(|| name.strip_prefix("$fs_unit_source_"))?.parse().ok(),
            _ => None,
        }
    }
    pub fn i32_const(value: i32) -> Self {
        Self::I32Const(value)
    }

    pub fn f64_const(value: f64) -> Self {
        Self::F64Const(value)
    }

    pub fn struct_new(name: impl Into<Name>) -> Self {
        Self::StructNew(name.into())
    }

    pub fn struct_get(name: impl Into<Name>, field_name: impl Into<Name>) -> Self {
        Self::StructGet(name.into(), field_name.into())
    }

    pub fn struct_set(name: impl Into<Name>, field_name: impl Into<Name>) -> Self {
        Self::StructSet(name.into(), field_name.into())
    }

    pub fn array_new(name: impl Into<Name>) -> Self {
        Self::ArrayNew(name.into())
    }

    pub fn array_get(name: impl Into<Name>) -> Self {
        Self::ArrayGet(name.into())
    }

    pub fn array_get_u(name: impl Into<Name>) -> Self {
        Self::ArrayGetU(name.into())
    }

    pub fn array_set(name: impl Into<Name>) -> Self {
        Self::ArraySet(name.into())
    }

    pub fn ref_null(r#type: WasmType) -> Self {
        Self::RefNull(r#type)
    }

    pub fn ref_null_any() -> Self {
        Self::RefNull(WasmType::Anyref)
    }

    pub fn ref_func(name: impl Into<Name>) -> Self {
        Self::RefFunc(name.into())
    }

    pub fn ref_cast(t: WasmType) -> Self {
        Self::RefCast(t)
    }

    pub fn ref_test(t: WasmType) -> Self {
        Self::RefTest(t)
    }

    pub fn type_(name: impl Into<Name>) -> Self {
        Self::Type(name.into())
    }

    pub fn r#return() -> Self {
        Self::Return
    }

    pub fn return_call(name: impl Into<Name>) -> Self {
        Self::ReturnCall(name.into())
    }

    pub fn block(
        label: impl Into<Name>,
        signature: Signature,
        instructions: InstructionsList,
    ) -> Self {
        Self::Block {
            label: label.into(),
            signature: Box::new(signature),
            instructions: Rc::new(RefCell::new(instructions)),
        }
    }

    pub fn r#loop(label: impl Into<Name>, instructions: InstructionsList) -> Self {
        Self::Loop {
            label: label.into(),
            instructions: Rc::new(RefCell::new(instructions)),
        }
    }

    pub fn r#if(then: InstructionsList, r#else: Option<InstructionsList>) -> Self {
        Self::If {
            then: Rc::new(RefCell::new(then)),
            r#else: r#else.map(|e| Rc::new(RefCell::new(e))),
        }
    }

    pub fn br_if(label: impl Into<Name>) -> Self {
        Self::BrIf(label.into())
    }

    pub fn br(label: impl Into<Name>) -> Self {
        Self::Br(label.into())
    }

    pub fn empty() -> Self {
        Self::Empty
    }

    pub fn drop() -> Self {
        Self::Drop
    }

    pub fn i32_eqz() -> Self {
        Self::I32Eqz
    }

    pub fn ref_i31() -> Self {
        Self::RefI31
    }

    pub fn throw(label: impl Into<Name>) -> Self {
        Self::Throw(label.into())
    }

    pub fn r#type(name: impl Into<Name>) -> Self {
        Self::Type(name.into())
    }

    pub fn r#try(
        try_block: InstructionsList,
        catches: Vec<(Name, InstructionsList)>,
        catch_all: Option<InstructionsList>,
    ) -> Self {
        Self::Try {
            try_block: Rc::new(RefCell::new(try_block)),
            catches: catches
                .into_iter()
                .map(|(label, instructions)| (label, Rc::new(RefCell::new(instructions))))
                .collect(),
            catch_all: catch_all.map(|c| Rc::new(RefCell::new(c))),
        }
    }

    pub fn is_return(&self) -> bool {
        matches!(self, Self::Return)
    }

    pub fn is_call(&self) -> bool {
        matches!(self, Self::Call { .. })
    }

    pub fn call_name(&self) -> Option<&'_ str> {
        if self.is_call() {
            if let Self::Call(name) = self {
                return Some(name);
            }
        }
        None
    }

    pub fn is_block_type(&self) -> bool {
        self.is_block()
            || self.is_loop()
            || matches!(self, Self::Try { .. })
            || matches!(self, Self::If { .. })
    }

    pub fn is_block(&self) -> bool {
        matches!(self, Self::Block { .. })
    }

    pub fn is_loop(&self) -> bool {
        matches!(self, Self::Loop { .. })
    }

    pub fn is_try_catch(&self) -> bool {
        matches!(self, Self::Try { .. })
    }

    pub fn block_label(&self) -> Option<Name> {
        match self {
            WatInstruction::Block { label, .. } => Some(label.clone()),
            WatInstruction::Loop { label, .. } => Some(label.clone()),
            _ => None,
        }
    }

    pub fn loop_label(&self) -> Option<Name> {
        match self {
            WatInstruction::Block { label, .. } => Some(label.clone()),
            WatInstruction::Loop { label, .. } => Some(label.clone()),
            _ => None,
        }
    }
}

pub struct VecDebug(pub Vec<WatInstruction>);
impl fmt::Display for VecDebug {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}",
            self.0
                .iter()
                .map(|instr| instr.to_string())
                .collect::<Vec<String>>()
                .join("")
        )
    }
}

impl fmt::Display for WatInstruction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WatInstruction::F64Floor => writeln!(f, "f64.floor"),
            WatInstruction::F32Floor => writeln!(f, "f32.floor"),

            WatInstruction::F64Trunc => writeln!(f, "f64.trunc"),
            WatInstruction::F32Trunc => writeln!(f, "f32.trunc"),

            WatInstruction::F64Inf => writeln!(f, "f64.const inf"),
            WatInstruction::F64NegInf => writeln!(f, "f64.const -inf"),
            WatInstruction::F64Nan => writeln!(f, "f64.const nan"),

            WatInstruction::F32Neg => writeln!(f, "f32.neg"),
            WatInstruction::F64Neg => writeln!(f, "f64.neg"),

            WatInstruction::I32Add => writeln!(f, "i32.add"),
            WatInstruction::I64Add => writeln!(f, "i64.add"),
            WatInstruction::F32Add => writeln!(f, "f32.add"),
            WatInstruction::F64Add => writeln!(f, "f64.add"),

            WatInstruction::I32Sub => writeln!(f, "i32.sub"),
            WatInstruction::I64Sub => writeln!(f, "i64.sub"),
            WatInstruction::F32Sub => writeln!(f, "f32.sub"),
            WatInstruction::F64Sub => writeln!(f, "f64.sub"),

            WatInstruction::I32Mul => writeln!(f, "i32.mul"),
            WatInstruction::I64Mul => writeln!(f, "i64.mul"),
            WatInstruction::F32Mul => writeln!(f, "f32.mul"),
            WatInstruction::F64Mul => writeln!(f, "f64.mul"),

            WatInstruction::I32DivS => writeln!(f, "i32.div_s"),
            WatInstruction::I64DivS => writeln!(f, "i64.div_s"),
            WatInstruction::I32DivU => writeln!(f, "i32.div_u"),
            WatInstruction::I64DivU => writeln!(f, "i64.div_u"),
            WatInstruction::F32Div => writeln!(f, "f32.div"),
            WatInstruction::F64Div => writeln!(f, "f64.div"),

            WatInstruction::I32LeS => writeln!(f, "i32.le_s"),
            WatInstruction::I64LeS => writeln!(f, "i64.le_s"),
            WatInstruction::I32LeU => writeln!(f, "i32.le_u"),
            WatInstruction::I64LeU => writeln!(f, "i64.le_u"),
            WatInstruction::F32Le => writeln!(f, "f32.le"),
            WatInstruction::F64Le => writeln!(f, "f64.le"),

            WatInstruction::I32LtS => writeln!(f, "i32.lt_s"),
            WatInstruction::I64LtS => writeln!(f, "i64.lt_s"),
            WatInstruction::I32LtU => writeln!(f, "i32.lt_u"),
            WatInstruction::I64LtU => writeln!(f, "i64.lt_u"),
            WatInstruction::F32Lt => writeln!(f, "f32.lt"),
            WatInstruction::F64Lt => writeln!(f, "f64.lt"),

            WatInstruction::I32GeS => writeln!(f, "i32.ge_s"),
            WatInstruction::I64GeS => writeln!(f, "i64.ge_s"),
            WatInstruction::I32GeU => writeln!(f, "i32.ge_u"),
            WatInstruction::I64GeU => writeln!(f, "i64.ge_u"),
            WatInstruction::F32Ge => writeln!(f, "f32.ge"),
            WatInstruction::F64Ge => writeln!(f, "f64.ge"),

            WatInstruction::I32GtS => writeln!(f, "i32.gt_s"),
            WatInstruction::I64GtS => writeln!(f, "i64.gt_s"),
            WatInstruction::I32GtU => writeln!(f, "i32.gt_u"),
            WatInstruction::I64GtU => writeln!(f, "i64.gt_u"),
            WatInstruction::F32Gt => writeln!(f, "f32.gt"),
            WatInstruction::F64Gt => writeln!(f, "f64.gt"),

            WatInstruction::I32RemS => writeln!(f, "i32.rem_s"),
            WatInstruction::I64RemS => writeln!(f, "i64.rem_s"),
            WatInstruction::I32RemU => writeln!(f, "i32.rem_u"),
            WatInstruction::I64RemU => writeln!(f, "i64.rem_u"),

            WatInstruction::I32Shl => writeln!(f, "i32.shl"),
            WatInstruction::I64Shl => writeln!(f, "i64.shl"),

            WatInstruction::I32ShrS => writeln!(f, "i32.shr_s"),
            WatInstruction::I64ShrS => writeln!(f, "i64.shr_s"),
            WatInstruction::I32ShrU => writeln!(f, "i32.shr_u"),
            WatInstruction::I64ShrU => writeln!(f, "i64.shr_u"),

            WatInstruction::I32And => writeln!(f, "i32.and"),
            WatInstruction::I64And => writeln!(f, "i64.and"),

            WatInstruction::I32Or => writeln!(f, "i32.or"),
            WatInstruction::I64Or => writeln!(f, "i64.or"),

            WatInstruction::I32Xor => writeln!(f, "i32.xor"),
            WatInstruction::I64Xor => writeln!(f, "i64.xor"),

            WatInstruction::I32Store(label) => memory_op(f, "i32.store", label),
            WatInstruction::I64Store(label) => memory_op(f, "i64.store", label),
            WatInstruction::F32Store(label) => memory_op(f, "f32.store", label),
            WatInstruction::F64Store(label) => memory_op(f, "f64.store", label),
            WatInstruction::I32Store8(label) => memory_op(f, "i32.store8", label),
            WatInstruction::I32Store16(label) => memory_op(f, "i32.store16", label),
            WatInstruction::I64Store8(label) => memory_op(f, "i64.store8", label),
            WatInstruction::I64Store16(label) => memory_op(f, "i64.store16", label),
            WatInstruction::I64Store32(label) => memory_op(f, "i64.store32", label),

            WatInstruction::I32Load(label) => memory_op(f, "i32.load", label),
            WatInstruction::I64Load(label) => memory_op(f, "i64.load", label),
            WatInstruction::F32Load(label) => memory_op(f, "f32.load", label),
            WatInstruction::F64Load(label) => memory_op(f, "f64.load", label),
            WatInstruction::I32Load8S(label) => memory_op(f, "i32.load8_s", label),
            WatInstruction::I32Load8U(label) => memory_op(f, "i32.load8_u", label),
            WatInstruction::I32Load16S(label) => memory_op(f, "i32.load16_s", label),
            WatInstruction::I32Load16U(label) => memory_op(f, "i32.load16_u", label),
            WatInstruction::I64Load8S(label) => memory_op(f, "i64.load8_s", label),
            WatInstruction::I64Load8U(label) => memory_op(f, "i64.load8_u", label),
            WatInstruction::I64Load16S(label) => memory_op(f, "i64.load16_s", label),
            WatInstruction::I64Load16U(label) => memory_op(f, "i64.load16_u", label),
            WatInstruction::I64Load32S(label) => memory_op(f, "i64.load32_s", label),
            WatInstruction::I64Load32U(label) => memory_op(f, "i64.load32_u", label),

            WatInstruction::Nop => writeln!(f, "nop"),
            WatInstruction::Local { name, ty } => writeln!(f, "local {} {}", name, ty),
            WatInstruction::GlobalGet(name) => writeln!(f, "global.get {}", name),
            WatInstruction::GlobalSet(name) => writeln!(f, "global.set {}", name),
            WatInstruction::LocalGet(name) => writeln!(f, "local.get {}", name),
            WatInstruction::LocalGetSlot(slot) => writeln!(f, "local.get {}", slot),
            WatInstruction::LocalSetSlot(slot) => writeln!(f, "local.set {}", slot),
            WatInstruction::LocalTeeSlot(slot) => writeln!(f, "local.tee {}", slot),
            WatInstruction::LocalSet(name) => writeln!(f, "local.set {}", name),
            WatInstruction::Call(name) => writeln!(f, "call {}", name),
            WatInstruction::CallRef(name) => writeln!(f, "call_ref {}", name),
            WatInstruction::CallIndirect { table, signature } => {
                writeln!(f, "call_indirect {table} (type {signature})")
            }

            WatInstruction::I32Const(value) => writeln!(f, "i32.const {}", value),
            WatInstruction::I64Const(value) => writeln!(f, "i64.const {}", value),
            WatInstruction::F32Const(value) => writeln!(f, "f32.const {}", value),
            WatInstruction::F64Const(value) => writeln!(f, "f64.const {}", value),

            WatInstruction::StructNew(name) => writeln!(f, "struct.new {}", name),
            WatInstruction::StructGet(name, field) => writeln!(f, "struct.get {name} {field}"),
            WatInstruction::StructSet(name, field) => writeln!(f, "struct.set {name} {field}"),
            WatInstruction::ArrayNew(name) => writeln!(f, "array.new {name}"),
            WatInstruction::ArrayLen => writeln!(f, "array.len"),
            WatInstruction::ArrayGet(ty) => writeln!(f, "array.get {ty}"),
            WatInstruction::ArrayGetU(ty) => writeln!(f, "array.get_u {ty}"),
            WatInstruction::ArraySet(ty) => writeln!(f, "array.set {ty}"),
            WatInstruction::ArrayNewFixed(typeidx, n) => {
                writeln!(f, "array.new_fixed {typeidx} {n}")
            }
            WatInstruction::ArrayCopy(fromidx, toidx) => {
                writeln!(f, "array.copy {fromidx} {toidx}")
            }
            WatInstruction::ArrayFill(typeidx) => writeln!(f, "array.fill {typeidx}"),
            WatInstruction::RefNull(ty) => {
                let ty_str = match ty {
                    WasmType::I31Ref => "i31",
                    WasmType::Anyref => "any",
                    WasmType::Ref(name, _) => name,
                    t => panic!("Can't generate ref.null from {t:#?}"),
                };

                writeln!(f, "ref.null {ty_str}")
            }
            WatInstruction::RefFunc(name) => writeln!(f, "ref.func {}", name),
            WatInstruction::Return => writeln!(f, "return"),
            WatInstruction::ReturnCall(name) => writeln!(f, "return_call {name}"),
            WatInstruction::Block {
                label,
                signature,
                instructions,
            } => {
                write!(f, "block {label}")?;
                if let Some(result) = &signature.result {
                    write!(f, " (result {result})")?;
                }
                writeln!(f)?;
                for instruction in instructions.borrow().iter() {
                    write!(Indented::new(f), "{instruction}")?;
                }
                writeln!(f, "end")
            }
            WatInstruction::Loop {
                label,
                instructions,
            } => {
                writeln!(f, "loop {label}")?;
                for instruction in instructions.borrow().iter() {
                    write!(Indented::new(f), "{instruction}")?;
                    writeln!(f)?;
                }
                writeln!(f, "end")
            }
            WatInstruction::If { then, r#else } => {
                writeln!(f, "if")?;
                for instruction in then.borrow().iter() {
                    write!(Indented::new(f), "{instruction}")?;
                }
                if let Some(else_block) = r#else {
                    writeln!(f, "else")?;
                    for instruction in else_block.borrow().iter() {
                        write!(Indented::new(f), "{instruction}")?;
                    }
                }
                writeln!(f, "end")
            }
            WatInstruction::BrIf(label) => writeln!(f, "br_if {}", label),
            WatInstruction::Br(label) => writeln!(f, "br {}", label),
            WatInstruction::Type(name) => write!(f, "{}", name),
            WatInstruction::Empty => Ok(()),
            WatInstruction::Log => {
                writeln!(f, "call $log")
            }
            WatInstruction::Identifier(s) => write!(f, "{}", s),
            WatInstruction::Ref(s) => write!(f, "ref ${}", s),
            WatInstruction::Drop => writeln!(f, "drop"),
            WatInstruction::LocalTee(name) => writeln!(f, "local.tee {}", name),

            WatInstruction::I32Eqz => writeln!(f, "i32.eqz"),
            WatInstruction::I64Eqz => writeln!(f, "i64.eqz"),
            WatInstruction::F32Eqz => writeln!(f, "f32.eqz"),
            WatInstruction::F64Eqz => writeln!(f, "f64.eqz"),

            WatInstruction::RefI31 => writeln!(f, "ref.i31"),
            WatInstruction::Throw(label) => writeln!(f, "throw {label}"),
            WatInstruction::Try {
                try_block,
                catches,
                catch_all,
            } => {
                writeln!(f, "try")?;
                for instruction in try_block.borrow().iter() {
                    write!(Indented::new(f), "{instruction}")?;
                }
                for (name, arm) in catches {
                    writeln!(f, "catch {name}")?;
                    for instruction in arm.borrow().iter() {
                        write!(Indented::new(f), "{instruction}")?;
                    }
                }
                if let Some(arm) = catch_all {
                    writeln!(f, "catch_all")?;
                    for instruction in arm.borrow().iter() {
                        write!(Indented::new(f), "{instruction}")?;
                    }
                }
                writeln!(f, "end")
            }
            WatInstruction::I64ExtendI32S => writeln!(f, "i64.extend_i32_s"),
            WatInstruction::I32WrapI64 => writeln!(f, "i32.wrap_i64"),
            WatInstruction::I31GetS => writeln!(f, "i31.get_s"),
            WatInstruction::F64PromoteF32 => writeln!(f, "f64.promote_f32"),
            WatInstruction::F32DemoteF64 => writeln!(f, "f32.demote_f64"),

            WatInstruction::I32Eq => writeln!(f, "i32.eq"),
            WatInstruction::I64Eq => writeln!(f, "i64.eq"),
            WatInstruction::F32Eq => writeln!(f, "f32.eq"),
            WatInstruction::F64Eq => writeln!(f, "f64.eq"),

            WatInstruction::I32Ne => writeln!(f, "i32.ne"),
            WatInstruction::I64Ne => writeln!(f, "i64.ne"),
            WatInstruction::F32Ne => writeln!(f, "f32.ne"),
            WatInstruction::F64Ne => writeln!(f, "f64.ne"),

            WatInstruction::F32ConvertI32S => writeln!(f, "f32.convert_i32_s"),
            WatInstruction::F32ConvertI32U => writeln!(f, "f32.convert_i32_u"),
            WatInstruction::F32ConvertI64S => writeln!(f, "f32.convert_i64_s"),
            WatInstruction::F32ConvertI64U => writeln!(f, "f32.convert_i64_u"),

            WatInstruction::F64ConvertI32S => writeln!(f, "f64.convert_i32_s"),
            WatInstruction::F64ConvertI32U => writeln!(f, "f64.convert_i32_u"),
            WatInstruction::F64ConvertI64S => writeln!(f, "f64.convert_i64_s"),
            WatInstruction::F64ConvertI64U => writeln!(f, "f64.convert_i64_u"),

            WatInstruction::I32TruncF32S => writeln!(f, "i32.trunc_f32_s"),
            WatInstruction::I32TruncF32U => writeln!(f, "i32.trunc_f32_u"),
            WatInstruction::I32TruncF64S => writeln!(f, "i32.trunc_f64_s"),
            WatInstruction::I32TruncF64U => writeln!(f, "i32.trunc_f64_u"),

            WatInstruction::I64TruncF32S => writeln!(f, "i64.trunc_f32_s"),
            WatInstruction::I64TruncF32U => writeln!(f, "i64.trunc_f32_u"),
            WatInstruction::I64TruncF64S => writeln!(f, "i64.trunc_f64_s"),
            WatInstruction::I64TruncF64U => writeln!(f, "i64.trunc_f64_u"),

            WatInstruction::F32ReinterpretI32 => writeln!(f, "f32.reinterpret_i32"),
            WatInstruction::I32ReinterpretF32 => writeln!(f, "i32.reinterpret_f32"),
            WatInstruction::F64ReinterpretI64 => writeln!(f, "f64.reinterpret_i64"),
            WatInstruction::I64ReinterpretF64 => writeln!(f, "i64.reinterpret_f64"),

            WatInstruction::I31GetU => writeln!(f, "i31.get_u"),
            WatInstruction::RefCast(ty) => writeln!(f, "ref.cast {ty}"),
            WatInstruction::RefAsNonNull => writeln!(f, "ref.as_non_null"),
            WatInstruction::RefTest(ty) => {
                let ty_str = match ty {
                    WasmType::I31Ref => "i31ref",
                    WasmType::Anyref => "anyref",
                    WasmType::NullRef => "nullref",
                    t => &t.to_string(),
                };
                writeln!(f, "ref.test {ty_str}")
            }
            WatInstruction::RefEq => writeln!(f, "ref.eq"),
        }
    }
}

/// Writes through to `out` with two spaces before every line, as nested
/// instructions are printed, without building each one's text first. A line
/// starts with its first character, so an empty line gets the spaces too,
/// and a text ending in a newline does not start another line.
struct Indented<'a, W: fmt::Write + ?Sized> {
    out: &'a mut W,
    line_start: bool,
}

impl<'a, W: fmt::Write + ?Sized> Indented<'a, W> {
    fn new(out: &'a mut W) -> Self {
        Self { out, line_start: true }
    }
}

impl<W: fmt::Write + ?Sized> fmt::Write for Indented<'_, W> {
    fn write_str(&mut self, mut text: &str) -> fmt::Result {
        while !text.is_empty() {
            if self.line_start {
                self.out.write_str("  ")?;
                self.line_start = false;
            }
            match text.find('\n') {
                Some(end) => {
                    self.out.write_str(&text[..=end])?;
                    text = &text[end + 1..];
                    self.line_start = true;
                }
                None => {
                    self.out.write_str(text)?;
                    text = "";
                }
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct WatFunction {
    pub name: Name,
    pub params: Vec<(Option<Name>, WasmType)>,
    pub results: Vec<WasmType>,
    pub locals: Locals,
    pub locals_counters: HashMap<Name, u32>,
    pub body: InstructionsListWrapped,
}

impl PartialEq for WatFunction {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
            && self.params == other.params
            && self.results == other.results
            && self.locals == other.locals
            && self.body == other.body
    }
}

impl WatFunction {
    pub fn new(name: impl Into<Name>) -> Self {
        WatFunction {
            name: name.into(),
            params: Vec::new(),
            results: vec![],
            locals: Locals::default(),
            locals_counters: HashMap::new(),
            body: Rc::new(RefCell::new(Vec::new())),
        }
    }

    pub fn set_body(&mut self, body: InstructionsList) {
        self.body = Rc::new(RefCell::new(body));
    }

    pub fn replace(&mut self, other: WatFunction) {
        self.name = other.name;
        self.params = other.params;
        self.results = other.results;
        self.locals = other.locals;
        self.locals_counters = other.locals_counters;
        self.body = other.body;
    }

    pub fn add_param(&mut self, name: impl Into<Name>, type_: &WasmType) {
        self.params.push((Some(name.into()), type_.clone()));
    }

    pub fn set_results(&mut self, results: Vec<WasmType>) {
        self.results = results;
    }

    /// A parameter of that name already is the storage: outlining a chunk of a
    /// large function turns the scratch locals it shares into parameters, and
    /// passes that run later ask for the same scratch locals again.
    pub fn add_local_exact(&mut self, name: impl Into<Name>, r#type: WasmType) {
        let name = name.into();
        if self.params.iter().any(|(param, _)| param.as_ref() == Some(&name)) {
            return;
        }
        self.locals.insert(name, r#type);
    }

    pub fn add_local(&mut self, name: impl Into<Name>, r#type: WasmType) -> Name {
        let name = name.into();

        let counter = self.locals_counters.entry(name.clone()).or_insert(0);
        *counter += 1;
        let name: Name = format!("{name}-{counter}").into();
        self.locals.insert(name.clone(), r#type);

        name
    }

    pub fn add_instruction(&mut self, instruction: WatInstruction) {
        self.body.borrow_mut().push(instruction);
    }

    pub fn add_instructions(&mut self, mut instructions: InstructionsList) {
        self.body.borrow_mut().append(&mut instructions);
    }

    pub fn prepend_instructions(&mut self, instructions: InstructionsList) {
        self.body.borrow_mut().splice(0..0, instructions);
    }

    pub fn has_results(&self) -> bool {
        !self.results.is_empty()
    }

    pub fn add_result(&mut self, ty: WasmType) {
        self.results.push(ty);
    }

    pub fn local_exists(&self, search_for: &str) -> bool {
        self.locals.iter().any(|(name, _)| *name == search_for)
    }
}

pub mod cursor;
pub mod rewrite;
pub mod test_helpers;
pub mod wat_converter;

#[cfg(test)]
use test_helpers::*;
use utf16string::WString;

impl fmt::Display for WatFunction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "  (func ${}", self.name)?;
        for (name, type_) in &self.params {
            let param_str = vec![name.as_ref().map(ToString::to_string), Some(type_.to_string())]
                .into_iter()
                .flatten()
                .collect::<Vec<String>>()
                .join(" ");
            writeln!(f, "    (param {param_str})")?;
        }
        if self.has_results() {
            write!(f, "    (result ")?;
            for result in &self.results {
                write!(f, "{} ", result)?;
            }
            writeln!(f, ")")?;
        }
        for (name, type_) in &self.locals {
            writeln!(f, "    (local {} {})", name, type_)?;
        }
        writeln!(f)?;
        for instruction in self.body.borrow().iter() {
            write!(Indented::new(&mut Indented::new(f)), "{instruction}")?;
        }
        writeln!(f, "  )\n")
    }
}

#[derive(Debug)]
pub struct Global {
    pub name: String,
    pub ty: WasmType,
    pub init: Vec<WatInstruction>,
    pub mutable: bool,
}

impl Clone for Global {
    fn clone(&self) -> Self {
        Self { name: self.name.clone(), ty: self.ty.clone(),
            init: deep_clone_instructions(&self.init), mutable: self.mutable }
    }
}

#[derive(Debug, Clone)]
pub enum TypeDefinition {
    Rec(Vec<(Name, WasmType)>),
    Type(Name, WasmType),
}

impl fmt::Display for TypeDefinition {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TypeDefinition::Rec(types) => {
                writeln!(f, "(rec")?;
                for (name, ty) in types {
                    writeln!(f, "(type {name} {ty})")?;
                }
                writeln!(f, ")")
            }
            TypeDefinition::Type(name, ty) => writeln!(f, "(type {name} {ty})"),
        }
    }
}

/// An initialized table of functions with one concrete signature.
#[derive(Debug, Clone)]
pub struct StaticFunctionTable {
    /// Allow growth even when the owning module otherwise fixes its tables.
    pub growable: bool,
    pub signature: Name,
    pub functions: Vec<Name>,
}

#[derive(Debug, Clone, Default)]
pub struct WatModule {
    pub tags: Shared<IndexMap<Name, Name>>,
    pub types: Shared<Vec<TypeDefinition>>,
    pub imports: Shared<Vec<(String, String, WasmType)>>,
    /// Definitions owned by this unit. Frozen runtime functions and their
    /// lookup indexes live in the shared base below.
    functions: SlotMap<FunctionKey, Rc<WatFunction>>,
    function_keys: Vec<FunctionKey>,
    /// Name (without `$`) to key. Functions are renamed only before insertion
    /// or by `WatFunction::replace` with a function of the same name.
    /// By name; looked up for every call a pass inspects, never iterated.
    function_names: HashMap<Name, FunctionKey, foldhash::fast::RandomState>,
    /// Functions from a separately compiled runtime: visible by name, never
    /// walked as unit definitions or emitted. Mutations create unit overrides.
    frozen_functions: Option<Rc<FrozenFunctions>>,
    // Compiler-issued SlotMap keys, checked on every frozen function lookup.
    // Reuse the name index's fast hasher for this small per-unit overlay.
    frozen_overrides: HashMap<FunctionKey, Rc<WatFunction>, foldhash::fast::RandomState>,
    // TODO: changet it to a struct
    pub exports: Vec<(String, String, Name)>,
    pub globals: Globals,
    pub data: Shared<Vec<(usize, Vec<u8>)>>,
    // Data-only units return a packed payload; native modules keep segments.
    packed_data: Option<(usize, Vec<u8>)>,
    // Direct preparation can retain owned segments until their final size is
    // known, then copy each segment once into an exactly sized payload.
    staged_packed_data: bool,
    // Data-only clients can use exact-size keys, saving one capacity word per
    // hash bucket. General/native modules retain the public Vec-keyed map.
    packed_name_offsets: Option<HashMap<Box<[u8]>, usize, foldhash::fast::RandomState>>,
    /// Where a packed unit places new strings instead of among its other
    /// data (`place_data`): a separate segment the host writes and keeps
    /// apart, so the rest of the unit can be reclaimed. Advances per string.
    pub name_segment: Option<usize>,
    inherited_data: Option<Shared<Vec<(usize, Vec<u8>)>>>,
    /// Offsets of the segments in `data` that hold bytes other than a
    /// string (`add_raw_data`): they are not names, so name tables and
    /// indexes leave them out, and no string is placed at their offset.
    pub raw_data: std::collections::BTreeSet<usize>,
    /// Addresses of key-offset words inside encoded literals. Dynamic
    /// linking may tag a key whose text must stay map-local.
    pub data_literal_keys: Vec<usize>,
    pub data_offset: usize,
    pub data_offsets: DataOffsets,
    /// Offsets of data other modules placed (a runtime's names, a store's),
    /// shared and never changed through this module: `data_offset_of` reads
    /// `data_offsets`, then these in order, so a module that only adds to
    /// them need not copy them.
    pub shared_data_offsets: Vec<std::sync::Arc<DataOffsets>>,
    /// Compact immutable sources, after the mutable and shared map overlays.
    pub shared_data_lookups: Vec<std::sync::Arc<dyn SharedDataLookup>>,
    /// Optional per-unit dependency collection. Forked/cloned modules share
    /// the collector so later lowering cannot lose a canonical data lookup.
    data_lookups: Option<Rc<std::cell::RefCell<std::collections::HashSet<usize>>>>,
    pub memories: HashMap<Name, (i32, Option<i32>)>,
    pub function_tables: IndexMap<Name, StaticFunctionTable>,
    /// Declare function tables without a maximum, so that separately
    /// compiled units can append to them.
    pub growable_tables: bool,
    /// Private definitions called only by direct calls. Omitting their
    /// declarative elements avoids allocating unused per-instance funcrefs.
    pub direct_only: &'static [&'static str],
    /// Bounded collector-visible scratch tables, owned by the runtime instance.
    pub reference_tables: std::collections::BTreeMap<Name, (u32, u32)>,
    /// Where an earlier version of this unit placed each string
    /// (offscript's layout records): a string placed for the first time
    /// goes there instead of after the data. The caller keeps every hinted
    /// range clear of other placements (it starts `data_offset` after them).
    /// Keyed by `data_hint_key` of the bytes; a hint is followed only for
    /// bytes of the length it was recorded for.
    pub data_hints: Option<Rc<std::collections::HashMap<(u64, u32), usize>>>,
    /// The same for raw data placed with `add_raw_data_hinted`: each
    /// content's earlier addresses, used once each.
    pub raw_hints: Option<Rc<RefCell<std::collections::HashMap<(u64, u32), Vec<usize>>>>>,
    /// Hinted addresses already given out: two strings whose keys collide
    /// never share one.
    pub data_hints_taken: std::collections::HashSet<usize>,
    /// Position-independent unit constants; ordinary programs leave these unset.
    pub unit_data_base: Option<usize>,
    pub unit_table_base: Option<usize>,
    pub unit_initializers: Vec<WatInstruction>,
    /// Address words in raw unit data, with tag bits preserved during relocation.
    pub unit_data_relocations: DataRelocations,
    /// Extended source descriptor ID words, before namespace binding.
    pub unit_lazy_sites: Option<Vec<usize>>,
    /// Uses hidden in outlined records/bytecode: (virtual address, value only).
    pub unit_name_uses: offscript_preparation_buffer::Table<(u32, bool)>,
    /// Name ids of the bindings in environment entry slots that a function
    /// reads through an entries local (`$fs_outer_entries_<depth>`,
    /// `$fs_own_entries`): function name -> (entries local, `i32.const`
    /// index, name id). Only names of JS functions, for call sites whose
    /// callee is such a read; every use is guarded on the value read.
    pub slot_names: std::sync::Arc<HashMap<Name, Vec<(Name, i32, i32)>>>,
    /// Static property and binding name operands from `{property: identifier}`.
    /// Compilation hints only; they carry no runtime identity or roots.
    pub literal_binding_aliases: Vec<(i32, i32)>,
}

// SlotMap uses odd nonzero generations. Reserve the high generation bit for
// unit keys after freezing; existing keys keep their identity in the base.
fn tag_unit(key: FunctionKey) -> FunctionKey {
    use slotmap::Key;
    slotmap::KeyData::from_ffi(key.data().as_ffi() | (1 << 63)).into()
}
fn untag_unit(key: FunctionKey) -> FunctionKey {
    use slotmap::Key;
    slotmap::KeyData::from_ffi(key.data().as_ffi() & !(1 << 63)).into()
}
fn is_tagged_unit_key(key: FunctionKey) -> bool {
    use slotmap::Key;
    key.data().as_ffi() & (1 << 63) != 0
}
/// Identity of a module's frozen runtime definitions (`WatModule::frozen_handle`).
#[derive(Clone)]
pub struct FrozenHandle(Rc<FrozenFunctions>);
impl FrozenHandle {
    /// Whether `module` forks exactly these frozen definitions.
    pub fn is(&self, module: &WatModule) -> bool {
        module.frozen_functions.as_ref().is_some_and(|frozen| Rc::ptr_eq(frozen, &self.0))
    }
}

#[derive(Debug, Clone)]
struct FrozenFunctions {
    functions: SlotMap<FunctionKey, Rc<WatFunction>>,
    keys: Vec<FunctionKey>,
    names: HashMap<Name, FunctionKey, foldhash::fast::RandomState>,
}

/// The key of `bytes` in `WatModule::data_hints`: a hash and the length.
pub fn data_hint_key(bytes: &[u8]) -> (u64, u32) {
    // FNV-1a, 64 bits: stable across builds and processes.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &byte in bytes {
        hash = (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
    }
    (hash, bytes.len() as u32)
}

impl WatModule {
    pub fn declares_funcref(&self, function: &WatFunction) -> bool {
        !self.direct_only.contains(&function.name.as_str())
    }

    /// The order of defined VM globals. A linked Browser runtime exports its
    /// realm bank in field order. Keep those mutable cells next to each other
    /// so a switch can move consecutive values and preserve all import aliases.
    pub fn globals_in_definition_order(&self) -> Vec<(&String, &Global)> {
        let mut globals: Vec<_> = self.globals.iter().collect();
        if self.globals.contains_key("$fs_bank_transfer") {
            let bank: HashMap<_, _> = self.exports.iter()
                .filter(|(name, kind, _)| kind == "global" && name.starts_with("bank/"))
                .enumerate().map(|(i, (_, _, name))| (name.as_str(), i)).collect();
            globals.sort_unstable_by_key(|(name, _)| (bank.get(name.as_str()).copied(), name.as_str()));
        } else {
            globals.sort_unstable_by(|(a, _), (b, _)| a.cmp(b));
        }
        globals
    }

    pub fn new() -> Self {
        WatModule {
            tags: Default::default(),
            types: Default::default(),
            imports: Default::default(),
            functions: SlotMap::with_key(),
            exports: Vec::new(),
            globals: Default::default(),
            data: Default::default(),
            packed_data: None,
            staged_packed_data: false,
            packed_name_offsets: None,
            name_segment: None,
            inherited_data: None,
            raw_data: Default::default(),
            data_literal_keys: Vec::new(),
            data_offset: 100,
            data_offsets: DataOffsets::default(),
            shared_data_offsets: Vec::new(),
            shared_data_lookups: Vec::new(),
            data_lookups: None,
            memories: HashMap::new(),
            function_tables: IndexMap::new(),
            growable_tables: false,
            direct_only: &[],
            reference_tables: Default::default(),
            data_hints: None,
            raw_hints: None,
            data_hints_taken: Default::default(),
            unit_data_base: None, unit_table_base: None, unit_initializers: Vec::new(), unit_data_relocations: DataRelocations::default(), unit_lazy_sites: None, unit_name_uses: offscript_preparation_buffer::table(),
            slot_names: Default::default(),
            literal_binding_aliases: Vec::new(),
            function_keys: Default::default(),
            function_names: HashMap::default(),
            frozen_functions: None,
            frozen_overrides: Default::default(),
        }
    }

    /// Keep immutable runtime segments available to reverse-name analyses,
    /// while writes append only to this unit's own data table.
    pub fn freeze_data(&mut self) {
        if self.data.is_empty() { return; }
        let mut data = std::mem::take(&mut self.data);
        if let Some(prefix) = self.inherited_data.take() {
            let mut combined: Vec<_> = prefix.into_iter().collect();
            combined.extend(data);
            data = combined.into();
        }
        self.inherited_data = Some(data);
    }
    pub fn all_data(&self) -> impl Iterator<Item=&(usize, Vec<u8>)> {
        self.inherited_data.iter().flat_map(|data| data.iter()).chain(self.data.iter())
    }

    /// Keys of this unit's definitions, in insertion order.
    pub fn function_keys(&self) -> Vec<FunctionKey> { self.function_keys.clone() }

    /// Place selected definitions together without changing keys, names or
    /// their relative order. References remain symbolic until encoding.
    pub fn prioritize_functions(&mut self, mut selected: impl FnMut(&WatFunction) -> bool) {
        let functions = &self.functions;
        self.function_keys.sort_by_key(|key| !selected(&functions[untag_unit(*key)]));
    }

    pub fn add_function(&mut self, function: WatFunction) -> FunctionKey {
        let name = function.name.clone();
        let key = self.functions.insert(Rc::new(function));
        assert!(!is_tagged_unit_key(key), "unit function generation exhausted");
        let key = if self.frozen_functions.is_some() { tag_unit(key) } else { key };
        self.function_keys.push(key);
        self.function_names.entry(name).or_insert(key);
        key
    }

    pub fn retain_functions(&mut self, mut keep: impl FnMut(&WatFunction) -> bool) {
        assert!(self.frozen_functions.is_none(), "cannot remove functions from a frozen module");
        let mut functions = std::mem::take(&mut self.functions);
        let keys = std::mem::take(&mut self.function_keys);
        self.function_names.clear();
        for key in keys {
            if let Some(function) = functions.remove(key) {
                if keep(&function) {
                    self.add_function(Rc::try_unwrap(function).unwrap_or_else(|shared| (*shared).clone()));
                }
            }
        }
    }

    pub fn retain_defined_functions(&mut self, mut keep: impl FnMut(&WatFunction) -> bool) {
        if self.frozen_functions.is_none() { self.retain_functions(keep); return; }
        let functions = &mut self.functions;
        let names = &mut self.function_names;
        self.function_keys.retain(|key| {
            if keep(&functions[untag_unit(*key)]) { return true; }
            let function = functions.remove(untag_unit(*key)).unwrap();
            if names.get(&function.name) == Some(key) { names.remove(&function.name); }
            false
        });
    }

    pub fn functions_mut(&mut self) -> Vec<&mut WatFunction> {
        self.functions.values_mut().map(Rc::make_mut).collect()
    }
    pub fn functions(&self) -> Vec<&WatFunction> {
        self.function_keys.iter().map(|key| &*self.functions[untag_unit(*key)]).collect()
    }
    pub fn all_functions(&self) -> Vec<&WatFunction> {
        let mut functions = Vec::with_capacity(self.frozen_functions.as_ref().map_or(0, |f| f.keys.len()) + self.functions.len());
        if let Some(frozen) = &self.frozen_functions {
            functions.extend(frozen.keys.iter().map(|key| self.get_function_by_key_unchecked(*key)));
        }
        functions.extend(self.functions.values().map(|f| &**f));
        functions
    }
    pub fn all_functions_mut(&mut self) -> Vec<&mut WatFunction> {
        if let Some(frozen) = &self.frozen_functions {
            for key in &frozen.keys {
                self.frozen_overrides.entry(*key).or_insert_with(|| frozen.functions[untag_unit(*key)].clone());
            }
        }
        self.frozen_overrides.values_mut().chain(self.functions.values_mut()).map(Rc::make_mut).collect()
    }
    pub fn rename_function(&mut self, from: &str, to: &str) -> anyhow::Result<()> {
        let key = self.get_function_key_any(from).ok_or_else(|| anyhow::anyhow!("Could not find function {from}"))?;
        let to: Name = to.strip_prefix('$').unwrap_or(to).into();
        self.get_function_by_key_unchecked_mut(key).name = to.clone();
        self.function_names.remove(crate::NameText::new(from.strip_prefix('$').unwrap_or(from)));
        self.function_names.insert(to, key);
        Ok(())
    }

    /// Freeze a runtime once. Forks share its indexes and only own new definitions
    /// and explicit overrides. No runtime-sized index is copied on insertion.
    pub fn freeze_functions(&mut self) {
        if self.frozen_functions.is_some() {
            assert!(self.functions.is_empty(), "cannot refreeze unit definitions");
            return;
        }
        self.frozen_functions = Some(Rc::new(FrozenFunctions {
            functions: std::mem::take(&mut self.functions),
            keys: std::mem::take(&mut self.function_keys),
            names: std::mem::take(&mut self.function_names),
        }));
    }
    /// The frozen runtime definitions this module forks, as a handle that
    /// compares by identity and keeps them alive.
    pub fn frozen_handle(&self) -> Option<FrozenHandle> {
        self.frozen_functions.clone().map(FrozenHandle)
    }
    /// The frozen definitions in `all_functions` order, ignoring overrides.
    pub fn frozen_base_functions(&self) -> impl Iterator<Item = &WatFunction> {
        self.frozen_functions.iter().flat_map(|frozen| frozen.keys.iter().map(|key| &*frozen.functions[untag_unit(*key)]))
    }
    /// Overridden frozen definitions: (the frozen base, the current definition).
    pub fn frozen_overridden(&self) -> impl Iterator<Item = (&WatFunction, &WatFunction)> {
        let frozen = self.frozen_functions.as_ref();
        self.frozen_overrides.iter().filter_map(move |(key, current)| {
            Some((&**frozen?.functions.get(untag_unit(*key))?, &**current))
        })
    }
    /// The module's own definitions, in `all_functions` order (after the
    /// frozen ones).
    pub fn own_function_values(&self) -> impl Iterator<Item = &WatFunction> {
        self.functions.values().map(|f| &**f)
    }
    pub fn is_frozen(&self, name: &str) -> bool {
        self.get_function_key_any(name).is_some_and(|key| self.frozen_functions.is_some() && !is_tagged_unit_key(key))
    }
    pub fn get_function_by_key_unchecked(&self, key: FunctionKey) -> &WatFunction {
        if self.frozen_functions.is_some() && !is_tagged_unit_key(key) {
            self.frozen_overrides.get(&key).map(|f| &**f).unwrap_or_else(|| &self.frozen_functions.as_ref().unwrap().functions[untag_unit(key)])
        } else { &self.functions[untag_unit(key)] }
    }
    pub fn get_function_by_key_unchecked_mut(&mut self, key: FunctionKey) -> &mut WatFunction {
        if self.frozen_functions.is_some() && !is_tagged_unit_key(key) {
            let frozen = self.frozen_functions.as_ref().expect("frozen function");
            Rc::make_mut(self.frozen_overrides.entry(key).or_insert_with(|| frozen.functions[untag_unit(key)].clone()))
        } else { Rc::make_mut(self.functions.get_mut(untag_unit(key)).expect("invalid SlotMap key used")) }
    }
    fn get_function_key_any(&self, name: &str) -> Option<FunctionKey> {
        let name = name.strip_prefix('$').unwrap_or(name);
        if let Some(key) = self.function_names.get(crate::NameText::new(name)) {
            if self.get_function_by_key_unchecked(*key).name == name { return Some(*key); }
        }
        if let Some(key) = self.frozen_functions.as_ref().and_then(|f| f.names.get(crate::NameText::new(name))) {
            if self.get_function_by_key_unchecked(*key).name == name { return Some(*key); }
        }
        // Frozen names cannot change except through this small override map.
        // A missing ABI lookup must not rescan the runtime.
        self.frozen_overrides.iter().find_map(|(key, f)| (f.name == name).then_some(*key))
            .or_else(|| self.function_keys.iter().copied().find(|key| self.functions[untag_unit(*key)].name == name))
    }
    pub fn get_function_key(&self, name: &str) -> Option<FunctionKey> {
        self.get_function_key_any(name).filter(|key| self.frozen_functions.is_none() || is_tagged_unit_key(*key))
    }
    pub fn get_function(&self, name: &str) -> Option<&WatFunction> {
        self.get_function_key_any(name).map(|key| self.get_function_by_key_unchecked(key))
    }
    pub fn get_function_exact(&self, name: &str) -> Option<&WatFunction> {
        let name = name.strip_prefix('$').unwrap_or(name);
        let key = self.function_names.get(crate::NameText::new(name))
            .or_else(|| self.frozen_functions.as_ref().and_then(|f| f.names.get(crate::NameText::new(name))))?;
        let function = self.get_function_by_key_unchecked(*key);
        (function.name == name).then_some(function)
    }
    pub fn get_function_mut(&mut self, name: &str) -> Option<&mut WatFunction> {
        let key = self.get_function_key_any(name)?;
        Some(self.get_function_by_key_unchecked_mut(key))
    }

    pub fn add_type(&mut self, name: impl Into<Name>, ty: WasmType) {
        self.types.push(TypeDefinition::Type(name.into(), ty));
    }

    /// An address remains symbolic through optimization and becomes an immutable
    /// import when a separately compiled unit is emitted. Numeric JS constants
    /// never pass through this API, even if their value equals an address.
    pub fn data_address(&mut self, value: i32) -> WatInstruction {
        // Private lexical binding keys are tagged integers, not addresses.
        // They must stay constants so lexical-local analysis can consume them.
        if self.unit_data_base.is_some_and(|base| value >= 0 && value as usize >= base && (value as usize) < self.data_offset) {
            self.unit_constant("data", value, value)
        } else { WatInstruction::I32Const(value) }
    }
    /// The address of a position-independent unit's key table: one word per
    /// unit name, which its linker fills with the name's address in the
    /// realm (`$fs_data_literal_keyed`). Only units with `unit_data_base`.
    pub fn unit_key_table(&mut self) -> WatInstruction {
        let name = "$fs_unit_key_table";
        self.globals.entry(name.into()).or_insert_with(|| Global {
            name: name.into(), ty: WasmType::I32, mutable: false, init: vec![WatInstruction::I32Const(0)],
        });
        WatInstruction::GlobalGet(name.into())
    }
    pub fn code_address(&mut self, value:i32)->WatInstruction {
        if self.unit_table_base.is_some_and(|base|value>=0 && value as usize>=base) {
            self.unit_constant("code",value,value)
        } else { WatInstruction::I32Const(value) }
    }
    pub fn source_address(&mut self, address:i32)->WatInstruction {
        if self.unit_data_base.is_some_and(|base|address>=0 && address as usize>=base) {self.unit_constant("source",address,address)}
        else {WatInstruction::I32Const(address)}
    }
    fn unit_constant(&mut self,kind:&str,id:i32,value:i32)->WatInstruction {
        let name=format!("$fs_unit_{kind}_{id}");
        // Most uses repeat a name already referenced by this unit. Borrow the
        // lookup key rather than allocate another owned key on every hit.
        if !self.globals.contains_key(&name) {
            self.globals.insert(name.clone(),Global{name:name.clone(),ty:WasmType::I32,mutable:false,init:vec![WatInstruction::I32Const(value)]});
        }
        WatInstruction::GlobalGet(name.into())
    }
    /// Start a data-only unit. Its bytes are consumed with `take_packed_data`,
    /// never encoded as this module's native data segments. No hinted placement
    /// or inherited segments can overlap this append-only address range.
    pub fn pack_data(&mut self) {
        assert!(self.data.is_empty() && self.inherited_data.is_none());
        assert!(self.data_offsets.is_empty() && self.raw_data.is_empty());
        assert!(self.data_hints.is_none() && self.raw_hints.is_none());
        assert!(self.packed_data.is_none());
        self.packed_data = Some((self.data_offset, Vec::new()));
    }

    /// Stage a data-only unit's owned segments until `take_packed_data` knows
    /// the exact payload size. Raw segments remain in `data` for patching;
    /// canonical names have their sole owner in `data_offsets`.
    pub fn stage_packed_data(&mut self) {
        self.pack_data();
        self.staged_packed_data = true;
    }

    /// Stage a data-only payload with compact lookup keys. Canonical names
    /// are returned by `take_packed_data`, rather than exposed in data_offsets.
    pub fn stage_compact_packed_data(&mut self) {
        self.stage_packed_data();
        self.packed_name_offsets = Some(HashMap::default());
    }

    pub fn reserve_data_names(&mut self, additional: usize) {
        if let Some(names) = &mut self.packed_name_offsets { names.reserve(additional); }
        else { self.data_offsets.reserve(additional); }
    }

    pub fn is_packed_data(&self) -> bool { self.packed_data.is_some() }

    /// Once placement sizes are known, release staged raw segments and append
    /// subsequent bodies directly to a single reserved payload. Names keep
    /// their lookup owners until finalization. Ordinary modules are unchanged.
    pub fn reserve_packed_placement(&mut self, additional: usize) {
        if !self.staged_packed_data { return; }
        let (base, bytes) = self.packed_data.as_mut().expect("staged packed unit");
        let len = self.data_offset.next_multiple_of(4) - *base;
        // The parse arena is dead before direct placement begins. Borrow its
        // touched pages here, before this early reservation bypasses the staged
        // finalizer's pool acquisition. This remains the payload's sole owner;
        // finalization still shrinks spare capacity before the unit escapes.
        let capacity = len.checked_add(additional).expect("packed placement overflow");
        debug_assert!(bytes.is_empty());
        *bytes = offscript_preparation_buffer::take_packed(capacity);
        bytes.resize(len, 0);
        let mut write = |offset: usize, content: &[u8]| {
            let at = offset.checked_sub(*base).expect("packed address before base");
            bytes[at..at + content.len()].copy_from_slice(content);
        };
        for (at, content) in std::mem::take(&mut self.data) { write(at, &content); }
        let end = *base + len;
        if let Some(names) = &self.packed_name_offsets {
            for (content, &at) in names { if at >= *base && at < end { write(at, content); } }
        } else {
            for (content, &at) in &self.data_offsets { write(at, content); }
        }
        self.staged_packed_data = false;
    }

    /// The contiguous payload, when this unit uses immediate packing.
    /// Staged units expose their raw segments through `data` until finalization.
    pub fn packed_data(&self) -> Option<(usize, &[u8])> {
        if self.staged_packed_data { return None; }
        self.packed_data.as_ref().map(|(base, bytes)| (*base, bytes.as_slice()))
    }

    /// Requested bytes held by the packed payload (length, capacity).
    pub fn packed_data_usage(&self) -> Option<(usize, usize)> {
        self.packed_data.as_ref().map(|(_, bytes)| (bytes.len(), bytes.capacity()))
    }

    pub fn packed_data_mut(&mut self) -> Option<(usize, &mut [u8])> {
        if self.staged_packed_data { return None; }
        self.packed_data.as_mut().map(|(base, bytes)| (*base, bytes.as_mut_slice()))
    }

    /// Transfer the final bytes and the lookup keys themselves to the unit.
    /// Names remain in address order, including empty names' unique addresses.
    pub fn take_packed_data(&mut self) -> (Vec<u8>, Vec<(usize, Vec<u8>)>) {
        if std::env::var_os("PROBE_ALLOCATIONS").is_some() {
            if self.staged_packed_data {
                eprintln!("allocation-staged: final-bytes={}; raw len={} cap={}; segment-table len={} cap={}",
                    self.data_offset.next_multiple_of(4) - self.packed_data.as_ref().unwrap().0,
                    self.data.iter().map(|(_, data)| data.len()).sum::<usize>(),
                    self.data.iter().map(|(_, data)| data.capacity()).sum::<usize>(),
                    self.data.len(), self.data.capacity());
            }
            let (names, capacity, name_bytes, entry_bytes) = if let Some(names) = &self.packed_name_offsets {
                (names.len(), names.capacity(), names.keys().map(|name| name.len()).sum::<usize>(),
                    std::mem::size_of::<(Box<[u8]>, usize)>())
            } else {
                (self.data_offsets.len(), self.data_offsets.capacity(), self.data_offsets.keys().map(|name| name.capacity()).sum::<usize>(),
                    std::mem::size_of::<(Vec<u8>, usize)>())
            };
            eprintln!("allocation-packed: {:?}; name-map len={} cap={}; name-bytes={}; entry-bytes={}; relocations len={} cap={}; name-uses len={} cap={}",
                self.packed_data_usage(), names, capacity, name_bytes, entry_bytes,
                self.unit_data_relocations.len(), self.unit_data_relocations.capacity(),
                self.unit_name_uses.len(), self.unit_name_uses.capacity());
        }
        // Names are final. Release their lookup buckets before allocating the
        // payload and reuse the required address ordering for sequential writes.
        let mut names: Vec<_> = if let Some(names) = self.packed_name_offsets.take() {
            names.into_iter().map(|(bytes, at)| (at, bytes.into_vec())).collect()
        } else {
            std::mem::take(&mut self.data_offsets).into_iter().map(|(bytes, at)| (at, bytes)).collect()
        };
        names.sort_unstable_by_key(|(at, _)| *at);
        let (base, mut bytes) = self.packed_data.take().expect("packed data unit");
        let len = self.data_offset.next_multiple_of(4) - base;
        if std::mem::take(&mut self.staged_packed_data) {
            bytes = offscript_preparation_buffer::take_packed(len);
            let mut append = |offset: usize, content: &[u8]| {
                let at = offset.checked_sub(base).expect("packed address before base");
                assert!(at >= bytes.len(), "overlapping staged data");
                bytes.resize(at, 0);
                bytes.extend_from_slice(content);
            };
            // Names in a separate segment (`name_segment`) are not part of it.
            let end = base + len;
            let mut pending_names = names.iter().filter(|(at, _)| *at >= base && *at < end).peekable();
            for (offset, content) in std::mem::take(&mut self.data) {
                while pending_names.peek().is_some_and(|(at, _)| *at < offset) {
                    let (at, name) = pending_names.next().unwrap();
                    append(*at, name);
                }
                append(offset, &content);
            }
            for (at, name) in pending_names { append(*at, name); }
        }
        bytes.resize(len, 0);
        // The unit may outlive this compiler request. Do not retain geometric
        // growth capacity in every cached script payload.
        bytes.shrink_to_fit();
        (bytes, names)
    }

    fn append_packed(&mut self, offset: usize, content: &[u8]) {
        let (base, bytes) = self.packed_data.as_mut().expect("packed data unit");
        let at = offset.checked_sub(*base).expect("packed address before base");
        assert!(at >= bytes.len(), "overlapping packed data");
        bytes.resize(at, 0);
        bytes.extend_from_slice(content);
    }

    pub fn add_data(&mut self, content: Vec<u8>) -> (usize, usize) {
        if let Some(offset) = self.data_offset_of(&content) {
            (offset, content.len())
        } else {
            self.place_data(content)
        }
    }

    /// Borrow during lookup; only a missing canonical name needs owned bytes.
    pub fn add_data_bytes(&mut self, content: &[u8]) -> (usize, usize) {
        if let Some(offset) = self.data_offset_of(content) {
            (offset, content.len())
        } else {
            self.place_data(content.to_vec())
        }
    }

    fn place_data(&mut self, content: Vec<u8>) -> (usize, usize) {
        let len = content.len();
        if let Some(hinted) = self
            .data_hints
            .as_ref()
            .and_then(|hints| hints.get(&data_hint_key(&content)).copied())
            .filter(|hinted| self.data_hints_taken.insert(*hinted))
        {
            self.data_offsets.insert(content.clone(), hinted);
            self.data.push((hinted, content));
            (hinted, len)
        } else if let Some(at) = self.name_segment.filter(|_| self.packed_data.is_some()) {
            let len = content.len();
            if let Some(names) = &mut self.packed_name_offsets {
                names.insert(content.into_boxed_slice(), at);
            } else { self.data_offsets.insert(content, at); }
            self.name_segment = Some(at + if len == 0 { 4 } else { len.next_multiple_of(4) });
            (at, len)
        } else {
            self._add_data_raw(self.data_offset, content)
        }
    }

    /// The offset at which `content` is placed: by this module, or by one
    /// whose offsets it shares (`shared_data_offsets`).
    pub fn data_offset_of(&self, content: &[u8]) -> Option<usize> {
        let offset = self.packed_name_offsets.as_ref().and_then(|names| names.get(content))
            .or_else(|| self.data_offsets.get(content))
            .or_else(|| self.shared_data_offsets.iter().find_map(|offsets| offsets.get(content)))
            .copied()
            .or_else(|| self.shared_data_lookups.iter().find_map(|lookup| lookup.offset(content)));
        if let (Some(lookups), Some(offset)) = (&self.data_lookups, offset) {
            lookups.borrow_mut().insert(offset);
        }
        offset
    }

    /// Track successful data lookups across this unit and its clones. The
    /// caller distinguishes its own data from external canonical names.
    /// Failed add_data lookups emit new segments, whose collisions a loader
    /// must validate separately. Query-only negative lookups need their own
    /// dependency representation if they ever influence unit generation.
    pub fn track_data_lookups(&mut self) -> Rc<std::cell::RefCell<std::collections::HashSet<usize>>> {
        let lookups = Rc::new(std::cell::RefCell::new(std::collections::HashSet::new()));
        self.data_lookups = Some(lookups.clone());
        lookups
    }

    /// Place bytes that are not a string (see `raw_data`), never shared with
    /// other data; returns their offset.
    pub fn add_raw_data(&mut self, content: Vec<u8>) -> usize {
        let offset = self.data_offset;
        let len = content.len();
        if self.packed_data.is_some() && !self.staged_packed_data {
            self.append_packed(offset, &content);
        } else {
            self.data.push((offset, content));
        }
        self.raw_data.insert(offset);
        self.data_offset += len.max(1).next_multiple_of(4);
        offset
    }

    /// Encode a raw segment in final packed storage. Ordinary and staged
    /// segments keep the established owned-buffer path. The writer sees zeroed
    /// bytes and must not change their length.
    pub fn add_raw_data_with(&mut self, len: usize, write: impl FnOnce(&mut [u8])) -> usize {
        let offset = self.data_offset;
        if self.packed_data.is_none() || self.staged_packed_data {
            let mut content = vec![0; len];
            write(&mut content);
            return self.add_raw_data(content);
        }
        let (base, bytes) = self.packed_data.as_mut().unwrap();
        let at = offset.checked_sub(*base).expect("packed address before base");
        assert!(at >= bytes.len(), "overlapping packed data");
        let end = at.checked_add(len).expect("raw data size overflow");
        bytes.resize(end, 0);
        write(&mut bytes[at..end]);
        self.raw_data.insert(offset);
        self.data_offset += len.max(1).next_multiple_of(4);
        offset
    }

    /// `add_raw_data`, at an address `raw_hints` keeps for these bytes if
    /// one is left.
    pub fn add_raw_data_hinted(&mut self, content: Vec<u8>) -> usize {
        let hinted = self
            .raw_hints
            .as_ref()
            .and_then(|hints| hints.borrow_mut().get_mut(&data_hint_key(&content)).and_then(Vec::pop))
            .filter(|hinted| self.data_hints_taken.insert(*hinted));
        match hinted {
            Some(offset) => {
                self.data.push((offset, content));
                self.raw_data.insert(offset);
                offset
            }
            None => self.add_raw_data(content),
        }
    }

    /// Whether the segment at `offset` is a string (not `raw_data`).
    pub fn is_name(&self, offset: usize) -> bool {
        !self.raw_data.contains(&offset)
    }

    pub fn _add_data_raw(&mut self, offset: usize, content: Vec<u8>) -> (usize, usize) {
        let len = content.len();
        if self.packed_data.is_some() {
            if !self.staged_packed_data { self.append_packed(offset, &content); }
            if let Some(names) = &mut self.packed_name_offsets {
                names.insert(content.into_boxed_slice(), offset);
            } else { self.data_offsets.insert(content, offset); }
        } else {
            self.data_offsets.insert(content.clone(), offset);
            self.data.push((offset, content));
        }
        // Empty segments still need a unique aligned offset: the generated
        // data-offset table resolves strings by offset alone, so an empty
        // string must not share its offset with the next non-empty string.
        let increment = if len == 0 {
            4
        } else if len % 4 == 0 {
            len
        } else {
            // some runtimes expect all data aligned to 4 bytes
            len + (4 - len % 4)
        };
        self.data_offset += increment;

        (offset, len)
    }

    pub fn add_memory(&mut self, label: impl Into<Name>, size: i32, max_size: Option<i32>) {
        self.memories.insert(label.into(), (size, max_size));
    }

    pub fn add_export(
        &mut self,
        export_name: impl Into<String>,
        export_type: impl Into<String>,
        name: impl Into<Name>,
    ) {
        self.exports
            .push((export_name.into(), export_type.into(), name.into()));
    }

    pub fn add_import(
        &mut self,
        namespace: impl Into<String>,
        name: impl Into<String>,
        ty: WasmType,
    ) {
        self.imports.push((namespace.into(), name.into(), ty));
    }

    pub fn get_type_by_name(&self, search_name: &str) -> Option<WasmType> {
        for ty in &self.types {
            match ty {
                TypeDefinition::Rec(types) => {
                    for (name, ty) in types {
                        if search_name == name {
                            return Some(ty.clone());
                        }
                    }
                }
                TypeDefinition::Type(name, ty) => {
                    if search_name == name {
                        return Some(ty.clone());
                    }
                }
            }
        }

        None
    }

    pub fn append(&mut self, other: &mut Self) {
        self.types.append(&mut other.types);
        self.function_tables.append(&mut other.function_tables);
        self.reference_tables.append(&mut other.reference_tables);
        self.tags.append(&mut other.tags);
        self.imports.append(&mut other.imports);
        for function in other.functions() {
            self.add_function(function.clone());
        }
        self.exports.append(&mut other.exports);
    }

    pub fn cursor<'a>(&'a mut self) -> cursor::InstructionsCursor<'a> {
        cursor::InstructionsCursor::new(self)
    }
}

impl fmt::Display for WatModule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "(module")?;
        // Imports
        for (module, name, type_) in &self.imports {
            let type_str = match type_ {
                WasmType::Func { name, signature } => {
                    let params_str = signature
                        .params
                        .iter()
                        .map(|(_, ty)| format!("(param {ty})"))
                        .collect::<Vec<String>>()
                        .join(" ");
                    let result_option = signature
                        .result
                        .as_ref()
                        .map(|result| format!("(result {result})"));
                    let signature_str = vec![name.as_ref().map(ToString::to_string), Some(params_str), result_option]
                        .into_iter()
                        .flatten()
                        .collect::<Vec<String>>()
                        .join(" ");
                    format!("(func {signature_str})")
                }
                _ => type_.to_string(),
            };
            writeln!(f, "  (import \"{}\" \"{}\" {})", module, name, type_str)?;
        }

        // Memories. `$memory` stays memory 0, which data segments and
        // unlabeled memory instructions use; others follow in name order.
        let mut memories: Vec<_> = self.memories.iter().collect();
        memories.sort_unstable_by_key(|(label, _)| (label.as_str() != "$memory", label.as_str()));
        for (label, (size, max_size)) in memories {
            let max_size = if let Some(max_size) = max_size {
                format!("{max_size}")
            } else {
                "".into()
            };
            writeln!(f, "  (memory {label} {size} {max_size})")?;
        }

        // Tags
        for (label, typeidx) in &self.tags {
            writeln!(f, "  (tag {label} (type {typeidx}))")?;
        }

        // Types
        for ty in &self.types {
            writeln!(f, "  {ty}")?;
        }

        for (name, table) in &self.function_tables {
            let count = table.functions.len();
            if self.growable_tables || table.growable {
                writeln!(f, "  (table {name} {count} (ref null {}))", table.signature)?;
            } else {
                writeln!(f, "  (table {name} {count} {count} (ref null {}))", table.signature)?;
            }
            write!(f, "  (elem (table {name}) (i32.const 0) (ref {})", table.signature)?;
            for function in &table.functions {
                write!(f, " (ref.func {function})")?;
            }
            writeln!(f, ")")?;
        }

        for (name, (initial, maximum)) in &self.reference_tables {
            writeln!(f, "  (table {name} {initial} {maximum} anyref)")?;
        }

        // Data
        for (offset, data) in merged_data_segments(&self.data) {
            write!(f, "  (data (i32.const {}) \"", offset)?;
            for byte in data.iter() {
                write!(f, "\\{:02x}", byte)?;
            }
            writeln!(f, "\")")?;
        }

        // Globals
        for (name, global) in self.globals_in_definition_order() {
            let ty = &global.ty;
            let init_instructions = global
                .init
                .iter()
                .map(|i| i.to_string())
                .collect::<Vec<String>>()
                .join(" ");

            let ty_str = if global.mutable {
                format!("(mut {ty})")
            } else {
                format!("{ty}")
            };
            writeln!(f, "  (global {name} {ty_str} {init_instructions})")?;
        }

        // Function declarations
        for function in &self.functions() {
            if self.declares_funcref(function) {
                writeln!(f, "  (elem declare func ${})", function.name)?;
            }
        }

        // Functions
        for function in &self.functions() {
            write!(Indented::new(f), "{function}")?;
        }

        // Exports
        for (name, export_type, internal_name) in &self.exports {
            writeln!(f, "  (export \"{name}\" ({export_type} {internal_name}))",)?;
        }

        writeln!(f, ")")?;

        Ok(())
    }
}

/// The largest run of zero bytes worth writing to join two data segments: an
/// active segment's header (flags, `i32.const` offset, `end`, length) takes
/// about this many bytes in the binary.
const DATA_GAP_FILL: usize = 8;

/// The module's active data segments with neighbours joined. Memory starts
/// zeroed and the bytes keep their addresses, so the initial memory is the
/// same, and code, name tables and other offsets into it are unaffected; the
/// segments become fewer (one per string or table before) and the binary
/// smaller. Gaps of at most `DATA_GAP_FILL` bytes (alignment padding, the
/// reserved slots of empty strings) are written as zeros. That is only
/// correct when no segment overlaps another, since a gap's zeros would then
/// overwrite an earlier segment's bytes, so with any overlap the segments are
/// kept as they are.
pub fn merged_data_segments(data: &[(usize, Vec<u8>)]) -> Vec<(usize, std::borrow::Cow<'_, [u8]>)> {
    use std::borrow::Cow;
    let mut order: Vec<&(usize, Vec<u8>)> = data.iter().filter(|(_, bytes)| !bytes.is_empty()).collect();
    order.sort_by_key(|(offset, _)| *offset);
    let disjoint = order.windows(2).all(|pair| pair[0].0 + pair[0].1.len() <= pair[1].0);
    if !disjoint {
        return data.iter().map(|(offset, bytes)| (*offset, Cow::Borrowed(bytes.as_slice()))).collect();
    }
    let mut merged: Vec<(usize, Cow<'_, [u8]>)> = Vec::with_capacity(order.len());
    for (offset, bytes) in order {
        if let Some((start, run)) = merged.last_mut() {
            let end = *start + run.len();
            if *offset - end <= DATA_GAP_FILL {
                let run = run.to_mut();
                run.resize(*offset - *start, 0);
                run.extend_from_slice(bytes);
                continue;
            }
        }
        merged.push((*offset, Cow::Borrowed(bytes.as_slice())));
    }
    merged
}

fn memory_op(f: &mut Formatter<'_>, instr: &str, label: &Option<Name>) -> fmt::Result {
    if let Some(label) = label {
        writeln!(f, "{instr} {label}")
    } else {
        writeln!(f, "{instr}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_segments_merge_without_moving_bytes() {
        let segments = vec![
            (108, vec![5, 6]),
            (100, vec![1, 2, 3]),
            (104, vec![]),
            (104, vec![4]),
            (200, vec![7]),
        ];
        let merged: Vec<_> = merged_data_segments(&segments)
            .into_iter()
            .map(|(offset, bytes)| (offset, bytes.into_owned()))
            .collect();
        // Sorted by offset, gaps of at most DATA_GAP_FILL zero-filled, the
        // empty segment dropped, and a distant segment kept apart.
        assert_eq!(merged, vec![(100, vec![1, 2, 3, 0, 4, 0, 0, 0, 5, 6]), (200, vec![7])]);
        // Overlapping segments keep their order and contents.
        let overlapping = vec![(100, vec![1, 2, 3, 4]), (102, vec![9])];
        let kept: Vec<_> = merged_data_segments(&overlapping)
            .into_iter()
            .map(|(offset, bytes)| (offset, bytes.into_owned()))
            .collect();
        assert_eq!(kept, overlapping);
    }

    #[test]
    fn test_get_function_mut() {
        let mut module = WatModule::new();
        let function = WatFunction::new("foo");
        module.add_function(function);

        let function = module.get_function_mut("foo").unwrap();
        function.set_body(vec![WatInstruction::call("$bar")]);

        let function = module.get_function("foo");

        assert_eq!(
            function.unwrap().body.borrow()[0],
            WatInstruction::call("$bar")
        );
    }

    #[test]
    fn empty_data_reserves_an_aligned_offset_before_nonempty_data() {
        let mut module = WatModule::new();
        let (empty_offset, empty_len) = module.add_data(Vec::new());
        let (a_offset, a_len) = module.add_data(vec![b'a', 0]);

        assert_eq!(empty_len, 0);
        assert_eq!(a_len, 2);
        assert_eq!(a_offset, empty_offset + 4);
        assert_eq!(module.data_offset, a_offset + 4);
        assert_eq!(&*module.data, &vec![(100, Vec::new()), (104, vec![b'a', 0])]);
    }

    #[test]
    fn global_declaration_order_is_deterministic() {
        fn module_with_globals(entries: &[(&str, i32)]) -> WatModule {
            let mut module = WatModule::new();
            for (name, value) in entries {
                module.globals.insert(
                    (*name).into(),
                    Global {
                        name: (*name).into(),
                        ty: WasmType::I32,
                        init: vec![WatInstruction::I32Const(*value)],
                        mutable: false,
                    },
                );
            }
            module
        }

        let forward = module_with_globals(&[("$z", 3), ("$a", 1), ("$m", 2)]);
        let reverse = module_with_globals(&[("$m", 2), ("$z", 3), ("$a", 1)]);
        let forward_wat = forward.to_string();
        let reverse_wat = reverse.to_string();

        assert_eq!(forward_wat, reverse_wat);
        let a = forward_wat.find("(global $a ").unwrap();
        let m = forward_wat.find("(global $m ").unwrap();
        let z = forward_wat.find("(global $z ").unwrap();
        assert!(a < m && m < z);
    }
}
