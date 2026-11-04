//! Frozen comparison path from before native record layouts. The original AST
//! lowering is retained so the measured hybrid baseline does not change with IR
//! emission improvements. New sources must first pass the shared IR checks.
//! Representation selection is based on checked types AND locally proven origins.
//! In particular, a TS annotation never causes an unchecked cast from anyref to f64.
use std::collections::BTreeMap;

use anyhow::{Context, Result, bail, ensure};
use jawsm::WasmTranslator;
use tarnik_ast::{Nullable, WasmType, WatFunction, WatInstruction as W};
use tsrs_ast::{Kind, Node, NodeFlags, SourceFile};
use tsrs_checker::{Checker, TypeFlags};
use tsrs_core::P;

#[derive(Clone, Debug)]
enum Shape {
    Number,
    String,
    Record(BTreeMap<String, Shape>),
}

#[derive(Clone)]
struct Value {
    shape: Shape,
    unboxed: bool,
}

impl Value {
    fn number() -> Self {
        Self {
            shape: Shape::Number,
            unboxed: true,
        }
    }
    fn boxed(shape: Shape) -> Self {
        Self {
            shape,
            unboxed: false,
        }
    }
    fn wasm_type(&self) -> WasmType {
        if self.unboxed {
            WasmType::F64
        } else {
            WasmType::Anyref
        }
    }
}

#[derive(Clone)]
struct Signature {
    wasm_name: String,
    parameters: usize,
}

#[derive(Clone)]
struct Binding {
    local: String,
    value: Value,
    mutable: bool,
}

pub fn lower(
    file: P<SourceFile>,
    checker: &mut Checker,
    translator: &mut WasmTranslator,
) -> Result<Vec<(String, String)>> {
    let statements = file.get().statements().get().nodes();
    let mut signatures = BTreeMap::new();
    for &node in statements {
        if node.kind() != Kind::FunctionDeclaration {
            continue;
        }
        let function = node.as_function_declaration();
        let name = identifier(
            function
                .name()
                .context("anonymous declaration unsupported")?,
        )?;
        ensure!(name != "console", "console is reserved");
        ensure!(
            function.modifiers().is_none()
                && function.type_parameters().is_none()
                && function.asterisk_token().is_none(),
            "function modifiers, generics and generators unsupported"
        );
        require_number_annotation(function.type_())?;
        let parameters = function
            .parameters()
            .map(|p| p.get().nodes())
            .unwrap_or_default();
        for &parameter in parameters {
            let p = parameter.as_parameter_declaration();
            identifier(p.name())?;
            require_number_annotation(p.type_())?;
            ensure!(
                p.initializer().is_none()
                    && p.question_token().is_none()
                    && p.dot_dot_dot_token().is_none()
                    && p.modifiers().is_none(),
                "default, optional, rest and modified parameters unsupported"
            );
        }
        let signature = Signature {
            wasm_name: format!("$typed_fn_{}", signatures.len()),
            parameters: parameters.len(),
        };
        ensure!(
            signatures.insert(name.into(), signature).is_none(),
            "function overloads unsupported"
        );
    }

    let mut listings = Vec::new();
    for &node in statements {
        if node.kind() != Kind::FunctionDeclaration {
            continue;
        }
        let declaration = node.as_function_declaration();
        let name = identifier(declaration.name().unwrap())?;
        let signature = &signatures[name];
        let mut function = WatFunction::new(signature.wasm_name.trim_start_matches('$'));
        function.add_result(WasmType::F64);
        let mut locals = BTreeMap::new();
        for (index, &parameter) in declaration
            .parameters()
            .map(|p| p.get().nodes())
            .unwrap_or_default()
            .iter()
            .enumerate()
        {
            let parameter = parameter.as_parameter_declaration();
            let name = identifier(parameter.name())?;
            ensure!(
                !signatures.contains_key(name) && name != "console",
                "shadowing functions or console unsupported"
            );
            let local = format!("$p{index}");
            function.add_param(&local, &WasmType::F64);
            locals.insert(
                name.into(),
                Binding {
                    local,
                    value: Value::number(),
                    mutable: false,
                },
            );
        }
        let body = declaration.body().context("function must have a body")?;
        ensure!(
            body.kind() == Kind::Block,
            "function must have a block body"
        );
        let body_statements = body.statements();
        ensure!(
            body_statements
                .last()
                .is_some_and(|n| n.kind() == Kind::ReturnStatement),
            "numeric function must end with return"
        );
        let mut lowering = Lowering {
            checker,
            translator,
            signatures: &signatures,
            function: &mut function,
            locals,
            next_loop: 0,
        };
        for (i, &statement) in body_statements.iter().enumerate() {
            if statement.kind() == Kind::ReturnStatement {
                ensure!(
                    i + 1 == body_statements.len(),
                    "only a final return is supported"
                );
                let value = lowering
                    .expression(statement.expression().context("return requires a number")?)?;
                lowering.unbox_number(&value)?;
                lowering.emit(W::Return);
            } else {
                lowering.statement(statement)?;
            }
        }
        listings.push((name.into(), function.to_string()));
        translator.module.add_function(function);
    }

    // Keep user locals separate from the names and scopes generated for the prelude.
    let mut main = WatFunction::new("typed_main");
    let mut lowering = Lowering {
        checker,
        translator,
        signatures: &signatures,
        function: &mut main,
        locals: BTreeMap::new(),
        next_loop: 0,
    };
    for &node in statements {
        if node.kind() != Kind::FunctionDeclaration {
            lowering.statement(node)?;
        }
    }
    translator.module.add_function(main);
    translator
        .function_stack
        .last_mut()
        .unwrap()
        .add_instruction(W::call("$typed_main"));
    Ok(listings)
}

