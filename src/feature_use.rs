//! Whether a program can create or run a regular expression, or call
//! `String.prototype.normalize` or `localeCompare`.
//!
//! The embedded regex engine (docs/regexp-engine.md) and the Unicode
//! normalizer (docs/string-normalize.md) are large, so programs that provably
//! cannot reach one are compiled without it. The two analyses differ only in
//! the entry points they look for ([`Feature`]): every path to a built-in
//! that the program does not name goes through the same reflection, computed
//! keys and dynamic code. This is a sound,
//! deliberately conservative syntactic analysis of the program's own scripts
//! (the user's source and, for Test262, the harness), run once over the AST.
//! The runtime preludes are trusted: they never name an engine's entry
//! points (checked by a test below), and the gadgets they could otherwise
//! provide are listed in docs/regexp-elision.md, which explains every rule.
//!
//! A RegExp exists only through a literal, the `RegExp` constructor, or
//! `String.prototype.match`, `matchAll` and `search`; every other path into
//! the engine needs an existing RegExp. Those values are reachable only by
//! naming them, by a dynamically computed property key, or through
//! reflection that hands out properties by enumerated or dynamic name. So
//! the program "may use RegExp" when any of these appears:
//!
//! - a regular expression literal;
//! - a trigger name ([`Feature::entries`], [`COMMON_TRIGGERS`]) as an identifier, property name, object
//!   or pattern key, string literal or template string;
//! - a property read or write whose key is not provably harmless: a
//!   constant other than a trigger name, a primitive that is not a string
//!   (tracked through loop counters and other local bindings), or a
//!   concatenation that must start or end with such a value;
//! - reflection that reads properties by key, other than in harmless shapes:
//!   `Reflect` other than as `Reflect.m`, `Reflect.get` and
//!   `getOwnPropertyDescriptor` other than as direct calls with a harmless
//!   key, `JSON.stringify` with a property list that is not a literal array
//!   of constants;
//! - dynamic code: `with`, `import()`, `eval`, `Function`, or a call of a
//!   property named `constructor`.
mod oxc;
pub(crate) use oxc::features as oxc_features;

use boa_ast::{
    declaration::{Binding, LexicalDeclaration, VarDeclaration, Variable},
    expression::{
        access::{PropertyAccess, PropertyAccessField},
        literal::{Literal, TemplateElement, TemplateLiteral},
        operator::{
            assign::{AssignOp, AssignTarget},
            binary::{ArithmeticOp, BinaryOp, LogicalOp},
            unary::UnaryOp,
            update::UpdateTarget,
            Assign, Unary, Update,
        },
        Call, Expression, Identifier, ImportCall, Optional, OptionalOperationKind, RegExpLiteral,
        TaggedTemplate,
    },
    function::{
        ArrowFunction, AsyncArrowFunction, AsyncFunctionDeclaration, AsyncFunctionExpression,
        AsyncGeneratorDeclaration, AsyncGeneratorExpression, ClassDeclaration, ClassElement,
        ClassElementName, ClassExpression, FormalParameterList, FunctionBody, FunctionDeclaration,
        FunctionExpression, GeneratorDeclaration, GeneratorExpression,
    },
    operations::bound_names,
    pattern::{ArrayPatternElement, ObjectPatternElement},
    property::PropertyName,
    statement::{
        iteration::IterableLoopInitializer, Block, Catch, ForInLoop, ForLoop, ForOfLoop, Switch,
    },
    try_break,
    visitor::{VisitWith, Visitor},
    Script, Statement,
};
use boa_ast::expression::literal::ObjectMethodDefinition;
use boa_interner::{Interner, Sym};
use std::borrow::Cow;
use std::collections::HashSet;
use std::fmt;
use std::ops::ControlFlow;

/// What a program might reach.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Feature {
    /// The regex engine: a RegExp is created by a literal, the `RegExp`
    /// constructor, or `match`, `matchAll` and `search` with a pattern that is
    /// not already a RegExp.
    RegExp,
    /// The Unicode normalizer: `normalize` and `localeCompare` are the only
    /// callers of it. A program that names `localeCompare` also gets Intl,
    /// whose collator replaces the runtime's version (docs/intl.md), but a
    /// computed key can still reach that version where Intl is not linked.
    Normalizer,
    /// Temporal: the global `Temporal` and `Date.prototype.toTemporalInstant`.
    /// Unlike the engines above, its values live on the global object (and
    /// `Date.prototype`) only, under names no other built-in has, so a
    /// computed key or key-reading reflection reaches it only with a key the
    /// program assembled at run time; those are not triggers for it
    /// (docs/temporal.md, "Linking only where reachable").
    Temporal,
    /// Intl (docs/intl.md): the global `Intl` and the locale-sensitive
    /// methods it replaces. Like Temporal's, its analysis does not treat
    /// computed keys or key-reading reflection as triggers: without Intl
    /// those methods keep their locale-independent versions, so a program
    /// that reaches them only through a key it assembles at run time still
    /// works, and programs that never name Intl stay byte-identical.
    Intl,
}

impl Feature {
    /// The entry points: names whose every appearance makes the program
    /// "may use" the feature.
    fn entries(self) -> &'static [&'static str] {
        match self {
            Self::RegExp => &["RegExp", "match", "matchAll", "search"],
            Self::Normalizer => &["normalize", "localeCompare"],
            Self::Temporal => &["Temporal", "toTemporalInstant"],
            Self::Intl => &["Intl", "toLocaleString", "toLocaleDateString", "toLocaleTimeString", "localeCompare"],
        }
    }

    /// Whether a regular expression literal reaches the feature.
    fn literal(self) -> bool {
        self == Self::RegExp
    }

    fn triggers(self) -> impl Iterator<Item = &'static str> {
        self.entries().iter().chain(COMMON_TRIGGERS).copied()
    }
}

/// Names whose every appearance makes the program "may use" any feature:
/// reflection that hands out properties by enumerated or dynamic name,
/// dynamic code, and the runtime's internal objects, which user code can
/// reach by name. Names starting with `__fs` (the preludes' globals) are
/// triggers too.
pub(crate) const COMMON_TRIGGERS: &[&str] = &[
    "Proxy",
    "getOwnPropertyNames",
    "getOwnPropertyDescriptors",
    "ownKeys",
    "__lookupGetter__",
    "__lookupSetter__",
    "eval",
    "Function",
    "JAWSM",
    "__es",
];
/// Prefix of the preludes' global helpers.
const INTERNAL_PREFIX: &str = "__fs";
/// Internal globals audited as harmless: the Test262 executor's
/// [[IsHTMLDDA]] object (src/conformance.rs), which its bootstrap reads, is a
/// function that returns null or undefined; `__fs_test262_create_realm`
/// (src/realms.rs) only creates a realm and returns its global object, whose
/// RegExp a program reaches only through names this analysis sees.
/// `__fs_test262_eval_script` (src/realms.rs) exists only in a runtime that
/// compiles code at run time, which links the engine anyway.
/// `__fs_test262_agent` (src/test262_agents.rs) returns only strings,
/// numbers, BigInts and SharedArrayBuffers; agents run in their own stores.
const HARMLESS_INTERNALS: &[&str] = &[
    "__fs_test262_html_dda",
    "__fs_test262_create_realm",
    "__fs_test262_eval_script",
    "__fs_test262_agent",
];
/// Names that are harmless in some shapes only; see [`Class`].
const CONDITIONAL: &[&str] = &["Reflect", "getOwnPropertyDescriptor", "stringify", "constructor"];

/// Why a program may use the feature.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Reason {
    /// A regular expression literal.
    Literal,
    /// A trigger name (`__fs` for the preludes' globals).
    Name(&'static str),
    /// A property read with a key that is not provably harmless.
    ComputedRead,
    /// A property write with a key that is not provably harmless.
    ComputedWrite,
    /// Reflection outside the permitted shapes.
    Reflection(&'static str),
    /// Dynamic code.
    DynamicCode(&'static str),
}

impl fmt::Display for Reason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Literal => f.write_str("regular expression literal"),
            Self::Name(name) => write!(f, "name {name}"),
            Self::ComputedRead => f.write_str("computed property read"),
            Self::ComputedWrite => f.write_str("computed property write"),
            Self::Reflection(what) => write!(f, "reflection: {what}"),
            Self::DynamicCode(what) => write!(f, "dynamic code: {what}"),
        }
    }
}

/// Whether `scripts`, the program's own scripts without the runtime
/// preludes, may create or run a RegExp. Stops at the first reason.
pub(crate) fn may_use_regexp(scripts: &[&Script], interner: &Interner) -> bool {
    may_use(scripts, interner, Feature::RegExp)
}

/// Whether the scripts may call `normalize` or `localeCompare`.
pub(crate) fn may_use_normalizer(scripts: &[&Script], interner: &Interner) -> bool {
    may_use(scripts, interner, Feature::Normalizer)
}

pub(crate) fn may_use(scripts: &[&Script], interner: &Interner, feature: Feature) -> bool {
    !Analyzer::run(scripts, interner, false, feature).reasons.is_empty()
}

/// The full analysis of `scripts` for `feature`, for diagnostics.
pub(crate) fn analyze(scripts: &[&Script], interner: &Interner, feature: Feature) -> Analysis {
    Analyzer::run(scripts, interner, true, feature)
}

pub(crate) struct Analysis {
    /// Every distinct reason why the program may use the feature; empty if
    /// it cannot.
    pub reasons: Vec<Reason>,
    /// Source text of some rejected property keys.
    pub keys: Vec<String>,
}

/// How a name is treated.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    Plain,
    Trigger(&'static str),
    /// Only `Reflect.m`; `get` and `getOwnPropertyDescriptor` only as
    /// direct calls with a harmless key.
    Reflect,
    /// Only a direct call with a harmless key argument.
    GetOwnPropertyDescriptor,
    /// Only a direct call whose property list is absent or constant.
    Stringify,
    /// Reading is harmless (`x.constructor === C`); calling it reaches the
    /// Function constructor.
    Constructor,
}

fn classify(name: &str, feature: Feature) -> Class {
    if name.starts_with(INTERNAL_PREFIX) && !HARMLESS_INTERNALS.contains(&name) {
        return Class::Trigger(INTERNAL_PREFIX);
    }
    if let Some(trigger) = feature.triggers().find(|trigger| *trigger == name) {
        return Class::Trigger(trigger);
    }
    match name {
        "Reflect" => Class::Reflect,
        "getOwnPropertyDescriptor" => Class::GetOwnPropertyDescriptor,
        "stringify" => Class::Stringify,
        "constructor" => Class::Constructor,
        _ => Class::Plain,
    }
}

/// Whether a computed key of this exact value could select a value that
/// leads to the feature (or a conditional reflective function).
fn dangerous_key(name: &str, feature: Feature) -> bool {
    classify(name, feature) != Class::Plain
}

/// Whether every string starting with `prefix` is a harmless key.
fn safe_prefix(prefix: &str, feature: Feature) -> bool {
    !prefix.is_empty()
        && !prefix.starts_with(INTERNAL_PREFIX)
        && !INTERNAL_PREFIX.starts_with(prefix)
        && !feature.triggers().chain(CONDITIONAL.iter().copied()).any(|name| name.starts_with(prefix))
}

/// How a property name is used.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Use {
    /// Read as a value (`x.name`, or the key of a destructuring pattern).
    Value,
    /// The callee of a call whose arguments the caller checks.
    Callee,
    /// Defines a property of a new object or class (`{ name: v }`).
    Definition,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Read,
    Write,
}

