//! Owned typed IR: checking/provenance precede representation selection and Wasm
//! emission. Record IDs identify provenance nodes (literal sites or signature
//! origins), never shared object instances. Structural shapes are separate.
use std::collections::{BTreeMap, BTreeSet};

use crate::shapes::{Array, Buffer, Facts, Shape};
use anyhow::{Context, Result, bail, ensure};
use tsrs_ast::{Kind, Node, NodeFlags, SourceFile};
use tsrs_checker::{Checker, TypeFlags};
use tsrs_core::P;

pub type LocalId = usize;
pub type RecordId = usize;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Type {
    Void,
    Null,
    Nullable(Box<Type>),
    Number,
    String,
    Buffer(usize),
    Record(RecordId),
    Array { id: usize, readonly: bool },
}

impl Type {
    pub fn record_id(&self) -> Option<usize> {
        match self {
            Self::Record(id) => Some(*id),
            Self::Nullable(inner) => inner.record_id(),
            _ => None,
        }
    }
}

#[derive(Debug)]
pub struct Program {
    pub functions: Vec<Function>,
    pub main: Function,
    pub records: Vec<Record>,
    pub shapes: Vec<Shape>,
    pub arrays: Vec<Array>,
    pub buffers: Vec<Buffer>,
}

impl Program {
    pub fn record_report(&self) -> String {
        self.records
            .iter()
            .enumerate()
            .filter(|(_, record)| record.allocation)
            .map(|(site, record)| {
                format!(
                    "record {site} at byte {}: {}; shape {}; layout group {}; retained {}; fields {:?}\n",
                    record.source_byte,
                    if record.escapes {
                        "generic (reaches runtime through an alias or containing record)"
                    } else if record.scalar_replaced {
                        "scalar replaced (fields held in locals)"
                    } else {
                        if self.shapes[record.shape].class.is_some() { "native mutable class Wasm GC struct" } else { "native immutable Wasm GC struct" }
                    },
                    record.shape, record.group, record.materialized,
                    record.fields
                )
            })
            .collect()
    }
}

#[derive(Clone, Debug)]
pub struct Record {
    pub source_byte: String,
    /// Source order is retained, including evaluation order of initializers.
    pub fields: Vec<(String, Type)>,
    pub shape: usize,
    pub group: usize,
    pub allocation: bool,
    pub materialized: bool,
    /// If true, every instance from this site is generic from its creation.
    pub escapes: bool,
    /// Optimization decision; these sites have no runtime record value.
    pub scalar_replaced: bool,
}

#[derive(Debug)]
pub struct Function {
    pub name: String,
    pub parameters: usize,
    pub return_type: Option<Type>,
    pub locals: Vec<Local>,
    pub body: Vec<Statement>,
}

#[derive(Clone, Debug)]
pub struct Local {
    pub name: String,
    pub ty: Type,
    pub mutable: bool,
}

#[derive(Clone, Copy, Debug)]
pub enum BinaryOp {
    Add,
    Subtract,
    Multiply,
    Divide,
    ShiftLeft,
}

#[derive(Clone, Copy, Debug)]
pub enum CompareOp {
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    Equal,
    NotEqual,
}

#[derive(Clone, Debug)]
pub struct Expression {
    pub ty: Type,
    pub kind: ExpressionKind,
}

#[derive(Clone, Debug)]
pub enum ExpressionKind {
    Null,
    Conditional {
        condition: Box<Condition>,
        yes: Box<Expression>,
        no: Box<Expression>,
    },
    NonNull(Box<Expression>),
    /// A local value proven non-null by native control-flow analysis.
    Narrowed(Box<Expression>),
    Number(f64),
    String(String),
    Local(LocalId),
    Negate(Box<Expression>),
    ToInt32(Box<Expression>),
    ToNumber(Box<Expression>),
    Sqrt(Box<Expression>),
    NewBuffer {
        id: usize,
        length: u32,
    },
    BufferLength(Box<Expression>),
    BufferRead {
        buffer: Box<Expression>,
        index: Box<Expression>,
    },
    Binary(BinaryOp, Box<Expression>, Box<Expression>),
    Call {
        function: usize,
        arguments: Vec<Expression>,
    },
    NewRecord {
        site: RecordId,
        values: Vec<Expression>,
    },
    Field {
        object: Box<Expression>,
        index: usize,
    },
    NewArray {
        id: usize,
    },
    ArrayLength(Box<Expression>),
    /// Evaluate effects at this exact expression position, then yield a value.
    Sequence {
        statements: Vec<Statement>,
        value: Box<Expression>,
    },
}

#[derive(Clone, Debug)]
pub enum Condition {
    IsNull {
        value: Expression,
        negate: bool,
    },
    Compare {
        op: CompareOp,
        left: Expression,
        right: Expression,
    },
    And(Box<Condition>, Box<Condition>),
    Or(Box<Condition>, Box<Condition>),
}

#[derive(Clone, Debug)]
pub enum Statement {
    If {
        condition: Condition,
        then_body: Vec<Statement>,
        else_body: Vec<Statement>,
    },
    FieldWrite {
        object: Expression,
        index: usize,
        value: Expression,
    },
    BufferWrite {
        buffer: Expression,
        index: Expression,
        value: Expression,
    },
    Bind(LocalId, Expression),
    Assign(LocalId, Expression),
    Evaluate(Expression),
    Log(Expression),
    Return(Expression),
    Block(Vec<Statement>),
    Push {
        array: Expression,
        value: Expression,
    },
    ForEach {
        array: Expression,
        binding: LocalId,
        body: Vec<Statement>,
    },
    For {
        initializer: Vec<Statement>,
        condition: Condition,
        update: Box<Statement>,
        body: Vec<Statement>,
    },
}

#[derive(Clone)]
struct Signature {
    id: usize,
    parameters: Vec<Type>,
    result: Type,
}

// Methods receive an explicit native receiver. Constructors return a fully
// initialized record, so no partially initialized reference can escape.
struct Declaration {
    name: String,
    parameters: Vec<P<Node>>,
    result: Option<P<Node>>,
    body: P<Node>,
    class: Option<String>,
    constructor: bool,
}

fn declarations(statements: &[P<Node>], facts: &mut Facts) -> Result<Vec<Declaration>> {
    let mut out = Vec::new();
    let mut effects = false;
    for &node in statements {
        match node.kind() {
            Kind::FunctionDeclaration => {
                let f = node.as_function_declaration();
                ensure!(
                    f.modifiers().is_none()
                        && f.type_parameters().is_none()
                        && f.asterisk_token().is_none(),
                    "function modifiers, generics and generators unsupported"
                );
                let name = identifier(f.name().context("anonymous declaration unsupported")?)?;
                ensure!(!reserved(name), "reserved builtin name");
                out.push(Declaration {
                    name: name.into(),
                    parameters: f
                        .parameters()
                        .map(|p| p.get().nodes().to_vec())
                        .unwrap_or_default(),
                    result: f.type_(),
                    body: f.body().context("function must have a body")?,
                    class: None,
                    constructor: false,
                });
            }
            Kind::ClassDeclaration => {
                let c = node.as_class_declaration();
                ensure!(
                    !effects,
                    "native classes must precede executable statements"
                );
                ensure!(
                    c.modifiers().is_none()
                        && c.type_parameters().is_none()
                        && c.heritage_clauses().is_none(),
                    "class modifiers, generics and inheritance unsupported"
                );
                let name = identifier(c.name().context("class requires a name")?)?;
                ensure!(
                    !reserved(name)
                        && !facts.aliases.contains_key(name)
                        && facts.classes.insert(name.into(), node).is_none(),
                    "duplicate or reserved class name"
                );
                let mut names = BTreeSet::new();
                let mut constructor = false;
                for &member in c.members().get().nodes() {
                    match member.kind() {
                        Kind::PropertyDeclaration => {
                            let f = member.as_property_declaration();
                            let key = identifier(f.name())
                                .context("private/computed class fields unsupported")?;
                            ensure!(
                                key != "__proto__" && names.insert(key),
                                "duplicate/prototype class member unsupported"
                            );
                            ensure!(
                                f.modifiers().is_none()
                                    && f.postfix_token().is_none()
                                    && f.initializer().is_none(),
                                "class field modifiers, optional fields and initializers unsupported"
                            );
                            ensure!(f.type_().is_some(), "class field requires an explicit type");
                        }
                        Kind::Constructor => {
                            let f = member.as_constructor_declaration();
                            ensure!(
                                !constructor && f.modifiers().is_none(),
                                "constructor overloads/modifiers unsupported"
                            );
                            constructor = true;
                            out.push(Declaration {
                                name: format!("{name}.new"),
                                parameters: f
                                    .parameters()
                                    .map(|p| p.get().nodes().to_vec())
                                    .unwrap_or_default(),
                                result: None,
                                body: f.body().context("constructor requires a body")?,
                                class: Some(name.into()),
                                constructor: true,
                            });
                        }
                        Kind::MethodDeclaration => {
                            let f = member.as_method_declaration();
                            let key = identifier(f.name())
                                .context("private/computed methods unsupported")?;
                            ensure!(
                                key != "__proto__" && names.insert(key),
                                "duplicate/prototype class member unsupported"
                            );
                            ensure!(
                                f.modifiers().is_none()
                                    && f.postfix_token().is_none()
                                    && f.type_parameters().is_none()
                                    && f.asterisk_token().is_none(),
                                "static, modified, optional, generic and generator methods unsupported"
                            );
                            out.push(Declaration {
                                name: format!("{name}.{key}"),
                                parameters: f
                                    .parameters()
                                    .map(|p| p.get().nodes().to_vec())
                                    .unwrap_or_default(),
                                result: f.type_(),
                                body: f.body().context("method requires a body")?,
                                class: Some(name.into()),
                                constructor: false,
                            });
                        }
                        _ => bail!(
                            "unsupported class member {:?}; accessors, static blocks and private fields unsupported",
                            member.kind()
                        ),
                    }
                }
                ensure!(constructor, "native class requires an explicit constructor");
            }
            Kind::TypeAliasDeclaration => {}
            _ => effects = true,
        }
    }
    Ok(out)
}

