//! Serializes a lowered program in the format `offscript_wasm_ir::dsl`
//! decodes (see its documentation).

use crate::ast::{Field, Ty, TypeDef};
use crate::lower::{Instr, Lowered};
use std::collections::HashMap;

/// `offscript_wasm_ir::dsl::SIMPLE_OPS`, in the same order.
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

/// `offscript_wasm_ir::dsl::MEMORY_OPS`, in the same order.
pub const MEMORY_OPS: &[&str] = &[
    "i32.load", "i64.load", "f32.load", "f64.load", "i32.load8_s", "i32.load8_u",
    "i32.load16_s", "i32.load16_u", "i32.store", "i64.store", "f32.store", "f64.store",
    "i32.store8", "i32.store16",
];

/// `offscript_wasm_ir::dsl::op`.
mod op {
    pub const BASE: u8 = 160;
    pub const LOCAL_GET: u8 = BASE;
    pub const LOCAL_SET: u8 = BASE + 1;
    pub const LOCAL_TEE: u8 = BASE + 2;
    pub const GLOBAL_GET: u8 = BASE + 3;
    pub const GLOBAL_SET: u8 = BASE + 4;
    pub const CALL: u8 = BASE + 5;
    pub const REF_FUNC: u8 = BASE + 6;
    pub const BR: u8 = BASE + 7;
    pub const BR_IF: u8 = BASE + 8;
    pub const THROW: u8 = BASE + 9;
    pub const STRUCT_NEW: u8 = BASE + 10;
    pub const ARRAY_NEW: u8 = BASE + 11;
    pub const ARRAY_GET: u8 = BASE + 12;
    pub const ARRAY_GET_U: u8 = BASE + 13;
    pub const ARRAY_SET: u8 = BASE + 14;
    pub const ARRAY_FILL: u8 = BASE + 15;
    pub const STRUCT_GET: u8 = BASE + 16;
    pub const STRUCT_SET: u8 = BASE + 17;
    pub const ARRAY_COPY: u8 = BASE + 18;
    pub const ARRAY_NEW_FIXED: u8 = BASE + 19;
    pub const I32_CONST: u8 = BASE + 20;
    pub const I64_CONST: u8 = BASE + 21;
    pub const F32_CONST: u8 = BASE + 22;
    pub const F64_CONST: u8 = BASE + 23;
    pub const REF_NULL: u8 = BASE + 24;
    pub const REF_CAST: u8 = BASE + 25;
    pub const REF_TEST: u8 = BASE + 26;
    pub const BLOCK: u8 = BASE + 27;
    pub const LOOP: u8 = BASE + 28;
    pub const IF: u8 = BASE + 29;
    pub const TRY: u8 = BASE + 30;
    pub const DATA: u8 = BASE + 31;
    pub const CALL_REF: u8 = BASE + 32;
}

#[derive(Default)]
pub struct Encoder {
    names: Vec<String>,
    index: HashMap<String, usize>,
    simple: HashMap<&'static str, u8>,
    memory: HashMap<&'static str, u8>,
    /// The current item's `data!` texts, in first-use order.
    data: Vec<String>,
    data_index: HashMap<String, usize>,
}

