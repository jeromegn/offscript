//! Builds a module from the compact program that `offscript-wasm-dsl`'s
//! `wasm!` macro produces at expansion time.
//!
//! The macro type-checks and lowers its Rust-like source to instructions
//! while the crate compiles, and emits the result as two byte strings: a
//! table of names and an item stream. Decoding them is a linear pass, so the
//! generated runtime costs rustc a few constant byte strings rather than one
//! expression per instruction, and building it allocates only the IR itself.
//!
//! # Format
//!
//! Unsigned integers are LEB128 (`u`), signed ones SLEB128 (`s`), floats
//! their little-endian bits. A name (`n`) is a `u` index into the name table;
//! an optional name (`o`) is `0` for none or the index plus one. The name
//! table is a `u` count followed by `u`-length-prefixed UTF-8 strings.
//!
//! The item stream is a sequence of items, each a tag byte:
//!
//! | tag | item | fields |
//! |-----|------|--------|
//! | 1 | import | `n` module, `n` field, type (a function type) |
//! | 2 | memory | `n` label, `s` pages |
//! | 3 | export | `n` external name, `n` kind, `n` internal name |
//! | 4 | type | `n` name, type |
//! | 5 | rec group | `u` count, then `n` name and type each |
//! | 6 | tag | `n` name, `n` type name |
//! | 7 | global | `n` name, type, mutability byte, data, instruction list |
//! | 8 | function | `n` name, `u` params (`n` name, type), `u` results (type), data, `u` byte length of the rest, `u` locals (`n` name, type), instruction list |
//!
//! An item's data is a `u` count of `n` texts, the `data!` literals of its
//! code in the order they first occur; each is placed (`add_data`) as its
//! UTF-16 code units, and the code refers to them by position.
//!
//! A type is a byte: [`PRIMITIVE_TYPES`] by position, then `16` reference
//! (`n`), `17` nullable reference (`n`), `18` array (mutability byte,
//! element type), `19` struct (`u` fields: `o` name, type, mutability
//! byte), `20` function (`o` name, `u` params: `o` name, type; then a byte,
//! 1 when a result type follows).
//!
//! An instruction list is a `u` count of instructions. An instruction is an
//! opcode byte: below [`SIMPLE_OPS`]' length it is that operand-free
//! instruction; the memory accesses follow ([`MEMORY_OPS`], with an `o`
//! memory label); the remaining opcodes are listed in [`op`].
//!
//! A function's locals and body are decoded only when
//! [`keep_body`](crate::keep_body) accepts its name; its signature, export
//! and data are always registered, so every text has the same address in a
//! filtered build as in a full one.

use crate::{
    Global, InstructionsList, Name, Nullable, Signature, StructField, TypeDefinition, WasmType,
    WatFunction, WatInstruction as W, WatModule,
};
use std::{cell::RefCell, rc::Rc};

/// Operand-free instructions, by opcode, as they are printed.
pub const SIMPLE_OPS: &[&str] = &[
    "nop", "f64.const inf", "f64.const -inf", "f64.const nan", "f32.floor", "f64.floor",
    "f32.trunc", "f64.trunc", "f32.neg", "f64.neg", "i32.eqz", "i64.eqz", "f32.eqz", "f64.eqz",
    "i32.eq", "i64.eq", "f32.eq", "f64.eq", "i32.ne", "i64.ne", "f32.ne", "f64.ne", "i32.add",
    "i64.add", "f32.add", "f64.add", "i32.sub", "i64.sub", "f32.sub", "f64.sub", "i32.mul",
    "i64.mul", "f32.mul", "f64.mul", "i32.div_s", "i64.div_s", "i32.div_u", "i64.div_u",
    "f32.div", "f64.div", "i32.rem_s", "i64.rem_s", "i32.rem_u", "i64.rem_u", "i32.and",
    "i64.and", "i32.or", "i64.or", "i32.xor", "i64.xor", "i32.lt_s", "i64.lt_s", "i32.lt_u",
    "i64.lt_u", "f32.lt", "f64.lt", "i32.le_s", "i64.le_s", "i32.le_u", "i64.le_u", "f32.le",
    "f64.le", "i32.ge_s", "i64.ge_s", "i32.ge_u", "i64.ge_u", "f32.ge", "f64.ge", "i32.gt_s",
    "i64.gt_s", "i32.gt_u", "i64.gt_u", "f32.gt", "f64.gt", "i32.shl", "i64.shl", "i32.shr_s",
    "i64.shr_s", "i32.shr_u", "i64.shr_u", "i64.extend_i32_s", "i32.wrap_i64",
    "f64.promote_f32", "f32.demote_f64", "f32.convert_i32_s", "f32.convert_i32_u",
    "f32.convert_i64_s", "f32.convert_i64_u", "f64.convert_i32_s", "f64.convert_i32_u",
    "f64.convert_i64_s", "f64.convert_i64_u", "i32.trunc_f32_s", "i32.trunc_f32_u",
    "i32.trunc_f64_s", "i32.trunc_f64_u", "i64.trunc_f32_s", "i64.trunc_f32_u",
    "i64.trunc_f64_s", "i64.trunc_f64_u", "i32.reinterpret_f32", "f32.reinterpret_i32",
    "i64.reinterpret_f64", "f64.reinterpret_i64", "i31.get_s", "i31.get_u", "array.len",
    "return", "drop", "ref.i31", "ref.eq",
];