// Only an effect-free prefix of top-level numeric const declarations can be
// read from native functions. Stop at the first executable/unknown initializer
// so a call before a later const's initialization cannot bypass its TDZ.
fn global_constants(statements: &[P<Node>]) -> BTreeMap<String, f64> {
    fn evaluate(node: P<Node>, values: &BTreeMap<String, f64>) -> Option<f64> {
        let value = match node.kind() {
            Kind::NumericLiteral => node.text().parse().ok()?,
            Kind::Identifier => *values.get(node.text())?,
            Kind::ParenthesizedExpression => evaluate(node.expression()?, values)?,
            Kind::PrefixUnaryExpression => {
                let unary = node.as_prefix_unary_expression();
                let value = evaluate(unary.operand(), values)?;
                match unary.operator() {
                    Kind::PlusToken => value,
                    Kind::MinusToken => -value,
                    _ => return None,
                }
            }
            Kind::BinaryExpression => {
                let binary = node.as_binary_expression();
                let a = evaluate(binary.left(), values)?;
                let b = evaluate(binary.right(), values)?;
                match binary.operator_token().kind() {
                    Kind::PlusToken => a + b,
                    Kind::MinusToken => a - b,
                    Kind::AsteriskToken => a * b,
                    Kind::SlashToken => a / b,
                    _ => return None,
                }
            }
            _ => return None,
        };
        value.is_finite().then_some(value)
    }
    let mut values = BTreeMap::new();
    'prefix: for &node in statements {
        match node.kind() {
            Kind::FunctionDeclaration | Kind::TypeAliasDeclaration | Kind::ClassDeclaration => {
                continue;
            }
            Kind::VariableStatement => {
                let list = node.as_variable_statement().declaration_list();
                if !list.flags().contains(NodeFlags::Const) {
                    break;
                }
                for &node in list
                    .as_variable_declaration_list()
                    .declarations()
                    .get()
                    .nodes()
                {
                    let declaration = node.as_variable_declaration();
                    let Some(initializer) = declaration.initializer() else {
                        break 'prefix;
                    };
                    let Some(value) = evaluate(initializer, &values) else {
                        break 'prefix;
                    };
                    let Ok(name) = identifier(declaration.name()) else {
                        break 'prefix;
                    };
                    if values.insert(name.into(), value).is_some() {
                        break 'prefix;
                    }
                }
            }
            _ => break,
        }
    }
    values
}

fn numeric_constant(value: &Expression, locals: &BTreeMap<LocalId, f64>) -> Option<f64> {
    let value = match &value.kind {
        ExpressionKind::Number(n) => *n,
        ExpressionKind::Local(id) => *locals.get(id)?,
        ExpressionKind::Negate(value) => -numeric_constant(value, locals)?,
        ExpressionKind::Binary(op, left, right) => {
            let a = numeric_constant(left, locals)?;
            let b = numeric_constant(right, locals)?;
            match op {
                BinaryOp::Add => a + b,
                BinaryOp::Subtract => a - b,
                BinaryOp::Multiply => a * b,
                BinaryOp::Divide => a / b,
                BinaryOp::ShiftLeft => return None,
            }
        }
        _ => return None,
    };
    value.is_finite().then_some(value)
}

/// Whether TypeScript's type for an expression agrees with the IR's proven
/// value kind (`expected`). `any`/`unknown` never agree. `never` (the
/// uninhabited bottom type, e.g. a value narrowed away by control flow) agrees
/// with every kind: no runtime value can contradict it. A union agrees when
/// its flags already admit `expected` (nullable values expect unions), or
/// otherwise when every constituent agrees, so `1 | -1` is a number while
/// `number | string` or `number | undefined` is not.
fn checked_type_agrees(ty: &tsrs_checker::Type, expected: TypeFlags) -> bool {
    let flags = ty.flags();
    if flags.intersects(TypeFlags::AnyOrUnknown) {
        return false;
    }
    if flags.intersects(expected) || flags.contains(TypeFlags::Never) {
        return true;
    }
    flags.intersects(TypeFlags::Union)
        && !ty.types().is_empty()
        && ty
            .types()
            .iter()
            .all(|member| checked_type_agrees(member.get(), expected))
}

pub fn build(file: P<SourceFile>, checker: &mut Checker) -> Result<Program> {
    build_with_state(file, checker, None)
}

