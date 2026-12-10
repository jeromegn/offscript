//! Parses `wasm!` source from Rust tokens.
//!
//! The language borrows Rust's lexical structure and expression precedence,
//! but not all of its grammar (`[mut T]` array types, `mut` struct fields,
//! intrinsic macros), so it is parsed from token trees directly.

use crate::ast::*;
use proc_macro2::{Delimiter, Span, TokenStream, TokenTree};

#[derive(Debug, Clone)]
pub enum Tok {
    Ident(String, Span),
    Punct(&'static str, Span),
    Lit(String, Span),
    Group(Delimiter, Vec<Tok>, Span),
}

impl Tok {
    fn span(&self) -> Span {
        match self {
            Tok::Ident(_, span) | Tok::Punct(_, span) | Tok::Lit(_, span) | Tok::Group(_, _, span) => {
                *span
            }
        }
    }
}

#[derive(Debug)]
pub struct Error {
    pub span: Span,
    pub message: String,
}

pub type Result<T> = std::result::Result<T, Error>;

const OPERATORS: &[&str] = &[
    "<<=", ">>=", "...", "..=", "==", "!=", "<=", ">=", "&&", "||", "->", "::", "+=", "-=",
    "*=", "/=", "%=", "&=", "|=", "^=", "<<", ">>", "=>", "..", "=", "<", ">", "!", "~", "+",
    "-", "*", "/", "%", "^", "&", "|", "@", ".", ",", ";", ":", "#", "$", "?", "'",
];

/// Token trees with multi-character operators joined.
pub fn tokens(stream: TokenStream) -> Vec<Tok> {
    let mut out = Vec::new();
    let mut run = String::new();
    let mut run_span = Span::call_site();
    let flush = |run: &mut String, span: Span, out: &mut Vec<Tok>| {
        let mut rest = run.as_str();
        while !rest.is_empty() {
            let op = OPERATORS
                .iter()
                .find(|op| rest.starts_with(**op))
                .unwrap_or_else(|| panic!("wasm!: unknown punctuation {rest}"));
            out.push(Tok::Punct(op, span));
            rest = &rest[op.len()..];
        }
        run.clear();
    };
    for tree in stream {
        match tree {
            TokenTree::Punct(punct) => {
                if run.is_empty() {
                    run_span = punct.span();
                }
                run.push(punct.as_char());
                if punct.spacing() == proc_macro2::Spacing::Alone {
                    flush(&mut run, run_span, &mut out);
                }
            }
            other => {
                flush(&mut run, run_span, &mut out);
                out.push(match other {
                    TokenTree::Ident(ident) => Tok::Ident(ident.to_string(), ident.span()),
                    TokenTree::Literal(lit) => Tok::Lit(lit.to_string(), lit.span()),
                    TokenTree::Group(group) => {
                        Tok::Group(group.delimiter(), tokens(group.stream()), group.span())
                    }
                    TokenTree::Punct(_) => unreachable!(),
                });
            }
        }
    }
    flush(&mut run, run_span, &mut out);
    // `Nullable<T>=` closes the type before the `=`.
    let mut i = 3;
    while i < out.len() {
        if let (Tok::Ident(generic, _), Tok::Punct("<", _), Tok::Ident(..), Tok::Punct(">=", span)) =
            (&out[i - 3], &out[i - 2], &out[i - 1], &out[i])
        {
            if generic == "Nullable" {
                let span = *span;
                out[i] = Tok::Punct(">", span);
                out.insert(i + 1, Tok::Punct("=", span));
            }
        }
        i += 1;
    }
    out
}

pub struct Parser<'a> {
    toks: &'a [Tok],
    at: usize,
    /// Inside an `if` or `while` condition, where `Name {` opens the body.
    no_struct: bool,
    /// The first `>` of a `>>` has closed a type argument.
    split_angle: bool,
}

fn error<T>(span: Span, message: impl Into<String>) -> Result<T> {
    Err(Error { span, message: message.into() })
}

impl<'a> Parser<'a> {
    pub fn new(toks: &'a [Tok]) -> Self {
        Parser { toks, at: 0, no_struct: false, split_angle: false }
    }