fn simple(op: usize) -> W {
    const TABLE: [W; 111] = [
        W::Nop, W::F64Inf, W::F64NegInf, W::F64Nan, W::F32Floor, W::F64Floor, W::F32Trunc,
        W::F64Trunc, W::F32Neg, W::F64Neg, W::I32Eqz, W::I64Eqz, W::F32Eqz, W::F64Eqz, W::I32Eq,
        W::I64Eq, W::F32Eq, W::F64Eq, W::I32Ne, W::I64Ne, W::F32Ne, W::F64Ne, W::I32Add,
        W::I64Add, W::F32Add, W::F64Add, W::I32Sub, W::I64Sub, W::F32Sub, W::F64Sub, W::I32Mul,
        W::I64Mul, W::F32Mul, W::F64Mul, W::I32DivS, W::I64DivS, W::I32DivU, W::I64DivU,
        W::F32Div, W::F64Div, W::I32RemS, W::I64RemS, W::I32RemU, W::I64RemU, W::I32And,
        W::I64And, W::I32Or, W::I64Or, W::I32Xor, W::I64Xor, W::I32LtS, W::I64LtS, W::I32LtU,
        W::I64LtU, W::F32Lt, W::F64Lt, W::I32LeS, W::I64LeS, W::I32LeU, W::I64LeU, W::F32Le,
        W::F64Le, W::I32GeS, W::I64GeS, W::I32GeU, W::I64GeU, W::F32Ge, W::F64Ge, W::I32GtS,
        W::I64GtS, W::I32GtU, W::I64GtU, W::F32Gt, W::F64Gt, W::I32Shl, W::I64Shl, W::I32ShrS,
        W::I64ShrS, W::I32ShrU, W::I64ShrU, W::I64ExtendI32S, W::I32WrapI64, W::F64PromoteF32,
        W::F32DemoteF64, W::F32ConvertI32S, W::F32ConvertI32U, W::F32ConvertI64S,
        W::F32ConvertI64U, W::F64ConvertI32S, W::F64ConvertI32U, W::F64ConvertI64S,
        W::F64ConvertI64U, W::I32TruncF32S, W::I32TruncF32U, W::I32TruncF64S, W::I32TruncF64U,
        W::I64TruncF32S, W::I64TruncF32U, W::I64TruncF64S, W::I64TruncF64U,
        W::I32ReinterpretF32, W::F32ReinterpretI32, W::I64ReinterpretF64, W::F64ReinterpretI64,
        W::I31GetS, W::I31GetU, W::ArrayLen, W::Return, W::Drop, W::RefI31, W::RefEq,
    ];
    TABLE[op].clone()
}

/// Linear-memory accesses, by opcode after [`SIMPLE_OPS`].
pub const MEMORY_OPS: &[&str] = &[
    "i32.load", "i64.load", "f32.load", "f64.load", "i32.load8_s", "i32.load8_u",
    "i32.load16_s", "i32.load16_u", "i32.store", "i64.store", "f32.store", "f64.store",
    "i32.store8", "i32.store16",
];