pub fn build_with_state(
    file: P<SourceFile>,
    checker: &mut Checker,
    entries: Option<crate::StatefulEntrypoints<'_>>,
) -> Result<Program> {
    let statements = file.get().statements().get().nodes();
    let constants = global_constants(statements);
    let mut facts = Facts::default();
    for &node in statements {
        if node.kind() == Kind::TypeAliasDeclaration {
            let alias = node.as_type_alias_declaration();
            ensure!(
                alias.modifiers().is_none() && alias.type_parameters().is_none(),
                "exported/generic aliases unsupported"
            );
            let name = identifier(alias.name())?;
            ensure!(!reserved(name), "reserved builtin name");
            ensure!(
                facts
                    .aliases
                    .insert(name.into(), alias.type_().context("alias requires a type")?)
                    .is_none(),
                "duplicate alias"
            );
        }
    }
    let declarations = declarations(statements, &mut facts)?;
    facts.validate_aliases()?;
    let mut signatures = BTreeMap::new();
    for declaration in &declarations {
        let result = if declaration.constructor {
            facts.class_type(declaration.class.as_ref().unwrap())?
        } else {
            facts.annotation(
                declaration
                    .result
                    .context("function requires an explicit return type")?,
            )?
        };
        ensure!(
            !matches!(result, Type::Array { .. }),
            "collection return types unsupported"
        );
        facts.connect(&result, &result, true)?;
        let mut parameter_types = Vec::new();
        if let Some(class) = &declaration.class
            && !declaration.constructor
        {
            let receiver = facts.class_type(class)?;
            facts.connect(&receiver, &receiver, true)?;
            parameter_types.push(receiver);
        }
        for &parameter in &declaration.parameters {
            let p = parameter.as_parameter_declaration();
            identifier(p.name())?;
            let ty = facts.annotation(p.type_().context("parameter requires an explicit type")?)?;
            ensure!(ty != Type::Void, "void parameters unsupported");
            ensure!(
                !matches!(
                    ty,
                    Type::Array {
                        readonly: false,
                        ..
                    }
                ),
                "collection parameters must be readonly"
            );
            facts.connect(&ty, &ty, true)?;
            parameter_types.push(ty);
            ensure!(
                p.initializer().is_none()
                    && p.question_token().is_none()
                    && p.dot_dot_dot_token().is_none()
                    && p.modifiers().is_none(),
                "default, optional, rest and modified parameters unsupported"
            );
        }
        let signature = Signature {
            id: signatures.len(),
            parameters: parameter_types,
            result,
        };
        ensure!(
            signatures
                .insert(declaration.name.clone(), signature)
                .is_none(),
            "function overloads unsupported"
        );
    }
    let mut functions = Vec::new();
    for declaration in &declarations {
        let signature = &signatures[&declaration.name];
        let mut builder = Builder::new(
            &declaration.name,
            checker,
            &signatures,
            &mut facts,
            &constants,
        );
        builder.function.return_type = Some(signature.result.clone());
        let receiver = usize::from(declaration.class.is_some() && !declaration.constructor);
        if receiver != 0 {
            builder.bind_name("this", signature.parameters[0].clone(), false)?;
        }
        for (&parameter, ty) in declaration
            .parameters
            .iter()
            .zip(&signature.parameters[receiver..])
        {
            let name = identifier(parameter.as_parameter_declaration().name())?;
            builder.bind_name(
                name,
                ty.clone(),
                matches!(ty, Type::Number | Type::Buffer(_)),
            )?;
        }
        builder.function.parameters = builder.function.locals.len();
        ensure!(
            declaration.body.kind() == Kind::Block,
            "function must have a block body"
        );
        if declaration.constructor {
            let Type::Record(site) = signature.result else {
                unreachable!()
            };
            builder.constructor(declaration.body, site)?;
        } else {
            ensure!(
                signature.result == Type::Void
                    || declaration
                        .body
                        .statements()
                        .last()
                        .is_some_and(|n| n.kind() == Kind::ReturnStatement),
                "function must end with return"
            );
            for &statement in declaration.body.statements() {
                let statement = builder.statement(statement)?;
                builder.function.body.push(statement);
            }
        }
        functions.push(builder.function);
    }
    // Main still evaluates declarations in source order and uses local values.
    let no_globals = BTreeMap::new();
    let mut builder = Builder::new("main", checker, &signatures, &mut facts, &no_globals);
    for &node in statements {
        if !matches!(
            node.kind(),
            Kind::FunctionDeclaration | Kind::TypeAliasDeclaration | Kind::ClassDeclaration
        ) {
            let statement = builder.statement(node)?;
            builder.function.body.push(statement);
        }
    }
    let main = builder.function;
    if let Some(entries) = entries {
        let setup = signatures
            .get(entries.setup)
            .context("unknown state setup function")?;
        let step = signatures
            .get(entries.step)
            .context("unknown state step function")?;
        let inspect = signatures
            .get(entries.inspect)
            .context("unknown state inspection function")?;
        ensure!(
            setup.parameters.is_empty() && matches!(setup.result, Type::Record(_)),
            "setup must have signature () -> record"
        );
        ensure!(
            step.parameters.len() == 1 && step.result == Type::Number,
            "step must have signature (state) -> number"
        );
        ensure!(
            inspect.parameters.len() == 2
                && inspect.parameters[1] == Type::Number
                && inspect.result == Type::Number,
            "inspect must have signature (state, number) -> number"
        );
        facts.connect(&step.parameters[0], &setup.result, true)?;
        facts.connect(&inspect.parameters[0], &setup.result, true)?;
    }
    facts.finish();
    let program = Program {
        functions,
        main,
        records: facts.records,
        shapes: facts.shapes,
        arrays: facts.arrays,
        buffers: facts.buffers,
    };
    crate::bounds::validate(&program)?;
    Ok(program)
}

fn reserved(name: &str) -> bool {
    matches!(name, "console" | "Math" | "Float64Array")
}

fn identifier(node: P<Node>) -> Result<&'static str> {
    ensure!(
        node.kind() == Kind::Identifier,
        "only simple identifiers are supported"
    );
    Ok(node.text())
}

fn require_number(expression: &Expression) -> Result<()> {
    ensure!(
        expression.ty == Type::Number,
        "a proven numeric value is required"
    );
    Ok(())
}

struct Builder<'a> {
    checker: &'a mut Checker,
    signatures: &'a BTreeMap<String, Signature>,
    facts: &'a mut Facts,
    globals: &'a BTreeMap<String, f64>,
    constants: BTreeMap<LocalId, f64>,
    nonnull: BTreeSet<LocalId>,
    iteration_depth: usize,
    bindings: BTreeMap<String, LocalId>,
    function: Function,
}

impl<'a> Builder<'a> {
    fn new(
        name: &str,
        checker: &'a mut Checker,
        signatures: &'a BTreeMap<String, Signature>,
        facts: &'a mut Facts,
        globals: &'a BTreeMap<String, f64>,
    ) -> Self {
        Self {
            checker,
            signatures,
            facts,
            globals,
            constants: BTreeMap::new(),
            nonnull: BTreeSet::new(),
            iteration_depth: 0,
            bindings: BTreeMap::new(),
            function: Function {
                name: name.into(),
                parameters: 0,
                return_type: None,
                locals: Vec::new(),
                body: Vec::new(),
            },
        }
    }

    fn constructor(&mut self, body: P<Node>, site: usize) -> Result<()> {
        let fields = self.facts.records[site].fields.clone();
        let mut values = vec![None; fields.len()];
        for &statement in body.statements() {
            ensure!(
                statement.kind() == Kind::ExpressionStatement,
                "constructor must assign every declared field exactly once"
            );
            let node = statement.expression().unwrap();
            ensure!(
                node.kind() == Kind::BinaryExpression,
                "constructor requires this.field = value assignments"
            );
            let assignment = node.as_binary_expression();
            ensure!(
                assignment.operator_token().kind() == Kind::EqualsToken
                    && assignment.left().kind() == Kind::PropertyAccessExpression,
                "constructor requires this.field = value assignments"
            );
            let target = assignment.left().as_property_access_expression();
            ensure!(
                target.expression().kind() == Kind::ThisKeyword
                    && target.question_dot_token().is_none(),
                "constructor target must be this.field"
            );
            let name = identifier(target.name())?;
            let index = fields
                .iter()
                .position(|(n, _)| n == name)
                .context("constructor assigns an undeclared field")?;
            ensure!(
                values[index].is_none(),
                "constructor must assign each field exactly once"
            );
            let value = self.expression_as(assignment.right(), &fields[index].1)?;
            self.facts.connect(&fields[index].1, &value.ty, true)?;
            let local =
                self.bind_name(&format!("@field{index}"), fields[index].1.clone(), false)?;
            self.function.body.push(Statement::Bind(local, value));
            values[index] = Some(Expression {
                ty: fields[index].1.clone(),
                kind: ExpressionKind::Local(local),
            });
        }
        let values = values
            .into_iter()
            .collect::<Option<Vec<_>>>()
            .context("constructor must initialize every declared field")?;
        self.facts.records[site].allocation = true;
        self.function.body.push(Statement::Return(Expression {
            ty: Type::Record(site),
            kind: ExpressionKind::NewRecord { site, values },
        }));
        Ok(())
    }

    fn bind_name(&mut self, name: &str, ty: Type, mutable: bool) -> Result<LocalId> {
        ensure!(
            !reserved(name)
                && !self.signatures.contains_key(name)
                && !self.globals.contains_key(name)
                && !self.bindings.contains_key(name),
            "shadowing or redeclaring {name} unsupported"
        );
        let id = self.function.locals.len();
        self.function.locals.push(Local {
            name: name.into(),
            ty,
            mutable,
        });
        self.bindings.insert(name.into(), id);
        Ok(id)
    }

