//! Opt-in, deliberately small tier-0 checkpoint. Boa still validates the unit;
//! oxc emits supported ordinary function bodies without translating them to Wasm.
use anyhow::{Context, Result, ensure};
use oxc_ast::ast::*;
use std::collections::HashMap;
use tarnik_ast::WatModule;

mod catalog;
mod census;
mod islands;
mod runtime;
pub(crate) use catalog::{Catalog, Coverage};

/// None leaves tiering disabled. Zero selects the ordinary eager compiler.
pub fn threshold() -> Result<Option<u32>> {
    std::env::var("FERROSCRIPT_TIER_THRESHOLD")
        .ok()
        .map(|value| {
            if value == "inf" {
                Ok(u32::MAX)
            } else {
                value
                    .parse()
                    .context("FERROSCRIPT_TIER_THRESHOLD must be an unsigned integer or inf")
            }
        })
        .transpose()
}

// Compact instructions: opcode followed by little-endian operands, no padding.
// Registers are u16; addresses are u32. Only compiler-produced bytecode is loaded.
#[derive(Clone, Copy)]
#[repr(u8)]
enum Op {
    Return,
    Undefined,
    Null,
    True,
    False,
    Number,
    Load,
    Store,
    This,
    Read,
    Write,
    Get,
    Call,
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Equal,
    Throw,
    Resolve,
    Jump,
    JumpFalse,
    JumpTrue,
    NotEqual,
    LooseEqual,
    LooseNotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    BitAnd,
    BitOr,
    BitXor,
    Shl,
    Shr,
    Ushr,
    Neg,
    Plus,
    Not,
    BitNot,
    Typeof,
    TypeofName,
    Increment,
    Decrement,
    Numeric,
    String,
    Object,
    Array,
    DefineNamed,
    DefineKey,
    Prototype,
    Element,
    GetKey,
    PutNamed,
    PutKey,
    ReferenceKey,
    PropertyKey,
    ReadReference,
    In,
    Instanceof,
    WriteLocal,
    TailCall,
    Construct,
    Closure,
    FunctionName,
    FunctionKey,
    EnterScope,
    LeaveScope,
    InitLexical,
    WriteVar,
    CloneScope,
    Pattern,
    JumpNullish,
    JumpNotNullish,
    ToString,
}

struct LexicalBinding { key: u32, flags: u32, release: bool }
struct LexicalLayout { bindings: Vec<LexicalBinding>, captured: bool }
struct Creation { at: usize, start: u32, end: u32, environments: Vec<usize> }

pub(crate) struct Body {
    code: Vec<u8>,
    creations: Vec<Creation>,
    layouts: Vec<LexicalLayout>,
    layout_fixups: Vec<(usize, usize)>,
    patterns: Vec<(usize, u32)>,
    islands: Vec<(usize, u8, u32, Vec<usize>)>,
    names: Vec<String>,
    fixups: Vec<(usize, u32)>,
    scope_keys: Vec<u32>,
    binding_flags: Vec<u32>,
    release: Vec<bool>,
    release_arguments: bool,
    own_scope: bool,
    arguments: bool,
    arrow: bool,
    strings: Vec<Vec<u16>>,
    string_fixups: Vec<(usize, usize)>,
    jumps: Vec<usize>,
    registers: u16,
    parameters: u32,
}

impl Body {
    pub(crate) fn island_requests(&self) -> Vec<(u8, u32)> {
        self.islands.iter().map(|&(_, kind, ordinal, _)| (kind, ordinal)).collect()
    }
}

enum Reference<'a> {
    Local(u16),
    Binding(&'a str, u16),
    Named(&'a str, u16),
    Key(u16, u16),
}
fn binary_op(operator: &str) -> Option<Op> {
    Some(match operator {
        "+" => Op::Add,
        "-" => Op::Sub,
        "*" => Op::Mul,
        "/" => Op::Div,
        "%" => Op::Rem,
        "===" => Op::Equal,
        "!==" => Op::NotEqual,
        "==" => Op::LooseEqual,
        "!=" => Op::LooseNotEqual,
        "<" => Op::Less,
        "<=" => Op::LessEqual,
        ">" => Op::Greater,
        ">=" => Op::GreaterEqual,
        "&" => Op::BitAnd,
        "|" => Op::BitOr,
        "^" => Op::BitXor,
        "<<" => Op::Shl,
        ">>" => Op::Shr,
        ">>>" => Op::Ushr,
        "in" => Op::In,
        "instanceof" => Op::Instanceof,
        _ => return None,
    })
}
struct Branch<'a> {
    breaks: Vec<usize>,
    continues: Vec<usize>,
    loop_: bool,
    unlabelled: bool,
    labels: Vec<&'a str>,
    depth: usize,
}

struct Emitter<'a, 's> {
    body: Body,
    bindings: HashMap<oxc_syntax::symbol::SymbolId, u16>,
    scope_bindings: Vec<oxc_syntax::symbol::SymbolId>,
    scopes: &'s oxc_semantic::Scoping,
    field_captures: &'s islands::Captures,
    branches: Vec<Branch<'a>>,
    declarations: std::collections::HashSet<u32>,
    environments: Vec<usize>,
    declaration_ordinals: HashMap<u32, u32>,
    island_sites: HashMap<u32, (u8, u32)>,
    name_indices: HashMap<&'a str, u32>,
    next: u16,
    strict: bool,
    // Named expressions have a private self-binding that the enclosing Scope
    // does not contain. Reject references rather than resolving the outer name.
    private_name: Option<&'a str>,
    failure: Option<&'static str>,
}