fn memory(op: usize, label: Option<Name>) -> W {
    match op {
        0 => W::I32Load(label),
        1 => W::I64Load(label),
        2 => W::F32Load(label),
        3 => W::F64Load(label),
        4 => W::I32Load8S(label),
        5 => W::I32Load8U(label),
        6 => W::I32Load16S(label),
        7 => W::I32Load16U(label),
        8 => W::I32Store(label),
        9 => W::I64Store(label),
        10 => W::F32Store(label),
        11 => W::F64Store(label),
        12 => W::I32Store8(label),
        _ => W::I32Store16(label),
    }
}

/// The primitive types, by type byte.
pub const PRIMITIVE_TYPES: &[&str] =
    &["i32", "i64", "f32", "f64", "i8", "i16", "i31ref", "anyref", "nullref"];

/// Opcodes of the instructions with operands.
pub mod op {
    /// The first opcode after the memory accesses.
    pub const BASE: u8 = 160;
    /// `n` local.
    pub const LOCAL_GET: u8 = BASE;
    pub const LOCAL_SET: u8 = BASE + 1;
    pub const LOCAL_TEE: u8 = BASE + 2;
    /// `n` global.
    pub const GLOBAL_GET: u8 = BASE + 3;
    pub const GLOBAL_SET: u8 = BASE + 4;
    /// `n` function.
    pub const CALL: u8 = BASE + 5;
    pub const REF_FUNC: u8 = BASE + 6;
    /// `n` label.
    pub const BR: u8 = BASE + 7;
    pub const BR_IF: u8 = BASE + 8;
    /// `n` tag.
    pub const THROW: u8 = BASE + 9;
    /// `n` type.
    pub const STRUCT_NEW: u8 = BASE + 10;
    pub const ARRAY_NEW: u8 = BASE + 11;
    pub const ARRAY_GET: u8 = BASE + 12;
    pub const ARRAY_GET_U: u8 = BASE + 13;
    pub const ARRAY_SET: u8 = BASE + 14;
    pub const ARRAY_FILL: u8 = BASE + 15;
    /// `n` type, `n` field.
    pub const STRUCT_GET: u8 = BASE + 16;
    pub const STRUCT_SET: u8 = BASE + 17;
    /// `n` destination type, `n` source type.
    pub const ARRAY_COPY: u8 = BASE + 18;
    /// `n` type, `u` length.
    pub const ARRAY_NEW_FIXED: u8 = BASE + 19;
    /// `s` value; f32 and f64 constants are their bits.
    pub const I32_CONST: u8 = BASE + 20;
    pub const I64_CONST: u8 = BASE + 21;
    pub const F32_CONST: u8 = BASE + 22;
    pub const F64_CONST: u8 = BASE + 23;
    /// A type.
    pub const REF_NULL: u8 = BASE + 24;
    pub const REF_CAST: u8 = BASE + 25;
    pub const REF_TEST: u8 = BASE + 26;
    /// `n` label, instruction list.
    pub const BLOCK: u8 = BASE + 27;
    pub const LOOP: u8 = BASE + 28;
    /// Instruction list, then a byte, 1 when an else list follows.
    pub const IF: u8 = BASE + 29;
    /// Instruction list, `u` catches (`n` tag, list), then a byte, 1 when a
    /// catch_all list follows.
    pub const TRY: u8 = BASE + 30;
    /// `u` position in the item's data: the `i32.const` of that text's
    /// offset.
    pub const DATA: u8 = BASE + 31;
    /// `n` function type.
    pub const CALL_REF: u8 = BASE + 32;
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
    names: &'a [Name],
    /// The offsets of the current item's data.
    data: Vec<i32>,
}