    fn declarations(&mut self, list: P<Node>) -> Result<Vec<Statement>> {
        ensure!(
            list.kind() == Kind::VariableDeclarationList,
            "declaration list required"
        );
        let mutable = list.flags().contains(NodeFlags::Let);
        ensure!(
            mutable || list.flags().contains(NodeFlags::Const),
            "only const and numeric/buffer let declarations are supported"
        );
        let mut statements = Vec::new();
        for &node in list
            .as_variable_declaration_list()
            .declarations()
            .get()
            .nodes()
        {
            let declaration = node.as_variable_declaration();
            let name = identifier(declaration.name())?;
            let annotation = declaration
                .type_()
                .map(|a| self.facts.annotation(a))
                .transpose()?;
            let initializer = declaration
                .initializer()
                .context("binding requires an initializer")?;
            let mut value = if initializer.kind() == Kind::ArrayLiteralExpression {
                ensure!(
                    initializer
                        .as_array_literal_expression()
                        .elements()
                        .get()
                        .nodes()
                        .is_empty(),
                    "only explicitly typed empty collection literals supported"
                );
                let Some(Type::Array { id, readonly }) = annotation else {
                    bail!("empty collection requires an explicit element type");
                };
                Expression {
                    ty: Type::Array { id, readonly },
                    kind: ExpressionKind::NewArray { id },
                }
            } else {
                if let Some(expected) = &annotation {
                    self.expression_as(initializer, expected)?
                } else {
                    self.expression(initializer)?
                }
            };
            if let Some(annotation) = &annotation {
                self.facts.connect(annotation, &value.ty, false)?;
                if matches!(annotation, Type::Array { .. }) {
                    value.ty = annotation.clone();
                }
            }
            let binding_type = match annotation {
                Some(ty @ (Type::Nullable(_) | Type::Array { .. })) => ty,
                _ => value.ty.clone(),
            };
            if mutable {
                ensure!(
                    matches!(
                        binding_type,
                        Type::Number | Type::Buffer(_) | Type::Nullable(_)
                    ),
                    "let bindings must remain numeric or fixed buffers"
                );
            }
            ensure!(
                value.ty != Type::Void,
                "void calls may only be used as statements"
            );
            if mutable {
                self.facts.connect(&binding_type, &binding_type, true)?;
            }
            let local = self.bind_name(name, binding_type, mutable)?;
            if !mutable && let Some(n) = numeric_constant(&value, &self.constants) {
                self.constants.insert(local, n);
            }
            if matches!(self.function.locals[local].ty, Type::Nullable(_))
                && !matches!(value.ty, Type::Null | Type::Nullable(_))
            {
                self.nonnull.insert(local);
            }
            statements.push(Statement::Bind(local, value));
        }
        Ok(statements)
    }

    fn block(&mut self, node: P<Node>) -> Result<Vec<Statement>> {
        ensure!(node.kind() == Kind::Block, "block body required");
        let outer = self.bindings.clone();
        let statements = node
            .statements()
            .iter()
            .map(|&node| self.statement(node))
            .collect::<Result<_>>()?;
        self.bindings = outer;
        Ok(statements)
    }

    fn statement(&mut self, node: P<Node>) -> Result<Statement> {
        match node.kind() {
            Kind::ReturnStatement => {
                let expected = self
                    .function
                    .return_type
                    .clone()
                    .context("return outside function")?;
                let value = self.expression_as(
                    node.expression().context("return requires a value")?,
                    &expected,
                )?;
                self.facts.connect(&expected, &value.ty, true)?;
                Ok(Statement::Return(value))
            }
            Kind::IfStatement => {
                let statement = node.as_if_statement();
                let condition = self.condition(statement.expression())?;
                let outer = self.nonnull.clone();
                refine_null(&condition, true, &mut self.nonnull);
                let then_body = vec![self.statement(statement.then_statement())?];
                let yes = self.nonnull.clone();
                self.nonnull = outer;
                refine_null(&condition, false, &mut self.nonnull);
                let else_body: Vec<_> = statement
                    .else_statement()
                    .map(|s| self.statement(s))
                    .transpose()?
                    .into_iter()
                    .collect();
                if exits(&then_body) { /* only the else state can continue */
                } else if exits(&else_body) {
                    self.nonnull = yes;
                } else {
                    self.nonnull.retain(|id| yes.contains(id));
                }
                Ok(Statement::If {
                    condition,
                    then_body,
                    else_body,
                })
            }
            Kind::VariableStatement => {
                let statement = node.as_variable_statement();
                ensure!(
                    statement.modifiers().is_none(),
                    "variable modifiers unsupported"
                );
                Ok(Statement::Block(
                    self.declarations(statement.declaration_list())?,
                ))
            }
            Kind::Block => Ok(Statement::Block(self.block(node)?)),
            Kind::ForOfStatement => {
                let statement = node.as_for_in_or_of_statement();
                ensure!(
                    statement.await_modifier().is_none(),
                    "async iteration unsupported"
                );
                let array = self.expression(statement.expression())?;
                let Type::Array { id, .. } = array.ty else {
                    bail!("for-of requires a proven dense collection");
                };
                let initializer = statement.initializer();
                ensure!(
                    initializer.kind() == Kind::VariableDeclarationList
                        && initializer.flags().contains(NodeFlags::Const),
                    "for-of requires a const binding"
                );
                let declarations = initializer
                    .as_variable_declaration_list()
                    .declarations()
                    .get()
                    .nodes();
                ensure!(declarations.len() == 1, "for-of requires one binding");
                let declaration = declarations[0].as_variable_declaration();
                ensure!(
                    declaration.initializer().is_none(),
                    "for-of binding cannot have an initializer"
                );
                let ty = self.facts.arrays[id].element.clone();
                if let Some(annotation) = declaration.type_() {
                    let annotation = self.facts.annotation(annotation)?;
                    self.facts.connect(&annotation, &ty, true)?;
                }
                let outer = self.bindings.clone();
                let binding = self.bind_name(identifier(declaration.name())?, ty, false)?;
                self.nonnull.clear();
                self.iteration_depth += 1;
                let body = self.block(statement.statement())?;
                self.iteration_depth -= 1;
                self.nonnull.clear();
                self.bindings = outer;
                Ok(Statement::ForEach {
                    array,
                    binding,
                    body,
                })
            }
            Kind::ForStatement => {
                let statement = node.as_for_statement();
                let outer = self.bindings.clone();
                let initializer = self.declarations(
                    statement
                        .initializer()
                        .context("for requires a declaration initializer")?,
                )?;
                self.nonnull.clear();
                let condition =
                    self.condition(statement.condition().context("for requires a condition")?)?;
                self.nonnull.clear();
                let body = self.block(statement.statement())?;
                let update = Box::new(
                    self.update(
                        statement
                            .incrementor()
                            .context("for requires an increment")?,
                    )?,
                );
                self.nonnull.clear();
                self.bindings = outer;
                Ok(Statement::For {
                    initializer,
                    condition,
                    update,
                    body,
                })
            }
            Kind::ExpressionStatement => {
                let expression = node.expression().unwrap();
                if is_update(expression) {
                    return self.update(expression);
                }
                if expression.kind() == Kind::CallExpression {
                    let call = expression.as_call_expression();
                    let target = call.expression();
                    if target.kind() == Kind::PropertyAccessExpression
                        && target.as_property_access_expression().name().text() == "push"
                    {
                        ensure!(
                            self.iteration_depth == 0,
                            "collection mutation during for-of iteration is forbidden"
                        );
                        ensure!(
                            call.question_dot_token().is_none()
                                && call.type_arguments().is_none()
                                && target
                                    .as_property_access_expression()
                                    .question_dot_token()
                                    .is_none(),
                            "optional/generic push unsupported"
                        );
                        let array =
                            self.expression(target.as_property_access_expression().expression())?;
                        let Type::Array {
                            id,
                            readonly: false,
                        } = array.ty
                        else {
                            bail!("push requires a writable local collection");
                        };
                        let args = call.arguments().get().nodes();
                        ensure!(args.len() == 1, "push requires exactly one value");
                        let value = self.expression(args[0])?;
                        self.facts.connect(
                            &self.facts.arrays[id].element.clone(),
                            &value.ty,
                            true,
                        )?;
                        return Ok(Statement::Push { array, value });
                    }
                }
                if is_console_log(expression) {
                    let call = expression.as_call_expression();
                    ensure!(
                        call.question_dot_token().is_none() && call.type_arguments().is_none(),
                        "optional/generic calls unsupported"
                    );
                    let args = call.arguments().get().nodes();
                    ensure!(args.len() == 1, "console.log requires exactly one argument");
                    let value = self.expression(args[0])?;
                    if let Some(site) = value.ty.record_id() {
                        ensure!(
                            self.facts.shapes[self.facts.records[site].shape]
                                .class
                                .is_none(),
                            "class instances cannot escape to the generic runtime"
                        );
                        self.facts.generic_roots.insert(site);
                    }
                    ensure!(
                        !matches!(value.ty, Type::Array { .. } | Type::Buffer(_) | Type::Void),
                        "whole-collection runtime exposure unsupported"
                    );
                    Ok(Statement::Log(value))
                } else {
                    Ok(Statement::Evaluate(self.expression(expression)?))
                }
            }
            _ => bail!(
                "unsupported statement {:?} at byte {}",
                node.kind(),
                node.pos()
            ),
        }
    }