    fn peek(&self) -> Option<&'a Tok> {
        self.toks.get(self.at)
    }
    fn peek_at(&self, offset: usize) -> Option<&'a Tok> {
        self.toks.get(self.at + offset)
    }
    fn next(&mut self) -> Option<&'a Tok> {
        let tok = self.toks.get(self.at);
        self.at += 1;
        tok
    }
    fn span(&self) -> Span {
        self.peek().or(self.toks.last()).map_or_else(Span::call_site, Tok::span)
    }
    fn at_end(&self) -> bool {
        self.at >= self.toks.len()
    }
    fn is_punct(&self, op: &str) -> bool {
        matches!(self.peek(), Some(Tok::Punct(p, _)) if *p == op)
    }
    fn is_ident(&self, name: &str) -> bool {
        matches!(self.peek(), Some(Tok::Ident(i, _)) if i == name)
    }
    fn eat_punct(&mut self, op: &str) -> bool {
        if self.is_punct(op) {
            self.at += 1;
            true
        } else {
            false
        }
    }
    fn eat_ident(&mut self, name: &str) -> bool {
        if self.is_ident(name) {
            self.at += 1;
            true
        } else {
            false
        }
    }
    fn expect_punct(&mut self, op: &str) -> Result<()> {
        if self.eat_punct(op) {
            Ok(())
        } else {
            error(self.span(), format!("expected `{op}`"))
        }
    }
    fn ident(&mut self) -> Result<String> {
        match self.next() {
            Some(Tok::Ident(name, _)) => Ok(name.clone()),
            other => error(other.map_or_else(Span::call_site, Tok::span), "expected an identifier"),
        }
    }
    fn group(&mut self, delimiter: Delimiter) -> Result<&'a [Tok]> {
        match self.next() {
            Some(Tok::Group(d, toks, _)) if *d == delimiter => Ok(toks),
            other => error(
                other.map_or_else(Span::call_site, Tok::span),
                format!("expected a {delimiter:?} group"),
            ),
        }
    }
    fn string(&mut self) -> Result<String> {
        match self.next() {
            Some(Tok::Lit(text, span)) if text.starts_with('"') => unescape(&text[1..text.len() - 1], *span),
            other => error(other.map_or_else(Span::call_site, Tok::span), "expected a string literal"),
        }
    }
    fn sub<'b, T>(&self, toks: &'b [Tok], parse: impl FnOnce(&mut Parser<'b>) -> Result<T>) -> Result<T> {
        let mut parser = Parser::new(toks);
        let value = parse(&mut parser)?;
        if !parser.at_end() {
            return error(parser.span(), "unexpected tokens");
        }
        Ok(value)
    }

    // Items

    pub fn items(&mut self) -> Result<Vec<Item>> {
        let mut items = Vec::new();
        while !self.at_end() {
            self.item(&mut items)?;
        }
        Ok(items)
    }

    fn item(&mut self, items: &mut Vec<Item>) -> Result<()> {
        let mut import = None;
        let mut export = None;
        while self.eat_punct("#") {
            let attribute = self.group(Delimiter::Bracket)?;
            let (name, args) = self.sub(attribute, |p| {
                let name = p.ident()?;
                let args = p.group(Delimiter::Parenthesis)?;
                Ok((name, args))
            })?;
            let strings = self.sub(args, |p| {
                let mut strings = vec![p.string()?];
                while p.eat_punct(",") {
                    strings.push(p.string()?);
                }
                Ok(strings)
            })?;
            match (name.as_str(), strings.as_slice()) {
                ("import", [module, field]) => import = Some((module.clone(), field.clone())),
                ("export", [name]) => export = Some(name.clone()),
                _ => return error(self.span(), format!("unknown attribute {name}")),
            }
        }
        let span = self.span();
        let keyword = self.ident()?;
        match keyword.as_str() {
            "fn" => {
                let name = self.ident()?;
                let params = self.params()?;
                let result = if self.eat_punct("->") { Some(self.ty()?) } else { None };
                if let Some((module, field)) = import {
                    self.expect_punct(";")?;
                    items.push(Item::Import { module, field, name, params, result });
                } else {
                    let body = self.block()?;
                    items.push(Item::Function(Function { name, params, result, export, body }));
                }
            }
            "memory" | "tag" | "rec" => {
                self.expect_punct("!")?;
                if keyword == "rec" {
                    let toks = self.group(Delimiter::Brace)?;
                    let group = self.sub(toks, |p| {
                        let mut group = Vec::new();
                        while !p.at_end() {
                            group.push(p.type_def()?);
                        }
                        Ok(group)
                    })?;
                    items.push(Item::Rec(group));
                    return Ok(());
                }
                let args = self.group(Delimiter::Parenthesis)?;
                self.eat_punct(";");
                if keyword == "memory" {
                    let (label, pages) = self.sub(args, |p| {
                        let label = p.string()?;
                        p.expect_punct(",")?;
                        let pages = match p.next() {
                            Some(Tok::Lit(text, span)) => int_literal(text, *span)?.0 as i64,
                            _ => return error(p.span(), "expected a page count"),
                        };
                        Ok((label, pages))
                    })?;
                    items.push(Item::Memory { label, pages, export });
                } else {
                    let (name, ty) = self.sub(args, |p| {
                        let name = p.ident()?;
                        p.expect_punct(",")?;
                        Ok((name, p.ident()?))
                    })?;
                    items.push(Item::Tag { name, ty });
                }
            }
            "type" | "struct" => {
                self.at -= 1;
                let (name, def) = self.type_def()?;
                items.push(Item::Type { name, def });
            }
            "static" => {
                let mutable = self.eat_ident("mut");
                let name = self.ident()?;
                self.expect_punct(":")?;
                let ty = self.ty()?;
                self.expect_punct("=")?;
                let init = self.expr()?;
                self.expect_punct(";")?;
                items.push(Item::Static { name, mutable, ty, init });
            }
            _ => return error(span, format!("unexpected `{keyword}`")),
        }
        Ok(())
    }

    fn type_def(&mut self) -> Result<(String, TypeDef)> {
        if self.eat_ident("type") {
            let name = self.ident()?;
            self.expect_punct("=")?;
            let ty = self.ty()?;
            self.expect_punct(";")?;
            return Ok((name, TypeDef::Alias(ty)));
        }
        if !self.eat_ident("struct") {
            return error(self.span(), "expected `type` or `struct`");
        }
        let name = self.ident()?;
        let body = self.group(Delimiter::Brace)?;
        let fields = self.sub(body, |p| {
            let mut fields = Vec::new();
            while !p.at_end() {
                let name = p.ident()?;
                p.expect_punct(":")?;
                let mutable = p.eat_ident("mut");
                let ty = p.ty()?;
                fields.push(Field { name, ty, mutable });
                if !p.eat_punct(",") {
                    break;
                }
            }
            Ok(fields)
        })?;
        self.eat_punct(";");
        Ok((name, TypeDef::Struct(fields)))
    }

    fn params(&mut self) -> Result<Vec<Param>> {
        let toks = self.group(Delimiter::Parenthesis)?;
        self.sub(toks, |p| {
            let mut params = Vec::new();
            while !p.at_end() {
                let name = p.ident()?;
                p.expect_punct(":")?;
                params.push(Param { name, ty: p.ty()? });
                if !p.eat_punct(",") {
                    break;
                }
            }
            Ok(params)
        })
    }

    /// Consume a closing `>`, splitting a `>>` or `>=`.
    fn close_angle(&mut self) -> Result<()> {
        match self.peek() {
            Some(Tok::Punct(">", _)) => {
                self.at += 1;
                Ok(())
            }
            Some(Tok::Punct(">>", _)) => {
                // The first half closes this type, the second its parent.
                if self.split_angle {
                    self.at += 1;
                }
                self.split_angle = !self.split_angle;
                Ok(())
            }
            _ => error(self.span(), "expected `>`"),
        }
    }

    pub fn ty(&mut self) -> Result<Ty> {
        let span = self.span();
        match self.next() {
            Some(Tok::Group(Delimiter::Bracket, toks, _)) => self.sub(toks, |p| {
                let mutable = p.eat_ident("mut");
                Ok(Ty::Array { mutable, elem: Box::new(p.ty()?) })
            }),
            Some(Tok::Ident(name, _)) => Ok(match name.as_str() {
                "i32" | "bool" => Ty::I32,
                "i64" => Ty::I64,
                "f32" => Ty::F32,
                "f64" => Ty::F64,
                "i8" => Ty::I8,
                "i16" => Ty::I16,
                "i31ref" => Ty::I31Ref,
                "anyref" => Ty::Anyref,
                "nullref" | "null" => Ty::NullRef,
                "Nullable" => {
                    self.expect_punct("<")?;
                    let inner = self.ty()?;
                    self.close_angle()?;
                    match inner {
                        Ty::Ref(name, _) => Ty::Ref(name, true),
                        other => other,
                    }
                }
                "fn" => {
                    let toks = self.group(Delimiter::Parenthesis)?;
                    let params = self.sub(toks, |p| {
                        let mut params = Vec::new();
                        while !p.at_end() {
                            // Parameter names document the type only.
                            if matches!(p.peek_at(1), Some(Tok::Punct(":", _))) {
                                p.at += 2;
                            }
                            params.push(p.ty()?);
                            if !p.eat_punct(",") {
                                break;
                            }
                        }
                        Ok(params)
                    })?;
                    let result = if self.eat_punct("->") { Some(Box::new(self.ty()?)) } else { None };
                    Ty::Func { params, result }
                }
                _ => Ty::Ref(name.clone(), false),
            }),
            _ => error(span, "expected a type"),
        }
    }

    // Statements

    pub fn block(&mut self) -> Result<Vec<Stmt>> {
        let toks = self.group(Delimiter::Brace)?;
        self.sub(toks, |p| {
            let mut stmts = Vec::new();
            while !p.at_end() {
                if p.eat_punct(";") {
                    continue;
                }
                stmts.push(p.stmt()?);
            }
            Ok(stmts)
        })
    }

    fn condition(&mut self) -> Result<Expr> {
        let saved = std::mem::replace(&mut self.no_struct, true);
        let cond = self.expr();
        self.no_struct = saved;
        cond
    }

    fn stmt(&mut self) -> Result<Stmt> {
        let span = self.span();
        if let Some(Tok::Ident(word, _)) = self.peek() {
            match word.as_str() {
                "let" => {
                    self.at += 1;
                    self.eat_ident("mut");
                    let name = self.ident()?;
                    self.expect_punct(":")?;
                    let ty = self.ty()?;
                    let init = if self.eat_punct("=") { Some(self.expr()?) } else { None };
                    self.expect_punct(";")?;
                    return Ok(Stmt::Let { name, ty, init });
                }
                "if" => {
                    self.at += 1;
                    return self.if_rest();
                }
                "while" => {
                    self.at += 1;
                    let cond = self.condition()?;
                    let body = self.block()?;
                    return Ok(Stmt::While { cond, body });
                }
                "break" | "continue" => {
                    self.at += 1;
                    self.expect_punct(";")?;
                    return Ok(if word == "break" { Stmt::Break } else { Stmt::Continue });
                }
                "return" => {
                    self.at += 1;
                    if self.eat_punct(";") {
                        return Ok(Stmt::Return(None));
                    }
                    let mut value = self.expr()?;
                    if self.eat_punct("=") {
                        value = Expr::Assign(Box::new(value), Box::new(self.expr()?));
                    }
                    self.expect_punct(";")?;
                    return Ok(Stmt::Return(Some(value)));
                }
                "try" => {
                    self.at += 1;
                    let body = self.block()?;
                    let mut catches = Vec::new();
                    while self.eat_ident("catch") {
                        let args = self.group(Delimiter::Parenthesis)?;
                        let (tag, binding) = self.sub(args, |p| {
                            let tag = p.ident()?;
                            let binding = if p.eat_punct(",") {
                                let name = p.ident()?;
                                p.expect_punct(":")?;
                                Some((name, p.ty()?))
                            } else {
                                None
                            };
                            Ok((tag, binding))
                        })?;
                        let body = self.block()?;
                        catches.push(Catch { tag, binding, body });
                    }
                    return Ok(Stmt::Try { body, catches });
                }
                _ => {}
            }
        }
        if let Some(Tok::Group(Delimiter::Brace, ..)) = self.peek() {
            return Ok(Stmt::Block(self.block()?));
        }
        let target = self.expr()?;
        let compound = |op: &str| match op {
            "+=" => Some(BinOp::Add),
            "-=" => Some(BinOp::Sub),
            "*=" => Some(BinOp::Mul),
            "/=" => Some(BinOp::Div),
            "%=" => Some(BinOp::Rem),
            "&=" => Some(BinOp::And),
            "|=" => Some(BinOp::Or),
            "^=" => Some(BinOp::Xor),
            "<<=" => Some(BinOp::Shl),
            ">>=" => Some(BinOp::Shr),
            _ => None,
        };
        let stmt = match self.peek() {
            Some(Tok::Punct("=", _)) => {
                self.at += 1;
                Stmt::Assign(target, self.expr()?)
            }
            Some(Tok::Punct(op, _)) if compound(op).is_some() => {
                let op = compound(op).unwrap();
                self.at += 1;
                let value = self.expr()?;
                Stmt::Assign(target.clone(), Expr::Binary(op, Box::new(target), Box::new(value)))
            }
            _ => Stmt::Expr(target),
        };
        if !self.eat_punct(";") && !self.at_end() {
            return error(span, "expected `;`");
        }
        Ok(stmt)
    }

    fn if_rest(&mut self) -> Result<Stmt> {
        let cond = self.condition()?;
        let then = self.block()?;
        let otherwise = if self.eat_ident("else") {
            if self.eat_ident("if") {
                Some(vec![self.if_rest()?])
            } else {
                Some(self.block()?)
            }
        } else {
            None
        };
        Ok(Stmt::If { cond, then, otherwise })
    }

    // Expressions

    pub fn expr(&mut self) -> Result<Expr> {
        self.binary(0)
    }

    fn binary_op(&self) -> Option<(BinOp, u8)> {
        let Some(Tok::Punct(op, _)) = self.peek() else { return None };
        Some(match *op {
            "||" => (BinOp::LogicalOr, 1),
            "&&" => (BinOp::LogicalAnd, 2),
            "==" => (BinOp::Eq, 3),
            "!=" => (BinOp::Ne, 3),
            "<" => (BinOp::Lt, 3),
            "<=" => (BinOp::Le, 3),
            ">" => (BinOp::Gt, 3),
            ">=" => (BinOp::Ge, 3),
            "|" => (BinOp::Or, 4),
            "^" => (BinOp::Xor, 5),
            "&" => (BinOp::And, 6),
            "<<" => (BinOp::Shl, 7),
            ">>" => (BinOp::Shr, 7),
            "+" => (BinOp::Add, 8),
            "-" => (BinOp::Sub, 8),
            "*" => (BinOp::Mul, 9),
            "/" => (BinOp::Div, 9),
            "%" => (BinOp::Rem, 9),
            _ => return None,
        })
    }

    fn binary(&mut self, min: u8) -> Result<Expr> {
        let mut left = self.cast()?;
        while let Some((op, precedence)) = self.binary_op() {
            if precedence < min {
                break;
            }
            self.at += 1;
            let right = self.binary(precedence + 1)?;
            left = Expr::Binary(op, Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn cast(&mut self) -> Result<Expr> {
        let mut value = self.unary()?;
        while self.eat_ident("as") {
            value = Expr::Cast(Box::new(value), self.ty()?);
        }
        Ok(value)
    }

    fn unary(&mut self) -> Result<Expr> {
        if self.eat_punct("!") {
            return Ok(Expr::Unary(UnOp::Not, Box::new(self.unary()?)));
        }
        if self.eat_punct("-") {
            return Ok(Expr::Unary(UnOp::Neg, Box::new(self.unary()?)));
        }
        self.postfix()
    }

    fn postfix(&mut self) -> Result<Expr> {
        let mut value = self.primary()?;
        loop {
            if self.is_punct(".") {
                self.at += 1;
                match self.next() {
                    Some(Tok::Ident(field, _)) => value = Expr::Field(Box::new(value), field.clone()),
                    Some(Tok::Lit(field, _)) => value = Expr::Field(Box::new(value), field.clone()),
                    _ => return error(self.span(), "expected a field"),
                }
                continue;
            }
            if let Some(Tok::Group(Delimiter::Bracket, toks, _)) = self.peek() {
                self.at += 1;
                let index = self.sub(toks, |p| p.expr())?;
                value = match value {
                    // `memory[address]` reads an i32 of the default memory.
                    Expr::Ident(label) if label == "memory" => {
                        Expr::Memory { label, ty: "i32".into(), address: Box::new(index) }
                    }
                    value => Expr::Index(Box::new(value), Box::new(index)),
                };
                continue;
            }
            return Ok(value);
        }
    }

    fn args(&mut self, toks: &[Tok]) -> Result<Vec<Expr>> {
        self.sub(toks, |p| {
            let mut args = Vec::new();
            while !p.at_end() {
                args.push(p.expr()?);
                if !p.eat_punct(",") {
                    break;
                }
            }
            Ok(args)
        })
    }

    fn primary(&mut self) -> Result<Expr> {
        let span = self.span();
        match self.next() {
            Some(Tok::Lit(text, span)) => literal(text, *span),
            Some(Tok::Group(Delimiter::Parenthesis, toks, _)) => {
                let inner = self.sub(toks, |p| p.expr())?;
                Ok(Expr::Paren(Box::new(inner)))
            }
            Some(Tok::Group(Delimiter::Bracket, toks, _)) => self.sub(toks, |p| {
                if p.at_end() {
                    return Ok(Expr::Array(Vec::new()));
                }
                let first = p.expr()?;
                if p.eat_punct(";") {
                    return Ok(Expr::ArrayRepeat(Box::new(first), Box::new(p.expr()?)));
                }
                let mut elems = vec![first];
                while p.eat_punct(",") {
                    if p.at_end() {
                        break;
                    }
                    elems.push(p.expr()?);
                }
                Ok(Expr::Array(elems))
            }),
            Some(Tok::Ident(name, _)) => {
                let name = name.clone();
                match name.as_str() {
                    "null" => return Ok(Expr::Null),
                    "true" => return Ok(Expr::Int(1, None)),
                    "false" => return Ok(Expr::Int(0, None)),
                    _ => {}
                }
                if self.is_punct("!") && matches!(self.peek_at(1), Some(Tok::Group(..))) {
                    self.at += 1;
                    let Some(Tok::Group(_, toks, _)) = self.next() else { unreachable!() };
                    return self.intrinsic(&name, toks, span);
                }
                if self.is_punct("::") {
                    self.at += 1;
                    if self.eat_punct("<") {
                        let ty = self.ident()?;
                        self.close_angle()?;
                        let toks = self.group(Delimiter::Bracket)?;
                        let address = self.sub(toks, |p| p.expr())?;
                        return Ok(Expr::Memory { label: name, ty, address: Box::new(address) });
                    }
                    let constant = self.ident()?;
                    return Ok(Expr::Path(name, constant));
                }
                if let Some(Tok::Group(Delimiter::Parenthesis, toks, _)) = self.peek() {
                    self.at += 1;
                    let args = self.args(toks)?;
                    return Ok(Expr::Call(name, args));
                }
                if !self.no_struct {
                    if let Some(Tok::Group(Delimiter::Brace, toks, _)) = self.peek() {
                        self.at += 1;
                        let fields = self.sub(toks, |p| {
                            let mut fields = Vec::new();
                            while !p.at_end() {
                                let field = p.ident()?;
                                let value = if p.eat_punct(":") {
                                    p.expr()?
                                } else {
                                    Expr::Ident(field.clone())
                                };
                                fields.push((field, value));
                                if !p.eat_punct(",") {
                                    break;
                                }
                            }
                            Ok(fields)
                        })?;
                        return Ok(Expr::Struct(name, fields));
                    }
                }
                Ok(Expr::Ident(name))
            }
            _ => error(span, "expected an expression"),
        }
    }

    fn intrinsic(&mut self, name: &str, toks: &[Tok], span: Span) -> Result<Expr> {
        match name {
            "ref_test" => self.sub(toks, |p| {
                let value = p.expr()?;
                p.expect_punct(",")?;
                let ty = p.ty()?;
                Ok(Expr::RefTest(Box::new(value), ty))
            }),
            "data" => self.sub(toks, |p| Ok(Expr::Data(p.string()?))),
            "len" => self.sub(toks, |p| Ok(Expr::Len(Box::new(p.expr()?)))),
            "throw" => self.sub(toks, |p| {
                let tag = p.ident()?;
                p.expect_punct(",")?;
                Ok(Expr::Throw(tag, Box::new(p.expr()?)))
            }),
            "floor" | "trunc" | "f32_from_bits" | "f32_to_bits" | "f64_from_bits" | "f64_to_bits" => {
                self.sub(toks, |p| Ok(Expr::Intrinsic(name.to_string(), Box::new(p.expr()?))))
            }
            _ => error(span, format!("unknown intrinsic {name}!")),
        }
    }
}

fn unescape(text: &str, span: Span) -> Result<String> {
    let mut out = String::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            Some('0') => out.push('\0'),
            Some('\\') => out.push('\\'),
            Some('"') => out.push('"'),
            Some('\'') => out.push('\''),
            Some('x') => {
                let hex: String = chars.by_ref().take(2).collect();
                out.push(u8::from_str_radix(&hex, 16).map_err(|_| Error { span, message: "bad escape".into() })? as char);
            }
            Some('u') => {
                let rest: String = chars.by_ref().take_while(|c| *c != '}').collect();
                let code = u32::from_str_radix(rest.trim_start_matches('{'), 16)
                    .ok()
                    .and_then(char::from_u32)
                    .ok_or_else(|| Error { span, message: "bad escape".into() })?;
                out.push(code);
            }
            Some('\n') => {
                // A line continuation skips the following whitespace.
                while chars.clone().next().is_some_and(char::is_whitespace) {
                    chars.next();
                }
            }
            _ => return error(span, "bad escape"),
        }
    }
    Ok(out)
}