impl Reader<'_> {
    /// Place an item's data and remember the offsets for its `DATA`s.
    fn data(&mut self, module: &mut WatModule) {
        self.data.clear();
        for _ in 0..self.len() {
            let text = self.name();
            let bytes: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
            let (offset, _) = module.add_data(bytes);
            self.data.push(offset as i32);
        }
    }
    fn byte(&mut self) -> u8 {
        let byte = self.bytes[self.at];
        self.at += 1;
        byte
    }
    fn u(&mut self) -> u64 {
        let (mut value, mut shift) = (0u64, 0);
        loop {
            let byte = self.byte();
            value |= u64::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return value;
            }
            shift += 7;
        }
    }
    fn s(&mut self) -> i64 {
        let (mut value, mut shift) = (0i64, 0);
        loop {
            let byte = self.byte();
            value |= i64::from(byte & 0x7f) << shift;
            shift += 7;
            if byte & 0x80 == 0 {
                if shift < 64 && byte & 0x40 != 0 {
                    value |= -1 << shift;
                }
                return value;
            }
        }
    }
    fn len(&mut self) -> usize {
        self.u() as usize
    }
    fn name(&mut self) -> Name {
        self.names[self.len()].clone()
    }
    fn optional_name(&mut self) -> Option<Name> {
        match self.len() {
            0 => None,
            index => Some(self.names[index - 1].clone()),
        }
    }
    fn flag(&mut self) -> bool {
        self.byte() != 0
    }
    fn ty(&mut self) -> WasmType {
        match self.byte() {
            0 => WasmType::I32,
            1 => WasmType::I64,
            2 => WasmType::F32,
            3 => WasmType::F64,
            4 => WasmType::I8,
            5 => WasmType::I16,
            6 => WasmType::I31Ref,
            7 => WasmType::Anyref,
            8 => WasmType::NullRef,
            16 => WasmType::Ref(self.name(), Nullable::False),
            17 => WasmType::Ref(self.name(), Nullable::True),
            18 => {
                let mutable = self.flag();
                WasmType::Array { mutable, ty: Box::new(self.ty()) }
            }
            19 => WasmType::Struct(
                (0..self.len())
                    .map(|_| {
                        let name = self.optional_name();
                        let ty = self.ty();
                        StructField { name, ty, mutable: self.flag() }
                    })
                    .collect(),
            ),
            20 => {
                let name = self.optional_name();
                let params = (0..self.len()).map(|_| (self.optional_name(), self.ty())).collect();
                let result = self.flag().then(|| self.ty());
                WasmType::Func { name, signature: Box::new(Signature { params, result }) }
            }
            other => panic!("wasm! program: type byte {other}"),
        }
    }
    fn list(&mut self, module: &mut WatModule) -> InstructionsList {
        let count = self.len();
        let mut list = Vec::with_capacity(count);
        for _ in 0..count {
            list.push(self.instruction(module));
        }
        list
    }
    fn wrapped(&mut self, module: &mut WatModule) -> Rc<RefCell<InstructionsList>> {
        Rc::new(RefCell::new(self.list(module)))
    }
    fn instruction(&mut self, module: &mut WatModule) -> W {
        let code = self.byte();
        let code_index = usize::from(code);
        if code_index < SIMPLE_OPS.len() {
            return simple(code_index);
        }
        if code_index < SIMPLE_OPS.len() + MEMORY_OPS.len() {
            let label = self.optional_name();
            return memory(code_index - SIMPLE_OPS.len(), label);
        }
        match code {
            op::LOCAL_GET => W::LocalGet(self.name()),
            op::LOCAL_SET => W::LocalSet(self.name()),
            op::LOCAL_TEE => W::LocalTee(self.name()),
            op::GLOBAL_GET => W::GlobalGet(self.name()),
            op::GLOBAL_SET => W::GlobalSet(self.name()),
            op::CALL => W::Call(self.name()),
            op::CALL_REF => W::CallRef(self.name()),
            op::REF_FUNC => W::RefFunc(self.name()),
            op::BR => W::Br(self.name()),
            op::BR_IF => W::BrIf(self.name()),
            op::THROW => W::Throw(self.name()),
            op::STRUCT_NEW => W::StructNew(self.name()),
            op::ARRAY_NEW => W::ArrayNew(self.name()),
            op::ARRAY_GET => W::ArrayGet(self.name()),
            op::ARRAY_GET_U => W::ArrayGetU(self.name()),
            op::ARRAY_SET => W::ArraySet(self.name()),
            op::ARRAY_FILL => W::ArrayFill(self.name()),
            op::STRUCT_GET => W::StructGet(self.name(), self.name()),
            op::STRUCT_SET => W::StructSet(self.name(), self.name()),
            op::ARRAY_COPY => W::ArrayCopy(self.name(), self.name()),
            op::ARRAY_NEW_FIXED => W::ArrayNewFixed(self.name(), self.len() as u16),
            op::I32_CONST => W::I32Const(self.s() as i32),
            op::I64_CONST => W::I64Const(self.s()),
            op::F32_CONST => {
                let bits = u32::from_le_bytes(self.bytes[self.at..self.at + 4].try_into().unwrap());
                self.at += 4;
                W::F32Const(f32::from_bits(bits))
            }
            op::F64_CONST => {
                let bits = u64::from_le_bytes(self.bytes[self.at..self.at + 8].try_into().unwrap());
                self.at += 8;
                W::F64Const(f64::from_bits(bits))
            }
            op::REF_NULL => W::RefNull(self.ty()),
            op::REF_CAST => W::RefCast(self.ty()),
            op::REF_TEST => W::RefTest(self.ty()),
            op::BLOCK => {
                let label = self.name();
                W::Block {
                    label,
                    signature: Box::default(),
                    instructions: self.wrapped(module),
                }
            }
            op::LOOP => {
                let label = self.name();
                W::Loop { label, instructions: self.wrapped(module) }
            }
            op::IF => {
                let then = self.wrapped(module);
                let r#else = self.flag().then(|| self.wrapped(module));
                W::If { then, r#else }
            }
            op::TRY => {
                let try_block = self.wrapped(module);
                let catches = (0..self.len())
                    .map(|_| {
                        let tag = self.name();
                        (tag, self.wrapped(module))
                    })
                    .collect();
                let catch_all = self.flag().then(|| self.wrapped(module));
                W::Try { try_block, catches, catch_all }
            }
            op::DATA => {
                let index = self.len();
                W::I32Const(self.data[index])
            }
            other => panic!("wasm! program: opcode {other}"),
        }
    }
}