    fn update(&mut self, node: P<Node>) -> Result<Statement> {
        let (target, rhs, op) = match node.kind() {
            Kind::BinaryExpression => {
                let binary = node.as_binary_expression();
                (
                    binary.left(),
                    Some(binary.right()),
                    binary.operator_token().kind(),
                )
            }
            Kind::PostfixUnaryExpression => {
                let unary = node.as_postfix_unary_expression();
                (unary.operand(), None, unary.operator())
            }
            Kind::PrefixUnaryExpression => {
                let unary = node.as_prefix_unary_expression();
                (unary.operand(), None, unary.operator())
            }
            _ => bail!("update requires a mutable local or a proven buffer element"),
        };
        if target.kind() == Kind::ElementAccessExpression {
            let (buffer, index) = self.buffer_access(target)?;
            let value = if let Some(rhs) = rhs {
                self.expression(rhs)?
            } else {
                Expression {
                    ty: Type::Number,
                    kind: ExpressionKind::Number(1.0),
                }
            };
            require_number(&value)?;
            if op != Kind::EqualsToken {
                // Preserve GetValue/PutValue order: receiver and index are
                // evaluated once, and the old element is read before the RHS.
                let mut body = Vec::new();
                let mut save = |value: Expression| {
                    let id = self.function.locals.len();
                    self.function.locals.push(Local {
                        name: format!("buffer_update_{id}"),
                        ty: value.ty.clone(),
                        mutable: false,
                    });
                    let local = Expression {
                        ty: value.ty.clone(),
                        kind: ExpressionKind::Local(id),
                    };
                    body.push(Statement::Bind(id, value));
                    local
                };
                let buffer = save(buffer);
                let index = save(index);
                let old = Expression {
                    ty: Type::Number,
                    kind: ExpressionKind::BufferRead {
                        buffer: Box::new(buffer.clone()),
                        index: Box::new(index.clone()),
                    },
                };
                let op = match op {
                    Kind::PlusEqualsToken | Kind::PlusPlusToken => BinaryOp::Add,
                    Kind::MinusEqualsToken | Kind::MinusMinusToken => BinaryOp::Subtract,
                    Kind::AsteriskEqualsToken => BinaryOp::Multiply,
                    Kind::SlashEqualsToken => BinaryOp::Divide,
                    _ => bail!("unsupported buffer update operator"),
                };
                body.push(Statement::BufferWrite {
                    buffer,
                    index,
                    value: Expression {
                        ty: Type::Number,
                        kind: ExpressionKind::Binary(op, Box::new(old), Box::new(value)),
                    },
                });
                return Ok(Statement::Block(body));
            }
            return Ok(Statement::BufferWrite {
                buffer,
                index,
                value,
            });
        }
        if target.kind() == Kind::PropertyAccessExpression {
            ensure!(
                op == Kind::EqualsToken,
                "class fields currently support plain assignment only"
            );
            let property = target.as_property_access_expression();
            ensure!(
                property.question_dot_token().is_none(),
                "optional field writes unsupported"
            );
            let object = self.expression(property.expression())?;
            let object = nonnull_reference(object);
            let Type::Record(site) = object.ty else {
                bail!("field assignment requires a class instance")
            };
            ensure!(
                self.facts.shapes[self.facts.records[site].shape]
                    .class
                    .is_some(),
                "plain record mutation is forbidden"
            );
            let index = self.facts.records[site]
                .fields
                .iter()
                .position(|(n, _)| n == property.name().text())
                .context("unknown class field")?;
            let value = self.expression_as(
                rhs.context("field assignment requires a value")?,
                &self.facts.records[site].fields[index].1.clone(),
            )?;
            self.facts.connect(
                &self.facts.records[site].fields[index].1.clone(),
                &value.ty,
                true,
            )?;
            self.facts.connect(&object.ty, &object.ty, true)?;
            return Ok(Statement::FieldWrite {
                object,
                index,
                value,
            });
        }
        let name = identifier(target).context("property mutation is forbidden")?;
        let id = *self
            .bindings
            .get(name)
            .context("unbound assignment target")?;
        ensure!(
            self.function.locals[id].mutable,
            "assignment requires a mutable numeric or buffer binding"
        );
        let rhs = if let Some(rhs) = rhs {
            self.expression(rhs)?
        } else {
            Expression {
                ty: Type::Number,
                kind: ExpressionKind::Number(1.0),
            }
        };
        if op == Kind::EqualsToken {
            self.facts
                .connect(&self.function.locals[id].ty, &rhs.ty, true)?;
            self.nonnull.remove(&id);
            if matches!(self.function.locals[id].ty, Type::Nullable(_))
                && !matches!(rhs.ty, Type::Null | Type::Nullable(_))
            {
                self.nonnull.insert(id);
            }
            return Ok(Statement::Assign(id, rhs));
        }
        ensure!(
            self.function.locals[id].ty == Type::Number,
            "arithmetic updates require a numeric binding"
        );
        require_number(&rhs)?;
        let expression = match op {
            Kind::PlusEqualsToken
            | Kind::PlusPlusToken
            | Kind::MinusEqualsToken
            | Kind::MinusMinusToken
            | Kind::AsteriskEqualsToken
            | Kind::SlashEqualsToken => {
                let op = match op {
                    Kind::PlusEqualsToken | Kind::PlusPlusToken => BinaryOp::Add,
                    Kind::MinusEqualsToken | Kind::MinusMinusToken => BinaryOp::Subtract,
                    Kind::AsteriskEqualsToken => BinaryOp::Multiply,
                    Kind::SlashEqualsToken => BinaryOp::Divide,
                    _ => unreachable!(),
                };
                let left = Expression {
                    ty: Type::Number,
                    kind: ExpressionKind::Local(id),
                };
                Expression {
                    ty: Type::Number,
                    kind: ExpressionKind::Binary(op, Box::new(left), Box::new(rhs)),
                }
            }
            _ => bail!("unsupported update operator"),
        };
        Ok(Statement::Assign(id, expression))
    }

    fn condition(&mut self, node: P<Node>) -> Result<Condition> {
        if node.kind() == Kind::ParenthesizedExpression {
            return self.condition(node.expression().unwrap());
        }
        ensure!(
            node.kind() == Kind::BinaryExpression,
            "loop condition must compare numbers"
        );
        let binary = node.as_binary_expression();
        if matches!(
            binary.operator_token().kind(),
            Kind::AmpersandAmpersandToken | Kind::BarBarToken
        ) {
            let left = Box::new(self.condition(binary.left())?);
            let outer = self.nonnull.clone();
            refine_null(
                &left,
                binary.operator_token().kind() == Kind::AmpersandAmpersandToken,
                &mut self.nonnull,
            );
            let right = Box::new(self.condition(binary.right())?);
            self.nonnull = outer;
            return Ok(
                if binary.operator_token().kind() == Kind::AmpersandAmpersandToken {
                    Condition::And(left, right)
                } else {
                    Condition::Or(left, right)
                },
            );
        }
        let op = match binary.operator_token().kind() {
            Kind::LessThanToken => CompareOp::Less,
            Kind::LessThanEqualsToken => CompareOp::LessEqual,
            Kind::GreaterThanToken => CompareOp::Greater,
            Kind::GreaterThanEqualsToken => CompareOp::GreaterEqual,
            Kind::EqualsEqualsToken | Kind::EqualsEqualsEqualsToken => CompareOp::Equal,
            Kind::ExclamationEqualsToken | Kind::ExclamationEqualsEqualsToken => {
                CompareOp::NotEqual
            }
            _ => bail!("loop condition supports <, <=, > and >="),
        };
        let left = self.expression(binary.left())?;
        let right = self.expression(binary.right())?;
        if left.ty == Type::Null || right.ty == Type::Null {
            ensure!(
                matches!(
                    binary.operator_token().kind(),
                    Kind::EqualsEqualsEqualsToken | Kind::ExclamationEqualsEqualsToken
                ),
                "nullable values require strict null equality"
            );
            let value = if left.ty == Type::Null { right } else { left };
            ensure!(
                matches!(
                    value.ty,
                    Type::Null
                        | Type::Number
                        | Type::Nullable(_)
                        | Type::Record(_)
                        | Type::String
                        | Type::Buffer(_)
                ),
                "null comparison requires a nullable value"
            );
            if let Some(site) = value.ty.record_id() {
                self.facts
                    .connect(&Type::Record(site), &Type::Record(site), true)?;
            }
            return Ok(Condition::IsNull {
                value,
                negate: matches!(op, CompareOp::NotEqual),
            });
        }
        require_number(&left)?;
        require_number(&right)?;
        Ok(Condition::Compare { op, left, right })
    }