/// The bindings a value depends on, each with the scope it is resolved
/// from: a value is a non-string primitive if every dependency resolves to
/// a declared binding that only ever holds non-string primitives.
type Deps = Vec<(Sym, usize)>;

/// A declared binding: its scope and name.
type BindingId = (usize, Sym);

/// Recursion bound for the value predicates on deeply nested expressions.
const DEPTH: usize = 64;


struct Analyzer<'i> {
    interner: &'i Interner,
    feature: Feature,
    collect_all: bool,
    reasons: Vec<Reason>,
    /// The parent of each scope; scope 0, the script scope shared by all
    /// scripts, is its own parent.
    parents: Vec<usize>,
    current: usize,
    /// Nearest enclosing function (or script) scope of each open function.
    functions: Vec<usize>,
    declared: HashSet<BindingId>,
    /// Bindings whose declaration may hold a string or object: parameters,
    /// functions, classes, catch and iteration bindings, patterns, and
    /// script-level vars, which are global object properties.
    unsafe_bindings: Vec<BindingId>,
    /// Writes by name and scope, resolved once every declaration is known:
    /// `None` may store a string or object; otherwise the value is a
    /// non-string primitive if its deps are.
    writes: Vec<(Sym, usize, Option<Deps>)>,
    /// Keys that are harmless if all deps of any one alternative are
    /// non-string primitives, with their source text when reasons are
    /// collected.
    keys: Vec<(Vec<Deps>, Mode, String)>,
    /// `arguments`, never a primitive.
    arguments: Option<Sym>,
    /// Source text of rejected keys when reasons are collected (bounded).
    examples: Vec<String>,
}

impl<'i> Analyzer<'i> {
    fn run<N: VisitWith>(scripts: &[&N], interner: &'i Interner, collect_all: bool, feature: Feature) -> Analysis {
        let mut analyzer = Self {
            interner,
            feature,
            collect_all,
            reasons: Vec::new(),
            parents: vec![0],
            current: 0,
            functions: vec![0],
            declared: HashSet::new(),
            unsafe_bindings: Vec::new(),
            writes: Vec::new(),
            keys: Vec::new(),
            arguments: interner.get("arguments"),
            examples: Vec::new(),
        };
        for script in scripts {
            if script.visit_with(&mut analyzer).is_break() {
                break;
            }
        }
        if analyzer.reasons.is_empty() || collect_all {
            analyzer.finish();
        }
        Analysis { reasons: analyzer.reasons, keys: analyzer.examples }
    }