impl<'a> Emitter<'a, '_> {
    fn unsupported<T>(&mut self, reason: &'static str) -> Option<T> {
        self.failure.get_or_insert(reason);
        None
    }
    fn op(&mut self, op: Op) {
        self.body.code.push(op as u8);
    }
    fn word(&mut self, value: u16) {
        self.body.code.extend(value.to_le_bytes());
    }
    fn reg_op(&mut self, op: Op, register: u16) {
        self.op(op);
        self.word(register);
    }
    fn name_index(&mut self, name: &'a str) -> u32 {
        *self.name_indices.entry(name).or_insert_with(|| {
            let index = self.body.names.len() as u32;
            self.body.names.push(name.into());
            index
        })
    }
    fn name(&mut self, op: Op, name: &'a str) {
        self.op(op);
        let index = self.name_index(name);
        self.body.fixups.push((self.body.code.len(), index));
        self.body.code.extend(0_u32.to_le_bytes());
        if matches!(op, Op::Get) {
            self.body.code.resize(self.body.code.len() + crate::lookups::SITE_BYTES, 0);
        }
    }
    fn temp(&mut self) -> Option<u16> {
        let register = self.next;
        self.next = self.next.checked_add(1)?;
        if self.next > 512 {
            return self.unsupported("register limit");
        }
        self.body.registers = self.body.registers.max(self.next);
        Some(register)
    }
    fn binding(&mut self, id: &BindingIdentifier<'a>) -> Option<u16> {
        let name = id.name.as_str();
        let symbol = id.symbol_id.get()?;
        if name == "arguments" || name == "eval" {
            return None;
        }
        if let Some(&register) = self.bindings.get(&symbol) {
            return Some(register);
        }
        // Scope bindings are not temporary registers. In particular the page
        // bootstrap has thousands of captured vars but a small expression
        // working set. Never widen the bounded root table for those vars.
        let register = if self.body.own_scope { 0 } else { self.temp()? };
        self.bindings.insert(symbol, register);
        if self.body.own_scope {
            let key = self.name_index(name);
            self.body.scope_keys.push(key);
            self.body.binding_flags.push(4);
            self.scope_bindings.push(symbol);
        }
        Some(register)
    }
    fn local(&self, id: &IdentifierReference<'a>) -> Option<u16> {
        self.scopes
            .get_reference(id.reference_id.get()?)
            .symbol_id()
            .and_then(|symbol| self.bindings.get(&symbol).copied())
    }
    fn jump(&mut self, op: Op) -> usize {
        self.op(op);
        let at = self.body.code.len();
        self.body.code.extend(0u32.to_le_bytes());
        self.body.jumps.push(at);
        at
    }
    fn patch(&mut self, at: usize, to: usize) {
        self.body.code[at..at + 4].copy_from_slice(&(to as u32).to_le_bytes());
    }
    fn jump_to(&mut self, to: usize) {
        let at = self.jump(Op::Jump);
        self.patch(at, to);
    }
    fn end_branch(&mut self, continue_to: usize) {
        let branch = self.branches.pop().unwrap();
        for at in branch.breaks {
            self.patch(at, self.body.code.len());
        }
        for at in branch.continues {
            self.patch(at, continue_to);
        }
    }
    fn closure(&mut self, span: oxc_span::Span) {
        self.op(Op::Closure);
        self.body.creations.push(Creation { at: self.body.code.len(), start: span.start, end: span.end, environments: self.environments.clone() });
        self.body.code.extend(0u32.to_le_bytes());
    }
    fn island(&mut self, start: u32) -> Option<()> {
        let &(kind, ordinal) = self.island_sites.get(&start)?;
        self.op(Op::Pattern); // same borrowed lexical/function-Scope ABI
        self.body.islands.push((self.body.code.len(), kind, ordinal, self.environments.clone()));
        self.body.code.extend(0u32.to_le_bytes());
        Some(())
    }
    fn function_name(&mut self, name: &str) {
        self.op(Op::FunctionName);
        let units: Vec<_> = name.encode_utf16().collect();
        self.body.string_fixups.push((self.body.code.len(), self.body.strings.len()));
        self.body.code.extend(0u32.to_le_bytes());
        self.body.code.extend((units.len() as u32).to_le_bytes());
        self.body.strings.push(units);
    }
    fn anonymous(expr: &Expression<'_>) -> bool {
        match expr {
            Expression::FunctionExpression(f) => f.id.is_none(),
            Expression::ArrowFunctionExpression(_) => true,
            Expression::ParenthesizedExpression(p) => Self::anonymous(&p.expression),
            _ => false,
        }
    }
    fn named_expr(&mut self, expr: &'a Expression<'a>, name: &str) -> Option<()> {
        self.expr(expr)?;
        if Self::anonymous(expr) { self.function_name(name); }
        Some(())
    }
    fn captured(&self, symbol: oxc_syntax::symbol::SymbolId) -> bool {
        self.field_captures.captured(symbol, self.scopes)
    }
    fn enter_lexicals(&mut self, declarations: impl IntoIterator<Item = &'a VariableDeclaration<'a>>, classes: impl IntoIterator<Item = &'a Class<'a>>) -> Option<bool> {
        let mut layout = LexicalLayout { bindings: Vec::new(), captured: false };
        for declaration in declarations {
            let flags = match declaration.kind { VariableDeclarationKind::Let => 2, VariableDeclarationKind::Const => 1, VariableDeclarationKind::Var => continue, _ => return self.unsupported("resource binding") };
            for declarator in &declaration.declarations {
                for id in pattern_names(&declarator.id) {
                    if id.name == "arguments" || id.name == "eval" { return self.unsupported("special lexical binding"); }
                    let symbol = id.symbol_id.get()?;
                    self.bindings.insert(symbol, 0);
                    let captured = self.captured(symbol);
                    layout.captured |= captured;
                    let key = self.name_index(id.name.as_str());
                    layout.bindings.push(LexicalBinding { key, flags, release: !captured });
                }
            }
        }
        for class in classes {
            let id = class.id.as_ref()?;
            let symbol = id.symbol_id.get()?;
            self.bindings.insert(symbol, 0);
            let captured = self.captured(symbol);
            layout.captured |= captured;
            let key = self.name_index(id.name.as_str());
            layout.bindings.push(LexicalBinding { key, flags: 2, release: !captured });
        }
        if layout.bindings.is_empty() { return Some(false); }
        let index = self.body.layouts.len();
        self.body.layouts.push(layout);
        self.environments.push(index);
        self.op(Op::EnterScope);
        self.body.layout_fixups.push((self.body.code.len(), index));
        self.body.code.extend(0u32.to_le_bytes());
        Some(true)
    }
    fn enter_block<I>(&mut self, statements: I) -> Option<bool>
    where I: IntoIterator<Item = &'a Statement<'a>>, I::IntoIter: Clone {
        let statements = statements.into_iter();
        self.enter_lexicals(statements.clone().filter_map(|statement| if let Statement::VariableDeclaration(v) = statement { Some(v.as_ref()) } else { None }),
            statements.filter_map(|statement| if let Statement::ClassDeclaration(c) = statement { Some(c.as_ref()) } else { None }))
    }
    fn leave_scopes(&mut self, count: usize) -> Option<()> {
        if count != 0 { self.op(Op::LeaveScope); self.word(count.try_into().ok()?); }
        Some(())
    }
    fn leave_block(&mut self, entered: bool) -> Option<()> {
        if entered { self.leave_scopes(1)?; self.environments.pop()?; }
        Some(())
    }
    fn variables(&mut self, v: &'a VariableDeclaration<'a>) -> Option<()> {
        if islands::variable_island(v) {
            if !islands::safe_variable(v) { return self.unsupported("native island context"); }
            return self.island(v.span.start);
        }
        if v.declarations.iter().any(|d| !matches!(d.id, BindingPattern::BindingIdentifier(_))) {
            if !pattern_island_safe(v) { return self.unsupported("pattern context"); }
            self.op(Op::Pattern);
            self.body.patterns.push((self.body.code.len(), *self.declaration_ordinals.get(&v.span.start)?));
            self.body.code.extend(0u32.to_le_bytes());
            return Some(());
        }
        for d in &v.declarations {
            let BindingPattern::BindingIdentifier(id) = &d.id else {
                return self.unsupported("destructuring");
            };
            if let Some(init) = &d.init {
                self.named_expr(init, id.name.as_str())?;
                if v.kind != VariableDeclarationKind::Var {
                    self.name(Op::InitLexical, id.name.as_str());
                    self.body.code.push(if v.kind == VariableDeclarationKind::Const { 1 } else { 2 });
                } else if self.body.own_scope {
                    self.name(Op::WriteVar, id.name.as_str());
                } else {
                    self.reg_op(Op::Store, *self.bindings.get(&id.symbol_id.get()?)?);
                }
            } else if v.kind != VariableDeclarationKind::Var {
                self.op(Op::Undefined);
                self.name(Op::InitLexical, id.name.as_str());
                self.body.code.push(if v.kind == VariableDeclarationKind::Const { 1 } else { 2 });
            }
        }
        Some(())
    }
    fn reference(
        &mut self,
        target: &'a SimpleAssignmentTarget<'a>,
        read: bool,
    ) -> Option<Reference<'a>> {
        Some(match target {
            SimpleAssignmentTarget::AssignmentTargetIdentifier(id) => {
                if let Some(register) = self.local(id) {
                    if self.body.own_scope {
                        let scope = self.temp()?;
                        self.name(Op::Resolve, id.name.as_str());
                        self.reg_op(Op::Store, scope);
                        Reference::Binding(id.name.as_str(), scope)
                    } else {
                        Reference::Local(register)
                    }
                } else {
                    let name = id.name.as_str();
                    if (name == "arguments" && !self.body.own_scope && !self.body.arrow)
                        || name == "eval"
                        || Some(name) == self.private_name
                    {
                        return self.unsupported("special binding");
                    }
                    let scope = self.temp()?;
                    self.name(Op::Resolve, name);
                    self.reg_op(Op::Store, scope);
                    Reference::Binding(name, scope)
                }
            }
            SimpleAssignmentTarget::StaticMemberExpression(m) if !m.optional => {
                let receiver = self.temp()?;
                self.expr(&m.object)?;
                self.reg_op(Op::Store, receiver);
                Reference::Named(m.property.name.as_str(), receiver)
            }
            SimpleAssignmentTarget::ComputedMemberExpression(m) if !m.optional => {
                let receiver = self.temp()?;
                let key = self.temp()?;
                self.expr(&m.object)?;
                self.reg_op(Op::Store, receiver);
                self.expr(&m.expression)?;
                if read {
                    self.reg_op(Op::ReferenceKey, receiver);
                }
                self.reg_op(Op::Store, key);
                Reference::Key(receiver, key)
            }
            _ => return self.unsupported("assignment target"),
        })
    }
    fn read_reference(&mut self, reference: &Reference<'a>) {
        match *reference {
            Reference::Local(register) => self.reg_op(Op::Load, register),
            Reference::Binding(name, scope) => {
                self.name(Op::ReadReference, name);
                self.word(scope);
            }
            Reference::Named(name, receiver) => {
                self.reg_op(Op::Load, receiver);
                self.name(Op::Get, name);
            }
            Reference::Key(receiver, key) => {
                self.reg_op(Op::Load, key);
                self.reg_op(Op::GetKey, receiver);
            }
        }
    }
    fn write_reference(&mut self, reference: &Reference<'a>) {
        match *reference {
            Reference::Local(register) => self.reg_op(Op::Store, register),
            Reference::Binding(name, scope) => {
                self.name(Op::Write, name);
                self.word(scope);
            }
            Reference::Named(name, receiver) => {
                self.name(Op::PutNamed, name);
                self.word(receiver);
            }
            Reference::Key(receiver, key) => {
                self.reg_op(Op::PutKey, receiver);
                self.word(key);
            }
        }
    }
    fn string(&mut self, units: Vec<u16>) {
        self.op(Op::String);
        self.body.string_fixups.push((self.body.code.len(), self.body.strings.len()));
        self.body.code.extend(0u32.to_le_bytes());
        self.body.code.extend((units.len() as u32).to_le_bytes());
        self.body.strings.push(units);
    }
    fn logical_jump(operator: &str) -> Op {
        match operator { "&&" => Op::JumpFalse, "||" => Op::JumpTrue, "??" => Op::JumpNotNullish, _ => unreachable!() }
    }
    fn chain(&mut self, chain: &'a ChainExpression<'a>, receiver: Option<u16>) -> Option<()> {
        if let Some(receiver) = receiver { self.op(Op::Undefined); self.reg_op(Op::Store, receiver); }
        let mut shorts = Vec::new();
        match &chain.expression {
            ChainElement::StaticMemberExpression(m) => self.static_member(m, receiver, &mut shorts)?,
            ChainElement::ComputedMemberExpression(m) => self.computed_member(m, receiver, &mut shorts)?,
            ChainElement::CallExpression(c) => self.call(c, &mut shorts)?,
            _ => return self.unsupported("optional chain context"),
        }
        if !shorts.is_empty() {
            let done = self.jump(Op::Jump);
            for at in shorts { self.patch(at, self.body.code.len()); }
            self.op(Op::Undefined);
            self.patch(done, self.body.code.len());
        }
        Some(())
    }
    // Raw member/call nodes belong to the current chain. A parenthesized
    // expression or nested ChainExpression ends its short-circuit region.
    fn chain_value(&mut self, expression: &'a Expression<'a>, receiver: Option<u16>, shorts: &mut Vec<usize>) -> Option<()> {
        let mark = self.next;
        match expression {
            Expression::StaticMemberExpression(m) => self.static_member(m, receiver, shorts)?,
            Expression::ComputedMemberExpression(m) => self.computed_member(m, receiver, shorts)?,
            Expression::CallExpression(c) => {
                if let Some(receiver) = receiver { self.op(Op::Undefined); self.reg_op(Op::Store, receiver); }
                self.call(c, shorts)?;
            }
            Expression::ChainExpression(c) => self.chain(c, receiver)?,
            Expression::ParenthesizedExpression(p) => {
                // Parentheses end the chain but preserve a member Reference.
                self.chain_value(&p.expression, receiver, &mut Vec::new())?;
            }
            _ => {
                if let Some(receiver) = receiver { self.op(Op::Undefined); self.reg_op(Op::Store, receiver); }
                self.expr(expression)?;
            }
        }
        self.next = mark;
        Some(())
    }
    fn static_member(&mut self, m: &'a StaticMemberExpression<'a>, receiver: Option<u16>, shorts: &mut Vec<usize>) -> Option<()> {
        self.chain_value(&m.object, None, shorts)?;
        if m.optional { shorts.push(self.jump(Op::JumpNullish)); }
        if let Some(receiver) = receiver { self.reg_op(Op::Store, receiver); }
        self.name(Op::Get, m.property.name.as_str());
        Some(())
    }
    fn computed_member(&mut self, m: &'a ComputedMemberExpression<'a>, receiver: Option<u16>, shorts: &mut Vec<usize>) -> Option<()> {
        let receiver = receiver.or_else(|| self.temp())?;
        self.chain_value(&m.object, None, shorts)?;
        if m.optional { shorts.push(self.jump(Op::JumpNullish)); }
        self.reg_op(Op::Store, receiver);
        self.expr(&m.expression)?;
        self.reg_op(Op::GetKey, receiver);
        Some(())
    }
    fn call(&mut self, c: &'a CallExpression<'a>, shorts: &mut Vec<usize>) -> Option<()> {
        if c.arguments.len() > 255 { return self.unsupported("call arity"); }
        let callee = self.temp()?;
        let receiver = self.temp()?;
        self.chain_value(&c.callee, Some(receiver), shorts)?;
        if c.optional { shorts.push(self.jump(Op::JumpNullish)); }
        self.reg_op(Op::Store, callee);
        let first = self.next;
        for _ in 0..c.arguments.len().max(4) { self.temp()?; }
        for (index, argument) in c.arguments.iter().enumerate() {
            self.expr(argument.as_expression()?)?;
            self.reg_op(Op::Store, first + index as u16);
        }
        self.op(Op::Call);
        self.word(callee);
        self.word(receiver);
        self.word(first);
        self.body.code.push(c.arguments.len() as u8);
        Some(())
    }
    fn expr(&mut self, expr: &'a Expression<'a>) -> Option<()> {
        let mark = self.next;
        if islands::expression_kind(expr).is_some() {
            if !islands::safe(expr) { return self.unsupported("native island context"); }
            return self.island(oxc_span::GetSpan::span(expr).start);
        }
        match expr {
            Expression::StringLiteral(literal) => {
                self.string(literal.value.encode_utf16().collect());
            }
            Expression::TemplateLiteral(t) => {
                self.string(t.quasis.first()?.value.cooked?.encode_utf16().collect());
                if !t.expressions.is_empty() {
                    let text = self.temp()?;
                    for (expression, quasi) in t.expressions.iter().zip(t.quasis.iter().skip(1)) {
                        self.reg_op(Op::Store, text);
                        self.expr(expression)?;
                        // Template substitutions use the string hint and reject
                        // symbols before evaluating the next substitution.
                        self.op(Op::ToString);
                        self.reg_op(Op::Add, text);
                        let units: Vec<_> = quasi.value.cooked?.encode_utf16().collect();
                        if !units.is_empty() {
                            self.reg_op(Op::Store, text);
                            self.string(units);
                            self.reg_op(Op::Add, text);
                        }
                    }
                }
            }
            Expression::NumericLiteral(n) => {
                self.op(Op::Number);
                self.body.code.extend(n.value.to_le_bytes());
            }
            Expression::BooleanLiteral(b) => self.op(if b.value { Op::True } else { Op::False }),
            Expression::NullLiteral(_) => self.op(Op::Null),
            Expression::ThisExpression(_) => self.op(Op::This),
            Expression::FunctionExpression(f) if !f.generator && !f.r#async => self.closure(f.span),
            Expression::ArrowFunctionExpression(f) if !f.r#async => self.closure(f.span),
            Expression::Identifier(id) => {
                let name = id.name.as_str();
                if let Some(register) = self.local(id) {
                    if self.body.own_scope {
                        self.name(Op::Read, name);
                    } else {
                        self.reg_op(Op::Load, register);
                    }
                } else {
                    if (name == "arguments" && !self.body.own_scope && !self.body.arrow)
                        || name == "eval"
                        || Some(name) == self.private_name
                    {
                        return self.unsupported(if name == "arguments" {
                            "arguments binding"
                        } else {
                            "special binding"
                        });
                    }
                    self.name(Op::Read, name);
                }
            }
            Expression::ParenthesizedExpression(p) => self.expr(&p.expression)?,
            Expression::BinaryExpression(b) => {
                let Some(op) = binary_op(b.operator.as_str()) else {
                    return self.unsupported("binary operator");
                };
                self.expr(&b.left)?;
                let left = self.temp()?;
                self.reg_op(Op::Store, left);
                self.expr(&b.right)?;
                self.reg_op(op, left);
            }
            Expression::SequenceExpression(s) => {
                for e in &s.expressions {
                    self.expr(e)?;
                }
            }
            Expression::ConditionalExpression(c) => {
                self.expr(&c.test)?;
                let no = self.jump(Op::JumpFalse);
                self.expr(&c.consequent)?;
                let done = self.jump(Op::Jump);
                self.patch(no, self.body.code.len());
                self.expr(&c.alternate)?;
                self.patch(done, self.body.code.len());
            }
            Expression::LogicalExpression(l) => {
                self.expr(&l.left)?;
                let done = self.jump(Self::logical_jump(l.operator.as_str()));
                self.expr(&l.right)?;
                self.patch(done, self.body.code.len());
            }
            Expression::UnaryExpression(u) if u.operator.as_str() != "delete" => {
                if u.operator.as_str() == "typeof" {
                    if let Expression::Identifier(id) = &u.argument {
                        if self.local(id).is_none() {
                            if id.name == "eval"
                                || (id.name == "arguments" && !self.body.own_scope && !self.body.arrow)
                                || Some(id.name.as_str()) == self.private_name
                            {
                                return self.unsupported("special binding");
                            }
                            self.name(Op::TypeofName, id.name.as_str());
                        } else {
                            self.expr(&u.argument)?;
                        }
                    } else {
                        self.expr(&u.argument)?;
                    }
                } else {
                    self.expr(&u.argument)?;
                }
                self.op(match u.operator.as_str() {
                    "-" => Op::Neg,
                    "+" => Op::Plus,
                    "!" => Op::Not,
                    "~" => Op::BitNot,
                    "typeof" => Op::Typeof,
                    "void" => Op::Undefined,
                    _ => return self.unsupported("unary operator"),
                });
            }
            Expression::UpdateExpression(u) => {
                let reference = self.reference(&u.argument, true)?;
                self.read_reference(&reference);
                self.op(Op::Numeric);
                let old = self.temp()?;
                if !u.prefix {
                    self.reg_op(Op::Store, old);
                }
                self.op(if u.operator.as_str() == "++" {
                    Op::Increment
                } else {
                    Op::Decrement
                });
                self.write_reference(&reference);
                if !u.prefix {
                    self.reg_op(Op::Load, old);
                }
            }
            Expression::AssignmentExpression(a) => {
                if a.operator.as_str() == "??=" {
                    let reference = self.reference(a.left.as_simple_assignment_target()?, true)?;
                    self.read_reference(&reference);
                    let done = self.jump(Op::JumpNotNullish);
                    self.expr(&a.right)?;
                    if Self::anonymous(&a.right) {
                        if let SimpleAssignmentTarget::AssignmentTargetIdentifier(id) = a.left.as_simple_assignment_target()? { self.function_name(id.name.as_str()); }
                    }
                    self.write_reference(&reference);
                    self.patch(done, self.body.code.len());
                    self.next = mark;
                    return Some(());
                }
                let compound = a.operator.as_str() != "=";
                let op = if compound {
                    let Some(op) = a.operator.as_str().strip_suffix('=').and_then(binary_op) else {
                        return self.unsupported("assignment operator");
                    };
                    Some(op)
                } else {
                    None
                };
                let reference = self.reference(a.left.as_simple_assignment_target()?, compound)?;
                if let Some(op) = op {
                    self.read_reference(&reference);
                    let left = self.temp()?;
                    self.reg_op(Op::Store, left);
                    self.expr(&a.right)?;
                    self.reg_op(op, left);
                } else {
                    self.expr(&a.right)?;
                    if Self::anonymous(&a.right) {
                        if let SimpleAssignmentTarget::AssignmentTargetIdentifier(id) = a.left.as_simple_assignment_target()? { self.function_name(id.name.as_str()); }
                    }
                }
                self.write_reference(&reference);
            }
            Expression::ObjectExpression(o) => {
                self.op(Op::Object);
                self.body
                    .code
                    .extend((o.properties.len() as u32).to_le_bytes());
                let object = self.temp()?;
                self.reg_op(Op::Store, object);
                for property in &o.properties {
                    let ObjectPropertyKind::ObjectProperty(property) = property else {
                        return self.unsupported("object spread");
                    };
                    if property.method || property.kind != PropertyKind::Init {
                        return self.unsupported("object method/accessor");
                    }
                    if !property.computed {
                        if let PropertyKey::StaticIdentifier(key) = &property.key {
                            if key.name == "__proto__" && !property.shorthand {
                                self.expr(&property.value)?;
                                self.reg_op(Op::Prototype, object);
                            } else {
                                self.named_expr(&property.value, key.name.as_str())?;
                                self.name(Op::DefineNamed, key.name.as_str());
                                self.word(object);
                            }
                            continue;
                        }
                    }
                    // String/numeric literal keys also use ToPropertyKey, preserving
                    // UTF-16 surrogate keys and the runtime's canonical key interner.
                    self.expr(property.key.as_expression()?)?;
                    self.op(Op::PropertyKey);
                    let key = self.temp()?;
                    self.reg_op(Op::Store, key);
                    self.expr(&property.value)?;
                    if Self::anonymous(&property.value) && (property.computed || !matches!(&property.key, PropertyKey::StringLiteral(k) if k.value == "__proto__")) { self.reg_op(Op::FunctionKey, key); }
                    if !property.computed
                        && matches!(&property.key, PropertyKey::StringLiteral(k) if k.value == "__proto__")
                    {
                        self.reg_op(Op::Prototype, object);
                    } else {
                        self.reg_op(Op::DefineKey, object);
                        self.word(key);
                    }
                    // The key is no longer live; avoid one extra root per property.
                    self.next = key;
                }
                self.reg_op(Op::Load, object);
            }
            Expression::ArrayExpression(a) => {
                self.op(Op::Array);
                self.body
                    .code
                    .extend((a.elements.len() as u32).to_le_bytes());
                let array = self.temp()?;
                self.reg_op(Op::Store, array);
                for (index, element) in a.elements.iter().enumerate() {
                    if matches!(element, ArrayExpressionElement::Elision(_)) {
                        continue;
                    }
                    let Some(element) = element.as_expression() else {
                        return self.unsupported("array spread");
                    };
                    self.expr(element)?;
                    self.reg_op(Op::Element, array);
                    self.body.code.extend((index as u32).to_le_bytes());
                }
                self.reg_op(Op::Load, array);
            }
            Expression::ChainExpression(c) => self.chain(c, None)?,
            Expression::ComputedMemberExpression(_) | Expression::StaticMemberExpression(_)
            | Expression::CallExpression(_) => self.chain_value(expr, None, &mut Vec::new())?,
            Expression::NewExpression(c) if c.arguments.len() <= 255 => {
                let callee = self.temp()?;
                self.expr(&c.callee)?;
                self.reg_op(Op::Store, callee);
                let first = self.next;
                for _ in &c.arguments { self.temp()?; }
                for (index, argument) in c.arguments.iter().enumerate() {
                    let Some(argument) = argument.as_expression() else {
                        return self.unsupported("argument spread");
                    };
                    self.expr(argument)?;
                    self.reg_op(Op::Store, first + index as u16);
                }
                // Same compact argument-vector operands as Call; no receiver
                // is read. The runtime validates the constructor after args.
                self.op(Op::Construct);
                self.word(callee);
                self.word(0);
                self.word(first);
                self.body.code.push(c.arguments.len() as u8);
            }
            _ => return self.unsupported(expression_reason(expr)),
        }
        self.next = mark;
        Some(())
    }
    fn tail_return(&mut self) -> Option<()> {
        let call = self.body.code.len().checked_sub(8)?;
        debug_assert_eq!(self.body.code[call], Op::Call as u8);
        self.body.code[call] = Op::TailCall as u8;
        self.op(Op::Return);
        Some(())
    }
    fn returned(&mut self, expression: &'a Expression<'a>) -> Option<()> {
        match expression {
            Expression::ParenthesizedExpression(p) => self.returned(&p.expression)?,
            Expression::ConditionalExpression(c) => {
                self.expr(&c.test)?;
                let no = self.jump(Op::JumpFalse);
                self.returned(&c.consequent)?;
                self.patch(no, self.body.code.len());
                self.returned(&c.alternate)?;
            }
            Expression::SequenceExpression(s) => {
                let (last, before) = s.expressions.split_last()?;
                for expression in before {
                    self.expr(expression)?;
                }
                self.returned(last)?;
            }
            Expression::LogicalExpression(l) => {
                self.expr(&l.left)?;
                let short = self.jump(Self::logical_jump(l.operator.as_str()));
                self.returned(&l.right)?;
                self.patch(short, self.body.code.len());
                self.op(Op::Return);
            }
            Expression::CallExpression(_) if islands::expression_kind(expression).is_some() => {
                // A native expression helper cannot tail-transfer its caller.
                // Strict proper tail calls keep the complete native function.
                if self.strict { return self.unsupported("native island tail call"); }
                self.expr(expression)?;
                self.op(Op::Return);
            }
            Expression::ChainExpression(chain) if matches!(chain.expression, ChainElement::CallExpression(_)) => {
                let ChainElement::CallExpression(call) = &chain.expression else { unreachable!() };
                let mark = self.next;
                let mut shorts = Vec::new();
                self.call(call, &mut shorts)?;
                self.tail_return()?;
                for at in shorts { self.patch(at, self.body.code.len()); }
                self.op(Op::Undefined);
                self.op(Op::Return);
                self.next = mark;
            }
            Expression::CallExpression(_) => {
                self.expr(expression)?;
                self.tail_return()?;
            }
            _ => {
                self.expr(expression)?;
                self.op(Op::Return);
            }
        }
        Some(())
    }
    fn statement(&mut self, statement: &'a Statement<'a>) -> Option<()> {
        self.statement_with_labels(statement, &[])
    }
    fn statement_with_labels(&mut self, statement: &'a Statement<'a>, labels: &[&'a str]) -> Option<()> {
        if islands::statement_kind(statement).is_some() {
            if !islands::safe_statement(statement) { return self.unsupported("native island completion/context"); }
            return self.island(oxc_span::GetSpan::span(statement).start);
        }
        match statement {
            Statement::LabeledStatement(s) => {
                let mut labels = vec![s.label.name.as_str()];
                let mut body = &s.body;
                while let Statement::LabeledStatement(s) = body {
                    labels.push(s.label.name.as_str());
                    body = &s.body;
                }
                if matches!(body, Statement::WhileStatement(_) | Statement::DoWhileStatement(_) | Statement::ForStatement(_)) {
                    self.statement_with_labels(body, &labels)?;
                } else {
                    self.branches.push(Branch { breaks: vec![], continues: vec![], loop_: false, unlabelled: false, labels, depth: self.environments.len() });
                    self.statement(body)?;
                    self.end_branch(0);
                }
            }
            Statement::EmptyStatement(_) => {}
            Statement::ExpressionStatement(s) => self.expr(&s.expression)?,
            Statement::ReturnStatement(s) => {
                if let Some(expr) = &s.argument {
                    self.returned(expr)?;
                } else {
                    self.op(Op::Undefined);
                    self.op(Op::Return);
                }
            }
            Statement::ThrowStatement(s) => {
                self.expr(&s.argument)?;
                self.op(Op::Throw);
            }
            Statement::VariableDeclaration(v) => self.variables(v)?,
            Statement::BlockStatement(b) => {
                let entered = self.enter_block(b.body.iter())?;
                for s in &b.body { self.statement(s)?; }
                self.leave_block(entered)?;
            }
            Statement::IfStatement(s) => {
                self.expr(&s.test)?;
                let no = self.jump(Op::JumpFalse);
                self.statement(&s.consequent)?;
                let done = self.jump(Op::Jump);
                self.patch(no, self.body.code.len());
                if let Some(alternate) = &s.alternate {
                    self.statement(alternate)?;
                }
                self.patch(done, self.body.code.len());
            }
            Statement::WhileStatement(s) => {
                let start = self.body.code.len();
                self.expr(&s.test)?;
                let done = self.jump(Op::JumpFalse);
                self.branches.push(Branch {
                    breaks: vec![done],
                    continues: vec![],
                    loop_: true,
                    unlabelled: true,
                    labels: labels.to_vec(),
                    depth: self.environments.len(),
                });
                self.statement(&s.body)?;
                self.jump_to(start);
                self.end_branch(start);
            }
            Statement::DoWhileStatement(s) => {
                let start = self.body.code.len();
                self.branches.push(Branch {
                    breaks: vec![],
                    continues: vec![],
                    loop_: true,
                    unlabelled: true,
                    labels: labels.to_vec(),
                    depth: self.environments.len(),
                });
                self.statement(&s.body)?;
                let test = self.body.code.len();
                self.expr(&s.test)?;
                let branch = self.jump(Op::JumpTrue);
                self.patch(branch, start);
                self.end_branch(test);
            }
            Statement::ForStatement(s) => {
                let declaration = s.init.as_ref().and_then(|init| if let ForStatementInit::VariableDeclaration(v) = init { Some(v.as_ref()) } else { None });
                let entered = self.enter_lexicals(declaration, std::iter::empty())?;
                let clone = entered && declaration.is_some_and(|v| v.kind == VariableDeclarationKind::Let) && self.body.layouts[*self.environments.last()?].captured;
                if let Some(init) = &s.init {
                    if let ForStatementInit::VariableDeclaration(v) = init {
                        self.variables(v)?;
                    } else {
                        self.expr(init.as_expression()?)?;
                    }
                }
                if clone { self.op(Op::CloneScope); }
                let start = self.body.code.len();
                let mut breaks = vec![];
                if let Some(test) = &s.test {
                    self.expr(test)?;
                    breaks.push(self.jump(Op::JumpFalse));
                }
                self.branches.push(Branch {
                    breaks,
                    continues: vec![],
                    loop_: true,
                    unlabelled: true,
                    labels: labels.to_vec(),
                    depth: self.environments.len(),
                });
                self.statement(&s.body)?;
                let update = self.body.code.len();
                if clone { self.op(Op::CloneScope); }
                if let Some(update) = &s.update {
                    self.expr(update)?;
                }
                self.jump_to(start);
                self.end_branch(update);
                self.leave_block(entered)?;
            }
            Statement::BreakStatement(s) => {
                let target = self.branches.iter().rposition(|b| s.label.as_ref().map_or(b.unlabelled, |label| b.labels.contains(&label.name.as_str())))?;
                self.leave_scopes(self.environments.len() - self.branches[target].depth)?;
                let at = self.jump(Op::Jump);
                self.branches[target].breaks.push(at);
            }
            Statement::ContinueStatement(s) => {
                let target = self.branches.iter().rposition(|b| b.loop_ && s.label.as_ref().is_none_or(|label| b.labels.contains(&label.name.as_str())))?;
                self.leave_scopes(self.environments.len() - self.branches[target].depth)?;
                let at = self.jump(Op::Jump);
                self.branches[target].continues.push(at);
            }
            Statement::SwitchStatement(s) => {
                let mark = self.next;
                self.expr(&s.discriminant)?;
                let value = self.temp()?;
                self.reg_op(Op::Store, value);
                let entered = self.enter_block(s.cases.iter().flat_map(|case| case.consequent.iter()))?;
                let mut jumps = Vec::new();
                for (index, case) in s.cases.iter().enumerate() {
                    if let Some(test) = &case.test {
                        self.expr(test)?;
                        self.reg_op(Op::Equal, value);
                        jumps.push((index, self.jump(Op::JumpTrue)));
                    }
                }
                let no_match = self.jump(Op::Jump);
                let default = s.cases.iter().position(|c| c.test.is_none());
                self.branches.push(Branch {
                    breaks: vec![],
                    continues: vec![],
                    loop_: false,
                    unlabelled: true,
                    labels: vec![],
                    depth: self.environments.len(),
                });
                for (index, case) in s.cases.iter().enumerate() {
                    let here = self.body.code.len();
                    for &(_, at) in jumps.iter().filter(|(i, _)| *i == index) {
                        self.patch(at, here);
                    }
                    if default == Some(index) {
                        self.patch(no_match, here);
                    }
                    for statement in &case.consequent {
                        self.statement(statement)?;
                    }
                }
                if default.is_none() {
                    self.patch(no_match, self.body.code.len());
                }
                self.end_branch(0);
                self.leave_block(entered)?;
                self.next = mark;
            }
            Statement::ClassDeclaration(c) => {
                if !islands::safe_class(c) { return self.unsupported("native island context"); }
                self.island(c.span.start)?;
            }
            Statement::FunctionDeclaration(f) if self.declarations.contains(&f.span.end) => {},
            _ => return self.unsupported(statement_reason(statement)),
        }
        Some(())
    }
}