    fn buffer_access(&mut self, node: P<Node>) -> Result<(Expression, Expression)> {
        ensure!(
            node.kind() == Kind::ElementAccessExpression,
            "buffer indexing required"
        );
        let access = node.as_element_access_expression();
        ensure!(
            access.question_dot_token().is_none(),
            "optional indexing unsupported"
        );
        let buffer = self.expression(access.expression())?;
        ensure!(
            matches!(buffer.ty, Type::Buffer(_)),
            "indexing requires a fixed Float64Array"
        );
        let index = self.expression(access.argument_expression())?;
        require_number(&index)?;
        Ok((buffer, index))
    }

    fn call(
        &mut self,
        name: &str,
        args: &[P<Node>],
        receiver: Option<Expression>,
    ) -> Result<Expression> {
        let signature = self
            .signatures
            .get(name)
            .context("only direct calls to known typed functions/methods supported")?
            .clone();
        ensure!(
            args.len() + usize::from(receiver.is_some()) == signature.parameters.len(),
            "argument count mismatch"
        );
        let mut arguments: Vec<_> = receiver.into_iter().collect();
        for &arg in args {
            let expected = &signature.parameters[arguments.len()];
            arguments.push(self.expression_as(arg, expected)?);
        }
        for (value, expected) in arguments.iter().zip(&signature.parameters) {
            self.facts.connect(expected, &value.ty, true)?;
        }
        Ok(Expression {
            ty: signature.result,
            kind: ExpressionKind::Call {
                function: signature.id,
                arguments,
            },
        })
    }

    fn expression_as(&mut self, node: P<Node>, expected: &Type) -> Result<Expression> {
        if node.kind() == Kind::ParenthesizedExpression {
            return self.expression_as(node.expression().unwrap(), expected);
        }
        let expected = if let Type::Nullable(inner) = expected {
            inner.as_ref()
        } else {
            expected
        };
        if node.kind() != Kind::ObjectLiteralExpression {
            return self.expression(node);
        }
        let Type::Record(site) = expected else {
            return self.expression(node);
        };
        let layout = self.facts.records[*site].clone();
        ensure!(
            self.facts.shapes[layout.shape].class.is_none(),
            "class instances require new"
        );
        let mut names = BTreeSet::new();
        let mut fields = Vec::new();
        let mut values = Vec::new();
        for &property in node
            .as_object_literal_expression()
            .properties()
            .get()
            .nodes()
        {
            ensure!(
                property.kind() == Kind::PropertyAssignment,
                "only explicit object properties supported"
            );
            let property = property.as_property_assignment();
            let name = identifier(property.name())?;
            ensure!(
                name != "__proto__" && names.insert(name),
                "prototype setters and duplicate properties unsupported"
            );
            let ty = &layout
                .fields
                .iter()
                .find(|(n, _)| n == name)
                .context("unknown record field")?
                .1;
            let value = self.expression_as(property.initializer(), ty)?;
            self.facts.connect(ty, &value.ty, false)?;
            fields.push((
                name.into(),
                if matches!(ty, Type::Nullable(_)) {
                    ty.clone()
                } else {
                    value.ty.clone()
                },
            ));
            values.push(value);
        }
        ensure!(
            fields.len() == layout.fields.len(),
            "record fields must match exactly"
        );
        let site = self.facts.record(node.pos().to_string(), fields, true)?;
        Ok(Expression {
            ty: Type::Record(site),
            kind: ExpressionKind::NewRecord { site, values },
        })
    }

    fn expression(&mut self, node: P<Node>) -> Result<Expression> {
        let expression = self
            .expression_inner(node)
            .with_context(|| format!("lowering {:?} at byte {}", node.kind(), node.pos()))?;
        let checked = self.checker.get_type_at_location(node);
        let flags = checked.get().flags();
        let expected = match expression.ty {
            Type::Void => TypeFlags::Void,
            Type::Null => TypeFlags::Null,
            Type::Nullable(_) => {
                TypeFlags::Union
                    | TypeFlags::Object
                    | TypeFlags::NumberLike
                    | TypeFlags::StringLike
                    | TypeFlags::Null
            }
            Type::Number => TypeFlags::NumberLike,
            Type::String => TypeFlags::StringLike,
            Type::Record(_) | Type::Array { .. } | Type::Buffer(_) => TypeFlags::Object,
        };
        ensure!(
            checked_type_agrees(checked.get(), expected)
                || node.kind() == Kind::ThisKeyword
                    && flags.intersects(TypeFlags::TypeParameter)
                    && !flags.intersects(TypeFlags::AnyOrUnknown),
            "checked type {flags:?} disagrees with proven value at byte {}",
            node.pos()
        );
        Ok(expression)
    }