fn uleb(out: &mut Vec<u8>, mut value: u64) {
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

fn sleb(out: &mut Vec<u8>, mut value: i64) {
    loop {
        let byte = (value & 0x7f) as u8;
        value >>= 7;
        if (value == 0 && byte & 0x40 == 0) || (value == -1 && byte & 0x40 != 0) {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}

impl Encoder {
    pub fn new() -> Self {
        let simple = SIMPLE_OPS.iter().enumerate().map(|(i, op)| (*op, i as u8)).collect();
        let memory = MEMORY_OPS
            .iter()
            .enumerate()
            .map(|(i, op)| (*op, (SIMPLE_OPS.len() + i) as u8))
            .collect();
        Encoder { simple, memory, ..Default::default() }
    }

    fn name_index(&mut self, name: &str) -> usize {
        if let Some(&index) = self.index.get(name) {
            return index;
        }
        let index = self.names.len();
        self.names.push(name.to_string());
        self.index.insert(name.to_string(), index);
        index
    }

    fn name(&mut self, out: &mut Vec<u8>, name: &str) {
        let index = self.name_index(name);
        uleb(out, index as u64);
    }

    fn optional_name(&mut self, out: &mut Vec<u8>, name: Option<&str>) {
        match name {
            Some(name) => {
                let index = self.name_index(name);
                uleb(out, index as u64 + 1);
            }
            None => out.push(0),
        }
    }

    fn ty(&mut self, out: &mut Vec<u8>, ty: &Ty) {
        match ty {
            Ty::I32 => out.push(0),
            Ty::I64 => out.push(1),
            Ty::F32 => out.push(2),
            Ty::F64 => out.push(3),
            Ty::I8 => out.push(4),
            Ty::I16 => out.push(5),
            Ty::I31Ref => out.push(6),
            Ty::Anyref => out.push(7),
            Ty::NullRef => out.push(8),
            Ty::Ref(name, nullable) => {
                out.push(if *nullable { 17 } else { 16 });
                self.name(out, &format!("${name}"));
            }
            Ty::Array { mutable, elem } => {
                out.push(18);
                out.push(u8::from(*mutable));
                self.ty(out, elem);
            }
            Ty::Func { params, result } => self.func_type(out, None, params, result.as_deref()),
        }
    }

    fn func_type(&mut self, out: &mut Vec<u8>, name: Option<&str>, params: &[Ty], result: Option<&Ty>) {
        out.push(20);
        self.optional_name(out, name);
        uleb(out, params.len() as u64);
        for param in params {
            out.push(0);
            self.ty(out, param);
        }
        match result {
            Some(result) => {
                out.push(1);
                self.ty(out, result);
            }
            None => out.push(0),
        }
    }

    fn struct_type(&mut self, out: &mut Vec<u8>, fields: &[Field]) {
        out.push(19);
        uleb(out, fields.len() as u64);
        for field in fields {
            self.optional_name(out, Some(&field.name));
            self.ty(out, &field.ty);
            out.push(u8::from(field.mutable));
        }
    }

    fn type_def(&mut self, out: &mut Vec<u8>, def: &TypeDef) {
        match def {
            TypeDef::Struct(fields) => self.struct_type(out, fields),
            TypeDef::Alias(ty) => self.ty(out, ty),
        }
    }

    fn list(&mut self, out: &mut Vec<u8>, list: &[Instr]) {
        uleb(out, list.len() as u64);
        for instr in list {
            self.instr(out, instr);
        }
    }

    fn instr(&mut self, out: &mut Vec<u8>, instr: &Instr) {
        let mut named = |this: &mut Self, code: u8, name: &str| {
            out.push(code);
            this.name(out, name);
        };
        match instr {
            Instr::Simple(text) => out.push(self.simple[text]),
            Instr::Memory(text, label) => {
                out.push(self.memory[text]);
                self.optional_name(out, label.as_deref());
            }
            Instr::LocalGet(n) => named(self, op::LOCAL_GET, n),
            Instr::LocalSet(n) => named(self, op::LOCAL_SET, n),
            Instr::LocalTee(n) => named(self, op::LOCAL_TEE, n),
            Instr::GlobalGet(n) => named(self, op::GLOBAL_GET, n),
            Instr::GlobalSet(n) => named(self, op::GLOBAL_SET, n),
            Instr::Call(n) => named(self, op::CALL, n),
            Instr::CallRef(n) => named(self, op::CALL_REF, n),
            Instr::RefFunc(n) => named(self, op::REF_FUNC, n),
            Instr::Br(n) => named(self, op::BR, n),
            Instr::BrIf(n) => named(self, op::BR_IF, n),
            Instr::Throw(n) => named(self, op::THROW, n),
            Instr::StructNew(n) => named(self, op::STRUCT_NEW, n),
            Instr::ArrayNew(n) => named(self, op::ARRAY_NEW, n),
            Instr::ArrayGet(n) => named(self, op::ARRAY_GET, n),
            Instr::ArrayGetU(n) => named(self, op::ARRAY_GET_U, n),
            Instr::ArraySet(n) => named(self, op::ARRAY_SET, n),
            Instr::ArrayFill(n) => named(self, op::ARRAY_FILL, n),
            Instr::ArrayCopy(a, b) => {
                out.push(op::ARRAY_COPY);
                self.name(out, a);
                self.name(out, b);
            }
            Instr::Data(text) => {
                out.push(op::DATA);
                let index = match self.data_index.get(text) {
                    Some(&index) => index,
                    None => {
                        self.data.push(text.clone());
                        self.data_index.insert(text.clone(), self.data.len() - 1);
                        self.data.len() - 1
                    }
                };
                uleb(out, index as u64);
            }
            Instr::StructGet(a, b) | Instr::StructSet(a, b) => {
                out.push(if matches!(instr, Instr::StructGet(..)) { op::STRUCT_GET } else { op::STRUCT_SET });
                self.name(out, a);
                self.name(out, b);
            }
            Instr::ArrayNewFixed(n, count) => {
                out.push(op::ARRAY_NEW_FIXED);
                self.name(out, n);
                uleb(out, u64::from(*count));
            }
            Instr::I32(v) => {
                out.push(op::I32_CONST);
                sleb(out, i64::from(*v));
            }
            Instr::I64(v) => {
                out.push(op::I64_CONST);
                sleb(out, *v);
            }
            Instr::F32(v) => {
                out.push(op::F32_CONST);
                out.extend_from_slice(&v.to_bits().to_le_bytes());
            }
            Instr::F64(v) => {
                out.push(op::F64_CONST);
                out.extend_from_slice(&v.to_bits().to_le_bytes());
            }
            Instr::RefNull(ty) | Instr::RefCast(ty) | Instr::RefTest(ty) => {
                out.push(match instr {
                    Instr::RefNull(_) => op::REF_NULL,
                    Instr::RefCast(_) => op::REF_CAST,
                    _ => op::REF_TEST,
                });
                self.ty(out, ty);
            }
            Instr::Block(label, body) | Instr::Loop(label, body) => {
                out.push(if matches!(instr, Instr::Block(..)) { op::BLOCK } else { op::LOOP });
                self.name(out, label);
                self.list(out, body);
            }
            Instr::If(then, otherwise) => {
                out.push(op::IF);
                self.list(out, then);
                match otherwise {
                    Some(otherwise) => {
                        out.push(1);
                        self.list(out, otherwise);
                    }
                    None => out.push(0),
                }
            }
            Instr::Try(body, catches) => {
                out.push(op::TRY);
                self.list(out, body);
                uleb(out, catches.len() as u64);
                for (tag, arm) in catches {
                    self.name(out, tag);
                    self.list(out, arm);
                }
                out.push(0);
            }
        }
    }

    /// The current item's data texts, which its code refers to by position;
    /// the decoder places them whether or not it keeps the code.
    fn item_data(&mut self, out: &mut Vec<u8>) {
        self.data_index.clear();
        let texts = std::mem::take(&mut self.data);
        uleb(out, texts.len() as u64);
        for text in &texts {
            self.name(out, text);
        }
    }

    /// The item stream of a program.
    pub fn program(&mut self, items: &[Lowered]) -> Vec<u8> {
        let mut out = Vec::new();
        for item in items {
            match item {
                Lowered::Import { module, field, name, params, result } => {
                    out.push(1);
                    self.name(&mut out, module);
                    self.name(&mut out, field);
                    self.func_type(&mut out, Some(&format!("${name}")), params, result.as_ref());
                }
                Lowered::Memory { label, pages } => {
                    out.push(2);
                    self.name(&mut out, &format!("${label}"));
                    sleb(&mut out, *pages);
                }
                Lowered::Export { name, kind, internal } => {
                    out.push(3);
                    self.name(&mut out, name);
                    self.name(&mut out, kind);
                    self.name(&mut out, &format!("${internal}"));
                }
                Lowered::Type { name, def } => {
                    out.push(4);
                    self.name(&mut out, &format!("${name}"));
                    self.type_def(&mut out, def);
                }
                Lowered::Rec(group) => {
                    out.push(5);
                    uleb(&mut out, group.len() as u64);
                    for (name, def) in group {
                        self.name(&mut out, &format!("${name}"));
                        self.type_def(&mut out, def);
                    }
                }
                Lowered::Tag { name, ty } => {
                    out.push(6);
                    self.name(&mut out, &format!("${name}"));
                    self.name(&mut out, &format!("${ty}"));
                }
                Lowered::Global { name, ty, mutable, init } => {
                    out.push(7);
                    self.name(&mut out, &format!("${name}"));
                    self.ty(&mut out, ty);
                    out.push(u8::from(*mutable));
                    let mut code = Vec::new();
                    self.list(&mut code, init);
                    self.item_data(&mut out);
                    out.extend_from_slice(&code);
                }
                Lowered::Function(function) => {
                    out.push(8);
                    self.name(&mut out, &function.name);
                    uleb(&mut out, function.params.len() as u64);
                    for param in &function.params {
                        self.name(&mut out, &format!("${}", param.name));
                        self.ty(&mut out, &param.ty);
                    }
                    match &function.result {
                        Some(result) => {
                            out.push(1);
                            self.ty(&mut out, result);
                        }
                        None => out.push(0),
                    }
                    let mut rest = Vec::new();
                    uleb(&mut rest, function.locals.len() as u64);
                    for (name, ty) in &function.locals {
                        self.name(&mut rest, &format!("${name}"));
                        self.ty(&mut rest, ty);
                    }
                    self.list(&mut rest, &function.body);
                    self.item_data(&mut out);
                    uleb(&mut out, rest.len() as u64);
                    out.extend_from_slice(&rest);
                }
            }
        }
        out
    }

    /// The name table, after every item is encoded.
    pub fn names(&self) -> Vec<u8> {
        let mut out = Vec::new();
        uleb(&mut out, self.names.len() as u64);
        for name in &self.names {
            uleb(&mut out, name.len() as u64);
            out.extend_from_slice(name.as_bytes());
        }
        out
    }
}