const SUFFIXES: &[&str] = &["i31", "i32", "i64", "i8", "i16", "u8", "u16", "u32", "u64", "usize", "isize", "f32", "f64"];

fn int_literal(text: &str, span: Span) -> Result<(i128, Option<String>)> {
    let mut digits = text.replace('_', "");
    let mut suffix = None;
    let radix = if digits.starts_with("0x") { 16 } else if digits.starts_with("0b") { 2 } else if digits.starts_with("0o") { 8 } else { 10 };
    for candidate in SUFFIXES {
        if digits.ends_with(candidate) && !(radix == 16 && candidate.starts_with('f')) {
            digits.truncate(digits.len() - candidate.len());
            suffix = Some(candidate.to_string());
            break;
        }
    }
    let body = if radix == 10 { &digits[..] } else { &digits[2..] };
    i128::from_str_radix(body, radix)
        .map(|value| (value, suffix))
        .map_err(|_| Error { span, message: format!("bad integer {text}") })
}

fn literal(text: &str, span: Span) -> Result<Expr> {
    if let Some(inner) = text.strip_prefix('"') {
        return Ok(Expr::Str(unescape(&inner[..inner.len() - 1], span)?));
    }
    if let Some(inner) = text.strip_prefix('\'') {
        let value = unescape(&inner[..inner.len() - 1], span)?;
        return Ok(Expr::Char(value.chars().next().unwrap_or('\0')));
    }
    let is_hex = text.starts_with("0x");
    if !is_hex && (text.contains('.') || text.contains('e') || text.contains('E') || text.ends_with("f64") || text.ends_with("f32")) {
        let digits = text.replace('_', "");
        let digits = digits.trim_end_matches("f64").trim_end_matches("f32");
        return digits
            .parse::<f64>()
            .map(Expr::Float)
            .map_err(|_| Error { span, message: format!("bad float {text}") });
    }
    let (value, suffix) = int_literal(text, span)?;
    Ok(Expr::Int(value, suffix))
}