fn identifier(node: P<Node>) -> Result<&'static str> {
    ensure!(
        node.kind() == Kind::Identifier,
        "only simple identifiers are supported"
    );
    Ok(node.text())
}

fn require_number_annotation(node: Option<P<Node>>) -> Result<()> {
    ensure!(
        node.is_some_and(|n| n.kind() == Kind::NumberKeyword),
        "function signatures require explicit number types"
    );
    Ok(())
}

struct Lowering<'a> {
    checker: &'a mut Checker,
    translator: &'a mut WasmTranslator,
    signatures: &'a BTreeMap<String, Signature>,
    function: &'a mut WatFunction,
    locals: BTreeMap<String, Binding>,
    next_loop: usize,
}

impl Lowering<'_> {
    fn emit(&mut self, instruction: W) {
        self.function.add_instruction(instruction);
    }

    fn box_value(&mut self, value: &Value) {
        if value.unboxed {
            self.emit(W::call("$new_number"));
        }
    }

    /// Shape::Number comes from validated parameters, numeric operations, or
    /// known own fields of closed records. Property writes and escaping records
    /// to unknown code remain forbidden, including through aliases. The Wasm
    /// cast is therefore justified by provenance, not by a TS annotation alone.
    fn unbox_number(&mut self, value: &Value) -> Result<()> {
        ensure!(
            matches!(value.shape, Shape::Number),
            "a proven numeric value is required"
        );
        if !value.unboxed {
            self.emit(W::ref_cast(WasmType::Ref(
                "$Number".into(),
                Nullable::False,
            )));
            self.emit(W::struct_get("$Number", "$value"));
        }
        Ok(())
    }

    fn declarations(&mut self, list: P<Node>) -> Result<()> {
        ensure!(
            list.kind() == Kind::VariableDeclarationList,
            "declaration list required"
        );
        let constant = list.flags().contains(NodeFlags::Const);
        let mutable = list.flags().contains(NodeFlags::Let);
        ensure!(
            constant || mutable,
            "only const and numeric let declarations are supported"
        );
        for &declaration in list
            .as_variable_declaration_list()
            .declarations()
            .get()
            .nodes()
        {
            let declaration = declaration.as_variable_declaration();
            let name = identifier(declaration.name())?;
            ensure!(
                name != "console"
                    && !self.signatures.contains_key(name)
                    && !self.locals.contains_key(name),
                "shadowing or redeclaring {name} unsupported"
            );
            if let Some(annotation) = declaration.type_() {
                ensure!(
                    matches!(annotation.kind(), Kind::NumberKeyword | Kind::StringKeyword),
                    "only number/string local annotations supported; any and assertions are forbidden"
                );
            }
            let mut value = self.expression(
                declaration
                    .initializer()
                    .context("binding requires an initializer")?,
            )?;
            if mutable {
                self.unbox_number(&value)
                    .context("let bindings must remain numeric")?;
                value = Value::number();
            }
            let local = self.function.add_local("$value", value.wasm_type());
            self.emit(W::local_set(&local));
            self.locals.insert(
                name.into(),
                Binding {
                    local: local.to_string(),
                    value,
                    mutable,
                },
            );
        }
        Ok(())
    }

    fn is_update(node: P<Node>) -> bool {
        node.kind() == Kind::PostfixUnaryExpression
            || (node.kind() == Kind::BinaryExpression
                && matches!(
                    node.as_binary_expression().operator_token().kind(),
                    Kind::EqualsToken | Kind::PlusEqualsToken | Kind::MinusEqualsToken
                ))
    }

    fn update(&mut self, node: P<Node>) -> Result<()> {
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
            _ => bail!("loop increment must update a numeric let binding"),
        };
        let name = identifier(target).context("property mutation is forbidden")?;
        let binding = self
            .locals
            .get(name)
            .cloned()
            .context("unbound assignment target")?;
        ensure!(binding.mutable, "only numeric let bindings can be assigned");
        ensure!(
            matches!(
                op,
                Kind::EqualsToken
                    | Kind::PlusEqualsToken
                    | Kind::MinusEqualsToken
                    | Kind::PlusPlusToken
                    | Kind::MinusMinusToken
            ),
            "unsupported update operator"
        );
        if op != Kind::EqualsToken {
            self.emit(W::local_get(&binding.local));
        }
        if let Some(rhs) = rhs {
            let value = self.expression(rhs)?;
            self.unbox_number(&value)?;
        } else {
            self.emit(W::f64_const(1.0));
        }
        match op {
            Kind::PlusEqualsToken | Kind::PlusPlusToken => self.emit(W::F64Add),
            Kind::MinusEqualsToken | Kind::MinusMinusToken => self.emit(W::F64Sub),
            _ => {}
        }
        self.emit(W::local_set(binding.local));
        Ok(())
    }

    fn condition(&mut self, node: P<Node>) -> Result<()> {
        ensure!(
            node.kind() == Kind::BinaryExpression,
            "loop condition must compare numbers"
        );
        let binary = node.as_binary_expression();
        let instruction = match binary.operator_token().kind() {
            Kind::LessThanToken => W::F64Lt,
            Kind::LessThanEqualsToken => W::F64Le,
            Kind::GreaterThanToken => W::F64Gt,
            Kind::GreaterThanEqualsToken => W::F64Ge,
            _ => bail!("loop condition supports <, <=, > and >="),
        };
        for operand in [binary.left(), binary.right()] {
            let value = self.expression(operand)?;
            self.unbox_number(&value)?;
        }
        self.emit(instruction);
        Ok(())
    }

    fn for_loop(&mut self, node: P<Node>) -> Result<()> {
        let statement = node.as_for_statement();
        let outer = self.locals.clone();
        self.declarations(
            statement
                .initializer()
                .context("for requires a numeric let initializer")?,
        )?;
        let id = self.next_loop;
        self.next_loop += 1;
        let done = format!("$typed_loop_done_{id}");
        let again = format!("$typed_loop_{id}");
        let start = self.function.body.borrow().len();
        self.condition(statement.condition().context("for requires a condition")?)?;
        self.emit(W::I32Eqz);
        self.emit(W::br_if(&done));
        ensure!(
            statement.statement().kind() == Kind::Block,
            "for requires a block body"
        );
        self.statement(statement.statement())?;
        self.update(
            statement
                .incrementor()
                .context("for requires an increment")?,
        )?;
        self.emit(W::br(&again));
        let body = self.function.body.borrow_mut().split_off(start);
        self.emit(W::block(
            done,
            Default::default(),
            vec![W::r#loop(again, body)],
        ));
        self.locals = outer;
        Ok(())
    }

    fn statement(&mut self, node: P<Node>) -> Result<()> {
        match node.kind() {
            Kind::VariableStatement => {
                let statement = node.as_variable_statement();
                ensure!(
                    statement.modifiers().is_none(),
                    "variable modifiers unsupported"
                );
                self.declarations(statement.declaration_list())?;
            }
            Kind::Block => {
                let outer = self.locals.clone();
                for &statement in node.statements() {
                    self.statement(statement)?;
                }
                self.locals = outer;
            }
            Kind::ForStatement => self.for_loop(node)?,
            Kind::ExpressionStatement => {
                let expression = node.expression().unwrap();
                if Self::is_update(expression) {
                    self.update(expression)?;
                } else if self.is_console_log(expression) {
                    let call = expression.as_call_expression();
                    ensure!(
                        call.question_dot_token().is_none() && call.type_arguments().is_none(),
                        "optional/generic calls unsupported"
                    );
                    let args = call.arguments().get().nodes();
                    ensure!(args.len() == 1, "console.log requires exactly one argument");
                    let value = self.expression(args[0])?;
                    self.box_value(&value);
                    self.emit(W::call("$create_arguments_1"));
                    self.emit(W::call("$log"));
                } else {
                    self.expression(expression)?;
                    self.emit(W::Drop);
                }
            }
            _ => bail!(
                "unsupported statement {:?} at byte {}",
                node.kind(),
                node.pos()
            ),
        }
        Ok(())
    }

    fn is_console_log(&self, node: P<Node>) -> bool {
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

    fn expression(&mut self, node: P<Node>) -> Result<Value> {
        let value = self
            .expression_inner(node)
            .with_context(|| format!("lowering {:?} at byte {}", node.kind(), node.pos()))?;
        let flags = self.checker.get_type_at_location(node).get().flags();
        let expected = match &value.shape {
            Shape::Number => TypeFlags::NumberLike,
            Shape::String => TypeFlags::StringLike,
            Shape::Record(_) => TypeFlags::Object,
        };
        ensure!(
            flags.intersects(expected) && !flags.intersects(TypeFlags::AnyOrUnknown),
            "checked type {flags:?} disagrees with proven value at byte {}",
            node.pos()
        );
        Ok(value)
    }

    fn expression_inner(&mut self, node: P<Node>) -> Result<Value> {
        match node.kind() {
            Kind::NumericLiteral => {
                let number = node
                    .text()
                    .parse::<f64>()
                    .context("unsupported numeric literal")?;
                self.emit(W::f64_const(number));
                Ok(Value::number())
            }
            Kind::StringLiteral => {
                let (offset, length) = self.translator.insert_data_string(node.text());
                self.emit(W::i32_const(offset));
                self.emit(W::i32_const(length));
                self.emit(W::call("$new_static_string"));
                Ok(Value::boxed(Shape::String))
            }
            Kind::Identifier => {
                let binding = self
                    .locals
                    .get(node.text())
                    .cloned()
                    .context("unbound local: closures and global reads unsupported")?;
                self.emit(W::local_get(binding.local));
                Ok(binding.value)
            }
            Kind::ParenthesizedExpression => self.expression(node.expression().unwrap()),
            Kind::PrefixUnaryExpression => {
                let unary = node.as_prefix_unary_expression();
                ensure!(
                    matches!(unary.operator(), Kind::MinusToken | Kind::PlusToken),
                    "unsupported unary operator"
                );
                let value = self.expression(unary.operand())?;
                self.unbox_number(&value)?;
                if unary.operator() == Kind::MinusToken {
                    self.emit(W::F64Neg);
                }
                Ok(Value::number())
            }
            Kind::BinaryExpression => {
                let binary = node.as_binary_expression();
                let op = binary.operator_token().kind();
                ensure!(
                    matches!(
                        op,
                        Kind::PlusToken | Kind::MinusToken | Kind::AsteriskToken | Kind::SlashToken
                    ),
                    "unsupported binary operator {op:?}; assignments are supported only as statements"
                );
                // Store both operands to preserve evaluation order while choosing representations.
                let left = self.expression(binary.left())?;
                let left_local = self.function.add_local("$left", left.wasm_type());
                self.emit(W::local_set(&left_local));
                let right = self.expression(binary.right())?;
                let right_local = self.function.add_local("$right", right.wasm_type());
                self.emit(W::local_set(&right_local));
                ensure!(
                    matches!(left.shape, Shape::Number | Shape::String)
                        && matches!(right.shape, Shape::Number | Shape::String),
                    "object coercion unsupported"
                );
                let strings =
                    matches!(left.shape, Shape::String) || matches!(right.shape, Shape::String);
                ensure!(
                    !strings || op == Kind::PlusToken,
                    "string coercion only supported for +"
                );
                if !strings {
                    self.emit(W::local_get(left_local));
                    self.unbox_number(&left)?;
                    self.emit(W::local_get(right_local));
                    self.unbox_number(&right)?;
                    self.emit(match op {
                        Kind::PlusToken => W::F64Add,
                        Kind::MinusToken => W::F64Sub,
                        Kind::AsteriskToken => W::F64Mul,
                        _ => W::F64Div,
                    });
                    Ok(Value::number())
                } else {
                    self.emit(W::local_get(left_local));
                    self.box_value(&left);
                    self.emit(W::local_get(right_local));
                    self.box_value(&right);
                    self.emit(W::call(match op {
                        Kind::PlusToken => "$add",
                        Kind::MinusToken => "$sub",
                        Kind::AsteriskToken => "$mul",
                        _ => "$div",
                    }));
                    Ok(Value::boxed(if strings {
                        Shape::String
                    } else {
                        Shape::Number
                    }))
                }
            }
            Kind::CallExpression => {
                let call = node.as_call_expression();
                ensure!(
                    call.question_dot_token().is_none() && call.type_arguments().is_none(),
                    "optional/generic calls unsupported"
                );
                let name = identifier(call.expression())?;
                let signature = self
                    .signatures
                    .get(name)
                    .cloned()
                    .context("only direct calls to known numeric functions supported")?;
                let args = call.arguments().get().nodes();
                ensure!(
                    args.len() == signature.parameters,
                    "argument count mismatch"
                );
                for &arg in args {
                    let value = self.expression(arg)?;
                    self.unbox_number(&value)?;
                }
                self.emit(W::call(signature.wasm_name));
                Ok(Value::number())
            }
            Kind::ObjectLiteralExpression => {
                let mut fields = BTreeMap::new();
                self.emit(W::call("$create_object"));
                let local = self.function.add_local("$object", WasmType::Anyref);
                self.emit(W::local_set(&local));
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
                        name != "__proto__" && !fields.contains_key(name),
                        "prototype setters and duplicate properties unsupported"
                    );
                    let (offset, _) = self.translator.insert_data_string(name);
                    self.emit(W::local_get(&local));
                    self.emit(W::i32_const(offset));
                    let value = self.expression(property.initializer())?;
                    self.box_value(&value);
                    self.emit(W::call("$set_property_value"));
                    fields.insert(name.into(), value.shape);
                }
                self.emit(W::local_get(local));
                Ok(Value::boxed(Shape::Record(fields)))
            }
            Kind::PropertyAccessExpression => {
                let property = node.as_property_access_expression();
                ensure!(
                    property.question_dot_token().is_none(),
                    "optional access unsupported"
                );
                let name = identifier(property.name())?;
                let object = self.expression(property.expression())?;
                let Shape::Record(fields) = object.shape else {
                    bail!("property access requires a locally proven record");
                };
                let shape = fields
                    .get(name)
                    .context("property is not a known own field")?
                    .clone();
                let (offset, _) = self.translator.insert_data_string(name);
                self.emit(W::i32_const(offset));
                self.emit(W::call("$get_property_value"));
                Ok(Value::boxed(shape))
            }
            _ => bail!(
                "unsupported expression {:?}; assertions, any and dynamic code are not escape hatches",
                node.kind()
            ),
        }
    }
}
