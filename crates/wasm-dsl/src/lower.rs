//! Type checks `wasm!` source and lowers it to Wasm instructions.
//!
//! Lowering is a single recursive pass. Every expression is compiled with
//! the type its context expects, if any, which only literals, `null` and
//! array or struct constructors consult; the result is the instructions and
//! the expression's own type, which operators and conversions dispatch on.

use crate::ast::*;
use std::collections::HashMap;

/// An instruction of the lowered program, as the decoder rebuilds it.
#[derive(Debug, Clone, PartialEq)]
pub enum Instr {
    /// An operand-free instruction, by its text.
    Simple(&'static str),
    /// A linear-memory access, by its text, and the memory's label.
    Memory(&'static str, Option<String>),
    LocalGet(String),
    LocalSet(String),
    LocalTee(String),
    GlobalGet(String),
    GlobalSet(String),
    Call(String),
    CallRef(String),
    RefFunc(String),
    Br(String),
    BrIf(String),
    Throw(String),
    StructNew(String),
    ArrayNew(String),
    ArrayGet(String),
    ArrayGetU(String),
    ArraySet(String),
    ArrayFill(String),
    ArrayCopy(String, String),
    StructGet(String, String),
    StructSet(String, String),
    ArrayNewFixed(String, u32),
    I32(i32),
    I64(i64),
    F32(f32),
    F64(f64),
    RefNull(Ty),
    RefCast(Ty),
    RefTest(Ty),
    Block(String, Vec<Instr>),
    Loop(String, Vec<Instr>),
    If(Vec<Instr>, Option<Vec<Instr>>),
    Try(Vec<Instr>, Vec<(String, Vec<Instr>)>),
    /// A string's UTF-16 data offset.
    Data(String),
}

use Instr::Simple as S;

pub struct LoweredFunction {
    pub name: String,
    pub params: Vec<Param>,
    pub result: Option<Ty>,
    pub locals: Vec<(String, Ty)>,
    pub body: Vec<Instr>,
}

pub enum Lowered {
    Import { module: String, field: String, name: String, params: Vec<Ty>, result: Option<Ty> },
    Memory { label: String, pages: i64 },
    Export { name: String, kind: &'static str, internal: String },
    Type { name: String, def: TypeDef },
    Rec(Vec<(String, TypeDef)>),
    Tag { name: String, ty: String },
    Global { name: String, ty: Ty, mutable: bool, init: Vec<Instr> },
    Function(LoweredFunction),
}

pub struct Error(pub String);
type Result<T> = std::result::Result<T, Error>;

fn fail<T>(message: impl Into<String>) -> Result<T> {
    Err(Error(message.into()))
}

const BLOCK_LABEL: &str = "$block-label";
const LOOP_LABEL: &str = "$loop-label";
const LOGICAL_RESULT: &str = "$logical-result";

struct Signature {
    params: Vec<Ty>,
    result: Option<Ty>,
}

/// Declarations visible to every function.
struct Program {
    types: HashMap<String, TypeDef>,
    globals: HashMap<String, Ty>,
    functions: HashMap<String, Signature>,
    tags: HashMap<String, String>,
}

pub fn lower(items: Vec<Item>) -> Result<Vec<Lowered>> {
    let mut program = Program {
        types: HashMap::new(),
        globals: HashMap::new(),
        functions: HashMap::new(),
        tags: HashMap::new(),
    };
    for item in &items {
        match item {
            Item::Type { name, def } => {
                program.types.insert(name.clone(), def.clone());
            }
            Item::Rec(group) => {
                for (name, def) in group {
                    program.types.insert(name.clone(), def.clone());
                }
            }
            Item::Static { name, ty, .. } => {
                program.globals.insert(name.clone(), ty.clone());
            }
            Item::Import { name, params, result, .. } => {
                let params = params.iter().map(|p| p.ty.clone()).collect();
                program.functions.insert(name.clone(), Signature { params, result: result.clone() });
            }
            Item::Function(function) => {
                let params = function.params.iter().map(|p| p.ty.clone()).collect();
                let signature = Signature { params, result: function.result.clone() };
                program.functions.insert(function.name.clone(), signature);
            }
            Item::Tag { name, ty } => {
                program.tags.insert(name.clone(), ty.clone());
            }
            Item::Memory { .. } => {}
        }
    }
    let mut out = Vec::with_capacity(items.len());
    let mut errors = Vec::new();
    for item in items {
        match item {
            Item::Import { module, field, name, params, result } => {
                let params = params.into_iter().map(|p| p.ty).collect();
                out.push(Lowered::Import { module, field, name, params, result });
            }
            Item::Memory { label, pages, export } => {
                out.push(Lowered::Memory { label: label.clone(), pages });
                if let Some(name) = export {
                    out.push(Lowered::Export { name, kind: "memory", internal: label });
                }
            }
            Item::Type { name, def } => out.push(Lowered::Type { name, def }),
            Item::Rec(group) => out.push(Lowered::Rec(group)),
            Item::Tag { name, ty } => out.push(Lowered::Tag { name, ty }),
            Item::Static { name, mutable, ty, init } => {
                let mut function = FunctionLowering::new(&program, None);
                let mut code = Vec::new();
                function
                    .expr(&init, Some(&ty), &mut code)
                    .map_err(|Error(e)| Error(format!("static {name}: {e}")))?;
                out.push(Lowered::Global { name, ty, mutable, init: code });
            }
            Item::Function(function) => {
                let export = function.export.clone();
                let lowered = match FunctionLowering::lower(&program, function) {
                    Ok(lowered) => lowered,
                    Err(Error(message)) => {
                        errors.push(message);
                        continue;
                    }
                };
                let internal = lowered.name.clone();
                out.push(Lowered::Function(lowered));
                if let Some(name) = export {
                    out.push(Lowered::Export { name, kind: "func", internal });
                }
            }
        }
    }
    if !errors.is_empty() {
        let count = errors.len();
        errors.truncate(40);
        return fail(format!("{count} errors:\n{}", errors.join("\n")));
    }
    Ok(out)
}

struct FunctionLowering<'a> {
    program: &'a Program,
    result: Option<Ty>,
    locals: Vec<(String, Ty)>,
    local_index: HashMap<String, usize>,
    params: HashMap<String, Ty>,
}


fn effect_free(expr: &Expr) -> bool {
    match expr {
        Expr::Int(..) | Expr::Float(_) | Expr::Char(_) | Expr::Null | Expr::Ident(_) | Expr::Path(..) => true,
        Expr::Unary(_, operand) | Expr::Paren(operand) | Expr::Intrinsic(_, operand) => effect_free(operand),
        Expr::Binary(_, left, right) => effect_free(left) && effect_free(right),
        Expr::Cast(operand, ty) => ty.is_numeric() && effect_free(operand),
        Expr::RefTest(operand, ty) => matches!(ty, Ty::NullRef | Ty::I31Ref) && effect_free(operand),
        Expr::Data(_) => true,
        _ => false,
    }
}

/// The levels of an expression tree, not counting parentheses and casts.
/// `&&` and `||` count twice: they also test their operands.
fn depth(expr: &Expr) -> usize {
    match expr {
        Expr::Paren(operand) | Expr::Cast(operand, _) => depth(operand),
        Expr::Unary(_, operand) | Expr::RefTest(operand, _) | Expr::Intrinsic(_, operand) => 1 + depth(operand),
        Expr::Binary(op, left, right) => {
            let levels = if op.is_logical() { 2 } else { 1 };
            levels + depth(left).max(depth(right))
        }
        _ => 1,
    }
}

/// Integer division and float-to-integer truncation trap.
fn traps(instr: &Instr) -> bool {
    matches!(instr, Instr::Simple(op) if op.contains("div_") || op.contains("rem_") || op.contains(".trunc_f"))
}

/// Whether an i32 expression is always 0 or 1.
fn boolean(expr: &Expr) -> bool {
    match expr {
        Expr::Binary(op, ..) => op.is_comparison() || op.is_logical(),
        Expr::Unary(UnOp::Not, _) | Expr::RefTest(..) => true,
        Expr::Paren(inner) => boolean(inner),
        _ => false,
    }
}

/// The tests of a condition: its `&&` operands, each impure one starting a
/// new test, which the pure ones after it join.
fn conjunct_groups<'e>(cond: &'e Expr, pure: &mut impl FnMut(&Expr) -> bool) -> Vec<Vec<&'e Expr>> {
    let mut conjuncts = Vec::new();
    flatten_and(cond, &mut conjuncts);
    let mut groups: Vec<Vec<&Expr>> = Vec::new();
    for conjunct in conjuncts {
        match groups.last_mut() {
            Some(group) if pure(conjunct) => group.push(conjunct),
            _ => groups.push(vec![conjunct]),
        }
    }
    groups
}