    fn expression_inner(&mut self, node: P<Node>) -> Result<Expression> {
        let (ty, kind) = match node.kind() {
            Kind::NullKeyword => (Type::Null, ExpressionKind::Null),
            Kind::ConditionalExpression => {
                let conditional = node.as_conditional_expression();
                let condition = self.condition(conditional.condition())?;
                let outer = self.nonnull.clone();
                refine_null(&condition, true, &mut self.nonnull);
                let yes = self.expression(conditional.when_true())?;
                self.nonnull = outer.clone();
                refine_null(&condition, false, &mut self.nonnull);
                let no = self.expression(conditional.when_false())?;
                self.nonnull = outer;
                require_number(&yes)?;
                require_number(&no)?;
                (
                    Type::Number,
                    ExpressionKind::Conditional {
                        condition: Box::new(condition),
                        yes: Box::new(yes),
                        no: Box::new(no),
                    },
                )
            }
            Kind::NewExpression => {
                let call = node.as_new_expression();
                let name = identifier(call.expression())?;
                if self.facts.classes.contains_key(name) {
                    ensure!(
                        call.type_arguments().is_none(),
                        "generic class construction unsupported"
                    );
                    let args = call
                        .arguments()
                        .map(|a| a.get().nodes())
                        .unwrap_or_default();
                    return self.call(&format!("{name}.new"), args, None);
                }
                ensure!(
                    identifier(call.expression())? == "Float64Array"
                        && call.type_arguments().is_none(),
                    "only new Float64Array(constant length) supported"
                );
                let args = call
                    .arguments()
                    .context("Float64Array requires a length")?
                    .get()
                    .nodes();
                ensure!(args.len() == 1, "Float64Array requires one constant length");
                let value = self.expression(args[0])?;
                require_number(&value)?;
                let length = numeric_constant(&value, &self.constants)
                    .context("buffer length must be a constant numeric expression")?;
                ensure!(
                    length >= 0.0 && length.fract() == 0.0,
                    "buffer length must be a nonnegative integer"
                );
                ensure!(
                    length <= (1 << 30) as f64,
                    "buffer length exceeds resource limit"
                );
                let length = length as u32;
                let id = self.facts.buffer(Some(length));
                (Type::Buffer(id), ExpressionKind::NewBuffer { id, length })
            }
            Kind::NumericLiteral => (
                Type::Number,
                ExpressionKind::Number(
                    node.text()
                        .parse::<f64>()
                        .context("unsupported numeric literal")?,
                ),
            ),
            Kind::StringLiteral => (Type::String, ExpressionKind::String(node.text().into())),
            Kind::Identifier | Kind::ThisKeyword => {
                let key = if node.kind() == Kind::ThisKeyword {
                    "this"
                } else {
                    node.text()
                };
                if let Some(value) = self.globals.get(key) {
                    return Ok(Expression {
                        ty: Type::Number,
                        kind: ExpressionKind::Number(*value),
                    });
                }
                let id = *self
                    .bindings
                    .get(key)
                    .context("unbound local: closures and global reads unsupported")?;
                let ty = self.function.locals[id].ty.clone();
                if let Type::Nullable(inner) = &ty
                    && self.nonnull.contains(&id)
                {
                    return Ok(Expression {
                        ty: *inner.clone(),
                        kind: ExpressionKind::Narrowed(Box::new(Expression {
                            ty,
                            kind: ExpressionKind::Local(id),
                        })),
                    });
                }
                (ty, ExpressionKind::Local(id))
            }
            Kind::ParenthesizedExpression => return self.expression(node.expression().unwrap()),
            Kind::ElementAccessExpression => {
                let (buffer, index) = self.buffer_access(node)?;
                (
                    Type::Number,
                    ExpressionKind::BufferRead {
                        buffer: Box::new(buffer),
                        index: Box::new(index),
                    },
                )
            }
            Kind::PrefixUnaryExpression => {
                let unary = node.as_prefix_unary_expression();
                ensure!(
                    matches!(unary.operator(), Kind::PlusToken | Kind::MinusToken),
                    "unsupported unary operator"
                );
                let mut value = self.expression(unary.operand())?;
                if value.ty == Type::String {
                    value = if let ExpressionKind::String(text) = &value.kind
                        && !text.is_empty()
                        && text.bytes().all(|b| b.is_ascii_digit())
                    {
                        Expression {
                            ty: Type::Number,
                            kind: ExpressionKind::Number(
                                text.parse().context("decimal string conversion")?,
                            ),
                        }
                    } else {
                        Expression {
                            ty: Type::Number,
                            kind: ExpressionKind::ToNumber(Box::new(value)),
                        }
                    };
                }
                require_number(&value)?;
                if unary.operator() == Kind::PlusToken {
                    return Ok(value);
                }
                (Type::Number, ExpressionKind::Negate(Box::new(value)))
            }
            Kind::BinaryExpression => {
                let binary = node.as_binary_expression();
                if binary.operator_token().kind() == Kind::QuestionQuestionToken {
                    ensure!(
                        binary.right().kind() == Kind::NumericLiteral
                            && binary.right().text() == "0",
                        "only proven buffer[index] ?? 0 is supported"
                    );
                    let (buffer, index) = self.buffer_access(binary.left())?;
                    return Ok(Expression {
                        ty: Type::Number,
                        kind: ExpressionKind::BufferRead {
                            buffer: Box::new(buffer),
                            index: Box::new(index),
                        },
                    });
                }
                if binary.operator_token().kind() == Kind::BarToken {
                    ensure!(
                        binary.right().kind() == Kind::NumericLiteral
                            && binary.right().text() == "0",
                        "only the JS ToInt32 idiom value | 0 is supported"
                    );
                    let value = self.expression(binary.left())?;
                    require_number(&value)?;
                    return Ok(Expression {
                        ty: Type::Number,
                        kind: ExpressionKind::ToInt32(Box::new(value)),
                    });
                }
                let op = match binary.operator_token().kind() {
                    Kind::PlusToken => BinaryOp::Add,
                    Kind::MinusToken => BinaryOp::Subtract,
                    Kind::AsteriskToken => BinaryOp::Multiply,
                    Kind::SlashToken => BinaryOp::Divide,
                    Kind::LessThanLessThanToken => BinaryOp::ShiftLeft,
                    _ => bail!(
                        "unsupported binary operator; assignments are supported only as statements"
                    ),
                };
                let left = self.expression(binary.left())?;
                let right = self.expression(binary.right())?;
                ensure!(
                    matches!(left.ty, Type::Number | Type::String)
                        && matches!(right.ty, Type::Number | Type::String),
                    "object coercion unsupported"
                );
                let strings = left.ty == Type::String || right.ty == Type::String;
                ensure!(
                    !strings || matches!(op, BinaryOp::Add),
                    "string coercion only supported for +"
                );
                (
                    if strings { Type::String } else { Type::Number },
                    ExpressionKind::Binary(op, Box::new(left), Box::new(right)),
                )
            }
            Kind::CallExpression => {
                let call = node.as_call_expression();
                ensure!(
                    call.question_dot_token().is_none() && call.type_arguments().is_none(),
                    "optional/generic calls unsupported"
                );
                if call.expression().kind() == Kind::PropertyAccessExpression {
                    let property = call.expression().as_property_access_expression();
                    ensure!(
                        property.question_dot_token().is_none(),
                        "optional methods unsupported"
                    );
                    if property.expression().kind() == Kind::Identifier
                        && property.expression().text() == "Math"
                    {
                        ensure!(
                            identifier(property.name())? == "sqrt",
                            "only Math.sqrt is a supported intrinsic"
                        );
                        let args = call.arguments().get().nodes();
                        ensure!(args.len() == 1, "Math.sqrt requires one argument");
                        let value = self.expression(args[0])?;
                        require_number(&value)?;
                        return Ok(Expression {
                            ty: Type::Number,
                            kind: ExpressionKind::Sqrt(Box::new(value)),
                        });
                    }
                    let object = self.expression(property.expression())?;
                    let object = nonnull_reference(object);
                    let Type::Record(site) = object.ty else {
                        bail!("method requires a class instance")
                    };
                    let class = self.facts.shapes[self.facts.records[site].shape]
                        .class
                        .as_ref()
                        .context("only class methods supported")?;
                    return self.call(
                        &format!("{class}.{}", identifier(property.name())?),
                        call.arguments().get().nodes(),
                        Some(object),
                    );
                }
                return self.call(
                    identifier(call.expression())?,
                    call.arguments().get().nodes(),
                    None,
                );
            }
            Kind::ObjectLiteralExpression => {
                let mut names = BTreeSet::new();
                let mut fields = Vec::new();
                let mut values = Vec::new();
                for &property in node
                    .as_object_literal_expression()
                    .properties()
                    .get()
                    .nodes()
                {
                    ensure!(
                        property.kind() == Kind::PropertyAssignment,
                        "only explicit object properties supported"
                    );
                    let property = property.as_property_assignment();
                    let name = identifier(property.name())?;
                    ensure!(
                        name != "__proto__" && names.insert(name),
                        "prototype setters and duplicate properties unsupported"
                    );
                    let value = self.expression(property.initializer())?;
                    fields.push((name.into(), value.ty.clone()));
                    values.push(value);
                }
                let site = self.facts.record(node.pos().to_string(), fields, true)?;
                (
                    Type::Record(site),
                    ExpressionKind::NewRecord { site, values },
                )
            }
            Kind::PropertyAccessExpression => {
                let property = node.as_property_access_expression();
                ensure!(
                    property.question_dot_token().is_none(),
                    "optional access unsupported"
                );
                let name = identifier(property.name())?;
                let object = self.expression(property.expression())?;
                let object = nonnull_reference(object);
                if matches!(object.ty, Type::Buffer(_)) {
                    ensure!(name == "length", "only buffer.length is supported");
                    return Ok(Expression {
                        ty: Type::Number,
                        kind: ExpressionKind::BufferLength(Box::new(object)),
                    });
                }
                if matches!(object.ty, Type::Array { .. }) {
                    ensure!(
                        name == "length",
                        "only collection.length is a supported collection property"
                    );
                    return Ok(Expression {
                        ty: Type::Number,
                        kind: ExpressionKind::ArrayLength(Box::new(object)),
                    });
                }
                let Type::Record(site) = object.ty else {
                    bail!("property access requires a locally proven record");
                };
                let index = self.facts.records[site]
                    .fields
                    .iter()
                    .position(|(key, _)| key == name)
                    .context("property is not a known own field")?;
                (
                    self.facts.records[site].fields[index].1.clone(),
                    ExpressionKind::Field {
                        object: Box::new(object),
                        index,
                    },
                )
            }
            _ => bail!(
                "unsupported expression {:?}; assertions, any and dynamic code are not escape hatches",
                node.kind()
            ),
        };
        Ok(Expression { ty, kind })
    }
}