/// Add the items of a `wasm!` program to `module`, in source order.
pub fn build(module: &mut WatModule, names: &[u8], program: &[u8]) {
    let names = {
        let mut reader = Reader { bytes: names, at: 0, names: &[], data: Vec::new() };
        let count = reader.len();
        let mut table = Vec::with_capacity(count);
        for _ in 0..count {
            let length = reader.len();
            let text = std::str::from_utf8(&names[reader.at..reader.at + length])
                .expect("wasm! program: name table");
            reader.at += length;
            table.push(Name::from(text));
        }
        table
    };
    let mut reader = Reader { bytes: program, at: 0, names: &names, data: Vec::new() };
    while reader.at < program.len() {
        match reader.byte() {
            1 => {
                let namespace = reader.name();
                let field = reader.name();
                let ty = reader.ty();
                module.add_import(namespace.as_str(), field.as_str(), ty);
            }
            2 => {
                let label = reader.name();
                let pages = reader.s() as i32;
                module.add_memory(label, pages, None);
            }
            3 => {
                let external = reader.name();
                let kind = reader.name();
                let internal = reader.name();
                module.add_export(external.as_str(), kind.as_str(), internal);
            }
            4 => {
                let name = reader.name();
                let ty = reader.ty();
                module.types.push(TypeDefinition::Type(name, ty));
            }
            5 => {
                let group = (0..reader.len())
                    .map(|_| {
                        let name = reader.name();
                        (name, reader.ty())
                    })
                    .collect();
                module.types.push(TypeDefinition::Rec(group));
            }
            6 => {
                let name = reader.name();
                let ty = reader.name();
                module.tags.insert(name, ty);
            }
            7 => {
                let name = reader.name().to_string();
                let ty = reader.ty();
                let mutable = reader.flag();
                reader.data(module);
                let init = reader.list(module);
                module.globals.insert(name.clone(), Global { name, ty, init, mutable });
            }
            8 => {
                let mut function = WatFunction::new(reader.name());
                for _ in 0..reader.len() {
                    let name = reader.name();
                    let ty = reader.ty();
                    function.params.push((Some(name), ty));
                }
                for _ in 0..reader.len() {
                    let ty = reader.ty();
                    function.results.push(ty);
                }
                reader.data(module);
                let length = reader.len();
                if crate::keep_body(&function.name) {
                    for _ in 0..reader.len() {
                        let name = reader.name();
                        let ty = reader.ty();
                        function.locals.insert(name, ty);
                    }
                    let body = reader.list(module);
                    function.set_body(body);
                } else {
                    reader.at += length;
                }
                module.add_function(function);
            }
            other => panic!("wasm! program: item tag {other}"),
        }
    }
}