fn flatten_and<'e>(expr: &'e Expr, out: &mut Vec<&'e Expr>) {
    match expr {
        Expr::Binary(BinOp::LogicalAnd, left, right) => {
            flatten_and(left, out);
            out.push(right);
        }
        _ => out.push(expr),
    }
}

fn numeric_rank(ty: &Ty) -> Option<u8> {
    match ty {
        Ty::I8 | Ty::I16 | Ty::I32 => Some(0),
        Ty::I64 => Some(1),
        Ty::F32 => Some(2),
        Ty::F64 => Some(3),
        _ => None,
    }
}

/// The conversion from one numeric type to another.
fn convert(from: &Ty, to: &Ty, code: &mut Vec<Instr>) -> Result<()> {
    let op = match (from, to) {
        (Ty::I8 | Ty::I16 | Ty::I32, Ty::I8 | Ty::I16 | Ty::I32) => return Ok(()),
        (a, b) if a == b => return Ok(()),
        (Ty::I8 | Ty::I16 | Ty::I32, Ty::I64) => "i64.extend_i32_s",
        (Ty::I8 | Ty::I16 | Ty::I32, Ty::F32) => "f32.convert_i32_s",
        (Ty::I8 | Ty::I16 | Ty::I32, Ty::F64) => "f64.convert_i32_s",
        (Ty::I64, Ty::I8 | Ty::I16 | Ty::I32) => "i32.wrap_i64",
        (Ty::I64, Ty::F32) => "f32.convert_i64_s",
        (Ty::I64, Ty::F64) => "f64.convert_i64_s",
        (Ty::F32, Ty::I8 | Ty::I16 | Ty::I32) => "i32.trunc_f32_s",
        (Ty::F32, Ty::I64) => "i64.trunc_f32_s",
        (Ty::F32, Ty::F64) => "f64.promote_f32",
        (Ty::F64, Ty::I8 | Ty::I16 | Ty::I32) => "i32.trunc_f64_s",
        (Ty::F64, Ty::I64) => "i64.trunc_f64_s",
        (Ty::F64, Ty::F32) => "f32.demote_f64",
        (Ty::I32, Ty::I31Ref) => "ref.i31",
        (Ty::I31Ref, Ty::I32) => "i31.get_s",
        _ => return fail(format!("cannot convert {from:?} to {to:?}")),
    };
    code.push(S(op));
    Ok(())
}