    fn text(&self, sym: Sym) -> Cow<'i, str> {
        let text = self.interner.resolve_expect(sym);
        match text.utf8() {
            Some(text) => Cow::Borrowed(text),
            // Lone surrogates become U+FFFD, which no ASCII name contains.
            None => Cow::Owned(String::from_utf16_lossy(text.utf16())),
        }
    }

    fn class(&self, sym: Sym) -> Class {
        classify(&self.text(sym), self.feature)
    }

    fn reason(&mut self, reason: Reason) -> ControlFlow<()> {
        if matches!(self.feature, Feature::Temporal | Feature::Intl)
            && matches!(reason, Reason::ComputedRead | Reason::ComputedWrite | Reason::Reflection(_))
        {
            return ControlFlow::Continue(());
        }
        if !self.reasons.contains(&reason) {
            self.reasons.push(reason);
        }
        if self.collect_all {
            ControlFlow::Continue(())
        } else {
            ControlFlow::Break(())
        }
    }

    /// A name used as a property name or string.
    fn name(&mut self, sym: Sym, usage: Use) -> ControlFlow<()> {
        match (self.class(sym), usage) {
            (Class::Trigger(name), _) => self.reason(Reason::Name(name)),
            (Class::Reflect, Use::Value) => self.reason(Reason::Reflection("Reflect")),
            (Class::GetOwnPropertyDescriptor, Use::Value) => {
                self.reason(Reason::Reflection("getOwnPropertyDescriptor"))
            }
            (Class::Stringify, Use::Value) => self.reason(Reason::Reflection("JSON.stringify")),
            (Class::Constructor, Use::Callee) => {
                self.reason(Reason::DynamicCode("call of a constructor property"))
            }
            _ => ControlFlow::Continue(()),
        }
    }

    /// A string value: only unconditional triggers matter, because every
    /// consumer of a string as a key checks it again.
    fn string(&mut self, sym: Sym) -> ControlFlow<()> {
        match self.class(sym) {
            Class::Trigger(name) => self.reason(Reason::Name(name)),
            _ => ControlFlow::Continue(()),
        }
    }

    fn declare(&mut self, scope: usize, sym: Sym) {
        self.declared.insert((scope, sym));
    }

    /// A binding that may hold a string or object from its declaration on.
    fn unsafe_binding(&mut self, scope: usize, sym: Sym) {
        self.declare(scope, sym);
        self.unsafe_bindings.push((scope, sym));
    }

    fn function_scope(&self) -> usize {
        *self.functions.last().unwrap()
    }

    fn push_scope(&mut self) -> usize {
        let parent = self.current;
        self.parents.push(parent);
        self.current = self.parents.len() - 1;
        parent
    }

    /// A write to the binding `sym` resolves to from the current scope.
    fn write(&mut self, sym: Sym, deps: Option<Deps>) {
        if !deps.as_ref().is_some_and(Vec::is_empty) {
            self.writes.push((sym, self.current, deps));
        }
    }

    /// The names a node binds, declared in `scope`, or else assigned.
    fn write_unsafe_names<'a, N>(&mut self, node: &'a N, declare: Option<usize>)
    where
        &'a N: Into<boa_ast::visitor::NodeRef<'a>>,
    {
        for name in bound_names(node) {
            match declare {
                Some(scope) => self.unsafe_binding(scope, name.sym()),
                None => self.write(name.sym(), None),
            }
        }
    }

    /// The deps of a value that is never a string or object, or `None`.
    fn primitive(&self, expression: &Expression) -> Option<Deps> {
        self.primitive_at(expression, 0)
    }

    fn primitive_at(&self, expression: &Expression, depth: usize) -> Option<Deps> {
        if depth > DEPTH {
            return None;
        }
        let both = |a: &Expression, b: &Expression| {
            let mut deps = self.primitive_at(a, depth + 1)?;
            deps.extend(self.primitive_at(b, depth + 1)?);
            Some(deps)
        };
        match expression {
            Expression::Literal(Literal::String(_)) => None,
            Expression::Literal(_) => Some(Vec::new()),
            Expression::Identifier(identifier) => Some(vec![(identifier.sym(), self.current)]),
            Expression::Parenthesized(inner) => self.primitive_at(inner.expression(), depth + 1),
            // -, +, ~ give a Number or BigInt, ! and delete a Boolean, void undefined.
            Expression::Unary(unary) => (unary.op() != UnaryOp::TypeOf).then(Vec::new),
            Expression::Update(_) => Some(Vec::new()),
            Expression::Binary(binary) => match binary.op() {
                // Primitives that are not strings add numerically; a logical
                // operator yields one of its operands.
                BinaryOp::Arithmetic(ArithmeticOp::Add) | BinaryOp::Logical(_) => {
                    both(binary.lhs(), binary.rhs())
                }
                BinaryOp::Comma => self.primitive_at(binary.rhs(), depth + 1),
                // Other arithmetic and bitwise operators give a Number or
                // BigInt; relational ones a Boolean.
                _ => Some(Vec::new()),
            },
            Expression::Conditional(conditional) => {
                both(conditional.if_true(), conditional.if_false())
            }
            Expression::Assign(assign) => match assign.op() {
                AssignOp::Assign => self.primitive_at(assign.rhs(), depth + 1),
                AssignOp::Add | AssignOp::BoolAnd | AssignOp::BoolOr | AssignOp::Coalesce => {
                    let AssignTarget::Identifier(target) = assign.lhs() else {
                        return None;
                    };
                    let mut deps = self.primitive_at(assign.rhs(), depth + 1)?;
                    deps.push((target.sym(), self.current));
                    Some(deps)
                }
                _ => Some(Vec::new()),
            },
            _ => None,
        }
    }

    /// The alternative deps of a harmless property key (it is harmless if
    /// the deps of any one alternative are), or `None`. Besides non-string
    /// primitives and constants that are not trigger names, a concatenation
    /// is harmless if it must start with a safe prefix, or start or end with
    /// the string of a non-string primitive: those strings ("undefined",
    /// "null", "true", "false", "NaN", "Infinity" and numerals) are never a
    /// prefix or suffix of a trigger name (checked by a test).
    fn key(&self, expression: &Expression) -> Option<Vec<Deps>> {
        self.key_at(expression, 0)
    }

    fn key_at(&self, expression: &Expression, depth: usize) -> Option<Vec<Deps>> {
        if depth > DEPTH {
            return None;
        }
        let both = |a: &Expression, b: &Expression| {
            let (a, b) = (self.key_at(a, depth + 1)?, self.key_at(b, depth + 1)?);
            // Keep a few combinations; dropping alternatives is conservative.
            let mut combined = Vec::new();
            for x in &a {
                for y in &b {
                    if combined.len() < 8 {
                        combined.push(x.iter().chain(y).copied().collect());
                    }
                }
            }
            Some(combined)
        };
        match expression {
            Expression::Binary(binary) => match binary.op() {
                BinaryOp::Arithmetic(ArithmeticOp::Add) => {
                    if self.literal_prefix(binary.lhs(), depth).is_some_and(|p| safe_prefix(&p, self.feature)) {
                        return Some(vec![Vec::new()]);
                    }
                    let sides: Vec<Deps> = [binary.lhs(), binary.rhs()]
                        .into_iter()
                        .filter_map(|side| self.primitive_at(side, depth + 1))
                        .collect();
                    (!sides.is_empty()).then_some(sides)
                }
                // `a && b` is b or a falsy value: "", 0, NaN, 0n, false,
                // null or undefined, none of them a trigger name.
                BinaryOp::Logical(LogicalOp::And) => self.key_at(binary.rhs(), depth + 1),
                BinaryOp::Logical(_) => both(binary.lhs(), binary.rhs()),
                BinaryOp::Comma => self.key_at(binary.rhs(), depth + 1),
                _ => self.primitive_at(expression, depth).map(|deps| vec![deps]),
            },
            Expression::Conditional(conditional) => {
                both(conditional.if_true(), conditional.if_false())
            }
            Expression::Parenthesized(inner) => self.key_at(inner.expression(), depth + 1),
            Expression::Assign(assign) if assign.op() == AssignOp::Assign => {
                self.key_at(assign.rhs(), depth + 1)
            }
            Expression::Literal(Literal::String(sym)) => {
                (!dangerous_key(&self.text(*sym), self.feature)).then(|| vec![Vec::new()])
            }
            Expression::TemplateLiteral(template) => {
                self.template_key(template, depth).map(|deps| vec![deps])
            }
            // typeof gives one of eight fixed type names.
            Expression::Unary(unary) if unary.op() == UnaryOp::TypeOf => Some(vec![Vec::new()]),
            _ => self.primitive_at(expression, depth).map(|deps| vec![deps]),
        }
    }

    fn template_key(&self, template: &TemplateLiteral, depth: usize) -> Option<Deps> {
        let mut first = None;
        for element in template.elements() {
            match element {
                TemplateElement::String(sym) if self.text(*sym).is_empty() => {}
                element => {
                    first = Some(element);
                    break;
                }
            }
        }
        match first {
            None => Some(Vec::new()),
            Some(TemplateElement::String(sym)) => {
                let text = self.text(*sym);
                if template.elements().len() == 1 {
                    (!dangerous_key(&text, self.feature)).then(Vec::new)
                } else {
                    safe_prefix(&text, self.feature).then(Vec::new)
                }
            }
            Some(TemplateElement::Expr(expression)) => self.primitive_at(expression, depth + 1),
        }
    }

    /// The constant text a string concatenation must start with.
    fn literal_prefix(&self, expression: &Expression, depth: usize) -> Option<Cow<'i, str>> {
        if depth > DEPTH {
            return None;
        }
        match expression {
            Expression::Literal(Literal::String(sym)) => Some(self.text(*sym)),
            Expression::Parenthesized(inner) => self.literal_prefix(inner.expression(), depth + 1),
            Expression::Binary(binary) if binary.op() == BinaryOp::Arithmetic(ArithmeticOp::Add) => {
                self.literal_prefix(binary.lhs(), depth + 1)
            }
            Expression::TemplateLiteral(template) => match template.elements().first() {
                Some(TemplateElement::String(sym)) => Some(self.text(*sym)),
                _ => None,
            },
            _ => None,
        }
    }

    fn check_key(&mut self, expression: &Expression, mode: Mode) -> ControlFlow<()> {
        let text = || {
            use boa_interner::ToInternedString;
            expression.to_interned_string(self.interner)
        };
        match self.key(expression) {
            None => {
                if self.collect_all {
                    self.example(text());
                }
                self.reason(computed(mode))
            }
            Some(alternatives) => {
                if !alternatives.iter().any(Vec::is_empty) {
                    let text = if self.collect_all { text() } else { String::new() };
                    self.keys.push((alternatives, mode, text));
                }
                ControlFlow::Continue(())
            }
        }
    }

    fn example(&mut self, text: String) {
        if self.examples.len() < 16 && !self.examples.contains(&text) {
            self.examples.push(text);
        }
    }

    /// The key argument of `Reflect.get(target, key)` and similar calls.
    fn check_key_argument(&mut self, arguments: &[Expression], index: usize) -> ControlFlow<()> {
        if arguments.iter().take(index + 1).any(|argument| matches!(argument, Expression::Spread(_))) {
            return self.reason(Reason::ComputedRead);
        }
        match arguments.get(index) {
            Some(key) => self.check_key(key, Mode::Read),
            None => ControlFlow::Continue(()),
        }
    }

    /// `JSON.stringify(value, replacer)`: a property list reads any property
    /// it names, including non-enumerable ones, and passes the values to
    /// `toJSON` hooks; only a literal list of harmless constants is allowed.
    fn check_stringify(&mut self, arguments: &[Expression]) -> ControlFlow<()> {
        if arguments.iter().take(2).any(|argument| matches!(argument, Expression::Spread(_))) {
            return self.reason(Reason::Reflection("JSON.stringify property list"));
        }
        let Some(replacer) = arguments.get(1) else {
            return ControlFlow::Continue(());
        };
        let replacer = strip(replacer);
        let harmless = match replacer {
            Expression::Literal(Literal::Null | Literal::Undefined) => true,
            Expression::FunctionExpression(_)
            | Expression::ArrowFunction(_)
            | Expression::AsyncArrowFunction(_)
            | Expression::AsyncFunctionExpression(_)
            | Expression::GeneratorExpression(_)
            | Expression::AsyncGeneratorExpression(_) => true,
            Expression::ArrayLiteral(list) => list.as_ref().iter().all(|element| match element {
                Some(Expression::Literal(Literal::String(sym))) => !dangerous_key(&self.text(*sym), self.feature),
                Some(Expression::Literal(Literal::Num(_) | Literal::Int(_))) => true,
                _ => false,
            }),
            _ => false,
        };
        if harmless {
            ControlFlow::Continue(())
        } else {
            self.reason(Reason::Reflection("JSON.stringify property list"))
        }
    }

    /// A constant property name of an access field.
    fn constant_field(&self, field: &PropertyAccessField) -> Option<Sym> {
        match field {
            PropertyAccessField::Const(sym) => Some(*sym),
            PropertyAccessField::Expr(expression) => constant_string(expression),
        }
    }

    fn field(&mut self, field: &PropertyAccessField, mode: Mode, usage: Use) -> ControlFlow<()> {
        match self.constant_field(field) {
            Some(sym) => self.name(sym, usage),
            None => {
                let PropertyAccessField::Expr(key) = field else { unreachable!() };
                try_break!(self.check_key(key, mode));
                self.visit_expression(key)
            }
        }
    }

    fn access(&mut self, access: &PropertyAccess, mode: Mode, usage: Use) -> ControlFlow<()> {
        match access {
            PropertyAccess::Simple(simple) => {
                if self.is_reflect(simple.target()) {
                    if let Some(method) = self.constant_field(simple.field()) {
                        return self.reflect_method(method);
                    }
                }
                try_break!(self.visit_expression(simple.target()));
                self.field(simple.field(), mode, usage)
            }
            PropertyAccess::Super(access) => self.field(access.field(), mode, usage),
            PropertyAccess::Private(access) => self.visit_expression(access.target()),
        }
    }

    fn is_reflect(&self, expression: &Expression) -> bool {
        matches!(strip(expression), Expression::Identifier(identifier)
            if self.class(identifier.sym()) == Class::Reflect)
    }

    /// `Reflect.method` other than as the callee of a call: only the methods
    /// that read a property by key are dangerous as values.
    fn reflect_method(&mut self, method: Sym) -> ControlFlow<()> {
        try_break!(self.name(method, Use::Callee));
        match &*self.text(method) {
            "get" | "getOwnPropertyDescriptor" => self.reason(Reason::Reflection("Reflect.get")),
            _ => ControlFlow::Continue(()),
        }
    }

    fn iterable_initializer(&mut self, initializer: &IterableLoopInitializer) -> ControlFlow<()> {
        match initializer {
            IterableLoopInitializer::Identifier(identifier) => {
                self.write(identifier.sym(), None);
                self.visit_identifier(identifier)
            }
            IterableLoopInitializer::Access(access) => self.access(access, Mode::Write, Use::Value),
            IterableLoopInitializer::AnnexBCall(expression) => self.visit_expression(expression),
            IterableLoopInitializer::Var(variable) => {
                let scope = self.function_scope();
                self.write_unsafe_names(variable, Some(scope));
                self.visit_variable(variable)
            }
            IterableLoopInitializer::Let(binding)
            | IterableLoopInitializer::Const(binding)
            | IterableLoopInitializer::Using(binding)
            | IterableLoopInitializer::AwaitUsing(binding) => {
                self.write_unsafe_names(binding, Some(self.current));
                self.visit_binding(binding)
            }
            IterableLoopInitializer::Pattern(pattern) => {
                self.write_unsafe_names(pattern, None);
                self.visit_pattern(pattern)
            }
        }
    }

    fn variable(&mut self, variable: &Variable, scope: usize, primitive_init: bool) -> ControlFlow<()> {
        match variable.binding() {
            Binding::Identifier(identifier) if primitive_init => {
                self.declare(scope, identifier.sym());
                if let Some(init) = variable.init() {
                    let deps = self.primitive(init);
                    self.write(identifier.sym(), deps);
                }
            }
            Binding::Identifier(identifier) => self.unsafe_binding(scope, identifier.sym()),
            Binding::Pattern(pattern) => self.write_unsafe_names(pattern, Some(scope)),
        }
        self.visit_variable(variable)
    }

    /// A function's own scope: its parameters, its body, and for a named
    /// function expression its own name.
    fn function(
        &mut self,
        own_name: Option<Identifier>,
        parameters: &FormalParameterList,
        body: &FunctionBody,
    ) -> ControlFlow<()> {
        let parent = self.push_scope();
        self.functions.push(self.current);
        let result = (|| {
            if let Some(name) = own_name {
                self.unsafe_binding(self.current, name.sym());
                try_break!(self.visit_identifier(&name));
            }
            try_break!(self.visit_formal_parameter_list(parameters));
            self.visit_function_body(body)
        })();
        self.functions.pop();
        self.current = parent;
        result
    }

    /// A declared function's name is a binding of the enclosing scope and,
    /// in a block, also of the function's (Annex B.3.2).
    fn declared_function(
        &mut self,
        name: Identifier,
        parameters: &FormalParameterList,
        body: &FunctionBody,
    ) -> ControlFlow<()> {
        self.unsafe_binding(self.current, name.sym());
        self.unsafe_binding(self.function_scope(), name.sym());
        try_break!(self.visit_identifier(&name));
        self.function(None, parameters, body)
    }

    fn class_body(
        &mut self,
        name: Option<Identifier>,
        heritage: Option<&Expression>,
        constructor: Option<&FunctionExpression>,
        elements: &[ClassElement],
    ) -> ControlFlow<()> {
        let parent = self.push_scope();
        let result = (|| {
            if let Some(name) = name {
                self.unsafe_binding(self.current, name.sym());
                try_break!(self.visit_identifier(&name));
            }
            if let Some(heritage) = heritage {
                try_break!(self.visit_expression(heritage));
            }
            if let Some(constructor) = constructor {
                try_break!(self.visit_function_expression(constructor));
            }
            for element in elements {
                try_break!(self.visit_class_element(element));
            }
            ControlFlow::Continue(())
        })();
        self.current = parent;
        result
    }

    fn scoped(&mut self, body: impl FnOnce(&mut Self) -> ControlFlow<()>) -> ControlFlow<()> {
        let parent = self.push_scope();
        let result = body(self);
        self.current = parent;
        result
    }

    /// The binding `sym` refers to from `scope`, if declared.
    fn binding(&self, sym: Sym, mut scope: usize) -> Option<BindingId> {
        loop {
            if self.declared.contains(&(scope, sym)) {
                return Some((scope, sym));
            }
            if scope == 0 {
                return None;
            }
            scope = self.parents[scope];
        }
    }

    /// The bindings of `deps`; `None` if one is undeclared (a global object
    /// property) or `arguments`.
    fn bindings(&self, deps: &Deps) -> Option<Vec<BindingId>> {
        deps.iter()
            .map(|(sym, scope)| {
                if Some(*sym) == self.arguments {
                    None
                } else {
                    self.binding(*sym, *scope)
                }
            })
            .collect()
    }

    /// Decide the pending keys: a binding holds only non-string primitives
    /// unless its declaration or some write may store something else
    /// (greatest fixpoint over bindings).
    fn finish(&mut self) {
        let mut unsafe_bindings: HashSet<BindingId> = self.unsafe_bindings.drain(..).collect();
        let mut pending = Vec::new();
        for (sym, scope, deps) in std::mem::take(&mut self.writes) {
            // A write to an undeclared name changes a global object property,
            // which no harmless key reads.
            let Some(target) = self.binding(sym, scope) else { continue };
            match deps.and_then(|deps| self.bindings(&deps)) {
                Some(deps) => pending.push((target, deps)),
                None => {
                    unsafe_bindings.insert(target);
                }
            }
        }
        loop {
            let mut changed = false;
            for (target, deps) in &pending {
                if !unsafe_bindings.contains(target)
                    && deps.iter().any(|dep| unsafe_bindings.contains(dep))
                {
                    unsafe_bindings.insert(*target);
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        for (alternatives, mode, text) in std::mem::take(&mut self.keys) {
            let harmless = alternatives.iter().any(|deps| {
                self.bindings(deps)
                    .is_some_and(|deps| deps.iter().all(|dep| !unsafe_bindings.contains(dep)))
            });
            if !harmless {
                if self.collect_all {
                    self.example(text);
                }
                let _ = self.reason(computed(mode));
            }
        }
    }
}

fn computed(mode: Mode) -> Reason {
    match mode {
        Mode::Read => Reason::ComputedRead,
        Mode::Write => Reason::ComputedWrite,
    }
}

fn strip(mut expression: &Expression) -> &Expression {
    while let Expression::Parenthesized(inner) = expression {
        expression = inner.expression();
    }
    expression
}

/// The text of a constant string key: `"name"` or `` `name` ``.
fn constant_string(expression: &Expression) -> Option<Sym> {
    match strip(expression) {
        Expression::Literal(Literal::String(sym)) => Some(*sym),
        Expression::TemplateLiteral(template) => match template.elements() {
            [TemplateElement::String(sym)] => Some(*sym),
            _ => None,
        },
        _ => None,
    }
}

/// `target.name` with a constant name, as `(target, name)`.
fn static_member(expression: &Expression) -> Option<(&Expression, Sym)> {
    let Expression::PropertyAccess(PropertyAccess::Simple(access)) = strip(expression) else {
        return None;
    };
    let name = match access.field() {
        PropertyAccessField::Const(sym) => *sym,
        PropertyAccessField::Expr(expression) => constant_string(expression)?,
    };
    Some((access.target(), name))
}

impl<'ast> Visitor<'ast> for Analyzer<'_> {
    type BreakTy = ();

    fn visit_reg_exp_literal(&mut self, _: &'ast RegExpLiteral) -> ControlFlow<()> {
        if self.feature.literal() {
            return self.reason(Reason::Literal);
        }
        ControlFlow::Continue(())
    }

    fn visit_identifier(&mut self, identifier: &'ast Identifier) -> ControlFlow<()> {
        match self.class(identifier.sym()) {
            Class::Trigger(name) => self.reason(Reason::Name(name)),
            Class::Reflect => self.reason(Reason::Reflection("Reflect")),
            _ => ControlFlow::Continue(()),
        }
    }

    fn visit_literal(&mut self, literal: &'ast Literal) -> ControlFlow<()> {
        match literal {
            Literal::String(sym) => self.string(*sym),
            _ => ControlFlow::Continue(()),
        }
    }

    fn visit_template_literal(&mut self, template: &'ast TemplateLiteral) -> ControlFlow<()> {
        for element in template.elements() {
            match element {
                TemplateElement::String(sym) => try_break!(self.string(*sym)),
                TemplateElement::Expr(expression) => try_break!(self.visit_expression(expression)),
            }
        }
        ControlFlow::Continue(())
    }

    fn visit_tagged_template(&mut self, template: &'ast TaggedTemplate) -> ControlFlow<()> {
        try_break!(self.visit_expression(template.tag()));
        for sym in template.raws().iter().chain(template.cookeds().iter().flatten()) {
            try_break!(self.string(*sym));
        }
        for expression in template.exprs() {
            try_break!(self.visit_expression(expression));
        }
        ControlFlow::Continue(())
    }

    fn visit_property_access(&mut self, access: &'ast PropertyAccess) -> ControlFlow<()> {
        self.access(access, Mode::Read, Use::Value)
    }

    fn visit_property_name(&mut self, name: &'ast PropertyName) -> ControlFlow<()> {
        // Object literal and class member names define properties.
        match name {
            PropertyName::Literal(sym) => self.name(*sym, Use::Definition),
            PropertyName::Computed(expression) => self.visit_expression(expression),
        }
    }

    fn visit_call(&mut self, call: &'ast Call) -> ControlFlow<()> {
        let arguments = call.args();
        // `target.method(...)` or `super.method(...)` with a constant name.
        let member = match strip(call.function()) {
            Expression::PropertyAccess(PropertyAccess::Simple(access)) => self
                .constant_field(access.field())
                .map(|method| (Some(access.target()), method)),
            Expression::PropertyAccess(PropertyAccess::Super(access)) => {
                self.constant_field(access.field()).map(|method| (None, method))
            }
            _ => None,
        };
        let Some((target, method)) = member else {
            try_break!(self.visit_expression(call.function()));
            for argument in arguments {
                try_break!(self.visit_expression(argument));
            }
            return ControlFlow::Continue(());
        };
        let reflect = target.is_some_and(|target| self.is_reflect(target));
        // Reflect.m(...) is the one permitted use of Reflect; its target
        // is not visited as a value.
        if let Some(target) = target.filter(|_| !reflect) {
            try_break!(self.visit_expression(target));
        }
        try_break!(self.name(method, Use::Callee));
        match self.class(method) {
            Class::GetOwnPropertyDescriptor => try_break!(self.check_key_argument(arguments, 1)),
            Class::Stringify => try_break!(self.check_stringify(arguments)),
            _ => {}
        }
        let text = self.text(method);
        if reflect && text == "get" {
            try_break!(self.check_key_argument(arguments, 1));
        }
        if !reflect
            && matches!(&*text, "call" | "apply" | "bind")
            && target
                .and_then(static_member)
                .is_some_and(|(_, name)| self.class(name) == Class::Constructor)
        {
            try_break!(self.reason(Reason::DynamicCode("call of a constructor property")));
        }
        for argument in arguments {
            try_break!(self.visit_expression(argument));
        }
        ControlFlow::Continue(())
    }

    fn visit_optional(&mut self, optional: &'ast Optional) -> ControlFlow<()> {
        try_break!(self.visit_expression(optional.target()));
        let chain = optional.chain();
        for (index, operation) in chain.iter().enumerate() {
            match operation.kind() {
                OptionalOperationKind::SimplePropertyAccess { field } => {
                    let called = matches!(
                        chain.get(index + 1).map(|next| next.kind()),
                        Some(OptionalOperationKind::Call { .. })
                    );
                    if let Some(sym) = self.constant_field(field) {
                        // Reflective calls are not recognized inside chains.
                        match self.class(sym) {
                            Class::Constructor if called => {
                                try_break!(self.name(sym, Use::Callee))
                            }
                            Class::Constructor => {}
                            _ => try_break!(self.name(sym, Use::Value)),
                        }
                    } else {
                        try_break!(self.field(field, Mode::Read, Use::Value));
                    }
                }
                OptionalOperationKind::PrivatePropertyAccess { .. } => {}
                OptionalOperationKind::Call { args } => {
                    for argument in args {
                        try_break!(self.visit_expression(argument));
                    }
                }
            }
        }
        ControlFlow::Continue(())
    }

    fn visit_import_call(&mut self, call: &'ast ImportCall) -> ControlFlow<()> {
        try_break!(self.reason(Reason::DynamicCode("import()")));
        call.visit_with(self)
    }

    fn visit_assign(&mut self, assign: &'ast Assign) -> ControlFlow<()> {
        match assign.lhs() {
            AssignTarget::Identifier(identifier) => {
                try_break!(self.visit_identifier(identifier));
                let deps = match assign.op() {
                    AssignOp::Assign => self.primitive(assign.rhs()),
                    AssignOp::Add | AssignOp::BoolAnd | AssignOp::BoolOr | AssignOp::Coalesce => {
                        self.primitive(assign.rhs()).map(|mut deps| {
                            deps.push((identifier.sym(), self.current));
                            deps
                        })
                    }
                    // The other compound operators give a Number or BigInt.
                    _ => Some(Vec::new()),
                };
                self.write(identifier.sym(), deps);
            }
            AssignTarget::Access(access) => {
                let mode = if assign.op() == AssignOp::Assign { Mode::Write } else { Mode::Read };
                try_break!(self.access(access, mode, Use::Value));
            }
            AssignTarget::Pattern(pattern) => {
                self.write_unsafe_names(pattern, None);
                try_break!(self.visit_pattern(pattern));
            }
            AssignTarget::AnnexBCall(expression) => try_break!(self.visit_expression(expression)),
        }
        self.visit_expression(assign.rhs())
    }

    fn visit_update(&mut self, update: &'ast Update) -> ControlFlow<()> {
        // ++ and -- store a Number or BigInt; on a property they also read.
        match update.target() {
            UpdateTarget::Identifier(identifier) => self.visit_identifier(identifier),
            UpdateTarget::PropertyAccess(access) => self.access(access, Mode::Read, Use::Value),
            UpdateTarget::AnnexBCall(expression) => self.visit_expression(expression),
        }
    }

    fn visit_unary(&mut self, unary: &'ast Unary) -> ControlFlow<()> {
        if unary.op() == UnaryOp::Delete {
            if let Expression::PropertyAccess(access) = strip(unary.target()) {
                return self.access(access, Mode::Write, Use::Value);
            }
        }
        unary.visit_with(self)
    }

    fn visit_statement(&mut self, statement: &'ast Statement) -> ControlFlow<()> {
        if let Statement::With(_) = statement {
            try_break!(self.reason(Reason::DynamicCode("with")));
        }
        statement.visit_with(self)
    }

    fn visit_object_pattern_element(
        &mut self,
        element: &'ast ObjectPatternElement,
    ) -> ControlFlow<()> {
        // A destructuring key reads the property it names.
        let key = |this: &mut Self, name: &PropertyName| match name {
            PropertyName::Literal(sym) => this.name(*sym, Use::Value),
            PropertyName::Computed(expression) => match constant_string(expression) {
                Some(sym) => this.name(sym, Use::Value),
                None => {
                    try_break!(this.check_key(expression, Mode::Read));
                    this.visit_expression(expression)
                }
            },
        };
        match element {
            ObjectPatternElement::SingleName { name, ident, default_init } => {
                try_break!(key(self, name));
                try_break!(self.visit_identifier(ident));
                if let Some(init) = default_init {
                    try_break!(self.visit_expression(init));
                }
                ControlFlow::Continue(())
            }
            ObjectPatternElement::RestProperty { ident } => self.visit_identifier(ident),
            ObjectPatternElement::AssignmentPropertyAccess { name, access, default_init } => {
                try_break!(key(self, name));
                try_break!(self.access(access, Mode::Write, Use::Value));
                if let Some(init) = default_init {
                    try_break!(self.visit_expression(init));
                }
                ControlFlow::Continue(())
            }
            ObjectPatternElement::AssignmentRestPropertyAccess { access } => {
                self.access(access, Mode::Write, Use::Value)
            }
            ObjectPatternElement::Pattern { name, pattern, default_init } => {
                try_break!(key(self, name));
                try_break!(self.visit_pattern(pattern));
                if let Some(init) = default_init {
                    try_break!(self.visit_expression(init));
                }
                ControlFlow::Continue(())
            }
        }
    }

    fn visit_array_pattern_element(&mut self, element: &'ast ArrayPatternElement) -> ControlFlow<()> {
        match element {
            ArrayPatternElement::PropertyAccess { access, default_init } => {
                try_break!(self.access(access, Mode::Write, Use::Value));
                if let Some(init) = default_init {
                    try_break!(self.visit_expression(init));
                }
                ControlFlow::Continue(())
            }
            ArrayPatternElement::PropertyAccessRest { access } => {
                self.access(access, Mode::Write, Use::Value)
            }
            element => element.visit_with(self),
        }
    }

    fn visit_var_declaration(&mut self, declaration: &'ast VarDeclaration) -> ControlFlow<()> {
        // A script-level var is a property of the global object, which bulk
        // writes such as Object.assign(globalThis, data) can change.
        let scope = self.function_scope();
        for variable in declaration.0.as_ref() {
            try_break!(self.variable(variable, scope, scope != 0));
        }
        ControlFlow::Continue(())
    }

    fn visit_lexical_declaration(&mut self, declaration: &'ast LexicalDeclaration) -> ControlFlow<()> {
        let primitive = matches!(declaration, LexicalDeclaration::Const(_) | LexicalDeclaration::Let(_));
        for variable in declaration.variable_list().as_ref() {
            try_break!(self.variable(variable, self.current, primitive));
        }
        ControlFlow::Continue(())
    }

    fn visit_formal_parameter_list(&mut self, parameters: &'ast FormalParameterList) -> ControlFlow<()> {
        self.write_unsafe_names(parameters, Some(self.current));
        parameters.visit_with(self)
    }

    fn visit_catch(&mut self, catch: &'ast Catch) -> ControlFlow<()> {
        self.scoped(|this| {
            if let Some(parameter) = catch.parameter() {
                this.write_unsafe_names(parameter, Some(this.current));
                try_break!(this.visit_binding(parameter));
            }
            this.visit_block(catch.block())
        })
    }

    fn visit_block(&mut self, block: &'ast Block) -> ControlFlow<()> {
        self.scoped(|this| block.visit_with(this))
    }

    fn visit_switch(&mut self, switch: &'ast Switch) -> ControlFlow<()> {
        try_break!(self.visit_expression(switch.val()));
        self.scoped(|this| {
            for case in switch.cases() {
                try_break!(this.visit_case(case));
            }
            ControlFlow::Continue(())
        })
    }

    fn visit_for_loop(&mut self, for_loop: &'ast ForLoop) -> ControlFlow<()> {
        self.scoped(|this| for_loop.visit_with(this))
    }

    fn visit_for_in_loop(&mut self, for_in: &'ast ForInLoop) -> ControlFlow<()> {
        self.scoped(|this| {
            try_break!(this.iterable_initializer(for_in.initializer()));
            try_break!(this.visit_expression(for_in.target()));
            this.visit_statement(for_in.body())
        })
    }

    fn visit_for_of_loop(&mut self, for_of: &'ast ForOfLoop) -> ControlFlow<()> {
        self.scoped(|this| {
            try_break!(this.iterable_initializer(for_of.initializer()));
            try_break!(this.visit_expression(for_of.iterable()));
            this.visit_statement(for_of.body())
        })
    }

    fn visit_function_declaration(&mut self, f: &'ast FunctionDeclaration) -> ControlFlow<()> {
        self.declared_function(f.name(), f.parameters(), f.body())
    }

    fn visit_generator_declaration(&mut self, f: &'ast GeneratorDeclaration) -> ControlFlow<()> {
        self.declared_function(f.name(), f.parameters(), f.body())
    }

    fn visit_async_function_declaration(
        &mut self,
        f: &'ast AsyncFunctionDeclaration,
    ) -> ControlFlow<()> {
        self.declared_function(f.name(), f.parameters(), f.body())
    }

    fn visit_async_generator_declaration(
        &mut self,
        f: &'ast AsyncGeneratorDeclaration,
    ) -> ControlFlow<()> {
        self.declared_function(f.name(), f.parameters(), f.body())
    }

    fn visit_function_expression(&mut self, f: &'ast FunctionExpression) -> ControlFlow<()> {
        let name = f.name().filter(|_| f.has_binding_identifier());
        self.function(name, f.parameters(), f.body())
    }

    fn visit_generator_expression(&mut self, f: &'ast GeneratorExpression) -> ControlFlow<()> {
        let name = f.name().filter(|_| f.has_binding_identifier());
        self.function(name, f.parameters(), f.body())
    }

    fn visit_async_function_expression(
        &mut self,
        f: &'ast AsyncFunctionExpression,
    ) -> ControlFlow<()> {
        let name = f.name().filter(|_| f.has_binding_identifier());
        self.function(name, f.parameters(), f.body())
    }

    fn visit_async_generator_expression(
        &mut self,
        f: &'ast AsyncGeneratorExpression,
    ) -> ControlFlow<()> {
        let name = f.name().filter(|_| f.has_binding_identifier());
        self.function(name, f.parameters(), f.body())
    }

    fn visit_arrow_function(&mut self, f: &'ast ArrowFunction) -> ControlFlow<()> {
        self.function(None, f.parameters(), f.body())
    }

    fn visit_async_arrow_function(&mut self, f: &'ast AsyncArrowFunction) -> ControlFlow<()> {
        self.function(None, f.parameters(), f.body())
    }

    fn visit_object_method_definition(&mut self, m: &'ast ObjectMethodDefinition) -> ControlFlow<()> {
        try_break!(self.visit_property_name(m.name()));
        self.function(None, m.parameters(), m.body())
    }

    fn visit_class_declaration(&mut self, class: &'ast ClassDeclaration) -> ControlFlow<()> {
        self.unsafe_binding(self.current, class.name().sym());
        self.class_body(Some(class.name()), class.super_ref(), class.constructor(), class.elements())
    }

    fn visit_class_expression(&mut self, class: &'ast ClassExpression) -> ControlFlow<()> {
        self.class_body(class.name(), class.super_ref(), class.constructor(), class.elements())
    }

    fn visit_class_element(&mut self, element: &'ast ClassElement) -> ControlFlow<()> {
        match element {
            ClassElement::MethodDefinition(method) => {
                if let ClassElementName::PropertyName(name) = method.name() {
                    try_break!(self.visit_property_name(name));
                }
                self.function(None, method.parameters(), method.body())
            }
            ClassElement::StaticBlock(block) => self.scoped(|this| {
                this.functions.push(this.current);
                let result = this.visit_function_body(block.statements());
                this.functions.pop();
                result
            }),
            element => element.visit_with(self),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use boa_parser::{Parser, Source};

    fn parse(sources: &[&str]) -> (Vec<Script>, Interner) {
        let mut interner = Interner::default();
        let scripts = sources
            .iter()
            .map(|source| {
                Parser::new(Source::from_bytes(source))
                    .parse_script(&boa_ast::scope::Scope::default(), &mut interner)
                    .unwrap_or_else(|error| panic!("{source}: {error}"))
            })
            .collect();
        (scripts, interner)
    }

    fn reasons(source: &str) -> Vec<Reason> {
        feature_reasons(source, Feature::RegExp)
    }

    fn feature_reasons(source: &str, feature: Feature) -> Vec<Reason> {
        let (scripts, interner) = parse(&[source]);
        let scripts: Vec<&Script> = scripts.iter().collect();
        let all = analyze(&scripts, &interner, feature).reasons;
        // Both frontends must make the same inclusion decision on these
        // semantic fixtures; reason text remains independently checked below.
        let arena = oxc_allocator::Allocator::default();
        let parsed = oxc_parser::Parser::new(&arena, source, oxc_span::SourceType::script())
            .with_options(crate::early_errors::options(Default::default())).parse();
        assert!(parsed.diagnostics.is_empty(), "{source}: {:?}", parsed.diagnostics);
        let checked = crate::early_errors::semantics(Default::default()).build(&parsed.program);
        assert!(checked.diagnostics.is_empty(), "{source}: {:?}", checked.diagnostics);
        let index = match feature { Feature::RegExp => 0, Feature::Normalizer => 1, Feature::Temporal => 2, Feature::Intl => 3 };
        let native = oxc_features(&parsed.program, checked.semantic.scoping(), [false; 4]);
        assert_eq!(native[index], !all.is_empty(), "oxc inclusion: {source}");
        assert_eq!(may_use(&scripts, &interner, feature), !all.is_empty(), "{source}");
        all
    }

    #[track_caller]
    fn omitted(source: &str) {
        let found = reasons(source);
        assert!(found.is_empty(), "expected no RegExp use in {source:?}, found {found:?}");
    }

    #[track_caller]
    fn included(source: &str, reason: Reason) {
        let found = reasons(source);
        assert!(found.contains(&reason), "expected {reason:?} in {source:?}, found {found:?}");
    }

    #[test]
    fn ordinary_programs_cannot_reach_regexp() {
        omitted("print(1 + 2);");
        omitted("function f(a, b) { return a.x + b.y; } print(f({x: 1}, {y: 2}));");
        omitted("var o = { a: 1, b: [1, 2], c: function () { return this.a; } }; o.c();");
        omitted("class A extends Object { constructor() { super(); this.x = 1; } get y() { return 2; } }");
        omitted("'a,b'.split(','); 'abc'.replace('a', 'b'); 'abc'.replaceAll('b', 'c');");
        omitted("'abc'.indexOf('b'); 'abc'.includes('b'); 'abc'.startsWith('a');");
        omitted("try { throw new Error('x'); } catch (e) { print(e.message); }");
        omitted("x.constructor === Object; print(this.constructor.name);");
        omitted("label: for (;;) { break label; }");
        omitted("'use strict'; async function f() { await 1; } function* g() { yield 1; }");
        omitted("Object.assign(globalThis, JSON.parse('{\"Symbol\": {\"iterator\": \"mat\"}}'));");
    }

    #[test]
    fn regexp_entry_points_are_triggers() {
        // RegExp objects come from literals, the constructor, and String's
        // match, matchAll and search with a non-RegExp argument.
        included("/x/;", Reason::Literal);
        included("var f = () => /a+/g.test('aa');", Reason::Literal);
        included("new RegExp('x');", Reason::Name("RegExp"));
        included("RegExp('x');", Reason::Name("RegExp"));
        included("globalThis.RegExp;", Reason::Name("RegExp"));
        included("globalThis['RegExp'];", Reason::Name("RegExp"));
        included("globalThis[`RegExp`];", Reason::Name("RegExp"));
        included("'abc'.match('b');", Reason::Name("match"));
        included("s.matchAll(t);", Reason::Name("matchAll"));
        included("s.search(t);", Reason::Name("search"));
        included("s?.search(t);", Reason::Name("search"));
        included("String.prototype['match'].call(s);", Reason::Name("match"));
        included("var { match } = String.prototype;", Reason::Name("match"));
        included("var { search: find } = '';", Reason::Name("search"));
        included("({ match: 1 });", Reason::Name("match"));
        included("class A { matchAll() {} }", Reason::Name("matchAll"));
        included("var name = 'match';", Reason::Name("match"));
        included("var name = `search`;", Reason::Name("search"));
        included("String.raw`match`;", Reason::Name("match"));
        included("Symbol.match;", Reason::Name("match"));
        included("var match = 1;", Reason::Name("match"));
    }

    #[test]
    fn harmless_keys_are_allowed() {
        omitted("a[0]; a[1.5]; a[-1]; a[true]; a[null]; a[void 0]; a[1n];");
        omitted("a['x']; a[`y`]; a['on' + name]; a[`key:${name}`]; a[typeof x];");
        omitted("function f(a, i, j, w) { return a[i + j * w] + a[i * 2] + a[i | 0] + a[i >>> 0] + a[-i] + a[i % 3]; }");
        omitted("function f(a, n) { return a[n - 1] + a[a.length - 1] + a[n + 1] + a[1 + n] + a['' + 1]; }");
        omitted("function f(a, k) { return a[k++] + a[--k] + a[k < 1] + a[!k] + a[k in a]; }");
        omitted("function f(a, k) { return a[k ? 1 : 2] + a[(k, 3)] + a[k && 4]; }");
        omitted("function f(a) { for (var i = 0; i < a.length; i++) a[i] = a[i] + 1; }");
        omitted("function f(a) { for (let i = 0; i < a.length; i++) { a[i] += 1; a[i]++; } }");
        omitted("function f(a) { var i = 0, n = a.length; while (i < n) { a[i]; i += 2; } }");
        omitted("function f(a) { var i; for (i = a.length - 1; i >= 0; i--) a[i]; }");
        omitted("function f(a) { var i = 0; var j = i + 1; return a[j]; }");
        omitted("function f(a) { var i = 0, j = 1; return a[i += j]; }");
        omitted("function f(a) { var i = 0; return a[`${i}x`]; }");
        omitted("function f(a) { var i = 0; function g() { i = i * 2; } g(); return a[i]; }");
        omitted("let i = 0; for (; i < 3; i++) a[i]; function f() { return a[i]; }");
        omitted("function f() { return a[k]; } const k = 2;");
        omitted("function f() { return arguments[0] + arguments[1]; }");
        omitted("function f(o) { return Object.getOwnPropertyDescriptor(o, 'x'); }");
        omitted("function f(o, i) { return Object.getOwnPropertyDescriptor(o, i * 1); }");
        omitted("Reflect.get(o, 'x'); Reflect.get(o, 0); Reflect.apply(f, null, []);");
        omitted("Reflect.construct(F, []); Reflect.defineProperty(o, 'x', {}); Reflect.has(o, k);");
        // The Test262 bootstrap passes Reflect.apply on.
        omitted("(function (apply) { apply(f, null, []); })(Reflect.apply);");
        omitted("JSON.stringify(x); JSON.stringify(x, null, 2); JSON.stringify(x, ['a', 1]);");
        omitted("JSON.stringify(x, function (k, v) { return v; }); JSON.stringify(x, (k, v) => v);");
        // Definitions with computed keys only create properties.
        omitted("var o = { [k]: 1, [k + 'x']() {} }; class A { [k]() {} static [k] = 1; }");
        omitted("class A { [Symbol.iterator]() {} }");
    }

    #[test]
    fn unprovable_keys_are_triggers() {
        included("function f(o, k) { return o[k]; }", Reason::ComputedRead);
        included("function f(o, k) { o[k] = 1; }", Reason::ComputedWrite);
        included("function f(o, k) { delete o[k]; }", Reason::ComputedWrite);
        included("function f(o, k) { o[k]++; }", Reason::ComputedRead);
        included("function f(o, k) { o[k] += 1; }", Reason::ComputedRead);
        included("function f(o, k) { o[k](); }", Reason::ComputedRead);
        included("''['mat' + 'ch'];", Reason::ComputedRead);
        included("function f(a) { return ''['m' + a]; }", Reason::ComputedRead);
        included("function f(a) { return ''[a + 'h']; }", Reason::ComputedRead);
        included("function f(a) { return ''['_' + a]; }", Reason::ComputedRead);
        included("function f(a) { return ''[`${a}`]; }", Reason::ComputedRead);
        included("function f(o) { return o[o.k]; }", Reason::ComputedRead);
        included("function f(o) { return o[g()]; }", Reason::ComputedRead);
        included("function f(o) { return o[String.raw`ma${''}tch`]; }", Reason::ComputedRead);
        included("function f(o) { return o[{ toString() { return 'x'; } }]; }", Reason::ComputedRead);
        included("class A extends B { f(k) { return super[k]; } }", Reason::ComputedRead);
        included("function f(o, k) { return o?.[k]; }", Reason::ComputedRead);
        included("function f(o, k) { var { [k]: v } = o; }", Reason::ComputedRead);
        included("function f(o, k) { var v; ({ [k]: v } = o); }", Reason::ComputedRead);
        included("function f(o, k, v) { [o[k]] = v; }", Reason::ComputedWrite);
        included("function f(o, k) { for (o[k] of []); }", Reason::ComputedWrite);
        included("for (var k in o) o[k];", Reason::ComputedRead);
        included("function f(k) { return ''[arguments[0]]; }", Reason::ComputedRead);
        included("var g = { get x() { return ''['ma' + 'tch']; } };", Reason::ComputedRead);
    }

    #[test]
    fn primitive_bindings_are_resolved_lexically() {
        // A script-level var is a global object property.
        included("var i = 0; a[i];", Reason::ComputedRead);
        // An undeclared name is a global object property.
        included("function f() { return a[i]; }", Reason::ComputedRead);
        included("{ let i = 0; } a[i];", Reason::ComputedRead);
        // Other bindings of the same name do not matter.
        omitted("function f(a) { for (var i = 0; i < 3; i++) a[i]; } function g(i) { var j = i; }");
        omitted("function f(a) { let i = 0; { let i = 'x'; } try {} catch (i) {} return a[i]; }");
        omitted("function f(a) { var i = 0; function g(i) { i = 'x'; } return a[i]; }");
        // Any declaration or write of the binding that may store a string
        // or object, including from a closure.
        included("function f() { var i = 0; function h() { i = 'mat' + 'ch'; } h(); return ''[i]; }", Reason::ComputedRead);
        included("function f() { var i = 0; [i] = ['x']; return ''[i]; }", Reason::ComputedRead);
        included("function f(o) { var i = 0; ({ i } = o); return ''[i]; }", Reason::ComputedRead);
        included("function f(o) { var i = 0; for (i in o); return ''[i]; }", Reason::ComputedRead);
        included("function f(o) { var i = 0; for (var i of o); return ''[i]; }", Reason::ComputedRead);
        included("function f() { var i = j; return ''[i]; }", Reason::ComputedRead);
        included("function f(s) { var i = s.length; return ''[i]; }", Reason::ComputedRead);
        included("function f(s) { var i = 0; i += s; return ''[i]; }", Reason::ComputedRead);
        included("function f() { let i = 0; { i = 'x'; } return ''[i]; }", Reason::ComputedRead);
        included("function f() { var i = 0; try {} catch (e) { i = e; } return ''[i]; }", Reason::ComputedRead);
        included("function f() { var i = 0; function i() {} return ''[i]; }", Reason::ComputedRead);
        // Annex B: a block function also assigns the function-scoped name.
        included("function f() { var i = 0; { function i() {} } return ''[i]; }", Reason::ComputedRead);
        included("function f() { let i = 0; class C { m() { i = {}; } } return ''[i]; }", Reason::ComputedRead);
        included("function f() { var j = 0; var i = j; j = {}; return ''[i]; }", Reason::ComputedRead);
        included("function f() { var arguments = 0; return ''[arguments]; }", Reason::ComputedRead);
        included("function f(o) { try { throw 1; } catch (i) { o[i]; var i = 0; } }", Reason::ComputedRead);
    }

    #[test]
    fn reflection_is_a_trigger() {
        included("Reflect.get(o, k);", Reason::ComputedRead);
        included("Reflect.getOwnPropertyDescriptor(o, k);", Reason::ComputedRead);
        included("Reflect.get(...args);", Reason::ComputedRead);
        included("Reflect.ownKeys(o);", Reason::Name("ownKeys"));
        included("var R = Reflect;", Reason::Reflection("Reflect"));
        included("typeof Reflect;", Reason::Reflection("Reflect"));
        included("globalThis.Reflect.get(o, 'x');", Reason::Reflection("Reflect"));
        included("var get = Reflect.get;", Reason::Reflection("Reflect.get"));
        included("Reflect.getOwnPropertyDescriptor.call(null, o, k);", Reason::Reflection("Reflect.get"));
        included("var keys = Reflect.ownKeys;", Reason::Name("ownKeys"));
        included("Reflect['get'](o, k);", Reason::ComputedRead);
        included("Object.getOwnPropertyDescriptor(o, k);", Reason::ComputedRead);
        included("var g = Object.getOwnPropertyDescriptor;", Reason::Reflection("getOwnPropertyDescriptor"));
        included("var { getOwnPropertyDescriptor } = Object;", Reason::Reflection("getOwnPropertyDescriptor"));
        included("Object.getOwnPropertyDescriptors(o);", Reason::Name("getOwnPropertyDescriptors"));
        included("Object.getOwnPropertyNames(o);", Reason::Name("getOwnPropertyNames"));
        included("o.__lookupGetter__('x');", Reason::Name("__lookupGetter__"));
        included("new Proxy({}, {});", Reason::Name("Proxy"));
        included("JSON.stringify(x, keys);", Reason::Reflection("JSON.stringify property list"));
        included("JSON.stringify(x, [k]);", Reason::Reflection("JSON.stringify property list"));
        included("JSON.stringify(x, undefined, 2);", Reason::Reflection("JSON.stringify property list"));
        included("JSON.stringify(...args);", Reason::Reflection("JSON.stringify property list"));
        included("var s = JSON.stringify;", Reason::Reflection("JSON.stringify"));
        included("JSON.stringify.call(null, x, keys);", Reason::Reflection("JSON.stringify"));
        included("JSON?.stringify(x);", Reason::Reflection("JSON.stringify"));
    }

    #[test]
    fn dynamic_code_and_internals_are_triggers() {
        included("eval('1');", Reason::Name("eval"));
        included("Function('return 1')();", Reason::Name("Function"));
        included("with (o) { x; }", Reason::DynamicCode("with"));
        included("import('x');", Reason::DynamicCode("import()"));
        let constructor = Reason::DynamicCode("call of a constructor property");
        included("f.constructor('return 1');", constructor);
        included("new f.constructor('return 1');", constructor);
        included("f['constructor']('return 1');", constructor);
        included("f.constructor.call(null, 'x');", constructor);
        included("f?.constructor('x');", constructor);
        included("class A extends B { f() { super.constructor('x'); } }", constructor);
        included("__fsEach([], f);", Reason::Name("__fs"));
        included("globalThis.__fsCollectionPut;", Reason::Name("__fs"));
        included("var k = '__fsQueue';", Reason::Name("__fs"));
        included("JAWSM.ToString(1);", Reason::Name("JAWSM"));
        included("__es.call0(f);", Reason::Name("__es"));
    }

    /// Every Test262 case starts with the runner's bootstrap.
    #[test]
    fn the_test262_bootstrap_cannot_reach_regexp() {
        omitted(include_str!("../scripts/test262-bootstrap.js"));
    }

    #[test]
    fn every_script_of_the_program_counts() {
        let (scripts, interner) = parse(&["var harness = 1;", "harness.search;"]);
        let scripts: Vec<&Script> = scripts.iter().collect();
        assert!(may_use_regexp(&scripts, &interner));
        // Script-level lexical bindings are shared, and not global object
        // properties.
        let (scripts, interner) = parse(&["let i = 0;", "a[i];"]);
        let scripts: Vec<&Script> = scripts.iter().collect();
        assert!(!may_use_regexp(&scripts, &interner));
    }

    /// The concatenation rule relies on no trigger name (or prelude global)
    /// starting or ending with the string of a non-string primitive.
    #[test]
    fn primitive_strings_are_never_an_affix_of_a_trigger() {
        let affixes = ["undefined", "null", "true", "false", "NaN", "Infinity"];
        let digit = |c: Option<char>| c.is_some_and(|c| c.is_ascii_digit() || c == '-' || c == '.');
        let mut names: Vec<String> = [Feature::RegExp, Feature::Normalizer]
            .into_iter()
            .flat_map(Feature::triggers)
            .chain(CONDITIONAL.iter().copied())
            .map(|s| s.to_string())
            .collect();
        let (scripts, interner) = parse(crate::backend::RUNTIME_SOURCES);
        for script in &scripts {
            for name in boa_ast::operations::var_declared_names(script)
                .into_iter()
                .chain(boa_ast::operations::lexically_declared_names(script))
            {
                names.push(interner.resolve_expect(name.sym()).to_string());
            }
        }
        for name in names.iter().filter(|name| {
            [Feature::RegExp, Feature::Normalizer].into_iter().any(|feature| dangerous_key(name, feature))
        }) {
            assert!(!digit(name.chars().next()) && !digit(name.chars().last()), "{name}");
            for affix in affixes {
                assert!(!name.starts_with(affix) && !name.ends_with(affix), "{name}");
            }
        }
    }

    /// The decision covers the program but not the preludes, and the
    /// option overrides it.
    #[test]
    fn compilation_links_the_engine_as_decided() {
        use crate::{JavascriptOptions, RegExpEngine};
        for (source, engine, linked) in [
            ("print(1);", RegExpEngine::Auto, false),
            ("print('abc'.search('b'));", RegExpEngine::Auto, true),
            ("print(1);", RegExpEngine::Always, true),
            ("print('abc'.search('b'));", RegExpEngine::Never, false),
        ] {
            let options = JavascriptOptions { regexp_engine: engine, ..JavascriptOptions::UNOPTIMIZED };
            let artifact = crate::compile_javascript_with_options(source, options).unwrap();
            let expected = format!(
                ";; RegExp engine: {} ({engine:?})",
                if linked { "linked" } else { "omitted" }
            );
            assert!(artifact.wat.contains(&expected), "{source} {engine:?}");
        }
    }

    /// An omitted engine leaves the module, and reaching it anyway is a
    /// clear internal error rather than a trap.
    #[test]
    fn an_omitted_engine_is_absent_and_reports_unsoundness() {
        use crate::{JavascriptOptions, RegExpEngine};
        let compile = |source: &str, engine: RegExpEngine| {
            let options = JavascriptOptions { regexp_engine: engine, ..JavascriptOptions::UNOPTIMIZED };
            crate::compile_javascript_with_options(source, options).unwrap()
        };
        let omitted = compile("print(1);", RegExpEngine::Auto).wasm.len();
        let linked = compile("print(1);", RegExpEngine::Always).wasm.len();
        assert!(linked > omitted + 100_000, "{omitted} omitted, {linked} linked");
        let source = "try { print(new RegExp('a+').exec('baa')[0]); } catch (e) { print(e.message); }";
        let run = |engine| {
            crate::run_program(&compile(source, engine).wasm, Default::default()).unwrap()
        };
        assert_eq!(run(RegExpEngine::Auto).trim(), "aa");
        assert_eq!(run(RegExpEngine::Never).trim(), "RegExp engine not linked; this is a Ferroscript bug");
    }

    /// A module that can compile source at run time carries the engine
    /// whatever its static source, and cannot be built without it.
    #[test]
    fn dynamic_compilation_forces_the_engine() {
        use crate::{JavascriptOptions, RegExpEngine};
        let compile = |engine: RegExpEngine, dynamic: Option<&str>| {
            std::thread::scope(|scope| {
                std::thread::Builder::new()
                    .stack_size(16 * 1024 * 1024)
                    .spawn_scoped(scope, || {
                        let sources = [
                            include_str!("javascript.js"),
                            crate::ecmascript::SOURCE,
                            include_str!("iterables.js"),
                            include_str!("collections.js"),
                            "print(1);",
                            "__fsDrain();",
                        ];
                        let mut translator =
                            crate::backend::start_scripts(&sources, false, false, true)?;
                        crate::javascript::install(&mut translator)?;
                        crate::ecmascript::install(&mut translator, false)?;
                        let module = &mut translator.module;
                        match dynamic {
                            Some(crate::backend::DYNAMIC_COMPILER_GLOBAL) => {
                                module.globals.insert(
                                    crate::backend::DYNAMIC_COMPILER_GLOBAL.into(),
                                    tarnik_ast::Global {
                                        name: crate::backend::DYNAMIC_COMPILER_GLOBAL.into(),
                                        ty: tarnik_ast::WasmType::I32,
                                        mutable: true,
                                        init: vec![tarnik_ast::WatInstruction::I32Const(0)],
                                    },
                                );
                            }
                            Some(name) => crate::ecmascript::raw(module, name, &[], None, &[], ""),
                            None => {}
                        }
                        let options =
                            JavascriptOptions { regexp_engine: engine, ..JavascriptOptions::UNOPTIMIZED };
                        crate::backend::finish_javascript(translator, options)
                    })
                    .unwrap()
                    .join()
                    .unwrap()
            })
        };
        let linked = |artifact: crate::Artifact| artifact.wat.contains(";; RegExp engine: linked");
        assert!(!linked(compile(RegExpEngine::Auto, None).unwrap()));
        for dynamic in [crate::backend::DYNAMIC_COMPILER_GLOBAL, crate::backend::DYNAMIC_COMPILE_FUNCTION] {
            assert!(linked(compile(RegExpEngine::Auto, Some(dynamic)).unwrap()), "{dynamic}");
            let error = compile(RegExpEngine::Never, Some(dynamic)).err().expect(dynamic);
            assert!(error.to_string().contains("compiles source at run time"), "{error:#}");
        }
    }

    /// Measurement over Test262 cases: JSON lines of `{path, harness, source,
    /// variants}` in FERROSCRIPT_REGEXP_CASES (docs/regexp-elision.md).
    #[test]
    #[ignore = "manual measurement; set FERROSCRIPT_REGEXP_CASES"]
    fn measure_test262_cases() {
        use std::collections::BTreeMap;
        let path = std::env::var("FERROSCRIPT_REGEXP_CASES").expect("FERROSCRIPT_REGEXP_CASES");
        let text = std::fs::read_to_string(path).unwrap();
        let (mut files, mut variants, mut omitted_files, mut omitted_variants, mut unparsed) = (0, 0, 0, 0, 0);
        let mut reasons: BTreeMap<String, usize> = BTreeMap::new();
        let mut only: BTreeMap<String, usize> = BTreeMap::new();
        let mut elapsed = std::time::Duration::ZERO;
        for line in text.lines() {
            let case: serde_json::Value = serde_json::from_str(line).unwrap();
            let count = case["variants"].as_u64().unwrap() as usize;
            let mut interner = Interner::default();
            let mut scripts = Vec::new();
            let mut parsed = true;
            for part in ["harness", "source"] {
                let source = case[part].as_str().unwrap();
                if source.is_empty() {
                    continue;
                }
                // The parser's regex validation panics on a few patterns.
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    Parser::new(Source::from_bytes(source))
                        .parse_script(&boa_ast::scope::Scope::default(), &mut interner)
                }));
                match result {
                    Ok(Ok(script)) => scripts.push(script),
                    _ => parsed = false,
                }
            }
            if !parsed {
                unparsed += 1;
                continue;
            }
            files += 1;
            variants += count;
            let scripts: Vec<&Script> = scripts.iter().collect();
            let start = std::time::Instant::now();
            let found = analyze(&scripts, &interner, Feature::RegExp).reasons;
            elapsed += start.elapsed();
            if found.is_empty() {
                omitted_files += 1;
                omitted_variants += count;
            }
            let kind = |reason: &Reason| match reason {
                Reason::Name(_) | Reason::Reflection(_) | Reason::DynamicCode(_) => reason.to_string(),
                _ => format!("{reason}"),
            };
            for reason in &found {
                *reasons.entry(kind(reason)).or_default() += 1;
            }
            if let [reason] = found.as_slice() {
                *only.entry(kind(reason)).or_default() += 1;
            }
            if found.iter().all(|r| matches!(r, Reason::ComputedRead | Reason::ComputedWrite))
                && !found.is_empty()
            {
                *only.entry("computed keys only".into()).or_default() += 1;
            }
        }
        println!("files {files} (unparsed {unparsed}), variants {variants}");
        println!("omitted: {omitted_files} files, {omitted_variants} variants");
        println!("analysis time: {elapsed:?}");
        for (reason, count) in &reasons {
            println!("  reason {count:6}  {reason}");
        }
        for (reason, count) in &only {
            println!("  sole   {count:6}  {reason}");
        }
    }

    /// The preludes are trusted: they never name an engine entry point.
    /// Intl's layer has the string "search" only as a Collator usage value,
    /// which it compares and never uses as a key.
    #[test]
    fn runtime_preludes_never_name_the_regexp_entry_points() {
        for source in crate::backend::RUNTIME_SOURCES {
            let (scripts, interner) = parse(&[source]);
            let scripts: Vec<&Script> = scripts.iter().collect();
            let intl = *source == crate::intl::SOURCE;
            let found: Vec<_> = analyze(&scripts, &interner, Feature::RegExp)
                .reasons
                .into_iter()
                .filter(|reason| {
                    matches!(reason, Reason::Literal | Reason::Name("RegExp" | "match" | "matchAll"))
                        || (!intl && *reason == Reason::Name("search"))
                })
                .collect();
            assert!(found.is_empty(), "{found:?} in {}", &source[..source.len().min(80)]);
        }
    }

    #[track_caller]
    fn normalizer_omitted(source: &str) {
        let found = feature_reasons(source, Feature::Normalizer);
        assert!(found.is_empty(), "expected no normalizer use in {source:?}, found {found:?}");
    }

    /// Intl's entry points are triggers, and so are the shared ones that
    /// enumerate names or run unknown code; computed keys and key-reading
    /// reflection are not (docs/intl.md).
    #[test]
    fn intl_entry_points_are_triggers() {
        for (source, reason) in [
            ("new Intl.NumberFormat('en');", Reason::Name("Intl")),
            ("(1).toLocaleString('de');", Reason::Name("toLocaleString")),
            ("var { toLocaleString } = Number.prototype;", Reason::Name("toLocaleString")),
            ("['b', 'a'].sort((x, y) => x.localeCompare(y));", Reason::Name("localeCompare")),
            ("Object.getOwnPropertyNames(globalThis);", Reason::Name("getOwnPropertyNames")),
            ("eval('1');", Reason::Name("eval")),
        ] {
            let found = feature_reasons(source, Feature::Intl);
            assert!(found.contains(&reason), "expected {reason:?} in {source:?}, found {found:?}");
        }
        for source in [
            "print(1);",
            "function f(o, k) { return o[k]; } f({}, 'x');",
            "Reflect.get(globalThis, String.fromCharCode(73));",
            "'a'.normalize(); /x/.test('x');",
        ] {
            assert!(feature_reasons(source, Feature::Intl).is_empty(), "{source:?} should not reach Intl");
        }
    }

    #[track_caller]
    fn normalizer_included(source: &str, reason: Reason) {
        let found = feature_reasons(source, Feature::Normalizer);
        assert!(found.contains(&reason), "expected {reason:?} in {source:?}, found {found:?}");
    }

    /// The normalizer's entry points are its own two names; everything the
    /// RegExp analysis forbids as an indirect route is forbidden here too, and
    /// the RegExp entry points and literals are harmless.
    #[test]
    fn normalizer_entry_points_are_triggers() {
        normalizer_included("'a'.normalize('NFD');", Reason::Name("normalize"));
        normalizer_included("'a'.localeCompare('b');", Reason::Name("localeCompare"));
        normalizer_included("var f = String.prototype['normalize'];", Reason::Name("normalize"));
        normalizer_included("var { localeCompare } = String.prototype;", Reason::Name("localeCompare"));
        normalizer_included("var s = `localeCompare`;", Reason::Name("localeCompare"));
        normalizer_included("var o = { normalize() {} };", Reason::Name("normalize"));
        normalizer_included("class A { localeCompare() {} }", Reason::Name("localeCompare"));
        // A prefix of an entry point does not exclude its completion.
        normalizer_included("var k = 'no'; 'a'[k + 'rmalize']('NFC');", Reason::ComputedRead);
        normalizer_included("function f(k) { return 'a'['loc' + k]; }", Reason::ComputedRead);
        normalizer_omitted("'abc'.match(/b/).index; 'abc'.search('b'); new RegExp('a');");
        normalizer_omitted("/x/.test('x'); 'a b'.split(' '); 'abc'.toUpperCase();");
        normalizer_omitted("print(1 + 2); var o = { a: 1 }; o.a;");
        // Reflection and dynamic code reach it without naming it.
        normalizer_included("Object.getOwnPropertyNames(String.prototype);", Reason::Name("getOwnPropertyNames"));
        normalizer_included("Reflect.ownKeys(String.prototype);", Reason::Name("ownKeys"));
        normalizer_included("new Proxy({}, {});", Reason::Name("Proxy"));
        normalizer_included("eval('x');", Reason::Name("eval"));
        normalizer_included("f.constructor('return 1')();", Reason::DynamicCode("call of a constructor property"));
        normalizer_included("function f(k) { return String.prototype[k]; }", Reason::ComputedRead);
        normalizer_included("function f(k) { Reflect.get(String.prototype, k); }", Reason::ComputedRead);
        normalizer_included("print(__fsDrain);", Reason::Name("__fs"));
        // Harmless computed keys stay harmless.
        normalizer_omitted("function f(a) { for (var i = 0; i < a.length; i++) a[i]; }");
        normalizer_omitted("var o = {}; var n = 'x'; o['on' + n] = 1;");
        normalizer_omitted("var o = { a: 1 }; o['a'];");
    }

    #[track_caller]
    fn temporal_omitted(source: &str) {
        let found = feature_reasons(source, Feature::Temporal);
        assert!(found.is_empty(), "expected no Temporal use in {source:?}, found {found:?}");
    }

    #[track_caller]
    fn temporal_included(source: &str, reason: Reason) {
        let found = feature_reasons(source, Feature::Temporal);
        assert!(found.contains(&reason), "expected {reason:?} in {source:?}, found {found:?}");
    }

    /// Temporal's entry points are its global and Date.prototype's method;
    /// enumerating reflection and dynamic code reach it, computed keys and
    /// key-reading reflection do not (docs/temporal.md).
    #[test]
    fn temporal_entry_points_are_triggers() {
        temporal_included("Temporal.Now.instant();", Reason::Name("Temporal"));
        temporal_included("var { Instant } = Temporal;", Reason::Name("Temporal"));
        temporal_included("globalThis['Temporal'];", Reason::Name("Temporal"));
        temporal_included("var s = `Temporal`;", Reason::Name("Temporal"));
        temporal_included("new Date(0).toTemporalInstant();", Reason::Name("toTemporalInstant"));
        temporal_included("Object.getOwnPropertyNames(globalThis);", Reason::Name("getOwnPropertyNames"));
        temporal_included("Reflect.ownKeys(globalThis);", Reason::Name("ownKeys"));
        temporal_included("Object.getOwnPropertyDescriptors(globalThis);", Reason::Name("getOwnPropertyDescriptors"));
        temporal_included("new Proxy({}, {});", Reason::Name("Proxy"));
        temporal_included("eval('x');", Reason::Name("eval"));
        temporal_included("Function('return 1')();", Reason::Name("Function"));
        temporal_included("with (o) { x; }", Reason::DynamicCode("with"));
        temporal_included("f.constructor('return 1')();", Reason::DynamicCode("call of a constructor property"));
        temporal_included("print(__fsDrain);", Reason::Name("__fs"));
        // Computed keys and key-reading reflection are not triggers.
        temporal_omitted("function f(o, k) { return o[k]; }");
        temporal_omitted("function f(o, k) { o[k] = 1; delete o[k]; }");
        temporal_omitted("function f(o, k) { return Reflect.get(o, k); }");
        temporal_omitted("function f(o, k) { return Object.getOwnPropertyDescriptor(o, k); }");
        temporal_omitted("var R = Reflect; JSON.stringify(x, keys);");
        // Nor are the other features' entry points.
        temporal_omitted("/x/.test('x'); 'abc'.match(/b/); 'a'.normalize(); new Date(0).getTime();");
        temporal_omitted("print(1 + 2); var o = { a: 1 }; o.a;");
    }

    /// Programs that cannot reach Temporal carry none of it; the WAT says
    /// which. (Running them is left to tests/js/temporal-*.js: executing
    /// whole modules here costs a gigabyte of compilation each.)
    #[test]
    fn temporal_is_linked_only_where_reachable() {
        for (source, linked) in [("print(1);", false), ("print(typeof Temporal);", true)] {
            let artifact = std::thread::Builder::new()
                .stack_size(16 * 1024 * 1024)
                .spawn(move || {
                    crate::compile_javascript_with_options(source, crate::JavascriptOptions::UNOPTIMIZED).unwrap()
                })
                .unwrap()
                .join()
                .unwrap();
            let header = if linked { ";; Temporal: linked" } else { ";; Temporal: omitted" };
            assert!(artifact.wat.contains(header), "{source}");
            assert_eq!(artifact.wat.contains("fs-temporal:"), linked, "{source}");
            assert_eq!(artifact.wat.contains("ferroscript:temporal"), linked, "{source}");
        }
    }

    #[test]
    fn the_test262_bootstrap_cannot_reach_the_normalizer() {
        normalizer_omitted(include_str!("../scripts/test262-bootstrap.js"));
    }

    /// The two analyses are independent: each program is judged by its own
    /// entry points.
    #[test]
    fn features_are_decided_independently() {
        let (scripts, interner) = parse(&["'abc'.search('b');", "print('x'.normalize());"]);
        let scripts: Vec<&Script> = scripts.iter().collect();
        assert!(may_use_regexp(&scripts, &interner));
        assert!(may_use_normalizer(&scripts, &interner));
        let (scripts, interner) = parse(&["'abc'.search('b');"]);
        let scripts: Vec<&Script> = scripts.iter().collect();
        assert!(may_use_regexp(&scripts, &interner));
        assert!(!may_use_normalizer(&scripts, &interner));
        let (scripts, interner) = parse(&["print('x'.localeCompare('y'));"]);
        let scripts: Vec<&Script> = scripts.iter().collect();
        assert!(!may_use_regexp(&scripts, &interner));
        assert!(may_use_normalizer(&scripts, &interner));
    }

    /// The preludes and the runtime's globals never call the normalizer's
    /// entry points, so only the program's own scripts need analysis.
    /// Intl's layer names `localeCompare` only to replace it with its
    /// collator, which does not use the normalizer.
    #[test]
    fn runtime_preludes_never_name_the_normalizer_entry_points() {
        for source in crate::backend::RUNTIME_SOURCES {
            let (scripts, interner) = parse(&[source]);
            let scripts: Vec<&Script> = scripts.iter().collect();
            let intl = *source == crate::intl::SOURCE;
            let found: Vec<_> = analyze(&scripts, &interner, Feature::Normalizer)
                .reasons
                .into_iter()
                .filter(|reason| {
                    *reason == Reason::Name("normalize") || (!intl && *reason == Reason::Name("localeCompare"))
                })
                .collect();
            assert!(found.is_empty(), "{found:?} in {}", &source[..source.len().min(80)]);
        }
    }

    /// The decision covers the program but not the preludes, and the option
    /// overrides it.
    #[test]
    fn compilation_links_the_normalizer_as_decided() {
        use crate::{JavascriptOptions, Normalizer};
        for (source, choice, linked) in [
            ("print(1);", Normalizer::Auto, false),
            ("print('abc'.search('b'));", Normalizer::Auto, false),
            ("print('abc'.normalize());", Normalizer::Auto, true),
            ("print('a'.localeCompare('b'));", Normalizer::Auto, true),
            ("print(1);", Normalizer::Always, true),
            ("print('abc'.normalize());", Normalizer::Never, false),
        ] {
            let options = JavascriptOptions { normalizer: choice, ..JavascriptOptions::UNOPTIMIZED };
            let artifact = crate::compile_javascript_with_options(source, options).unwrap();
            let expected = format!(
                ";; Unicode normalizer: {} ({choice:?})",
                if linked { "linked" } else { "omitted" }
            );
            assert!(artifact.wat.contains(&expected), "{source} {choice:?}");
        }
    }

    /// An omitted normalizer leaves the module, and reaching it anyway is a
    /// clear internal error rather than a trap; the RegExp engine is
    /// unaffected.
    #[test]
    fn an_omitted_normalizer_is_absent_and_reports_unsoundness() {
        use crate::{JavascriptOptions, Normalizer, RegExpEngine};
        let compile = |source: &str, choice: Normalizer| {
            let options = JavascriptOptions {
                normalizer: choice,
                regexp_engine: RegExpEngine::Always,
                ..JavascriptOptions::UNOPTIMIZED
            };
            crate::compile_javascript_with_options(source, options).unwrap()
        };
        let omitted = compile("print(1);", Normalizer::Auto).wasm.len();
        let linked = compile("print(1);", Normalizer::Always).wasm.len();
        assert!(linked > omitted + 100_000, "{omitted} omitted, {linked} linked");
        let source = "try { print('e\\u0301'.normalize() === '\\u00e9'); } catch (e) { print(e.message); }";
        let run = |choice| crate::run_program(&compile(source, choice).wasm, Default::default()).unwrap();
        assert_eq!(run(Normalizer::Auto).trim(), "true");
        assert_eq!(run(Normalizer::Never).trim(), "Unicode normalizer not linked; this is a Ferroscript bug");
        // The regex engine still works without the normalizer.
        let source = "print(new RegExp('a+').exec('baa')[0]);";
        assert_eq!(
            crate::run_program(&compile(source, Normalizer::Never).wasm, Default::default()).unwrap().trim(),
            "aa"
        );
    }

    /// The same measurement for both features at once, over the cases of
    /// FERROSCRIPT_REGEXP_CASES: how many files need each engine and how many
    /// the normalizer needs only because of the shared triggers.
    #[test]
    #[ignore = "manual measurement; set FERROSCRIPT_REGEXP_CASES"]
    fn measure_test262_features() {
        let path = std::env::var("FERROSCRIPT_REGEXP_CASES").expect("FERROSCRIPT_REGEXP_CASES");
        let text = std::fs::read_to_string(path).unwrap();
        // [files, variants] that need neither, only the RegExp engine, only the
        // normalizer, or both.
        let mut counts = [[0usize; 2]; 4];
        let mut parsed_cases = 0;
        for line in text.lines() {
            let case: serde_json::Value = serde_json::from_str(line).unwrap();
            let variants = case["variants"].as_u64().unwrap() as usize;
            let mut interner = Interner::default();
            let mut scripts = Vec::new();
            let mut parsed = true;
            for part in ["harness", "source"] {
                let source = case[part].as_str().unwrap();
                if source.is_empty() {
                    continue;
                }
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    Parser::new(Source::from_bytes(source))
                        .parse_script(&boa_ast::scope::Scope::default(), &mut interner)
                }));
                match result {
                    Ok(Ok(script)) => scripts.push(script),
                    _ => parsed = false,
                }
            }
            if !parsed {
                continue;
            }
            parsed_cases += 1;
            let scripts: Vec<&Script> = scripts.iter().collect();
            let class = match (may_use_regexp(&scripts, &interner), may_use_normalizer(&scripts, &interner)) {
                (false, false) => 0,
                (true, false) => 1,
                (false, true) => 2,
                (true, true) => 3,
            };
            counts[class][0] += 1;
            counts[class][1] += variants;
        }
        println!("parsed files {parsed_cases}");
        for (name, [files, variants]) in ["neither", "RegExp only", "normalizer only", "both"].iter().zip(counts) {
            println!("  {name:16} {files:6} files {variants:6} variants");
        }
    }
}