fn nonnull_reference(value: Expression) -> Expression {
    if let Type::Nullable(inner) = &value.ty
        && !matches!(inner.as_ref(), Type::Number)
    {
        Expression {
            ty: *inner.clone(),
            kind: ExpressionKind::NonNull(Box::new(value)),
        }
    } else {
        value
    }
}

fn refine_null(condition: &Condition, truth: bool, facts: &mut BTreeSet<LocalId>) {
    fn local(value: &Expression) -> Option<LocalId> {
        match &value.kind {
            ExpressionKind::Local(id) => Some(*id),
            ExpressionKind::NonNull(v) | ExpressionKind::Narrowed(v) => local(v),
            _ => None,
        }
    }
    match condition {
        Condition::IsNull { value, negate } => {
            if let Some(id) = local(value) {
                if truth == *negate {
                    facts.insert(id);
                } else {
                    facts.remove(&id);
                }
            }
        }
        Condition::And(a, b) if truth => {
            refine_null(a, true, facts);
            refine_null(b, true, facts);
        }
        Condition::Or(a, b) if !truth => {
            refine_null(a, false, facts);
            refine_null(b, false, facts);
        }
        _ => {}
    }
}

fn exits(body: &[Statement]) -> bool {
    match body.last() {
        Some(Statement::Return(_)) => true,
        Some(Statement::Block(body)) => exits(body),
        Some(Statement::If {
            then_body,
            else_body,
            ..
        }) => exits(then_body) && exits(else_body),
        _ => false,
    }
}

fn is_update(node: P<Node>) -> bool {
    node.kind() == Kind::PostfixUnaryExpression
        || (node.kind() == Kind::PrefixUnaryExpression
            && matches!(
                node.as_prefix_unary_expression().operator(),
                Kind::PlusPlusToken | Kind::MinusMinusToken
            ))
        || (node.kind() == Kind::BinaryExpression
            && matches!(
                node.as_binary_expression().operator_token().kind(),
                Kind::EqualsToken
                    | Kind::PlusEqualsToken
                    | Kind::MinusEqualsToken
                    | Kind::AsteriskEqualsToken
                    | Kind::SlashEqualsToken
            ))
}

fn is_console_log(node: P<Node>) -> bool {
    if node.kind() != Kind::CallExpression {
        return false;
    }
    let target = node.as_call_expression().expression();
    if target.kind() != Kind::PropertyAccessExpression {
        return false;
    }
    let property = target.as_property_access_expression();
    property.question_dot_token().is_none()
        && property.expression().kind() == Kind::Identifier
        && property.expression().text() == "console"
        && property.name().text() == "log"
}

#[cfg(test)]
pub(crate) mod tests {
    /// Compile `source` with both strict native pipelines (standalone and
    /// linked against the cached script runtime), validate and run each, and
    /// require the same stdout from both.
    pub(crate) fn run_native(source: &str) -> String {
        let standalone = crate::compile_native(source)
            .unwrap_or_else(|error| panic!("compile_native failed: {error:#}\n{source}"));
        wasmtime::Module::validate(crate::units::testing::engine(), &standalone.wasm).unwrap();
        let standalone = crate::execute(&standalone.wasm).unwrap().stdout;
        let linked = crate::compile_native_linked(source)
            .unwrap_or_else(|error| panic!("compile_native_linked failed: {error:#}\n{source}"));
        wasmtime::Module::validate(crate::units::testing::engine(), &linked.wasm).unwrap();
        let linked = crate::units::testing::try_run_unit(&linked.wasm, None).unwrap();
        assert_eq!(standalone, linked, "standalone and linked native output differ");
        standalone
    }

    /// The error from strict native compilation; both pipelines must reject.
    pub(crate) fn native_error(source: &str) -> String {
        let error = match crate::compile_native(source) {
            Ok(_) => panic!("compile_native accepted\n{source}"),
            Err(error) => format!("{error:#}"),
        };
        assert!(
            crate::compile_native_linked(source).is_err(),
            "compile_native_linked accepted\n{source}"
        );
        error
    }

    #[test]
    fn native_ir_numeric_literal_union_conditionals_agree_with_checker() {
        let source = r#"
            function sign(a: number): number {
                return a > 0 ? 1 : -1;
            }
            function sign3(a: number): number {
                return a > 0 ? 1 : a < 0 ? -1 : 0;
            }
            function flag(a: number): number {
                const x: number = a === 1 ? 1 : 0;
                const y = a === 1 ? 10 : 20;
                return x + y;
            }
            function half(a: number): number {
                return (a > 0 ? 0.5 : -2.5) * 2;
            }
            console.log(sign(2));
            console.log(sign(-3));
            console.log(sign3(4));
            console.log(sign3(-4));
            console.log(sign3(0));
            console.log(flag(1));
            console.log(flag(3));
            console.log(half(1));
            console.log(half(-1));
        "#;
        assert_eq!(run_native(source), "1\n-1\n1\n-1\n0\n11\n20\n1\n-5\n");
    }

    #[test]
    fn native_ir_literal_union_annotations_are_rejected_by_type_syntax() {
        // Literal types in annotations are outside the native type syntax;
        // they fail there, not in checker agreement.
        let error = native_error("function f(x: 1 | 2): number { return x; } console.log(f(2));");
        assert!(error.contains("only null literal types supported"), "{error}");
    }

    #[test]
    fn native_ir_checked_type_agreement_inspects_union_members() {
        use tsrs_checker::TypeFlags;
        // The IR cannot express casts, so check agreement directly on the
        // checker's types for each parameter of `f`.
        let source = r#"
            function f(a: number, n: 1 | -1, e: 1 | 2 | 3.5, s: string | number,
                u: number | undefined, t: 1 | "a", b: 1 | true, x: any, y: unknown,
                z: never, q: "a" | "b", r: number | null, flag: boolean): void {}
        "#;
        let expected = [
            ("a", true, false),
            ("n", true, false),
            ("e", true, false),
            ("s", false, false),
            ("u", false, false),
            ("t", false, false),
            ("b", false, false),
            ("x", false, false),
            ("y", false, false),
            ("z", true, true),
            ("q", false, true),
            ("r", false, false),
            ("flag", false, false),
        ];
        std::thread::Builder::new()
            .stack_size(16 * 1024 * 1024)
            .spawn(move || {
                let region = tsrs_core::arena::Region::new(1 << 20);
                let _scope = region.enter();
                let checked = crate::frontend::check(source).unwrap();
                let mut checker = checked
                    .program
                    .get_type_checker_for_file(&checked.context, checked.file);
                let function = checked.file.get().statements().get().nodes()[0];
                let parameters = function.as_function_declaration().parameters().unwrap();
                let actual: Vec<_> = parameters
                    .get()
                    .nodes()
                    .iter()
                    .map(|&parameter| {
                        let name = parameter.as_parameter_declaration().name();
                        let ty = checker.get_type_at_location(name).get();
                        (
                            super::identifier(name).unwrap().to_string(),
                            super::checked_type_agrees(ty, TypeFlags::NumberLike),
                            super::checked_type_agrees(ty, TypeFlags::StringLike),
                        )
                    })
                    .collect();
                let expected: Vec<_> = expected
                    .iter()
                    .map(|&(n, number, string)| (n.to_string(), number, string))
                    .collect();
                assert_eq!(actual, expected);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn native_ir_values_narrowed_to_never_are_accepted() {
        let source = r#"
            function testNull(p: number | null): number {
                let a: number | null = p;
                let res: number = 0;
                if (a !== null) {
                    a = null;
                }
                if (a !== null) {
                    res = res + a;
                }
                return res;
            }
            console.log(testNull(1));
            console.log(testNull(null));
        "#;
        assert_eq!(run_native(source), "0\n0\n");
    }
}