fn binary_op(op: BinOp, ty: &Ty) -> Result<&'static str> {
    use BinOp::*;
    let int = |i32_op, i64_op| match ty {
        Ty::I64 => Ok(i64_op),
        Ty::I32 | Ty::I8 | Ty::I16 => Ok(i32_op),
        _ => fail(format!("{op:?} on {ty:?}")),
    };
    let any = |i32_op, i64_op, f32_op, f64_op| match ty {
        Ty::I64 => Ok(i64_op),
        Ty::I32 | Ty::I8 | Ty::I16 => Ok(i32_op),
        Ty::F32 => Ok(f32_op),
        Ty::F64 => Ok(f64_op),
        _ => fail(format!("{op:?} on {ty:?}")),
    };
    match op {
        Add => any("i32.add", "i64.add", "f32.add", "f64.add"),
        Sub => any("i32.sub", "i64.sub", "f32.sub", "f64.sub"),
        Mul => any("i32.mul", "i64.mul", "f32.mul", "f64.mul"),
        Div => any("i32.div_s", "i64.div_s", "f32.div", "f64.div"),
        Rem => int("i32.rem_s", "i64.rem_s"),
        And => int("i32.and", "i64.and"),
        Or => int("i32.or", "i64.or"),
        Xor => int("i32.xor", "i64.xor"),
        Shl => int("i32.shl", "i64.shl"),
        Shr => int("i32.shr_s", "i64.shr_s"),
        Eq => any("i32.eq", "i64.eq", "f32.eq", "f64.eq"),
        Ne => any("i32.ne", "i64.ne", "f32.ne", "f64.ne"),
        Lt => any("i32.lt_s", "i64.lt_s", "f32.lt", "f64.lt"),
        Le => any("i32.le_s", "i64.le_s", "f32.le", "f64.le"),
        Gt => any("i32.gt_s", "i64.gt_s", "f32.gt", "f64.gt"),
        Ge => any("i32.ge_s", "i64.ge_s", "f32.ge", "f64.ge"),
        LogicalAnd | LogicalOr => unreachable!(),
    }
}

fn is_reference(ty: &Ty) -> bool {
    matches!(ty, Ty::Ref(..) | Ty::Anyref | Ty::NullRef | Ty::I31Ref | Ty::Func { .. })
}

impl<'a> FunctionLowering<'a> {
    fn new(program: &'a Program, result: Option<Ty>) -> Self {
        FunctionLowering {
            program,
            result,
            locals: Vec::new(),
            local_index: HashMap::new(),
            params: HashMap::new(),
        }
    }

    fn lower(program: &'a Program, function: Function) -> Result<LoweredFunction> {
        let mut lowering = FunctionLowering::new(program, function.result.clone());
        for param in &function.params {
            lowering.params.insert(param.name.clone(), param.ty.clone());
        }
        let mut body = Vec::new();
        lowering
            .stmts(&function.body, &mut body)
            .map_err(|Error(e)| Error(format!("fn {}: {e}", function.name)))?;
        Ok(LoweredFunction {
            name: function.name,
            params: function.params,
            result: function.result,
            locals: lowering.locals,
            body,
        })
    }

    fn declare(&mut self, name: &str, ty: Ty) {
        match self.local_index.get(name) {
            Some(&index) => self.locals[index].1 = ty,
            None => {
                self.local_index.insert(name.to_string(), self.locals.len());
                self.locals.push((name.to_string(), ty));
            }
        }
    }

    fn local_type(&self, name: &str) -> Option<&Ty> {
        self.local_index.get(name).map(|&i| &self.locals[i].1).or_else(|| self.params.get(name))
    }