fn expression_reason(expr: &Expression<'_>) -> &'static str {
    match expr {
        Expression::StringLiteral(_) => "string literal",
        Expression::ObjectExpression(_) => "object literal",
        Expression::ArrayExpression(_) => "array literal",
        Expression::FunctionExpression(_) | Expression::ArrowFunctionExpression(_) => {
            "closure creation"
        }
        Expression::AssignmentExpression(_) => "assignment target/operator",
        Expression::UnaryExpression(_) => "unary operator",
        Expression::UpdateExpression(_) => "update operator",
        Expression::LogicalExpression(_) | Expression::ConditionalExpression(_) => {
            "expression control flow"
        }
        Expression::NewExpression(_) => "construction",
        Expression::ComputedMemberExpression(_) => "computed property",
        Expression::ClassExpression(_) => "class",
        Expression::RegExpLiteral(_) => "regexp",
        Expression::TemplateLiteral(_) | Expression::TaggedTemplateExpression(_) => "template",
        Expression::AwaitExpression(_) | Expression::YieldExpression(_) => "suspension",
        Expression::SequenceExpression(_) => "sequence",
        Expression::CallExpression(_) => "call arity/optional",
        Expression::ChainExpression(_) => "optional chain",
        Expression::PrivateFieldExpression(_) => "private property",
        Expression::NewTarget(_) | Expression::ImportMeta(_) => "meta property",
        Expression::Super(_) => "super",
        Expression::BigIntLiteral(_) => "bigint",
        _ => "other expression",
    }
}
fn statement_reason(statement: &Statement<'_>) -> &'static str {
    match statement {
        Statement::IfStatement(_) => "if",
        Statement::WhileStatement(_)
        | Statement::ForStatement(_)
        | Statement::DoWhileStatement(_) => "loop",
        Statement::ForInStatement(_) | Statement::ForOfStatement(_) => "iteration",
        Statement::BlockStatement(_) => "block",
        Statement::TryStatement(_) => "try/catch/finally",
        Statement::SwitchStatement(_) => "switch",
        Statement::LabeledStatement(_)
        | Statement::BreakStatement(_)
        | Statement::ContinueStatement(_) => "abrupt branch",
        Statement::FunctionDeclaration(_) => "function declaration",
        Statement::ClassDeclaration(_) => "class",
        Statement::VariableDeclaration(_) => "lexical/destructured binding",
        Statement::WithStatement(_) => "with",
        _ => "other statement",
    }
}

// A declaration island borrows lexical state; it cannot introduce a child
// with its own context or observe constructor/suspension metadata.
fn pattern_island_safe(v: &VariableDeclaration<'_>) -> bool {
    use oxc_ast_visit::Visit;
    struct Safe(bool);
    impl<'a> Visit<'a> for Safe {
        fn visit_function(&mut self, _: &Function<'a>, _: oxc_syntax::scope::ScopeFlags) { self.0 = false; }
        fn visit_arrow_function_expression(&mut self, _: &ArrowFunctionExpression<'a>) { self.0 = false; }
        fn visit_class(&mut self, _: &Class<'a>) { self.0 = false; }
        fn visit_expression(&mut self, e: &Expression<'a>) {
            if matches!(e, Expression::NewTarget(_) | Expression::ImportMeta(_) | Expression::Super(_) | Expression::AwaitExpression(_) | Expression::YieldExpression(_)) { self.0 = false; }
            oxc_ast_visit::walk::walk_expression(self, e);
        }
    }
    let mut safe = Safe(true); safe.visit_variable_declaration(v); safe.0
}

fn pattern_names<'a, 'p>(pattern: &'p BindingPattern<'a>) -> Vec<&'p BindingIdentifier<'a>> {
    fn collect<'a, 'p>(pattern: &'p BindingPattern<'a>, names: &mut Vec<&'p BindingIdentifier<'a>>) {
        match pattern {
            BindingPattern::BindingIdentifier(id) => names.push(id),
            BindingPattern::AssignmentPattern(p) => collect(&p.left, names),
            BindingPattern::ObjectPattern(p) => {
                for property in &p.properties { collect(&property.value, names); }
                if let Some(rest) = &p.rest { collect(&rest.argument, names); }
            }
            BindingPattern::ArrayPattern(p) => {
                for element in p.elements.iter().flatten() { collect(element, names); }
                if let Some(rest) = &p.rest { collect(&rest.argument, names); }
            }
        }
    }
    let mut names = Vec::new(); collect(pattern, &mut names); names
}

/// oxc owns the complete AST and scope pass; emitted bytecode owns no AST data.
struct FunctionInput<'a> {
    params: &'a FormalParameters<'a>,
    body: Option<&'a FunctionBody<'a>>,
    expression: Option<&'a Expression<'a>>,
    span: oxc_span::Span,
    scope_id: Option<oxc_syntax::scope::ScopeId>,
    private_name: Option<&'a str>,
    arrow: bool,
    suspends: bool,
}
fn emit_function<'a>(f: &'a Function<'a>, expression: bool, scopes: &oxc_semantic::Scoping, fields: &islands::Captures) -> std::result::Result<Body, &'static str> {
    let mut reason = "parameters/binding";
    emit_body(FunctionInput {
        params: &f.params, body: f.body.as_deref(), expression: None,
        span: f.span, scope_id: f.scope_id.get(),
        private_name: if expression { f.id.as_ref().map(|id| id.name.as_str()) } else { None },
        arrow: false, suspends: f.generator || f.r#async,
    }, scopes, fields, &mut reason).ok_or(reason)
}
fn emit_arrow<'a>(f: &'a ArrowFunctionExpression<'a>, scopes: &oxc_semantic::Scoping, fields: &islands::Captures) -> std::result::Result<Body, &'static str> {
    let mut reason = "parameters/binding";
    let (body, expression) = match &f.body {
        ArrowFunctionBody::FunctionBody(body) => (Some(body.as_ref()), None),
        body => (None, body.as_expression()),
    };
    emit_body(FunctionInput {
        params: &f.params, body, expression, span: f.span, scope_id: f.scope_id.get(),
        private_name: None, arrow: true, suspends: f.r#async,
    }, scopes, fields, &mut reason).ok_or(reason)
}
fn emit_body<'a>(input: FunctionInput<'a>, scopes: &oxc_semantic::Scoping, fields: &islands::Captures, reason: &mut &'static str) -> Option<Body> {
    let FunctionInput { params, body, expression, span, scope_id, private_name, arrow, suspends } = input;
    if suspends {
        *reason = "suspension";
        return None;
    }
    if params.rest.is_some() {
        *reason = "rest parameter";
        return None;
    }

    // Closures and observed arguments need shared Scope storage. Leaf
    // functions retain registers unless their binding count exceeds 512.
    use oxc_ast_visit::Visit;
    struct Arguments<'s> {
        scopes: &'s oxc_semantic::Scoping,
        root: Option<oxc_syntax::scope::ScopeId>,
        arrows: usize,
        observed: bool,
        captured: bool,
    }
    impl<'a> Visit<'a> for Arguments<'_> {
        fn visit_function(&mut self, _: &Function<'a>, _: oxc_syntax::scope::ScopeFlags) {}
        fn visit_arrow_function_expression(&mut self, f: &ArrowFunctionExpression<'a>) {
            self.arrows += 1;
            oxc_ast_visit::walk::walk_arrow_function_expression(self, f);
            self.arrows -= 1;
        }
        fn visit_identifier_reference(&mut self, id: &IdentifierReference<'a>) {
            if id.name != "arguments" { return; }
            // An arrow's explicit arguments parameter/local shadows the
            // enclosing implicit arguments binding, without capturing it.
            if let (Some(root), Some(reference)) = (self.root, id.reference_id.get()) {
                if let Some(symbol) = self.scopes.get_reference(reference).symbol_id() {
                    let scope = self.scopes.symbol_scope_id(symbol);
                    if scope != root && self.scopes.scope_ancestors(scope).any(|id| id == root) { return; }
                }
            }
            self.observed = true;
            self.captured |= self.arrows != 0;
        }
    }
    let mut arguments = Arguments { scopes, root: scope_id, arrows: 0, observed: false, captured: false };
    if let Some(body) = body { arguments.visit_function_body(body); }
    if let Some(expression) = expression { arguments.visit_expression(expression); }
    struct Creations { closures: bool, lexical: bool, patterns: bool, declarations: HashMap<u32, u32> }
    impl<'a> Visit<'a> for Creations {
        fn visit_statement(&mut self, s: &Statement<'a>) {
            if islands::statement_kind(s).is_some() { self.closures = true; }
            else { oxc_ast_visit::walk::walk_statement(self, s); }
        }
        fn visit_expression(&mut self, e: &Expression<'a>) {
            if let Some(kind) = islands::expression_kind(e) { self.closures |= kind != 0; }
            else { oxc_ast_visit::walk::walk_expression(self, e); }
        }
        fn visit_class(&mut self, _: &Class<'a>) { self.closures = true; }
        fn visit_function(&mut self, _: &Function<'a>, _: oxc_syntax::scope::ScopeFlags) { self.closures = true; }
        fn visit_arrow_function_expression(&mut self, _: &ArrowFunctionExpression<'a>) { self.closures = true; }
        fn visit_variable_declaration(&mut self, v: &VariableDeclaration<'a>) {
            let ordinal = self.declarations.len() as u32;
            self.declarations.insert(v.span.start, ordinal);
            if islands::variable_island(v) { self.closures = true; return; }
            self.patterns |= v.declarations.iter().any(|d| !matches!(d.id, BindingPattern::BindingIdentifier(_)));
            self.lexical |= v.kind != VariableDeclarationKind::Var;
            oxc_ast_visit::walk::walk_variable_declaration(self, v);
        }
    }
    let mut creations = Creations { closures: false, lexical: false, patterns: false, declarations: HashMap::new() };
    if let Some(body) = body { creations.visit_function_body(body); }
    if let Some(expression) = expression { creations.visit_expression(expression); }
    let mut island_plan = islands::Plan::new();
    if let Some(body) = body { island_plan.visit_function_body(body); }
    if let Some(expression) = expression { island_plan.visit_expression(expression); }
    // Regexp creation reads no borrowed bindings. Keep a leaf's register
    // locals and avoid allocating a Scope just to create the literal.
    let has_islands = island_plan.sites.values().any(|&(kind, _)| kind != 0);
    let mut emitter = Emitter {
        body: Body {
            code: {
                let mut code = Vec::with_capacity(32 + (span.size() as usize).min(4096));
                code.resize(32, 0);
                code
            },
            creations: Vec::new(),
            layouts: Vec::new(),
            layout_fixups: Vec::new(),
            patterns: Vec::new(),
            islands: Vec::new(),
            names: Vec::new(),
            fixups: Vec::new(),
            scope_keys: Vec::new(),
            binding_flags: Vec::new(),
            release: Vec::new(),
            release_arguments: !arrow && arguments.observed && !arguments.captured,
            own_scope: has_islands || creations.closures || creations.lexical || creations.patterns || (!arrow && arguments.observed) || scope_id.is_some_and(|id| scopes.get_bindings(id).len() > 512),
            arguments: !arrow && arguments.observed,
            arrow,
            strings: Vec::new(),
            string_fixups: Vec::new(),
            jumps: Vec::new(),
            registers: 0,
            parameters: 0,
        },
        bindings: HashMap::new(),
        scope_bindings: Vec::new(),
        scopes,
        field_captures: fields,
        branches: Vec::new(),
        declarations: std::collections::HashSet::new(),
        environments: Vec::new(),
        declaration_ordinals: std::mem::take(&mut creations.declarations),
        island_sites: island_plan.sites,
        name_indices: HashMap::new(),
        next: 0,
        strict: scope_id.is_some_and(|id| scopes.scope_flags(id).is_strict_mode()),
        failure: None,
        private_name,
    };
    for param in &params.items {
        if param.initializer.is_some() {
            *reason = "parameter initializer";
            return None;
        }
        let BindingPattern::BindingIdentifier(id) = &param.pattern else {
            *reason = "destructured parameter";
            return None;
        };
        if emitter.bindings.contains_key(&id.symbol_id.get()?) {
            *reason = "duplicate parameter";
            return None;
        }
        if emitter.binding(id).is_none() {
            *reason = "special parameter binding";
            return None;
        }
        emitter.body.parameters += 1;
    }
    if let Some(body) = body {
        for statement in &body.statements {
            if let Statement::FunctionDeclaration(f) = statement {
                emitter.binding(f.id.as_ref()?)?;
                emitter.declarations.insert(f.span.end);
            }
        }
    }
    // Hoist all vars before resolving any identifier, including reads before
    // initialization. No scope/layout conversion is done through Boa's AST.
    struct Hoist<'e, 'a, 's> {
        emitter: &'e mut Emitter<'a, 's>,
        failed: bool,
    }
    impl<'a> Visit<'a> for Hoist<'_, 'a, '_> {
        fn visit_class(&mut self, _: &Class<'a>) {}
        fn visit_function(&mut self, _: &Function<'a>, _: oxc_syntax::scope::ScopeFlags) {}
        fn visit_arrow_function_expression(&mut self, _: &ArrowFunctionExpression<'a>) {}
        fn visit_variable_declaration(&mut self, v: &VariableDeclaration<'a>) {
            if v.kind != VariableDeclarationKind::Var { return; }
            for d in &v.declarations {
                if let BindingPattern::BindingIdentifier(id) = &d.id { self.failed |= self.emitter.binding(id).is_none(); }
                else { for id in pattern_names(&d.id) { self.failed |= self.emitter.binding(id).is_none(); } }
            }
        }
    }
    let mut hoist = Hoist {
        emitter: &mut emitter,
        failed: false,
    };
    if let Some(body) = body { hoist.visit_function_body(body); }
    if hoist.failed {
        *reason = emitter.failure.unwrap_or("lexical/destructured binding");
        return None;
    }
    if let Some(body) = body {
        // Function-body lexicals can share the function environment: simple
        // parameters cannot redeclare them, and eval/with remain native.
        for statement in &body.statements {
            if let Statement::ClassDeclaration(c) = statement {
                emitter.binding(c.id.as_ref()?)?;
                *emitter.body.binding_flags.last_mut()? = 2;
            }
            if let Statement::VariableDeclaration(v) = statement {
                let flags = match v.kind { VariableDeclarationKind::Let => 2, VariableDeclarationKind::Const => 1, VariableDeclarationKind::Var => continue, _ => return None };
                for d in &v.declarations {
                    for id in pattern_names(&d.id) {
                        let previous = emitter.body.scope_keys.len();
                        emitter.binding(id)?;
                        if emitter.body.scope_keys.len() == previous { return None; }
                        *emitter.body.binding_flags.last_mut()? = flags;
                    }
                }
            }
        }
        for statement in &body.statements {
            if let Statement::FunctionDeclaration(f) = statement {
                let name = f.id.as_ref()?.name.as_str();
                if f.generator || f.r#async { emitter.island(f.span.start)?; }
                else {
                    emitter.closure(f.span);
                    emitter.function_name(name);
                    emitter.name(Op::WriteVar, name);
                }
            }
        }
        for statement in &body.statements {
            if emitter.statement(statement).is_none() {
                *reason = emitter.failure.unwrap_or("parameters/binding");
                return None;
            }
        }
    }
    if let Some(expression) = expression {
        if emitter.returned(expression).is_none() {
            *reason = emitter.failure.unwrap_or("parameters/binding");
            return None;
        }
    }
    emitter.op(Op::Undefined);
    emitter.op(Op::Return);
    for flag in emitter.body.binding_flags.iter_mut().take(emitter.body.parameters as usize) { *flag = 8; }
    if emitter.body.own_scope && (creations.closures || emitter.body.arguments) {
        emitter.body.release = emitter.scope_bindings.iter().enumerate().map(|(slot, &symbol)| {
            // Mapped arguments can escape even without an explicit closure.
            // Their parameter aliases keep the same cells after this return.
            if emitter.body.arguments && slot < emitter.body.parameters as usize { return false; }
            if scope_id.is_none() { return false; }
            !fields.captured(symbol, scopes)
        }).collect();
    }
    if !emitter.body.layouts.is_empty() {
        emitter.body.registers = emitter.body.registers.checked_add(1)?;
        if emitter.body.registers > 512 { *reason = "register limit"; return None; }
    }
    Some(emitter.body)
}

/// Native child bodies and later tier-ups see the exact storage already used
/// by their interpreted parent, including a named expression's private Scope.
pub(crate) fn owners(translator: &mut jawsm::WasmTranslator, stubs: &[jawsm::lazy::LazyStub], bodies: &HashMap<u32, Body>) -> std::collections::BTreeMap<String, crate::bindings::Tier0Owner> {
    use crate::environments::{Binding, OuterBinding};
    use std::{collections::BTreeMap, sync::Arc};
    let mut owners = BTreeMap::new();
    let parents: HashMap<u32, tarnik_ast::Name> = stubs.iter().map(|stub| (stub.candidate, stub.function.as_str().into())).collect();
    let mut layouts = HashMap::new();
    let mut lexical_layouts = HashMap::new();
    let mut creation_environments = HashMap::<_, Vec<_>>::new();
    let mut island_environments = HashMap::new();
    for (&owner, body) in bodies {
        for creation in &body.creations {
            creation_environments.entry((owner, creation.end)).or_default().push(creation);
        }
        for (_, kind, ordinal, environments) in &body.islands {
            island_environments.insert((owner, *kind, *ordinal), environments);
        }
    }
    for index in 0..translator.tier0_creators.len() {
        let creator = translator.tier0_creators[index].clone();
        if creator.declaration.is_some() { continue; }
        let body = &bodies[&creator.owner];
        let bindings = layouts.entry(creator.owner).or_insert_with(|| {
            let mut bindings = BTreeMap::new();
            for (slot, &index) in body.scope_keys.iter().enumerate() {
                let id = translator.name_key(&body.names[index as usize]);
                let flags = body.binding_flags[slot] as i32;
                bindings.insert(id, OuterBinding::Slot { depth: 0, slot, binding: Binding { id, flags, tdz: flags & 3 != 0 }, fixed: true });
            }
            if body.arguments {
                let id = translator.name_key("arguments");
                bindings.insert(id, OuterBinding::Slot { depth: 0, slot: body.scope_keys.len(), binding: Binding { id, flags: 4, tdz: false }, fixed: true });
            }
            Arc::new(bindings)
        }).clone();
        let environment_layouts = if let Some((kind, ordinal)) = creator.island {
            island_environments[&(creator.owner, kind, ordinal)]
        } else {
            &creation_environments[&(creator.owner, creator.end)].iter()
                .filter(|creation| creation.start >= creator.start)
                .min_by_key(|creation| creation.start - creator.start).expect("creator lexical environment").environments
        };
        let mut environments = Vec::new();
        for &layout in environment_layouts {
            let environment = lexical_layouts.entry((creator.owner, layout)).or_insert_with(|| {
                let mut bindings = BTreeMap::new();
                for (slot, binding) in body.layouts[layout].bindings.iter().enumerate() {
                    let id = translator.name_key(&body.names[binding.key as usize]);
                    bindings.insert(id, OuterBinding::Slot { depth: 0, slot: slot + 1, binding: Binding { id, flags: binding.flags as i32, tdz: true }, fixed: true });
                }
                Arc::new(bindings)
            });
            environments.push(environment.clone());
        }
        let private = creator.private_name.map(|name| {
            let text = translator.interner.resolve_expect(name).to_string();
            let id = translator.name_key(&text);
            Binding { id, flags: 17, tdz: true }
        });
        // A large factory shares one immutable layout across all creation
        // sites. In particular do not copy 6,547 bindings for each child of
        // the page bootstrap when its remaining syntax becomes supported.
        owners.insert(if creator.island.is_some() { creator.helper } else { creator.child }, crate::bindings::Tier0Owner { parent: parents[&creator.owner].clone(), bindings, private, hops: usize::from(private.is_some()) + environments.len() + usize::from(body.own_scope), environments });
    }
    owners
}

pub(crate) fn place(
    translator: &mut jawsm::WasmTranslator,
    stubs: &[jawsm::lazy::LazyStub],
    mut bodies: HashMap<u32, Body>,
    threshold: u32,
) -> Result<Option<(usize, usize, Vec<(u32, String)>)>> {
    if stubs.is_empty() {
        return Ok(None);
    }
    let mut directory = Vec::with_capacity(stubs.len() * 4);
    let mut patches = Vec::new();
    let mut creators = HashMap::<_, Vec<_>>::new();
    for creator in &translator.tier0_creators {
        creators.entry((creator.owner, creator.end)).or_default().push((creator.start, creator.helper.clone()));
    }
    let islands: HashMap<_, _> = translator.tier0_creators.iter().filter_map(|c| c.island.map(|(kind, ordinal)| ((c.owner, kind, ordinal), c.helper.clone()))).collect();
    let patterns: HashMap<_, _> = translator.tier0_creators.iter().filter_map(|creator| creator.declaration.map(|ordinal| ((creator.owner, ordinal), creator.helper.clone()))).collect();
    let mut bytes = 0;
    let mut placed = HashMap::<u32, u32>::new();
    for stub in stubs {
        if let Some(offset) = placed.get(&stub.candidate) {
            directory.extend(offset.to_le_bytes());
            continue;
        }
        let mut body = bodies
            .remove(&stub.candidate)
            .context("tier0 stub without bytecode")?;
        let keys: Vec<_> = body
            .names
            .iter()
            .map(|name| translator.name_key(name))
            .collect();
        let literals: Vec<_> = body
            .strings
            .iter()
            .map(|units| {
                if units.is_empty() {
                    -1
                } else {
                    translator.insert_data(units).0
                }
            })
            .collect();
        for (at, index) in body.string_fixups {
            body.code[at..at + 4].copy_from_slice(&literals[index].to_le_bytes());
        }
        for (at, index) in body.fixups {
            body.code[at..at + 4].copy_from_slice(&keys[index as usize].to_le_bytes());
        }
        body.code[..4].copy_from_slice(&u32::from(body.registers).to_le_bytes());
        body.code[4..8].copy_from_slice(&u32::from(body.parameters).to_le_bytes());
        body.code[12..16].copy_from_slice(&threshold.to_le_bytes());
        // Source-body identity is shared by duplicate stubs; runtime tier
        // transfers carry the actual function descriptor ID separately.
        body.code[16..20].copy_from_slice(&stub.candidate.to_le_bytes());
        let scope_flags = (u32::from(!body.layouts.is_empty()) << 5) | u32::from(body.own_scope) | (u32::from(body.arguments) << 1) | (u32::from(body.arrow) << 2)
            | (u32::from(body.release_arguments) << 3) | (u32::from(body.release.iter().any(|&release| release)) << 4);
        body.code[20..24].copy_from_slice(&scope_flags.to_le_bytes());
        body.code[28..32].copy_from_slice(&(body.scope_keys.len() as u32).to_le_bytes());
        let module = &mut translator.module;
        let at = (module.data_offset + 3) & !3;
        ensure!(
            at.checked_add(body.code.len() + body.scope_keys.len() * 8)
                .is_some_and(|end| end <= i32::MAX as usize),
            "tier0 bytecode exceeds address space"
        );
        for creation in body.creations {
            let Creation { at: operand, start, end, .. } = creation;
            let creator = creators.get(&(stub.candidate, end)).into_iter().flatten()
                .filter(|creator| creator.0 <= start)
                .min_by_key(|creator| start - creator.0)
                .with_context(|| format!("missing tier0 creator for {start}..{end}"))?;
            patches.push(((at + operand) as u32, creator.1.clone()));
        }
        for (operand, ordinal) in body.patterns {
            let helper = patterns.get(&(stub.candidate, ordinal)).with_context(|| format!("missing tier0 pattern declaration {ordinal}"))?;
            patches.push(((at + operand) as u32, helper.clone()));
        }
        for (operand, kind, ordinal, _) in body.islands {
            let helper = islands.get(&(stub.candidate, kind, ordinal)).context("missing tier0 native island")?;
            patches.push(((at + operand) as u32, helper.clone()));
        }
        let scope_keys = at + body.code.len();
        body.code[24..28].copy_from_slice(&(scope_keys as u32).to_le_bytes());
        for (slot, index) in body.scope_keys.into_iter().enumerate() {
            // Binding keys are positive word addresses. Reserve bit 31 in
            // this private initialization table for end-of-frame cleanup.
            let key = keys[index as usize] as u32;
            ensure!(key < 0x8000_0000, "tier0 binding key exceeds address space");
            let release = u32::from(body.release.get(slot).copied().unwrap_or(false)) << 31;
            body.code.extend((key | release).to_le_bytes());
            body.code.extend(body.binding_flags[slot].to_le_bytes());
        }
        let mut layouts = Vec::with_capacity(body.layouts.len());
        for layout in &body.layouts {
            layouts.push(at + body.code.len());
            body.code.extend((layout.bindings.len() as u32).to_le_bytes());
            for binding in &layout.bindings {
                let key = keys[binding.key as usize] as u32 | (u32::from(binding.release) << 31);
                body.code.extend(key.to_le_bytes());
                body.code.extend(binding.flags.to_le_bytes());
            }
        }
        for (operand, layout) in body.layout_fixups { body.code[operand..operand+4].copy_from_slice(&(layouts[layout] as u32).to_le_bytes()); }
        for jump in body.jumps {
            let target = u32::from_le_bytes(body.code[jump..jump + 4].try_into().unwrap());
            body.code[jump..jump + 4].copy_from_slice(&(target + at as u32).to_le_bytes());
        }
        ensure!(at + body.code.len() <= i32::MAX as usize, "tier0 layouts exceed address space");
        bytes += body.code.len();
        module.data_offset = at;
        module.add_raw_data(body.code);
        placed.insert(stub.candidate, at as u32);
        directory.extend((at as u32).to_le_bytes());
    }
    let module = &mut translator.module;
    let at = (module.data_offset + 3) & !3;
    module.data_offset = at;
    module.add_raw_data(directory);
    if std::env::var_os("FERROSCRIPT_TIER_STATS").is_some() {
        eprintln!(
            "ferroscript-tier0: {} interpreted bodies, {bytes} header/bytecode bytes, {} directory bytes",
            stubs.len(),
            stubs.len() * 4
        );
    }
    if std::env::var_os("FERROSCRIPT_TIER_STATS").is_some() {
        eprintln!("ferroscript-tier0-creators: {} native creation helpers", translator.tier0_creators.iter().filter(|creator| creator.declaration.is_none() && creator.island.is_none()).count());
        eprintln!("ferroscript-tier0-islands: {} native expression helpers", translator.tier0_creators.iter().filter(|c| c.island.is_some()).count());
        eprintln!("ferroscript-tier0-patterns: {} native declaration helpers", translator.tier0_creators.iter().filter(|creator| creator.declaration.is_some()).count());
    }
    Ok(Some((at, stubs.len(), patches)))
}

pub(crate) fn install(module: &mut WatModule, scalar: bool, function_tables: bool) -> Result<()> {
    runtime::install(module, scalar, function_tables)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        JavascriptOptions,
        lazy::LazyOptions,
        units::{self, Variant, testing},
    };

    #[test]
    fn returned_closures_release_uncaptured_scope_values() {
        let live = |size, threshold| {
            let source = include_str!("../tests/js/tier0-factory-scope-lifetime.js").replace("var allocationSize = 1;", &format!("var allocationSize = {size};"));
            let policy = LazyOptions { tier_threshold: Some(threshold), batch_bytes: 1, ..Default::default() };
            let artifact = units::on_compiler_thread(|| units::runtime(Variant::Script, Default::default())?.compile_lazy_program(&[&source, "__fsDrain();"], &policy)).unwrap();
            let (mut store, _, result) = testing::start(Default::default(), &artifact.wasm, true);
            assert_eq!(result.unwrap(), 0);
            assert_eq!(String::from_utf8_lossy(&store.data().stdout), include_str!("../tests/js/tier0-factory-scope-lifetime.stdout"));
            store.gc(None).unwrap();
            store.gc_heap_allocated_bytes()
        };
        for threshold in [u32::MAX, 2] {
            let small = live(1, threshold);
            let large = live(65_536, threshold);
            eprintln!("tier0 factory retained heap: threshold={threshold} small={small} large={large}");
            assert!(large <= small + 4096, "uncaptured buffers retained: {small} -> {large}");
        }
    }

    #[test]
    fn class_island_self_names_do_not_retain_unused_static_buffers() {
        let live = |size, threshold| {
            let source = include_str!("../tests/js/tier0-island-class-lifetime.js").replace("var allocationSize = 1;", &format!("var allocationSize = {size};"));
            let policy = LazyOptions { tier_threshold: Some(threshold), batch_bytes: 1, ..Default::default() };
            let artifact = units::on_compiler_thread(|| units::runtime(Variant::Script, Default::default())?.compile_lazy_program(&[&source, "__fsDrain();"], &policy)).unwrap();
            let (mut store, _, result) = testing::start(Default::default(), &artifact.wasm, true);
            assert_eq!(result.unwrap(), 0);
            assert_eq!(String::from_utf8_lossy(&store.data().stdout), include_str!("../tests/js/tier0-island-class-lifetime.stdout"));
            store.gc(None).unwrap();
            store.gc_heap_allocated_bytes()
        };
        let mut deltas = Vec::new();
        for threshold in [0, u32::MAX, 2] {
            let small = live(1, threshold);
            let large = live(65_536, threshold);
            eprintln!("tier0 class retained heap: threshold={threshold} small={small} large={large}");
            deltas.push(large.saturating_sub(small));
        }
        assert!(deltas[1] <= 4096, "interpreter retained unused class buffers: {}", deltas[1]);
        // The native tier currently retains unused root lexical class cells.
        // Promotion must not retain more than the matched eager control.
        assert!(deltas[2] <= deltas[0] + 4096, "tier-up increased native retention");
    }

    #[test]
    fn interpreted_factory_can_keep_its_child_native() {
        let source = include_str!("../tests/js/tier0-factory-native-child.js");
        for options in [JavascriptOptions::default(), JavascriptOptions::UNOPTIMIZED] {
            let policy = LazyOptions { tier_threshold: Some(u32::MAX), batch_bytes: 1, ..Default::default() };
            let artifact = units::on_compiler_thread(|| units::runtime(Variant::Script, options)?.compile_lazy_program(&[source, "__fsDrain();"], &policy)).unwrap();
            assert_eq!(artifact.lazy_program.as_ref().unwrap().functions(), 1, "factory selected, handler child stays native");
            let (mut store, instance, result) = testing::start(options, &artifact.wasm, true);
            assert_eq!(result.unwrap(), 0);
            assert_eq!(String::from_utf8_lossy(&store.data().stdout), include_str!("../tests/js/tier0-factory-native-child.stdout"));
            assert_eq!(instance.get_global(&mut store, "global/fs_tier0_entries").unwrap().get(&mut store).i32(), Some(3));
        }
    }

    #[test]
    fn tier_boundaries_execute_and_tier_up() {
        // Test the JS regression sources through real units, asserting guest
        // entry counts and actual host compilation rather than fallback output.
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        for options in [JavascriptOptions::default(), JavascriptOptions::UNOPTIMIZED] {
            for threshold in [0, u32::MAX, 2] {
                for source in [
                    include_str!("../tests/js/tier0-boundaries.js"),
                    include_str!("../tests/js/tier0-fallback.js"),
                    include_str!("../tests/js/tier0-control.js"),
                    include_str!("../tests/js/tier0-objects.js"),
                    include_str!("../tests/js/tier0-arguments.js"),
                    include_str!("../tests/js/tier0-shared-tail.js"),
                    include_str!("../tests/js/tier0-arrows.js"),
                    include_str!("../tests/js/tier0-factories.js"),
                    include_str!("../tests/js/tier0-lexical.js"),
                    include_str!("../tests/js/tier0-pattern-bindings.js"),
                    include_str!("../tests/js/tier0-native-islands.js"),
                    include_str!("../tests/js/tier0-statement-islands.js"),
                    include_str!("../tests/js/tier0-outer-scope.js"),
                    include_str!("../tests/js/tier0-syntax.js"),
                ] {
                    eprintln!(
                        "tier0 focused: optimize={} threshold={threshold}",
                        options.optimize_bindings
                    );
                    let policy = LazyOptions {
                        tier_threshold: Some(threshold),
                        batch_bytes: 1,
                        ..Default::default()
                    };
                    // A concurrent corpus/replay run must not prewarm this
                    // focused cold-compilation proof's native body cache.
                    let source = format!("// focused tier0 {nonce}\n{source}");
                    let artifact = units::on_compiler_thread(|| {
                        units::runtime(Variant::Script, options)?
                            .compile_lazy_program(&[&source, "__fsDrain();"], &policy)
                    })
                    .unwrap();
                    let program = artifact.lazy_program.as_ref().unwrap();
                    if threshold != 0 {
                        assert!(program.functions() > 0, "non-vacuous selection");
                    }
                    let (mut store, instance, result) =
                        testing::start(options, &artifact.wasm, true);
                    assert_eq!(
                        result.unwrap_or_else(|error| panic!("{error:#}; stdout: {}", String::from_utf8_lossy(&store.data().stdout))),
                        0,
                        "{}",
                        String::from_utf8_lossy(&store.data().stdout)
                    );
                    let read = |store: &mut wasmtime::Store<crate::host::Host>, name| {
                        instance
                            .get_global(&mut *store, name)
                            .unwrap()
                            .get(store)
                            .i32()
                            .unwrap()
                    };
                    let entries = read(&mut store, "global/fs_tier0_entries");
                    assert_eq!(
                        read(&mut store, "global/fs_tier0_top"),
                        0,
                        "all frames popped"
                    );
                    if threshold == 0 {
                        assert_eq!(entries, 0);
                    } else {
                        assert!(entries > 0, "actual interpreter entries: {entries}");
                    }
                    let attempts = store
                        .data()
                        .embedded
                        .dynamic
                        .as_ref()
                        .unwrap()
                        .lazy_translation_attempts;
                    if threshold == 2 {
                        assert!(attempts > 0, "actual tier-1 compilation: {attempts}");
                    } else {
                        assert_eq!(attempts, 0, "no unexpected compilation");
                    }
                    eprintln!("tier0 focused evidence: entries={entries} compilations={attempts}");
                    if source.contains("tier0 pattern bindings ok") {
                        assert_eq!(String::from_utf8_lossy(&store.data().stdout), include_str!("../tests/js/tier0-pattern-bindings.stdout"));
                    }
                    if source.contains("tier0 lexical ok") {
                        assert_eq!(String::from_utf8_lossy(&store.data().stdout), include_str!("../tests/js/tier0-lexical.stdout"));
                    }
                    for (marker, expected) in [
                        ("tier0 native islands ok", include_str!("../tests/js/tier0-native-islands.stdout")),
                        ("tier0 statement islands ok", include_str!("../tests/js/tier0-statement-islands.stdout")),
                        ("tier0 outer scope ok", include_str!("../tests/js/tier0-outer-scope.stdout")),
                    ] {
                        if source.contains(marker) { assert_eq!(String::from_utf8_lossy(&store.data().stdout), expected); }
                    }
                    if source.contains("tier0 syntax ok") {
                        assert_eq!(String::from_utf8_lossy(&store.data().stdout), include_str!("../tests/js/tier0-syntax.stdout"));
                    }
                    assert!(store.data().stdout.ends_with(b" ok\n"));
                }
            }
        }
    }

    /// Exercise the existing corpus through linked units, where both tiers
    /// share a runtime. The ordinary js_regressions target uses whole modules
    /// and cannot establish interpreter coverage just by setting an env var.
    #[test]
    #[ignore = "full threshold-mode JS corpus; run explicitly for tier0 changes"]
    fn tier0_js_corpus() {
        let threshold = threshold()
            .unwrap()
            .expect("set FERROSCRIPT_TIER_THRESHOLD");
        let mut paths: Vec<_> = std::fs::read_dir("tests/js")
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_some_and(|extension| extension == "js"))
            .collect();
        paths.sort();
        if let Ok(filters) = std::env::var("FERROSCRIPT_TIER0_CORPUS_FILTER") {
            paths.retain(|path| {
                filters
                    .split(',')
                    .any(|filter| path.to_string_lossy().contains(filter))
            });
            assert!(!paths.is_empty(), "empty corpus filter");
        }
        let mut cases = 0;
        let mut total_entries = 0;
        let mut total_compiles = 0;
        let mut failures = Vec::new();
        for options in [JavascriptOptions::default(), JavascriptOptions::UNOPTIMIZED] {
            for path in &paths {
                let source = std::fs::read_to_string(path).unwrap();
                let policy = LazyOptions {
                    tier_threshold: Some(threshold),
                    batch_bytes: 1,
                    ..Default::default()
                };
                let artifact = units::on_compiler_thread(|| {
                    units::runtime(Variant::Script, options)?
                        .compile_lazy_program(&[&source, "__fsDrain();"], &policy)
                });
                let artifact = match artifact {
                    Ok(artifact) => artifact,
                    Err(error) => {
                        failures.push(format!("{} compile: {error:#}", path.display()));
                        continue;
                    }
                };
                let linked = testing::linked(Variant::Script, options);
                let module = wasmtime::Module::new(testing::engine(), &artifact.wasm).unwrap();
                let linker = crate::host::linker(testing::engine()).unwrap();
                let mut store =
                    wasmtime::Store::new(testing::engine(), crate::host::Host::default());
                let (instance, unit) =
                    units::instantiate(&mut store, &linker, &linked.module, &module).unwrap();
                crate::dynamic::enable(&mut store, instance, Variant::Script, options).unwrap();
                crate::shared_memory::enable(&mut store, &instance).unwrap();
                let run = unit
                    .get_typed_func::<(), i32>(&mut store, "wasi:cli/run@0.2.1#run")
                    .unwrap();
                let result = run.call(&mut store, ());
                let output = String::from_utf8_lossy(&store.data().stdout);
                if !matches!(result, Ok(0)) {
                    failures.push(format!(
                        "{} optimize={} run: {result:?}; {output}",
                        path.display(),
                        options.optimize_bindings
                    ));
                } else if let Ok(expected) = std::fs::read_to_string(path.with_extension("stdout"))
                {
                    if output != expected {
                        failures.push(format!(
                            "{} optimize={} stdout: {output:?} != {expected:?}",
                            path.display(),
                            options.optimize_bindings
                        ));
                    }
                }
                total_entries += i64::from(
                    instance
                        .get_global(&mut store, "global/fs_tier0_entries")
                        .unwrap()
                        .get(&mut store)
                        .i32()
                        .unwrap(),
                );
                let top = instance
                    .get_global(&mut store, "global/fs_tier0_top")
                    .unwrap()
                    .get(&mut store)
                    .i32()
                    .unwrap();
                if top != 0 {
                    failures.push(format!("{} leaked {top} registers", path.display()));
                }
                total_compiles += store
                    .data()
                    .embedded
                    .dynamic
                    .as_ref()
                    .unwrap()
                    .lazy_translation_attempts;
                cases += 1;
            }
        }
        eprintln!(
            "tier0 corpus: threshold={threshold} cases={cases} interpreter_entries={total_entries} compilations={total_compiles} failures={}",
            failures.len()
        );
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
}

fn wasm_counts(wasm: &[u8]) -> Result<(usize, usize, usize)> {
    let (mut code_bytes, mut code_functions, mut data_bytes) = (0, 0, 0);
    for payload in wasmparser::Parser::new(0).parse_all(wasm) {
        match payload? {
            wasmparser::Payload::CodeSectionEntry(body) => {
                code_bytes += body.get_binary_reader().bytes_remaining();
                code_functions += 1;
            }
            wasmparser::Payload::DataSection(data) => {
                for segment in data {
                    data_bytes += segment?.data.len();
                }
            }
            _ => {}
        }
    }
    Ok((code_bytes, code_functions, data_bytes))
}
pub(crate) fn report_wasm(wasm: &[u8], coverage: &[Coverage]) -> Result<()> {
    if std::env::var_os("FERROSCRIPT_TIER_STATS").is_none() {
        return Ok(());
    }
    let (code_bytes, code_functions, data_bytes) = wasm_counts(wasm)?;
    eprintln!(
        "ferroscript-tier0-coverage: {}",
        serde_json::json!({"scripts":coverage,"wasm_bytes":wasm.len(),"code_bytes":code_bytes,"code_functions":code_functions,"data_bytes":data_bytes})
    );
    Ok(())
}
pub(crate) fn report_tierup(wasm: &[u8], spans: &[(u32, u32, u32)]) -> Result<()> {
    let (code_bytes, code_functions, data_bytes) = wasm_counts(wasm)?;
    eprintln!(
        "ferroscript-tier0-tierup: {}",
        serde_json::json!({"sources":spans,"wasm_bytes":wasm.len(),"code_bytes":code_bytes,"code_functions":code_functions,"data_bytes":data_bytes})
    );
    Ok(())
}
