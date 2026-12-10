//! The syntax tree of a `wasm!` program.

/// A source type.
#[derive(Debug, Clone, PartialEq)]
pub enum Ty {
    I32,
    I64,
    F32,
    F64,
    I8,
    I16,
    I31Ref,
    Anyref,
    NullRef,
    /// A reference to a declared type, nullable or not.
    Ref(String, bool),
    Array { mutable: bool, elem: Box<Ty> },
    Func { params: Vec<Ty>, result: Option<Box<Ty>> },
}

impl Ty {
    pub fn is_numeric(&self) -> bool {
        matches!(self, Ty::I32 | Ty::I64 | Ty::F32 | Ty::F64 | Ty::I8 | Ty::I16)
    }
}

#[derive(Debug, Clone)]
pub struct Field {
    pub name: String,
    pub ty: Ty,
    pub mutable: bool,
}

/// A declared (named) type.
#[derive(Debug, Clone)]
pub enum TypeDef {
    Struct(Vec<Field>),
    /// `type Name = <type>;`: an array or function type.
    Alias(Ty),
}

#[derive(Debug, Clone)]
pub struct Param {
    pub name: String,
    pub ty: Ty,
}

#[derive(Debug)]
pub enum Item {
    Import { module: String, field: String, name: String, params: Vec<Param>, result: Option<Ty> },
    Memory { label: String, pages: i64, export: Option<String> },
    Type { name: String, def: TypeDef },
    Rec(Vec<(String, TypeDef)>),
    Tag { name: String, ty: String },
    Static { name: String, mutable: bool, ty: Ty, init: Expr },
    Function(Function),
}

#[derive(Debug)]
pub struct Function {
    pub name: String,
    pub params: Vec<Param>,
    pub result: Option<Ty>,
    pub export: Option<String>,
    pub body: Vec<Stmt>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    And,
    Or,
    Xor,
    Shl,
    Shr,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    LogicalAnd,
    LogicalOr,
}

impl BinOp {
    pub fn is_comparison(self) -> bool {
        matches!(self, BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge)
    }
    pub fn is_logical(self) -> bool {
        matches!(self, BinOp::LogicalAnd | BinOp::LogicalOr)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnOp {
    Not,
    Neg,
}

#[derive(Debug, Clone)]
pub enum Expr {
    /// An integer literal, its value and type suffix.
    Int(i128, Option<String>),
    /// A float literal: its value.
    Float(f64),
    Str(String),
    Char(char),
    Null,
    Ident(String),
    /// `ty::CONSTANT`, as `f64::NAN`.
    Path(String, String),
    Call(String, Vec<Expr>),
    Field(Box<Expr>, String),
    Index(Box<Expr>, Box<Expr>),
    /// `label::<ty>[address]`.
    Memory { label: String, ty: String, address: Box<Expr> },
    Cast(Box<Expr>, Ty),
    Unary(UnOp, Box<Expr>),
    Binary(BinOp, Box<Expr>, Box<Expr>),
    Paren(Box<Expr>),
    Struct(String, Vec<(String, Expr)>),
    Array(Vec<Expr>),
    ArrayRepeat(Box<Expr>, Box<Expr>),
    /// `name!(...)`: the intrinsics. `ref_test!` takes a type, `throw!` a tag.
    RefTest(Box<Expr>, Ty),
    Data(String),
    Len(Box<Expr>),
    Throw(String, Box<Expr>),
    Intrinsic(String, Box<Expr>),
    /// An assignment used as a (valueless) expression: `return a.f = v;`.
    Assign(Box<Expr>, Box<Expr>),
}

#[derive(Debug, Clone)]
pub enum Stmt {
    Let { name: String, ty: Ty, init: Option<Expr> },
    Expr(Expr),
    Assign(Expr, Expr),
    If { cond: Expr, then: Vec<Stmt>, otherwise: Option<Vec<Stmt>> },
    While { cond: Expr, body: Vec<Stmt> },
    Break,
    Continue,
    Return(Option<Expr>),
    Try { body: Vec<Stmt>, catches: Vec<Catch> },
    Block(Vec<Stmt>),
}

#[derive(Debug, Clone)]
pub struct Catch {
    pub tag: String,
    pub binding: Option<(String, Ty)>,
    pub body: Vec<Stmt>,
}