    fn struct_fields(&self, name: &str) -> Result<&'a [Field]> {
        match self.program.types.get(name) {
            Some(TypeDef::Struct(fields)) => Ok(fields),
            _ => fail(format!("{name} is not a struct")),
        }
    }

    fn field(&self, ty: &Ty, field: &str) -> Result<(String, Ty)> {
        let Ty::Ref(name, _) = ty else { return fail(format!("field {field} of {ty:?}")) };
        let fields = self.struct_fields(name)?;
        match fields.iter().find(|f| f.name == field) {
            Some(f) => Ok((name.clone(), f.ty.clone())),
            None => fail(format!("{name} has no field {field}")),
        }
    }

    fn array(&self, ty: &Ty) -> Result<(String, Ty)> {
        if let Ty::Ref(name, _) = ty {
            if let Some(TypeDef::Alias(Ty::Array { elem, .. })) = self.program.types.get(name) {
                return Ok((name.clone(), (**elem).clone()));
            }
        }
        fail(format!("{ty:?} is not an array"))
    }

    // Statements

    fn stmts(&mut self, stmts: &[Stmt], code: &mut Vec<Instr>) -> Result<()> {
        for stmt in stmts {
            self.stmt(stmt, code)?;
        }
        Ok(())
    }

    fn stmt(&mut self, stmt: &Stmt, code: &mut Vec<Instr>) -> Result<()> {
        match stmt {
            Stmt::Let { name, ty, init } => {
                self.declare(name, ty.clone());
                if let Some(init) = init {
                    self.expr(init, Some(ty), code)?;
                    code.push(Instr::LocalSet(format!("${name}")));
                }
            }
            Stmt::Expr(expr) => {
                if self.expr(expr, None, code)?.is_some() {
                    code.push(S("drop"));
                }
            }
            Stmt::Assign(target, value) => self.assign(target, value, code)?,
            Stmt::If { cond, then, otherwise } => self.if_stmt(cond, then, otherwise.as_deref(), code)?,
            Stmt::While { cond, body } => {
                let mut inner = Vec::new();
                // Each test of the condition (see `if_stmt`) exits the loop.
                for group in conjunct_groups(cond, &mut |e| self.pure(e)) {
                    self.conjunction(&group, &mut inner)?;
                    inner.push(S("i32.eqz"));
                    inner.push(Instr::BrIf(BLOCK_LABEL.into()));
                }
                self.stmts(body, &mut inner)?;
                inner.push(Instr::Br(LOOP_LABEL.into()));
                code.push(Instr::Block(BLOCK_LABEL.into(), vec![Instr::Loop(LOOP_LABEL.into(), inner)]));
            }
            Stmt::Break => code.push(Instr::Br(BLOCK_LABEL.into())),
            Stmt::Continue => code.push(Instr::Br(LOOP_LABEL.into())),
            Stmt::Return(value) => {
                if let Some(value) = value {
                    let result = self.result.clone();
                    self.expr(value, result.as_ref(), code)?;
                }
                code.push(S("return"));
            }
            Stmt::Try { body, catches } => {
                let mut block = Vec::new();
                self.stmts(body, &mut block)?;
                let mut arms = Vec::new();
                for catch in catches {
                    let mut arm = Vec::new();
                    if let Some((name, ty)) = &catch.binding {
                        self.declare(name, ty.clone());
                        arm.push(Instr::LocalSet(format!("${name}")));
                    }
                    self.stmts(&catch.body, &mut arm)?;
                    arms.push((format!("${}", catch.tag), arm));
                }
                code.push(Instr::Try(block, arms));
            }
            Stmt::Block(stmts) => self.stmts(stmts, code)?,
        }
        Ok(())
    }

    fn if_stmt(&mut self, cond: &Expr, then: &[Stmt], otherwise: Option<&[Stmt]>, code: &mut Vec<Instr>) -> Result<()> {
        if otherwise.is_none() {
            // `if a && f() {}` is `if a { if f() {} }`: each conjunct that is
            // not pure opens a nested `if`; pure ones join the current test.
            let groups = conjunct_groups(cond, &mut |e| self.pure(e));
            if groups.len() > 1 {
                let mut tests = Vec::new();
                for group in &groups {
                    let mut test = Vec::new();
                    self.conjunction(group, &mut test)?;
                    tests.push(test);
                }
                let mut body = Vec::new();
                self.stmts(then, &mut body)?;
                for mut test in tests.into_iter().rev() {
                    test.push(Instr::If(body, None));
                    body = test;
                }
                code.append(&mut body);
                return Ok(());
            }
        }
        self.condition(cond, code)?;
        let mut then_code = Vec::new();
        self.stmts(then, &mut then_code)?;
        let else_code = match otherwise {
            Some(stmts) => {
                let mut else_code = Vec::new();
                self.stmts(stmts, &mut else_code)?;
                Some(else_code)
            }
            None => None,
        };
        code.push(Instr::If(then_code, else_code));
        Ok(())
    }

    /// Pure conjuncts, combined with `i32.and`.
    fn conjunction(&mut self, group: &[&Expr], code: &mut Vec<Instr>) -> Result<()> {
        if group.len() == 1 {
            return self.condition(group[0], code);
        }
        for (i, operand) in group.iter().enumerate() {
            self.operand(operand, code)?;
            if i > 0 {
                code.push(S("i32.and"));
            }
        }
        Ok(())
    }

    /// A logical operand: an i32 normalized to 0 or 1.
    fn operand(&mut self, operand: &Expr, code: &mut Vec<Instr>) -> Result<()> {
        self.value(operand, None, code)?;
        if !boolean(operand) {
            code.push(Instr::I32(0));
            code.push(S("i32.ne"));
        }
        Ok(())
    }

    fn condition(&mut self, cond: &Expr, code: &mut Vec<Instr>) -> Result<()> {
        self.expr(cond, None, code)?;
        Ok(())
    }

    fn assign(&mut self, target: &Expr, value: &Expr, code: &mut Vec<Instr>) -> Result<()> {
        match target {
            Expr::Ident(name) => {
                if let Some(ty) = self.local_type(name).cloned() {
                    self.expr(value, Some(&ty), code)?;
                    code.push(Instr::LocalSet(format!("${name}")));
                } else if let Some(ty) = self.program.globals.get(name) {
                    self.expr(value, Some(ty), code)?;
                    code.push(Instr::GlobalSet(format!("${name}")));
                } else {
                    return fail(format!("assignment to unknown {name}"));
                }
            }
            Expr::Field(object, field) => {
                let object_ty = self.value(object, None, code)?;
                let (struct_name, field_ty) = self.field(&object_ty, field)?;
                self.expr(value, Some(&field_ty), code)?;
                code.push(Instr::StructSet(format!("${struct_name}"), format!("${field}")));
            }
            Expr::Index(array, index) => {
                let array_ty = self.value(array, None, code)?;
                let (array_name, elem) = self.array(&array_ty)?;
                self.value(index, None, code)?;
                self.expr(value, Some(&elem), code)?;
                code.push(Instr::ArraySet(format!("${array_name}")));
            }
            Expr::Memory { label, ty, address } => {
                self.value(address, None, code)?;
                self.expr(value, Some(&Ty::I32), code)?;
                let op = match ty.as_str() {
                    "i32" | "u32" => "i32.store",
                    "i8" | "u8" => "i32.store8",
                    "i16" | "u16" => "i32.store16",
                    "i64" => "i64.store",
                    "f64" => "f64.store",
                    "f32" => "f32.store",
                    _ => return fail(format!("memory store of {ty}")),
                };
                code.push(Instr::Memory(op, Some(format!("${label}"))));
            }
            Expr::Paren(inner) => self.assign(inner, value, code)?,
            _ => return fail(format!("cannot assign to {target:?}")),
        }
        Ok(())
    }

    // Expressions

    /// Compile an expression that must produce a value.
    fn value(&mut self, expr: &Expr, expected: Option<&Ty>, code: &mut Vec<Instr>) -> Result<Ty> {
        match self.expr(expr, expected, code)? {
            Some(ty) => Ok(ty),
            None => fail(format!("{expr:?} has no value")),
        }
    }

    fn expr(&mut self, expr: &Expr, expected: Option<&Ty>, code: &mut Vec<Instr>) -> Result<Option<Ty>> {
        let ty = match expr {
            Expr::Int(value, suffix) => match (suffix.as_deref(), expected) {
                (Some("i31"), _) => {
                    code.push(Instr::I32(*value as i32));
                    code.push(S("ref.i31"));
                    Ty::I31Ref
                }
                (Some("i64"), _) | (None, Some(Ty::I64)) => {
                    code.push(Instr::I64(*value as i64));
                    Ty::I64
                }
                (Some("f64"), _) | (None, Some(Ty::F64)) => {
                    code.push(Instr::F64(*value as f64));
                    Ty::F64
                }
                (Some("f32"), _) | (None, Some(Ty::F32)) => {
                    code.push(Instr::F32(*value as f32));
                    Ty::F32
                }
                _ => {
                    code.push(Instr::I32(*value as i32));
                    Ty::I32
                }
            },
            Expr::Float(value) => match expected {
                Some(Ty::F64) => {
                    code.push(Instr::F64(*value));
                    Ty::F64
                }
                _ => {
                    code.push(Instr::F32(*value as f32));
                    Ty::F32
                }
            },
            Expr::Char(c) => {
                code.push(Instr::I32(*c as i32));
                Ty::I32
            }
            Expr::Str(text) => {
                let units: Vec<u32> = text.chars().map(|c| c as u32).collect();
                if units.iter().all(|&u| u < 256) {
                    for unit in &units {
                        code.push(Instr::I32(*unit as i32));
                    }
                    code.push(Instr::ArrayNewFixed("$StringBytes".into(), units.len() as u32));
                } else {
                    let units: Vec<u16> = text.encode_utf16().collect();
                    for unit in &units {
                        code.push(Instr::I32(i32::from(*unit)));
                    }
                    code.push(Instr::ArrayNewFixed("$StringChars".into(), units.len() as u32));
                }
                Ty::Ref(if units.iter().all(|&u| u < 256) { "StringBytes" } else { "StringChars" }.into(), false)
            }
            Expr::Null => {
                code.push(Instr::RefNull(match expected {
                    Some(ty @ (Ty::Ref(..) | Ty::Anyref | Ty::I31Ref)) => ty.clone(),
                    _ => Ty::Anyref,
                }));
                Ty::NullRef
            }
            Expr::Ident(name) => {
                // A global shadows a local of the same name.
                if let Some(ty) = self.program.globals.get(name) {
                    code.push(Instr::GlobalGet(format!("${name}")));
                    ty.clone()
                } else if let Some(ty) = self.local_type(name) {
                    let ty = ty.clone();
                    code.push(Instr::LocalGet(format!("${name}")));
                    ty
                } else if let Some(signature) = self.program.functions.get(name) {
                    code.push(Instr::RefFunc(format!("${name}")));
                    Ty::Func {
                        params: signature.params.clone(),
                        result: signature.result.clone().map(Box::new),
                    }
                } else {
                    return fail(format!("unknown name {name}"));
                }
            }
            Expr::Path(ty, constant) => {
                let op = match (ty.as_str(), constant.as_str()) {
                    ("f64", "NAN") => "f64.const nan",
                    ("f64", "INFINITY") => "f64.const inf",
                    ("f64", "NEG_INFINITY") => "f64.const -inf",
                    _ => return fail(format!("unknown constant {ty}::{constant}")),
                };
                code.push(S(op));
                Ty::F64
            }
            Expr::Call(name, args) if name == "array_copy" || name == "array_fill" => {
                let type_name = |arg: &Expr| match arg {
                    Expr::Ident(name) => Ok(name.clone()),
                    _ => fail(format!("{name} takes array type names")),
                };
                if name == "array_copy" {
                    let [destination, source, rest @ ..] = &args[..] else { return fail("array_copy arguments") };
                    let (destination, source) = (type_name(destination)?, type_name(source)?);
                    for arg in rest {
                        self.value(arg, None, code)?;
                    }
                    code.push(Instr::ArrayCopy(format!("${destination}"), format!("${source}")));
                } else {
                    let [array_type, array, offset, value, count] = &args[..] else { return fail("array_fill arguments") };
                    let array_type = type_name(array_type)?;
                    let (_, elem) = self.array(&Ty::Ref(array_type.clone(), false))?;
                    self.value(array, None, code)?;
                    self.value(offset, None, code)?;
                    self.value(value, Some(&elem), code)?;
                    self.value(count, None, code)?;
                    code.push(Instr::ArrayFill(format!("${array_type}")));
                }
                return Ok(None);
            }
            Expr::Call(name, args) if self.local_type(name).is_some() => {
                // A call through a local function reference.
                let ty = self.local_type(name).cloned().unwrap();
                let Ty::Ref(type_name, _) = &ty else { return fail(format!("{name} is not a function")) };
                let Some(TypeDef::Alias(Ty::Func { params, result })) = self.program.types.get(type_name) else {
                    return fail(format!("{name} is not a function"));
                };
                for (arg, ty) in args.iter().zip(params) {
                    self.value(arg, Some(ty), code)?;
                }
                code.push(Instr::LocalGet(format!("${name}")));
                code.push(Instr::CallRef(format!("${type_name}")));
                return Ok(result.as_deref().cloned());
            }
            Expr::Call(name, args) => {
                let Some(signature) = self.program.functions.get(name) else {
                    // A function defined after expansion: its result is what
                    // the context expects.
                    for arg in args {
                        self.value(arg, None, code)?;
                    }
                    code.push(Instr::Call(format!("${name}")));
                    return Ok(expected.cloned());
                };
                if signature.params.len() != args.len() {
                    return fail(format!("{name} takes {} arguments", signature.params.len()));
                }
                for (arg, ty) in args.iter().zip(&signature.params) {
                    self.value(arg, Some(ty), code)?;
                }
                code.push(Instr::Call(format!("${name}")));
                return Ok(signature.result.clone());
            }
            Expr::Field(object, field) => {
                let object_ty = self.value(object, None, code)?;
                let (struct_name, field_ty) = self.field(&object_ty, field)?;
                code.push(Instr::StructGet(format!("${struct_name}"), format!("${field}")));
                field_ty
            }
            Expr::Index(array, index) => {
                let array_ty = self.value(array, None, code)?;
                let (array_name, elem) = self.array(&array_ty)?;
                self.value(index, None, code)?;
                if matches!(elem, Ty::I8 | Ty::I16) {
                    code.push(Instr::ArrayGetU(format!("${array_name}")));
                    Ty::I32
                } else {
                    code.push(Instr::ArrayGet(format!("${array_name}")));
                    elem
                }
            }
            Expr::Memory { label, ty, address } => {
                self.value(address, None, code)?;
                let (op, result) = match ty.as_str() {
                    "i32" | "u32" => ("i32.load", Ty::I32),
                    "i8" => ("i32.load8_s", Ty::I32),
                    "u8" => ("i32.load8_u", Ty::I32),
                    "i16" => ("i32.load16_s", Ty::I32),
                    "u16" => ("i32.load16_u", Ty::I32),
                    "i64" => ("i64.load", Ty::I64),
                    "f64" => ("f64.load", Ty::F64),
                    "f32" => ("f32.load", Ty::F32),
                    _ => return fail(format!("memory load of {ty}")),
                };
                code.push(Instr::Memory(op, Some(format!("${label}"))));
                result
            }
            Expr::Cast(operand, target) => {
                let from = self.value(operand, expected, code)?;
                self.cast(&from, target, code)?;
                target.clone()
            }
            Expr::Unary(UnOp::Not, operand) => {
                let ty = self.value(operand, None, code)?;
                match ty {
                    Ty::I64 => code.push(S("i64.eqz")),
                    // A boxed boolean stays boxed.
                    Ty::I31Ref => {
                        code.extend([S("i31.get_s"), S("i32.eqz"), S("ref.i31")]);
                        return Ok(Some(Ty::I31Ref));
                    }
                    _ => code.push(S("i32.eqz")),
                }
                Ty::I32
            }
            Expr::Unary(UnOp::Neg, operand) => {
                let ty = self.value(operand, None, code)?;
                match ty {
                    Ty::F32 => code.push(S("f32.neg")),
                    Ty::F64 => code.push(S("f64.neg")),
                    Ty::I64 => {
                        code.push(Instr::I64(-1));
                        code.push(S("i64.mul"));
                    }
                    _ => {
                        code.push(Instr::I32(-1));
                        code.push(S("i32.mul"));
                    }
                }
                ty
            }
            Expr::Binary(op, left, right) if op.is_logical() => self.logical(*op, left, right, code)?,
            Expr::Binary(op, left, right) => {
                let mut left_code = Vec::new();
                let left_ty = self.value(left, None, &mut left_code)?;
                let mut right_code = Vec::new();
                let right_ty = self.value(right, None, &mut right_code)?;
                // i31ref operands compare and compute as their i32 values.
                let (mut left_ty, mut right_ty) = (left_ty, right_ty);
                if left_ty == Ty::I31Ref && right_ty == Ty::I31Ref {
                    left_code.push(S("i31.get_s"));
                    right_code.push(S("i31.get_s"));
                    left_ty = Ty::I32;
                    right_ty = Ty::I32;
                }
                code.append(&mut left_code);
                if is_reference(&left_ty) || is_reference(&right_ty) {
                    if !matches!(op, BinOp::Eq | BinOp::Ne) || !is_reference(&left_ty) || !is_reference(&right_ty) {
                        // Mixed i31ref and i32 operands compare as numbers.
                        if left_ty == Ty::I31Ref && numeric_rank(&right_ty).is_some() {
                            code.push(S("i31.get_s"));
                            code.append(&mut right_code);
                            code.push(S(binary_op(*op, &right_ty)?));
                            return Ok(Some(if op.is_comparison() { Ty::I32 } else { right_ty }));
                        }
                        return fail(format!("{op:?} on {left_ty:?} and {right_ty:?}"));
                    }
                    code.append(&mut right_code);
                    code.push(S("ref.eq"));
                    if *op == BinOp::Ne {
                        code.push(S("i32.eqz"));
                    }
                    return Ok(Some(Ty::I32));
                }
                let (Some(left_rank), Some(right_rank)) = (numeric_rank(&left_ty), numeric_rank(&right_ty)) else {
                    return fail(format!("{op:?} on {left_ty:?} and {right_ty:?}"));
                };
                let integer = |rank| rank < 2;
                if integer(left_rank) != integer(right_rank) {
                    return fail(format!("{op:?} on {left_ty:?} and {right_ty:?}"));
                }
                let ty = if left_rank >= right_rank { left_ty.clone() } else { right_ty.clone() };
                convert(&left_ty, &ty, code)?;
                code.append(&mut right_code);
                convert(&right_ty, &ty, code)?;
                code.push(S(binary_op(*op, &ty)?));
                if op.is_comparison() {
                    Ty::I32
                } else if matches!(ty, Ty::I8 | Ty::I16) {
                    Ty::I32
                } else {
                    ty
                }
            }
            Expr::Paren(inner) => return self.expr(inner, expected, code),
            Expr::Struct(name, values) => {
                let fields = self.struct_fields(name)?;
                for field in fields {
                    let Some((_, value)) = values.iter().find(|(n, _)| *n == field.name) else {
                        return fail(format!("{name} literal lacks {}", field.name));
                    };
                    self.value(value, Some(&field.ty), code)?;
                }
                code.push(Instr::StructNew(format!("${name}")));
                Ty::Ref(name.clone(), false)
            }
            Expr::Array(elems) => {
                let Some(ty) = expected else { return fail("array literal without a type") };
                let (array_name, elem) = self.array(ty)?;
                for value in elems {
                    self.value(value, Some(&elem), code)?;
                }
                code.push(Instr::ArrayNewFixed(format!("${array_name}"), elems.len() as u32));
                Ty::Ref(array_name, false)
            }
            Expr::ArrayRepeat(value, count) => {
                let Some(ty) = expected else { return fail("array literal without a type") };
                let (array_name, elem) = self.array(ty)?;
                self.value(value, Some(&elem), code)?;
                self.value(count, None, code)?;
                code.push(Instr::ArrayNew(format!("${array_name}")));
                Ty::Ref(array_name, false)
            }
            Expr::RefTest(value, ty) => {
                self.value(value, None, code)?;
                code.push(Instr::RefTest(ty.clone()));
                Ty::I32
            }
            Expr::Data(text) => {
                code.push(Instr::Data(text.clone()));
                Ty::I32
            }
            Expr::Len(array) => {
                self.value(array, None, code)?;
                code.push(S("array.len"));
                Ty::I32
            }
            Expr::Throw(tag, value) => {
                let param = self.tag_param(tag);
                self.value(value, param.as_ref(), code)?;
                code.push(Instr::Throw(format!("${tag}")));
                return Ok(None);
            }
            Expr::Assign(target, value) => {
                self.assign(target, value, code)?;
                return Ok(None);
            }
            Expr::Intrinsic(name, operand) => {
                let (input, output, op): (Option<Ty>, Option<Ty>, &str) = match name.as_str() {
                    "f64_to_bits" => (Some(Ty::F64), Some(Ty::I64), "i64.reinterpret_f64"),
                    "f64_from_bits" => (Some(Ty::I64), Some(Ty::F64), "f64.reinterpret_i64"),
                    "f32_to_bits" => (Some(Ty::F32), Some(Ty::I32), "i32.reinterpret_f32"),
                    "f32_from_bits" => (Some(Ty::I32), Some(Ty::F32), "f32.reinterpret_i32"),
                    _ => (None, None, ""),
                };
                let ty = self.value(operand, input.as_ref(), code)?;
                if let Some(output) = output {
                    code.push(S(op));
                    output
                } else {
                    let f32 = ty == Ty::F32;
                    code.push(S(match (name.as_str(), f32) {
                        ("floor", false) => "f64.floor",
                        ("floor", true) => "f32.floor",
                        ("trunc", false) => "f64.trunc",
                        _ => "f32.trunc",
                    }));
                    ty
                }
            }
        };
        Ok(Some(ty))
    }

    /// Whether an operand is simple enough to evaluate unconditionally as
    /// the right side of `&&` and `||`, or to join the test before it in a
    /// condition: it reads locals and globals and computes with operators
    /// (`effect_free`), its tree is at most four levels deep (`depth`), and
    /// it cannot trap (`traps`, which needs its types: the operand is
    /// compiled, and whatever locals that declares are forgotten again).
    fn pure(&mut self, expr: &Expr) -> bool {
        if !effect_free(expr) || depth(expr) > 4 {
            return false;
        }
        let locals = self.locals.len();
        let mut code = Vec::new();
        let pure = self.expr(expr, None, &mut code).is_ok() && !code.iter().any(traps);
        for (name, _) in self.locals.drain(locals..) {
            self.local_index.remove(&name);
        }
        pure
    }

    fn tag_param(&self, tag: &str) -> Option<Ty> {
        let ty = self.program.tags.get(tag)?;
        match self.program.types.get(ty)? {
            TypeDef::Alias(Ty::Func { params, .. }) => params.first().cloned(),
            _ => None,
        }
    }

    fn cast(&mut self, from: &Ty, to: &Ty, code: &mut Vec<Instr>) -> Result<()> {
        if from == to {
            return Ok(());
        }
        if numeric_rank(from).is_some() && numeric_rank(to).is_some() {
            return convert(from, to, code);
        }
        match (from, to) {
            (Ty::I32, Ty::I31Ref) | (Ty::I31Ref, Ty::I32) => convert(from, to, code),
            // A null of the target type.
            (Ty::NullRef, Ty::Ref(..)) => {
                code.push(S("drop"));
                code.push(Instr::RefNull(to.clone()));
                Ok(())
            }
            (_, Ty::Ref(..)) => {
                code.push(Instr::RefCast(to.clone()));
                Ok(())
            }
            (_, Ty::Anyref) if is_reference(from) => Ok(()),
            (_, Ty::I31Ref) if is_reference(from) => {
                code.push(Instr::RefCast(Ty::I31Ref));
                Ok(())
            }
            _ => fail(format!("cannot cast {from:?} to {to:?}")),
        }
    }

    fn logical(&mut self, op: BinOp, left: &Expr, right: &Expr, code: &mut Vec<Instr>) -> Result<Ty> {
        let and = op == BinOp::LogicalAnd;
        if self.pure(right) {
            if and {
                // Both operands 0 or 1.
                self.operand(left, code)?;
                self.operand(right, code)?;
                code.push(S("i32.and"));
            } else {
                // Any nonzero bit makes the result true.
                self.value(left, None, code)?;
                self.value(right, None, code)?;
                code.push(S("i32.or"));
                if !boolean(left) || !boolean(right) {
                    code.push(Instr::I32(0));
                    code.push(S("i32.ne"));
                }
            }
            return Ok(Ty::I32);
        }
        // A false left side of `&&` is the result as it is; a true left
        // side of `||` must be 1.
        if and {
            self.value(left, None, code)?;
        } else {
            self.operand(left, code)?;
        }
        self.declare(&LOGICAL_RESULT[1..], Ty::I32);
        code.push(Instr::LocalTee(LOGICAL_RESULT.into()));
        if !and {
            code.push(S("i32.eqz"));
        }
        let mut then = Vec::new();
        self.value(right, None, &mut then)?;
        if !boolean(right) {
            then.push(Instr::I32(0));
            then.push(S("i32.ne"));
        }
        then.push(Instr::LocalSet(LOGICAL_RESULT.into()));
        code.push(Instr::If(then, None));
        code.push(Instr::LocalGet(LOGICAL_RESULT.into()));
        Ok(Ty::I32)
    }
}
