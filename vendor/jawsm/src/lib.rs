use boa_ast::{
    declaration::{Binding, Declaration, LexicalDeclaration, VarDeclaration, VariableList},
    expression::{
        access::PropertyAccess,
        literal::{
            ArrayLiteral, Literal, ObjectLiteral, PropertyDefinition, TemplateElement,
            TemplateLiteral,
        },
        operator::{
            assign::AssignTarget,
            binary::{ArithmeticOp, BinaryOp, LogicalOp},
            update::UpdateTarget,
            Assign, Binary, Conditional, Unary, Update,
        },
        Await, Call, Expression, Identifier, New, Optional, OptionalOperationKind, Parenthesized, TaggedTemplate, Yield,
    },
    function::{
        ArrowFunction, AsyncArrowFunction, ClassElement, FormalParameterList, FunctionBody,
        FunctionExpression, GeneratorDeclaration,
    },
    pattern::Pattern,
    property::PropertyName,
    scope::Scope,
    statement::{
        Block, Catch, DoWhileLoop, Finally, ForInLoop, ForLoop, ForOfLoop, If, Return, Statement,
        Switch, Throw, Try, WhileLoop, With,
    },
    visitor::{Visitor, VisitWith},
    StatementListItem,
};
use boa_interner::{Interner, Sym, ToInternedString};
use boa_parser::{Parser, Source};
use rand::{distributions::Alphanumeric, Rng};
use std::{
    collections::{hash_map::Entry, HashMap, HashSet},
    io::Read,
    ops::ControlFlow,
    process::exit,
};
use tarnik_ast::{
    Global, InstructionsList, Nullable, Signature, WasmType, WatFunction, WatInstruction as W,
    WatModule,
};
use utf16string::{LittleEndian, WString};
use velcro::vec;

// Direct eval can resolve the caller's implicit `arguments` binding. Keep
// this scan deliberately conservative: unlike ContainsDirectEval, which
// omits class and object method names because they are outside method bodies,
// a computed method name is evaluated in the enclosing function's scope.
// Seeing any `eval` identifier is a safe false positive (including shadowed
// names and nested ordinary functions) and avoids missing dynamic reads in
// those computed names.
#[doc(hidden)]
pub fn contains_eval_identifier_for_arguments_mapping<N: VisitWith>(node: &N) -> bool {
    #[derive(Debug, Clone, Copy)]
    struct ContainsEvalIdentifier;

    impl<'ast> Visitor<'ast> for ContainsEvalIdentifier {
        type BreakTy = ();

        fn visit_identifier(&mut self, node: &'ast Identifier) -> ControlFlow<Self::BreakTy> {
            if node.sym() == Sym::EVAL {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        }
    }

    node.visit_with(&mut ContainsEvalIdentifier).is_break()
}

/// Whether a default parameter value can be evaluated in the function's own
/// scope, without a parameter environment: it creates no closure (function,
/// arrow, class or method), contains no `yield`, `await`, `super`,
/// `arguments` or `eval` (which could observe or capture the parameter
/// scope), and every name it reads is `allowed` (not a parameter at or after
/// its own position, which would be in its TDZ, and not a name the body
/// declares, which the parameter scope cannot see).
fn default_needs_no_parameter_scope<N: VisitWith>(node: &N, allowed: &dyn Fn(Sym) -> bool) -> bool {
    struct Detector<'a>(&'a dyn Fn(Sym) -> bool);

    impl<'ast> Visitor<'ast> for Detector<'_> {
        type BreakTy = ();

        fn visit_identifier(&mut self, node: &'ast Identifier) -> ControlFlow<Self::BreakTy> {
            let sym = node.sym();
            if sym == Sym::ARGUMENTS || sym == Sym::EVAL || !(self.0)(sym) {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        }
        fn visit_function_expression(&mut self, _: &'ast boa_ast::function::FunctionExpression) -> ControlFlow<()> { ControlFlow::Break(()) }
        fn visit_arrow_function(&mut self, _: &'ast boa_ast::function::ArrowFunction) -> ControlFlow<()> { ControlFlow::Break(()) }
        fn visit_async_arrow_function(&mut self, _: &'ast boa_ast::function::AsyncArrowFunction) -> ControlFlow<()> { ControlFlow::Break(()) }
        fn visit_async_function_expression(&mut self, _: &'ast boa_ast::function::AsyncFunctionExpression) -> ControlFlow<()> { ControlFlow::Break(()) }
        fn visit_generator_expression(&mut self, _: &'ast boa_ast::function::GeneratorExpression) -> ControlFlow<()> { ControlFlow::Break(()) }
        fn visit_async_generator_expression(&mut self, _: &'ast boa_ast::function::AsyncGeneratorExpression) -> ControlFlow<()> { ControlFlow::Break(()) }
        fn visit_class_expression(&mut self, _: &'ast boa_ast::function::ClassExpression) -> ControlFlow<()> { ControlFlow::Break(()) }
        fn visit_object_method_definition(&mut self, _: &'ast boa_ast::expression::literal::ObjectMethodDefinition) -> ControlFlow<()> { ControlFlow::Break(()) }
        fn visit_yield(&mut self, _: &'ast boa_ast::expression::Yield) -> ControlFlow<()> { ControlFlow::Break(()) }
        fn visit_await(&mut self, _: &'ast boa_ast::expression::Await) -> ControlFlow<()> { ControlFlow::Break(()) }
        fn visit_super_call(&mut self, _: &'ast boa_ast::expression::SuperCall) -> ControlFlow<()> { ControlFlow::Break(()) }
        fn visit_super_property_access(&mut self, _: &'ast boa_ast::expression::access::SuperPropertyAccess) -> ControlFlow<()> { ControlFlow::Break(()) }
    }

    !node.visit_with(&mut Detector(allowed)).is_break()
}

/// Whether a reference to `undefined` in this script may resolve to anything
/// but the global object's `undefined`, a non-writable, non-configurable data
/// property whose value is undefined (no global declaration can replace it:
/// lexical ones are early errors, var and function ones leave it unchanged).
/// Only a binding of that name in a scope of this script, `with`, or a direct
/// eval that declares one can intercept the reference. Every identifier that
/// is not an expression reference counts as a possible binding: declared
/// names, parameters, catch and class names, import bindings (module wrappers
/// declare them as vars), and conservatively assignment targets and shorthand
/// properties too. Any `eval(...)` call or `with` statement does as well.
fn may_rebind_undefined(script: &boa_ast::Script, undefined: Sym) -> bool {
    struct Detector(Sym);

    impl<'ast> Visitor<'ast> for Detector {
        type BreakTy = ();

        fn visit_expression(&mut self, node: &'ast Expression) -> ControlFlow<Self::BreakTy> {
            match node {
                Expression::Identifier(_) => ControlFlow::Continue(()),
                _ => node.visit_with(self),
            }
        }

        fn visit_identifier(&mut self, node: &'ast Identifier) -> ControlFlow<Self::BreakTy> {
            if node.sym() == self.0 { ControlFlow::Break(()) } else { ControlFlow::Continue(()) }
        }

        fn visit_call(&mut self, node: &'ast Call) -> ControlFlow<Self::BreakTy> {
            if let Expression::Identifier(identifier) = node.function().flatten() {
                if identifier.sym() == Sym::EVAL {
                    return ControlFlow::Break(());
                }
            }
            node.visit_with(self)
        }

        fn visit_with(&mut self, _: &'ast With) -> ControlFlow<Self::BreakTy> {
            ControlFlow::Break(())
        }
    }

    script.visit_with(&mut Detector(undefined)).is_break()
}

fn expand_derived_field_markers(instructions: &mut InstructionsList, initialization: &[W]) {
    let mut index = 0;
    while index < instructions.len() {
        match instructions[index].clone() {
            W::Call(name) if name == "$fs_derived_field_init_marker" => {
                instructions.splice(index..=index, initialization.iter().cloned());
                index += initialization.len();
            }
            W::Block {
                instructions: nested,
                ..
            }
            | W::Loop {
                instructions: nested,
                ..
            } => {
                expand_derived_field_markers(&mut nested.borrow_mut(), initialization);
                index += 1;
            }
            W::If { then, r#else } => {
                expand_derived_field_markers(&mut then.borrow_mut(), initialization);
                if let Some(otherwise) = r#else {
                    expand_derived_field_markers(&mut otherwise.borrow_mut(), initialization);
                }
                index += 1;
            }
            W::Try {
                try_block,
                catches,
                catch_all,
            } => {
                expand_derived_field_markers(&mut try_block.borrow_mut(), initialization);
                for (_, block) in catches {
                    expand_derived_field_markers(&mut block.borrow_mut(), initialization);
                }
                if let Some(block) = catch_all {
                    expand_derived_field_markers(&mut block.borrow_mut(), initialization);
                }
                index += 1;
            }
            _ => index += 1,
        }
    }
}

// Field initializers resolve names in their own class-side environment, never
// in the constructor's parameters/vars. Rebind only this instruction tree;
// nested function definitions already take the scope their creation captures.
fn rebind_field_scope(instructions: &mut InstructionsList, scope: &str) -> bool {
    let mut used = false;
    for instruction in instructions {
        match instruction {
            W::LocalGet(name) | W::LocalSet(name) | W::LocalTee(name) if name == "$scope" => {
                *name = scope.into(); used = true;
            }
            W::Block { instructions, .. } | W::Loop { instructions, .. } => {
                used |= rebind_field_scope(&mut instructions.borrow_mut(), scope);
            }
            W::If { then, r#else } => {
                used |= rebind_field_scope(&mut then.borrow_mut(), scope);
                if let Some(otherwise) = r#else { used |= rebind_field_scope(&mut otherwise.borrow_mut(), scope); }
            }
            W::Try { try_block, catches, catch_all } => {
                used |= rebind_field_scope(&mut try_block.borrow_mut(), scope);
                for (_, block) in catches { used |= rebind_field_scope(&mut block.borrow_mut(), scope); }
                if let Some(block) = catch_all { used |= rebind_field_scope(&mut block.borrow_mut(), scope); }
            }
            _ => {}
        }
    }
    used
}

/// Read the this binding back from the constructor's cell, where an arrow
/// function's super() call stores it.
fn derived_cell_refresh() -> InstructionsList {
    vec![
        W::local_get("$__fs_derived_this_cell"),
        W::ref_cast(WasmType::r#ref("$JSArgs")),
        W::local_get("$this"),
        W::call("$fs_derived_cell_this"),
        W::local_set("$this"),
        W::local_get("$__fs_derived_this_cell"),
        W::ref_cast(WasmType::r#ref("$JSArgs")),
        W::local_get("$__fs_derived_this_initialized"),
        W::call("$fs_derived_cell_initialized"),
        W::local_set("$__fs_derived_this_initialized"),
    ]
}

fn validate_derived_constructor_returns(instructions: &mut InstructionsList, super_cell: bool) {
    let mut index = 0;
    while index < instructions.len() {
        match instructions[index].clone() {
            W::Return => {
                let mut check = vec![W::local_set("$__fs_derived_return_value")];
                if super_cell {
                    check.extend(derived_cell_refresh());
                }
                check.extend([
                    W::local_get("$__fs_derived_return_value"),
                    W::local_get("$this"),
                    W::local_get("$__fs_derived_this_initialized"),
                    W::call("$fs_derived_constructor_return"),
                    W::Return,
                ]);
                let length = check.len();
                instructions.splice(index..=index, check);
                index += length;
            }
            W::Block {
                instructions: nested,
                ..
            }
            | W::Loop {
                instructions: nested,
                ..
            } => {
                validate_derived_constructor_returns(&mut nested.borrow_mut(), super_cell);
                index += 1;
            }
            W::If { then, r#else } => {
                validate_derived_constructor_returns(&mut then.borrow_mut(), super_cell);
                if let Some(otherwise) = r#else {
                    validate_derived_constructor_returns(&mut otherwise.borrow_mut(), super_cell);
                }
                index += 1;
            }
            W::Try {
                try_block,
                catches,
                catch_all,
            } => {
                validate_derived_constructor_returns(&mut try_block.borrow_mut(), super_cell);
                for (_, block) in catches {
                    validate_derived_constructor_returns(&mut block.borrow_mut(), super_cell);
                }
                if let Some(block) = catch_all {
                    validate_derived_constructor_returns(&mut block.borrow_mut(), super_cell);
                }
                index += 1;
            }
            _ => index += 1,
        }
    }
}

pub mod async_functions_transformer;
mod finally;
mod function_source;
#[doc(hidden)]
pub mod global_names;
pub use function_source::{ShownSource, SourceTable, resolve as resolve_function_sources,
    resolve_lazy as resolve_lazy_function_sources, resolve_placed as resolve_function_sources_placed, script_identity};
/// Placement of function source descriptors at an earlier version's addresses.
pub mod source_placement {
    pub use crate::function_source::{Placed, Placement};
}
mod argument_forwarding;
pub mod await_keyword_transformer;
pub mod generator_functions_transformer;
pub mod hoisting_transformer;
pub mod intrinsics;
pub mod lazy;
pub mod oxc;
mod oxc_classes;
pub mod object_environments;
pub mod tail_call_transformer;
pub mod type_hints;
pub(crate) mod test_helpers;
pub mod wasm;
pub(crate) mod wat_converter;

// Translation-only marker: a bare `var x;` declares a binding but must not
// assign undefined at its source position. Hoisting removes this bit.
pub(crate) const VAR_WITHOUT_INITIALIZER: i32 = 4 | 32;
const PRIVATE_INSTANCE_FIELD: i32 = 1;
const PRIVATE_STATIC_FIELD: i32 = 2;
const PRIVATE_INSTANCE_METHOD: i32 = 3;
const PRIVATE_STATIC_METHOD: i32 = 4;
const PRIVATE_INSTANCE_ACCESSOR: i32 = 5;
const PRIVATE_STATIC_ACCESSOR: i32 = 6;

/// Finds Annex B block functions while skipping nested function and class
/// bodies, so unaffected functions pay no generated-local cost.
struct AnnexBBlockFunctionDetector {
    lexical_depth: usize,
    found: bool,
}

impl<'ast> Visitor<'ast> for AnnexBBlockFunctionDetector {
    type BreakTy = ();

    fn visit_block(&mut self, block: &'ast Block) -> ControlFlow<Self::BreakTy> {
        self.lexical_depth += 1;
        let result = block.statement_list().visit_with(self);
        self.lexical_depth -= 1;
        result
    }

    fn visit_switch(&mut self, switch: &'ast Switch) -> ControlFlow<Self::BreakTy> {
        self.lexical_depth += 1;
        let result = (|| {
            switch.val().visit_with(self)?;
            for case in switch.cases() {
                case.visit_with(self)?;
            }
            ControlFlow::Continue(())
        })();
        self.lexical_depth -= 1;
        result
    }

    fn visit_declaration(&mut self, declaration: &'ast Declaration) -> ControlFlow<Self::BreakTy> {
        if self.lexical_depth > 0 && matches!(declaration, Declaration::FunctionDeclaration(_)) {
            self.found = true;
            return ControlFlow::Continue(());
        }
        declaration.visit_with(self)
    }

    fn visit_function_declaration(&mut self, _: &'ast boa_ast::function::FunctionDeclaration) -> ControlFlow<Self::BreakTy> {
        ControlFlow::Continue(())
    }
    fn visit_function_expression(&mut self, _: &'ast FunctionExpression) -> ControlFlow<Self::BreakTy> {
        ControlFlow::Continue(())
    }
    fn visit_generator_declaration(&mut self, _: &'ast GeneratorDeclaration) -> ControlFlow<Self::BreakTy> {
        ControlFlow::Continue(())
    }
    fn visit_generator_expression(&mut self, _: &'ast boa_ast::function::GeneratorExpression) -> ControlFlow<Self::BreakTy> {
        ControlFlow::Continue(())
    }
    fn visit_async_function_declaration(&mut self, _: &'ast boa_ast::function::AsyncFunctionDeclaration) -> ControlFlow<Self::BreakTy> {
        ControlFlow::Continue(())
    }
    fn visit_async_function_expression(&mut self, _: &'ast boa_ast::function::AsyncFunctionExpression) -> ControlFlow<Self::BreakTy> {
        ControlFlow::Continue(())
    }
    fn visit_async_generator_declaration(&mut self, _: &'ast boa_ast::function::AsyncGeneratorDeclaration) -> ControlFlow<Self::BreakTy> {
        ControlFlow::Continue(())
    }
    fn visit_async_generator_expression(&mut self, _: &'ast boa_ast::function::AsyncGeneratorExpression) -> ControlFlow<Self::BreakTy> {
        ControlFlow::Continue(())
    }
    fn visit_arrow_function(&mut self, _: &'ast ArrowFunction) -> ControlFlow<Self::BreakTy> {
        ControlFlow::Continue(())
    }
    fn visit_async_arrow_function(&mut self, _: &'ast AsyncArrowFunction) -> ControlFlow<Self::BreakTy> {
        ControlFlow::Continue(())
    }
    fn visit_class_declaration(&mut self, _: &'ast boa_ast::function::ClassDeclaration) -> ControlFlow<Self::BreakTy> {
        ControlFlow::Continue(())
    }
    fn visit_class_expression(&mut self, _: &'ast boa_ast::function::ClassExpression) -> ControlFlow<Self::BreakTy> {
        ControlFlow::Continue(())
    }
}

/// AsyncIteratorClose(iteratorRecord, completion) for an abrupt completion of
/// kind `kind` (2 is a throw). The return() result is awaited even when the
/// completion is a throw, but then every error from closing is discarded.
/// `scratch` is a free reference local; both locals are cleared afterwards.
fn async_iterator_close(iterator: &str, scratch: &str, kind: &str, await_used: &W, await_dropped: &W) -> InstructionsList {
    let call_return = vec![
        W::local_get(iterator), W::call("$fs_async_iterator_return"), W::local_tee(scratch),
        W::call("$fs_async_iterator_has_result"),
    ];
    let quiet = W::r#try(
        vec![
            ..call_return.clone(),
            W::r#if(vec![W::local_get(scratch), W::ref_null_any(), W::local_set(scratch), await_dropped.clone()], None),
        ],
        vec![("$JSException".into(), vec![W::Drop])],
        None,
    );
    let checked = vec![
        ..call_return,
        W::r#if(
            vec![
                W::local_get(scratch), W::ref_null_any(), W::local_set(scratch), await_used.clone(),
                W::call("$fs_async_iterator_result"), W::Drop,
            ],
            None,
        ),
    ];
    vec![
        W::local_get(kind), W::i32_const(2), W::I32Eq,
        W::r#if(vec![quiet], Some(checked)),
        W::ref_null_any(), W::local_set(scratch),
        W::ref_null_any(), W::local_set(iterator),
    ]
}

fn has_annex_b_block_function<N: VisitWith>(node: &N) -> bool {
    let mut detector = AnnexBBlockFunctionDetector {
        lexical_depth: 0,
        found: false,
    };
    let _ = node.visit_with(&mut detector);
    detector.found
}

/// Rejects resource declarations whose owning lexical scope is not yet lowered.
struct ResourceDeclarationDetector {
    supported_scope: bool,
    async_scope: bool,
}

impl ResourceDeclarationDetector {
    fn visit_function_scope<'ast>(
        &mut self,
        body: &'ast FunctionBody,
        async_scope: bool,
    ) -> ControlFlow<()> {
        let previous = (self.supported_scope, self.async_scope);
        self.supported_scope = true;
        self.async_scope = async_scope;
        let mut result = ControlFlow::Continue(());
        for statement in body.statements() {
            result = statement.visit_with(self);
            if result.is_break() { break; }
        }
        (self.supported_scope, self.async_scope) = previous;
        result
    }
}

impl<'ast> Visitor<'ast> for ResourceDeclarationDetector {
    type BreakTy = ();

    fn visit_function_declaration(&mut self, function: &'ast boa_ast::function::FunctionDeclaration) -> ControlFlow<()> {
        self.visit_function_scope(function.body(), false)
    }
    fn visit_function_expression(&mut self, function: &'ast FunctionExpression) -> ControlFlow<()> {
        self.visit_function_scope(function.body(), false)
    }
    fn visit_generator_declaration(&mut self, function: &'ast GeneratorDeclaration) -> ControlFlow<()> {
        self.visit_function_scope(function.body(), false)
    }
    fn visit_generator_expression(&mut self, function: &'ast boa_ast::function::GeneratorExpression) -> ControlFlow<()> {
        self.visit_function_scope(function.body(), false)
    }
    fn visit_async_function_declaration(&mut self, function: &'ast boa_ast::function::AsyncFunctionDeclaration) -> ControlFlow<()> {
        self.visit_function_scope(function.body(), true)
    }
    fn visit_async_function_expression(&mut self, function: &'ast boa_ast::function::AsyncFunctionExpression) -> ControlFlow<()> {
        self.visit_function_scope(function.body(), true)
    }
    fn visit_async_generator_declaration(&mut self, function: &'ast boa_ast::function::AsyncGeneratorDeclaration) -> ControlFlow<()> {
        self.visit_function_scope(function.body(), false)
    }
    fn visit_async_generator_expression(&mut self, function: &'ast boa_ast::function::AsyncGeneratorExpression) -> ControlFlow<()> {
        self.visit_function_scope(function.body(), false)
    }
    fn visit_arrow_function(&mut self, function: &'ast ArrowFunction) -> ControlFlow<()> {
        let previous = (self.supported_scope, self.async_scope);
        self.supported_scope = true;
        self.async_scope = false;
        let result = function.body().visit_with(self);
        (self.supported_scope, self.async_scope) = previous;
        result
    }
    fn visit_async_arrow_function(&mut self, function: &'ast AsyncArrowFunction) -> ControlFlow<()> {
        let previous = (self.supported_scope, self.async_scope);
        self.supported_scope = true;
        self.async_scope = true;
        let result = function.body().visit_with(self);
        (self.supported_scope, self.async_scope) = previous;
        result
    }
    fn visit_object_method_definition(&mut self, method: &'ast boa_ast::expression::literal::ObjectMethodDefinition) -> ControlFlow<()> {
        let is_async = method.kind() == boa_ast::property::MethodDefinitionKind::Async;
        self.visit_function_scope(method.body(), is_async)
    }
    fn visit_class_declaration(&mut self, class: &'ast boa_ast::function::ClassDeclaration) -> ControlFlow<()> {
        if let Some(parent) = class.super_ref() { parent.visit_with(self)?; }
        if let Some(constructor) = class.constructor() { self.visit_function_scope(constructor.body(), false)?; }
        for element in class.elements() {
            match element {
                ClassElement::MethodDefinition(method) => {
                    let is_async = method.kind() == boa_ast::property::MethodDefinitionKind::Async;
                    self.visit_function_scope(method.body(), is_async)?;
                }
                ClassElement::FieldDefinition(field) | ClassElement::StaticFieldDefinition(field) => {
                    if let Some(value) = field.field() { value.visit_with(self)?; }
                }
                ClassElement::PrivateStaticFieldDefinition(_, value) => {
                    if let Some(value) = value { value.visit_with(self)?; }
                }
                ClassElement::PrivateFieldDefinition(field) => {
                    if let Some(value) = field.field() { value.visit_with(self)?; }
                }
                ClassElement::StaticBlock(block) => self.visit_function_scope(block.statements(), false)?,
            }
        }
        ControlFlow::Continue(())
    }
    fn visit_class_expression(&mut self, class: &'ast boa_ast::function::ClassExpression) -> ControlFlow<()> {
        if let Some(parent) = class.super_ref() { parent.visit_with(self)?; }
        if let Some(constructor) = class.constructor() { self.visit_function_scope(constructor.body(), false)?; }
        for element in class.elements() {
            match element {
                ClassElement::MethodDefinition(method) => {
                    let is_async = method.kind() == boa_ast::property::MethodDefinitionKind::Async;
                    self.visit_function_scope(method.body(), is_async)?;
                }
                ClassElement::FieldDefinition(field) | ClassElement::StaticFieldDefinition(field) => {
                    if let Some(value) = field.field() { value.visit_with(self)?; }
                }
                ClassElement::PrivateStaticFieldDefinition(_, value) => {
                    if let Some(value) = value { value.visit_with(self)?; }
                }
                ClassElement::PrivateFieldDefinition(field) => {
                    if let Some(value) = field.field() { value.visit_with(self)?; }
                }
                ClassElement::StaticBlock(block) => self.visit_function_scope(block.statements(), false)?,
            }
        }
        ControlFlow::Continue(())
    }

    fn visit_lexical_declaration(
        &mut self,
        declaration: &'ast LexicalDeclaration,
    ) -> ControlFlow<Self::BreakTy> {
        let malformed_using = declaration.is_using()
            && declaration.variable_list().as_ref().iter().any(|variable| {
                variable.init().is_none()
                    || !matches!(
                        variable.binding(),
                        boa_ast::declaration::Binding::Identifier(_)
                    )
            });
        if (declaration.is_await_using()
            && (!self.supported_scope || !self.async_scope || malformed_using))
            || (declaration.is_using() && (!self.supported_scope || malformed_using))
        {
            ControlFlow::Break(())
        } else {
            declaration.visit_with(self)
        }
    }

    fn visit_script(&mut self, script: &'ast boa_ast::Script) -> ControlFlow<Self::BreakTy> {
        let previous = self.supported_scope;
        self.supported_scope = true;
        let result = script.statements().visit_with(self);
        self.supported_scope = previous;
        result
    }

    fn visit_function_body(&mut self, body: &'ast FunctionBody) -> ControlFlow<Self::BreakTy> {
        let previous = self.supported_scope;
        self.supported_scope = true;
        let mut result = ControlFlow::Continue(());
        for statement in body.statements() {
            result = statement.visit_with(self);
            if result.is_break() {
                break;
            }
        }
        self.supported_scope = previous;
        result
    }

    fn visit_block(&mut self, block: &'ast Block) -> ControlFlow<Self::BreakTy> {
        let previous = self.supported_scope;
        self.supported_scope = true;
        let result = block.statement_list().visit_with(self);
        self.supported_scope = previous;
        result
    }

    fn visit_switch(&mut self, switch: &'ast Switch) -> ControlFlow<Self::BreakTy> {
        let previous = self.supported_scope;
        let result = (|| {
            switch.val().visit_with(self)?;
            // Switch cases share a lexical environment, but lowering does not
            // yet attach a resource stack to that environment. Nested blocks
            // can still establish their own supported scope.
            self.supported_scope = false;
            for case in switch.cases() {
                if let Some(condition) = case.condition() {
                    condition.visit_with(self)?;
                }
                case.body().visit_with(self)?;
            }
            ControlFlow::Continue(())
        })();
        self.supported_scope = previous;
        result
    }

    fn visit_for_loop(&mut self, loop_node: &'ast ForLoop) -> ControlFlow<Self::BreakTy> {
        // A using declaration in the head owns a resource stack for the whole
        // loop, in any scope where the declaration itself is supported.
        if let Some(boa_ast::statement::iteration::ForLoopInitializer::Lexical(initializer)) = loop_node.init() {
            let declaration = initializer.declaration();
            let malformed = (declaration.is_using() || declaration.is_await_using())
                && declaration.variable_list().as_ref().iter().any(|variable| {
                    variable.init().is_none()
                        || !matches!(variable.binding(), boa_ast::declaration::Binding::Identifier(_))
                });
            if malformed || (declaration.is_await_using() && !self.async_scope) {
                return ControlFlow::Break(());
            }
            if declaration.is_using() || declaration.is_await_using() {
                // The loop owns the declaration; only its initializers can
                // contain nested declarations.
                for variable in declaration.variable_list().as_ref() {
                    if let Some(init) = variable.init() {
                        init.visit_with(self)?;
                    }
                }
            } else {
                declaration.visit_with(self)?;
            }
        } else if let Some(initializer) = loop_node.init() {
            initializer.visit_with(self)?;
        }
        if let Some(condition) = loop_node.condition() {
            condition.visit_with(self)?;
        }
        if let Some(final_expr) = loop_node.final_expr() {
            final_expr.visit_with(self)?;
        }
        loop_node.body().visit_with(self)
    }

    fn visit_for_of_loop(&mut self, loop_node: &'ast ForOfLoop) -> ControlFlow<Self::BreakTy> {
        use boa_ast::statement::iteration::IterableLoopInitializer;
        if let IterableLoopInitializer::Using(binding) = loop_node.initializer() {
            // The current lowering gives synchronous `using` a fresh stack
            // for every synchronous for-of iteration. Async iteration and
            // malformed, programmatically constructed binding patterns still
            // need different lowering and must fail before code generation.
            if loop_node.r#await() || !matches!(binding, boa_ast::declaration::Binding::Identifier(_)) {
                return ControlFlow::Break(());
            }
        }
        if let IterableLoopInitializer::AwaitUsing(binding) = loop_node.initializer() {
            // This lowering handles sync iterables only. Async iterator
            // advancement has a separate continuation protocol and remains
            // explicitly unsupported here.
            if loop_node.r#await()
                || !self.async_scope
                || !matches!(binding, boa_ast::declaration::Binding::Identifier(_))
            {
                return ControlFlow::Break(());
            }
        }
        loop_node.initializer().visit_with(self)?;
        loop_node.iterable().visit_with(self)?;
        loop_node.body().visit_with(self)
    }

    fn visit_for_in_loop(&mut self, loop_node: &'ast ForInLoop) -> ControlFlow<Self::BreakTy> {
        if matches!(
            loop_node.initializer(),
            boa_ast::statement::iteration::IterableLoopInitializer::Using(_)
                | boa_ast::statement::iteration::IterableLoopInitializer::AwaitUsing(_)
        ) {
            return ControlFlow::Break(());
        }
        loop_node.initializer().visit_with(self)?;
        loop_node.target().visit_with(self)?;
        loop_node.body().visit_with(self)
    }
}

/// Finds a super() call made from an arrow function inside a constructor.
struct ArrowSuperCallDetector {
    arrow_depth: usize,
}

impl<'ast> Visitor<'ast> for ArrowSuperCallDetector {
    type BreakTy = ();

    fn visit_arrow_function(&mut self, function: &'ast ArrowFunction) -> ControlFlow<()> {
        self.arrow_depth += 1;
        let result = function.visit_with(self);
        self.arrow_depth -= 1;
        result
    }
    fn visit_async_arrow_function(&mut self, function: &'ast AsyncArrowFunction) -> ControlFlow<()> {
        self.arrow_depth += 1;
        let result = function.visit_with(self);
        self.arrow_depth -= 1;
        result
    }
    fn visit_super_call(&mut self, call: &'ast boa_ast::expression::SuperCall) -> ControlFlow<()> {
        if self.arrow_depth > 0 {
            return ControlFlow::Break(());
        }
        call.visit_with(self)
    }
}

fn constructor_calls_super_from_arrow(constructor: &FunctionExpression) -> bool {
    constructor_calls_super_from_arrow_parts(constructor.parameters(), constructor.body())
}
fn constructor_calls_super_from_arrow_parts(params: &FormalParameterList, body: &FunctionBody) -> bool {
    let mut detector = ArrowSuperCallDetector { arrow_depth: 0 };
    params.visit_with(&mut detector).is_break() || body.visit_with(&mut detector).is_break()
}

fn has_unsupported_resource_declaration(script: &boa_ast::Script) -> bool {
    // Script implements VisitWith by walking its StatementList directly, so
    // the top-level visitor hook is not dispatched. Keep the root unsupported:
    // direct Script using declarations are an early error. Blocks and function
    // bodies opt into their own resource scope when visited.
    matches!(
        script.visit_with(&mut ResourceDeclarationDetector { supported_scope: false, async_scope: false }),
        ControlFlow::Break(())
    )
}

fn statement_list_has_using(statements: &boa_ast::StatementList) -> bool {
    statements.statements().iter().any(|statement| {
        matches!(
            statement,
            StatementListItem::Declaration(Declaration::Lexical(
                LexicalDeclaration::Using(_) | LexicalDeclaration::AwaitUsing(_)
            ))
        )
    })
}

fn statement_list_has_await_using(statements: &boa_ast::StatementList) -> bool {
    statements.statements().iter().any(|statement| {
        matches!(
            statement,
            StatementListItem::Declaration(Declaration::Lexical(LexicalDeclaration::AwaitUsing(_)))
        )
    })
}

fn lower_async_resource_scope_disposal(
    function: &mut WatFunction,
    stack: &str,
    completion_kind: &str,
    completion_value: &str,
) -> InstructionsList {
    let cursor = function.add_local("$async_dispose_cursor", WasmType::Anyref);
    let done_label = format!("{cursor}_done");
    let loop_label = format!("{cursor}_loop");
    let next = function.add_local("$async_dispose_next", WasmType::Anyref);
    let awaited = function.add_local("$async_dispose_awaited", WasmType::Anyref);
    let caught = function.add_local("$async_dispose_caught", WasmType::Anyref);
    let exception = function.add_local("$async_dispose_exception", WasmType::Anyref);
    let error = function.add_local("$async_dispose_error", WasmType::Anyref);
    let has_error = function.add_local("$async_dispose_has_error", WasmType::I32);
    let has_disposal_error = function.add_local("$async_dispose_has_disposal_error", WasmType::I32);
    let needs_await = function.add_local("$async_dispose_needs_await", WasmType::I32);
    let has_awaited = function.add_local("$async_dispose_has_awaited", WasmType::I32);

    let record_error = |err: &str| -> InstructionsList {
        vec![
            W::local_get(&has_error),
            W::r#if(
                vec![
                    W::local_get(err),
                    W::local_get(&error),
                    W::call("$fs_async_resource_scope_suppressed_error"),
                    W::local_set(&error),
                ],
                Some(vec![W::local_get(err), W::local_set(&error)]),
            ),
            W::i32_const(1),
            W::local_set(&has_error),
            W::i32_const(1),
            W::local_set(&has_disposal_error),
        ]
    };

    // Each resource is processed in the caller's async continuation. The
    // transformer turns every await below into a continuation split, avoiding
    // an inner disposal Promise followed by a second await in this function.
    let mut loop_body = vec![
        W::local_get(&cursor),
        W::RefTest(WasmType::NullRef),
        W::br_if(done_label.as_str()),
        W::local_get(&cursor),
        W::call("$fs_async_resource_next"),
        W::local_set(&next),
        W::local_get(&cursor),
        W::call("$fs_async_resource_is_nullish"),
        W::r#if(
            vec![
                W::i32_const(1),
                W::local_set(&needs_await),
                W::local_get(&next),
                W::local_set(&cursor),
                W::br(loop_label.as_str()),
            ],
            None,
        ),
    ];

    // A deferred nullish await occurs before the next synchronous resource.
    // This Await(undefined) is itself in the enclosing function's state
    // machine; it does not count as an awaited async disposer.
    let sync_dispose = || -> InstructionsList {
        vec![
            W::local_get(&cursor),
            W::call("$fs_async_resource_call"),
            W::Drop,
        ]
    };
    let mut sync_action = vec![
        W::local_get(&cursor),
        W::call("$fs_async_resource_is_plain_sync"),
        W::r#if(
            vec![
                W::local_get(&needs_await),
                W::local_get(&has_awaited),
                W::I32Eqz,
                W::I32And,
                W::r#if(
                    vec![
                        W::i32_const(0),
                        W::local_set(&needs_await),
                        W::ref_null_any(),
                        W::call("$__await_drop__"),
                    ],
                    None,
                ),
                W::r#try(
                    sync_dispose(),
                    vec![("$JSException".into(), {
                        let mut body = vec![W::local_set(&exception)];
                        body.extend(record_error(&exception));
                        body
                    })],
                    None,
                ),
                W::local_get(&next),
                W::local_set(&cursor),
                W::br(loop_label.as_str()),
            ],
            None,
        ),
    ];

    // The loop consumes ordinary `using` entries without awaiting. Async
    // entries and sync-fallback entries invoke synchronously, then suspend on
    // the returned value in this function.
    let mut asynchronous_entry = vec![
        W::local_get(&cursor),
        W::call("$fs_async_resource_call"),
        W::local_set(&awaited),
    ];
    let await_result = vec![
        W::i32_const(1),
        W::local_set(&has_awaited),
        W::i32_const(0),
        W::local_set(&needs_await),
        W::local_get(&awaited),
        W::call("$__await_drop__"),
        W::local_get(&next),
        W::local_set(&cursor),
        W::br(loop_label.as_str()),
    ];
    asynchronous_entry.push(W::r#try(
        await_result,
        vec![("$JSException".into(), {
            let mut caught_error = vec![W::local_set(&caught)];
            caught_error.extend(record_error(&caught));
            caught_error.extend([
                W::local_get(&next),
                W::local_set(&cursor),
                W::br(loop_label.as_str()),
            ]);
            caught_error
        })],
        None,
    ));

    // If invocation itself throws, async-from-sync fallback converts that
    // throw into a rejected Promise and awaits it; ordinary async methods
    // instead record the error and continue synchronously.
    loop_body.extend(sync_action);
    loop_body.push(W::r#try(
        asynchronous_entry,
        vec![("$JSException".into(), {
            let mut caught_error = vec![W::local_set(&caught)];
            caught_error.push(W::local_get(&cursor));
            caught_error.push(W::call("$fs_async_resource_is_sync"));
            caught_error.push(W::r#if(
                vec![
                    W::local_get(&caught),
                    W::call("$fs_async_resource_scope_rejected"),
                    W::local_set(&awaited),
                    W::r#try(
                        vec![W::local_get(&awaited), W::call("$__await_drop__")],
                        vec![("$JSException".into(), {
                            let mut body = vec![W::local_set(&exception)];
                            body.extend(record_error(&exception));
                            body
                        })],
                        None,
                    ),
                    W::i32_const(1),
                    W::local_set(&has_awaited),
                    W::i32_const(0),
                    W::local_set(&needs_await),
                    W::local_get(&next),
                    W::local_set(&cursor),
                    W::br(loop_label.as_str()),
                ],
                Some({
                    let mut body = record_error(&caught);
                    body.extend([
                        W::local_get(&next),
                        W::local_set(&cursor),
                        W::br(loop_label.as_str()),
                    ]);
                    body
                }),
            ));
            caught_error
        })],
        None,
    ));

    let mut result = vec![
        W::local_get(stack),
        W::call("$fs_async_stack_begin"),
        W::local_set(&cursor),
        W::local_get(completion_value),
        W::local_set(&error),
        W::local_get(completion_kind),
        W::i32_const(2),
        W::I32Eq,
        W::local_set(&has_error),
        W::i32_const(0),
        W::local_set(&has_disposal_error),
        W::i32_const(0),
        W::local_set(&needs_await),
        W::i32_const(0),
        W::local_set(&has_awaited),
        W::block(
            done_label.as_str(),
            Signature::default(),
            vec![W::r#loop(loop_label.as_str(), loop_body)],
        ),
        W::local_get(&needs_await),
        W::local_get(&has_awaited),
        W::I32Eqz,
        W::I32And,
        W::r#if(vec![W::ref_null_any(), W::call("$__await_drop__")], None),
        W::local_get(&has_disposal_error),
        W::r#if(vec![W::local_get(&error), W::throw("$JSException")], None),
    ];
    result
}

#[cfg(test)]
mod resource_declaration_tests {
    use super::{has_unsupported_resource_declaration, WasmTranslator};
    use boa_ast::{
        declaration::{Declaration, LexicalDeclaration, Variable, VariableList},
        expression::Identifier,
        Script, StatementList, StatementListItem,
    };
    use boa_interner::Interner;

    fn script_with(declaration: LexicalDeclaration) -> Script {
        Script::new(StatementList::new(
            vec![StatementListItem::from(Declaration::Lexical(declaration))],
            false,
        ))
    }

    fn resource_declaration(interner: &mut Interner, asynchronous: bool) -> LexicalDeclaration {
        let identifier = Identifier::new(interner.get_or_intern("resource"));
        let variables = VariableList::try_from(vec![Variable::from_identifier(identifier, None)])
            .expect("one declaration should form a variable list");
        if asynchronous {
            LexicalDeclaration::AwaitUsing(variables)
        } else {
            LexicalDeclaration::Using(variables)
        }
    }

    #[test]
    fn supported_sync_resources_and_unsupported_async_resources_are_classified() {
        for asynchronous in [false, true] {
            let mut interner = Interner::default();
            let declaration = resource_declaration(&mut interner, asynchronous);
            let script = script_with(declaration);
            assert_eq!(has_unsupported_resource_declaration(&script), asynchronous);

            let mut translator = WasmTranslator::new(
                interner,
                crate::wasm::generate_module(),
            );
            if asynchronous {
                assert_eq!(
                    translator.translate_script(&script),
                    Err("explicit resource declarations in this scope are not supported by lowering")
                );
            } else {
                assert_eq!(translator.translate_script(&script), Ok(()));
                let body = format!("{:?}", translator.function_stack[0].body.borrow());
                assert!(body.contains("$fs_create_disposable_resources"));
                assert!(body.contains("$fs_declare_using"));
                assert!(body.contains("$fs_dispose_resources"));
            }
        }
    }

    #[test]
    fn ordinary_lexical_declarations_pass_resource_preflight() {
        let mut interner = Interner::default();
        let identifier = Identifier::new(interner.get_or_intern("value"));
        let variables = VariableList::try_from(vec![Variable::from_identifier(identifier, None)])
            .expect("one declaration should form a variable list");
        let script = script_with(LexicalDeclaration::Const(variables));
        assert!(!has_unsupported_resource_declaration(&script));
    }
}

fn lexical_names_in_statement_list(statements: &boa_ast::StatementList) -> HashSet<Identifier> {
    statements
        .statements()
        .iter()
        .filter_map(|statement| match statement {
            StatementListItem::Declaration(
                declaration @ (Declaration::Lexical(_) | Declaration::ClassDeclaration(_)),
            ) => Some(boa_ast::operations::bound_names(declaration)),
            _ => None,
        })
        .flatten()
        .collect()
}

/// Names of the declarations that are lexically scoped to a block or switch
/// body, as an enclosing scope sees them: let/const/class and every function
/// form. Used for Annex B.3.3 applicability of nested block functions.
fn block_scope_names<'a>(
    statements: impl IntoIterator<Item = &'a StatementListItem>,
) -> HashSet<Identifier> {
    statements
        .into_iter()
        .filter_map(|statement| match statement {
            StatementListItem::Declaration(declaration) => Some(boa_ast::operations::bound_names(declaration)),
            _ => None,
        })
        .flatten()
        .collect()
}

/// Annex B.3.2.4 lets a sloppy block or switch body declare a function name
/// more than once; the last declaration initializes the binding. Returns, by
/// item position, whether a plain function declaration is followed by another
/// one of the same name. Empty when no name can repeat, the usual case.
fn superseded_block_functions<'a>(
    items: impl Iterator<Item = &'a StatementListItem> + Clone,
) -> Vec<bool> {
    let functions = items
        .clone()
        .filter(|item| matches!(item, StatementListItem::Declaration(Declaration::FunctionDeclaration(_))))
        .count();
    if functions < 2 {
        return Vec::new();
    }
    let items: Vec<_> = items.collect();
    let mut result = vec![false; items.len()];
    let mut later = HashSet::new();
    for (index, item) in items.iter().enumerate().rev() {
        if let StatementListItem::Declaration(Declaration::FunctionDeclaration(function)) = item {
            if !later.insert(function.name().sym()) {
                result[index] = true;
            }
        }
    }
    result
}

/// Conservatively rejects a named-function-expression self-tail-call
/// optimization if any binding in the function body could shadow its name.
/// The detector skips nested function and class bodies because their bindings
/// are not visible in the containing function.
struct TailNameShadowDetector {
    name: Sym,
    found: bool,
}

impl TailNameShadowDetector {
    fn observe(&mut self, names: impl IntoIterator<Item = Identifier>) {
        self.found |= names.into_iter().any(|name| name.sym() == self.name);
    }
}

impl<'ast> Visitor<'ast> for TailNameShadowDetector {
    type BreakTy = ();

    fn visit_declaration(&mut self, declaration: &'ast Declaration) -> ControlFlow<()> {
        self.observe(boa_ast::operations::bound_names(declaration));
        if self.found {
            return ControlFlow::Continue(());
        }
        declaration.visit_with(self)
    }

    fn visit_var_declaration(&mut self, declaration: &'ast VarDeclaration) -> ControlFlow<()> {
        self.observe(boa_ast::operations::bound_names(declaration));
        if self.found {
            return ControlFlow::Continue(());
        }
        declaration.visit_with(self)
    }

    fn visit_lexical_declaration(
        &mut self,
        declaration: &'ast LexicalDeclaration,
    ) -> ControlFlow<()> {
        self.observe(boa_ast::operations::bound_names(declaration));
        if self.found {
            return ControlFlow::Continue(());
        }
        declaration.visit_with(self)
    }

    fn visit_catch(&mut self, catch: &'ast Catch) -> ControlFlow<()> {
        if let Some(parameter) = catch.parameter() {
            self.observe(boa_ast::operations::bound_names(parameter));
        }
        if self.found {
            ControlFlow::Continue(())
        } else {
            catch.block().visit_with(self)
        }
    }

    fn visit_function_declaration(
        &mut self,
        declaration: &'ast boa_ast::function::FunctionDeclaration,
    ) -> ControlFlow<()> {
        self.observe(boa_ast::operations::bound_names(declaration));
        ControlFlow::Continue(())
    }

    fn visit_class_declaration(
        &mut self,
        declaration: &'ast boa_ast::function::ClassDeclaration,
    ) -> ControlFlow<()> {
        self.observe(boa_ast::operations::bound_names(declaration));
        ControlFlow::Continue(())
    }

    fn visit_for_in_loop(
        &mut self,
        loop_statement: &'ast boa_ast::statement::iteration::ForInLoop,
    ) -> ControlFlow<()> {
        use boa_ast::statement::iteration::IterableLoopInitializer;
        if matches!(
            loop_statement.initializer(),
            IterableLoopInitializer::Let(_) | IterableLoopInitializer::Const(_)
        ) {
            self.observe(boa_ast::operations::bound_names(loop_statement.initializer()));
        }
        if self.found {
            ControlFlow::Continue(())
        } else {
            loop_statement.visit_with(self)
        }
    }

    fn visit_for_of_loop(
        &mut self,
        loop_statement: &'ast boa_ast::statement::iteration::ForOfLoop,
    ) -> ControlFlow<()> {
        use boa_ast::statement::iteration::IterableLoopInitializer;
        if matches!(
            loop_statement.initializer(),
            IterableLoopInitializer::Let(_) | IterableLoopInitializer::Const(_)
        ) {
            self.observe(boa_ast::operations::bound_names(loop_statement.initializer()));
        }
        if self.found {
            ControlFlow::Continue(())
        } else {
            loop_statement.visit_with(self)
        }
    }

    fn visit_function_expression(&mut self, _: &'ast FunctionExpression) -> ControlFlow<()> {
        ControlFlow::Continue(())
    }

    fn visit_generator_expression(&mut self, _: &'ast boa_ast::function::GeneratorExpression) -> ControlFlow<()> {
        ControlFlow::Continue(())
    }

    fn visit_async_function_expression(&mut self, _: &'ast boa_ast::function::AsyncFunctionExpression) -> ControlFlow<()> {
        ControlFlow::Continue(())
    }

    fn visit_async_generator_expression(&mut self, _: &'ast boa_ast::function::AsyncGeneratorExpression) -> ControlFlow<()> {
        ControlFlow::Continue(())
    }

    fn visit_arrow_function(&mut self, _: &'ast ArrowFunction) -> ControlFlow<()> {
        ControlFlow::Continue(())
    }

    fn visit_async_arrow_function(&mut self, _: &'ast AsyncArrowFunction) -> ControlFlow<()> {
        ControlFlow::Continue(())
    }

    fn visit_class_expression(&mut self, _: &'ast boa_ast::function::ClassExpression) -> ControlFlow<()> {
        ControlFlow::Continue(())
    }
}

fn shadows_tail_name(name: Identifier, params: &FormalParameterList, body: &FunctionBody) -> bool {
    if boa_ast::operations::bound_names(params)
        .iter()
        .any(|candidate| candidate.sym() == name.sym())
        || boa_ast::operations::var_declared_names(body)
            .iter()
            .any(|candidate| candidate.sym() == name.sym())
    {
        return true;
    }
    let mut detector = TailNameShadowDetector {
        name: name.sym(),
        found: false,
    };
    let _ = body.visit_with(&mut detector);
    detector.found
}

/// Unit globals through which direct eval code reaches its caller's context.
#[derive(Clone, Debug)]
pub struct EvalEnvironment {
    pub scope: String,
    pub var_scope: String,
    pub this: String,
    pub new_target: String,
    /// Whether the variable environment is the global one.
    pub global: bool,
    /// Whether the eval is in the parameter expressions of a function or
    /// arrow, where its var names may not be bound parameters.
    pub parameter_expressions: bool,
}

#[derive(Clone)]
struct TailSelfTarget {
    name: Option<Sym>,
    function: String,
    resource_depth: usize,
}

#[derive(Clone, Copy)]
pub enum VarType {
    Const,
    Let,
    Var,
    Param,
    Function,
}

impl VarType {
    pub fn to_i32(&self) -> i32 {
        match self {
            VarType::Const => 0b00000001,
            VarType::Let => 0b00000010,
            VarType::Var => 0b00000100,
            VarType::Param => 0b00001000,
            VarType::Function => 0b00010000,
        }
    }
}

fn drop_if_no_use(mut instructions: InstructionsList, will_use_return: bool) -> InstructionsList {
    if !will_use_return {
        instructions.push(W::Drop);
    }

    instructions
}

fn expression_contains_spread(expression: &Expression) -> bool {
    struct FindSpread;
    impl<'ast> Visitor<'ast> for FindSpread {
        type BreakTy = ();

        fn visit_expression(&mut self, expression: &'ast Expression) -> ControlFlow<()> {
            if matches!(expression, Expression::Spread(_)) {
                ControlFlow::Break(())
            } else {
                expression.visit_with(self)
            }
        }

        fn visit_property_definition(&mut self, property: &'ast PropertyDefinition) -> ControlFlow<()> {
            if matches!(property, PropertyDefinition::SpreadObject(_)) {
                ControlFlow::Break(())
            } else {
                property.visit_with(self)
            }
        }
    }

    matches!(expression.visit_with(&mut FindSpread), ControlFlow::Break(()))
}

fn expression_contains_suspension(expression: &Expression) -> bool {
    struct FindSuspension;
    impl<'ast> Visitor<'ast> for FindSuspension {
        type BreakTy = ();

        fn visit_expression(&mut self, expression: &'ast Expression) -> ControlFlow<()> {
            if matches!(expression, Expression::Await(_) | Expression::Yield(_)) {
                ControlFlow::Break(())
            } else {
                expression.visit_with(self)
            }
        }
    }

    matches!(expression.visit_with(&mut FindSuspension), ControlFlow::Break(()))
}

/// Renamed lexical keys (see `push_lexical_renames`) are
/// RENAMED_TAG | ordinal << RENAMED_ORIGINAL_BITS | original data offset:
/// above every data offset and below the runtime interner's negative keys.
pub const RENAMED_TAG: i32 = 1 << 30;
pub const RENAMED_ORIGINAL_BITS: u32 = 21;
pub const RENAMED_ORIGINAL_MASK: i32 = (1 << RENAMED_ORIGINAL_BITS) - 1;
const RENAMED_LIMIT: u32 = 1 << (30 - RENAMED_ORIGINAL_BITS);

/// Lexical renaming state of one function boundary.
struct LexicalFunction {
    /// Frame-stack depth at entry, where name lookups stop.
    depth: usize,
    /// Whether bindings inside it may be renamed.
    allow_renames: bool,
    /// Renames so far per name, the ordinal of the next renamed key.
    renames: HashMap<Sym, u32>,
}

/// Function bodies with at least this many instructions keep each top-level
/// statement in a block labelled [`SPLIT_BLOCK_LABEL`].
pub const SPLIT_BODY_INSTRUCTIONS: usize = 20_000;

/// The label of a statement block in a large function body.
pub const SPLIT_BLOCK_LABEL: &str = "$fs_split";

/// Object and array literals of at least this many values that are all
/// data evaluate from those values encoded at compile time
/// (`WasmTranslator::data_literal`).
pub const DATA_LITERAL_VALUES: usize = 256;

/// The deepest nesting of such a literal.
pub const DATA_LITERAL_DEPTH: usize = 64;

/// The kinds of a data literal's encoded values (`$fs_data_literal`), in the
/// low 3 bits of a value's first word.
mod data_kind {
    pub const NULL: u32 = 0;
    pub const FALSE: u32 = 1;
    pub const TRUE: u32 = 2;
    /// An integer of 29 bits, in the word's upper bits.
    pub const SMALL_INTEGER: u32 = 3;
    /// A double in the next two words.
    pub const NUMBER: u32 = 4;
    /// That many UTF-16 units next, padded to a word.
    pub const STRING: u32 = 5;
    /// That many values next.
    pub const ARRAY: u32 = 6;
    /// That many members next: key offset, UTF-16 length, then value. Bit 0
    /// of a key offset requests string-key definition instead of a name;
    /// bit 1 marks the index of a unit name in the unit's key table
    /// (shifted left by 2), whose word holds the key.
    pub const OBJECT: u32 = 7;
}

/// Counts, lengths and small integers fit a value's word above its kind.
const DATA_LITERAL_LIMIT: usize = 1 << 28;

fn push_data_word(out: &mut Vec<u8>, kind: u32, value: u32) {
    out.extend((value << 3 | kind).to_le_bytes());
}

fn push_data_number(out: &mut Vec<u8>, value: f64) {
    let small = value.fract() == 0.0
        && value.abs() < DATA_LITERAL_LIMIT as f64
        && !(value == 0.0 && value.is_sign_negative());
    if small {
        push_data_word(out, data_kind::SMALL_INTEGER, value as i32 as u32);
    } else {
        push_data_word(out, data_kind::NUMBER, 0);
        out.extend(value.to_bits().to_le_bytes());
    }
}

pub struct WasmTranslator {
    pub module: WatModule,
    pub function_stack: Vec<WatFunction>,
    /// Whether the function currently being translated can be suspended at
    /// `yield` or `await`, requiring constructor temporaries to be snapshot-safe.
    suspending_function_stack: Vec<bool>,
    pub interner: Interner,
    pub functions: tarnik_ast::OverlayMap<String>,
    pub init_code: Vec<String>,
    pub data_offset: i32,
    pub identifiers_map: HashMap<i32, i32>,
    /// Incremental REPL cells cannot promote newly seen property names:
    /// earlier cells may already hold the same text under map-local keys.
    pub data_literal_text_keys: bool,
    /// REPL-only raw key text, shared by symbol for this compilation. A
    /// fork gets a fresh interner and therefore starts with an empty cache.
    data_literal_text_offsets: HashMap<Sym, i32>,
    pub current_block_number: u32,
    continue_targets: Vec<String>,
    break_targets: Vec<String>,
    labelled_break_targets: Vec<(Sym, String)>,
    labelled_continue_targets: Vec<(Sym, String)>,
    pending_loop_labels: Vec<Sym>,
    pub async_functions: Vec<String>,
    pub generator_functions: Vec<String>,
    pub async_generator_functions: Vec<String>,
    pub has_async_iteration: bool,
    /// The next function translated is a module wrapper: its prologue hands
    /// the module environment to the runtime (docs/modules.md).
    pub module_wrapper: bool,
    /// Translating module code: `import()` passes the module's key, read from
    /// the binding the wrapper declares; scripts pass undefined.
    pub module_code: bool,
    pub legacy_timers: bool,
    /// Whether the program may create or run a RegExp, which links the
    /// regex engine. Ferroscript's feature analysis clears it for programs
    /// that provably cannot; it stays set wherever the analysis did not run.
    pub may_use_regexp: bool,
    /// Whether the program may call `String.prototype.normalize` or
    /// `localeCompare`, which links the Unicode normalizer; analysed and
    /// defaulted like `may_use_regexp`.
    pub may_use_normalizer: bool,
    /// Whether the program may reach `Temporal`, which lowers its prelude,
    /// installs its natives and links its engine (docs/temporal.md); analysed
    /// and defaulted like `may_use_regexp`.
    pub may_use_temporal: bool,
    /// Whether the program may reach Intl, which lowers its prelude,
    /// installs its natives and links its engine (docs/intl.md); analysed
    /// and defaulted like `may_use_regexp`.
    pub may_use_intl: bool,
    pub function_name_counters: tarnik_ast::OverlayMap<u32>,
    /// Functions emitted from JS syntax (as opposed to runtime helpers).
    pub translated_functions: Vec<String>,
    /// Where the program's own functions start in `translated_functions`
    /// (the runtime's JavaScript preludes come first), when there is one.
    pub program_functions: Option<usize>,
    /// The global lexical (`let`, `const`, `class`) names this script
    /// declares at its top level: its references to them keep the runtime's
    /// global reads (src/global_records.rs).
    pub global_lexical_names: std::collections::BTreeSet<i32>,
    /// Host-supplied type hints keyed by the address of a parsed function
    /// body; translation records each matched function under its Wasm name
    /// in `translated_function_hints`.
    pub function_hints: HashMap<usize, type_hints::FunctionHint>,
    pub translated_function_hints: HashMap<String, type_hints::FunctionHint>,
    /// Hinted functions whose code is strict.
    pub strict_hinted_functions: HashSet<String>,
    /// Opt in only for the generic compiler with binding optimization enabled.
    pub optimize_argument_forwarding: bool,
    /// Rename non-escaping lexical bindings (see `lexicals_localizable`)
    /// and lower their blocks and loops without environments. Requires the
    /// binding optimizer, which keeps them in Wasm locals.
    pub localize_lexicals: bool,
    /// Async functions are lowered by the native coroutine split, which
    /// keeps their Wasm locals in the frame across awaits, so their lexical
    /// bindings may be renamed too.
    pub native_async_locals: bool,
    /// Renamed binding key -> original key, for the binding optimizer and
    /// error messages.
    pub localized_lexicals: std::collections::BTreeMap<i32, i32>,
    /// Lexical scopes of the code being translated, innermost last: each
    /// maps its bound names to renamed keys, or to None when its bindings
    /// keep their environment and merely shadow outer renames.
    lexical_frames: Vec<Vec<(Sym, Option<i32>)>>,
    /// The functions being translated, innermost last.
    lexical_functions: Vec<LexicalFunction>,
    // Root oxc compile scratch, restored/dropped after translating its subtree.
    // Capture positions are wrapper-local declaration byte offsets.
    pub oxc_eager_metadata: Option<fn(&mut WasmTranslator, &oxc_ast::ast::Program<'_>, lazy::LazySource<'_>) -> Option<oxc::Metadata>>,
    oxc_annex: std::collections::HashMap<u32, Sym>,
    oxc_plans: Vec<oxc::Plan>,
    // Native class-side initializer inherited only by lexical constructor arrows.
    oxc_constructor_initializer: Option<String>,
    oxc_classes: Vec<oxc::ClassSite>,
    oxc_templates: Vec<(u32, u32)>,
    oxc_captured: HashSet<u32>,
    /// The name `undefined` while translating a script in which every
    /// reference to it reads the global object's immutable property
    /// (`may_rebind_undefined`): such reads compile to the value itself
    /// instead of a lookup through every enclosing scope.
    undefined_reads: Option<Sym>,
    /// The names some declaration of the script being translated binds below
    /// its top level (global_names.rs); None for a script with `with` or direct
    /// eval, and for eval code. A reference to any other name resolves in the
    /// global environment, so it starts there (`fs_global_get`) instead of
    /// walking every enclosing environment.
    nested_names: Option<HashSet<Sym>>,
    /// Body scope analysis of a function about to be translated, keyed by
    /// the address of its parameter list; only that function consumes it.
    pending_body_scope: Option<(usize, Scope)>,
    /// Ferroscript's optional small-call ABI; the host compiler installs its dispatcher.
    pub optimize_scalar_arguments: bool,
    pub forwarded_functions: Vec<String>,
    /// Lexical strictness of the currently translated script/function.
    pub strict: bool,
    /// `this` in static field/block initializers is the class constructor,
    /// including when those expressions are translated in the top-level init.
    in_static_initialization: bool,
    /// Depth of `function_stack` where the current static initialization is
    /// inlined; `new.target` is undefined directly in that frame.
    static_initialization_frame: usize,
    /// For eval code: the global that receives the script's completion
    /// value. Only top-level statements (not function bodies) update it.
    pub completion: Option<String>,
    /// Lower the script as indirect eval code (EvalDeclarationInstantiation):
    /// sloppy var and function bindings become deletable global bindings,
    /// and lexical declarations live in a new environment.
    pub eval_code: bool,
    /// Lower `eval(...)` calls as direct eval through `$fs_direct_eval`.
    /// Only a separately compiled runtime provides it.
    pub direct_eval: bool,
    /// For direct eval code: the unit globals holding the caller's lexical
    /// and variable environments and `this`.
    pub eval_environment: Option<EvalEnvironment>,
    /// While lowering a parameter list: whether its function is not an
    /// arrow (and so has its own `arguments`). Direct eval there declares
    /// into the parameter environment.
    parameter_context: Option<bool>,
    /// Lowering a class field initializer (or an arrow within one), where
    /// eval code may not refer to `arguments`.
    in_field_initializer: bool,
    /// How many object environments may lie between the code being lowered
    /// and its function's own scope chain: the `with` statements around it,
    /// across function boundaries, plus one for direct eval code called
    /// inside `with` (object_environments.rs). Above zero, identifier
    /// references resolve through the binding objects.
    pub with_depth: usize,
    /// Functions whose `with` bodies are rewritten when they are finished.
    with_functions: HashSet<String>,
    /// Unique across REPL cells; normal modules use the default namespace.
    pub tagged_template_namespace: String,
    pub tagged_template_source: u64,
    /// Positive tiering only: (script index, bound namespace for a hot batch).
    pub tier0_template_context: Option<(u32, Option<u32>)>,
    // Each regular expression literal site caches its compiled record in a global.
    pub regexp_literal_sites: usize,
    /// `new` sites created so far; names their `NewSite` globals.
    pub new_sites: usize,
    /// Constructor scratch nesting; separate slots for overlapping `new` expressions.
    new_scratch_depth: usize,
    /// Lowering the runtime's JavaScript preludes, whose `new` sites (nearly
    /// all errors) stay uncached and small.
    pub prelude: bool,
    tagged_template_sites: HashMap<(u64, u64), String>,
    /// Template sites created so far; names a module's site globals.
    pub tagged_template_site_count: usize,
    /// Lexical private names for the class bodies currently being lowered.
    /// The index in each frame is a class-local private field slot; at runtime
    /// the enclosing class scope captures a fresh environment for each eval.
    private_name_environments: Vec<Vec<(Sym, i32, i32, i32)>>,
    tier0_body_contexts: HashSet<std::sync::Arc<lazy::BodyContext>>,
    /// Active lexical names that suppress Annex B var copies. A simple catch
    /// BindingIdentifier is intentionally omitted under Annex B.3.5.
    annex_b_lexical_scopes: Vec<HashSet<Identifier>>,
    /// Resource-stack locals for the lexical scopes currently being lowered.
    resource_stack_locals: Vec<tarnik_ast::Name>,
    /// Whether each active resource stack must await disposal.
    resource_stack_async: Vec<bool>,
    /// Async-function context for the function scopes currently being lowered.
    async_function_scopes: Vec<bool>,
    /// Whether each function being lowered can suspend (async, generator or
    /// async generator); suspension lowering keeps loops' protected regions.
    suspendable_function_scopes: Vec<bool>,
    /// A named function-expression binding that is statically safe to use for
    /// a direct strict self-tail call in the current function.
    tail_self_targets: Vec<Option<TailSelfTarget>>,
    /// Returns inside a try/catch/finally region must use normal calls so the
    /// active exception and cleanup handlers remain on the Wasm stack.
    tail_call_barrier_depth: usize,
    /// Present only while translating the body of an explicit derived
    /// constructor. Nested ordinary functions get their own empty frame.
    pending_derived_constructor: bool,
    tier0_constructor_hooks: bool,
    derived_constructor_frames: Vec<bool>,
    /// Derived constructors whose this binding lives in a shared cell
    /// because an arrow function inside them calls super().
    derived_super_cell_frames: Vec<bool>,
    pending_derived_super_cell: bool,
    /// Lexical arrows with a derived-this or new.target capture share a
    /// context cell. Ordinary functions deliberately start a new context.
    pending_derived_arrow_context: bool,
    derived_lexical_context_frames: Vec<bool>,
    /// The script being translated, when its source was supplied
    /// (`translate_script_with_source`).
    function_sources: Option<function_source::FunctionSources>,
    /// The source range of the class whose constructor is about to be lowered:
    /// a constructor's text is the whole class.
    source_override: Option<boa_ast::Span>,
    /// The descriptors handed out to functions so far, placed by
    /// `resolve_function_sources` when the module's data is final.
    pub source_table: SourceTable,
    /// Functions to defer, keyed by script and original source range.
    pub lazy_candidates: HashMap<lazy::BodyKey, lazy::LazyCandidate>,
    /// Ordinary oxc lazy candidates, indexed by byte start in the current script.
    pub oxc_lazy_candidates: HashMap<u32, lazy::OxcLazyCandidate>,
    pub lazy_script: u32,
    pub lazy_stubs: Vec<lazy::LazyStub>,
    pub tier0_creators: Vec<lazy::Tier0Creator>,
    /// Synthetic constructors created while lowering an opt-in tier-0 unit.
    /// Their identities/source descriptors stay separate when equal code shares.
    pub tier0_implicit_constructors: Vec<String>,
    /// Candidates kept eager by the translation context, by reason.
    pub lazy_blocked: std::collections::BTreeMap<&'static str, usize>,
}

/// A JavaScript name as part of a generated WAT identifier. WAT identifiers
/// hold only ASCII alphanumerics and `! # $ % & ' * + - . / : < = > ? @ \ ^ _
/// ` | ~`, but function names come from source: `'a b'() {}`, `'x;y'() {}`,
/// `é() {}`. Every other byte, and `%` itself, becomes `%XX` of its UTF-8
/// encoding. Two names can still map to the same text (`a%20b` and `a b`), which
/// is harmless: generated names are made unique by a counter keyed on this text.
fn wat_name_fragment(name: &str) -> String {
    let mut fragment = String::with_capacity(name.len());
    for byte in name.bytes() {
        if byte.is_ascii_alphanumeric()
            || (byte != b'%' && b"!#$&'*+-./:<=>?@\\^_`|~".contains(&byte))
        {
            fragment.push(char::from(byte));
        } else {
            fragment.push_str(&format!("%{byte:02X}"));
        }
    }
    fragment
}

impl WasmTranslator {
    pub fn new(interner: Interner, module: WatModule) -> Self {
        let function = WatFunction::new("init".to_string());
        let data_offset = module.data_offset as i32 + 4;
        let source_table = SourceTable::new(module.function_keys().len());
        Self {
            module,
            function_stack: vec![function],
            suspending_function_stack: Vec::new(),
            interner,
            functions: Default::default(),
            init_code: Vec::new(),
            data_offset: data_offset + 4,
            identifiers_map: HashMap::new(),
            data_literal_text_keys: false,
            data_literal_text_offsets: HashMap::new(),
            current_block_number: 0,
            continue_targets: Vec::new(),
            break_targets: Vec::new(),
            labelled_break_targets: Vec::new(),
            labelled_continue_targets: Vec::new(),
            pending_loop_labels: Vec::new(),
            async_functions: Vec::new(),
            generator_functions: Default::default(),
            async_generator_functions: Default::default(),
            has_async_iteration: false,
            module_wrapper: false,
            module_code: false,
            legacy_timers: true,
            may_use_regexp: true,
            may_use_normalizer: true,
            may_use_temporal: true,
            may_use_intl: true,
            function_name_counters: Default::default(),
            translated_functions: Vec::new(),
            program_functions: None,
            global_lexical_names: Default::default(),
            function_hints: HashMap::new(),
            translated_function_hints: HashMap::new(),
            strict_hinted_functions: HashSet::new(),
            optimize_argument_forwarding: false,
            localize_lexicals: false,
            native_async_locals: false,
            localized_lexicals: Default::default(),
            lexical_frames: Vec::new(),
            lexical_functions: Vec::new(),
            oxc_eager_metadata: None,
            oxc_annex: Default::default(),
            oxc_plans: Vec::new(),
            oxc_constructor_initializer: None,
            oxc_classes: Vec::new(),
            oxc_templates: Vec::new(),
            oxc_captured: HashSet::new(),
            pending_body_scope: None,
            optimize_scalar_arguments: false,
            forwarded_functions: Vec::new(),
            strict: false,
            in_static_initialization: false,
            static_initialization_frame: 0,
            tagged_template_namespace: "module".to_owned(),
            regexp_literal_sites: 0,
            new_sites: 0,
            new_scratch_depth: 0,
            prelude: false,
            tagged_template_source: 0,
            tier0_template_context: None,
            tagged_template_sites: HashMap::new(),
            tagged_template_site_count: 0,
            completion: None,
            eval_code: false,
            direct_eval: false,
            eval_environment: None,
            parameter_context: None,
            in_field_initializer: false,
            with_depth: 0,
            undefined_reads: None,
            nested_names: None,
            with_functions: HashSet::new(),
            private_name_environments: Vec::new(),
            tier0_body_contexts: HashSet::new(),
            annex_b_lexical_scopes: Vec::new(),
            resource_stack_locals: Vec::new(),
            resource_stack_async: Vec::new(),
            async_function_scopes: Vec::new(),
            suspendable_function_scopes: Vec::new(),
            tail_self_targets: Vec::new(),
            tail_call_barrier_depth: 0,
            pending_derived_constructor: false,
            tier0_constructor_hooks: false,
            derived_constructor_frames: Vec::new(),
            derived_super_cell_frames: Vec::new(),
            pending_derived_super_cell: false,
            pending_derived_arrow_context: false,
            derived_lexical_context_frames: Vec::new(),
            function_sources: None,
            source_override: None,
            source_table,
            lazy_candidates: HashMap::new(),
            oxc_lazy_candidates: HashMap::new(),
            lazy_script: 0,
            lazy_stubs: Vec::new(),
            tier0_creators: Vec::new(),
            tier0_implicit_constructors: Vec::new(),
            lazy_blocked: Default::default(),
        }
    }

    /// Continue after a separately compiled runtime unit, for one script unit
    /// (docs/runtime-split.md). The runtime's functions are frozen: they stay
    /// visible by name but are neither rewritten nor emitted. The unit gets its
    /// own top-level `init` and interner; names, template sites and data
    /// placement continue from this translator so nothing collides.
    pub fn fork_unit(&self, interner: Interner) -> Self {
        let mut module = self.module.clone();
        module.freeze_functions();
        // Canonical runtime names stay in shared_data_offsets; only segments
        // owned by this unit belong in its writable data table.
        module.freeze_data();
        let mut unit = Self::new(interner, module);
        unit.legacy_timers = self.legacy_timers;
        unit.optimize_argument_forwarding = self.optimize_argument_forwarding;
        unit.localize_lexicals = self.localize_lexicals;
        unit.native_async_locals = self.native_async_locals;
        unit.optimize_scalar_arguments = self.optimize_scalar_arguments;
        unit.data_literal_text_keys = self.data_literal_text_keys;
        unit.function_name_counters = self.function_name_counters.clone();
        unit.functions = self.functions.clone();
        unit.tagged_template_namespace = self.tagged_template_namespace.clone();
        unit.tagged_template_source = self.tagged_template_source;
        unit.tagged_template_site_count = self.tagged_template_site_count;
        // The runtime's own sites keep their globals.
        unit.new_sites = self.new_sites;
        unit.has_async_iteration = false;
        unit
    }

    fn resolve_private_name(&self, name: Sym) -> Option<(i32, i32)> {
        let mut depth = 0;
        for environment in self.private_name_environments.iter().rev() {
            if let Some((_, slot, _, _)) = environment.iter().find(|(candidate, _, _, _)| *candidate == name) {
                return Some((depth, *slot));
            }
            if !environment.is_empty() {
                depth += 1;
            }
        }
        None
    }

    fn private_environment_instructions(&mut self, depth: i32) -> InstructionsList {
        vec![
            W::local_get("$scope"),
            W::i32_const(depth),
            W::call("$fs_private_environment_at"),
        ]
    }

    /// Translate a script parsed from `source`. Its functions and classes
    /// report that text from `Function.prototype.toString`; the output holds
    /// only their ranges, and the host supplies the text (function_source.rs).
    /// Returns the script's identity when it has functions or classes the host
    /// must be able to supply text for.
    pub fn translate_script_with_source(
        &mut self,
        script: &boa_ast::Script,
        source: &str,
    ) -> Result<Option<(u64, u32)>, &'static str> {
        self.translate_script_showing(script, source, None)
    }

    /// `translate_script_with_source` for a script whose functions report
    /// `shown`, the parsed `source` with text inserted.
    pub fn translate_script_showing(
        &mut self,
        script: &boa_ast::Script,
        source: &str,
        shown: Option<ShownSource<'_>>,
    ) -> Result<Option<(u64, u32)>, &'static str> {
        self.function_sources = Some(function_source::FunctionSources::new(source, shown));
        let result = self.translate_script(script);
        let identity = self
            .function_sources
            .take()
            .and_then(|sources| sources.identity(&self.source_table));
        result.map(|()| identity)
    }

    pub fn translate_script(&mut self, script: &boa_ast::Script) -> Result<(), &'static str> {
        if has_unsupported_resource_declaration(script) {
            return Err("explicit resource declarations in this scope are not supported by lowering");
        }
        self.tagged_template_source += 1;
        self.strict = script.strict();
        // Eval code runs in its caller's environments, which may bind the name.
        self.undefined_reads = self
            .interner
            .get("undefined")
            .filter(|&undefined| !self.eval_code && !may_rebind_undefined(script, undefined));
        self.nested_names = if self.eval_code { None } else { global_names::nested_bindings(script) };
        let strict = i32::from(self.strict);
        // The runtime prelude, harness, and user input are separate scripts.
        // Keep an explicit boundary in init so their declarations are hoisted
        // at each script's entry rather than across all previously parsed units.
        let body = self.current_function().body.clone();
        let start = body.borrow().len();
        self.current_function().add_instructions(vec![
            W::i32_const(strict), W::global_set("$global_strict_mode"),
        ]);
        if !self.strict && has_annex_b_block_function(script.statements()) {
            self.current_function().add_local_exact("$annex_b_var_scope", WasmType::r#ref("$Scope"));
            // Eval code sets it at its declaration marker: until then its $scope
            // is the caller's lexical environment, not the variable environment.
            if !self.eval_code {
                self.current_function().add_instructions(vec![
                    W::local_get("$scope"), W::local_set("$annex_b_var_scope"),
                ]);
            }
        }
        self.annex_b_lexical_scopes.push(lexical_names_in_statement_list(script.statements()));
        let mut lexical_names = Vec::new();
        let mut function_names = Vec::new();
        for statement in script.statements().statements() {
            let declaration = match statement {
                StatementListItem::Declaration(declaration @ (Declaration::Lexical(_) | Declaration::ClassDeclaration(_))) => declaration,
                StatementListItem::Declaration(declaration @ (
                    Declaration::FunctionDeclaration(_) | Declaration::GeneratorDeclaration(_)
                    | Declaration::AsyncFunctionDeclaration(_) | Declaration::AsyncGeneratorDeclaration(_)
                )) => {
                    function_names.extend(boa_ast::operations::bound_names(declaration));
                    continue;
                }
                _ => continue,
            };
            let var_type = match declaration {
                Declaration::Lexical(
                    LexicalDeclaration::Const(_)
                    | LexicalDeclaration::Using(_)
                    | LexicalDeclaration::AwaitUsing(_),
                ) => VarType::Const,
                _ => VarType::Let,
            };
            for name in boa_ast::operations::bound_names(declaration) {
                lexical_names.push((self.add_identifier(&name), var_type.to_i32()));
            }
        }
        let mut var_names: Vec<_> = boa_ast::operations::var_declared_names(script).into_iter().collect();
        var_names.sort_by_key(|name| name.to_interned_string(&self.interner));
        let environment = self.eval_environment.clone();
        if let Some(environment) = &environment {
            // Lowered super accesses and new.target read these locals.
            self.current_function().add_local_exact("$this", WasmType::Anyref);
            self.current_function().add_local_exact("$new_target", WasmType::Anyref);
            self.current_function().add_instructions(vec![
                W::global_get(&environment.this), W::local_set("$this"),
                W::global_get(&environment.new_target), W::local_set("$new_target"),
            ]);
        }
        if self.eval_code {
            let caller_scope = |name: &str| vec![W::global_get(name), W::ref_cast(WasmType::r#ref("$Scope"))];
            if self.strict {
                // Strict eval code declares everything in a new environment.
                let mut code = match &environment {
                    Some(environment) => caller_scope(&environment.scope),
                    None => vec![W::local_get("$scope")],
                };
                code.extend([W::call("$new_scope"), W::local_set("$scope")]);
                self.current_function().add_instructions(code);
            } else if let Some(environment) = environment.as_ref().filter(|environment| !environment.global) {
                // Sloppy direct eval in a function declares var and function
                // bindings in the caller's variable environment, unless a
                // lexical declaration in between has the name; new ones are
                // deletable.
                let mut code = vec![W::i32_const(4), W::global_set("$fs_eval_configurable")];
                let check = if environment.parameter_expressions {
                    "$fs_eval_check_parameter"
                } else {
                    "$fs_eval_check_var"
                };
                for name in var_names.iter().chain(&function_names) {
                    let offset = self.add_identifier(name);
                    code.extend(caller_scope(&environment.scope));
                    code.extend(caller_scope(&environment.var_scope));
                    code.extend([self.module.data_address(offset), W::call(check)]);
                }
                code.extend(caller_scope(&environment.var_scope));
                code.push(W::local_set("$scope"));
                self.current_function().add_instructions(code);
            } else {
                // Its var and function bindings are deletable global ones.
                let mut validation = vec![W::i32_const(4), W::global_set("$fs_eval_configurable")];
                if let Some(environment) = &environment {
                    // A direct eval in a block cannot hoist over its lexicals.
                    for name in var_names.iter().chain(&function_names) {
                        let offset = self.add_identifier(name);
                        validation.extend(caller_scope(&environment.scope));
                        validation.extend(caller_scope(&environment.var_scope));
                        validation.extend([self.module.data_address(offset), W::call("$fs_eval_check_var")]);
                    }
                }
                for name in var_names {
                    let offset = self.add_identifier(&name);
                    validation.extend([
                        W::local_get("$scope"), self.module.data_address(offset), W::call("$fs_validate_global_var"),
                    ]);
                }
                function_names.sort_by_key(|name| name.to_interned_string(&self.interner));
                function_names.dedup();
                for name in function_names {
                    let offset = self.add_identifier(&name);
                    validation.extend([self.module.data_address(offset), W::call("$fs_validate_global_function")]);
                }
                self.current_function().add_instructions(validation);
            }
            // Hoisting places var and function bindings after this marker.
            self.current_function().add_instruction(W::call("$fs_script_lexicals_instantiated"));
            if !self.strict && has_annex_b_block_function(script.statements()) {
                // Annex B.3.3 copies of block functions go to the variable
                // environment, where the hoisted var declarations were made.
                self.current_function().add_instructions(vec![
                    W::local_get("$scope"), W::local_set("$annex_b_var_scope"),
                ]);
            }
            if !self.strict {
                self.current_function().add_local_exact("$fs_eval_var_environment", WasmType::r#ref("$Scope"));
                self.current_function().add_local_exact("$fs_eval_lexical_scope", WasmType::r#ref("$Scope"));
                let mut code = vec![W::local_get("$scope"), W::local_set("$fs_eval_var_environment")];
                code.extend(match &environment {
                    Some(environment) => caller_scope(&environment.scope),
                    None => vec![W::local_get("$scope")],
                });
                code.extend([W::call("$new_scope"), W::local_set("$scope")]);
                self.current_function().add_instructions(code);
            }
            for (name, var_type) in &lexical_names {
                let unit_declarations = vec![
                    W::local_get("$scope"), self.module.data_address(*name), W::i32_const(*var_type),
                    W::call("$fs_predeclare_lexical"),
                ];
                self.current_function().add_instructions(unit_declarations);
            }
            if !self.strict {
                // Hoisted functions capture the eval lexical environment,
                // while their bindings belong to the variable environment.
                self.current_function().add_instructions(vec![
                    W::local_get("$scope"), W::local_set("$fs_eval_lexical_scope"),
                    W::i32_const(0), W::global_set("$fs_eval_configurable"),
                ]);
            }
        } else if !lexical_names.is_empty() || !var_names.is_empty() {
            // Validate all names before changing the global environment.
            for (name, _) in &lexical_names {
                let unit_declarations = vec![
                    W::local_get("$scope"), self.module.data_address(*name), W::call("$fs_validate_global_lexical"),
                ];
                self.current_function().add_instructions(unit_declarations);
            }
            let mut var_validation = vec![];
            for name in var_names {
                let offset = self.add_identifier(&name);
                var_validation.extend([
                    W::local_get("$scope"), self.module.data_address(offset), W::call("$fs_validate_global_var"),
                ]);
            }
            if !var_validation.is_empty() {
                self.current_function().add_instructions(vec![
                    W::global_get("$fs_global_lexical_filter"), W::I64Const(0), W::I64Ne,
                    W::r#if(var_validation, None),
                ]);
            }
            function_names.sort_by_key(|name| name.to_interned_string(&self.interner));
            function_names.dedup();
            for name in function_names {
                let offset = self.add_identifier(&name);
                let unit_declarations = vec![
                    self.module.data_address(offset), W::call("$fs_validate_global_function"),
                ];
                self.current_function().add_instructions(unit_declarations);
            }
            for (name, var_type) in &lexical_names {
                self.global_lexical_names.insert(*name);
                let unit_declarations = vec![
                    W::local_get("$scope"), self.module.data_address(*name), W::i32_const(*var_type),
                    W::call("$fs_predeclare_global_lexical"),
                ];
                self.current_function().add_instructions(unit_declarations);
            }
            self.current_function().add_instruction(W::call("$fs_script_lexicals_instantiated"));
        }
        let resource_stack = if statement_list_has_using(script.statements()) {
            let stack = self.current_function().add_local("$script_resources", WasmType::Anyref);
            self.current_function().add_instructions(vec![
                W::call("$fs_create_disposable_resources"),
                W::local_set(&stack),
            ]);
            self.resource_stack_locals.push(stack.clone());
            Some(stack)
        } else {
            None
        };
        // A direct eval can name any binding of an enclosing scope, which
        // Boa's escape analysis does not see from a nested function.
        self.enter_lexical_function(!contains_eval_identifier_for_arguments_mapping(script));
        let _ = script.visit_with(self);
        self.exit_lexical_function();
        if resource_stack.is_some() {
            self.resource_stack_locals.pop();
        }
        self.annex_b_lexical_scopes.pop();
        let instructions = body.borrow_mut().split_off(start);
        let instructions = if let Some(resource_stack) = resource_stack {
            finally::lower_with_completion_and_value(
                self.current_function(),
                instructions,
                |function, kind, value| {
                    finally::lower(
                        function,
                        vec![
                            W::local_get(&resource_stack),
                            W::local_get(kind),
                            W::local_get(value),
                            W::call("$fs_dispose_resources"),
                        ],
                        vec![W::ref_null_any(), W::local_set(&resource_stack)],
                    )
                },
            )
        } else {
            instructions
        };
        body.borrow_mut().push(W::block("$fs_script_boundary", Signature::default(), instructions));
        self.undefined_reads = None;
        self.nested_names = None;
        Ok(())
    }

    // this is exactly the same as the gen function name, but it just gets
    // the next function, doesn't advance the counters
    // TODO: refactor
    pub fn next_function_name(&mut self, s: Option<String>) -> String {
        let name = if let Some(s) = s {
            let s = s
                .strip_prefix("get ")
                .or_else(|| s.strip_prefix("set "))
                .or_else(|| s.strip_prefix("$"))
                .unwrap_or(&s);
            wat_name_fragment(s)
        } else {
            format!("function")
        };

        let entry = self.function_name_counters.entry(name.clone());
        match entry {
            Entry::Occupied(mut occupied) => {
                let next = occupied.get() + 1;
                format!("{name}-{next}")
            }
            Entry::Vacant(vacant) => {
                let next = 1;
                format!("{name}-{next}")
            }
        }
    }

    pub fn gen_function_name(&mut self, s: Option<String>) -> String {
        let name = if let Some(s) = s {
            let s = s
                .strip_prefix("get ")
                .or_else(|| s.strip_prefix("set "))
                .or_else(|| s.strip_prefix("$"))
                .unwrap_or(&s);
            wat_name_fragment(s)
        } else {
            format!("function")
        };

        let entry = self.function_name_counters.entry(name.clone());
        match entry {
            Entry::Occupied(mut occupied) => {
                let next = occupied.get() + 1;
                occupied.insert(next);
                format!("{name}-{next}")
            }
            Entry::Vacant(vacant) => {
                let next = 1;
                vacant.insert(next);
                format!("{name}-{next}")
            }
        }
    }

    fn add_symbol(&mut self, sym: Sym) -> i32 {
        if let Some(offset) = self.identifiers_map.get(&(sym.get() as i32)) {
            return *offset;
        }
        // Copy the interned UTF-16 bytes directly into the module's owned data;
        // no intermediate Vec<u16> or second lookup in identifiers_map.
        let bytes = bytemuck::cast_slice(self.interner.resolve_expect(sym).utf16()).to_vec();
        let (offset, _) = self.module.add_data(bytes);
        self.identifiers_map.insert(sym.get() as i32, offset as i32);
        offset as i32
    }

    pub fn add_identifier(&mut self, identifier: &Identifier) -> i32 {
        let sym = identifier.sym();
        let barrier = self.lexical_functions.last().map_or(0, |function| function.depth);
        let renamed = self.lexical_frames[barrier..]
            .iter()
            .rev()
            .find_map(|frame| frame.iter().find(|(name, _)| *name == sym).map(|(_, renamed)| *renamed));
        match renamed.flatten() {
            Some(key) => key,
            None => self.add_symbol(sym),
        }
    }

    /// Whether the lexical bindings with these names, all declared in
    /// `scope`, may be renamed to keys no other code uses: none may be
    /// `arguments` or escape according to Boa's scope analysis (no closure,
    /// direct eval or `with` reaches it), and the function must allow it
    /// (see translate_function_body).
    /// Every other lexical scope translated inside the function pushes a
    /// frame mapping its names to themselves, so references always resolve
    /// to the innermost binding of a name.
    fn lexicals_localizable(&mut self, scope: Option<&Scope>, names: &[Identifier]) -> bool {
        // A renamed binding lives in the current Scope, which inside `with`
        // may be the object environment itself.
        if !self.localize_lexicals || names.is_empty() || self.with_depth > 0
            || !self.lexical_functions.last().is_some_and(|function| function.allow_renames)
        {
            return false;
        }
        let Some(scope) = scope else { return false };
        names.iter().all(|name| {
            let text = self.interner.resolve_expect(name.sym()).to_string();
            let fits = self.add_symbol(name.sym()) <= RENAMED_ORIGINAL_MASK
                && self.lexical_functions.last().unwrap().renames.get(&name.sym()).copied().unwrap_or(0)
                    < RENAMED_LIMIT;
            fits && text != "arguments"
                && scope
                    .get_binding_reference(&text.as_str().into())
                    .is_some_and(|reference| reference.local())
        })
    }

    /// A lexical scope whose bindings keep their environment: its names
    /// resolve to their original keys until `pop_lexical_renames`.
    fn push_lexical_shadows(&mut self, names: impl IntoIterator<Item = Identifier>) {
        self.lexical_frames
            .push(names.into_iter().map(|name| (name.sym(), None)).collect());
    }

    /// Push a frame renaming each of `names` to a key no source string has,
    /// recorded for the binding optimizer; returns the keys in order.
    ///
    /// A key is RENAMED_TAG plus the binding's ordinal among same-named
    /// renames in its function, shifted above the original name's data
    /// offset (see create_reference_error). No data is added, so other
    /// strings keep the offsets they would have without renaming. Keys are
    /// unique within a function; across functions they may repeat, which is
    /// harmless since a renamed binding is only named inside its function,
    /// after its block entry has created it.
    fn push_lexical_renames(&mut self, names: &[Identifier]) -> Vec<i32> {
        let mut frame = Vec::new();
        let mut keys = Vec::new();
        for name in names {
            let original = self.add_symbol(name.sym());
            let function = self.lexical_functions.last_mut().unwrap();
            let ordinal = function.renames.entry(name.sym()).or_default();
            let key = RENAMED_TAG | ((*ordinal as i32) << RENAMED_ORIGINAL_BITS) | original;
            *ordinal += 1;
            self.localized_lexicals.insert(key, original);
            frame.push((name.sym(), Some(key)));
            keys.push(key);
        }
        self.lexical_frames.push(frame);
        keys
    }

    fn pop_lexical_renames(&mut self) {
        self.lexical_frames.pop();
    }

    /// Function translation boundary: renames never cross it.
    fn enter_lexical_function(&mut self, allow_renames: bool) {
        self.lexical_functions.push(LexicalFunction {
            depth: self.lexical_frames.len(),
            allow_renames,
            renames: HashMap::new(),
        });
    }

    fn set_pending_body_scope(&mut self, params: &FormalParameterList, scopes: &boa_ast::scope::FunctionScopes) {
        self.pending_body_scope = Some((std::ptr::from_ref(params) as usize, scopes.body_scope()));
    }

    fn exit_lexical_function(&mut self) {
        let depth = self.lexical_functions.pop().map_or(0, |function| function.depth);
        self.lexical_frames.truncate(depth);
    }

    fn current_function(&mut self) -> &mut WatFunction {
        self.function_stack.last_mut().unwrap()
    }

    /// The value of `new.target` where the lowered code runs: undefined
    /// directly in a static initializer (a function-like context of its own,
    /// possibly inlined into `init`, which has no such local).
    fn new_target_value(&mut self) -> W {
        let in_static_initializer = self.in_static_initialization
            && self.static_initialization_frame == self.function_stack.len();
        // Class field initializers (and arrows in them) see undefined too.
        if in_static_initializer
            || self.in_field_initializer
            || !self.current_function().locals.contains_key(tarnik_ast::NameText::new("$new_target"))
        {
            W::ref_null_any()
        } else {
            W::local_get("$new_target")
        }
    }

    /// Async generator bodies run as synchronous generator coroutines, so
    /// their awaits are suspensions which the async generator driver settles.
    fn in_async_generator(&self) -> bool {
        self.function_stack
            .last()
            .is_some_and(|function| self.async_generator_functions.iter().any(|n| n == &function.name))
    }

    /// The marker for an await in the current function body.
    fn await_marker(&self, used: bool) -> W {
        match (self.in_async_generator(), used) {
            (true, true) => W::call("$__yield_await__"),
            (true, false) => W::call("$__yield_await_drop__"),
            (false, true) => W::call("$__await__"),
            (false, false) => W::call("$__await_drop__"),
        }
    }

    fn uses_derived_lexical_this_cell(&self) -> bool {
        self.derived_lexical_context_frames
            .last()
            .copied()
            .unwrap_or(false)
            && !self
                .derived_constructor_frames
                .last()
                .copied()
                .unwrap_or(false)
    }

    fn derived_this_access_guard(&self) -> InstructionsList {
        if self
            .derived_constructor_frames
            .last()
            .copied()
            .unwrap_or(false)
        {
            let mut guard = if self.derived_super_cell_frames.last().copied().unwrap_or(false) {
                derived_cell_refresh()
            } else {
                Vec::new()
            };
            guard.extend([
                W::local_get("$__fs_derived_this_initialized"),
                W::call("$fs_require_derived_this"),
            ]);
            guard
        } else {
            Vec::new()
        }
    }

    fn derived_this_value(&self) -> InstructionsList {
        if self
            .derived_lexical_context_frames
            .last()
            .copied()
            .unwrap_or(false)
            && !self
                .derived_constructor_frames
                .last()
                .copied()
                .unwrap_or(false)
        {
            vec![
                W::local_get("$this"),
                W::call("$fs_derived_this_from_cell"),
            ]
        } else {
            vec![W::local_get("$this")]
        }
    }

    fn derived_this_access_value(&self) -> InstructionsList {
        if self.uses_derived_lexical_this_cell() {
            self.derived_this_value()
        } else {
            [self.derived_this_access_guard(), vec![W::local_get("$this")]].concat()
        }
    }

    fn lexical_arrow_captured_this(&mut self) -> W {
        let has_this_param = self
            .current_function()
            .params
            .iter()
            .any(|(maybe_name, _)| maybe_name.as_ref().is_some_and(|n| n == "$this"));
        let is_static_init = self.current_function().name == "init" && self.in_static_initialization;
        if has_this_param || is_static_init {
            W::local_get("$this")
        } else {
            self.init_this()
        }
    }

    /// `this` in top-level code: the global object, or a direct eval's caller's.
    fn init_this(&self) -> W {
        match &self.eval_environment {
            Some(environment) => W::global_get(&environment.this),
            None => W::global_get("$global_this"),
        }
    }

    /// The variable environment that a direct eval at this point declares into.
    fn direct_eval_var_scope(&mut self) -> Vec<W> {
        if self.parameter_context.is_some() {
            return vec![W::local_get("$scope")];
        }
        if self.current_function().locals.contains_key(tarnik_ast::NameText::new("$annex_b_var_scope")) {
            return vec![W::local_get("$annex_b_var_scope")];
        }
        if self.current_function().name == "init"
            || self.current_function().locals.contains_key(tarnik_ast::NameText::new("$__oxc_script_completion")) {
            if let Some(environment) = &self.eval_environment {
                return vec![W::global_get(&environment.var_scope), W::ref_cast(WasmType::r#ref("$Scope"))];
            }
            return vec![W::global_get("$global_scope"), W::ref_cast(WasmType::r#ref("$Scope"))];
        }
        // A function containing direct eval saves its variable environment.
        vec![W::local_get("$scope")]
    }

    fn translate_direct_eval(&mut self, call: &Call) -> InstructionsList {
        let callee = self.current_function().add_local("$eval_callee", WasmType::Anyref);
        let arguments = self
            .current_function()
            .add_local("$eval_arguments", WasmType::Ref("$JSArgs".into(), Nullable::True));
        let mut name = call.function();
        while let Expression::Parenthesized(parenthesized) = name {
            name = parenthesized.expression();
        }
        // Inside `with`, `eval` may resolve to an object's property, which is
        // called with the object as this unless it is %eval%.
        let (mut instructions, receiver) = match name {
            Expression::Identifier(identifier) if self.with_depth > 0 => {
                let (callee, receiver) = self.with_identifier_callee(identifier);
                (callee, Some(receiver))
            }
            _ => (self.translate_expression(call.function(), true), None),
        };
        instructions.push(W::local_set(&callee));
        if call.args().iter().any(|argument| matches!(argument, Expression::Spread(_))) {
            instructions.extend(self.translate_spread_arguments(call.args(), &arguments));
        } else {
            let values: Vec<_> = call
                .args()
                .iter()
                .map(|argument| {
                    let local = self.current_function().add_local("$eval_argument", WasmType::Anyref);
                    let mut code = self.translate_expression(argument, true);
                    code.push(W::local_set(&local));
                    (local, code)
                })
                .collect();
            for (_, code) in &values {
                instructions.extend(code.iter().cloned());
            }
            instructions.extend([
                W::ref_null_any(),
                W::i32_const(values.len() as i32),
                W::array_new("$JSArgs"),
                W::local_set(&arguments),
            ]);
            for (index, (local, _)) in values.iter().enumerate() {
                instructions.extend([
                    W::local_get(&arguments),
                    W::ref_cast(WasmType::r#ref("$JSArgs")),
                    W::i32_const(index as i32),
                    W::local_get(local),
                    W::array_set("$JSArgs"),
                ]);
            }
        }
        instructions.extend(self.finish_direct_eval(&callee, &arguments, receiver));
        instructions
    }

    fn finish_direct_eval(&mut self, callee: &tarnik_ast::Name, arguments: &tarnik_ast::Name, receiver: Option<W>) -> InstructionsList {
        let mut instructions = Vec::new();
        let this = self.translate_expression(&Expression::This, true);
        let var_scope = self.direct_eval_var_scope();
        let in_function = (self.current_function().name != "init"
            && !self.current_function().locals.contains_key(tarnik_ast::NameText::new("$__oxc_script_completion")))
            || self.eval_environment.as_ref().is_some_and(|environment| !environment.global);
        let in_parameters = self.parameter_context == Some(true);
        let derived_constructor = self.derived_constructor_frames.last() == Some(&true)
            || self.derived_lexical_context_frames.last() == Some(&true);
        // new.target is available where the function has its own; at top
        // level of direct eval code, the eval's caller's is passed on.
        let new_target = (self.current_function().locals.contains_key(tarnik_ast::NameText::new("$new_target"))
            || self.in_field_initializer
            || self.in_static_initialization)
            .then(|| vec![self.new_target_value()]);
        let in_class = self.private_name_environments.iter().any(|names| !names.is_empty());
        let flags = i32::from(self.strict)
            | (i32::from(in_function) << 1)
            | (i32::from(in_parameters) << 2)
            | (i32::from(derived_constructor) << 3)
            | (i32::from(self.in_field_initializer || self.in_static_initialization) << 4)
            | (i32::from(new_target.is_some()) << 5)
            | (i32::from(in_class) << 7)
            | (i32::from(self.with_depth > 0) << 8)
            | (i32::from(self.parameter_context.is_some()) << 9);
        instructions.push(W::local_get(callee));
        instructions.extend(receiver.clone());
        instructions.extend([
            W::local_get(arguments),
            W::ref_cast(WasmType::r#ref("$JSArgs")),
            W::local_get("$scope"),
        ]);
        instructions.extend(var_scope);
        instructions.extend(this);
        instructions.extend(new_target.unwrap_or_else(|| vec![W::ref_null_any()]));
        // Identifier spellings cannot contain line terminators. Keep this
        // immutable metadata in the unit's static data, shared by every call.
        use std::fmt::Write as _;
        let mut private_names = String::new();
        for (name, _, _, _) in self.private_name_environments.iter().flatten() {
            if !private_names.is_empty() { private_names.push('\n'); }
            write!(&mut private_names, "{}", self.interner.resolve_expect(*name)).unwrap();
        }
        let (private_at, private_length) = self.insert_data_string(&private_names);
        instructions.extend([
            self.module.data_address(private_at), W::i32_const(private_length),
            W::i32_const(flags),
            W::call(if receiver.is_some() { "$fs_direct_eval_with_base" } else { "$fs_direct_eval" }),
        ]);
        instructions
    }

    fn arrow_contains_lexical_context<N: VisitWith>(node: &N) -> bool {
        // Direct eval code may refer to any of them.
        [
            boa_ast::operations::ContainsSymbol::This,
            boa_ast::operations::ContainsSymbol::Super,
            boa_ast::operations::ContainsSymbol::NewTarget,
            boa_ast::operations::ContainsSymbol::DirectEval,
        ]
        .iter()
        .any(|symbol| boa_ast::operations::contains(node, *symbol))
    }

    fn translate_expression_in_function(
        &mut self,
        function_name: &str,
        expression: &Expression,
    ) -> InstructionsList {
        let function = self
            .module
            .get_function(function_name)
            .expect("target function exists while translating its body")
            .clone();
        self.enter_function(function);
        // A field initializer has its own initialized receiver. A class
        // defined inside a derived constructor must not borrow that outer
        // constructor's uninitialized-this flag or lexical arrow cell.
        let field = self.in_field_initializer;
        if field {
            self.derived_constructor_frames.push(false);
            self.derived_lexical_context_frames.push(false);
            self.derived_super_cell_frames.push(false);
        }
        let instructions = self.translate_expression(expression, true);
        if field {
            self.derived_super_cell_frames.pop();
            self.derived_lexical_context_frames.pop();
            self.derived_constructor_frames.pop();
        }
        let function = self.function_stack.pop().unwrap();
        self.module
            .get_function_mut(function_name)
            .expect("target function still exists after translating its body")
            .replace(function);
        instructions
    }

    fn enter_function(&mut self, function: WatFunction) {
        self.function_stack.push(function);
    }

    pub fn exit_function(&mut self) {
        let function = self.function_stack.pop().unwrap();
        let name = function.name.clone();
        self.module.add_function(function);
        if self.with_depth > 0 {
            object_environments::rewrite(&mut self.module, &name, true);
        } else if self.with_functions.remove(name.as_str()) {
            object_environments::rewrite(&mut self.module, &name, false);
        }
    }

    fn enter_block(&mut self) {
        self.current_block_number += 1;
    }

    fn exit_block(&mut self) {
        self.current_block_number -= 1;
    }

    fn current_block_name(&self) -> String {
        format!("$block-{}", self.current_block_number)
    }

    fn random_block_name(&self) -> String {
        let r: String = rand::thread_rng()
            .sample_iter(&Alphanumeric)
            .take(7)
            .map(char::from)
            .collect();

        format!("$block-{r}")
    }

    fn current_loop_name(&self) -> String {
        format!("$loop-{}", self.current_block_number)
    }

    fn current_loop_break_name(&self) -> String {
        format!("$break-{}", self.current_block_number)
    }

    fn current_continue_block_name(&self) -> String {
        format!("$continue-{}", self.current_block_number)
    }

    fn active_continue_target(&self) -> String {
        self.continue_targets
            .last()
            .cloned()
            .unwrap_or_else(|| self.current_continue_block_name())
    }

    fn active_break_target(&self) -> String {
        self.break_targets
            .last()
            .cloned()
            .unwrap_or_else(|| self.current_loop_break_name())
    }

    fn begin_iteration_body(
        &mut self,
        break_target: &str,
        continue_target: &str,
    ) -> (usize, Vec<Sym>) {
        self.break_targets.push(break_target.to_owned());
        self.continue_targets.push(continue_target.to_owned());
        let label_start = self.labelled_continue_targets.len();
        let pending_labels = std::mem::take(&mut self.pending_loop_labels);
        self.labelled_continue_targets.extend(
            pending_labels
                .iter()
                .copied()
                .map(|label| (label, continue_target.to_owned())),
        );
        (label_start, pending_labels)
    }

    fn end_iteration_body(&mut self, (label_start, pending_labels): (usize, Vec<Sym>)) {
        self.labelled_continue_targets.truncate(label_start);
        self.pending_loop_labels = pending_labels;
        self.continue_targets.pop();
        self.break_targets.pop();
    }

    fn translate_labelled_statement(
        &mut self,
        labelled: &boa_ast::statement::Labelled,
    ) -> InstructionsList {
        use boa_ast::statement::LabelledItem;

        self.enter_block();
        let label = labelled.label();
        let break_target = format!("$label-break-{}", self.current_block_number);
        self.labelled_break_targets
            .push((label, break_target.clone()));

        let item_is_loop_or_label = match labelled.item() {
            LabelledItem::Statement(statement) => matches!(
                statement,
                Statement::DoWhileLoop(_)
                    | Statement::ForLoop(_)
                    | Statement::ForInLoop(_)
                    | Statement::ForOfLoop(_)
                    | Statement::WhileLoop(_)
                    | Statement::Labelled(_)
            ),
            LabelledItem::FunctionDeclaration(_) => false,
        };
        if item_is_loop_or_label {
            self.pending_loop_labels.push(label);
        }
        let body = match labelled.item() {
            LabelledItem::Statement(statement) => self.translate_statement(statement),
            LabelledItem::FunctionDeclaration(declaration) => {
                self.translate_declaration(&Declaration::FunctionDeclaration(declaration.clone()))
            }
        };
        if item_is_loop_or_label {
            self.pending_loop_labels.pop();
        }
        self.labelled_break_targets.pop();
        self.exit_block();

        vec![W::block(&break_target, Signature::default(), body)]
    }

    fn translate_self_tail_call(&mut self, call: &Call, function: &str) -> InstructionsList {
        let arguments = self
            .current_function()
            .add_local("$tail_call_arguments", WasmType::Ref("$JSArgs".into(), Nullable::True));
        let mut instructions = Vec::new();
        if call.args().iter().any(|argument| matches!(argument, Expression::Spread(_))) {
            instructions.extend(self.translate_spread_arguments(call.args(), &arguments));
        } else {
            instructions.extend([
                W::ref_null_any(),
                W::i32_const(call.args().len() as i32),
                W::array_new("$JSArgs"),
                W::local_set(&arguments),
            ]);
            for (index, argument) in call.args().iter().enumerate() {
                let value = self.current_function().add_local("$tail_call_argument", WasmType::Anyref);
                instructions.extend(self.translate_expression(argument, true));
                instructions.extend([
                    W::local_set(&value),
                    W::local_get(&arguments),
                    W::ref_cast(WasmType::r#ref("$JSArgs")),
                    W::i32_const(index as i32),
                    W::local_get(&value),
                    W::array_set("$JSArgs"),
                ]);
            }
        }
        instructions.extend([
            // The named function-expression binding is immutable, and this
            // identifier call has undefined `this` in strict mode. Entering
            // its body creates a fresh scope and arguments binding.
            W::local_get("$parentScope"),
            W::ref_null_any(),
            W::local_get(&arguments),
            W::ref_cast(WasmType::r#ref("$JSArgs")),
            W::ref_null_any(),
            W::ReturnCall(format!("${function}").into()),
        ]);
        instructions
    }

    /// The callee's text when it is one the translator treats specially
    /// (`eval`, `setTimeout`, `console.log`, the preludes' `__fsLog`), else
    /// "": what comparing its `to_interned_string` with those names decides,
    /// without printing every callee (an immediately invoked function would
    /// print its whole body).
    fn special_callee(&self, function: &Expression) -> &'static str {
        use boa_ast::expression::access::PropertyAccessField;
        let printed = match function {
            Expression::Identifier(identifier) => identifier.to_interned_string(&self.interner),
            Expression::PropertyAccess(PropertyAccess::Simple(access))
                if matches!(access.target(), Expression::Identifier(_))
                    && matches!(access.field(), PropertyAccessField::Const(_)) =>
            {
                access.to_interned_string(&self.interner)
            }
            _ => return "",
        };
        match printed.as_str() {
            "eval" => "eval",
            "setTimeout" => "setTimeout",
            "console.log" => "console.log",
            "__fsLog" => "__fsLog",
            _ => "",
        }
    }

    fn is_direct_self_tail_call(call: &Call, name: Sym) -> bool {
        let mut callee = call.function();
        while let Expression::Parenthesized(parenthesized) = callee {
            callee = parenthesized.expression();
        }
        matches!(callee, Expression::Identifier(identifier) if identifier.sym() == name)
    }

    fn contains_tail_self_call(expression: &Expression, name: Sym) -> bool {
        match expression {
            Expression::Parenthesized(parenthesized) => {
                Self::contains_tail_self_call(parenthesized.expression(), name)
            }
            Expression::Call(call) => Self::is_direct_self_tail_call(call, name),
            Expression::Conditional(conditional) => {
                Self::contains_tail_self_call(conditional.if_true(), name)
                    || Self::contains_tail_self_call(conditional.if_false(), name)
            }
            Expression::Binary(binary) => match binary.op() {
                BinaryOp::Comma | BinaryOp::Logical(_) => {
                    Self::contains_tail_self_call(binary.rhs(), name)
                }
                _ => false,
            },
            _ => false,
        }
    }

    fn contains_tail_call(expression: &Expression) -> bool {
        match expression {
            Expression::Parenthesized(parenthesized) => Self::contains_tail_call(parenthesized.expression()),
            Expression::Call(_) | Expression::TaggedTemplate(_) => true,
            Expression::Conditional(conditional) => Self::contains_tail_call(conditional.if_true()) || Self::contains_tail_call(conditional.if_false()),
            Expression::Binary(binary) => match binary.op() {
                BinaryOp::Comma | BinaryOp::Logical(_) => Self::contains_tail_call(binary.rhs()),
                _ => false,
            },
            _ => false,
        }
    }

    /// Lower a return expression with tail position propagated through the
    /// expression forms whose evaluation selects a returned value. Every
    /// non-call path returns the exact expression value, while only a direct
    /// call to the statically safe named function-expression binding becomes a
    /// Wasm return_call.
    fn translate_tail_return_expression(
        &mut self,
        expression: &Expression,
        target: &TailSelfTarget,
    ) -> InstructionsList {
        match expression {
            Expression::Parenthesized(parenthesized) => {
                self.translate_tail_return_expression(parenthesized.expression(), target)
            }
            Expression::Call(call) if target.name.is_some_and(|name| Self::is_direct_self_tail_call(call, name)) => self.translate_self_tail_call(call, &target.function),
            Expression::Call(call) if !call.args().iter().any(|arg| matches!(arg, Expression::Spread(_)))
                && !matches!(self.special_callee(call.function()), "eval" | "console.log" | "__fsLog" | "setTimeout") => {
                self.translate_call(call, W::ref_null_any(), W::ref_null_any(), None, true, Some(target))
            }
            Expression::TaggedTemplate(template) => self.translate_tagged_template(template, Some(target)),
            Expression::Conditional(conditional) => {
                let mut instructions = self.translate_expression(conditional.condition(), true);
                instructions.extend([W::call("$ToBoolean"), W::I31GetS]);
                let then_instructions =
                    self.translate_tail_return_expression(conditional.if_true(), target);
                let else_instructions =
                    self.translate_tail_return_expression(conditional.if_false(), target);
                instructions.push(W::r#if(then_instructions, Some(else_instructions)));
                instructions
            }
            Expression::Binary(binary) => match binary.op() {
                BinaryOp::Comma => {
                    let mut instructions = self.translate_expression(binary.lhs(), false);
                    instructions.extend(
                        self.translate_tail_return_expression(binary.rhs(), target),
                    );
                    instructions
                }
                BinaryOp::Logical(logical_op) => {
                    let lhs = self
                        .current_function()
                        .add_local("$tail_return_lhs", WasmType::Anyref);
                    let condition = match logical_op {
                        LogicalOp::And => vec![W::call("$cast_ref_to_i32_bool")],
                        LogicalOp::Or => vec![W::call("$cast_ref_to_i32_bool"), W::I32Eqz],
                        LogicalOp::Coalesce => vec![W::call("$is_null_or_undefined")],
                    };
                    let mut instructions = self.translate_expression(binary.lhs(), true);
                    instructions.extend([W::local_set(&lhs), W::local_get(&lhs)]);
                    instructions.extend(condition);
                    let tail = self.translate_tail_return_expression(binary.rhs(), target);
                    let short_circuit = vec![W::local_get(&lhs), W::r#return()];
                    instructions.push(W::r#if(tail, Some(short_circuit)));
                    instructions
                }
                _ => {
                    let mut instructions = self.translate_expression(expression, true);
                    instructions.push(W::r#return());
                    instructions
                }
            },
            _ => {
                let mut instructions = self.translate_expression(expression, true);
                instructions.push(W::r#return());
                instructions
            }
        }
    }

    fn translate_return(&mut self, ret: &Return) -> InstructionsList {
        if self
            .derived_constructor_frames
            .last()
            .copied()
            .unwrap_or(false)
        {
            let mut instructions = ret
                .target()
                .map(|target| self.translate_expression(target, true))
                .unwrap_or_else(|| vec![W::ref_null_any()]);
            instructions.push(W::r#return());
            return instructions;
        }
        if self.tail_call_barrier_depth == 0 {
            if let (Some(target), Some(context)) = (
                ret.target(),
                self.tail_self_targets.last().and_then(|target| target.as_ref()),
            ) {
                if self.resource_stack_locals.len() == context.resource_depth
                    && context.name.map_or_else(|| Self::contains_tail_call(target), |name| Self::contains_tail_self_call(target, name) || Self::contains_tail_call(target))
                {
                    let context = context.clone();
                    return self.translate_tail_return_expression(target, &context);
                }
            }
        }
        let mut instructions = Vec::new();
        if let Some(target) = ret.target() {
            instructions.append(&mut self.translate_expression(target, true));
            // An explicit async generator return awaits its operand inside
            // the body (13.10.1), so a rejection is catchable at the return.
            if self.in_async_generator() {
                instructions.push(self.await_marker(true));
            }
        } else {
            instructions.push(W::ref_null_any());
        }
        instructions.push(W::r#return());
        instructions
    }

    fn translate_binding(
        &mut self,
        var_instructions: InstructionsList,
        binding: &Binding,
        init: Option<&Expression>,
        var_type: Option<VarType>,
    ) -> InstructionsList {
        let mut result = vec![];
        // Defaults are evaluated only for undefined, including parameters of
        // async functions (where any exception must reject the returned promise).
        let mut selected = var_instructions;
        if let Some(init) = init {
            let value = self.current_function().add_local("$binding_value", WasmType::Anyref);
            let mut fallback = match binding {
                Binding::Identifier(identifier) => {
                    let name = self.interner.resolve_expect(identifier.sym()).to_string();
                    self.translate_named_evaluation(init, &name)
                }
                Binding::Pattern(_) => self.translate_expression(init, true),
            };
            fallback.push(W::local_set(&value));
            selected.extend([W::local_set(&value), W::local_get(&value), W::RefTest(WasmType::NullRef),
                W::r#if(fallback, None), W::local_get(&value)]);
        }
        match binding {
            Binding::Identifier(identifier) => {
                let offset = self.add_identifier(identifier);
                result.append(&mut vec![
                    W::local_get("$scope"),
                    self.module.data_address(offset),
                    ..selected,
                    W::i32_const(var_type.unwrap().to_i32()),
                    W::call("$declare_variable"),
                ]);
            }
            Binding::Pattern(pattern) => {
                result.append(&mut self.translate_pattern(
                    selected,
                    vec![W::ref_null_any()],
                    pattern,
                    var_type,
                ));
            }
        }

        result
    }

    // A destructuring initializer runs only when the selected value is
    // undefined; JS null is represented separately and must pass through.
    fn translate_pattern_default(
        &mut self,
        mut value: InstructionsList,
        default: Option<&Expression>,
        inferred_name: Option<&str>,
    ) -> InstructionsList {
        if let Some(default) = default {
            let selected = self.current_function().add_local("$pattern_default", WasmType::Anyref);
            let mut fallback = if let Some(name) = inferred_name {
                self.translate_named_evaluation(default, name)
            } else {
                self.translate_expression(default, true)
            };
            fallback.push(W::local_set(&selected));
            value.extend([
                W::local_set(&selected), W::local_get(&selected), W::RefTest(WasmType::NullRef),
                W::r#if(fallback, None), W::local_get(&selected),
                W::ref_null_any(), W::local_set(&selected),
            ]);
        }
        value
    }

    // Emit once per module, only when lowering a native array-pattern hole.
    // Keep this out of the shared runtime so programs without elisions pay no
    // code-size cost; linked units can call the existing iterator primitives.
    fn ensure_pattern_elision_step(&mut self) {
        if self.module.get_function("$fs_iterator_elision_step").is_some() {
            return;
        }
        let mut function = WatFunction::new("fs_iterator_elision_step");
        function.add_param("$iterator", &WasmType::Anyref);
        function.add_param("$next", &WasmType::Anyref);
        function.set_results(vec![WasmType::Anyref]);
        // Intrinsic next methods still compute their values. Only the user
        // result's value getter is skipped; next/result/done validation stays.
        function.add_instructions(vec![
            W::local_get("$iterator"), W::local_get("$next"),
            W::call("$get_iterator_next"), W::call("$is_iterator_done"),
            W::r#if(vec![W::global_get("$fs_iterator_done_marker"), W::Return], None),
            W::ref_null_any(),
        ]);
        self.module.add_function(function);
    }

    // IteratorStepValue marks an iterator exhausted when next, done, or value
    // throws. Set the flag before invoking guest code and clear it only once
    // an element has been obtained; cleanup must not close a failed step.
    fn pattern_iterator_step(
        iterator: &str,
        next: &str,
        done: &str,
        step: &str,
        value: &str,
        read_value: bool,
    ) -> InstructionsList {
        let mut available = Vec::new();
        if read_value {
            available.extend([W::local_get(step), W::local_set(value)]);
        }
        available.extend([W::i32_const(0), W::local_set(done)]);
        // fs_iterator_step returns the value itself, or a done marker.
        vec![
            W::ref_null_any(), W::local_set(value),
            W::local_get(done), W::I32Eqz,
            W::r#if(vec![
                W::i32_const(1), W::local_set(done),
                W::local_get(iterator), W::local_get(next),
                W::call(if read_value { "$fs_iterator_step" } else { "$fs_iterator_elision_step" }), W::local_set(step),
                W::local_get(step), W::call("$fs_iterator_step_done"), W::I32Eqz,
                W::r#if(available, None),
                W::ref_null_any(), W::local_set(step),
            ], None),
        ]
    }

    // Destructuring assignment evaluates a property reference before reading
    // the next iterator value. Keep its base and key in locals so this order
    // also survives a suspended default initializer.
    fn translate_pattern_property_target(
        &mut self,
        access: &PropertyAccess,
        assign: InstructionsList,
        roots: &mut Vec<tarnik_ast::Name>,
    ) -> InstructionsList {
        use boa_ast::expression::access::PropertyAccessField;
        let base = self.current_function().add_local("$pattern_target", WasmType::Anyref);
        let value = self.current_function().add_local("$pattern_assigned", WasmType::Anyref);
        let receiver = self.current_function().add_local("$pattern_super_receiver", WasmType::Anyref);
        roots.push(base.clone());
        roots.push(value.clone());
        roots.push(receiver.clone());
        match access {
            PropertyAccess::Simple(simple) => {
                let target = self.translate_expression(simple.target(), true);
                match simple.field() {
                    PropertyAccessField::Const(sym) => {
                        let offset = self.add_symbol(*sym);
                        vec![
                            ..target, W::local_set(&base), ..assign, W::local_set(&value),
                            W::local_get(&base), self.module.data_address(offset), W::local_get(&value),
                            W::call("$set_property_value"),
                            W::ref_null_any(), W::local_set(&base), W::ref_null_any(), W::local_set(&value),
                        ]
                    }
                    PropertyAccessField::Expr(expression) => {
                        let key = self.current_function().add_local("$pattern_key", WasmType::Anyref);
                        roots.push(key.clone());
                        let key_value = self.translate_expression(expression, true);
                        vec![
                            ..target, W::local_set(&base), ..key_value, W::local_set(&key),
                            ..assign, W::local_set(&value),
                            W::local_get(&base), W::local_get(&key), W::local_get(&value),
                            W::call("$set_property_or_array_value"),
                            W::ref_null_any(), W::local_set(&base), W::ref_null_any(), W::local_set(&key),
                            W::ref_null_any(), W::local_set(&value),
                        ]
                    }
                }
            }
            PropertyAccess::Private(private) => {
                let target = self.translate_expression(private.target(), true);
                let (depth, slot) = self
                    .resolve_private_name(private.field().description())
                    .expect("private access has a lexically validated declaration");
                vec![
                    ..target,
                    W::local_set(&base),
                    ..assign,
                    W::local_set(&value),
                    W::local_get(&base),
                    ..self.private_environment_instructions(depth),
                    W::i32_const(slot),
                    W::local_get(&value),
                    W::call("$fs_set_private_field"),
                    W::ref_null_any(),
                    W::local_set(&base),
                    W::ref_null_any(),
                    W::local_set(&value),
                ]
            }
            PropertyAccess::Super(super_access) => match super_access.field() {
                PropertyAccessField::Const(sym) => {
                    let offset = self.add_symbol(*sym);
                    let mut instructions = if self.uses_derived_lexical_this_cell() {
                        vec![
                            ..self.derived_this_value(),
                            W::local_set(&receiver),
                        ]
                    } else {
                        self.derived_this_access_guard()
                    };
                    instructions.extend([
                        W::call("$get_super"),
                        W::local_set(&base),
                    ]);
                    instructions.extend(assign);
                    instructions.extend([
                        W::local_set(&value),
                        W::local_get(&base),
                        self.module.data_address(offset),
                    ]);
                    if self.uses_derived_lexical_this_cell() {
                        instructions.push(W::local_get(&receiver));
                    } else {
                        instructions.push(W::local_get("$this"));
                    }
                    instructions.extend([
                        W::local_get(&value),
                        W::call("$fs_set_named_super_property"),
                        W::ref_null_any(),
                        W::local_set(&base),
                        W::ref_null_any(),
                        W::local_set(&receiver),
                        W::ref_null_any(),
                        W::local_set(&value),
                    ]);
                    instructions
                }
                PropertyAccessField::Expr(_) => {
                    self.translate_property_access(access, Some(assign))
                }
            },
        }
    }

    // Keep conditional var-pattern values outside declaration arguments so
    // hoisting sees their canonical four-argument form, even without binding
    // optimization. This applies to computed keys as well as defaults.
    fn append_pattern_binding(&mut self, result: &mut InstructionsList, key: i32, mut value: InstructionsList, kind: Option<&VarType>) {
        let saved = if kind.is_some_and(|kind| matches!(kind, VarType::Var)) && value.iter().any(W::is_block_type) {
            let saved = self.current_function().add_local("$pattern_var_initializer", WasmType::Anyref);
            result.append(&mut value);
            result.push(W::local_set(&saved));
            value.push(W::local_get(&saved));
            Some(saved)
        } else { None };
        result.extend([W::local_get("$scope"), self.module.data_address(key)]);
        result.extend(value);
        if let Some(kind) = kind { result.extend([W::I32Const(kind.to_i32()), W::call("$declare_variable")]); }
        else { result.push(W::call("$assign_variable")); }
        if let Some(saved) = saved { result.extend([W::ref_null_any(), W::local_set(saved)]); }
    }

    fn translate_pattern(
        &mut self,
        var_instructions: InstructionsList,
        assign: InstructionsList,
        pattern: &Pattern,
        var_type: Option<VarType>,
    ) -> InstructionsList {
        if self.with_depth > 0 && matches!(var_type, Some(VarType::Var)) {
            // Inside `with`, a var binding pattern initializes each name as
            // PutValue(ResolveBinding(name)), in an assignment pattern's
            // order: a computed key, then the reference, then the value.
            // Hoisting still declares the names.
            let mut result = Vec::new();
            for name in boa_ast::operations::bound_names(pattern) {
                let offset = self.add_identifier(&name);
                result.extend([
                    W::local_get("$scope"), self.module.data_address(offset), W::ref_null_any(),
                    W::i32_const(VAR_WITHOUT_INITIALIZER), W::call("$declare_variable"),
                ]);
            }
            result.extend(self.translate_pattern(var_instructions, assign, pattern, None));
            return result;
        }
        // Without object rest, there is nothing to exclude or copy: every
        // property must be read from the original receiver, including repeats.
        let object_without_rest = match pattern {
            Pattern::Object(object) => !object.bindings().iter().any(|element| matches!(element,
                boa_ast::pattern::ObjectPatternElement::RestProperty { .. }
                | boa_ast::pattern::ObjectPatternElement::AssignmentRestPropertyAccess { .. })),
            _ => false,
        };
        let object_has_rest = matches!(pattern, Pattern::Object(_)) && !object_without_rest;
        let object_assignment_pattern = matches!(pattern, Pattern::Object(_)) && var_type.is_none();
        let current_argument = self
            .current_function()
            .add_local("$current_argument", WasmType::Anyref);
        let mut result = vec![..var_instructions, W::local_set(&current_argument)];
        if assign.as_slice() != [W::ref_null_any()] {
            result.extend([
                W::local_get(&current_argument), W::RefTest(WasmType::NullRef),
                W::r#if(vec![..assign, W::local_set(&current_argument)], None),
            ]);
        }
        if matches!(pattern, Pattern::Object(_)) {
            result.extend([W::local_get(&current_argument), W::call("$fs_object_pattern_require")]);
        }
        let object_exclusions = if object_has_rest {
            let count = match pattern {
                Pattern::Object(object) => object.bindings().iter().filter(|element| !matches!(element,
                    boa_ast::pattern::ObjectPatternElement::RestProperty { .. }
                    | boa_ast::pattern::ObjectPatternElement::AssignmentRestPropertyAccess { .. })).count(),
                _ => 0,
            };
            if count == 0 {
                None
            } else {
                let excluded = self.current_function().add_local("$pattern_excluded", WasmType::Anyref);
                result.extend([W::ref_null_any(), W::i32_const(count as i32), W::array_new("$AnyrefArray"), W::local_set(&excluded)]);
                Some(excluded)
            }
        } else { None };
        let object_selected_value = object_exclusions.as_ref().map(|_| self.current_function().add_local("$pattern_selected_value", WasmType::Anyref));
        let object_pattern_key = (object_exclusions.is_some() || (var_type.is_none() && matches!(pattern, Pattern::Object(_))))
            .then(|| self.current_function().add_local("$pattern_property_key", WasmType::Anyref));
        let mut object_temporary_roots: Vec<(tarnik_ast::Name, bool)> = Vec::new();
        match pattern {
            Pattern::Object(object_pattern) => {
                use boa_ast::pattern::ObjectPatternElement;
                let mut exclusion_index = 0i32;
                for element in object_pattern.bindings() {
                    match element {
                        ObjectPatternElement::RestProperty { ident } => {
                            let offset = self.add_identifier(ident);
                            if let Some(var_type) = &var_type {
                                result.extend([W::local_get("$scope"), self.module.data_address(offset), W::local_get(&current_argument)]);
                                if let Some(excluded) = &object_exclusions {
                                    result.extend([W::local_get(excluded), W::ref_cast(WasmType::r#ref("$AnyrefArray")), W::call("$fs_copy_object_rest")]);
                                } else {
                                    result.push(W::call("$fs_copy_object_rest_empty"));
                                }
                                result.extend([W::I32Const(var_type.to_i32()), W::call("$declare_variable")]);
                            } else {
                                let reference = self.current_function().add_local("$pattern_reference", WasmType::ref_null("$Scope"));
                                object_temporary_roots.push((reference.clone(), true));
                                result.extend([W::local_get("$scope"), self.module.data_address(offset), W::call("$fs_resolve_binding"), W::local_set(&reference), W::local_get(&current_argument)]);
                                if let Some(excluded) = &object_exclusions {
                                    result.extend([W::local_get(excluded), W::ref_cast(WasmType::r#ref("$AnyrefArray")), W::call("$fs_copy_object_rest")]);
                                } else {
                                    result.push(W::call("$fs_copy_object_rest_empty"));
                                }
                                let value = self.current_function().add_local("$pattern_rest_value", WasmType::Anyref);
                                object_temporary_roots.push((value.clone(), false));
                                result.extend([W::local_set(&value), W::local_get(&reference), self.module.data_address(offset), W::local_get(&value), W::call("$fs_put_binding_reference"), W::ref_null_any(), W::local_set(&value), W::ref_null(WasmType::ref_null("$Scope")), W::local_set(&reference)]);
                            }
                            continue;
                        }
                        ObjectPatternElement::AssignmentRestPropertyAccess { access } => {
                            let mut assign = vec![W::local_get(&current_argument)];
                            if let Some(excluded) = &object_exclusions {
                                assign.extend([W::local_get(excluded), W::ref_cast(WasmType::r#ref("$AnyrefArray")), W::call("$fs_copy_object_rest")]);
                            } else {
                                assign.push(W::call("$fs_copy_object_rest_empty"));
                            }
                            let mut target_roots = Vec::new();
                            result.append(&mut self.translate_pattern_property_target(access, assign, &mut target_roots));
                            object_temporary_roots.extend(target_roots.into_iter().map(|root| (root, false)));
                            continue;
                        }
                        _ => {}
                    }
                    let slot = exclusion_index;
                    exclusion_index += 1;
                    let rest_source = object_exclusions.as_ref();
                    let make_value = |compiler: &mut Self, name: &PropertyName| -> InstructionsList {
                        if let Some(excluded) = rest_source {
                            let key = object_pattern_key.as_ref().unwrap();
                            let key_expr = match name {
                                PropertyName::Literal(sym) => {
                                    let offset = compiler.add_symbol(sym.to_owned());
                                    vec![compiler.module.data_address(offset), W::call("$offset_to_string")]
                                }
                                PropertyName::Computed(expression) => {
                                    let mut instructions = compiler.translate_expression(expression, true);
                                    instructions.push(W::call("$ToPropertyKey"));
                                    instructions
                                }
                            };
                            let mut instructions = vec![..key_expr, W::local_set(key), W::local_get(&current_argument), W::local_get(key), W::local_get(excluded), W::ref_cast(WasmType::r#ref("$AnyrefArray")), W::i32_const(slot), W::call("$fs_destructure_get_property")];
                            // The computed key temporary is immediately cleared after Get.
                            let selected_value = object_selected_value.as_ref().unwrap();
                            instructions.extend([W::local_set(selected_value), W::ref_null_any(), W::local_set(key), W::local_get(selected_value)]);
                            instructions
                        } else {
                            match name {
                                PropertyName::Literal(sym) => {
                                    let offset = compiler.add_symbol(sym.to_owned());
                                    vec![W::local_get(&current_argument), compiler.module.data_address(offset), W::call("$get_property_value")]
                            }
                                PropertyName::Computed(expression) => vec![W::local_get(&current_argument), ..compiler.translate_expression(expression, true), W::call("$ToPropertyKey"), W::call("$get_property_or_array_value")],
                        }
                        }
                    };
                    match element {
                        ObjectPatternElement::SingleName {
                            name,
                            ident,
                            default_init,
                        } => {
                            let var_name_offset = self.add_identifier(ident);
                            if var_type.is_none() {
                                let key = object_pattern_key.as_ref().unwrap();
                                let key_expr = match name {
                                    PropertyName::Literal(sym) => {
                                        let offset = self.add_symbol(sym.to_owned());
                                        vec![self.module.data_address(offset), W::call("$offset_to_string")]
                                    }
                                    PropertyName::Computed(expression) => {
                                        let mut instructions = self.translate_expression(expression, true);
                                        instructions.push(W::call("$ToPropertyKey"));
                                        instructions
                                    }
                                };
                                let reference = self.current_function().add_local("$pattern_reference", WasmType::ref_null("$Scope"));
                                let value = self.current_function().add_local("$pattern_assigned_value", WasmType::Anyref);
                                object_temporary_roots.push((reference.clone(), true));
                                object_temporary_roots.push((value.clone(), false));
                                result.extend(vec![..key_expr, W::local_set(key), W::local_get("$scope"), self.module.data_address(var_name_offset),
                                    W::call("$fs_resolve_binding"), W::local_set(&reference), W::local_get(&current_argument), W::local_get(key)]);
                                if let Some(excluded) = &object_exclusions {
                                    result.extend([W::local_get(excluded), W::ref_cast(WasmType::r#ref("$AnyrefArray")), W::I32Const(slot), W::call("$fs_destructure_get_property")]);
                                } else {
                                    result.push(W::call("$get_property_or_array_value"));
                                }
                                result.push(W::local_set(&value));
                                let inferred_name = self.interner.resolve_expect(ident.sym()).to_string();
                                let selected = self.translate_pattern_default(vec![W::local_get(&value)], default_init.as_ref(), Some(&inferred_name));
                                result.extend(vec![..selected, W::local_set(&value), W::local_get(&reference), self.module.data_address(var_name_offset), W::local_get(&value), W::call("$fs_put_binding_reference"),
                                    W::ref_null_any(), W::local_set(&value), W::ref_null_any(), W::local_set(key), W::ref_null(WasmType::ref_null("$Scope")), W::local_set(&reference)]);
                                continue;
                            }
                            if object_without_rest {
                                let value = match name {
                                    PropertyName::Literal(sym) => {
                                        let offset = self.add_symbol(sym.to_owned());
                                        vec![W::local_get(&current_argument), self.module.data_address(offset),
                                            W::call("$get_property_value")]
                                    }
                                    PropertyName::Computed(expression) => vec![
                                        W::local_get(&current_argument),
                                        ..self.translate_expression(expression, true), W::call("$ToPropertyKey"),
                                        W::call("$get_property_or_array_value"),
                                    ],
                                };
                                let inferred_name = self.interner.resolve_expect(ident.sym()).to_string();
                                let value = self.translate_pattern_default(value, default_init.as_ref(), Some(&inferred_name));
                                self.append_pattern_binding(&mut result, var_name_offset, value, var_type.as_ref());
                                continue;
                            }
                            if let Some(init) = default_init {
                                let value = make_value(self, name);
                                let inferred_name = self.interner.resolve_expect(ident.sym()).to_string();
                                let value = self.translate_pattern_default(value, Some(init), Some(&inferred_name));
                                self.append_pattern_binding(&mut result, var_name_offset, value, var_type.as_ref());
                            } else {
                                let value = make_value(self, name);
                                self.append_pattern_binding(&mut result, var_name_offset, value, var_type.as_ref());
                                }
                            if let Some(selected_value) = &object_selected_value { result.extend([W::ref_null_any(), W::local_set(selected_value)]); }
                        }
                        ObjectPatternElement::RestProperty { ident } => {
                            unreachable!("handled before explicit object properties")
                        }
                        ObjectPatternElement::AssignmentPropertyAccess {
                            name,
                            access,
                            default_init,
                        } => {
                            let key = object_pattern_key.as_ref().unwrap();
                            let key_expr = match name {
                                PropertyName::Literal(sym) => {
                                    let offset = self.add_symbol(sym.to_owned());
                                    vec![self.module.data_address(offset), W::call("$offset_to_string")]
                                }
                                PropertyName::Computed(expression) => {
                                    let mut instructions = self.translate_expression(expression, true);
                                    instructions.push(W::call("$ToPropertyKey"));
                                    instructions
                                }
                            };
                            result.extend(vec![..key_expr, W::local_set(key)]);
                            let mut value = vec![W::local_get(&current_argument), W::local_get(key)];
                            if let Some(excluded) = &object_exclusions {
                                value.extend([W::local_get(excluded), W::ref_cast(WasmType::r#ref("$AnyrefArray")), W::I32Const(slot), W::call("$fs_destructure_get_property")]);
                            } else {
                                value.push(W::call("$get_property_or_array_value"));
                            }
                            let assign = self.translate_pattern_default(value, default_init.as_ref(), None);
                            let mut target_roots = Vec::new();
                            result.append(&mut self.translate_pattern_property_target(access, assign, &mut target_roots));
                            object_temporary_roots.extend(target_roots.into_iter().map(|root| (root, false)));
                            result.extend([W::ref_null_any(), W::local_set(key)]);
                            if let Some(selected_value) = &object_selected_value { result.extend([W::ref_null_any(), W::local_set(selected_value)]); }
                        }
                        ObjectPatternElement::AssignmentRestPropertyAccess { access } => {
                            unreachable!("handled before explicit object properties")
                        }
                        ObjectPatternElement::Pattern {
                            name,
                            pattern,
                            default_init,
                        } => {
                            let var_instructions = make_value(self, name);
                            let assign = if let Some(init) = default_init {
                                self.translate_expression(init, true)
                            } else {
                                vec![W::ref_null_any()]
                            };
                            result.append(&mut self.translate_pattern(
                                var_instructions,
                                assign,
                                pattern,
                                var_type.clone(),
                            ));
                            if let Some(selected_value) = &object_selected_value { result.extend([W::ref_null_any(), W::local_set(selected_value)]); }
                        }
                    }
                }
            }
            Pattern::Array(array_pattern) => {
                let iterator = self.current_function().add_local("$pattern_iterator", WasmType::Anyref);
                let next = self.current_function().add_local("$pattern_next", WasmType::Anyref);
                let done = self.current_function().add_local("$pattern_done", WasmType::I32);
                let step = self.current_function().add_local("$pattern_step", WasmType::Anyref);
                let value = self.current_function().add_local("$pattern_value", WasmType::Anyref);
                // Acquisition is inside cleanup so a throwing next getter does
                // not retain the iterator in a reusable function local. It is
                // not yet a complete IteratorRecord and must not be closed.
                result.extend([W::i32_const(1), W::local_set(&done)]);
                let mut bindings = vec![
                    W::local_get(&current_argument), W::call("$get_iterator"), W::local_set(&iterator),
                    W::ref_null_any(), W::local_set(&current_argument),
                    W::local_get(&iterator), W::call("$get_iterator_next_method"), W::local_set(&next),
                    W::i32_const(0), W::local_set(&done),
                ];
                let mut temporary_roots = Vec::new();
                let mut binding_references = Vec::new();
                for element in array_pattern.bindings() {
                    match element {
                        boa_ast::pattern::ArrayPatternElement::Elision => {
                            self.ensure_pattern_elision_step();
                            bindings.extend(Self::pattern_iterator_step(&iterator, &next, &done, &step, &value, false));
                        }
                        boa_ast::pattern::ArrayPatternElement::SingleName {
                            ident,
                            default_init,
                        } => {
                            let offset = self.add_identifier(ident);
                            let inferred_name = self.interner.resolve_expect(ident.sym()).to_string();
                            let reference = if var_type.is_none() {
                                let reference = self.current_function().add_local("$pattern_reference", WasmType::ref_null("$Scope"));
                                bindings.extend([W::local_get("$scope"), self.module.data_address(offset),
                                    W::call("$fs_resolve_binding"), W::local_set(&reference)]);
                                binding_references.push(reference.clone());
                                Some(reference)
                            } else { None };
                            let mut selected = Self::pattern_iterator_step(&iterator, &next, &done, &step, &value, true);
                            selected.push(W::local_get(&value));
                            let selected = self.translate_pattern_default(selected, default_init.as_ref(), Some(&inferred_name));
                            bindings.extend(selected);
                            bindings.push(W::local_set(&value));
                            if let Some(var_type) = &var_type {
                                bindings.extend([W::local_get("$scope"), self.module.data_address(offset), W::local_get(&value),
                                    W::I32Const(var_type.to_i32()), W::call("$declare_variable")]);
                            } else {
                                bindings.extend([W::local_get(reference.as_ref().unwrap()), self.module.data_address(offset),
                                    W::local_get(&value), W::call("$fs_put_binding_reference")]);
                            }
                        }
                        boa_ast::pattern::ArrayPatternElement::PropertyAccess {
                            access,
                            default_init,
                        } => {
                            let mut selected = Self::pattern_iterator_step(&iterator, &next, &done, &step, &value, true);
                            selected.push(W::local_get(&value));
                            let assign = self.translate_pattern_default(selected, default_init.as_ref(), None);
                            bindings.append(&mut self.translate_pattern_property_target(access, assign, &mut temporary_roots));
                        }
                        boa_ast::pattern::ArrayPatternElement::Pattern {
                            pattern,
                            default_init,
                        } => {
                            let assign = if let Some(init) = default_init {
                                self.translate_expression(init, true)
                            } else {
                                vec![W::ref_null_any()]
                            };

                            let mut var_instructions = Self::pattern_iterator_step(&iterator, &next, &done, &step, &value, true);
                            var_instructions.push(W::local_get(&value));

                            bindings.append(&mut self.translate_pattern(
                                var_instructions,
                                assign,
                                pattern,
                                var_type.clone(),
                            ));
                        }
                        rest => {
                            // A rest element consumes the iterator into a fresh
                            // dense Array. Keep the temporary nullable for
                            // generator/async frame snapshots.
                            let array = self.current_function().add_local("$pattern_rest", WasmType::Anyref);
                            temporary_roots.push(array.clone());
                            let loop_label = format!("$pattern_rest_loop{}", array);
                            let break_label = format!("$pattern_rest_break{}", array);
                            let mut consume = vec![
                                W::i32_const(0), W::call("$create_array"), W::local_set(&array),
                            ];
                            let mut iteration = vec![W::local_get(&done), W::br_if(&break_label)];
                            iteration.extend(Self::pattern_iterator_step(&iterator, &next, &done, &step, &value, true));
                            iteration.extend([
                                W::local_get(&done), W::br_if(&break_label),
                                W::local_get(&array), W::ref_cast(WasmType::r#ref("$Array")),
                                W::local_get(&value), W::call("$fs_spread_append"), W::br(&loop_label),
                            ]);
                            consume.push(W::block(&break_label, Signature::default(), vec![W::r#loop(&loop_label, iteration)]));
                            consume.push(W::local_get(&array));
                            match rest {
                                boa_ast::pattern::ArrayPatternElement::SingleNameRest { ident } => {
                                    let offset = self.add_identifier(ident);
                                    let reference = if var_type.is_none() {
                                        let reference = self.current_function().add_local("$pattern_reference", WasmType::ref_null("$Scope"));
                                        bindings.extend([W::local_get("$scope"), self.module.data_address(offset),
                                            W::call("$fs_resolve_binding"), W::local_set(&reference)]);
                                        binding_references.push(reference.clone());
                                        Some(reference)
                                    } else { None };
                                    bindings.extend(consume);
                                    bindings.push(W::local_set(&value));
                                    if let Some(var_type) = &var_type {
                                        bindings.extend([W::local_get("$scope"), self.module.data_address(offset), W::local_get(&value),
                                            W::I32Const(var_type.to_i32()), W::call("$declare_variable")]);
                                    } else {
                                        bindings.extend([W::local_get(reference.as_ref().unwrap()), self.module.data_address(offset),
                                            W::local_get(&value), W::call("$fs_put_binding_reference")]);
                                    }
                                }
                                boa_ast::pattern::ArrayPatternElement::PropertyAccessRest { access } => {
                                    bindings.append(&mut self.translate_pattern_property_target(access, consume, &mut temporary_roots));
                                }
                                boa_ast::pattern::ArrayPatternElement::PatternRest { pattern } => {
                                    bindings.append(&mut self.translate_pattern(consume, vec![W::ref_null_any()], pattern, var_type.clone()));
                                }
                                _ => unreachable!(),
                            }
                            bindings.extend([W::ref_null_any(), W::local_set(&array)]);
                        }
                    }
                }
                result.extend(finally::lower_with_completion(self.current_function(), bindings, |kind| vec![
                    W::ref_null_any(), W::local_set(&current_argument),
                    W::ref_null_any(), W::local_set(&next),
                    W::ref_null_any(), W::local_set(&step),
                    W::ref_null_any(), W::local_set(&value),
                    ..temporary_roots.iter().flat_map(|root| [W::ref_null_any(), W::local_set(root)]),
                    ..binding_references.iter().flat_map(|reference| [W::ref_null(WasmType::ref_null("$Scope")), W::local_set(reference)]),
                    W::local_get(&done), W::I32Eqz,
                    W::r#if(vec![
                        W::local_get(&iterator), W::ref_null_any(), W::local_set(&iterator),
                        W::local_get(kind), W::i32_const(2), W::I32Eq,
                        W::call("$fs_iterator_close"),
                    ], Some(vec![W::ref_null_any(), W::local_set(&iterator)])),
                ]));
            }
        }
        if matches!(pattern, Pattern::Object(_)) && !object_has_rest {
            result.extend([W::ref_null_any(), W::local_set(&current_argument)]);
        }

        if object_has_rest || object_assignment_pattern {
            let mut cleanup = vec![W::ref_null_any(), W::local_set(&current_argument)];
            if let Some(excluded) = &object_exclusions { cleanup.extend([W::ref_null_any(), W::local_set(excluded)]); }
            if let Some(key) = &object_pattern_key { cleanup.extend([W::ref_null_any(), W::local_set(key)]); }
            if let Some(value) = &object_selected_value { cleanup.extend([W::ref_null_any(), W::local_set(value)]); }
            cleanup.extend(object_temporary_roots.iter().flat_map(|(root, is_scope)| {
                if *is_scope {
                    [W::ref_null(WasmType::ref_null("$Scope")), W::local_set(root)]
                } else {
                    [W::ref_null_any(), W::local_set(root)]
                }
            }));
            finally::lower(self.current_function(), result, cleanup)
        } else {
            result
        }
    }

    fn translate_function_generic(
        &mut self,
        name: Option<Identifier>,
        params: &FormalParameterList,
        body: &FunctionBody,
        named_expression: bool,
    ) -> InstructionsList {
        self.translate_function_body(name, params, body, true, true, false, false, named_expression)
    }

    /// A class constructor is construct-only. The check runs before
    /// parameter initialization, right after the function's own scope is
    /// created: creating the scope is unobservable, and keeping the ordinary
    /// entry sequence first lets the binding pass move bindings to locals.
    fn insert_class_constructor_check(&mut self, function_name: &str) {
        let entry = [
            W::local_get("$parentScope"),
            W::call("$new_scope"),
            W::local_set("$scope"),
        ];
        let function = self.module.get_function_mut(function_name).unwrap();
        let mut body = function.body.borrow_mut();
        let at = if body.starts_with(&entry) { entry.len() } else { 0 };
        body.splice(
            at..at,
            [
                W::local_get("$meta"),
                W::call("$is_new_target"),
                W::I32Eqz,
                W::r#if(vec![W::call("$fs_class_constructor_call_error")], None),
            ],
        );
    }

    fn translate_function_body(
        &mut self,
        name: Option<Identifier>,
        params: &FormalParameterList,
        body: &FunctionBody,
        ordinary: bool,
        own_arguments: bool,
        async_boundary: bool,
        generator_boundary: bool,
        named_expression: bool,
    ) -> InstructionsList {
        if !async_boundary && !generator_boundary {
            if let Some(creation) = self.translate_lazy_stub(name.clone(), params, body) {
                return creation;
            }
        }
        // ExpectedArgumentCount ends before the first default or rest
        // parameter. Destructuring without a default counts as one parameter.
        let expected_arguments = params.as_ref().iter()
            .take_while(|parameter| !parameter.is_rest_param() && parameter.init().is_none())
            .count();
        let expected_arguments = i32::try_from(expected_arguments)
            .expect("function has more than i32::MAX parameters");
        // A pending scope belongs to this function only if it was set for
        // these parameters; any other one is stale and dropped here.
        let body_scope = self.pending_body_scope
            .take()
            .filter(|(key, _)| *key == std::ptr::from_ref(params) as usize)
            .map(|(_, scope)| scope);
        // Take the class override before lowering anything nested.
        let source_span = self.source_override.take().or(body.source_span());
        let enclosing_strict = self.strict;
        self.strict = enclosing_strict || body.strict();
        self.async_function_scopes.push(async_boundary);
        let strict = i32::from(self.strict);
        let enclosing_tail_barrier_depth = self.tail_call_barrier_depth;
        self.tail_call_barrier_depth = 0;
        let enclosing_field_initializer = self.in_field_initializer;
        self.in_field_initializer &= !own_arguments;
        let resource_depth = self.resource_stack_locals.len();
        let function_name =
            self.gen_function_name(name.clone().map(|i| i.to_interned_string(&self.interner)));
        // Async generators are registered before their bodies are lowered.
        self.suspendable_function_scopes.push(
            async_boundary || generator_boundary || self.async_generator_functions.contains(&function_name),
        );
        // A direct eval anywhere inside, even in a nested function, can name
        // this function's bindings; Boa's escape analysis misses the latter.
        // Generators keep their environments across suspension; native
        // async lowering keeps an async function's Wasm locals in its frame.
        let suspends = async_boundary
            || generator_boundary
            || self.async_generator_functions.contains(&function_name);
        let frame_locals = async_boundary
            && !generator_boundary
            && !self.async_generator_functions.contains(&function_name)
            && self.native_async_locals;
        let eval_in_body = ((!suspends || frame_locals)
            && !contains_eval_identifier_for_arguments_mapping(params))
            .then(|| contains_eval_identifier_for_arguments_mapping(body));
        self.enter_lexical_function(eval_in_body == Some(false));
        let self_tail_target = if ordinary
                    && own_arguments
                    && !async_boundary
                    && !generator_boundary
                    && strict != 0 {
            Some(TailSelfTarget {
                name: name.filter(|name| named_expression && !shadows_tail_name(*name, params, body)).map(|name| name.sym()),
                function: function_name.clone(),
                resource_depth,
            })
        } else {
            None
        };
        self.tail_self_targets.push(self_tail_target);
        self.translated_functions.push(function_name.clone());
        if let Some(hint) = self.function_hints.get(&(body as *const FunctionBody as usize)) {
            self.translated_function_hints.insert(function_name.clone(), hint.clone());
            if self.strict {
                self.strict_hinted_functions.insert(function_name.clone());
            }
        }
        let wat_function = WatFunction::new(function_name.clone());
        self.enter_function(wat_function);
        let is_derived_constructor = std::mem::take(&mut self.pending_derived_constructor);
        let is_derived_arrow_context = std::mem::take(&mut self.pending_derived_arrow_context);
        let super_cell = std::mem::take(&mut self.pending_derived_super_cell) && is_derived_constructor;
        self.derived_super_cell_frames.push(super_cell);
        self.derived_constructor_frames.push(is_derived_constructor);
        self.derived_lexical_context_frames
            .push(is_derived_constructor || is_derived_arrow_context);
        if is_derived_constructor {
            self.current_function()
                .add_local_exact("$__fs_derived_this_initialized", WasmType::I32);
            self.current_function().add_local_exact(
                "$__fs_derived_this_cell",
                WasmType::Ref("$JSArgs".into(), Nullable::True),
            );
            self.current_function()
                .add_local_exact("$__fs_derived_return_value", WasmType::Anyref);
        }
        if generator_boundary {
            // Marker consumed by completion-aware finally lowering. Keeping it
            // local prevents nested ordinary functions from intercepting the
            // generator's abrupt completion.
            self.current_function()
                .add_local_exact("$__generator_context", WasmType::I32);
        }
        self.suspending_function_stack.push(!ordinary);

        self.current_function().add_param(
            "$parentScope".to_string(),
            &WasmType::Ref("$Scope".into(), Nullable::False),
        );
        self.current_function()
            .add_param("$this".to_string(), &WasmType::Anyref);
        self.current_function().add_param(
            "$arguments".to_string(),
            &WasmType::Ref("$JSArgs".into(), Nullable::False),
        );
        self.current_function()
            .add_param("$meta".to_string(), &WasmType::Anyref);
        self.current_function().set_results(vec![WasmType::Anyref]);

        self.current_function()
            .add_local_exact("$scope", WasmType::Ref("$Scope".into(), Nullable::False));
        self.current_function()
            .add_local_exact("$new_target", WasmType::Anyref);
        let has_body_lexicals = body.statements().iter().any(|statement| matches!(statement,
            StatementListItem::Declaration(Declaration::Lexical(_) | Declaration::ClassDeclaration(_))));
        let body_shadows_arguments = body.statements().iter().any(|statement| match statement {
            StatementListItem::Declaration(declaration @ (Declaration::Lexical(_) | Declaration::ClassDeclaration(_))) =>
                boa_ast::operations::bound_names(declaration).iter().any(|name| *name == Sym::ARGUMENTS),
            _ => false,
        });
        let parameter_names = boa_ast::operations::bound_names(params);
        let body_vars = boa_ast::operations::var_declared_names(body);
        let body_lexical_names = lexical_names_in_statement_list(body.statement_list());
        let mut function_lexical_names: HashSet<Identifier> = parameter_names.iter().copied().collect();
        function_lexical_names.extend(body_lexical_names.iter().copied());
        if own_arguments && !parameter_names.iter().any(|name| *name == Sym::ARGUMENTS) {
            // FunctionDeclarationInstantiation appends "arguments" to
            // parameterNames when the arguments object is created, which makes a
            // block function of that name ineligible for the Annex B var copy.
            let declares_arguments_function = body.statements().iter().any(|statement| {
                matches!(statement, StatementListItem::Declaration(
                    declaration @ (Declaration::FunctionDeclaration(_) | Declaration::GeneratorDeclaration(_)
                        | Declaration::AsyncFunctionDeclaration(_) | Declaration::AsyncGeneratorDeclaration(_))
                ) if boa_ast::operations::bound_names(declaration).iter().any(|name| *name == Sym::ARGUMENTS))
            });
            if params.has_expressions() || !(declares_arguments_function || body_shadows_arguments) {
                function_lexical_names.insert(Identifier::new(Sym::ARGUMENTS));
            }
        }
        let outer_annex_b_lexical_scopes = std::mem::replace(
            &mut self.annex_b_lexical_scopes,
            vec![function_lexical_names],
        );
        let has_annex_b_block_functions = !self.strict && has_annex_b_block_function(body);
        // Literals and references to non-parameter identifiers cannot observe
        // a parameter TDZ or capture the parameter environment, and neither
        // can a rest identifier, which is not a parameter expression (its
        // value is the arguments after the others). Any other default
        // expression, or a pattern, stays on checked paths.
        let body_names: HashSet<Sym> = body_vars
            .iter()
            .chain(body_lexical_names.iter())
            .map(|name| name.sym())
            .collect();
        drop(body_lexical_names);
        let simple_defaults = params.as_ref().iter().enumerate().all(|(index, parameter)| {
            parameter.is_identifier()
                && parameter.init().is_none_or(|expression| match expression {
                    Expression::Literal(_) => true,
                    Expression::Identifier(name) => !parameter_names.contains(name),
                    _ => default_needs_no_parameter_scope(expression, &|sym| {
                        // Parameters before this one are initialized.
                        let later = params.as_ref()[index..].iter().any(|later| {
                            boa_ast::operations::bound_names(later.variable()).iter().any(|name| name.sym() == sym)
                        });
                        !later && !body_names.contains(&sym)
                    }),
                })
        });
        // Body vars must not shadow identifiers read by a default; nor may a
        // body lexical `arguments` hide the implicit arguments object there.
        let default_shadowed_by_body = params.as_ref().iter().any(|parameter| match parameter.init() {
            Some(Expression::Identifier(name)) => body_vars.contains(name)
                || (*name == Sym::ARGUMENTS && body_shadows_arguments),
            _ => false,
        });
        let has_parameter_environment = !params.is_simple() && (!simple_defaults || default_shadowed_by_body);
        let separate_body_environment = has_parameter_environment
            && (has_body_lexicals || !body_vars.is_empty());
        self.current_function().add_instructions(vec![
            W::local_get("$parentScope"),
            W::call("$new_scope"),
            W::local_set("$scope"),
        ]);
        if is_derived_constructor {
            self.current_function().add_instructions(vec![
                W::i32_const(0),
                W::local_set("$__fs_derived_this_initialized"),
                W::ref_null(WasmType::ref_null("$JSArgs")),
                W::local_set("$__fs_derived_this_cell"),
            ]);
        }
        // Capture new.target before evaluating parameter defaults. A lexical
        // arrow context stores the value separately from call/construct
        // metadata so calling an async arrow doesn't look like construction.
        if is_derived_arrow_context && !is_derived_constructor {
            self.current_function().add_instructions(vec![
                W::local_get("$this"),
                W::ref_cast(WasmType::r#ref("$JSArgs")),
                W::i32_const(1),
                W::array_get("$JSArgs"),
                W::local_set("$new_target"),
            ]);
        } else {
            self.current_function().add_instructions(vec![
                W::local_get("$meta"),
                W::RefTest(WasmType::NullRef),
                W::r#if(
                    vec![W::ref_null_any(), W::local_set("$new_target")],
                    Some(vec![
                        W::local_get("$meta"),
                        W::RefCast(WasmType::r#ref("$FunctionMetadata")),
                        W::struct_get("$FunctionMetadata", "$new_target"),
                        W::local_set("$new_target"),
                    ]),
                ),
            ]);
        }
        if super_cell {
            // An arrow function may call super() later, from outside this
            // frame: the cell carries what that call needs and receives the
            // binding, which this frame reads back wherever it uses `this`.
            self.current_function().add_instructions(vec![
                W::local_get("$this"),
                W::local_get("$new_target"),
                W::local_get("$meta"),
                W::call("$fs_create_derived_super_cell"),
                W::local_set("$__fs_derived_this_cell"),
            ]);
        }
        // Arrows receive a JSArgs frame for formal binding but inherit the
        // `arguments` identifier through their parent scope.
        // An arguments-named parameter suppresses the implicit arguments
        // binding for non-simple parameter lists.
        if own_arguments && !params.has_arguments() && (has_parameter_environment || !body_shadows_arguments) {
            self.current_function().add_instructions(vec![
                W::local_get("$scope"), W::local_get("$arguments"),
                W::i32_const(i32::from(strict != 0 || !params.is_simple())),
                W::call("$declare_arguments"),
            ]);
        }
        if async_boundary {
            // Async lowering starts the Promise callback after any own
            // arguments object is installed, even when the arrow has none.
            self.current_function().add_instruction(W::call("$async_function_start"));
        }
        if has_parameter_environment {
            for name in boa_ast::operations::bound_names(params) {
                let offset = self.add_identifier(&name);
                let unit_declarations = vec![
                    W::local_get("$scope"), self.module.data_address(offset), W::call("$fs_predeclare_parameter"),
                ];
                self.current_function().add_instructions(unit_declarations);
            }
        }

        // set parameters on the scope
        let outer_parameter_context = self.parameter_context.replace(own_arguments);
        for (i, param) in params.as_ref().iter().enumerate() {
            let var_instructions = if param.is_rest_param() {
                vec![
                    W::local_get("$arguments"),
                    W::i32_const(i as i32),
                    W::call("$get_arguments_rest"),
                ]
            } else {
                vec![
                    W::local_get("$arguments"),
                    W::i32_const(i as i32),
                    W::call("$get_arguments_element"),
                ]
            };
            let instructions = self.translate_binding(
                var_instructions,
                param.variable().binding(),
                param.variable().init(),
                Some(VarType::Param),
            );
            self.current_function().add_instructions(instructions);
        }

        // Only sloppy functions with a simple parameter list have mapped
        // arguments indices. Visit formals right-to-left so duplicate names
        // leave the map attached to the last occurrence, as required by
        // CreateMappedArgumentsObject. The runtime helper skips indices that
        // have no corresponding actual argument.
        // Mapping is observable only if the implicit arguments binding can
        // escape into the body. Creating the alias table for every ordinary
        // call made even functions which never mention `arguments` pay for
        // one GC allocation and a pass over their parameters. Scan using the
        // spec's ContainsArguments operation: it stops at nested non-arrow
        // functions but follows arrows which close over this binding. Direct
        // eval can also resolve the binding dynamically, so conservatively
        // retain mapping for that case.
        // The body is not a parameter expression, even when this function is
        // a default value inside another function's parameters.
        self.parameter_context = None;
        let mapping_eligible = own_arguments
            && strict == 0
            && params.is_simple()
            && !params.as_ref().is_empty()
            && !params.has_arguments()
            && !body_shadows_arguments;
        let needs_mapped_arguments = mapping_eligible
            && (boa_ast::operations::contains_arguments(body)
                || eval_in_body.unwrap_or_else(|| contains_eval_identifier_for_arguments_mapping(body)));
        if needs_mapped_arguments {
            use boa_ast::declaration::Binding;
            self.current_function().add_instructions(vec![
                W::local_get("$scope"),
                W::i32_const(i32::try_from(params.as_ref().len()).expect("too many parameters")),
                W::call("$fs_init_mapped_arguments"),
            ]);
            let mut mapped_names = HashSet::new();
            for (index, parameter) in params.as_ref().iter().enumerate().rev() {
                if let Binding::Identifier(identifier) = parameter.variable().binding() {
                    if mapped_names.insert(identifier.sym()) {
                        let name = self.add_identifier(identifier);
                        let unit_declarations = vec![
                            W::local_get("$scope"), W::i32_const(index as i32),
                            self.module.data_address(name), W::call("$fs_map_argument"),
                        ];
                self.current_function().add_instructions(unit_declarations);
                    }
                }
            }
            // A unique simple parameter list always maps index 0 whenever
            // there is an actual argument. Finalization is only needed when
            // duplicate names can leave a nonempty actual list with no live
            // mapped index (for example, f(a, a) called with one argument).
            if mapped_names.len() < params.as_ref().len() {
                self.current_function().add_instructions(vec![
                    W::local_get("$scope"), W::call("$fs_finish_mapped_arguments"),
                ]);
            }
        }

        if separate_body_environment {
            // Default-parameter closures retain the parameter scope and must
            // not observe declarations created by the body.
            self.current_function().add_instructions(vec![
                W::local_get("$scope"), W::call("$new_scope"), W::local_set("$scope"),
                W::call("$fs_body_variable_scope"),
            ]);
        }

        let saves_var_scope = has_annex_b_block_functions
            || (self.direct_eval
                && (boa_ast::operations::contains(body, boa_ast::operations::ContainsSymbol::DirectEval)
                    || boa_ast::operations::contains(params, boa_ast::operations::ContainsSymbol::DirectEval)));
        if saves_var_scope {
            self.current_function().add_local_exact("$annex_b_var_scope", WasmType::r#ref("$Scope"));
            self.current_function().add_instructions(vec![
                W::local_get("$scope"), W::local_set("$annex_b_var_scope"),
            ]);
        }

        // Body-level let/const bindings that can be renamed (see
        // lexicals_localizable) are renamed for the rest of the body.
        let local_body_lexicals: Vec<(Identifier, VarType)> = body.statements().iter()
            .filter_map(|statement| match statement {
                StatementListItem::Declaration(Declaration::Lexical(declaration @ LexicalDeclaration::Let(_))) =>
                    Some((declaration, VarType::Let)),
                StatementListItem::Declaration(Declaration::Lexical(declaration @ LexicalDeclaration::Const(_))) =>
                    Some((declaration, VarType::Const)),
                _ => None,
            })
            .flat_map(|(declaration, kind)| boa_ast::operations::bound_names(declaration).into_iter().map(move |name| (name, kind)))
            .filter(|(name, _)| self.lexicals_localizable(body_scope.as_ref(), std::slice::from_ref(name)))
            .collect();
        let local_body_names: Vec<Identifier> = local_body_lexicals.iter().map(|(name, _)| *name).collect();
        let local_body_offsets = self.push_lexical_renames(&local_body_names);
        for ((_, kind), offset) in local_body_lexicals.iter().zip(local_body_offsets) {
            let unit_declarations = vec![
                W::local_get("$scope"), self.module.data_address(offset),
                W::i32_const(kind.to_i32()), W::call("$fs_predeclare_local_lexical"),
            ];
                self.current_function().add_instructions(unit_declarations);
        }
        for statement in body.statements() {
            let declaration = match statement {
                StatementListItem::Declaration(declaration @ (Declaration::Lexical(_) | Declaration::ClassDeclaration(_))) => declaration,
                _ => continue,
            };
            let var_type = match declaration {
                Declaration::Lexical(
                    LexicalDeclaration::Const(_)
                    | LexicalDeclaration::Using(_)
                    | LexicalDeclaration::AwaitUsing(_),
                ) => VarType::Const,
                _ => VarType::Let,
            };
            for name in boa_ast::operations::bound_names(declaration) {
                if local_body_names.contains(&name) {
                    continue;
                }
                let offset = self.add_identifier(&name);
                let unit_declarations = vec![
                    W::local_get("$scope"), self.module.data_address(offset),
                    W::i32_const(var_type.to_i32()), W::call("$fs_predeclare_lexical"),
                ];
                self.current_function().add_instructions(unit_declarations);
            }
        }

        // A module wrapper's declarations are its module environment's.
        if std::mem::take(&mut self.module_wrapper) {
            self.current_function().add_instructions(vec![
                W::local_get("$scope"), W::call("$fs_module_environment"),
            ]);
        }
        // The hoisting pass installs function declarations after lexical
        // bindings exist, and after the body environment has been selected.
        self.current_function()
            .add_instruction(W::call("$arguments_declared"));

        let has_using_resources = statement_list_has_using(body.statement_list());
        let async_resources = async_boundary && statement_list_has_await_using(body.statement_list());
        let resource_stack = if has_using_resources {
            let stack = self.current_function().add_local("$function_resources", WasmType::Anyref);
            self.current_function().add_instructions(vec![
                W::call(if async_resources {
                    "$fs_async_resource_scope_create"
                } else {
                    "$fs_create_disposable_resources"
                }),
                W::local_set(&stack),
            ]);
            self.resource_stack_locals.push(stack.clone());
            self.resource_stack_async.push(async_resources);
            Some(stack)
        } else {
            None
        };
        let forwarding = if !has_using_resources && ordinary && self.optimize_argument_forwarding && params.as_ref().is_empty() {
            self.translate_arguments_forwarder(body)
        } else { None };
        if let Some(instructions) = forwarding {
            self.forwarded_functions.push(function_name.clone());
            self.current_function().add_instructions(instructions);
        } else {
            let mut statements = Vec::with_capacity(body.statements().len());
            for statement in body.statements() {
                statements.push(match statement {
                    boa_ast::StatementListItem::Statement(statement) => self.translate_statement(statement),
                    boa_ast::StatementListItem::Declaration(declaration) => {
                        self.translate_declaration(declaration)
                    }
                });
            }
            // A very large body keeps each statement in its own block, so
            // that passes rewriting one statement do not shift the whole
            // body, and so that `function_splitting` can move runs of them
            // into functions of their own (docs/large-scripts.md). Suspending
            // and derived-constructor bodies are transformed as a whole.
            // Arrow functions (`ordinary` is false only for them here) split
            // too: their `this`, `arguments` and `new.target` are a
            // parameter and scope reads like any other, and bundles wrap
            // whole libraries in one (`((module) => { ... })(...)`).
            let split = !async_boundary
                && !generator_boundary
                && !is_derived_constructor
                && resource_stack.is_none()
                && statements.len() > 1
                && statements.iter().map(|code| tarnik_ast::instruction_count(code)).sum::<usize>()
                    >= SPLIT_BODY_INSTRUCTIONS;
            let mut body_instructions = Vec::new();
            for code in statements {
                if split && !code.is_empty() {
                    body_instructions.push(W::block(SPLIT_BLOCK_LABEL, Signature::default(), code));
                } else {
                    body_instructions.extend(code);
                }
            }
            if let Some(resource_stack) = resource_stack {
                self.resource_stack_locals.pop();
                let async_resources = self.resource_stack_async.pop().unwrap();
                let body_instructions = finally::lower_with_completion_and_value(
                    self.current_function(),
                    body_instructions,
                    |function, kind, value| {
                        let mut disposal;
                        if async_resources {
                            disposal = lower_async_resource_scope_disposal(
                                function,
                                &resource_stack,
                                kind,
                                value,
                            );
                        } else {
                            disposal = vec![
                                W::local_get(&resource_stack),
                                W::local_get(kind),
                                W::local_get(value),
                            ];
                            disposal.push(W::call("$fs_dispose_resources"));
                        }
                        finally::lower(
                            function,
                            disposal,
                            vec![W::ref_null_any(), W::local_set(&resource_stack)],
                        )
                    },
                );
                self.current_function().add_instructions(body_instructions);
            } else {
                self.current_function().add_instructions(body_instructions);
            }
        }

        // This is a bit dumb, but it will work for now - every $JSFunc
        // has to return a value. If we already returned this will get ignored
        // If not, ie. there is no return statement, we will return undefined
        if is_derived_constructor {
        self.current_function()
            .add_instructions(vec![W::ref_null_any(), W::r#return()]);
            validate_derived_constructor_returns(&mut self.current_function().body.borrow_mut(), super_cell);
        } else {
            self.current_function()
                .add_instructions(vec![W::ref_null_any(), W::r#return()]);
        }

        self.suspending_function_stack.pop();
        self.derived_constructor_frames.pop();
        self.derived_super_cell_frames.pop();
        self.derived_lexical_context_frames.pop();
        self.async_function_scopes.pop();
        self.suspendable_function_scopes.pop();
        self.exit_lexical_function();
        self.exit_function();
        self.tail_self_targets.pop();
        self.tail_call_barrier_depth = enclosing_tail_barrier_depth;
        self.annex_b_lexical_scopes = outer_annex_b_lexical_scopes;
        self.strict = enclosing_strict;
        self.in_field_initializer = enclosing_field_initializer;
        self.parameter_context = outer_parameter_context;

        let site = match (source_span, self.function_sources.as_mut()) {
            (Some(span), Some(sources)) => {
                Some(sources.placeholder(&mut self.source_table, span, expected_arguments))
            }
            _ => None,
        };
        let mut creation = vec![
            W::local_get("$scope"),
            W::ref_func(format!("${function_name}")),
            W::ref_null_any(),
            W::call("$new_function"),
        ];
        if let Some(site) = site {
            self.source_table.record_function(&function_name, site);
            // A function with source text keeps its arity in the descriptor
            // that locates the text. The operand is a placeholder until the
            // module's data is final (function_source.rs).
            creation.extend([
                W::i32_const(strict),
                W::i32_const(site),
                W::call("$fs_function_with_site"),
            ]);
        } else {
            creation.extend([
                W::i32_const(strict),
                W::call("$fs_function_with_strict"),
                W::i32_const(expected_arguments),
                W::call("$fs_function_with_length"),
            ]);
        }
        creation
    }

    fn translate_function(&mut self, fun: &FunctionExpression) -> InstructionsList {
        self.set_pending_body_scope(fun.parameters(), fun.scopes());
        self.translate_function_generic(fun.name(), fun.parameters(), fun.body(), true)
    }

    fn translate_named_function_expression(
        &mut self,
        name: Option<Identifier>,
        creation: InstructionsList,
    ) -> InstructionsList {
        let Some(name) = name else {
            return creation;
        };
        let binding = self.add_identifier(&name);
        let name_text = self.interner.resolve_expect(name.sym()).to_string();
        let (name_data, name_length) = self.insert_data_string(&name_text);
        let outer_scope = self
            .current_function()
            .add_local("$outer-function-name-scope", WasmType::r#ref("$Scope"));
        let function_value = self
            .current_function()
            .add_local("$named-function-value", WasmType::Anyref);
        // Const plus the function bit (VARIABLE_CONST | VARIABLE_FUNC): the
        // self-name binding is immutable, and sloppy-mode writes to it are
        // ignored by the runtime. The value stays within the compact i31
        // binding metadata, so no metadata allocation is added.
        const FUNCTION_NAME_VARIABLE_FLAGS: i32 = 0b0001_0001;
        let body = vec![
            W::local_get("$scope"),
            W::call("$new_scope"),
            W::local_set("$scope"),
            W::local_get("$scope"),
            self.module.data_address(binding),
            W::i32_const(FUNCTION_NAME_VARIABLE_FLAGS),
            W::call("$fs_predeclare_lexical"),
            ..creation,
            self.module.data_address(name_data),
            W::i32_const(name_length),
            W::call("$new_static_string"),
            W::call("$fs_set_function_name"),
            W::local_set(&function_value),
            W::local_get("$scope"),
            self.module.data_address(binding),
            W::local_get(&function_value),
            W::i32_const(FUNCTION_NAME_VARIABLE_FLAGS),
            W::call("$declare_variable"),
        ];
        let mut result = vec![W::local_get("$scope"), W::local_set(&outer_scope)];
        result.extend(finally::lower(
            self.current_function(),
            body,
            vec![W::local_get(&outer_scope), W::local_set("$scope")],
        ));
        result.push(W::local_get(&function_value));
        result
    }

    fn translate_get_function(
        &mut self,
        name: Option<Identifier>,
        params: &FormalParameterList,
        body: &FunctionBody,
    ) -> InstructionsList {
        self.translate_method_function(name, params, body)
    }

    fn translate_set_function(
        &mut self,
        name: Option<Identifier>,
        params: &FormalParameterList,
        body: &FunctionBody,
    ) -> InstructionsList {
        self.translate_method_function(name, params, body)
    }

    fn translate_method_function(
        &mut self,
        name: Option<Identifier>,
        params: &FormalParameterList,
        body: &FunctionBody,
    ) -> InstructionsList {
        let mut result = self.translate_function_generic(name, params, body, false);
        result.push(W::call("$fs_nonconstructible_without_prototype"));
        result
    }

    fn translate_lexical(&mut self, decl: &LexicalDeclaration) -> InstructionsList {
        // println!(
        //     "translate lexical {}",
        //     decl.to_interned_string(&self.interner)
        // );
        match decl {
            LexicalDeclaration::Const(variable_list) => {
                self.translate_let_vars(variable_list, VarType::Const)
            }
            LexicalDeclaration::Using(variable_list) => self.translate_using_vars(variable_list),
            LexicalDeclaration::AwaitUsing(variable_list) => self.translate_await_using_vars(variable_list),
            LexicalDeclaration::Let(variable_list) => {
                self.translate_let_vars(variable_list, VarType::Let)
            }
        }
    }

    fn translate_using_vars(&mut self, variable_list: &VariableList) -> InstructionsList {
        use boa_ast::declaration::Binding;

        let Some(resources) = self.resource_stack_locals.last().cloned() else {
            // The Script preflight rejects declarations without an owning
            // scope stack before code generation begins.
            return vec![W::call("$fs_unsupported_resource_management")];
        };

        let mut instructions = Vec::new();
        for variable in variable_list.as_ref() {
            let (Binding::Identifier(identifier), Some(initializer)) =
                (variable.binding(), variable.init())
            else {
                // Parser early errors prevent this; malformed hand-built ASTs
                // are rejected by preflight.
                return vec![W::call("$fs_unsupported_resource_management")];
            };
            let offset = self.add_identifier(identifier);
            let name = self.interner.resolve_expect(identifier.sym()).to_string();
            if self.resource_stack_async.last().copied().unwrap_or(false) {
                instructions.push(W::local_get(&resources));
                instructions.extend(self.translate_named_evaluation(initializer, &name));
                instructions.push(W::call("$fs_async_resource_scope_add_sync"));
                let value_local = self.current_function().add_local("$using_value", WasmType::Anyref);
                instructions.extend([
                    W::local_set(&value_local),
                    W::local_get("$scope"),
                    self.module.data_address(offset),
                    W::local_get(&value_local),
                    W::i32_const(VarType::Const.to_i32()),
                    W::call("$declare_variable"),
                ]);
            } else {
                instructions.extend([
                    W::local_get("$scope"),
                    self.module.data_address(offset),
                    W::local_get(&resources),
                ]);
                instructions.extend(self.translate_named_evaluation(initializer, &name));
                instructions.push(W::call("$fs_declare_using"));
            }
        }
        instructions
    }

    fn translate_await_using_vars(&mut self, variable_list: &VariableList) -> InstructionsList {
        use boa_ast::declaration::Binding;

        let Some(resources) = self.resource_stack_locals.last().cloned() else {
            return vec![W::call("$fs_unsupported_resource_management")];
        };
        if !self.resource_stack_async.last().copied().unwrap_or(false) {
            return vec![W::call("$fs_unsupported_resource_management")];
        }
        let mut instructions = Vec::new();
        for variable in variable_list.as_ref() {
            let (Binding::Identifier(identifier), Some(initializer)) =
                (variable.binding(), variable.init())
            else {
                return vec![W::call("$fs_unsupported_resource_management")];
            };
            let offset = self.add_identifier(identifier);
            let name = self.interner.resolve_expect(identifier.sym()).to_string();
            instructions.push(W::local_get(&resources));
            instructions.extend(self.translate_named_evaluation(initializer, &name));
            instructions.push(W::call("$fs_async_resource_scope_add_await"));
            let value_local = self.current_function().add_local("$await_using_value", WasmType::Anyref);
            instructions.extend([
                W::local_set(&value_local),
                W::local_get("$scope"),
                self.module.data_address(offset),
                W::local_get(&value_local),
                W::i32_const(VarType::Const.to_i32()),
                W::call("$declare_variable"),
            ]);
        }
        instructions
    }

    fn translate_var(&mut self, decl: &VarDeclaration) -> InstructionsList {
        // TODO: variables behave a bit differently when it comes to hoisting
        // for now I just ignore it, but it should be fixed
        // https://developer.mozilla.org/en-US/docs/Glossary/Hoisting
        self.translate_let_vars(&decl.0, VarType::Var)
    }

    fn translate_spread_arguments(&mut self, arguments: &[Expression], output: &str) -> InstructionsList {
        let builder = self.current_function().add_local(
            "$spread_argument_builder",
            WasmType::Ref("$Array".into(), Nullable::True),
        );
        let exception = self.current_function().add_local("$spread_argument_exception", WasmType::Anyref);
        let mut instructions = vec![
            W::i32_const(0),
            W::call("$create_array"),
            W::local_set(&builder),
        ];
        for argument in arguments {
            match argument {
                Expression::Spread(spread) => instructions.extend(vec![
                    W::local_get(&builder),
                    W::ref_cast(WasmType::r#ref("$Array")),
                    ..self.translate_expression(spread.target(), true),
                    W::call("$fs_spread_into_array"),
                ]),
                _ => instructions.extend(vec![
                    W::local_get(&builder),
                    W::ref_cast(WasmType::r#ref("$Array")),
                    ..self.translate_expression(argument, true),
                    W::call("$fs_spread_append"),
                ]),
            }
        }
        let mut cleanup_on_throw = vec![W::local_set(&exception)];
        cleanup_on_throw.extend([
            W::ref_null(WasmType::ref_null("$Array")),
            W::local_set(&builder),
            W::local_get(&exception),
            W::ref_null_any(),
            W::local_set(&exception),
            W::throw("$JSException"),
        ]);
        instructions = vec![W::r#try(instructions, vec![("$JSException".into(), cleanup_on_throw)], None)];
        instructions.extend([
            W::local_get(&builder),
            W::ref_cast(WasmType::r#ref("$Array")),
            W::call("$fs_spread_array_to_arguments"),
            W::local_set(output),
            W::ref_null(WasmType::ref_null("$Array")),
            W::local_set(&builder),
        ]);
        instructions
    }

    /// super() inside an arrow function of a derived constructor. The
    /// constructor's frame is out of reach, so the call works on the shared
    /// cell the constructor created: [0] this, [1] new.target, [2] set once
    /// this is bound, [3] the running constructor, [4] the receiver the
    /// constructor was entered with and [5] its call metadata. The constructor
    /// reads the binding back from the cell (see `derived_cell_refresh`).
    fn translate_arrow_super_call(&mut self, call: &boa_ast::expression::SuperCall) -> InstructionsList {
        self.translate_arrow_super_call_with(|translator, arguments, argument_temp| {
            let mut instructions = Vec::new();
            if call.arguments().iter().any(|arg| matches!(arg, Expression::Spread(_))) {
                instructions.extend(translator.translate_spread_arguments(call.arguments(), arguments));
            } else {
                instructions.extend(vec![
                    W::ref_null_any(),
                    W::i32_const(call.arguments().len() as i32),
                    W::array_new("$JSArgs"),
                    W::local_set(arguments),
                ]);
                for (index, argument) in call.arguments().iter().enumerate() {
                    instructions.extend(translator.translate_expression(argument, true));
                    instructions.extend(vec![
                        W::local_set(argument_temp),
                        W::local_get(arguments),
                        W::ref_cast(WasmType::r#ref("$JSArgs")),
                        W::i32_const(index as i32),
                        W::local_get(argument_temp),
                        W::array_set("$JSArgs"),
                    ]);
                }
            }
            instructions
        })
    }

    fn translate_arrow_super_call_with(
        &mut self,
        lower_arguments: impl FnOnce(&mut Self, &str, &str) -> InstructionsList,
    ) -> InstructionsList {
        assert!(
            self.uses_derived_lexical_this_cell(),
            "unsupported super() outside a derived constructor or its arrow functions"
        );
        let cell = self.current_function().add_local(
            "$derived_super_cell",
            WasmType::Ref("$JSArgs".into(), Nullable::True),
        );
        let super_constructor = self
            .current_function()
            .add_local("$derived_super_constructor", WasmType::Anyref);
        let arguments = self.current_function().add_local(
            "$derived_super_arguments",
            WasmType::Ref("$JSArgs".into(), Nullable::True),
        );
        let argument_temp = self
            .current_function()
            .add_local("$derived_super_argument", WasmType::Anyref);
        let receiver = self
            .current_function()
            .add_local("$derived_super_receiver", WasmType::Anyref);
        let slot = |index: i32| {
            vec![
                W::local_get(&cell),
                W::i32_const(index),
                W::array_get("$JSArgs"),
            ]
        };
        let mut instructions = vec![
            W::local_get("$this"),
            W::ref_cast(WasmType::r#ref("$JSArgs")),
            W::local_set(&cell),
            ..slot(3),
            W::call("$get_own_prototype"),
            W::local_set(&super_constructor),
        ];
        instructions.extend(lower_arguments(self, &arguments, &argument_temp));
        instructions.extend(vec![
            W::local_get(&super_constructor),
            W::call("$fs_require_constructor"),
            W::local_set(&super_constructor),
            ..slot(4),
            ..slot(1),
            W::local_get(&super_constructor),
            W::call("$fs_prepare_derived_super_receiver"),
            W::local_set(&receiver),
            ..slot(5),
            W::local_get(&super_constructor),
            W::ref_cast(WasmType::r#ref("$Function")),
            W::local_get(&receiver),
            W::local_get(&arguments),
            W::ref_cast(WasmType::r#ref("$JSArgs")),
            W::call("$fs_call_super"),
            W::local_set(&argument_temp),
            W::ref_null(WasmType::ref_null("$JSArgs")),
            W::local_set(&arguments),
            W::ref_null_any(),
            W::local_set(&super_constructor),
            // BindThisValue is checked only after argument evaluation and the
            // superclass call, so those effects/errors keep specification order.
            ..slot(2),
            W::RefTest(WasmType::NullRef),
            W::r#if(vec![], Some(vec![W::call("$fs_derived_super_twice_error")])),
            W::local_get(&argument_temp),
            W::local_get(&receiver),
            W::call("$fs_super_constructor_result"),
            W::local_set(&receiver),
            W::ref_null_any(),
            W::local_set(&argument_temp),
            W::local_get(&cell),
            W::i32_const(0),
            W::local_get(&receiver),
            W::array_set("$JSArgs"),
            W::local_get(&cell),
            W::i32_const(2),
            W::global_get("$global_this"),
            W::array_set("$JSArgs"),
            ..if self.tier0_constructor_hooks { vec![W::local_get(&receiver), ..slot(5), W::call("$fs_tier0_initialize_fields")] } else { Vec::new() },
            W::local_get(&receiver),
            W::ref_null_any(),
            W::local_set(&receiver),
            W::ref_null(WasmType::ref_null("$JSArgs")),
            W::local_set(&cell),
        ]);
        instructions
    }

    fn translate_super_call(&mut self, call: &boa_ast::expression::SuperCall) -> InstructionsList {
        if !self
            .derived_constructor_frames
            .last()
            .copied()
            .unwrap_or(false)
        {
            return self.translate_arrow_super_call(call);
        }
        let initialized = "$__fs_derived_this_initialized";
        let super_constructor = self
            .current_function()
            .add_local("$derived_super_constructor", WasmType::Anyref);
        let arguments = self.current_function().add_local(
            "$derived_super_arguments",
            WasmType::Ref("$JSArgs".into(), Nullable::True),
        );
        let argument_temp = self
            .current_function()
            .add_local("$derived_super_argument", WasmType::Anyref);
        let returned = self
            .current_function()
            .add_local("$derived_super_returned", WasmType::Anyref);
        // The receiver for the superclass call is a temporary: `this` is bound only
        // after the call, so a second super() that throws leaves `this` unchanged.
        let receiver = self
            .current_function()
            .add_local("$derived_super_receiver", WasmType::Anyref);
        let mut instructions = vec![
            W::local_get("$meta"),
            W::call("$fs_current_constructor"),
            W::call("$get_own_prototype"),
            W::local_set(&super_constructor),
        ];
        if call
            .arguments()
            .iter()
            .any(|arg| matches!(arg, Expression::Spread(_)))
        {
            instructions.extend(self.translate_spread_arguments(call.arguments(), &arguments));
        } else {
            instructions.extend([
                W::ref_null_any(),
                W::i32_const(call.arguments().len() as i32),
                W::array_new("$JSArgs"),
                W::local_set(&arguments),
            ]);
            for (index, argument) in call.arguments().iter().enumerate() {
                instructions.extend(self.translate_expression(argument, true));
                instructions.extend([
                    W::local_set(&argument_temp),
                    W::local_get(&arguments),
                    W::ref_cast(WasmType::r#ref("$JSArgs")),
                    W::i32_const(index as i32),
                    W::local_get(&argument_temp),
                    W::array_set("$JSArgs"),
                ]);
            }
        }
        instructions.extend([
            W::local_get(&super_constructor),
            W::call("$fs_require_constructor"),
            W::local_set(&super_constructor),
            W::local_get("$this"),
            W::local_get("$new_target"),
            W::local_get(&super_constructor),
            W::call("$fs_prepare_derived_super_receiver"),
            W::local_set(&receiver),
            W::local_get("$meta"),
            W::local_get(&super_constructor),
            W::ref_cast(WasmType::r#ref("$Function")),
            W::local_get(&receiver),
            W::local_get(&arguments),
            W::ref_cast(WasmType::r#ref("$JSArgs")),
            W::call("$fs_call_super"),
            W::local_set(&returned),
            W::ref_null(WasmType::ref_null("$JSArgs")),
            W::local_set(&arguments),
            W::ref_null_any(),
            W::local_set(&super_constructor),
            W::ref_null_any(),
            W::local_set(&argument_temp),
        ]);
        if self.derived_super_cell_frames.last().copied().unwrap_or(false) {
            // An arrow function may have bound this while the arguments or the
            // superclass constructor ran.
            instructions.extend(derived_cell_refresh());
        }
        instructions.extend([
            // BindThisValue is checked only after argument evaluation and the
            // superclass call, so those effects/errors keep specification order.
            W::local_get(initialized),
            W::I32Eqz,
            W::r#if(vec![], Some(vec![W::call("$fs_derived_super_twice_error")])),
            W::local_get(&returned),
            W::local_get(&receiver),
            W::call("$fs_super_constructor_result"),
            W::local_set("$this"),
            W::ref_null_any(),
            W::local_set(&returned),
            W::ref_null_any(),
            W::local_set(&receiver),
            W::i32_const(1),
            W::local_set(initialized),
            W::local_get("$__fs_derived_this_cell"),
            W::RefTest(WasmType::NullRef),
            W::I32Eqz,
            W::r#if(
                vec![
                    W::local_get("$__fs_derived_this_cell"),
                    W::ref_cast(WasmType::r#ref("$JSArgs")),
                    W::i32_const(0),
                    W::local_get("$this"),
                    W::array_set("$JSArgs"),
                    W::local_get("$__fs_derived_this_cell"),
                    W::ref_cast(WasmType::r#ref("$JSArgs")),
                    W::i32_const(2),
                    W::global_get("$global_this"),
                    W::array_set("$JSArgs"),
                ],
                None,
            ),
            W::call("$fs_derived_field_init_marker"),
            W::local_get("$this"),
        ]);
        instructions
    }

    /// The arguments of a call without spread, evaluated left to right into a
    /// new JSArgs array left on the stack (non-null).
    fn translate_call_arguments_array(&mut self, call: &Call) -> InstructionsList {
        let array = self.current_function().add_local(
            "$call_arguments",
            WasmType::Ref("$JSArgs".into(), Nullable::True),
        );
        let temporary = self.current_function().add_local("$temp_arg", WasmType::Anyref);
        let mut instructions = vec![
            W::ref_null_any(),
            W::i32_const(call.args().len() as i32),
            W::array_new("$JSArgs"),
            W::local_set(&array),
        ];
        for (index, argument) in call.args().iter().enumerate() {
            instructions.extend(self.translate_expression(argument, true));
            instructions.extend([
                W::local_set(&temporary),
                W::local_get(&array),
                W::ref_cast(WasmType::r#ref("$JSArgs")),
                W::i32_const(index as i32),
                W::local_get(&temporary),
                W::array_set("$JSArgs"),
            ]);
        }
        instructions.extend([
            W::local_get(&array),
            W::ref_cast(WasmType::r#ref("$JSArgs")),
            W::ref_null(WasmType::ref_null("$JSArgs")),
            W::local_set(&array),
        ]);
        instructions
    }

    fn translate_call(
        &mut self,
        call: &Call,
        get_this: W,
        new_target: W,
        additional_instructions: Option<InstructionsList>,
        will_use_return: bool,
        tail_target: Option<&TailSelfTarget>,
    ) -> InstructionsList {
        // println!(
        //     "translate_call {}",
        //     call.function().to_interned_string(&self.interner)
        // );
        let function_name = self.special_callee(call.function());
        // Inside `with`, `console` and `setTimeout` may resolve through an
        // object: call them as written.
        let function_name = if self.with_depth > 0 && matches!(function_name, "console.log" | "setTimeout") {
            ""
        } else {
            function_name
        };
        let has_spread = call.args().iter().any(|argument| matches!(argument, Expression::Spread(_)));
        let mut instructions = Vec::new();

        // `console.log(a, b)`: read `console`, then write directly when it is
        // the intrinsic console whose `log` is still the intrinsic function
        // (fs_console_fast, a map lookup without the general walk), and
        // otherwise read `log` and call it, as written. Either way the callee
        // is decided before the arguments run.
        if function_name == "console.log" && !has_spread && get_this == W::ref_null_any() && additional_instructions.is_none() {
            if let Expression::PropertyAccess(PropertyAccess::Simple(access)) = call.function() {
                use boa_ast::expression::access::PropertyAccessField;
                if let PropertyAccessField::Const(symbol) = access.field() {
                    let name = self.interner.resolve_expect(*symbol).to_string();
                    let (log_name, _) = self.insert_data_string(&name);
                    let receiver = self.current_function().add_local("$console_receiver", WasmType::Anyref);
                    let function = self.current_function().add_local("$console_function", WasmType::Anyref);
                    let value = self.current_function().add_local("$console_result", WasmType::Anyref);
                    instructions.extend(self.translate_expression(access.target(), true));
                    instructions.push(W::local_set(&receiver));
                    let mut direct = self.translate_call_arguments_array(call);
                    direct.extend([W::call("$log"), W::ref_null_any(), W::local_set(&value)]);
                    let mut general = vec![
                        W::local_get(&receiver), self.module.data_address(log_name), W::call("$fs_get_call_property"),
                        W::local_set(&function),
                    ];
                    let arguments = self.translate_call_arguments_array(call);
                    let arguments_local = self.current_function().add_local(
                        "$console_arguments",
                        WasmType::Ref("$JSArgs".into(), Nullable::True),
                    );
                    general.extend(arguments);
                    general.extend([
                        W::local_set(&arguments_local),
                        W::local_get(&function), W::local_get(&receiver),
                        W::local_get(&arguments_local), W::ref_cast(WasmType::r#ref("$JSArgs")),
                        W::ref_null_any(), W::call("$call_function"), W::local_set(&value),
                        W::ref_null(WasmType::ref_null("$JSArgs")), W::local_set(&arguments_local),
                    ]);
                    instructions.extend([W::local_get(&receiver), W::call("$fs_console_fast")]);
                    instructions.push(W::r#if(direct, Some(general)));
                    instructions.push(W::local_get(&value));
                    if !will_use_return {
                        instructions.push(W::drop());
                    }
                    return instructions;
                }
            }
        }

        if function_name == "setTimeout" && self.legacy_timers {
            if has_spread {
                let arguments = self.current_function().add_local(
                    "$spread_timer_arguments",
                    WasmType::Ref("$JSArgs".into(), Nullable::True),
                );
                instructions.extend(self.translate_spread_arguments(call.args(), &arguments));
                instructions.extend([
                    W::local_get(&arguments),
                    W::ref_cast(WasmType::r#ref("$JSArgs")),
                    W::call("$fs_set_timeout_from_arguments"),
                ]);
            } else if let Some(callback) = call.args().first() {
                let callback_var = self
                    .current_function()
                    .add_local("$callback", WasmType::Anyref);
                let duration_var = self
                    .current_function()
                    .add_local("$duration", WasmType::Anyref);
                instructions.append(&mut self.translate_expression(callback, true));
                instructions.push(W::local_set(&callback_var));

                let mut time = if let Some(time) = call.args().get(1) {
                    self.translate_expression(time, true)
                } else {
                    // pass undefined
                    vec![W::ref_null_any()]
                };
                instructions.append(&mut time);
                instructions.push(W::local_set(&duration_var));

                // the rest of arguments doesn't matter
                instructions.append(&mut vec![
                    W::local_get(&callback_var),
                    W::local_get(&duration_var),
                    W::call("$set_timeout"),
                ]);
            } else {
                // TODO: throw TypeError
            }
        } else if function_name == "eval" && new_target == W::ref_null_any() && self.direct_eval {
            instructions.extend(self.translate_direct_eval(call));
            if !will_use_return {
                instructions.push(W::Drop);
            }
        } else if function_name == "eval" && new_target == W::ref_null_any() {
            // `new eval(...)` (with constructor metadata) is an ordinary
            // construction; only a call can be a direct eval.
            if let Some(Expression::Literal(Literal::String(sym))) = call.args().first() {
                let code = self.interner.resolve_expect(*sym).to_string();

                let mut parser = Parser::new(Source::from_bytes(code.as_bytes()));
                match parser.parse_script(&Scope::default(), &mut self.interner) {
                    Ok(_ast) => todo!("eval is not implemented yet"),
                    Err(e) => {
                        // throw a syntax error
                        let message = e.to_string();
                        let message_data = self.insert_data_string(&message);
                        let offset = self.insert_data_string("SyntaxError").0;
                        instructions.append(&mut vec![
                            self.module.data_address(offset),
                            self.module.data_address(message_data.0),
                            W::I32Const(message_data.1),
                            W::call("$new_static_string"),
                            W::call("$convert_static_string_to_string"),
                            W::call("$create_error"),
                            W::throw("$JSException"),
                        ]);
                    }
                };
            } else {
                // TODO: throw a JS error
                todo!("eval without arguments should throw an error");
            }
        } else {
            // Resolve the callee before evaluating any arguments. Method calls
            // retain their receiver explicitly: argument evaluation can read a
            // different property referring to the same Function object.
            let function_local = self.current_function().add_local("$function", WasmType::Anyref);
            let mut call_this = get_this;
            // A method call through a constant name: its intrinsic, if any
            // (intrinsics.rs), once the arguments are known.
            let mut method_name: Option<String> = None;
            // `__fsLog(...)` (the preludes' print) always writes to stdout. A
            // call written `console.log(...)` is an ordinary call that writes
            // directly when its callee is the intrinsic console.log
            // (fs_is_console_log), however `console` was bound or replaced.
            let direct_log = function_name == "__fsLog";
            let console_log = function_name == "console.log";
            if !direct_log {
                let mut callee = call.function();
                while let Expression::Parenthesized(parenthesized) = callee {
                    callee = parenthesized.expression();
                }
                if additional_instructions.is_none() && call_this == W::ref_null_any() {
                    if let Expression::PropertyAccess(PropertyAccess::Simple(access)) = callee {
                        use boa_ast::expression::access::PropertyAccessField;
                        let receiver = self.current_function().add_local("$call_receiver", WasmType::Anyref);
                        instructions.extend(self.translate_expression(access.target(), true));
                        instructions.push(W::local_tee(&receiver));
                        match access.field() {
                            PropertyAccessField::Const(symbol) => {
                                let name = self.interner.resolve_expect(*symbol).to_string();
                                let (offset, _) = self.insert_data_string(&name);
                                instructions.extend([self.module.data_address(offset), W::call("$fs_get_call_property")]);
                                method_name = Some(name);
                            }
                            PropertyAccessField::Expr(key) => {
                                instructions.extend(self.translate_expression(key, true));
                                instructions.push(W::call("$fs_get_computed_call_property"));
                            }
                        }
                        call_this = W::local_get(&receiver);
                    } else if let Expression::Optional(optional) = callee {
                        let receiver = self.current_function().add_local("$optional_call_receiver", WasmType::Anyref);
                        instructions.extend(self.translate_optional(optional, Some(&receiver), false));
                        call_this = W::local_get(&receiver);
                    } else if let Expression::PropertyAccess(PropertyAccess::Private(access)) = callee {
                        let receiver = self.current_function().add_local("$call_receiver", WasmType::Anyref);
                        let (depth, slot) = self
                            .resolve_private_name(access.field().description())
                            .expect("private call has a lexically validated declaration");
                        instructions.extend(self.translate_expression(access.target(), true));
                        instructions.push(W::local_tee(&receiver));
                        instructions.extend(self.private_environment_instructions(depth));
                        instructions.extend([W::i32_const(slot), W::call("$fs_get_private_field")]);
                        call_this = W::local_get(&receiver);
                    } else if let Expression::PropertyAccess(PropertyAccess::Super(_)) = callee {
                        instructions.extend(self.translate_expression(call.function(), true));
                        if self
                            .derived_lexical_context_frames
                            .last()
                            .copied()
                            .unwrap_or(false)
                            && !self
                                .derived_constructor_frames
                                .last()
                                .copied()
                                .unwrap_or(false)
                        {
                            let receiver = self
                                .current_function()
                                .add_local("$super_call_receiver", WasmType::Anyref);
                            instructions.extend(self.derived_this_value());
                            instructions.push(W::local_set(&receiver));
                            call_this = W::local_get(&receiver);
                        } else {
                            call_this = W::local_get("$this");
                        }
                    } else if let (Expression::Identifier(identifier), true) = (callee, self.with_depth > 0) {
                        let (callee, receiver) = self.with_identifier_callee(identifier);
                        instructions.extend(callee);
                        call_this = receiver;
                    } else {
                        instructions.extend(self.translate_expression(call.function(), true));
                    }
                } else {
                    instructions.extend(self.translate_expression(call.function(), true));
                }
                instructions.push(W::local_set(&function_local));
            }
            if self.optimize_scalar_arguments && !has_spread && call.args().len() <= 6 && !direct_log && !console_log {
                // Preserve callee/receiver and left-to-right argument evaluation.
                // Locals keep values rooted across nested calls and allocation.
                let width = if call.args().len() > 4 { 6 } else { 4 };
                let frontend = if width == 6 { "$fs_call_wide" } else { "$fs_call_scalar" };
                let mut arguments = Vec::new();
                for argument in call.args() {
                    let local = self.current_function().add_local("$scalar_call_arg", WasmType::Anyref);
                    instructions.extend(self.translate_expression(argument, true));
                    instructions.push(W::local_set(&local));
                    arguments.push(local);
                }
                if let Some(target) = tail_target.filter(|_| function_name != "eval" && !(function_name == "setTimeout" && self.legacy_timers)) {
                    // Keep ordinary return calls on the scalar ABI. Allocate
                    // the generic JSArgs buffer only on the identity-matched
                    // path that actually tail-calls this function.
                    let mut tail = vec![
                        W::ref_null_any(), W::i32_const(arguments.len() as i32),
                        W::array_new("$JSArgs"),
                    ];
                    let args_buffer = self.current_function().add_local("$tail_scalar_arguments", WasmType::ref_null("$JSArgs"));
                    tail.push(W::local_set(&args_buffer));
                    for (index, argument) in arguments.iter().enumerate() {
                        tail.extend([W::local_get(&args_buffer), W::ref_cast(WasmType::r#ref("$JSArgs")), W::i32_const(index as i32), W::local_get(argument), W::array_set("$JSArgs")]);
                    }
                    tail.extend([W::local_get("$parentScope"), call_this.clone(), W::local_get(&args_buffer), W::ref_cast(WasmType::r#ref("$JSArgs")), W::ref_null_any(), W::ReturnCall(format!("${}", target.function).into())]);
                    let mut fallback = vec![W::local_get(&function_local), call_this.clone()];
                    for i in 0..width { fallback.push(arguments.get(i).map(W::local_get).unwrap_or_else(W::ref_null_any)); }
                    fallback.extend([W::i32_const(arguments.len() as i32), new_target.clone(), W::call(frontend), W::r#return()]);
                    instructions.extend([W::local_get(&function_local), W::call("$fs_is_current_function"), W::r#if(tail, Some(fallback))]);
                } else {
                    let intrinsic = method_name
                        .as_deref()
                        .filter(|_| additional_instructions.is_none() && new_target == W::ref_null_any())
                        .and_then(|method| intrinsics::find(method, arguments.len()));
                    if let Some(intrinsic) = intrinsic {
                        // The same callee, receiver and arguments; the helper
                        // makes the frontend's call unless the built-in's
                        // fast path applies.
                        instructions.extend([W::local_get(&function_local), call_this]);
                        instructions.extend(arguments.iter().map(W::local_get));
                        instructions.push(W::call(intrinsic.helper()));
                    } else {
                    // Constructors still look up .prototype after arguments run.
                    if let Some(mut additional) = additional_instructions {
                        instructions.push(W::local_get(&function_local));
                        instructions.append(&mut additional);
                    }
                    instructions.extend([W::local_get(&function_local), call_this]);
                    for i in 0..width {
                        instructions.push(arguments.get(i).map(W::local_get).unwrap_or_else(W::ref_null_any));
                    }
                    instructions.extend([W::i32_const(arguments.len() as i32), new_target, W::call(frontend)]);
                    }
                }
            } else {
                // Add a local for arguments to the current function
                let call_arguments = self.current_function().add_local(
                    "$call_arguments",
                    WasmType::Ref("$JSArgs".into(), Nullable::True),
                );
                let temp_arg = self
                    .current_function()
                    .add_local("$temp_arg", WasmType::Anyref);

                if has_spread {
                    instructions.extend(self.translate_spread_arguments(call.args(), &call_arguments));
                } else {
                    // Create the arguments array
                    let args_count = call.args().len() as i32;
                    instructions.extend([
                        W::ref_null_any(),
                        W::i32_const(args_count),
                        W::array_new("$JSArgs"),
                        W::local_set(&call_arguments),
                    ]);

                    // Populate the arguments array
                    for (index, arg) in call.args().iter().enumerate() {
                        let mut arg_instruction = self.translate_expression(arg, true);
                        instructions.append(&mut arg_instruction);
                        instructions.extend([
                            W::local_set(&temp_arg),
                            W::local_get(&call_arguments),
                            W::ref_cast(WasmType::r#ref("$JSArgs")),
                            W::i32_const(index as i32),
                            W::local_get(&temp_arg),
                            W::array_set("$JSArgs"),
                        ]);
                    }
                }

                let invocation_start = instructions.len();
                let result = (has_spread && !direct_log).then(|| {
                    self.current_function().add_local(
                        "$spread_call_result",
                        WasmType::Anyref,
                    )
                });
                let call_function = vec![
                    W::local_get(&function_local), call_this.clone(),
                    W::local_get(&call_arguments), W::ref_cast(WasmType::r#ref("$JSArgs")),
                    new_target.clone(), W::call("$call_function"),
                ];
                if direct_log {
                    instructions.append(&mut vec![
                        W::local_get(&call_arguments),
                        W::ref_cast(WasmType::r#ref("$JSArgs")),
                        W::call("$log"),
                    ]);
                    if !has_spread {
                        // The write returns undefined, an anyref null, as its value.
                        instructions.push(W::ref_null_any());
                    }
                } else if console_log {
                    let value = self.current_function().add_local("$console_log_result", WasmType::Anyref);
                    let direct = vec![
                        W::local_get(&call_arguments),
                        W::ref_cast(WasmType::r#ref("$JSArgs")),
                        W::call("$log"),
                        W::ref_null_any(),
                        W::local_set(&value),
                    ];
                    let mut call = call_function;
                    call.push(W::local_set(&value));
                    instructions.extend([W::local_get(&function_local), W::call("$fs_is_console_log")]);
                    instructions.push(W::r#if(direct, Some(call)));
                    instructions.push(W::local_get(&value));
                } else {
                    // Constructor prototype lookup remains after argument evaluation.
                    if let Some(mut additional_instructions) = additional_instructions {
                        instructions.push(W::local_get(&function_local));
                        instructions.append(&mut additional_instructions);
                    }

                    // Call the function
                    if let Some(target) = tail_target.filter(|_| !has_spread && function_name != "eval" && !(function_name == "setTimeout" && self.legacy_timers)) {
                        let mut same = Vec::new();
                        let fallback = vec![
                            W::local_get(&function_local), call_this.clone(),
                            W::local_get(&call_arguments), W::ref_cast(WasmType::r#ref("$JSArgs")),
                            new_target.clone(), W::call("$call_function"), W::r#return(),
                        ];
                        same.extend([
                            W::local_get("$parentScope"), call_this.clone(),
                            W::local_get(&call_arguments), W::ref_cast(WasmType::r#ref("$JSArgs")),
                            W::ref_null_any(), W::ReturnCall(format!("${}", target.function).into()),
                        ]);
                        instructions.extend([W::local_get(&function_local), W::call("$fs_is_current_function"), W::r#if(same, Some(fallback))]);
                    } else {
                        instructions.extend(call_function);
                    }
                }
                if has_spread {
                    let result = result.as_ref();
                    let exception = self.current_function().add_local("$spread_call_exception", WasmType::Anyref);
                    let mut invocation = instructions.split_off(invocation_start);
                    if let Some(result) = result {
                        invocation.push(W::local_set(result.as_str()));
                    }
                    let mut cleanup_on_throw = vec![W::local_set(&exception)];
                    cleanup_on_throw.extend([
                        W::ref_null(WasmType::ref_null("$JSArgs")),
                        W::local_set(&call_arguments),
                        W::local_get(&exception),
                        W::ref_null_any(),
                        W::local_set(&exception),
                        W::throw("$JSException"),
                    ]);
                    instructions.push(W::r#try(invocation, vec![("$JSException".into(), cleanup_on_throw)], None));
                    instructions.extend([
                        W::ref_null(WasmType::ref_null("$JSArgs")),
                        W::local_set(&call_arguments),
                    ]);
                    if let Some(result) = result {
                        instructions.push(W::local_get(result.as_str()));
                        instructions.extend([W::ref_null_any(), W::local_set(result.as_str())]);
                    } else {
                        // console.log returns undefined, an anyref null, as its value. It
                        // is pushed outside the void try so its type does not affect cleanup.
                        instructions.push(W::ref_null_any());
                    }
                }
            }
        }

        if !will_use_return {
            instructions.push(W::drop());
        }
        instructions
    }

    fn translate_let_vars(
        &mut self,
        variable_list: &VariableList,
        var_type: VarType,
    ) -> InstructionsList {
        use boa_ast::declaration::Binding;

        let mut instructions = Vec::new();
        // Minifiers put thousands of initializers in one `var` statement.
        // Retain their stack-neutral boundaries just like statement boundaries
        // in a large body; otherwise that one statement defeats outlining.
        let splittable = matches!(var_type, VarType::Var)
            && variable_list.as_ref().len() > 1
            && self.can_split_expression_sequence();
        let mut initializer_ends = Vec::new();
        for var in variable_list.as_ref() {
            // Class evaluation can lower to nested blocks (static fields and
            // blocks). Keep that instruction tree out of the declaration
            // call's argument stream so the var-hoisting pass can identify
            // the declaration. Evaluate first, as before; a thrown initializer
            // therefore never reaches the declaration call.
            let class_value = match (var.binding(), var.init()) {
                (Binding::Identifier(_), Some(expression))
                    if Self::is_class_expression(expression) =>
                {
                    Some(self.current_function().add_local("$named-class-initializer", WasmType::Anyref))
                }
                _ => None,
            };
            // Keep spread control flow outside `$declare_variable`'s argument
            // sequence. The hoisting pass requires the declaration's final
            // type argument to follow one stack value; materializing only
            // spread-bearing identifier initializers makes that boundary
            // explicit without adding locals to ordinary declarations.
            let spread_value = match (var.binding(), var.init()) {
                (Binding::Identifier(_), Some(expression))
                    if class_value.is_none() && expression_contains_spread(expression) =>
                {
                    Some(self.current_function().add_local("$spread_binding_initializer", WasmType::Anyref))
                }
                _ => None,
            };
            let init_instructions = if let Some(expression) = var.init() {
                if let Some(spread_value) = &spread_value {
                    let Binding::Identifier(identifier) = var.binding() else { unreachable!() };
                    let name = self.interner.resolve_expect(identifier.sym()).to_string();
                    let mut value = self.translate_named_evaluation(expression, &name);
                    value.push(W::local_set(spread_value));
                    value
                } else {
                    match var.binding() {
                        Binding::Identifier(identifier) => {
                            let name = self.interner.resolve_expect(identifier.sym()).to_string();
                            let mut value = self.translate_named_evaluation(expression, &name);
                            if let Some(class_value) = &class_value {
                                value.push(W::local_set(class_value));
                            }
                            value
                        }
                        Binding::Pattern(_) => self.translate_expression(expression, true),
                    }
                }
            } else {
                vec![W::ref_null_any()]
            };
            let mut instr = match var.binding() {
                Binding::Identifier(identifier) => {
                    let offset = self.add_identifier(identifier);
                    let declaration_type = if matches!(var_type, VarType::Var) && var.init().is_none() {
                        VAR_WITHOUT_INITIALIZER
                    } else {
                        var_type.to_i32()
                    };
                    if let Some(class_value) = &class_value {
                        vec![
                            ..init_instructions,
                            W::local_get("$scope"),
                            self.module.data_address(offset),
                            W::local_get(class_value),
                            W::i32_const(declaration_type),
                            W::call("$declare_variable"),
                            // The scope now owns the initialized binding; do
                            // not retain a second reference in this function's
                            // local for its remaining lifetime.
                            W::ref_null_any(),
                            W::local_set(class_value),
                        ]
                    } else if let Some(spread_value) = &spread_value {
                        vec![
                            ..init_instructions,
                            W::local_get("$scope"),
                            self.module.data_address(offset),
                            W::local_get(spread_value),
                            W::i32_const(declaration_type),
                            W::call("$declare_variable"),
                            W::ref_null_any(),
                            W::local_set(spread_value),
                        ]
                    } else {
                        vec![
                            W::local_get("$scope"),
                            self.module.data_address(offset),
                            ..init_instructions,
                            W::i32_const(declaration_type),
                            W::call("$declare_variable"),
                        ]
                    }
                }
                Binding::Pattern(pattern) => self.translate_pattern(
                    init_instructions,
                    vec![W::ref_null_any()],
                    pattern,
                    Some(var_type.clone()),
                ),
            };
            instructions.append(&mut instr);
            if splittable { initializer_ends.push(instructions.len()); }
        }

        if splittable && tarnik_ast::instruction_count(&instructions) >= SPLIT_BODY_INSTRUCTIONS {
            let mut code = instructions.into_iter();
            let mut start = 0;
            return initializer_ends.into_iter().map(|end| {
                let body = code.by_ref().take(end - start).collect();
                start = end;
                W::block(SPLIT_BLOCK_LABEL, Signature::default(), body)
            }).collect();
        }
        instructions
    }

    fn can_split_expression_sequence(&self) -> bool {
        self.derived_constructor_frames.last() != Some(&true)
            && !self.suspendable_function_scopes.last().copied().unwrap_or(false)
            && self.resource_stack_locals.is_empty()
    }

    fn translate_comma(&mut self, binary: &Binary) -> InstructionsList {
        // Flatten the operator tree without repeatedly copying its growing
        // left-hand instruction list. Every operand except the last discards
        // its result, so each is a safe, stack-neutral outlining boundary.
        // Parenthesized subexpressions still take their ordinary lowering path.
        let mut pending = vec![binary.rhs(), binary.lhs()];
        let mut operands = Vec::new();
        while let Some(expression) = pending.pop() {
            match expression {
                Expression::Binary(comma) if comma.op() == BinaryOp::Comma => {
                    pending.push(comma.rhs());
                    pending.push(comma.lhs());
                }
                _ => operands.push(expression),
            }
        }
        let last = operands.pop().expect("comma has two operands");
        let parts: Vec<_> = operands.into_iter()
            .map(|operand| self.translate_expression(operand, false)).collect();
        let split = parts.len() > 1 && self.can_split_expression_sequence()
            && parts.iter().map(|code| tarnik_ast::instruction_count(code)).sum::<usize>() >= SPLIT_BODY_INSTRUCTIONS;
        let mut instructions = Vec::new();
        for code in parts {
            if split && !code.is_empty() {
                instructions.push(W::block(SPLIT_BLOCK_LABEL, Signature::default(), code));
            } else { instructions.extend(code); }
        }
        instructions.extend(self.translate_expression(last, true));
        instructions
    }

    // Shared by both frontends; only effect-free immediate operands disappear.
    fn immediate_comparison(lhs: &[W], rhs: &[W], strict: bool, negate: bool) -> Option<InstructionsList> {
        let (operand, constant) = match (Self::immediate_operand(lhs), Self::immediate_operand(rhs)) {
            (_, Some(constant)) => (lhs, constant),
            (Some(constant), _) => (rhs, constant),
            _ => return None,
        };
        let mut test = match constant {
            None if strict => {
                let mut code = operand.to_vec();
                code.push(W::ref_test(WasmType::NullRef));
                code
            }
            Some(immediate) if strict => {
                let mut code = operand.to_vec();
                code.extend([W::i32_const(immediate), W::call("$fs_is_immediate")]);
                code
            }
            None | Some(2) => {
                let mut code = operand.to_vec();
                code.push(W::call("$fs_loose_nullish"));
                code
            }
            _ => return None,
        };
        if negate { test.push(W::I32Eqz); }
        test.push(W::ref_i31());
        Some(test)
    }

    fn translate_binary(&mut self, binary: &Binary) -> InstructionsList {
        use boa_ast::expression::operator::binary::RelationalOp;

        // println!("Binary: {binary:#?}");
        match binary.op() {
            BinaryOp::Arithmetic(arithmetic_op) => {
                let func = match arithmetic_op {
                    ArithmeticOp::Add => "$add",
                    ArithmeticOp::Sub => "$sub",
                    ArithmeticOp::Div => "$div",
                    ArithmeticOp::Mul => "$mul",
                    ArithmeticOp::Exp => "$exp",
                    ArithmeticOp::Mod => "$mod_op",
                };
                let spills_lhs = self.suspending_function_stack.last().copied().unwrap_or(false)
                    && expression_contains_suspension(binary.rhs());
                if spills_lhs {
                    // A yield/await on the right splits this function into
                    // callbacks, so keep the left operand in a resumable local.
                    let lhs = self.current_function().add_local("$arithmetic_lhs", WasmType::Anyref);
                    let rhs = self.current_function().add_local("$arithmetic_rhs", WasmType::Anyref);
                    let output = self.current_function().add_local("$arithmetic_output", WasmType::Anyref);
                    let thrown = self.current_function().add_local("$arithmetic_thrown", WasmType::Anyref);
                    let body = vec![
                        ..self.translate_expression(binary.lhs(), true),
                        W::local_set(&lhs),
                        ..self.translate_expression(binary.rhs(), true),
                        W::local_set(&rhs),
                        W::local_get(&lhs),
                        W::local_get(&rhs),
                        W::call(func.to_string()),
                        W::local_set(&output),
                    ];
                    let catch = vec![
                        W::local_set(&thrown),
                        W::ref_null_any(), W::local_set(&lhs),
                        W::ref_null_any(), W::local_set(&rhs),
                        W::ref_null_any(), W::local_set(&output),
                        W::local_get(&thrown),
                        W::ref_null_any(), W::local_set(&thrown),
                        W::throw("$JSException"),
                    ];
                    vec![
                        // Clear stale values before entering the catch region;
                        // both normal and abrupt paths release these roots.
                        W::ref_null_any(), W::local_set(&lhs),
                        W::ref_null_any(), W::local_set(&rhs),
                        W::ref_null_any(), W::local_set(&output),
                        W::r#try(body, vec![("$JSException".into(), catch)], None),
                        W::ref_null_any(), W::local_set(&lhs),
                        W::ref_null_any(), W::local_set(&rhs),
                        W::local_get(&output),
                        W::ref_null_any(), W::local_set(&output),
                    ]
                } else {
                    let mut result = self.translate_expression(binary.lhs(), true);
                    result.extend(self.translate_expression(binary.rhs(), true));
                    result.push(W::call(func.to_string()));
                    result
                }
            }
            BinaryOp::Bitwise(bitwise_op) => {
                use boa_ast::expression::operator::binary::BitwiseOp;
                let operation = match bitwise_op {
                    BitwiseOp::And => 0,
                    BitwiseOp::Or => 1,
                    BitwiseOp::Xor => 2,
                    BitwiseOp::Shl => 3,
                    BitwiseOp::Shr => 4,
                    BitwiseOp::UShr => 5,
                };
                // Both operands are evaluated before either is coerced: the
                // helper receives them as values, takes an inline path for two
                // Numbers and otherwise performs ToNumeric in operand order.
                let mut result = self.translate_expression(binary.lhs(), true);
                result.extend(self.translate_expression(binary.rhs(), true));
                result.push(W::call(Self::bitwise_helper(operation)));
                result
            }
            BinaryOp::Relational(RelationalOp::In)
                if Self::named_in_key(binary.lhs(), &self.interner).is_some() =>
            {
                // `'name' in object`: the key needs no conversion and cannot
                // be an array or typed-array index, so HasProperty can take
                // its data offset (fs_operator_in_named) instead of
                // converting and looking up the string at every level.
                let name = Self::named_in_key(binary.lhs(), &self.interner).unwrap();
                let (offset, _) = self.insert_data_string(&name);
                vec![
                    ..self.translate_expression(binary.rhs(), true),
                    self.module.data_address(offset),
                    W::call("$fs_operator_in_named"),
                ]
            }
            BinaryOp::Relational(
                relational_op @ (RelationalOp::StrictEqual
                | RelationalOp::StrictNotEqual
                | RelationalOp::Equal
                | RelationalOp::NotEqual),
            ) if self.typeof_comparison(binary.lhs(), binary.rhs()).is_some() => {
                // `typeof x === 'name'` (or `==`, which is the same for two
                // strings): whether x's typeof is that name, without the
                // string (fs_typeof_is; -1 for a name typeof never returns).
                let (target, name) = self.typeof_comparison(binary.lhs(), binary.rhs()).unwrap();
                let kind = match name.as_str() {
                    "undefined" => 0,
                    "object" => 1,
                    "boolean" => 2,
                    "number" => 3,
                    "string" => 4,
                    "function" => 5,
                    "symbol" => 6,
                    "bigint" => 7,
                    _ => -1,
                };
                let mut result = self.translate_typeof_operand(target);
                result.extend([W::i32_const(kind), W::call("$fs_typeof_is")]);
                if matches!(relational_op, RelationalOp::StrictNotEqual | RelationalOp::NotEqual) {
                    result.push(W::I32Eqz);
                }
                result.push(W::ref_i31());
                result
            }
            BinaryOp::Relational(
                relational_op @ (RelationalOp::StrictEqual
                | RelationalOp::StrictNotEqual
                | RelationalOp::Equal
                | RelationalOp::NotEqual),
            ) => {
                let lhs = self.translate_expression(binary.lhs(), true);
                let rhs = self.translate_expression(binary.rhs(), true);
                let negate = matches!(relational_op, RelationalOp::StrictNotEqual | RelationalOp::NotEqual);
                let strict = matches!(relational_op, RelationalOp::StrictEqual | RelationalOp::StrictNotEqual);
                if let Some(test) = Self::immediate_comparison(&lhs, &rhs, strict, negate) {
                    return test;
                }
                let func_name = match relational_op {
                    RelationalOp::Equal => "$loose_equal",
                    RelationalOp::NotEqual => "$loose_not_equal",
                    RelationalOp::StrictEqual => "$strict_equal",
                    _ => "$strict_not_equal",
                };
                let rhs_local = self.current_function().add_local("$rhs", WasmType::Anyref);
                let lhs_local = self.current_function().add_local("$lhs", WasmType::Anyref);
                vec![
                    ..lhs,
                    W::local_set(&lhs_local),
                    ..rhs,
                    W::local_set(&rhs_local),
                    W::local_get(&lhs_local),
                    W::local_get(&rhs_local),
                    W::call(func_name),
                ]
            }
            BinaryOp::Relational(relational_op) => {
                let func_name = match relational_op {
                    RelationalOp::Equal => "$loose_equal",
                    RelationalOp::NotEqual => "$loose_not_equal",
                    RelationalOp::StrictEqual => "$strict_equal",
                    RelationalOp::StrictNotEqual => "$strict_not_equal",
                    RelationalOp::GreaterThan => "$greater_than",
                    RelationalOp::GreaterThanOrEqual => "$greater_than_or_equal",
                    RelationalOp::LessThan => "$less_than",
                    RelationalOp::LessThanOrEqual => "$less_than_or_equal",
                    RelationalOp::In => "$operator_in",
                    RelationalOp::InstanceOf => "$instance_of",
                };
                let rhs = self.current_function().add_local("$rhs", WasmType::Anyref);
                let lhs = self.current_function().add_local("$lhs", WasmType::Anyref);

                vec![
                    ..self.translate_expression(binary.lhs(), true),
                    W::local_set(&lhs),
                    ..self.translate_expression(binary.rhs(), true),
                    W::local_set(&rhs),
                    W::local_get(&lhs),
                    W::local_get(&rhs),
                    W::call(func_name),
                ]
            }
            BinaryOp::Logical(logical_op) => {
                let lhs = self.current_function().add_local("$lhs", WasmType::Anyref);
                let condition = match logical_op {
                    LogicalOp::And => vec![W::call("$cast_ref_to_i32_bool")],
                    LogicalOp::Or => vec![W::call("$cast_ref_to_i32_bool"), W::I32Eqz],
                    LogicalOp::Coalesce => vec![W::call("$is_null_or_undefined")],
                };
                vec![
                    ..self.translate_expression(binary.lhs(), true),
                    W::local_set(&lhs),
                    W::local_get(&lhs),
                    ..condition,
                    W::r#if(vec![
                        ..self.translate_expression(binary.rhs(), true),
                        W::local_set(&lhs),
                    ], None),
                    W::local_get(&lhs),
                ]
            }
            BinaryOp::Comma => self.translate_comma(binary),
        }
    }

    /// Whether a reference to `identifier` here resolves in the global
    /// environment (see `nested_names`). `arguments` is bound implicitly.
    fn resolves_globally(&self, identifier: &Identifier) -> bool {
        self.with_depth == 0
            && identifier.sym() != Sym::ARGUMENTS
            && self.nested_names.as_ref().is_some_and(|names| !names.contains(&identifier.sym()))
    }

    fn translate_identifier(&mut self, identifier: &Identifier) -> InstructionsList {
        if self.with_depth == 0 && self.undefined_reads == Some(identifier.sym()) {
            return vec![W::ref_null_any()];
        }
        if self.resolves_globally(identifier) {
            let offset = self.add_identifier(identifier);
            return vec![self.module.data_address(offset), W::call("$fs_global_get")];
        }
        let offset = self.add_identifier(identifier);
        vec![
            W::local_get("$scope"),
            self.module.data_address(offset),
            W::call("$get_variable".to_string()),
        ]
    }

    /// The key of `'name' in object` when it is a string literal spelled
    /// like an identifier, so never an array index or a canonical numeric
    /// string (Infinity and NaN are excluded).
    fn named_in_key(lhs: &Expression, interner: &Interner) -> Option<String> {
        let Expression::Literal(Literal::String(sym)) = lhs else { return None };
        let name = interner.resolve_expect(*sym).to_string();
        let mut chars = name.chars();
        let first = chars.next()?;
        let identifier = (first.is_ascii_alphabetic() || first == '_' || first == '$')
            && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$');
        (identifier && name != "Infinity" && name != "NaN").then_some(name)
    }

    fn translate_property_access(
        &mut self,
        property_access: &PropertyAccess,
        assign: Option<InstructionsList>,
    ) -> InstructionsList {
        use boa_ast::expression::access::PropertyAccessField;

        // println!("Property access: {:#?}", property_access);

        match property_access {
            PropertyAccess::Simple(simple_property_access) => {
                let mut target = self.translate_expression(simple_property_access.target(), true);
                // println!("TARGET: {target:#?}");
                match simple_property_access.field() {
                    PropertyAccessField::Const(sym) => {
                        let offset = self.add_symbol(*sym);

                        if let Some(mut assign_instructions) = assign {
                            let temp = self.current_function().add_local("$temp", WasmType::Anyref);
                            let mut result = vec![];
                            result.append(&mut assign_instructions);
                            result.push(W::local_set(&temp));
                            result.append(&mut target);
                            result.append(&mut vec![
                                self.module.data_address(offset),
                                W::local_get(&temp),
                                W::call("$set_property_value"),
                            ]);
                            result
                        } else {
                            target.append(&mut vec![
                                self.module.data_address(offset),
                                W::call("$fs_read_named_property"),
                            ]);
                            target
                        }
                    }
                    PropertyAccessField::Expr(expression) => {
                        let target_local = self
                            .current_function()
                            .add_local("$target", WasmType::Anyref);
                        let mut instructions = vec![
                            ..self.translate_expression(expression, true),
                            W::local_tee(&target_local),
                        ];

                        if let Some(mut assign_instructions) = assign {
                            let temp = self.current_function().add_local("$temp", WasmType::Anyref);
                            vec![
                                ..target,
                                ..instructions,
                                ..assign_instructions,
                                W::call("$set_property_or_array_value"),
                            ]
                        } else {
                            target.append(&mut instructions);
                            target.push(W::call("$get_property_or_array_value"));
                            target
                        }
                    }
                }
            }
            PropertyAccess::Private(private_property_access) => {
                let mut target = self.translate_expression(private_property_access.target(), true);
                let (depth, slot) = self
                    .resolve_private_name(private_property_access.field().description())
                    .expect("private access has a lexically validated declaration");
                let temp = self.current_function().add_local("$temp", WasmType::Anyref);
                let base = self.current_function().add_local("$private_base", WasmType::Anyref);

                if let Some(mut assign_instructions) = assign {
                    let mut result = target;
                    result.push(W::local_set(&base));
                    result.append(&mut assign_instructions);
                    result.push(W::local_set(&temp));
                    result.push(W::local_get(&base));
                    result.extend(self.private_environment_instructions(depth));
                    result.extend([
                        W::i32_const(slot), W::local_get(&temp),
                        W::call("$fs_set_private_field"),
                    ]);
                    result
                } else {
                    target.append(&mut vec![
                        W::local_tee(&temp),
                    ]);
                    target.extend(self.private_environment_instructions(depth));
                    target.extend([W::i32_const(slot), W::call("$fs_get_private_field")]);
                    target
                }
            }
            PropertyAccess::Super(super_property_access) => match super_property_access.field() {
                PropertyAccessField::Const(sym) => {
                    let offset = self.add_symbol(*sym);
                    if self.uses_derived_lexical_this_cell() {
                        let receiver = self
                            .current_function()
                            .add_local("$super_receiver", WasmType::Anyref);
                        if let Some(assign_instructions) = assign {
                            vec![
                                ..self.derived_this_value(),
                                W::local_set(&receiver),
                                W::call("$get_super"),
                                self.module.data_address(offset),
                                W::local_get(&receiver),
                                ..assign_instructions,
                                W::call("$fs_set_named_super_property"),
                            ]
                        } else {
                            vec![
                                ..self.derived_this_value(),
                                W::local_set(&receiver),
                                W::call("$get_super"),
                                self.module.data_address(offset),
                                W::local_get(&receiver),
                                W::call("$fs_get_named_property_with_receiver"),
                            ]
                        }
                    } else {
                        let mut instructions = self.derived_this_access_guard();
                        instructions.extend([W::call("$get_super"), self.module.data_address(offset)]);
                        instructions.push(W::local_get("$this"));
                        if let Some(assign_instructions) = assign {
                            instructions.extend(assign_instructions);
                            instructions.push(W::call("$fs_set_named_super_property"));
                        } else {
                            instructions.push(W::call("$fs_get_named_property_with_receiver"));
                        }
                        instructions
                    }
                }
                PropertyAccessField::Expr(expression) => {
                    let receiver = self
                        .current_function()
                        .add_local("$super_receiver", WasmType::Anyref);
                    let base = self
                        .current_function()
                        .add_local("$super_base", WasmType::Anyref);
                    let key = self
                        .current_function()
                        .add_local("$super_key", WasmType::Anyref);
                    // The receiver is read back below; leave nothing on the stack.
                    let mut instructions = if self.uses_derived_lexical_this_cell() {
                        vec![
                            ..self.derived_this_value(),
                            W::local_set(&receiver),
                        ]
                    } else {
                        vec![
                            ..self.derived_this_access_guard(),
                            W::local_get("$this"),
                            W::local_set(&receiver),
                        ]
                    };
                    instructions.extend(self.translate_expression(expression, true));
                    instructions.extend([
                        W::local_set(&key),
                        W::call("$get_super"),
                        W::local_set(&base),
                    ]);
                    if let Some(assign_instructions) = assign {
                        let value = self
                            .current_function()
                            .add_local("$super_value", WasmType::Anyref);
                        instructions.extend(assign_instructions);
                        instructions.extend([
                            W::local_set(&value),
                            W::local_get(&key),
                            W::call("$ToPropertyKey"),
                            W::local_set(&key),
                            W::local_get(&base),
                            W::local_get(&key),
                            W::local_get(&receiver),
                            W::local_get(&value),
                            W::call("$fs_set_super_property"),
                        ]);
                    } else {
                        instructions.extend([
                            W::local_get(&key),
                            W::call("$ToPropertyKey"),
                            W::local_set(&key),
                            W::local_get(&base),
                            W::local_get(&key),
                            W::local_get(&receiver),
                            W::call("$fs_get_property_with_receiver"),
                        ]);
                    }
                    instructions
                }
            },
        }
    }

    // TODO: this is almot the same as regular arrow function, refactor
    fn translate_aync_arrow_function(&mut self, f: &AsyncArrowFunction) -> InstructionsList {
        let captures_lexical_context = Self::arrow_contains_lexical_context(f.parameters())
            || Self::arrow_contains_lexical_context(f.body());
        // Direct eval code in the arrow may read new.target too.
        let captures_new_target = [
            boa_ast::operations::ContainsSymbol::NewTarget,
            boa_ast::operations::ContainsSymbol::DirectEval,
        ]
        .iter()
        .any(|symbol| {
            boa_ast::operations::contains(f.parameters(), *symbol)
                || boa_ast::operations::contains(f.body(), *symbol)
        });
        let in_derived_constructor = self
            .derived_constructor_frames
            .last()
            .copied()
            .unwrap_or(false);
        let in_lexical_cell = self
            .derived_lexical_context_frames
            .last()
            .copied()
            .unwrap_or(false);
        let capture_derived_context = captures_lexical_context
            && (in_derived_constructor || in_lexical_cell || captures_new_target);
        let bind_instructions = if in_derived_constructor && captures_lexical_context {
            vec![
                W::local_get("$__fs_derived_this_cell"),
                W::local_get("$this"),
                W::local_get("$__fs_derived_this_initialized"),
                W::local_get("$new_target"),
                W::call("$fs_ensure_derived_this_cell"),
                W::local_set("$__fs_derived_this_cell"),
                W::local_get("$__fs_derived_this_cell"),
                W::call("$bind_derived_this_cell"),
            ]
        } else if in_lexical_cell && captures_lexical_context {
            vec![W::local_get("$this"), W::call("$bind_derived_this_cell")]
        } else if captures_new_target {
            vec![
                self.lexical_arrow_captured_this(),
                self.new_target_value(),
                W::call("$fs_create_lexical_arrow_context"),
                W::call("$bind_derived_this_cell"),
            ]
        } else if !captures_lexical_context && (in_derived_constructor || in_lexical_cell) {
            Vec::new()
        } else {
            vec![self.lexical_arrow_captured_this(), W::call("$bind_this")]
        };
        self.pending_derived_arrow_context = capture_derived_context;
        vec![
            ..self.translate_async_function(f.name(), f.parameters(), f.body(), false),
            W::global_get("$current_home_object"),
            // translate_async_function already stores the arrow body's
            // lexical strictness. Set only [[HomeObject]] here; the
            // execution-context helper would overwrite Function.strict with
            // the enclosing strictness and lose an explicit arrow directive.
            W::call("$fs_set_function_home_object"),
            ..bind_instructions,
        ]
    }

    fn translate_expression(
        &mut self,
        expression: &Expression,
        will_use_return: bool,
    ) -> InstructionsList {
        if will_use_return && matches!(expression, Expression::ArrayLiteral(_) | Expression::ObjectLiteral(_)) {
            if let Some((offset, keyed)) = self.data_literal(expression) {
                // A large literal of data evaluates from its values encoded
                // at compile time (docs/large-scripts.md).
                let at = self.module.data_address(offset);
                if keyed {
                    // Keys among a position-independent unit's own names
                    // resolve through the table its linker fills.
                    return vec![at, self.module.unit_key_table(), W::call("$fs_data_literal_keyed")];
                }
                return vec![at, W::call("$fs_data_literal")];
            }
        }
        // Every expression produces one value. Discard it at the boundary,
        // including comma expressions and parenthesized assignments in loops.
        if !will_use_return {
            // Updates can avoid constructing or coercing a postfix result
            // when the enclosing statement discards it (notably for loops).
            if let Expression::Update(update) = expression {
                return self.translate_update(update, false);
            }
            let mut instructions = self.translate_expression(expression, true);
            instructions.push(W::Drop);
            return instructions;
        }
        // println!(
        //     "translate expression ({will_use_return}) {} {expression:#?}",
        //     expression.to_interned_string(&self.interner)
        // );
        match expression {
            Expression::This
                if self.current_function().name == "init" && self.in_static_initialization =>
            {
                vec![W::local_get("$this")]
            }
            Expression::This if self.current_function().name == "init" => vec![self.init_this()],
            Expression::This
                if self
                    .derived_constructor_frames
                    .last()
                    .copied()
                    .unwrap_or(false) =>
            {
                let mut instructions = self.derived_this_access_guard();
                instructions.push(W::local_get("$this"));
                instructions
            }
            Expression::This
                if self
                    .derived_lexical_context_frames
                    .last()
                    .copied()
                    .unwrap_or(false) =>
            {
                vec![
                    W::local_get("$this"),
                    W::call("$fs_derived_this_from_cell"),
                ]
            }
            Expression::This => vec![W::local_get("$this")],
            Expression::Identifier(identifier) => {
                let mut instr = self.translate_identifier(identifier);
                if !will_use_return {
                    instr.push(W::drop());
                }
                instr
            }
            Expression::Literal(literal) => {
                drop_if_no_use(self.translate_literal(literal), will_use_return)
            }
            Expression::RegExpLiteral(literal) => {
                drop_if_no_use(self.translate_regexp_literal(literal), will_use_return)
            }
            Expression::ArrayLiteral(array_literal) => {
                self.translate_array_literal(array_literal, will_use_return)
            }
            Expression::ObjectLiteral(object_literal) => {
                self.translate_object_literal(object_literal, will_use_return)
            }
            Expression::Spread(_spread) => todo!(),
            Expression::FunctionExpression(function) => {
                let creation = self.translate_function(function);
                self.translate_named_function_expression(function.name(), creation)
            }
            Expression::ArrowFunction(arrow_function) => {
                self.translate_arrow_function(arrow_function)
            }
            Expression::AsyncArrowFunction(async_arrow_function) => {
                self.translate_aync_arrow_function(async_arrow_function)
            }
            Expression::GeneratorExpression(g) => {
                let creation = self.translate_generator_function(g.name(), g.parameters(), g.body());
                self.translate_named_function_expression(g.name(), creation)
            }
            Expression::AsyncFunctionExpression(f) => {
                let creation = self.translate_async_function(f.name(), f.parameters(), f.body(), true);
                self.translate_named_function_expression(f.name(), creation)
            }
            Expression::AsyncGeneratorExpression(g) => {
                let creation = self.translate_async_generator_function(g.name(), g.parameters(), g.body());
                self.translate_named_function_expression(g.name(), creation)
            }
            Expression::ClassExpression(class) => self.translate_class(
                class.source_span(),
                class.name(),
                class.super_ref(),
                class.constructor(),
                class.elements(),
                will_use_return,
                None,
                None,
            ),
            Expression::TemplateLiteral(template_literal) => {
                self.translate_template_literal(template_literal)
            }
            Expression::PropertyAccess(property_access) => {
                self.translate_property_access(property_access, None)
            }
            Expression::New(new) => self.translate_new(new, will_use_return),
            // TODO: the default this value is a global object
            Expression::Call(call) => self.translate_call(
                call,
                W::ref_null_any(),
                W::ref_null_any(),
                None,
                will_use_return,
                None,
            ),
            Expression::SuperCall(super_call) => self.translate_super_call(super_call),
            Expression::ImportCall(import_call) => {
                let referrer = if self.module_code {
                    Expression::Identifier(Identifier::from(self.interner.get_or_intern("*referrer*")))
                } else {
                    Expression::Literal(boa_ast::expression::literal::Literal::Undefined)
                };
                // __es.module_import (src/modules.js), off globalThis.
                let es = Expression::Identifier(Identifier::from(self.interner.get_or_intern("__es")));
                let import = boa_ast::expression::access::PropertyAccess::from(
                    boa_ast::expression::access::SimplePropertyAccess::new(
                        es,
                        self.interner.get_or_intern("module_import"),
                    ),
                );
                let mut arguments = vec![referrer, import_call.argument().clone()];
                arguments.extend(import_call.options().cloned());
                let call = boa_ast::expression::Call::new(
                    Expression::PropertyAccess(import),
                    arguments.into_boxed_slice(),
                );
                self.translate_expression(&call.into(), will_use_return)
            }
            Expression::Optional(optional) => self.translate_optional(optional, None, false),
            Expression::TaggedTemplate(template) => {
                drop_if_no_use(self.translate_tagged_template(template, None), will_use_return)
            },
            Expression::NewTarget => {
                if will_use_return {
                    vec![self.new_target_value()]
                } else {
                    vec![]
                }
            }
            Expression::ImportMeta => {
                let meta = Identifier::from(self.interner.get_or_intern("*import.meta*"));
                self.translate_expression(&Expression::Identifier(meta), will_use_return)
            }
            Expression::Assign(assign) => self.translate_assign(assign, will_use_return),
            Expression::Unary(unary) => self.translate_unary(unary, will_use_return),
            Expression::Update(update) => self.translate_update(update, will_use_return),
            Expression::Binary(binary) => self.translate_binary(binary),
            Expression::BinaryInPrivate(binary_in_private) => {
                let (depth, slot) = self
                    .resolve_private_name(binary_in_private.lhs().description())
                    .expect("private brand check has a lexically validated declaration");
                let mut result = self.translate_expression(binary_in_private.rhs(), true);
                result.extend(self.private_environment_instructions(depth));
                result.extend([
                    W::i32_const(slot),
                    W::call("$fs_private_field_in"),
                    W::ref_i31(),
                ]);
                result
            }
            Expression::Conditional(conditional) => self.translate_conditional(conditional),
            Expression::Await(await_expr) => {
                self.translate_await_expression(await_expr, will_use_return)
            }
            Expression::Yield(r#yield) => self.translate_yield_expression(r#yield, will_use_return),
            Expression::Parenthesized(parenthesized) => self.translate_parenthesized(parenthesized),
            _ => todo!(),
        }
    }

    /// Evaluate an optional chain without losing its Reference receiver. Each
    /// guarded operation stays inside the branch that needs it, so neither a
    /// computed key nor a call argument runs after an earlier short circuit.
    fn translate_optional(&mut self, optional: &Optional, receiver_out: Option<&str>, deleting: bool) -> InstructionsList {
        use boa_ast::expression::access::PropertyAccessField;

        let value = self.current_function().add_local("$optional_value", WasmType::Anyref);
        let receiver = self.current_function().add_local("$optional_receiver", WasmType::Anyref);
        let done = self.current_function().add_local("$optional_done", WasmType::I32);
        let mut instructions = vec![W::ref_null_any(), W::local_set(&receiver), W::i32_const(0), W::local_set(&done)];

        // Parentheses preserve a Reference, so (obj.method)?.() must still
        // call the method with obj as its receiver. Nested optional chains
        // preserve that reference as well, e.g. (obj?.method)?.().
        let mut target = optional.target();
        while let Expression::Parenthesized(parenthesized) = target { target = parenthesized.expression(); }
        match target {
            Expression::PropertyAccess(PropertyAccess::Simple(access)) => {
                instructions.extend(self.translate_expression(access.target(), true));
                instructions.push(W::local_tee(&receiver));
                match access.field() {
                    PropertyAccessField::Const(symbol) => {
                        let offset = self.add_symbol(*symbol);
                        instructions.extend([self.module.data_address(offset), W::call("$fs_get_call_property")]);
                    }
                    PropertyAccessField::Expr(key) => {
                        instructions.extend(self.translate_expression(key, true));
                        instructions.push(W::call("$fs_get_computed_call_property"));
                    }
                }
            }
            Expression::PropertyAccess(PropertyAccess::Private(access)) => {
                let (depth, slot) = self
                    .resolve_private_name(access.field().description())
                    .expect("private access has a lexically validated declaration");
                instructions.extend(self.translate_expression(access.target(), true));
                instructions.push(W::local_tee(&receiver));
                instructions.extend(self.private_environment_instructions(depth));
                instructions.extend([W::i32_const(slot), W::call("$fs_get_private_field")]);
            }
            Expression::PropertyAccess(super_access @ PropertyAccess::Super(_)) => {
                // super.method?.() calls the method with the current this.
                instructions.extend(self.derived_this_access_value());
                instructions.push(W::local_set(&receiver));
                instructions.extend(self.translate_property_access(super_access, None));
            }
            Expression::Optional(inner) => instructions.extend(self.translate_optional(inner, Some(&receiver), false)),
            _ => instructions.extend(self.translate_expression(target, true)),
        }
        instructions.push(W::local_set(&value));

        for (index, operation) in optional.chain().iter().enumerate() {
            let mut step = Vec::new();
            match operation.kind() {
                OptionalOperationKind::SimplePropertyAccess { field } => {
                    step.extend([W::local_get(&value), W::local_tee(&receiver)]);
                    if deleting && index + 1 == optional.chain().len() {
                        match field {
                            PropertyAccessField::Const(symbol) => {
                                let name = self.interner.resolve_expect(*symbol).to_string();
                                let (offset, length) = self.insert_data_string(&name);
                                step.extend([self.module.data_address(offset), W::i32_const(length), W::call("$new_static_string")]);
                            }
                            PropertyAccessField::Expr(key) => step.extend(self.translate_expression(key, true)),
                        }
                        step.push(W::call("$fs_delete_property_value"));
                    } else {
                        match field {
                            PropertyAccessField::Const(symbol) => {
                                let offset = self.add_symbol(*symbol);
                                step.extend([self.module.data_address(offset), W::call("$fs_get_call_property")]);
                            }
                            PropertyAccessField::Expr(key) => {
                                step.extend(self.translate_expression(key, true));
                                step.push(W::call("$fs_get_computed_call_property"));
                            }
                        }
                    }
                    step.push(W::local_set(&value));
                }
                OptionalOperationKind::Call { args } => {
                    let arguments = self.current_function().add_local("$optional_args", WasmType::Ref("$JSArgs".into(), Nullable::True));
                    let argument = self.current_function().add_local("$optional_arg", WasmType::Anyref);
                    let has_spread = args.iter().any(|expression| matches!(expression, Expression::Spread(_)));
                    if has_spread {
                        step.extend(self.translate_spread_arguments(args, &arguments));
                    } else {
                        step.extend([W::ref_null_any(), W::i32_const(args.len() as i32), W::array_new("$JSArgs"), W::local_set(&arguments)]);
                        for (index, expression) in args.iter().enumerate() {
                            step.extend(self.translate_expression(expression, true));
                            step.extend([
                                W::local_set(&argument), W::local_get(&arguments), W::ref_cast(WasmType::r#ref("$JSArgs")),
                                W::i32_const(index as i32), W::local_get(&argument), W::array_set("$JSArgs"),
                            ]);
                        }
                    }
                    let call = vec![
                        W::local_get(&value), W::local_get(&receiver), W::local_get(&arguments),
                        W::ref_cast(WasmType::r#ref("$JSArgs")), W::ref_null_any(), W::call("$call_function"), W::local_set(&value),
                    ];
                    if has_spread {
                        let exception = self.current_function().add_local("$optional_spread_exception", WasmType::Anyref);
                        let mut cleanup_on_throw = vec![W::local_set(&exception)];
                        cleanup_on_throw.extend([
                            W::ref_null(WasmType::ref_null("$JSArgs")),
                            W::local_set(&arguments),
                            W::ref_null_any(),
                            W::local_set(&receiver),
                            W::local_get(&exception),
                            W::ref_null_any(),
                            W::local_set(&exception),
                            W::throw("$JSException"),
                        ]);
                        step.push(W::r#try(call, vec![("$JSException".into(), cleanup_on_throw)], None));
                    } else {
                        step.extend(call);
                    }
                    step.extend([
                        W::ref_null(WasmType::ref_null("$JSArgs")), W::local_set(&arguments),
                        W::ref_null_any(), W::local_set(&argument),
                        W::ref_null_any(), W::local_set(&receiver),
                    ]);
                }
                OptionalOperationKind::PrivatePropertyAccess { field } => {
                    let (depth, slot) = self
                        .resolve_private_name(field.description())
                        .expect("private access has a lexically validated declaration");
                    step.extend([W::local_get(&value), W::local_tee(&receiver)]);
                    step.extend(self.private_environment_instructions(depth));
                    step.extend([W::i32_const(slot), W::call("$fs_get_private_field"), W::local_set(&value)]);
                }
            }
            if operation.shorted() {
                let short_value = if deleting { vec![W::i32_const(1), W::ref_i31()] } else { vec![W::ref_null_any()] };
                let short = vec![W::i32_const(1), W::local_set(&done), ..short_value, W::local_set(&value), W::ref_null_any(), W::local_set(&receiver)];
                step = vec![W::local_get(&value), W::call("$is_null_or_undefined"), W::r#if(short, Some(step))];
            }
            instructions.extend([W::local_get(&done), W::I32Eqz, W::r#if(step, None)]);
        }
        if deleting && !matches!(optional.chain().last().map(|op| op.kind()), Some(OptionalOperationKind::SimplePropertyAccess { .. })) {
            instructions.extend([W::i32_const(1), W::ref_i31(), W::local_set(&value)]);
        }
        if let Some(output) = receiver_out { instructions.extend([W::local_get(&receiver), W::local_set(output)]); }
        instructions.push(W::local_get(&value));
        // Keep only the expression result live on the operand stack; otherwise
        // temporaries can retain receivers and returned objects until function exit.
        instructions.extend([W::ref_null_any(), W::local_set(&value), W::ref_null_any(), W::local_set(&receiver)]);
        instructions
    }

    /// The class scope binds the class name for its heritage, computed keys
    /// and elements.
    fn translate_class(
        &mut self,
        source: Option<boa_ast::Span>,
        name: Option<Identifier>,
        super_ref: Option<&Expression>,
        constructor: Option<&FunctionExpression>,
        elements: &[ClassElement],
        will_use_return: bool,
        inferred_name: Option<&str>,
        inferred_name_local: Option<&str>,
    ) -> InstructionsList {
        self.push_lexical_shadows(name);
        let result = self.translate_class_in_scope(
            source, name, super_ref, constructor, elements, will_use_return, inferred_name, inferred_name_local,
        );
        self.pop_lexical_renames();
        result
    }

    fn translate_class_in_scope(
        &mut self,
        source: Option<boa_ast::Span>,
        name: Option<Identifier>,
        super_ref: Option<&Expression>,
        constructor: Option<&FunctionExpression>,
        elements: &[ClassElement],
        will_use_return: bool,
        inferred_name: Option<&str>,
        inferred_name_local: Option<&str>,
    ) -> InstructionsList {
        // Class definitions, including constructors and methods, are strict
        // code regardless of the surrounding script's strictness.
        let enclosing_strict = self.strict;
        self.strict = true;
        let mut private_environment: Vec<(Sym, i32, i32, i32)> = Vec::new();
        let mut instance_private_slot_count = 0;
        let mut static_private_slot_count = 0;
        for element in elements {
            let declaration = match element {
                ClassElement::PrivateFieldDefinition(field) => Some((
                    field.name().description(),
                    PRIVATE_INSTANCE_FIELD,
                )),
                ClassElement::PrivateStaticFieldDefinition(name, _) => {
                    Some((name.description(), PRIVATE_STATIC_FIELD))
                }
                ClassElement::MethodDefinition(method) => {
                    if let boa_ast::function::ClassElementName::PrivateName(name) = method.name() {
                        let kind = match method.kind() {
                            boa_ast::property::MethodDefinitionKind::Get
                            | boa_ast::property::MethodDefinitionKind::Set => {
                                if method.is_static() { PRIVATE_STATIC_ACCESSOR } else { PRIVATE_INSTANCE_ACCESSOR }
                            }
                            _ => if method.is_static() { PRIVATE_STATIC_METHOD } else { PRIVATE_INSTANCE_METHOD },
                        };
                        Some((name.description(), kind))
                    } else {
                        None
                    }
                }
                _ => None,
            };
            if let Some((name, kind)) = declaration {
                if let Some((_, _, existing_kind, _)) = private_environment.iter().find(|(known, _, _, _)| *known == name) {
                    debug_assert_eq!(*existing_kind, kind, "private accessor pair must share one descriptor");
                } else {
                    let is_static = matches!(kind, PRIVATE_STATIC_FIELD | PRIVATE_STATIC_METHOD | PRIVATE_STATIC_ACCESSOR);
                    let storage_slot = if is_static {
                        let slot = static_private_slot_count;
                        static_private_slot_count += 1;
                        slot
                    } else {
                        let slot = instance_private_slot_count;
                        instance_private_slot_count += 1;
                        slot
                    };
                    private_environment.push((name, private_environment.len() as i32, kind, storage_slot));
                }
            }
        }
        let private_descriptor_count = private_environment.len() as i32;
        let has_private_elements = private_descriptor_count != 0;
        let private_descriptor_layout = private_environment.clone();
        self.private_name_environments.push(private_environment);
        let has_computed_instance_field = elements.iter().any(|element| {
            matches!(
            element,
            boa_ast::function::ClassElement::FieldDefinition(field)
                if matches!(field.name(), PropertyName::Computed(_))
            )
        });
        let class_field_scope = has_computed_instance_field.then(|| {
            self.current_function().add_local(
            "$class-field-scope",
            WasmType::Ref("$Scope".into(), Nullable::False),
            )
        });
        let class_name_binding = name.as_ref().map(|name| self.add_identifier(name));
        let constructor_first = self.translated_functions.len();
        let constructor_stub_first = self.lazy_stubs.len();
        let (mut constructor_instructions, constructor_function_name) =
            if let Some(constructor) = constructor {
                self.pending_derived_constructor = super_ref.is_some();
                self.pending_derived_super_cell =
                    super_ref.is_some() && constructor_calls_super_from_arrow(constructor);
                self.set_pending_body_scope(constructor.parameters(), constructor.scopes());
                // A class constructor reports the text of the whole class.
                self.source_override = source;
                let mut function_instructions = self.translate_function_generic(
                    name,
                    constructor.parameters(),
                    constructor.body(),
                    false,
                );

            // Deferred constructors may emit native creation helpers after
            // their stub. The first translated function is the constructor;
            // the last function inserted into the module can be a helper.
            // A class constructor is construct-only. Insert the check into the
            // generated body before scope setup and parameter initialization;
            // the closure-creation instructions below do not execute it.
            let function_name = self.translated_functions[constructor_first].clone();
            self.insert_class_constructor_check(&function_name);
            if super_ref.is_none() {
                let function = self.module.get_function_mut(&function_name).unwrap();
                let mut body = function.body.borrow_mut();
                let at = body.iter().position(|w| matches!(w, W::If { .. })).expect("constructor check") + 1;
                body.insert(at, W::call("$fs_base_field_init_marker"));
            }
            if let Some(scope) = &class_field_scope {
                function_instructions[0] = W::local_get(scope);
            }
            (function_instructions, function_name)
        } else {
            self.source_override = source;
            let mut function_instructions = self.translate_function_generic(
                name,
                &FormalParameterList::default(),
                &FunctionBody::default(),
                false,
            );
                let function_name = self.translated_functions[constructor_first].clone();
                if self.tier0_template_context.is_some_and(|(_, base)| base.is_none()) {
                    self.tier0_implicit_constructors.push(function_name.clone());
                }
                self.insert_class_constructor_check(&function_name);
            if super_ref.is_none() {
                let function = self.module.get_function_mut(&function_name).unwrap();
                let mut body = function.body.borrow_mut();
                let at = body.iter().position(|w| matches!(w, W::If { .. })).expect("constructor check") + 1;
                body.insert(at, W::call("$fs_base_field_init_marker"));
            }
            if let Some(scope) = &class_field_scope {
                function_instructions[0] = W::local_get(scope);
            }
                (function_instructions, function_name)
        };

        if let Some(scope) = &class_field_scope {
            let mut setup = vec![
                W::local_get("$scope"),
                W::call("$new_scope"),
                W::local_set(scope),
            ];
            setup.append(&mut constructor_instructions);
            constructor_instructions = setup;
        }

        // Initializers are class code, outside the constructor's parameter and
        // var environment. Keep one borrowed-frame helper per source constructor,
        // and share its code through the immutable bytecode descriptor on tier-up.
        let deferred_constructor = self.lazy_stubs.get(constructor_stub_first).filter(|stub| stub.function == constructor_function_name && stub.initializers).map(|stub| stub.candidate);
        let field_function_name = if deferred_constructor.is_some() {
            let helper = self.gen_function_name(Some("tier0_fields".into()));
            let mut function = WatFunction::new(helper.clone());
            function.add_param("$parentScope", &WasmType::r#ref("$Scope"));
            function.add_param("$this", &WasmType::Anyref);
            function.add_param("$arguments", &WasmType::r#ref("$JSArgs"));
            function.add_param("$meta", &WasmType::Anyref);
            function.add_local_exact("$scope", WasmType::r#ref("$Scope"));
            function.add_result(WasmType::Anyref);
            // Borrowed-frame ABI: never build a scalar adapter that consults
            // current_function, which still names the running constructor.
            function.add_instruction(W::Identifier("local.get $arguments drop".into()));
            self.module.add_function(function);
            helper
        } else { constructor_function_name.clone() };

        use boa_ast::function::ClassElement;

        let mut additional_constructor_instructions = vec![];
        let mut static_initialization_instructions = vec![];

        // A derived class with no explicit constructor gets the specification's
        // forwarding constructor. Reuse the incoming argument array and
        // FunctionMetadata so the original new.target survives each level of
        // a derived chain without allocating another metadata object. The
        // current constructor's own [[Prototype]] is the immediate superclass;
        // new.target would select the wrong base after the first default
        // constructor in a multi-level chain.
        if constructor.is_none() && super_ref.is_some() {
            let super_constructor_local = self
                .module
                .get_function_mut(&constructor_function_name)
                .unwrap()
                .add_local(
                    "$super_constructor",
                    WasmType::Ref("$Function".into(), Nullable::False),
                );
            additional_constructor_instructions.extend([
                W::local_get("$meta"),
                W::call("$fs_current_constructor"),
                W::call("$get_own_prototype"),
                W::call("$fs_require_constructor"),
                W::local_set(&super_constructor_local),
                W::local_get("$this"),
                W::local_get("$new_target"),
                W::local_get(&super_constructor_local),
                W::call("$fs_prepare_derived_super_receiver"),
                W::local_set("$this"),
                W::local_get("$meta"),
                W::local_get(&super_constructor_local),
                W::local_get("$this"),
                W::local_get("$arguments"),
                W::call("$fs_call_super"),
                W::local_get("$this"),
                W::call("$fs_super_constructor_result"),
                W::local_set("$this"),
            ]);
        }

        // Private methods and accessors brand every instance before the first
        // field initializer. Keep these entries in the hidden brand store;
        // none are installed on the receiver or prototype as public keys.
        for (_, slot, kind, _) in &private_descriptor_layout {
            if *kind == PRIVATE_INSTANCE_METHOD || *kind == PRIVATE_INSTANCE_ACCESSOR {
                additional_constructor_instructions.push(W::local_get("$this"));
                additional_constructor_instructions.extend([W::local_get("$parentScope"), W::i32_const(0), W::call("$fs_private_environment_at")]);
                additional_constructor_instructions.extend([
                    W::i32_const(*slot),
                    W::call("$fs_brand_private_element"),
                ]);
            }
        }

        let constructor_local = self.current_function().add_local(
            "$constructor",
            WasmType::Ref("$Function".into(), Nullable::True),
        );
        let super_prototype_local = self
            .current_function()
            .add_local("$super-prototype", WasmType::Anyref);
        let super_instance_prototype_local = self
            .current_function()
            .add_local("$super-instance-prototype", WasmType::Anyref);
        let prototype_local = self
            .current_function()
            .add_local("$prototype", WasmType::Anyref);

        let mark_derived_constructor = if super_ref.is_some() {
            vec![
                W::local_get(&constructor_local),
                W::ref_cast(WasmType::r#ref("$Function")),
                W::call("$fs_mark_derived_class_constructor"),
            ]
        } else {
            Vec::new()
        };
        constructor_instructions.append(&mut vec![
            W::local_tee(&constructor_local),
            ..mark_derived_constructor,
            W::ref_cast(WasmType::r#ref("$Function")),
            W::i32_const(self.insert_data_string("prototype").0),
            W::call("$get_property_value"),
            W::local_set(&prototype_local),
            // W::I32Const(self.insert_data_string("constructor").0),
            // W::local_get(&constructor_local),
            // W::call("$set_property_value"),
        ]);

        if let Some(super_expr) = super_ref {
            // Private names declared by this class are not in scope in its
            // heritage expression. Lower it against the enclosing class
            // environment, then restore this class's frame for its body.
            let class_private_names = self.private_name_environments.pop();
            let superclass_instructions = self.translate_expression(super_expr, true);
            if let Some(class_private_names) = class_private_names {
                self.private_name_environments.push(class_private_names);
            }

            constructor_instructions.append(&mut vec![
                W::local_get(&constructor_local),
                W::I32Const(self.insert_data_string("prototype").0),
                ..superclass_instructions,
                W::local_tee(&super_prototype_local),
                W::call("$is_null"),
                W::r#if(
                    vec![
                        W::i32_const(2),
                        W::ref_i31(),
                        W::local_set(&super_instance_prototype_local),
                    ],
                    Some(vec![
                        // ClassDefinitionEvaluation: IsConstructor(superclass)
                        // is checked before its "prototype" property is read.
                        W::local_get(&super_prototype_local),
                        W::call("$fs_require_constructor"),
                        W::Drop,
                        W::local_get(&super_prototype_local),
                        W::call("$fs_check_superclass"),
                        W::local_get(&super_prototype_local),
                        W::I32Const(self.insert_data_string("prototype").0),
                        W::call("$get_property_value"),
                        W::local_tee(&super_instance_prototype_local),
                        W::call("$fs_check_superclass_prototype"),
                    ]),
                ),
                W::local_get(&super_instance_prototype_local),
                W::call("$Object_create_simple"),
                // this is our new prototype
                W::local_tee(&prototype_local),
                W::call("$set_property_value"),
                // Subclass.prototype.constructor = Subclass
                W::local_get(&constructor_local),
                W::I32Const(self.insert_data_string("prototype").0),
                W::call("$get_property_value"),
                W::local_get(&constructor_local),
                W::call("$fs_define_class_constructor_link"),
                W::local_get(&constructor_local),
                W::local_get(&super_prototype_local),
                W::call("$fs_set_class_heritage_prototype"),
            ]);
        }
        // MakeConstructor: a class's "prototype" is non-writable, non-enumerable
        // and non-configurable. Set after the heritage prototype is installed.
        constructor_instructions.extend([
            W::local_get(&constructor_local),
            W::call("$fs_class_prototype_readonly"),
        ]);

        if has_private_elements {
            constructor_instructions.extend([
                W::local_get("$scope"),
                W::i32_const(private_descriptor_count),
                W::i32_const(instance_private_slot_count),
                W::i32_const(static_private_slot_count),
                W::call("$fs_install_private_environment"),
            ]);
            for (_, slot, kind, storage_slot) in &private_descriptor_layout {
                constructor_instructions.extend(self.private_environment_instructions(0));
                constructor_instructions.extend([
                    W::i32_const(*slot),
                    W::i32_const(*kind),
                    W::i32_const(*storage_slot),
                    W::call("$fs_configure_private_descriptor"),
                ]);
            }
        }

        // The class constructor's home object is its instance prototype. This
        // also gives instance field initializers the correct lexical `super`
        // base when they execute during construction.
        constructor_instructions.extend([
            W::local_get(&constructor_local),
            W::ref_cast(WasmType::r#ref("$Function")),
            W::local_get(&prototype_local),
            W::call("$fs_set_function_home_object"),
            W::drop(),
        ]);

        // NamedEvaluation of a class expression must set the constructor name
        // before static field initializers observe `this.name`. Static fields
        // run later in this same instruction stream and may redefine it.
        let class_function_name = inferred_name.map(str::to_owned).or_else(|| {
            name.as_ref()
                .map(|identifier| self.interner.resolve_expect(identifier.sym()).to_string())
        });
        if let Some(class_function_name) = class_function_name {
            let (offset, length) = self.insert_data_string(&class_function_name);
            constructor_instructions.extend([
                W::local_get(&constructor_local),
                self.module.data_address(offset),
                W::i32_const(length),
                W::call("$new_static_string"),
                W::call("$fs_set_function_name"),
                W::drop(),
            ]);
        } else if let Some(inferred_name_local) = inferred_name_local {
            constructor_instructions.extend([
                W::local_get(&constructor_local),
                // The local is nullable because class construction is staged,
                // but by this point it has been populated by the constructor
                // creation expression above.
                W::ref_cast(WasmType::r#ref("$Function")),
                W::local_get(inferred_name_local),
                W::i32_const(0),
                W::call("$fs_literal_function_name"),
            ]);
        }

        for (element_index, element) in elements.iter().enumerate() {
            match element {
                ClassElement::MethodDefinition(class_method_definition) => {
                    let target_instruction = if class_method_definition.is_static() {
                        W::local_get(&constructor_local)
                    } else {
                        W::local_get(&prototype_local)
                    };

                    self.set_pending_body_scope(class_method_definition.parameters(), class_method_definition.scopes());
                    let function_instructions = match class_method_definition.kind() {
                        boa_ast::property::MethodDefinitionKind::Get => self
                            .translate_get_function(
                                None,
                                class_method_definition.parameters(),
                                class_method_definition.body(),
                            ),
                        boa_ast::property::MethodDefinitionKind::Set => self
                            .translate_set_function(
                                None,
                                class_method_definition.parameters(),
                                class_method_definition.body(),
                            ),
                        boa_ast::property::MethodDefinitionKind::Ordinary => self
                            .translate_method_function(
                                None,
                                class_method_definition.parameters(),
                                class_method_definition.body(),
                            ),
                        boa_ast::property::MethodDefinitionKind::Generator => self
                            .translate_generator_function(
                                None,
                                class_method_definition.parameters(),
                                class_method_definition.body(),
                            ),
                        boa_ast::property::MethodDefinitionKind::AsyncGenerator => self
                            .translate_async_generator_function(
                                None,
                                class_method_definition.parameters(),
                                class_method_definition.body(),
                            ),
                        boa_ast::property::MethodDefinitionKind::Async => self
                            .translate_async_function(
                                None,
                                class_method_definition.parameters(),
                                class_method_definition.body(),
                                true,
                            ),
                    };

                    use boa_ast::function::ClassElementName;
                    let mut instructions = match class_method_definition.name() {
                        ClassElementName::PropertyName(property_name) => match property_name {
                            PropertyName::Literal(sym) => {
                                let offset = self.add_symbol(sym.to_owned());

                                match class_method_definition.kind() {
                                    boa_ast::property::MethodDefinitionKind::Get => vec![
                                        target_instruction.clone(),
                                        self.module.data_address(offset),
                                        ..function_instructions,
                                        W::i32_const(0),
                                        W::call("$fs_define_class_accessor_named"),
                                    ],
                                    boa_ast::property::MethodDefinitionKind::Set => vec![
                                        target_instruction.clone(),
                                        self.module.data_address(offset),
                                        ..function_instructions,
                                        W::i32_const(1),
                                        W::call("$fs_define_class_accessor_named"),
                                    ],
                                    _ => vec![
                                    target_instruction,
                                        self.module.data_address(offset),
                                    ..function_instructions,
                                        W::call("$fs_define_class_method_named"),
                                    ],
                                }
                            }
                            PropertyName::Computed(expression) => {
                                let mut result = vec![
                                    target_instruction,
                                    ..self.translate_expression(expression, true),
                                    W::call("$ToPropertyKey"),
                                    ..function_instructions,
                                ];
                                match class_method_definition.kind() {
                                    boa_ast::property::MethodDefinitionKind::Get => result.extend([
                                        W::i32_const(0), W::call("$fs_define_class_accessor"),
                                    ]),
                                    boa_ast::property::MethodDefinitionKind::Set => result.extend([
                                        W::i32_const(1), W::call("$fs_define_class_accessor"),
                                    ]),
                                    _ => result.push(W::call("$fs_define_class_method")),
                            }
                                result
                            }
                        },
                        ClassElementName::PrivateName(private_name) => {
                            let (depth, slot) = self
                                .resolve_private_name(private_name.description())
                                .expect("private method declaration is in the current class environment");
                            let name_offset = self.add_symbol(private_name.description());
                            let target = self.current_function().add_local("$private_method_home", WasmType::Anyref);
                            let call_kind = match class_method_definition.kind() {
                                boa_ast::property::MethodDefinitionKind::Get => 1,
                                boa_ast::property::MethodDefinitionKind::Set => 2,
                                _ => 0,
                            };
                            let mut private_method = vec![target_instruction, W::local_tee(&target)];
                            private_method.extend(self.private_environment_instructions(depth));
                            private_method.push(W::i32_const(slot));
                            private_method.extend(function_instructions);
                            private_method.extend([
                                W::i32_const(call_kind), self.module.data_address(name_offset),
                                W::call("$fs_define_private_callable"),
                            ]);
                            private_method
                        }
                    };

                    constructor_instructions.append(&mut instructions);
                }
                ClassElement::FieldDefinition(class_field_definition) => {
                    let assign = if let Some(expr) = class_field_definition.field() {
                        let enclosing = std::mem::replace(&mut self.in_field_initializer, true);
                        let assign = self.translate_expression_in_function(&field_function_name, expr);
                        self.in_field_initializer = enclosing;
                        assign
                    } else {
                        vec![W::ref_null_any()]
                    };
                    let assign = [assign, self.field_initializer_naming(
                        class_field_definition.field(),
                        match class_field_definition.name() {
                            PropertyName::Literal(sym) => Some(self.interner.resolve_expect(*sym).to_string()),
                            PropertyName::Computed(_) => None,
                        },
                    )].concat();

                    match class_field_definition.name() {
                        PropertyName::Literal(sym) => {
                            let offset = self.add_symbol(sym.to_owned());
                            // CreateDataPropertyOrThrow: the field is defined on
                            // the instance, so an inherited setter does not run.
                            let mut instructions = vec![
                                W::local_get("$this"),
                                self.module.data_address(offset),
                                ..assign,
                                W::call("$fs_define_field"),
                            ];

                            additional_constructor_instructions.append(&mut instructions);
                        }
                        PropertyName::Computed(expr) => {
                            let scope = class_field_scope
                                .as_ref()
                                .expect("computed instance field has a field scope");
                            let hidden_name = format!(
                                "$__fs_class_field_{}_{}",
                                constructor_function_name, element_index
                            );
                            // This key is private to the captured field scope. It is
                            // never a source identifier or a JavaScript property name,
                            // so it must not enter the canonical name directory (a
                            // user map may already contain the same debug spelling).
                            let name_offset = self.module.add_raw_data(
                                hidden_name.encode_utf16().flat_map(u16::to_le_bytes).collect()
                            ) as i32;
                            // Computed field names run once during class
                            // definition. Store the ToPropertyKey result in a
                            // per-class scope captured by the constructor.
                            constructor_instructions.extend(vec![
                                W::local_get(scope),
                                self.module.data_address(name_offset),
                                ..self.translate_expression(expr, true),
                                W::call("$ToPropertyKey"),
                                W::i32_const(VarType::Const.to_i32()),
                                W::call("$declare_variable"),
                            ]);

                            let mut instructions = vec![
                                W::local_get("$this"),
                                W::local_get("$parentScope"),
                                self.module.data_address(name_offset),
                                W::call("$get_variable"),
                                ..assign,
                                W::call("$fs_define_class_field"),
                            ];
                            additional_constructor_instructions.append(&mut instructions);
                        }
                    }
                }
                ClassElement::PrivateFieldDefinition(private_field_definition) => {
                    let assign = if let Some(expr) = private_field_definition.field() {
                        let enclosing = std::mem::replace(&mut self.in_field_initializer, true);
                        let assign = self.translate_expression_in_function(&field_function_name, expr);
                        self.in_field_initializer = enclosing;
                        assign
                    } else {
                        vec![W::ref_null_any()]
                    };
                    let private_text = format!("#{}", self.interner.resolve_expect(private_field_definition.name().description()));
                    let assign = [assign, self.field_initializer_naming(
                        private_field_definition.field(),
                        Some(private_text),
                    )].concat();

                    let (depth, slot) = self
                        .resolve_private_name(private_field_definition.name().description())
                        .expect("private field declaration is in the current class environment");
                    let mut instructions = vec![
                        W::local_get("$this"),
                        W::local_get("$parentScope"), W::i32_const(depth), W::call("$fs_private_environment_at"),
                        W::i32_const(slot),
                        ..assign,
                        W::call("$fs_define_private_field"),
                    ];

                    additional_constructor_instructions.append(&mut instructions);
                }
                ClassElement::StaticFieldDefinition(class_field_definition) => {
                    let original_this = self
                        .current_function()
                        .add_local("$original-static-this", WasmType::Anyref);
                    let field_value = self
                        .current_function()
                        .add_local("$static-field-value", WasmType::Anyref);
                    if self.current_function().name == "init"
                        && !self.current_function().locals.contains_key(tarnik_ast::NameText::new("$this"))
                    {
                        self.current_function()
                            .add_local_exact("$this", WasmType::Anyref);
                    }
                    let assign = if let Some(expr) = class_field_definition.field() {
                        self.translate_static_initialization_expression(expr)
                    } else {
                        vec![W::ref_null_any()]
                    };
                    // Evaluate the initializer before pushing any operand of the
                    // defining call: its protected region may be split at a
                    // suspension point, which does not preserve the operand stack.
                    let assign = [assign, self.field_initializer_naming(
                        class_field_definition.field(),
                        match class_field_definition.name() {
                            PropertyName::Literal(sym) => Some(self.interner.resolve_expect(*sym).to_string()),
                            PropertyName::Computed(_) => None,
                        },
                    )].concat();
                    let assign = vec![
                        W::local_get("$this"),
                        W::local_set(&original_this),
                        W::local_get(&constructor_local),
                        W::local_set("$this"),
                        ..finally::lower(
                            self.current_function(),
                            vec![..assign, W::local_set(&field_value)],
                            vec![W::local_get(&original_this), W::local_set("$this")],
                        ),
                    ];

                    let computed_key = match class_field_definition.name() {
                        PropertyName::Computed(expr) => {
                            let key = self
                                .current_function()
                                .add_local("$static-field-key", WasmType::Anyref);
                            constructor_instructions.extend(vec![
                                ..self.translate_expression(expr, true),
                                W::call("$ToPropertyKey"),
                                W::local_set(&key),
                            ]);
                            Some(key)
                        }
                        _ => None,
                    };

                    let mut instructions = match class_field_definition.name() {
                        PropertyName::Literal(sym) => {
                            let offset = self.add_symbol(sym.to_owned());
                            vec![
                                ..assign,
                                W::local_get(&constructor_local),
                                W::ref_cast(WasmType::r#ref("$Function")),
                                self.module.data_address(offset),
                                W::local_get(&field_value),
                                W::call("$fs_define_class_static_field"),
                            ]
                        }
                        PropertyName::Computed(_) => {
                            let key = computed_key.as_ref().expect("computed static field key");
                            finally::lower(
                                self.current_function(),
                                vec![
                                    ..assign,
                                    W::local_get(&constructor_local),
                                    W::ref_cast(WasmType::r#ref("$Function")),
                                    W::local_get(key),
                                    W::local_get(&field_value),
                                    W::call("$fs_define_class_static_field_str"),
                                ],
                                vec![W::ref_null_any(), W::local_set(key)],
                            )
                        }
                    };

                    static_initialization_instructions.append(&mut instructions);
                }
                ClassElement::PrivateStaticFieldDefinition(private_name, expression) => {
                    let original_this = self
                        .current_function()
                        .add_local("$original-private-static-this", WasmType::Anyref);
                    let field_value = self
                        .current_function()
                        .add_local("$private-static-field-value", WasmType::Anyref);
                    if self.current_function().name == "init"
                        && !self.current_function().locals.contains_key(tarnik_ast::NameText::new("$this"))
                    {
                        self.current_function()
                            .add_local_exact("$this", WasmType::Anyref);
                    }
                    let assign = if let Some(expr) = expression {
                        self.translate_static_initialization_expression(expr)
                    } else {
                        vec![W::ref_null_any()]
                    };
                    let private_text = format!("#{}", self.interner.resolve_expect(private_name.description()));
                    let assign = [assign, self.field_initializer_naming(expression.as_ref(), Some(private_text))].concat();
                    let assign = vec![
                        W::local_get("$this"),
                        W::local_set(&original_this),
                        W::local_get(&constructor_local),
                        W::local_set("$this"),
                        ..finally::lower(
                            self.current_function(),
                            vec![..assign, W::local_set(&field_value)],
                            vec![W::local_get(&original_this), W::local_set("$this")],
                        ),
                    ];

                    let (_, slot) = self
                        .resolve_private_name(private_name.description())
                        .expect("private static field declaration is in the current class environment");
                    let mut instructions = vec![
                        ..assign,
                        W::local_get(&constructor_local),
                        W::ref_cast(WasmType::r#ref("$Function")),
                        ..self.private_environment_instructions(0),
                        W::i32_const(slot),
                        W::local_get(&field_value),
                        W::call("$fs_define_private_field"),
                    ];

                    static_initialization_instructions.append(&mut instructions);
                }
                ClassElement::StaticBlock(static_block_body) => {
                    let original_this = self
                        .current_function()
                        .add_local("$original-this", WasmType::Anyref);
                    let original_scope = self
                        .current_function()
                        .add_local("$original-scope", WasmType::r#ref("$Scope"));
                    if self.current_function().name == "init"
                        && !self.current_function().locals.contains_key(tarnik_ast::NameText::new("$this"))
                    {
                        self.current_function()
                            .add_local_exact("$this", WasmType::Anyref);
                    }

                    let previous_static_initialization = self.in_static_initialization;
                    let previous_static_frame = self.static_initialization_frame;
                    self.in_static_initialization = true;
                    self.static_initialization_frame = self.function_stack.len();
                    // A static block is a function boundary translated inline:
                    // its declarations keep their environment and shadow
                    // renamed outer bindings.
                    self.enter_lexical_function(false);
                    self.derived_constructor_frames.push(false);
                    self.derived_lexical_context_frames.push(false);
                    self.derived_super_cell_frames.push(false);
                    let mut statements = vec![];
                    for stmt in static_block_body.statements().statements() {
                        statements.append(&mut self.translate_statement_list_item(stmt));
                    }
                    self.derived_super_cell_frames.pop();
                    self.derived_lexical_context_frames.pop();
                    self.derived_constructor_frames.pop();
                    self.exit_lexical_function();
                    self.in_static_initialization = previous_static_initialization;
                    self.static_initialization_frame = previous_static_frame;

                    let statements = finally::lower(
                        self.current_function(),
                        statements,
                        vec![
                            W::local_get(&original_this),
                            W::local_set("$this"),
                            W::local_get(&original_scope),
                            W::local_set("$scope"),
                        ],
                    );

                    // The statements form their own var scope (see the
                    // hoisting transformer's static block boundary).
                    static_initialization_instructions.append(&mut vec![
                        W::local_get("$scope"),
                        W::local_tee(&original_scope),
                        W::call("$new_scope"),
                        W::local_set("$scope"),
                        W::local_get("$this"),
                        W::local_set(&original_this),
                        W::local_get(&constructor_local),
                        W::local_set("$this"),
                        W::block("$fs_static_block_boundary", Signature::default(), statements),
                    ]);
                }
            }
        }

        if let Some(owner) = deferred_constructor {
            assert!(!additional_constructor_instructions.is_empty());
            {
                let function = self.module.get_function_mut(&field_function_name).unwrap();
                if rebind_field_scope(&mut additional_constructor_instructions, "$scope") {
                    function.add_instructions(vec![W::local_get("$parentScope"), W::call("$new_scope"), W::local_set("$scope")]);
                } else {
                    function.locals.shift_remove(tarnik_ast::NameText::new("$scope"));
                }
                // Keep the existing leading-literal shape installation pass
                // on this shared native hook, including after promotion.
                function.add_instruction(W::call("$arguments_declared"));
                function.add_instructions(std::mem::take(&mut additional_constructor_instructions));
                function.add_instruction(W::ref_null_any());
                // A compiler-only capture edge: the existing binding fixed
                // point must keep the helper's outer references (including
                // its children's free names) in the class-side environment.
                // Shared stubs disappear after analysis; generic stubs keep
                // only a ref.func/drop that native compilation eliminates.
                self.module.get_function_mut(&constructor_function_name).unwrap().body.borrow_mut().splice(0..0, [W::ref_func(format!("${field_function_name}")), W::Drop]);
                self.translated_functions.push(field_function_name.clone());
                self.source_table.record_derived_function(&constructor_function_name, &field_function_name);
                self.tier0_creators.push(lazy::Tier0Creator { owner, start: 0, end: 0, helper: field_function_name, child: String::new(), private_name: None, declaration: None, island: Some((lazy::TIER0_FIELD_INITIALIZER, 0)), derived_context: false });
            }
        }

        if deferred_constructor.is_none() && !additional_constructor_instructions.is_empty() {
            let function = self.module.get_function_mut(&constructor_function_name).unwrap();
            let scope = function.add_local("$field_scope", WasmType::r#ref("$Scope"));
            if rebind_field_scope(&mut additional_constructor_instructions, &scope) {
                additional_constructor_instructions.splice(0..0, [W::local_get("$parentScope"), W::call("$new_scope"), W::local_set(&scope)]);
            }
        }

        if self.with_depth > 0 && !additional_constructor_instructions.is_empty() {
            additional_constructor_instructions = vec![W::block("$fs_field_initializer_boundary", Signature::default(), additional_constructor_instructions)];
        }

        if constructor.is_some() && super_ref.is_some() {
            let constructor_function = self
                .module
                .get_function_mut(&constructor_function_name)
                .unwrap();
            let mut body = constructor_function.body.borrow_mut();
            expand_derived_field_markers(&mut body, &additional_constructor_instructions);
            additional_constructor_instructions.clear();
        }

        {
            let constructor_function = self
                .module
                .get_function_mut(&constructor_function_name)
                .unwrap();
            if constructor.is_none() && super_ref.is_some() {
                additional_constructor_instructions.extend([
                    W::local_get("$this"),
                    W::Return,
                ]);
            }
            // Field initializers use the class-side lexical environment.
            // Base-class fields precede parameter binding and the body;
            // default derived constructors first forward through super(), then
            // initialize their own fields before returning.
            let mut body = constructor_function.body.borrow_mut();
            let prologue_end = if super_ref.is_none() {
                let at = body.iter().position(|w| *w == W::call("$fs_base_field_init_marker")).expect("base field marker");
                body.remove(at);
                at
            } else {
                body.iter().position(|w| *w == W::call("$arguments_declared")).expect("constructor function prologue marker") + 1
            };
            body.splice(
                prologue_end..prologue_end,
                additional_constructor_instructions,
            );
        }
        if self.with_depth > 0 {
            // Field initializers joined the constructor after it was finished.
            object_environments::rewrite(&mut self.module, &constructor_function_name, true);
        }

        if let Some(name_offset) = class_name_binding {
            // A named class expression has a private immutable name binding.
            // Initialize it after creating the constructor/methods but before
            // evaluating any static field or block initializer.
            constructor_instructions.extend([
                W::local_get("$scope"),
                self.module.data_address(name_offset),
                W::local_get(&constructor_local),
                W::ref_cast(WasmType::r#ref("$Function")),
                W::i32_const(VarType::Const.to_i32()),
                W::call("$declare_variable"),
            ]);
        }

        if !static_initialization_instructions.is_empty() {
            let previous_home_object = self
                .current_function()
                .add_local("$previous_class_home_object", WasmType::Anyref);
            let cleanup = vec![
                W::local_get(&previous_home_object),
                W::global_set("$current_home_object"),
            ];
            let initialization = vec![
                W::global_get("$current_home_object"),
                W::local_set(&previous_home_object),
                W::local_get(&constructor_local),
                W::global_set("$current_home_object"),
                ..static_initialization_instructions,
            ];
            constructor_instructions.extend(finally::lower(
                self.current_function(),
                initialization,
                cleanup,
            ));
        }

        if will_use_return {
            constructor_instructions.push(W::local_get(&constructor_local));
        } else {
            debug_assert!(name.is_some(), "class declaration without a name");
        }

        let mut result = if let Some(name_offset) = class_name_binding {
            let outer_scope = self
                .current_function()
                .add_local("$outer-class-name-scope", WasmType::r#ref("$Scope"));
            let class_result = will_use_return.then(|| {
                self.current_function()
                    .add_local("$named-class-result", WasmType::Anyref)
            });
            let mut body = vec![
                W::local_get("$scope"),
                W::call("$new_scope"),
                W::local_set("$scope"),
                W::local_get("$scope"),
                self.module.data_address(name_offset),
                W::i32_const(VarType::Const.to_i32()),
                W::call("$fs_predeclare_lexical"),
                ..constructor_instructions,
            ];
            if let Some(class_result) = &class_result {
                body.extend([W::local_set(class_result)]);
            } else {
                // Class declarations initialize their outer binding only
                // after every static initializer succeeds. Until then it
                // remains in TDZ, while the private class binding is live.
                body.extend([
                    W::local_get(&outer_scope),
                    self.module.data_address(name_offset),
                    W::local_get(&constructor_local),
                    W::ref_cast(WasmType::r#ref("$Function")),
                    W::i32_const(VarType::Let.to_i32()),
                    W::call("$declare_variable"),
                ]);
            }
            let mut result = vec![W::local_get("$scope"), W::local_set(&outer_scope)];
            result.extend(finally::lower(
                self.current_function(),
                std::mem::take(&mut body),
                vec![W::local_get(&outer_scope), W::local_set("$scope")],
            ));
            if let Some(class_result) = class_result {
                result.push(W::local_get(&class_result));
            }
            result
        } else {
            constructor_instructions
        };
        if class_name_binding.is_none() && has_private_elements {
            let outer_scope = self
                .current_function()
                .add_local("$outer-private-class-scope", WasmType::r#ref("$Scope"));
            let class_result = will_use_return.then(|| {
                self.current_function()
                    .add_local("$private-class-result", WasmType::Anyref)
            });
            let setup = vec![
                W::local_get("$scope"),
                W::call("$new_scope"),
                W::local_set("$scope"),
                ..result,
            ];
            let mut setup = setup;
            if let Some(class_result) = &class_result {
                setup.push(W::local_set(class_result));
            }
            let mut wrapped = vec![W::local_get("$scope"), W::local_set(&outer_scope)];
            wrapped.extend(finally::lower(
                self.current_function(),
                setup,
                vec![W::local_get(&outer_scope), W::local_set("$scope")],
            ));
            if let Some(class_result) = class_result {
                wrapped.push(W::local_get(&class_result));
            }
            result = wrapped;
        }
        if constructor.is_none()
            && self.tier0_template_context.is_some_and(|(_, base)| base.is_none())
            && self.with_depth == 0 && !has_private_elements
            && !elements.iter().any(|element| matches!(element, ClassElement::FieldDefinition(_) | ClassElement::PrivateFieldDefinition(_)))
        {
            // This source class still creates its own Function and descriptor.
            // Its empty/default forwarding body is fixed runtime behavior.
            let helper = if super_ref.is_some() { "$fs_tier0_default_derived" } else { "$fs_tier0_default_base" };
            let function = self.module.get_function_mut(&constructor_function_name).unwrap();
            function.locals.clear();
            function.set_body(vec![W::local_get("$parentScope"), W::local_get("$this"),
                W::local_get("$arguments"), W::local_get("$meta"), W::ReturnCall(helper.into())]);
        }
        self.strict = enclosing_strict;
        self.private_name_environments.pop();
        result
    }

    /// The callee of a call inside `with` that is an identifier: GetValue of
    /// its reference, and the reference's this value, the binding object
    /// when it resolved to an object environment (object_environments.rs).
    fn with_identifier_callee(&mut self, identifier: &Identifier) -> (InstructionsList, W) {
        let offset = self.add_identifier(identifier);
        let reference = self.current_function().add_local("$call_reference", WasmType::ref_null("$Scope"));
        let receiver = self.current_function().add_local("$call_receiver", WasmType::Anyref);
        let callee = vec![
            W::local_get("$scope"), self.module.data_address(offset), W::call("$fs_with_resolve_binding"),
            W::local_tee(&reference), W::call("$fs_with_reference_this"), W::local_set(&receiver),
            W::local_get(&reference), self.module.data_address(offset), W::call("$fs_with_get_binding_reference"),
            W::ref_null(WasmType::ref_null("$Scope")), W::local_set(&reference),
        ];
        (callee, W::local_get(&receiver))
    }

    pub(crate) fn translate_template_object(&mut self, template: &TaggedTemplate) -> (String, InstructionsList) {
        self.emit_template_object(template.identifier(), template.position(), template.raws().len(), |translator, index| {
            let raw_utf16 = translator.interner.resolve_expect(template.raws()[index]).utf16().to_vec();
            let (offset, length) = if raw_utf16.is_empty() { (-1, 0) } else { translator.insert_data(&raw_utf16) };
            let raw = vec![translator.module.data_address(offset), W::i32_const(length), W::call("$new_static_string")];
            let cooked = if let Some(cooked) = template.cookeds()[index] {
                let utf16 = translator.interner.resolve_expect(cooked).utf16().to_vec();
                let (offset, length) = if utf16.is_empty() { (-1, 0) } else { translator.insert_data(&utf16) };
                vec![translator.module.data_address(offset), W::i32_const(length), W::call("$new_static_string")]
            } else { vec![W::ref_null_any()] };
            (raw, cooked)
        })
    }

    pub(crate) fn emit_template_object(&mut self, identifier: u64, position: Option<boa_ast::Position>, count: usize, element: impl FnMut(&mut Self, usize) -> (InstructionsList, InstructionsList)) -> (String, InstructionsList) {
        let offset = position.filter(|_| self.tier0_template_context.is_some_and(|(_, base)| base.is_some() || !self.lazy_stubs.is_empty()))
            .map(|position| self.function_sources.as_mut().expect("tiered source").template_offset(position));
        self.emit_template_object_at(identifier, offset, count, element)
    }

    pub(crate) fn emit_template_object_at(&mut self, identifier: u64, offset: Option<u32>, count: usize, mut element: impl FnMut(&mut Self, usize) -> (InstructionsList, InstructionsList)) -> (String, InstructionsList) {
        let key = (self.tagged_template_source, identifier);
        let site = if let Some(existing) = self.tagged_template_sites.get(&key) {
            existing.clone()
        } else {
            let name = format!("$fs_template_site_{}_{}", self.tagged_template_namespace, self.tagged_template_site_count);
            self.tagged_template_site_count += 1;
            self.module.globals.insert(name.clone().into(), Global {
                name: name.clone().into(), ty: WasmType::Anyref,
                init: vec![W::ref_null_any()], mutable: true,
            });
            self.tagged_template_sites.insert(key, name.clone());
            name
        };

        let raw_local = self.current_function().add_local("$template_raw", WasmType::ref_null("$Array"));
        let cooked_local = self.current_function().add_local("$template_cooked", WasmType::ref_null("$Array"));
        let count = count as i32; // checked by syntax_support
        let mut initialize = vec![
            W::i32_const(count), W::call("$create_array"), W::local_set(&raw_local),
            W::i32_const(count), W::call("$create_array"), W::local_set(&cooked_local),
        ];
        for index in 0..count as usize {
            let (raw, cooked) = element(self, index);
            initialize.extend([W::local_get(&raw_local), W::ref_cast(WasmType::r#ref("$Array")), W::i32_const(index as i32)]);
            initialize.extend(raw);
            initialize.push(W::call("$fs_template_set"));
            initialize.extend([W::local_get(&cooked_local), W::ref_cast(WasmType::r#ref("$Array")), W::i32_const(index as i32)]);
            initialize.extend(cooked);
            initialize.push(W::call("$fs_template_set"));
        }
        initialize.extend([
            W::local_get(&cooked_local), W::ref_cast(WasmType::r#ref("$Array")),
            W::local_get(&raw_local), W::ref_cast(WasmType::r#ref("$Array")),
            W::call("$fs_template_finish"), W::global_set(site.as_str()),
            W::ref_null(WasmType::ref_null("$Array")), W::local_set(&raw_local),
            W::ref_null(WasmType::ref_null("$Array")), W::local_set(&cooked_local),
        ]);
        // A factory's native children can be recreated by its hot batch. Their
        // local globals are distinct but must refer to the original site object.
        // An initial shared site always follows an emitted stub, so its namespace
        // is reserved (empty lazy programs cannot accidentally share base zero).
        if let Some((script, base)) = self.tier0_template_context.filter(|(_, base)| base.is_some() || !self.lazy_stubs.is_empty()) {
            if let Some(offset) = offset {
                let key = (u64::from(script) << 32) | u64::from(offset);
                let namespace = if let Some(base) = base { W::i32_const(base as i32) } else {
                    self.module.globals.entry("$fs_tier0_template_namespace".into()).or_insert_with(|| Global {
                        name: "$fs_tier0_template_namespace".into(), ty: WasmType::I32, mutable: false, init: vec![W::i32_const(0)],
                    });
                    W::global_get("$fs_tier0_template_namespace")
                };
                initialize.extend([namespace.clone(), W::I64Const(key as i64), W::global_get(site.as_str()), W::call("$fs_tier0_template_put")]);
                initialize = vec![namespace, W::I64Const(key as i64), W::call("$fs_tier0_template_get"), W::global_set(site.as_str()),
                    W::global_get(site.as_str()), W::RefTest(WasmType::NullRef), W::r#if(initialize, None)];
            }
        }
        let result = vec![W::global_get(site.as_str()), W::call("$is_null_or_undefined"), W::r#if(initialize, None)];
        (site, result)

    }

    fn translate_tagged_template(&mut self, template: &TaggedTemplate, tail_target: Option<&TailSelfTarget>) -> InstructionsList {
        use boa_ast::expression::access::PropertyAccessField;

        // Evaluate the tag once and preserve a property reference's receiver.
        let function = self.current_function().add_local("$template_tag", WasmType::Anyref);
        let mut call_this = W::ref_null_any();
        let mut callee = template.tag();
        while let Expression::Parenthesized(parenthesized) = callee { callee = parenthesized.expression(); }
        let mut result = Vec::new();
        if let Expression::PropertyAccess(PropertyAccess::Simple(access)) = callee {
            let receiver = self.current_function().add_local("$template_receiver", WasmType::Anyref);
            result.extend(self.translate_expression(access.target(), true));
            result.push(W::local_tee(&receiver));
            match access.field() {
                PropertyAccessField::Const(symbol) => {
                    let name = self.interner.resolve_expect(*symbol).to_string();
                    let (offset, _) = self.insert_data_string(&name);
                    result.extend([self.module.data_address(offset), W::call("$fs_get_call_property")]);
                }
                PropertyAccessField::Expr(key) => {
                    result.extend(self.translate_expression(key, true));
                    result.push(W::call("$fs_get_computed_call_property"));
                }
            }
            call_this = W::local_get(&receiver);
        } else if let Expression::PropertyAccess(PropertyAccess::Private(access)) = callee {
            let receiver = self.current_function().add_local("$template_receiver", WasmType::Anyref);
            let (depth, slot) = self
                .resolve_private_name(access.field().description())
                .expect("private call has a lexically validated declaration");
            result.extend(self.translate_expression(access.target(), true));
            result.push(W::local_tee(&receiver));
            result.extend(self.private_environment_instructions(depth));
            result.extend([W::i32_const(slot), W::call("$fs_get_private_field")]);
            call_this = W::local_get(&receiver);
        } else if let Expression::PropertyAccess(PropertyAccess::Super(_)) = callee {
            result.extend(self.translate_expression(callee, true));
            call_this = W::local_get("$this");
        } else if let Expression::Optional(optional) = callee {
            let receiver = self.current_function().add_local("$template_receiver", WasmType::Anyref);
            result.extend(self.translate_optional(optional, Some(&receiver), false));
            call_this = W::local_get(&receiver);
        } else if let (Expression::Identifier(identifier), true) = (callee, self.with_depth > 0) {
            let (callee, receiver) = self.with_identifier_callee(identifier);
            result.extend(callee);
            call_this = receiver;
        } else {
            result.extend(self.translate_expression(callee, true));
        }
        result.push(W::local_set(&function));

        let (site, object) = self.translate_template_object(template);
        result.extend(object);

        let args = self.current_function().add_local("$template_args", WasmType::ref_null("$JSArgs"));
        let temp = self.current_function().add_local("$template_arg", WasmType::Anyref);
        result.extend([W::ref_null_any(), W::i32_const((template.exprs().len() + 1) as i32), W::array_new("$JSArgs"), W::local_set(&args),
            W::local_get(&args), W::ref_cast(WasmType::r#ref("$JSArgs")), W::i32_const(0), W::global_get(site.as_str()), W::array_set("$JSArgs")]);
        for (index, expression) in template.exprs().iter().enumerate() {
            result.extend(self.translate_expression(expression, true));
            result.extend([W::local_set(&temp), W::local_get(&args), W::ref_cast(WasmType::r#ref("$JSArgs")),
                W::i32_const((index + 1) as i32), W::local_get(&temp), W::array_set("$JSArgs")]);
        }
        if let Some(target) = tail_target {
            let fallback = vec![W::local_get(&function), call_this.clone(), W::local_get(&args), W::ref_cast(WasmType::r#ref("$JSArgs")), W::ref_null_any(), W::call("$call_function"), W::r#return()];
            let mut same = Vec::new();
            same.extend([W::local_get("$parentScope"), call_this, W::local_get(&args), W::ref_cast(WasmType::r#ref("$JSArgs")), W::ref_null_any(), W::ReturnCall(format!("${}", target.function).into())]);
            result.extend([W::local_get(&function), W::call("$fs_is_current_function"), W::r#if(same, Some(fallback))]);
        } else {
            result.extend([W::local_get(&function), call_this, W::local_get(&args), W::ref_cast(WasmType::r#ref("$JSArgs")), W::ref_null_any(), W::call("$call_function")]);
        }
        result
    }

    fn translate_template_literal(&mut self, lit: &TemplateLiteral) -> InstructionsList {
        // Evaluate and convert the parts in order, then concatenate them in
        // one exact allocation (fs_template_concat, docs/strings.md).
        let mut result = vec![];
        let mut parts: u16 = 0;
        for element in lit.elements() {
            match element {
                TemplateElement::String(s) => {
                    // Templates, like quoted literals, preserve lone UTF-16
                    // surrogates rather than displaying them as escape text.
                    let s = self.interner.resolve_expect(*s).utf16().to_vec();
                    if s.is_empty() {
                        continue;
                    }
                    let (offset, length) = self.insert_data(&s);
                    result.append(&mut vec![
                        self.module.data_address(offset),
                        W::I32Const(length),
                        W::call("$new_static_string"),
                    ]);
                }
                TemplateElement::Expr(expr) => {
                    result.append(&mut vec![
                        ..self.translate_expression(expr, true),
                        W::call("$fs_concat_string"),
                    ]);
                }
            }
            parts += 1;
        }
        result.push(W::ArrayNewFixed("$JSArgs".into(), parts));
        result.push(W::call("$fs_template_concat"));
        result
    }

    fn translate_conditional(&mut self, conditional: &Conditional) -> InstructionsList {
        let result_local = self
            .current_function()
            .add_local("$result", WasmType::Anyref);
        let mut instructions = self.translate_expression(conditional.condition(), true);
        instructions.push(W::call("$ToBoolean"));
        instructions.push(W::I31GetS);

        let mut then_instructions = self.translate_expression(conditional.if_true(), true);
        then_instructions.push(W::local_set(&result_local));
        let mut else_instructions = self.translate_expression(conditional.if_false(), true);
        else_instructions.push(W::local_set(&result_local));

        instructions.push(W::r#if(then_instructions, Some(else_instructions)));
        instructions.push(W::local_get(&result_local));

        instructions
    }

    fn translate_yield_expression(
        &mut self,
        yield_expression: &Yield,
        will_use_return: bool,
    ) -> InstructionsList {
        if yield_expression.delegate() {
            return self.translate_yield_star_expression(yield_expression, will_use_return);
        }

        let yield_instructions = if let Some(target) = yield_expression.target() {
            self.translate_expression(target, true)
        } else {
            vec![W::ref_null_any()]
        };

        // An async generator yield awaits its operand before yielding; the
        // driver performs both steps for one suspension.
        let yield_instr = if self.in_async_generator() {
            if will_use_return {
                W::call("$__yield_async__")
            } else {
                W::call("$__yield_async_drop__")
            }
        } else if will_use_return {
            W::call("$__yield__")
        } else {
            W::call("$__yield_drop__")
        };

        vec![..yield_instructions, yield_instr]
    }

    fn translate_yield_star_expression(
        &mut self,
        yield_expression: &Yield,
        will_use_return: bool,
    ) -> InstructionsList {
        let Some(target) = yield_expression.target() else {
            return vec![W::ref_null_any()];
        };
        let value = self.translate_expression(target, true);
        self.emit_yield_star(value, will_use_return)
    }

    fn emit_yield_star(&mut self, value: InstructionsList, will_use_return: bool) -> InstructionsList {
        if self.in_async_generator() {
            return self.emit_async_yield_star(value, will_use_return);
        }

        let iterator = self.current_function().add_local("$yield_star_iterator", WasmType::Anyref);
        let next_method = self.current_function().add_local("$yield_star_next", WasmType::Anyref);
        let step = self.current_function().add_local("$yield_star_step", WasmType::Anyref);
        let resume_value = self.current_function().add_local("$yield_star_resume", WasmType::Anyref);
        let mode = self.current_function().add_local("$yield_star_mode", WasmType::I32);
        let loop_label = format!("$yield_star_loop{iterator}");
        let break_label = format!("$yield_star_break{iterator}");

        let normal_step = vec![
            W::local_get(&iterator), W::local_get(&next_method), W::local_get(&resume_value),
            W::call("$fs_iterator_call_with_value"), W::local_set(&step),
        ];
        let throwing_step = vec![
            W::local_get(&iterator), W::call("$fs_get_iterator_throw_method"), W::local_set(&step),
            W::local_get(&step), W::call("$is_null_or_undefined"),
            W::r#if(
                vec![
                    W::local_get(&iterator), W::i32_const(0), W::call("$fs_iterator_close"),
                    W::call("$fs_yield_star_missing_throw"),
                ],
                Some(vec![
                    W::local_get(&iterator), W::local_get(&step), W::local_get(&resume_value),
                    W::call("$fs_iterator_call_with_value"), W::local_set(&step),
                ]),
            ),
        ];
        let returning_step = vec![
            W::local_get(&iterator), W::call("$fs_get_iterator_return_method"), W::local_set(&step),
            W::local_get(&step), W::call("$is_null_or_undefined"),
            W::r#if(
                vec![W::local_get(&resume_value), W::throw("$GeneratorReturn")],
                Some(vec![
                    W::local_get(&iterator), W::local_get(&step), W::local_get(&resume_value),
                    W::call("$fs_iterator_call_with_value"), W::local_set(&step),
                ]),
            ),
        ];

        let yield_call = "$__yield_delegate__";
        let yield_catches = vec![
            (
                "$JSException".to_string(),
                vec![
                    W::local_set(&resume_value), W::i32_const(1), W::local_set(&mode),
                ],
            ),
            (
                "$GeneratorReturn".to_string(),
                vec![
                    W::local_set(&resume_value), W::i32_const(2), W::local_set(&mode),
                ],
            ),
        ];
        let yield_site = W::r#try(
            vec![
                W::local_get(&step), W::ref_null_any(), W::local_set(&step),
                W::call(yield_call), W::local_set(&resume_value),
            ],
            yield_catches.into_iter().map(|(name, body)| (name.into(), body)).collect(),
            None,
        );

        let iteration = vec![
            W::local_get(&mode), W::i32_eqz(),
            W::r#if(normal_step, Some(vec![
                W::local_get(&mode), W::i32_const(1), W::I32Eq,
                W::r#if(throwing_step, Some(returning_step)),
            ])),
            W::local_get(&step), W::call("$is_iterator_done"),
            W::r#if(
                vec![
                    W::local_get(&mode), W::i32_const(2), W::I32Eq,
                    W::r#if(
                        vec![
                            W::local_get(&step), W::call("$get_iterator_result_value"),
                            W::throw("$GeneratorReturn"),
                        ],
                        Some(vec![
                            W::local_get(&step), W::call("$get_iterator_result_value"),
                            W::local_set(&step), W::br(&break_label),
                        ]),
                    ),
                ],
                Some(vec![
                    W::i32_const(0), W::local_set(&mode),
                    // GeneratorYield returns the delegate's exact iterator
                    // result object without reading its `value` property.
                    yield_site,
                    W::br(&loop_label),
                ]),
            ),
        ];

        let mut instructions = value;
        instructions.extend([
            W::call("$get_iterator"), W::local_set(&iterator),
            W::local_get(&iterator), W::call("$get_iterator_next_method"), W::local_set(&next_method),
            W::ref_null_any(), W::local_set(&resume_value),
            W::i32_const(0), W::local_set(&mode),
            W::block(&break_label, Signature::default(), vec![W::r#loop(&loop_label, iteration)]),
        ]);
        instructions.extend([W::ref_null_any(), W::local_set(&iterator),
            W::ref_null_any(), W::local_set(&next_method), W::ref_null_any(), W::local_set(&resume_value)]);
        if will_use_return { instructions.push(W::local_get(&step)); }
        instructions.extend([W::ref_null_any(), W::local_set(&step)]);
        instructions
    }

    /// Async `yield*` (15.5.5 with generatorKind async). Every delegate result
    /// is awaited before it is checked; its value is yielded without a further
    /// await, and resumption completions are forwarded to next/throw/return.
    fn emit_async_yield_star(
        &mut self,
        value: InstructionsList,
        will_use_return: bool,
    ) -> InstructionsList {
        let iterator = self.current_function().add_local("$yield_star_iterator", WasmType::Anyref);
        let next_method = self.current_function().add_local("$yield_star_next", WasmType::Anyref);
        let step = self.current_function().add_local("$yield_star_step", WasmType::Anyref);
        let resume_value = self.current_function().add_local("$yield_star_resume", WasmType::Anyref);
        let mode = self.current_function().add_local("$yield_star_mode", WasmType::I32);
        let loop_label = format!("$yield_star_loop{iterator}");
        let break_label = format!("$yield_star_break{iterator}");
        let awaited = self.await_marker(true);

        let call = |method: Vec<W>| {
            vec![
                W::local_get(&iterator), ..method, W::local_get(&resume_value), W::call("$create_arguments_1"),
                W::call("$fs_async_iterator_call"), W::local_set(&step),
            ]
        };
        let normal_step = call(vec![W::local_get(&next_method)]);
        let throwing_step = vec![
            W::local_get(&iterator), W::call("$fs_get_iterator_throw_method"), W::local_set(&step),
            W::local_get(&step), W::call("$is_null_or_undefined"),
            W::r#if(
                vec![
                    // Give the delegate a chance to clean up, then report the
                    // protocol violation (AsyncIteratorClose, normal completion).
                    W::local_get(&iterator), W::call("$fs_async_iterator_return"), W::local_tee(&step),
                    W::call("$fs_async_iterator_has_result"),
                    W::r#if(
                        vec![
                            W::local_get(&step), awaited.clone(),
                            W::call("$fs_async_iterator_result"), W::Drop,
                        ],
                        None,
                    ),
                    W::call("$fs_yield_star_missing_throw"),
                ],
                Some(call(vec![W::local_get(&step)])),
            ),
        ];
        let returning_step = vec![
            W::local_get(&iterator), W::call("$fs_get_iterator_return_method"), W::local_set(&step),
            W::local_get(&step), W::call("$is_null_or_undefined"),
            W::r#if(
                vec![W::local_get(&resume_value), awaited.clone(), W::throw("$GeneratorReturn")],
                Some(call(vec![W::local_get(&step)])),
            ),
        ];
        // IteratorValue errors propagate from yield*; only the suspension
        // itself is inside the resumption handler.
        let yield_site = W::r#try(
            vec![
                W::local_get(&resume_value), W::ref_null_any(), W::local_set(&resume_value),
                W::call("$__yield__"), W::local_set(&resume_value),
            ],
            vec![
                (
                    "$JSException".into(),
                    vec![W::local_set(&resume_value), W::i32_const(1), W::local_set(&mode)],
                ),
                (
                    "$GeneratorReturn".into(),
                    vec![W::local_set(&resume_value), W::i32_const(2), W::local_set(&mode)],
                ),
            ],
            None,
        );
        let iteration = vec![
            W::local_get(&mode), W::i32_eqz(),
            W::r#if(normal_step, Some(vec![
                W::local_get(&mode), W::i32_const(1), W::I32Eq,
                W::r#if(throwing_step, Some(returning_step)),
            ])),
            W::ref_null_any(), W::local_set(&resume_value),
            W::local_get(&step), W::ref_null_any(), W::local_set(&step), awaited,
            W::call("$fs_async_iterator_result"), W::local_tee(&step),
            W::call("$is_iterator_done"),
            W::r#if(
                vec![
                    W::local_get(&mode), W::i32_const(2), W::I32Eq,
                    W::r#if(
                        vec![
                            W::local_get(&step), W::call("$get_iterator_result_value"),
                            W::throw("$GeneratorReturn"),
                        ],
                        Some(vec![
                            W::local_get(&step), W::call("$get_iterator_result_value"),
                            W::local_set(&step), W::br(&break_label),
                        ]),
                    ),
                ],
                Some(vec![
                    W::i32_const(0), W::local_set(&mode),
                    W::local_get(&step), W::call("$get_iterator_result_value"), W::local_set(&resume_value),
                    W::ref_null_any(), W::local_set(&step),
                    yield_site,
                    W::br(&loop_label),
                ]),
            ),
        ];

        let mut instructions = value;
        instructions.extend([
            W::call("$fs_get_async_iterator"), W::local_set(&iterator),
            W::local_get(&iterator), W::call("$get_iterator_next_method"), W::local_set(&next_method),
            W::ref_null_any(), W::local_set(&resume_value),
            W::i32_const(0), W::local_set(&mode),
            W::block(&break_label, Signature::default(), vec![W::r#loop(&loop_label, iteration)]),
            W::ref_null_any(), W::local_set(&iterator),
            W::ref_null_any(), W::local_set(&next_method),
        ]);
        instructions.extend([W::ref_null_any(), W::local_set(&iterator),
            W::ref_null_any(), W::local_set(&next_method), W::ref_null_any(), W::local_set(&resume_value)]);
        if will_use_return { instructions.push(W::local_get(&step)); }
        instructions.extend([W::ref_null_any(), W::local_set(&step)]);
        instructions
    }

    fn translate_await_expression(
        &mut self,
        await_expression: &Await,
        will_use_return: bool,
    ) -> InstructionsList {
        // we need to set will_use_return for the awaited expression, cause we always want to use
        // the promise
        let await_instructions = self.translate_expression(await_expression.target(), true);

        let await_instr = self.await_marker(will_use_return);
        vec![..await_instructions, await_instr]
    }

    fn translate_async_function(
        &mut self,
        name: Option<Identifier>,
        params: &FormalParameterList,
        body: &FunctionBody,
        own_arguments: bool,
    ) -> InstructionsList {
        if let Some(mut creation) = self.translate_lazy_stub(name.clone(), params, body) {
            creation.push(W::call("$fs_async_function"));
            return creation;
        }

        let mut result = self.translate_function_body(name, params, body, false, own_arguments, true, false, false);
        let added_function_name = self.module.functions().last().unwrap().name.clone();
        self.async_functions.push(added_function_name.to_string());
        result.push(W::call("$fs_async_function"));
        result
    }

    fn translate_array_literal(
        &mut self,
        array_literal: &ArrayLiteral,
        will_use_return: bool,
    ) -> InstructionsList {
        // println!("array literal: {:#?}", array_literal);
        let array = array_literal.as_ref();
        if array.iter().any(|element| matches!(element, Some(Expression::Spread(_)))) {
            let array_var = self.current_function().add_local(
                "$spread_array_literal",
                WasmType::Ref("$Array".into(), Nullable::True),
            );
            let exception = self.current_function().add_local("$spread_literal_exception", WasmType::Anyref);
            let mut instructions = vec![
                W::i32_const(0),
                W::call("$create_array"),
                W::local_set(&array_var),
            ];
            for element in array {
                match element {
                    Some(Expression::Spread(spread)) => {
                        instructions.extend(vec![
                            W::local_get(&array_var),
                            W::ref_cast(WasmType::r#ref("$Array")),
                            ..self.translate_expression(spread.target(), true),
                            W::call("$fs_spread_into_array"),
                        ]);
                    }
                    Some(expression) => {
                        instructions.extend(vec![
                            W::local_get(&array_var),
                            W::ref_cast(WasmType::r#ref("$Array")),
                            ..self.translate_expression(expression, true),
                            W::call("$fs_spread_append"),
                        ]);
                    }
                    None => instructions.extend([
                        W::local_get(&array_var),
                        W::ref_cast(WasmType::r#ref("$Array")),
                        W::call("$fs_spread_append_hole"),
                    ]),
                }
            }
            let mut cleanup_on_throw = vec![W::local_set(&exception)];
            cleanup_on_throw.extend([
                W::ref_null(WasmType::ref_null("$Array")),
                W::local_set(&array_var),
                W::local_get(&exception),
                W::ref_null_any(),
                W::local_set(&exception),
                W::throw("$JSException"),
            ]);
            instructions = vec![W::r#try(instructions, vec![("$JSException".into(), cleanup_on_throw)], None)];
            if will_use_return { instructions.extend([W::local_get(&array_var), W::ref_cast(WasmType::r#ref("$Array"))]); }
            instructions.push(W::ref_null(WasmType::ref_null("$Array")));
            instructions.push(W::local_set(&array_var));
            return instructions;
        }

        // `[]` starts as a numeric Array (vendor/jawsm/src/wasm.rs,
        // Array.numbers): its elements stay unboxed while they are Numbers.
        if array.is_empty() {
            let mut instructions = vec![W::i32_const(0), W::call("$fs_create_number_array")];
            if !will_use_return {
                instructions.push(W::Drop);
            }
            return instructions;
        }

        let var = self
            .current_function()
            .add_local("$array_elem", WasmType::Anyref);
        let is_suspending_function = self
            .suspending_function_stack
            .last()
            .copied()
            .unwrap_or(false);
        let array_ref_nullability = if is_suspending_function { Nullable::True } else { Nullable::False };
        let array_var = self.current_function().add_local(
            "$array_var",
            WasmType::Ref("$Array".into(), array_ref_nullability.clone()),
        );
        let array_data = self.current_function().add_local(
            "$array_data",
            WasmType::Ref("$AnyrefArray".into(), array_ref_nullability),
        );
        let mut instructions = vec![
            W::i32_const(array.len() as i32),
            W::call("$create_array"),
            W::local_set(&array_var),
            W::local_get(&array_var),
        ];
        if is_suspending_function {
            instructions.push(W::ref_cast(WasmType::r#ref("$Array")));
        }
        instructions.extend([W::struct_get("$Array", "$array"), W::local_set(&array_data)]);

        for (i, item) in array.iter().enumerate() {
            let mut value = if let Some(expression) = item {
                self.translate_expression(expression, true)
            } else {
                // empty element
                vec![W::i32_const(3), W::ref_i31()]
            };

            instructions.append(&mut value);
            instructions.push(W::local_set(&var));
            instructions.push(W::local_get(&array_data));
            if is_suspending_function {
                instructions.push(W::ref_cast(WasmType::r#ref("$AnyrefArray")));
            }
            instructions.extend([
                W::i32_const(i as i32),
                W::local_get(&var),
                W::array_set("$AnyrefArray"),
            ]);
        }

        if will_use_return {
            instructions.push(W::local_get(&array_var));
            if is_suspending_function {
                instructions.push(W::ref_cast(WasmType::r#ref("$Array")));
            }
        }

        instructions
    }

    fn translate_parenthesized(&mut self, parenthesized: &Parenthesized) -> InstructionsList {
        // println!("parenthesized: {parenthesized:#?}");

        self.translate_expression(parenthesized.expression(), true)
    }

    /// The offset of the encoding (`$fs_data_literal`) of an object or
    /// array literal with at least [`DATA_LITERAL_VALUES`] values that are
    /// all data: string literals, numeric literals (also negated, so `-0`
    /// is `-0`), `true`, `false`, `null`, and such objects and arrays nested
    /// at most [`DATA_LITERAL_DEPTH`] deep. Keys are identifier names or
    /// string literals other than `__proto__` (which sets the prototype);
    /// computed and numeric keys, shorthands, methods, accessors, spreads
    /// and holes disqualify it. Evaluating such a literal runs no user code
    /// and creates new ordinary objects and arrays of the running realm,
    /// with data properties defined in source order: a duplicate key keeps
    /// its first position and its last value, which the encoding resolves.
    /// The encoding is raw data, not a name. Its member keys are name
    /// offsets, whose low two bits the runtime reads as tags, so a name at
    /// an unaligned offset (none is placed so) leaves the literal ordinary.
    /// Also returns whether a key is a name of a position-independent
    /// unit (`unit_data_base`): such a unit's linker relocates its names,
    /// so the encoding's keys go through the unit's key table.
    fn data_literal(&mut self, expression: &Expression) -> Option<(i32, bool)> {
        if self.data_literal_values(expression, 0)? < DATA_LITERAL_VALUES {
            return None;
        }
        let mut out = Vec::new();
        let mut keys = Vec::new();
        self.write_data_literal(expression, &mut out, &mut keys);
        let key = |position: usize| u32::from_le_bytes(out[position..position + 4].try_into().unwrap());
        if keys.iter().any(|&position| key(position) & 3 != 0) {
            return None;
        }
        let keyed = self.module.unit_data_base.is_some_and(|base| keys.iter().any(|&position| key(position) as usize >= base));
        let offset = self.module.add_raw_data_hinted(out);
        self.module.data_literal_keys.extend(keys.into_iter().map(|key| offset + key));
        Some((i32::try_from(offset).expect("data offset"), keyed))
    }

    /// The number of values of a literal of data, or None if it is not one.
    fn data_literal_values(&self, expression: &Expression, depth: usize) -> Option<usize> {
        use boa_ast::expression::operator::unary::UnaryOp;
        match expression {
            Expression::Parenthesized(parenthesized) => self.data_literal_values(parenthesized.expression(), depth),
            Expression::Literal(Literal::String(sym)) => {
                (self.interner.resolve_expect(*sym).utf16().len() < DATA_LITERAL_LIMIT).then_some(1)
            }
            Expression::Literal(Literal::Num(_) | Literal::Int(_) | Literal::Bool(_) | Literal::Null) => Some(1),
            Expression::Unary(unary) if unary.op() == UnaryOp::Minus => {
                matches!(unary.target(), Expression::Literal(Literal::Num(_) | Literal::Int(_))).then_some(1)
            }
            Expression::ArrayLiteral(array) if depth < DATA_LITERAL_DEPTH && array.as_ref().len() < DATA_LITERAL_LIMIT => {
                let mut values = 1;
                for element in array.as_ref() {
                    match element {
                        Some(Expression::Spread(_)) | None => return None,
                        Some(element) => values += self.data_literal_values(element, depth + 1)?,
                    }
                }
                Some(values)
            }
            Expression::ObjectLiteral(object) if depth < DATA_LITERAL_DEPTH && object.properties().len() < DATA_LITERAL_LIMIT => {
                let mut values = 1;
                for property in object.properties() {
                    let PropertyDefinition::Property(PropertyName::Literal(key), value) = property else {
                        return None;
                    };
                    if *key == Sym::__PROTO__ {
                        return None;
                    }
                    values += self.data_literal_values(value, depth + 1)?;
                }
                Some(values)
            }
            _ => None,
        }
    }

    /// Append the encoding of a literal that `data_literal_values` accepts.
    fn write_data_literal(&mut self, expression: &Expression, out: &mut Vec<u8>, keys: &mut Vec<usize>) {
        use boa_ast::expression::operator::unary::UnaryOp;
        match expression {
            Expression::Parenthesized(parenthesized) => self.write_data_literal(parenthesized.expression(), out, keys),
            Expression::Literal(Literal::String(sym)) => {
                let units = self.interner.resolve_expect(*sym).utf16();
                push_data_word(out, data_kind::STRING, units.len() as u32);
                // Little-endian, as Wasm memory and every other data string.
                out.extend_from_slice(bytemuck::cast_slice(units));
                if units.len() % 2 == 1 {
                    out.extend([0, 0]);
                }
            }
            Expression::Literal(Literal::Num(value)) => push_data_number(out, *value),
            Expression::Literal(Literal::Int(value)) => push_data_number(out, f64::from(*value)),
            Expression::Literal(Literal::Bool(value)) => {
                push_data_word(out, if *value { data_kind::TRUE } else { data_kind::FALSE }, 0);
            }
            Expression::Literal(Literal::Null) => push_data_word(out, data_kind::NULL, 0),
            Expression::Unary(unary) if unary.op() == UnaryOp::Minus => match unary.target() {
                Expression::Literal(Literal::Num(value)) => push_data_number(out, -*value),
                Expression::Literal(Literal::Int(value)) => push_data_number(out, -f64::from(*value)),
                _ => unreachable!("not data"),
            },
            Expression::ArrayLiteral(array) => {
                push_data_word(out, data_kind::ARRAY, array.as_ref().len() as u32);
                for element in array.as_ref().iter().flatten() {
                    self.write_data_literal(element, out, keys);
                }
            }
            Expression::ObjectLiteral(object) => {
                // Members in the order of their keys' first occurrence, each
                // with the value of its last.
                let properties = object.properties();
                let mut members: Vec<(Sym, &Expression)> = Vec::with_capacity(properties.len());
                let mut positions: HashMap<Sym, usize> = HashMap::new();
                for property in properties.iter() {
                    let PropertyDefinition::Property(PropertyName::Literal(key), value) = property else {
                        unreachable!("not data");
                    };
                    let position = if properties.len() <= 16 {
                        members.iter().position(|(existing, _)| existing == key)
                    } else {
                        positions.get(key).copied()
                    };
                    match position {
                        Some(position) => members[position].1 = value,
                        None => {
                            if properties.len() > 16 {
                                positions.insert(*key, members.len());
                            }
                            members.push((*key, value));
                        }
                    }
                }
                push_data_word(out, data_kind::OBJECT, members.len() as u32);
                for (key, value) in members {
                    self.write_data_literal_key(key, out, keys);
                    self.write_data_literal(value, out, keys);
                }
            }
            _ => unreachable!("not data"),
        }
    }

    // Shared encoding and text-key reuse for both syntax frontends.
    fn write_data_literal_key(&mut self, key: Sym, out: &mut Vec<u8>, keys: &mut Vec<usize>) {
        let units = self.interner.resolve_expect(key).utf16();
        let length = units.len() as u32;
        let offset = if self.data_literal_text_keys {
            // Text-only keys are raw too: a later REPL cell must
            // not turn a previous cell's map-local key canonical.
            let bytes = bytemuck::cast_slice(units);
            if let Some(offset) = self.module.data_offset_of(bytes) {
                i32::try_from(offset).expect("data offset")
            } else if let Some(offset) = self.data_literal_text_offsets.get(&key) {
                *offset
            } else {
                let offset = i32::try_from(self.module.add_raw_data(bytes.to_vec())).expect("data offset") | 1;
                self.data_literal_text_offsets.insert(key, offset);
                offset
            }
        } else {
            let offset = self.add_symbol(key);
            keys.push(out.len());
            offset
        };
        out.extend(offset.to_le_bytes());
        out.extend(length.to_le_bytes());
    }

    fn translate_object_literal(
        &mut self,
        object_literal: &ObjectLiteral,
        will_use_return: bool,
    ) -> InstructionsList {
        let mut instructions = Vec::new();
        let is_suspending_function = self.suspending_function_stack.last().copied().unwrap_or(false);
        let has_object_spread = object_literal.properties().iter()
            .any(|property| matches!(property, PropertyDefinition::SpreadObject(_)));
        let new_instance = self.current_function().add_local(
            "$new_instance",
            WasmType::Ref("$Object".into(), if is_suspending_function || has_object_spread { Nullable::True } else { Nullable::False }),
        );
        let target_get = || {
            let mut result = vec![W::local_get(&new_instance)];
            if is_suspending_function || has_object_spread { result.push(W::ref_cast(WasmType::r#ref("$Object"))); }
            result
        };
        let temp = self.current_function().add_local("$temp", WasmType::Anyref);
        let mut spread_scratch = Vec::new();

        let property_capacity = object_literal.properties().iter().filter(|property| {
            !matches!(**property,
                PropertyDefinition::Property(PropertyName::Literal(Sym::__PROTO__), _))
        }).count();
        instructions.push(W::i32_const(
            i32::try_from(property_capacity).expect("too many literal properties"),
        ));
        instructions.push(W::call("$create_object_literal"));
        instructions.push(W::local_set(&new_instance));

        for property in object_literal.properties() {
            let mut instr = match property {
                PropertyDefinition::IdentifierReference(identifier) => {
                    // The property key is the source name even when the
                    // binding was renamed (see `lexicals_localizable`).
                    let offset = self.add_symbol(identifier.sym());
                    let mut result = vec![
                        ..self.translate_identifier(identifier),
                        W::local_set(&temp),
                        ..target_get(),
                        self.module.data_address(offset),
                        W::local_get(&temp),
                        W::call("$fs_define_literal_named"),
                    ];
                    if has_object_spread { result.extend([W::ref_null_any(), W::local_set(&temp)]); }
                    result
                }
                PropertyDefinition::Property(property_name, expression) => match property_name {
                    PropertyName::Literal(sym) => {
                        let offset = self.add_symbol(*sym);
                        let name = self.interner.resolve_expect(*sym).to_string();
                        let mut result = if *sym == Sym::__PROTO__ {
                            self.translate_expression(expression, true)
                        } else {
                            self.translate_named_evaluation(expression, &name)
                        };
                        if *sym == Sym::__PROTO__ {
                            result.extend(vec![
                                W::local_set(&temp),
                                ..target_get(),
                                W::local_get(&temp),
                                W::call("$fs_set_literal_prototype"),
                            ]);
                        } else {
                            result.extend(vec![
                                W::local_set(&temp),
                                ..target_get(),
                                self.module.data_address(offset),
                                W::local_get(&temp),
                                W::call("$fs_define_literal_named"),
                            ]);
                        }
                        if has_object_spread { result.extend([W::ref_null_any(), W::local_set(&temp)]); }
                        result
                    }
                    PropertyName::Computed(computed) => {
                        let key = self.current_function().add_local("$object-literal-key", WasmType::Anyref);
                        let value = self.current_function().add_local("$object-literal-value", WasmType::Anyref);
                        spread_scratch.push(key.clone());
                        spread_scratch.push(value.clone());
                        let mut result = vec![
                            ..self.translate_expression(computed, true),
                            W::call("$ToPropertyKey"),
                            W::local_set(&key),
                        ];
                        result.extend(self.translate_named_evaluation_with_key(expression, &key, &value));
                        result.extend(vec![
                            ..target_get(),
                            W::local_get(&key),
                            W::local_get(&value),
                            W::call("$fs_define_literal_property"),
                        ]);
                        if has_object_spread {
                            result.extend([
                                W::ref_null_any(), W::local_set(&key),
                                W::ref_null_any(), W::local_set(&value),
                            ]);
                        }
                        result
                    }
                },
                PropertyDefinition::MethodDefinition(method_definition) => {
                    self.set_pending_body_scope(method_definition.parameters(), method_definition.scopes());
                    match method_definition.kind() {
                        boa_ast::property::MethodDefinitionKind::Get => {
                            match method_definition.name() {
                                PropertyName::Literal(sym) => {
                                    let offset = self.add_symbol(sym.to_owned());
                                    vec![
                                        ..target_get(),
                                        self.module.data_address(offset),
                                        ..self.translate_get_function(
                                            Some(Identifier::new(sym.to_owned())),
                                            method_definition.parameters(),
                                            method_definition.body(),
                                        ),
                                        W::i32_const(0),
                                        W::call("$fs_define_literal_accessor_named"),
                                    ]
                                }
                                PropertyName::Computed(expr) => {
                                    vec![
                                        ..target_get(),
                                        ..self.translate_expression(expr, true),
                                        W::call("$ToPropertyKey"),
                                        ..self.translate_get_function(
                                            None,
                                            method_definition.parameters(),
                                            method_definition.body(),
                                        ),
                                        W::i32_const(0),
                                        W::call("$fs_define_literal_accessor"),
                                    ]
                                }
                            }
                        }
                        boa_ast::property::MethodDefinitionKind::Set => {
                            match method_definition.name() {
                                PropertyName::Literal(sym) => {
                                    let offset = self.add_symbol(sym.to_owned());
                                    vec![
                                        ..target_get(),
                                        self.module.data_address(offset),
                                        ..self.translate_set_function(
                                            Some(Identifier::new(sym.to_owned())),
                                            method_definition.parameters(),
                                            method_definition.body(),
                                        ),
                                        W::i32_const(1),
                                        W::call("$fs_define_literal_accessor_named"),
                                    ]
                                }
                                PropertyName::Computed(expr) => {
                                    vec![
                                        ..target_get(),
                                        ..self.translate_expression(expr, true),
                                        W::call("$ToPropertyKey"),
                                        ..self.translate_set_function(
                                            None,
                                            method_definition.parameters(),
                                            method_definition.body(),
                                        ),
                                        W::i32_const(1),
                                        W::call("$fs_define_literal_accessor"),
                                    ]
                                }
                            }
                        }
                        boa_ast::property::MethodDefinitionKind::Ordinary => {
                            match method_definition.name() {
                                PropertyName::Literal(sym) => {
                                    let offset = self.add_symbol(sym.to_owned());
                                    vec![
                                        ..target_get(),
                                        self.module.data_address(offset),
                                        ..self.translate_method_function(
                                            Some(Identifier::new(sym.to_owned())),
                                            method_definition.parameters(),
                                            method_definition.body(),
                                        ),
                                        W::call("$fs_define_literal_method_named"),
                                    ]
                                }
                                PropertyName::Computed(expr) => {
                                    vec![
                                        ..target_get(),
                                        ..self.translate_expression(expr, true),
                                        W::call("$ToPropertyKey"),
                                        ..self.translate_method_function(
                                            None,
                                            method_definition.parameters(),
                                            method_definition.body(),
                                        ),
                                        W::call("$fs_define_literal_method"),
                                    ]
                                }
                            }
                        }
                        boa_ast::property::MethodDefinitionKind::Generator => {
                            match method_definition.name() {
                                PropertyName::Literal(sym) => {
                                    let offset = self.add_symbol(sym.to_owned());
                                    vec![
                                        ..target_get(),
                                        self.module.data_address(offset),
                                        ..self.translate_generator_function(
                                            Some(Identifier::new(sym.to_owned())),
                                            method_definition.parameters(),
                                            method_definition.body(),
                                        ),
                                        W::call("$fs_define_literal_method_named"),
                                    ]
                                }
                                PropertyName::Computed(expr) => {
                                    vec![
                                        ..target_get(),
                                        ..self.translate_expression(expr, true),
                                        W::call("$ToPropertyKey"),
                                        ..self.translate_generator_function(
                                            None,
                                            method_definition.parameters(),
                                            method_definition.body(),
                                        ),
                                        W::call("$fs_define_literal_method"),
                                    ]
                                }
                            }
                        }
                        boa_ast::property::MethodDefinitionKind::AsyncGenerator => {
                            match method_definition.name() {
                                PropertyName::Literal(sym) => {
                                    let offset = self.add_symbol(sym.to_owned());
                                    vec![
                                        ..target_get(),
                                        self.module.data_address(offset),
                                        ..self.translate_async_generator_function(
                                            Some(Identifier::new(sym.to_owned())),
                                            method_definition.parameters(),
                                            method_definition.body(),
                                        ),
                                        W::call("$fs_define_literal_method_named"),
                                    ]
                                }
                                PropertyName::Computed(expr) => {
                                    vec![
                                        ..target_get(),
                                        ..self.translate_expression(expr, true),
                                        W::call("$ToPropertyKey"),
                                        ..self.translate_async_generator_function(
                                            None,
                                            method_definition.parameters(),
                                            method_definition.body(),
                                        ),
                                        W::call("$fs_define_literal_method"),
                                    ]
                                }
                            }
                        }
                        boa_ast::property::MethodDefinitionKind::Async => {
                            match method_definition.name() {
                                PropertyName::Literal(sym) => {
                                    let offset = self.add_symbol(sym.to_owned());
                                    vec![
                                        ..target_get(),
                                        self.module.data_address(offset),
                                        ..self.translate_async_function(
                                            Some(Identifier::new(sym.to_owned())),
                                            method_definition.parameters(),
                                            method_definition.body(),
                                            true,
                                        ),
                                        W::call("$fs_define_literal_method_named"),
                                    ]
                                }
                                PropertyName::Computed(expr) => {
                                    vec![
                                        ..target_get(),
                                        ..self.translate_expression(expr, true),
                                        W::call("$ToPropertyKey"),
                                        ..self.translate_async_function(
                                            None,
                                            method_definition.parameters(),
                                            method_definition.body(),
                                            true,
                                        ),
                                        W::call("$fs_define_literal_method"),
                                    ]
                                }
                            }
                        }
                    }
                }
                PropertyDefinition::SpreadObject(expression) => vec![
                    ..self.translate_expression(expression, true),
                    W::local_set(&temp),
                    ..target_get(),
                    W::local_get(&temp),
                    W::call("$fs_copy_literal_spread"),
                    W::ref_null_any(),
                    W::local_set(&temp),
                ],
                PropertyDefinition::CoverInitializedName(_, _) => todo!(),
            };
            instructions.append(&mut instr);
        }

        if has_object_spread {
            let exception = self.current_function().add_local("$object-spread-exception", WasmType::Anyref);
            let mut cleanup_on_throw = vec![W::local_set(&exception)];
            cleanup_on_throw.extend([
                W::ref_null(WasmType::ref_null("$Object")),
                W::local_set(&new_instance),
                W::ref_null_any(),
                W::local_set(&temp),
            ]);
            for scratch in &spread_scratch {
                cleanup_on_throw.extend([W::ref_null_any(), W::local_set(scratch)]);
            }
            cleanup_on_throw.extend([
                W::local_get(&exception),
                W::ref_null_any(),
                W::local_set(&exception),
                W::throw("$JSException"),
            ]);
            // The generator continuation splitter cannot yet resume multiple
            // yields within a cleanup try. In suspending functions retain at
            // most the most recent partial literal per site until overwrite or
            // activation completion; normal completion still clears it.
            if !is_suspending_function {
                instructions = vec![W::r#try(instructions, vec![("$JSException".into(), cleanup_on_throw)], None)];
            }

            // Keep the expression result on the operand stack while releasing
            // the temporary roots. A suspending literal keeps these locals
            // alive until this point so yield/await can snapshot the partial
            // target and any computed key/value still in use.
            if will_use_return { instructions.extend(target_get()); }
            instructions.extend([
                W::ref_null(WasmType::ref_null("$Object")),
                W::local_set(&new_instance),
                W::ref_null_any(),
                W::local_set(&temp),
            ]);
            for scratch in &spread_scratch {
                instructions.extend([W::ref_null_any(), W::local_set(scratch)]);
            }
        } else if will_use_return {
            instructions.extend(target_get());
        }

        instructions
    }

    fn translate_new(&mut self, new: &New, will_use_return: bool) -> InstructionsList {
        let depth = self.new_scratch_depth;
        self.new_scratch_depth += 1;
        // Large initializer functions can have thousands of constructor sites.
        // Scratch is live only while evaluating this expression; nested new
        // expressions need distinct slots, sequential sites can share them.
        let pooled = !self.prelude && self.current_function().locals.len() >= 1024;
        let scratch = |this: &mut Self, stem: &str, ty: WasmType| {
            if pooled {
                let name = format!("$fs_new_scratch_{depth}_{}", stem.trim_start_matches('$'));
                this.current_function().add_local_exact(&name, ty);
                name
            } else { this.current_function().add_local(stem, ty).to_string() }
        };
        let new_instance = scratch(self,
            "$new_instance",
            WasmType::Ref("$Object".into(), Nullable::True),
        );
        let metadata = scratch(self,
            "$metadata",
            WasmType::Ref("$FunctionMetadata".into(), Nullable::True),
        );
        let constructor = scratch(self,
            "$constructor",
            WasmType::Ref("$Function".into(), Nullable::True),
        );
        let defer_receiver = scratch(self,"$defer_receiver", WasmType::I32);

        if self.prelude {
            let result = self.translate_uncached_new(new, will_use_return, new_instance, metadata, constructor, defer_receiver);
            self.new_scratch_depth -= 1;
            return result;
        }
        let site_local = scratch(self, "$new_site", WasmType::ref_null("$NewSite"));
        let prototype_instructions = self.cached_new_setup(
            &constructor, &new_instance, &metadata, &defer_receiver, &site_local,
        );
        let instance_ref_cast = vec![W::ref_cast(WasmType::r#ref("$Object"))];
        let returned = scratch(self, "$new_constructor_result", WasmType::Anyref);
        let mut result = vec![
            ..self.translate_call(
                new.call(),
                W::local_get(&new_instance),
                W::local_get(&metadata),
                Some(prototype_instructions),
                true,
                None,
            ),
            W::local_set(&returned),
            W::local_get(&defer_receiver),
            W::r#if(
                vec![],
                Some(vec![
                    W::local_get(&returned),
                    W::local_get(&new_instance),
                    ..instance_ref_cast,
                    W::call("$constructor_result"),
                    W::local_set(&returned),
                ]),
            ),
            W::local_get(&returned),
        ];

        if !will_use_return {
            result.push(W::Drop)
        }

        self.new_scratch_depth -= 1;
        result
    }

    /// Shared native constructor cache. Run after argument evaluation, which
    /// may mutate the constructor's prototype. Derived/Proxy allocation and
    /// mutable-prototype invalidation keep the runtime's general fallback.
    fn cached_new_setup(
        &mut self,
        constructor: &str,
        new_instance: &str,
        metadata: &str,
        defer_receiver: &str,
        site_local: &str,
    ) -> InstructionsList {
        // An ordinary construction takes the prototype and the metadata from
        // the site's cache (`fs_new_instance`); a derived or Proxy
        // constructor creates its receiver itself.
        let site = format!("$fs_new_site_{}_{}", self.tagged_template_namespace, self.new_sites);
        self.new_sites += 1;
        self.module.globals.insert(site.clone().into(), Global {
            name: site.clone().into(),
            ty: WasmType::ref_null("$NewSite"),
            init: vec![W::ref_null(WasmType::ref_null("$NewSite"))],
            mutable: true,
        });
        // The hit for a constructor whose prototype never changes (a class's)
        // is inline: compare the constructor, allocate, set the prototype.
        vec![
            W::call("$fs_require_constructor"),
            W::local_tee(constructor),
            W::ref_cast(WasmType::r#ref("$Function")),
            W::call("$fs_should_defer_receiver_allocation"),
            W::local_set(defer_receiver),
            W::local_get(defer_receiver),
            W::I32Eqz,
            W::r#if(
                vec![
                    W::global_get(&site),
                    W::ref_test(WasmType::r#ref("$NewSite")),
                    W::I32Eqz,
                    W::r#if(vec![W::call("$fs_new_site"), W::global_set(&site)], None),
                    W::global_get(&site),
                    W::local_tee(site_local),
                    W::struct_get("$NewSite", "$fast"),
                    W::local_get(constructor),
                    W::RefEq,
                    W::r#if(
                        vec![
                            W::call("$create_object"),
                            W::local_tee(new_instance),
                            W::local_get(site_local),
                            W::struct_get("$NewSite", "$prototype"),
                            W::struct_set("$Object", "$own_prototype"),
                        ],
                        Some(vec![
                            W::local_get(site_local),
                            W::local_get(constructor),
                            W::call("$fs_new_instance"),
                            W::local_set(new_instance),
                        ]),
                    ),
                    W::local_get(site_local),
                    W::struct_get("$NewSite", "$metadata"),
                    W::local_set(metadata),
                ],
                Some(vec![
                    W::ref_null(WasmType::ref_null("$Object")),
                    W::local_set(new_instance),
                    W::local_get(constructor),
                    W::ref_cast(WasmType::r#ref("$Function")),
                    W::call("$fs_create_constructor_metadata"),
                    W::local_set(metadata),
                ]),
            ),
        ]
    }

    /// `new` without a site cache: the prototype looked up and the metadata
    /// allocated per construction.
    fn translate_uncached_new(
        &mut self,
        new: &New,
        will_use_return: bool,
        new_instance: String,
        metadata: String,
        constructor: String,
        defer_receiver: String,
    ) -> InstructionsList {
        let prototype_local = self.current_function().add_local("$prototype", WasmType::Anyref);
        let instance_ref_cast = vec![W::ref_cast(WasmType::r#ref("$Object"))];
        let prototype_instructions = vec![
            W::call("$fs_require_constructor"),
            W::local_tee(&constructor),
            W::ref_cast(WasmType::r#ref("$Function")),
            W::call("$fs_should_defer_receiver_allocation"),
            W::local_set(&defer_receiver),
            W::local_get(&defer_receiver),
            W::I32Eqz,
            W::r#if(
                vec![
                    W::local_get(&constructor),
                    W::ref_cast(WasmType::r#ref("$Function")),
                    W::call("$fs_constructor_prototype"),
                    W::local_set(&prototype_local),
                    W::call("$create_object"),
                    W::local_set(&new_instance),
                    W::local_get(&new_instance),
                    ..instance_ref_cast.clone(),
                    W::local_get(&prototype_local),
                    W::call("$initialize_instance_prototype"),
                ],
                Some(vec![
                    W::ref_null(WasmType::ref_null("$Object")),
                    W::local_set(&new_instance),
                ]),
            ),
            W::local_get(&constructor),
            W::ref_cast(WasmType::r#ref("$Function")),
            W::call("$fs_create_constructor_metadata"),
            W::local_set(&metadata),
        ];
        let returned = self.current_function().add_local("$new_constructor_result", WasmType::Anyref);
        let mut result = vec![
            ..self.translate_call(
                new.call(),
                W::local_get(&new_instance),
                W::local_get(&metadata),
                Some(prototype_instructions),
                true,
                None,
            ),
            W::local_set(&returned),
            W::local_get(&defer_receiver),
            W::r#if(
                vec![],
                Some(vec![
                    W::local_get(&returned),
                    W::local_get(&new_instance),
                    ..instance_ref_cast,
                    W::call("$constructor_result"),
                    W::local_set(&returned),
                ]),
            ),
            W::local_get(&returned),
        ];
        if !will_use_return {
            result.push(W::Drop)
        }
        result
    }

    fn translate_arrow_function(&mut self, function: &ArrowFunction) -> InstructionsList {
        let captures_lexical_context = Self::arrow_contains_lexical_context(function.parameters())
            || Self::arrow_contains_lexical_context(function.body());
        // Direct eval code in the arrow may read new.target too.
        let captures_new_target = [
            boa_ast::operations::ContainsSymbol::NewTarget,
            boa_ast::operations::ContainsSymbol::DirectEval,
        ]
        .iter()
        .any(|symbol| {
            boa_ast::operations::contains(function.parameters(), *symbol)
                || boa_ast::operations::contains(function.body(), *symbol)
        });
        let in_derived_constructor = self
            .derived_constructor_frames
            .last()
            .copied()
            .unwrap_or(false);
        let in_lexical_cell = self
            .derived_lexical_context_frames
            .last()
            .copied()
            .unwrap_or(false);
        let capture_derived_context = captures_lexical_context
            && (in_derived_constructor || in_lexical_cell || captures_new_target);
        let bind_instructions = if in_derived_constructor && captures_lexical_context {
            vec![
                W::local_get("$__fs_derived_this_cell"),
                W::local_get("$this"),
                W::local_get("$__fs_derived_this_initialized"),
                W::local_get("$new_target"),
                W::call("$fs_ensure_derived_this_cell"),
                W::local_set("$__fs_derived_this_cell"),
                W::local_get("$__fs_derived_this_cell"),
                W::call("$bind_derived_this_cell"),
            ]
        } else if in_lexical_cell && captures_lexical_context {
            vec![W::local_get("$this"), W::call("$bind_derived_this_cell")]
        } else if captures_new_target {
            vec![
                self.lexical_arrow_captured_this(),
                self.new_target_value(),
                W::call("$fs_create_lexical_arrow_context"),
                W::call("$bind_derived_this_cell"),
            ]
        } else if !captures_lexical_context && (in_derived_constructor || in_lexical_cell) {
            Vec::new()
        } else {
            vec![self.lexical_arrow_captured_this(), W::call("$bind_this")]
        };
        self.pending_derived_arrow_context = capture_derived_context;
        self.set_pending_body_scope(function.parameters(), function.scopes());
        vec![
            ..self.translate_function_body(
                function.name(),
                function.parameters(),
                function.body(),
                false,
                false,
                false,
                false,
                false,
            ),
            W::global_get("$current_home_object"),
            // translate_function_body has already set the arrow's strict bit.
            W::call("$fs_set_function_home_object"),
            ..bind_instructions,
            W::call("$fs_nonconstructible_without_prototype"),
        ]
    }

    fn translate_update(&mut self, update: &Update, will_use_return: bool) -> InstructionsList {
        use boa_ast::expression::operator::update::UpdateOp;

        if let UpdateTarget::AnnexBCall(lhs) = update.target() {
            let mut result = self.translate_expression(lhs, true);
            result.extend([
                W::Drop,
                W::call("$fs_annexb_call_assignment_error"),
                W::throw("$JSException"),
            ]);
            return result;
        }

        let var = self.current_function().add_local("$var", WasmType::Anyref);
        let var_pre = self
            .current_function()
            .add_local("$var_pre", WasmType::Anyref);

        // Read and write the same evaluated reference. In particular,
        // array[++index]++ must not increment index again during the store.
        let target = match update.target() {
            UpdateTarget::Identifier(identifier) => AssignTarget::Identifier(*identifier),
            UpdateTarget::PropertyAccess(access) => AssignTarget::Access(access.clone()),
            UpdateTarget::AnnexBCall(_) => unreachable!("handled above"),
        };
        let (prefix, fetch_instructions, save_instructions) =
            self.assignment_reference(&target, &var, true);

        let instruction = match update.op() {
            UpdateOp::IncrementPost => W::call("$increment_number"),
            UpdateOp::IncrementPre => W::call("$increment_number"),
            UpdateOp::DecrementPost => W::call("$decrement_number"),
            UpdateOp::DecrementPre => W::call("$decrement_number"),
        };

        let mut result = vec![..prefix, ..fetch_instructions];
        // Only a used postfix result needs the pre-update numeric value. A
        // prefix or discarded result lets the update helper coerce once,
        // preserving the common numeric-loop fast path.
        if will_use_return && matches!(update.op(), UpdateOp::IncrementPost | UpdateOp::DecrementPost) {
            result.push(W::call("$ToNumeric"));
        }
        result.extend(vec![
            W::local_tee(&var_pre), instruction, W::local_set(&var), ..save_instructions,
        ]);

        if will_use_return {
            match update.op() {
                UpdateOp::IncrementPre | UpdateOp::DecrementPre => result.push(W::local_get(&var)),
                UpdateOp::IncrementPost | UpdateOp::DecrementPost => {
                    result.push(W::local_get(&var_pre))
                }
            }
        }

        return result;
    }

    // Resolve a reference before evaluating the RHS. In particular, x[i] =
    // f(++i) must write the original index, and compound assignments must not
    // evaluate their receiver/index twice.
    fn assignment_reference(&mut self, target: &AssignTarget, value: &str, will_read: bool)
        -> (InstructionsList, InstructionsList, InstructionsList)
    {
        use boa_ast::expression::access::PropertyAccessField;
        match target {
            AssignTarget::Identifier(identifier) => {
                let global = self.resolves_globally(identifier);
                let offset = self.add_identifier(identifier);
                let reference = self.current_function().add_local("$binding_reference",
                    WasmType::Ref("$Scope".into(), Nullable::True));
                let resolve = if global {
                    vec![self.module.data_address(offset), W::call("$fs_global_resolve_binding"), W::local_set(&reference)]
                } else {
                    vec![W::local_get("$scope"), self.module.data_address(offset), W::call("$fs_resolve_binding"), W::local_set(&reference)]
                };
                (resolve,
                 vec![W::local_get(&reference), self.module.data_address(offset), W::call("$fs_get_binding_reference")],
                 vec![W::local_get(&reference), self.module.data_address(offset), W::local_get(value), W::call("$fs_put_binding_reference")])
            }
            AssignTarget::Access(PropertyAccess::Simple(access)) => {
                let receiver = self.current_function().add_local("$receiver", WasmType::Anyref);
                let mut prefix = self.translate_expression(access.target(), true);
                prefix.push(W::local_set(&receiver));
                match access.field() {
                    PropertyAccessField::Const(symbol) => {
                        let offset = self.add_symbol(*symbol);
                        (prefix,
                         vec![W::local_get(&receiver), self.module.data_address(offset), W::call("$fs_read_named_property")],
                         vec![W::local_get(&receiver), self.module.data_address(offset), W::local_get(value), W::call("$set_property_value")])
                    }
                    PropertyAccessField::Expr(expression) => {
                        let key = self.current_function().add_local("$key", WasmType::Anyref);
                        prefix.extend(self.translate_expression(expression, true));
                        prefix.push(W::local_set(&key));
                        // The key local is written only by the key expression, so it
                        // stays an unboxed number where the expression is numeric. A
                        // compound assignment or update converts an object key once,
                        // into a separate local, and reads and writes through that
                        // local only on the non-numeric path.
                        // A key expression that cannot produce an object (a literal, a unary,
                        // update or non-logical binary expression) needs no conversion, so the
                        // compound path stays the plain one for it.
                        if will_read && !Self::yields_primitive_key(expression) {
                            let numeric = self.current_function().add_local("$key_numeric", WasmType::I32);
                            let converted = self.current_function().add_local("$key_converted", WasmType::Anyref);
                            let read_value = self.current_function().add_local("$key_read_value", WasmType::Anyref);
                            prefix.extend([
                                W::local_get(&key),
                                W::ref_test(WasmType::r#ref("$Number")),
                                W::local_set(&numeric),
                            ]);
                            // The first access of the compound converts a non-numeric key,
                            // once; the write then uses the converted key.
                            let read = vec![
                                W::local_get(&numeric),
                                W::r#if(
                                    vec![
                                        W::local_get(&receiver),
                                        W::local_get(&key),
                                        W::call("$get_property_or_array_value"),
                                        W::local_set(&read_value),
                                    ],
                                    Some(vec![
                                        W::local_get(&receiver),
                                        W::local_get(&key),
                                        W::call("$fs_reference_key"),
                                        W::local_set(&converted),
                                        W::local_get(&receiver),
                                        W::local_get(&converted),
                                        W::call("$get_property_or_array_value"),
                                        W::local_set(&read_value),
                                    ]),
                                ),
                                W::local_get(&read_value),
                            ];
                            let write = vec![
                                W::local_get(&numeric),
                                W::r#if(
                                    vec![
                                        W::local_get(&receiver),
                                        W::local_get(&key),
                                        W::local_get(value),
                                        W::call("$set_property_or_array_value"),
                                    ],
                                    Some(vec![
                                        W::local_get(&receiver),
                                        W::local_get(&converted),
                                        W::local_get(value),
                                        W::call("$set_property_or_array_value"),
                                    ]),
                                ),
                            ];
                            return (prefix, read, write);
                        }
                        (prefix,
                         vec![W::local_get(&receiver), W::local_get(&key), W::call("$get_property_or_array_value")],
                         vec![W::local_get(&receiver), W::local_get(&key), W::local_get(value), W::call("$set_property_or_array_value")])
                    }
                }
            }
            AssignTarget::Access(PropertyAccess::Super(access)) => {
                let receiver = self
                    .current_function()
                    .add_local("$super_receiver", WasmType::Anyref);
                let base = self
                    .current_function()
                    .add_local("$super_base", WasmType::Anyref);
                let mut prefix = vec![
                    ..self.derived_this_access_value(),
                    W::local_set(&receiver),
                ];
                match access.field() {
                    PropertyAccessField::Const(symbol) => {
                        let key = self.add_symbol(*symbol);
                        prefix.extend([W::call("$get_super"), W::local_set(&base)]);
                        (
                            prefix,
                            vec![
                                W::local_get(&base),
                                self.module.data_address(key),
                                W::local_get(&receiver),
                                W::call("$fs_get_named_property_with_receiver"),
                            ],
                            vec![
                                W::local_get(&base),
                                self.module.data_address(key),
                                W::local_get(&receiver),
                                W::local_get(value),
                                W::call("$fs_set_named_super_property"),
                            ],
                        )
                    }
                    PropertyAccessField::Expr(expression) => {
                        let key = self
                            .current_function()
                            .add_local("$super_key", WasmType::Anyref);
                        prefix.extend(self.translate_expression(expression, true));
                        prefix.extend([
                            W::local_set(&key),
                            W::call("$get_super"),
                            W::local_set(&base),
                        ]);
                        if will_read {
                            prefix.extend([
                                W::local_get(&key),
                                W::call("$ToPropertyKey"),
                                W::local_set(&key),
                            ]);
                        }
                        let mut write = vec![W::local_get(&base), W::local_get(&key)];
                        if !will_read {
                            write.push(W::call("$ToPropertyKey"));
                        }
                        write.extend([
                            W::local_get(&receiver),
                            W::local_get(value),
                            W::call("$fs_set_super_property"),
                        ]);
                        (
                            prefix,
                            vec![
                                W::local_get(&base),
                                W::local_get(&key),
                                W::local_get(&receiver),
                                W::call("$fs_get_property_with_receiver"),
                            ],
                            write,
                        )
                    }
                }
            }
            AssignTarget::Access(PropertyAccess::Private(access)) => {
                let receiver = self.current_function().add_local("$private_assignment_receiver", WasmType::Anyref);
                let environment = self.current_function().add_local(
                    "$private_assignment_environment",
                    WasmType::Ref("$PrivateEnvironment".into(), Nullable::False),
                );
                let (depth, slot) = self
                    .resolve_private_name(access.field().description())
                    .expect("private assignment has a lexically validated declaration");
                let mut prefix = self.translate_expression(access.target(), true);
                prefix.push(W::local_set(&receiver));
                prefix.extend(self.private_environment_instructions(depth));
                prefix.push(W::local_set(&environment));
                (
                    prefix,
                    vec![
                        W::local_get(&receiver),
                        W::local_get(&environment),
                        W::i32_const(slot),
                        W::call("$fs_get_private_field"),
                    ],
                    vec![
                        W::local_get(&receiver),
                        W::local_get(&environment),
                        W::i32_const(slot),
                        W::local_get(value),
                        W::call("$fs_set_private_field"),
                        // The setter returns the stored value; the assigned
                        // value is kept in `value`, so nothing may stay on
                        // the stack (it breaks conditional `if` bodies).
                        W::Drop,
                    ],
                )
            }
            AssignTarget::Access(access) => (vec![], self.translate_property_access(access, None),
                self.translate_property_access(access, Some(vec![W::local_get(value)]))),
            AssignTarget::Pattern(_) => unreachable!(),
            AssignTarget::AnnexBCall(_) => unreachable!("Annex B call targets do not form references"),
        }
    }

    fn translate_assign(&mut self, assign: &Assign, will_use_return: bool) -> InstructionsList {
        use boa_ast::expression::operator::assign::AssignOp;
        if let AssignTarget::AnnexBCall(lhs) = assign.lhs() {
            let mut result = self.translate_expression(lhs, true);
            result.extend([
                W::Drop,
                W::call("$fs_annexb_call_assignment_error"),
                W::throw("$JSException"),
            ]);
            return result;
        }
        let value = self.current_function().add_local("$assigned", WasmType::Anyref);
        let mut result;
        if let AssignTarget::Pattern(pattern) = assign.lhs() {
            result = self.translate_expression(assign.rhs(), true);
            result.push(W::local_set(&value));
            result.extend(self.translate_pattern(vec![W::local_get(&value)], vec![W::ref_null_any()], pattern, None));
        } else {
            let will_read = !matches!(assign.op(), AssignOp::Assign);
            let (prefix, read, write) =
                self.assignment_reference(assign.lhs(), &value, will_read);
            result = prefix;
            if matches!(assign.op(), AssignOp::Assign) {
                result.extend(self.translate_assignment_rhs(assign.lhs(), assign.rhs()));
                result.push(W::local_set(&value));
                result.extend(write);
            } else if matches!(assign.op(), AssignOp::BoolAnd | AssignOp::BoolOr | AssignOp::Coalesce) {
                result.extend(read);
                result.push(W::local_tee(&value));
                match assign.op() {
                    AssignOp::BoolAnd => result.push(W::call("$cast_ref_to_i32_bool")),
                    AssignOp::BoolOr => result.extend([W::call("$cast_ref_to_i32_bool"), W::I32Eqz]),
                    _ => result.push(W::call("$is_null_or_undefined")),
                }
                let mut body = self.translate_assignment_rhs(assign.lhs(), assign.rhs());
                body.push(W::local_set(&value));
                body.extend(write);
                result.push(W::r#if(body, None));
            } else {
                result.extend(read);
                result.push(W::local_set(&value));
                let rhs = self.current_function().add_local("$rhs", WasmType::Anyref);
                result.extend(self.translate_expression(assign.rhs(), true));
                result.push(W::local_set(&rhs));
                let bitwise_op = match assign.op() {
                    AssignOp::And => Some(0),
                    AssignOp::Or => Some(1),
                    AssignOp::Xor => Some(2),
                    AssignOp::Shl => Some(3),
                    AssignOp::Shr => Some(4),
                    AssignOp::Ushr => Some(5),
                    _ => None,
                };
                if let Some(operation) = bitwise_op {
                    result.extend([
                        W::local_get(&value),
                        W::local_get(&rhs),
                        W::call(Self::bitwise_helper(operation)),
                    ]);
                } else {
                    result.extend([
                        W::local_get(&value),
                        W::local_get(&rhs),
                        W::call(match assign.op() {
                            AssignOp::Add => "$add",
                            AssignOp::Sub => "$sub",
                            AssignOp::Mul => "$mul",
                            AssignOp::Exp => "$exp",
                            AssignOp::Div => "$div",
                            AssignOp::Mod => "$mod_op",
                            _ => todo!("assignment operator {:?}", assign.op()),
                        }),
                    ]);
                }
                result.push(W::local_set(&value));
                result.extend(write);
            }
        }
        if will_use_return { result.push(W::local_get(&value)); }
        result
    }

    fn translate_assignment_rhs(
        &mut self,
        target: &AssignTarget,
        rhs: &Expression,
    ) -> InstructionsList {
        let name = match target {
            AssignTarget::Identifier(identifier)
                if Self::is_anonymous_function_definition(rhs) =>
            {
                Some(self.interner.resolve_expect(identifier.sym()).to_string())
            }
            _ => None,
        };
        if let Some(name) = name {
            self.translate_named_evaluation(rhs, &name)
        } else {
            self.translate_expression(rhs, true)
        }
    }

    fn translate_named_evaluation(
        &mut self,
        expression: &Expression,
        name: &str,
    ) -> InstructionsList {
        // Boa's cover grammar names an arrow in an array-pattern default when
        // the pattern is parsed, so such an arrow is not "anonymous" to the
        // AST but still needs the runtime name set here.
        if !Self::is_anonymous_function_definition(expression)
            && !Self::is_parse_named_arrow(expression)
        {
            return self.translate_expression(expression, true);
        }
        let mut definition = expression;
        while let Expression::Parenthesized(parenthesized) = definition {
            definition = parenthesized.expression();
        }
        if let Expression::ClassExpression(class) = definition {
            if class.name().is_none() {
                return self.translate_class(
                    class.source_span(),
                    class.name(),
                    class.super_ref(),
                    class.constructor(),
                    class.elements(),
                    true,
                    Some(name),
                    None,
                );
            }
        }
        let mut result = self.translate_expression(expression, true);
        let (offset, length) = self.insert_data_string(name);
        result.extend([
            self.module.data_address(offset),
            W::i32_const(length),
            W::call("$new_static_string"),
            W::call("$fs_set_function_name"),
        ]);
        result
    }

    // NamedEvaluation of a field initializer: an anonymous function value takes
    // the field's name ("#x" for a private field). Computed names are not named
    // here.
    fn field_initializer_naming(&mut self, expression: Option<&Expression>, name: Option<String>) -> InstructionsList {
        let (Some(expression), Some(name)) = (expression, name) else {
            return Vec::new();
        };
        if !(Self::is_anonymous_function_definition(expression) || Self::is_parse_named_arrow(expression)) {
            return Vec::new();
        }
        let (offset, length) = self.insert_data_string(&name);
        vec![
            self.module.data_address(offset),
            W::i32_const(length),
            W::call("$new_static_string"),
            W::call("$fs_set_function_name"),
        ]
    }

    // A declared function's closure is created without a name; its name is the
    // binding identifier (ECMAScript InstantiateFunctionObject).
    fn with_declared_function_name(&mut self, mut creation: InstructionsList, name: &Identifier) -> InstructionsList {
        let text = self.interner.resolve_expect(name.sym()).to_string();
        let (offset, length) = self.insert_data_string(&text);
        creation.extend([
            self.module.data_address(offset),
            W::i32_const(length),
            W::call("$new_static_string"),
            W::call("$fs_set_function_name"),
        ]);
        creation
    }

    fn translate_named_evaluation_with_key(
        &mut self,
        expression: &Expression,
        key_local: &str,
        value_local: &str,
    ) -> InstructionsList {
        if !Self::is_anonymous_function_definition(expression) {
            return vec![
                ..self.translate_expression(expression, true),
                W::local_set(value_local),
            ];
        }
        let mut definition = expression;
        while let Expression::Parenthesized(parenthesized) = definition {
            definition = parenthesized.expression();
        }
        if let Expression::ClassExpression(class) = definition {
            if class.name().is_none() {
                let mut result = self.translate_class(
                    class.source_span(),
                    class.name(),
                    class.super_ref(),
                    class.constructor(),
                    class.elements(),
                    true,
                    None,
                    Some(key_local),
                );
                result.push(W::local_set(value_local));
                return result;
            }
        }
        vec![
            ..self.translate_expression(expression, true),
            W::local_set(value_local),
            W::local_get(value_local),
            // This branch only handles anonymous function definitions; class
            // expressions returned above. Narrow the Anyref temporary for the
            // Function-typed naming helper.
            W::ref_cast(WasmType::r#ref("$Function")),
            W::local_get(key_local),
            W::i32_const(0),
            W::call("$fs_literal_function_name"),
        ]
    }
    fn translate_static_initialization_expression(
        &mut self,
        expression: &Expression,
    ) -> InstructionsList {
        let previous = self.in_static_initialization;
        let previous_frame = self.static_initialization_frame;
        self.in_static_initialization = true;
        self.static_initialization_frame = self.function_stack.len();
        let enclosing = std::mem::replace(&mut self.in_field_initializer, true);
        self.derived_constructor_frames.push(false);
        self.derived_lexical_context_frames.push(false);
        self.derived_super_cell_frames.push(false);
        let result = self.translate_expression(expression, true);
        self.derived_super_cell_frames.pop();
        self.derived_lexical_context_frames.pop();
        self.derived_constructor_frames.pop();
        self.in_field_initializer = enclosing;
        self.in_static_initialization = previous;
        self.static_initialization_frame = previous_frame;
        result
    }

    fn is_class_expression(expression: &Expression) -> bool {
        match expression {
            Expression::Parenthesized(parenthesized) => {
                Self::is_class_expression(parenthesized.expression())
            }
            Expression::ClassExpression(_) => true,
            _ => false,
        }
    }

    // Whether an expression's value is always a primitive, so that ToPropertyKey
    // on it has no observable effect.
    fn yields_primitive_key(expression: &Expression) -> bool {
        match expression {
            Expression::Literal(_) | Expression::Unary(_) | Expression::Update(_) => true,
            Expression::Binary(binary) => !matches!(binary.op(), BinaryOp::Logical(_)),
            Expression::Parenthesized(parenthesized) => {
                Self::yields_primitive_key(parenthesized.expression())
            }
            _ => false,
        }
    }

    // An arrow can only carry a name that the parser assigned by naming (it
    // has no binding identifier of its own).
    fn is_parse_named_arrow(expression: &Expression) -> bool {
        match expression {
            Expression::Parenthesized(parenthesized) => {
                Self::is_parse_named_arrow(parenthesized.expression())
            }
            Expression::ArrowFunction(function) => function.name().is_some(),
            Expression::AsyncArrowFunction(function) => function.name().is_some(),
            _ => false,
        }
    }

    fn is_anonymous_function_definition(expression: &Expression) -> bool {
        match expression {
            Expression::Parenthesized(parenthesized) => {
                Self::is_anonymous_function_definition(parenthesized.expression())
            }
            Expression::FunctionExpression(function) => function.name().is_none(),
            Expression::ArrowFunction(function) => function.name().is_none(),
            Expression::AsyncArrowFunction(function) => function.name().is_none(),
            Expression::ClassExpression(class) => class.name().is_none(),
            Expression::GeneratorExpression(function) => function.name().is_none(),
            Expression::AsyncFunctionExpression(function) => function.name().is_none(),
            Expression::AsyncGeneratorExpression(function) => function.name().is_none(),
            _ => false,
        }
    }

    /// The operand of `typeof`, evaluated as typeof does: an unresolvable
    /// name reads as undefined instead of throwing.
    fn translate_typeof_operand(&mut self, target: &Expression) -> InstructionsList {
        let mut target = self.translate_expression(target, true);
        if let Some(W::Call(name)) = target.last().clone() {
            if name == "$get_variable" {
                target.pop();
                target.push(W::call("$get_variable_for_typeof"));
            } else if name == "$fs_global_get" {
                target.pop();
                target.push(W::call("$fs_global_typeof"));
            }
        }
        target
    }

    /// `typeof x` compared with a string literal, in either order: the
    /// operand of typeof and the literal's text.
    fn typeof_comparison<'e>(&self, lhs: &'e Expression, rhs: &'e Expression) -> Option<(&'e Expression, String)> {
        use boa_ast::expression::operator::unary::UnaryOp;
        let unwrap = |mut expression: &'e Expression| {
            while let Expression::Parenthesized(parenthesized) = expression {
                expression = parenthesized.expression();
            }
            expression
        };
        let (lhs, rhs) = (unwrap(lhs), unwrap(rhs));
        let typeof_target = |expression: &'e Expression| match expression {
            Expression::Unary(unary) if unary.op() == UnaryOp::TypeOf => Some(unary.target()),
            _ => None,
        };
        let literal = |expression: &Expression| match expression {
            Expression::Literal(Literal::String(sym)) => Some(self.interner.resolve_expect(*sym).to_string()),
            _ => None,
        };
        match (typeof_target(lhs), literal(rhs), literal(lhs), typeof_target(rhs)) {
            (Some(target), Some(name), _, _) | (_, _, Some(name), Some(target)) => Some((target, name)),
            _ => None,
        }
    }

    /// An operand that is exactly undefined (`None`) or an i31 immediate
    /// (null 2, true 1, false 0) as lowering emits them.
    fn immediate_operand(code: &[W]) -> Option<Option<i32>> {
        match code {
            [W::RefNull(WasmType::Anyref)] => Some(None),
            [W::I32Const(value @ 0..=2), W::RefI31] => Some(Some(*value)),
            _ => None,
        }
    }

    fn translate_unary(&mut self, unary: &Unary, will_use_return: bool) -> InstructionsList {
        use boa_ast::expression::access::PropertyAccessField;
        use boa_ast::expression::operator::unary::UnaryOp;

        if let UnaryOp::TypeOf = unary.op() {
            let mut target = self.translate_typeof_operand(unary.target());
            target.push(W::call("$type_of"));
            target
        } else if let UnaryOp::Delete = unary.op() {
            let mut target = unary.target();
            while let Expression::Parenthesized(parenthesized) = target {
                target = parenthesized.expression();
            }
            if let Expression::Optional(optional) = target {
                self.translate_optional(optional, None, true)
            } else if let Expression::Identifier(identifier) = target {
                // Resolve the reference without reading its value: an
                // unresolvable name deletes successfully and declarative
                // bindings cannot be deleted.
                let offset = self.add_identifier(identifier);
                vec![W::local_get("$scope"), self.module.data_address(offset), W::call("$fs_delete_identifier")]
            } else if let Expression::PropertyAccess(PropertyAccess::Simple(access)) = target {
                // Delete the reference without reading it or invoking getters.
                let mut instructions = self.translate_expression(access.target(), true);
                match access.field() {
                    PropertyAccessField::Const(symbol) => {
                        let name = self.interner.resolve_expect(*symbol).to_string();
                        let (offset, length) = self.insert_data_string(&name);
                        instructions.extend([self.module.data_address(offset), W::i32_const(length), W::call("$new_static_string")]);
                    }
                    PropertyAccessField::Expr(expression) => instructions.extend(self.translate_expression(expression, true)),
                }
                instructions.push(W::call("$fs_delete_property_value"));
                instructions
            } else if let Expression::PropertyAccess(PropertyAccess::Super(access)) = target {
                // A SuperReference is never deletable. Evaluate the computed
                // property expression as part of evaluating the reference,
                // but do not convert it to a property key or read the base.
                // Evaluating the reference first reads the `this` binding,
                // which throws in a derived constructor before super() returns.
                let mut instructions = Vec::new();
                if self.derived_constructor_frames.last().copied().unwrap_or(false)
                    || self.uses_derived_lexical_this_cell()
                {
                    instructions.extend(self.derived_this_access_value());
                    instructions.push(W::Drop);
                }
                if let PropertyAccessField::Expr(expression) = access.field() {
                    instructions.extend(self.translate_expression(expression, true));
                    instructions.push(W::Drop);
                }
                instructions.push(W::call("$fs_delete_super_reference"));
                instructions
            } else {
                // Deleting lexical identifiers and private references is
                // outside the generic compiler's supported delete forms.
                assert!(!matches!(target, Expression::Identifier(_) | Expression::PropertyAccess(_)), "unsupported delete reference: {target:?}");
                let mut instructions = self.translate_expression(target, true);
                instructions.extend([W::Drop, W::i32_const(1), W::ref_i31()]);
                instructions
            }
        } else if let (UnaryOp::Minus, Expression::Literal(Literal::Num(_) | Literal::Int(_))) = (unary.op(), unary.target()) {
            // A negative numeric literal is a constant (`-0` included), which the
            // constant-number pool then shares, rather than a negation per evaluation.
            let value = match unary.target() {
                Expression::Literal(Literal::Num(value)) => -*value,
                Expression::Literal(Literal::Int(value)) => -f64::from(*value),
                _ => unreachable!(),
            };
            vec![W::f64_const(value), W::call("$new_number")]
        } else {
            let mut instructions = self.translate_expression(unary.target(), true);
            match unary.op() {
                UnaryOp::Minus => instructions.push(W::call("$op_minus")),
                UnaryOp::Plus => instructions.push(W::call("$ToNumber")),
                UnaryOp::Not => instructions.push(W::call("$logical_not")),
                UnaryOp::Tilde => instructions.push(W::call("$fs_bit_not")),
                UnaryOp::TypeOf => unreachable!(),
                UnaryOp::Delete => unreachable!(),
                UnaryOp::Void => instructions.extend([W::Drop, W::ref_null_any()]),
            }

            instructions
        }
    }

    /// Runtime helper for a binary bitwise operator, numbered as `fs_bitwise`
    /// numbers them. Each takes two evaluated operands.
    fn bitwise_helper(operation: i32) -> &'static str {
        match operation {
            0 => "$fs_bit_and",
            1 => "$fs_bit_or",
            2 => "$fs_bit_xor",
            3 => "$fs_bit_shl",
            4 => "$fs_bit_shr",
            5 => "$fs_bit_ushr",
            _ => unreachable!("bitwise operation {operation}"),
        }
    }

    // RegExpCreate for a literal: the site's global caches the compiled
    // record, so each evaluation allocates only the RegExp object.
    fn translate_regexp_literal(&mut self, literal: &boa_ast::expression::RegExpLiteral) -> InstructionsList {
        // Compatibility syntax adapter; both front ends use one Wasm emitter.
        let literal = oxc::RegExp {
            pattern: self.interner.resolve_expect(literal.pattern()).utf16().to_vec(),
            flags: self.interner.resolve_expect(literal.flags()).utf16().to_vec(),
        };
        self.emit_regexp_literal(&literal)
    }

    fn translate_literal(&mut self, lit: &Literal) -> InstructionsList {
        // println!("translate_literal: {lit:#?}");
        match lit {
            Literal::Num(num) => vec![W::f64_const(*num), W::call("$new_number")],
            Literal::String(s) => {
                // JS strings contain UTF-16 code units, including lone surrogates.
                // Display conversion escapes lone surrogates and changes the value.
                let s = self.interner.resolve_expect(*s).utf16().to_vec();
                let (offset, length) = if s.is_empty() { (-1, 0) } else { self.insert_data(&s) };

                vec![
                    self.module.data_address(offset),
                    W::i32_const(length),
                    W::call("$new_static_string"),
                ]
            }
            Literal::Int(i) => vec![W::f64_const(*i as f64), W::call("$new_number")],
            Literal::BigInt(big_int) => {
                let (sign, digits) = big_int.to_radix_be(10);
                let negative = match sign {
                    num_bigint::Sign::Minus => 1,
                    _ => 0,
                };
                vec![
                    ..digits
                        .iter()
                        .map(|d| W::I32Const(*d as i32))
                        .collect::<InstructionsList>(),
                    W::ArrayNewFixed("$I32Array".into(), digits.len() as u16),
                    W::I32Const(10),
                    W::I32Const(negative),
                    W::call("$bigint_from_digits"),
                ]
            }
            Literal::Bool(b) => vec![
                W::i32_const(if *b { 1 } else { 0 }),
                W::call("$new_boolean"),
            ],
            Literal::Null => vec![W::i32_const(2), W::ref_i31()],
            Literal::Undefined => vec![W::ref_null_any()],
        }
    }

    fn translate_generator_function(
        &mut self,
        name: Option<Identifier>,
        params: &FormalParameterList,
        body: &FunctionBody,
    ) -> InstructionsList {
        if let Some(mut creation) = self.translate_lazy_stub(name.clone(), params, body) {
            creation.push(W::call("$fs_generator_function"));
            return creation;
        }

        let mut result = self.translate_function_body(name, params, body, false, true, false, true, false);
        let added_function_name = self.module.functions().last().unwrap().name.clone();
        self.generator_functions.push(added_function_name.to_string());
        result.push(W::call("$fs_generator_function"));
        result
    }

    fn translate_async_generator_function(
        &mut self,
        name: Option<Identifier>,
        params: &FormalParameterList,
        body: &FunctionBody,
    ) -> InstructionsList {
        if let Some(mut creation) = self.translate_lazy_stub(name.clone(), params, body) {
            creation.push(W::call("$fs_async_generator_function"));
            return creation;
        }

        let next_name = self.next_function_name(name.map(|i| i.to_interned_string(&self.interner)));
        self.async_generator_functions.push(next_name);
        let mut result = self.translate_function_body(name, params, body, false, true, false, true, false);
        let added_function_name = self.module.functions().last().unwrap().name.clone();
        debug_assert!(self.async_generator_functions.iter().any(|n| n == &added_function_name));
        self.generator_functions.push(added_function_name.to_string());
        result.push(W::call("$fs_async_generator_function"));
        result
    }

    fn translate_declaration(&mut self, declaration: &Declaration) -> InstructionsList {
        // println!(
        //     "translate_declaration {}",
        //     declaration.to_interned_string(&self.interner)
        // );
        match declaration {
            Declaration::FunctionDeclaration(decl) => {
                self.set_pending_body_scope(decl.parameters(), decl.scopes());
                let declaration = self.translate_function_generic(
                    Some(decl.name()),
                    decl.parameters(),
                    decl.body(),
                    false,
                );
                let mut declaration = self.with_declared_function_name(declaration, &decl.name());
                // function declaration still needs to be added to the scope if function has a name
                // TODO: declared functions need to be hoisted
                let offset = self.add_identifier(&decl.name());
                let mut result = vec![W::local_get("$scope"), self.module.data_address(offset)];
                result.append(&mut declaration);
                result.append(&mut vec![
                    W::i32_const(VarType::Function.to_i32()),
                    W::call("$declare_variable".to_string()),
                ]);
                result
            }
            Declaration::Lexical(v) => self.translate_lexical(v),
            Declaration::GeneratorDeclaration(generator) => {
                let declaration = self.translate_generator_function(
                    Some(generator.name()),
                    generator.parameters(),
                    generator.body(),
                );
                let mut declaration = self.with_declared_function_name(declaration, &generator.name());
                let offset = self.add_identifier(&generator.name());
                let mut result = vec![W::local_get("$scope"), self.module.data_address(offset)];
                result.append(&mut declaration);
                result.append(&mut vec![
                    W::i32_const(VarType::Function.to_i32()),
                    W::call("$declare_variable".to_string()),
                ]);
                result
            }
            Declaration::AsyncFunctionDeclaration(decl) => {
                let declaration = self.translate_async_function(
                    Some(decl.name()),
                    decl.parameters(),
                    decl.body(),
                    true,
                );
                let mut declaration = self.with_declared_function_name(declaration, &decl.name());
                let offset = self.add_identifier(&decl.name());
                let mut result = vec![W::local_get("$scope"), self.module.data_address(offset)];
                result.append(&mut declaration);
                result.append(&mut vec![
                    W::i32_const(VarType::Function.to_i32()),
                    W::call("$declare_variable".to_string()),
                ]);
                result
            }
            Declaration::AsyncGeneratorDeclaration(generator) => {
                let declaration = self.translate_async_generator_function(
                    Some(generator.name()),
                    generator.parameters(),
                    generator.body(),
                );
                let mut declaration = self.with_declared_function_name(declaration, &generator.name());
                let offset = self.add_identifier(&generator.name());
                let mut result = vec![W::local_get("$scope"), self.module.data_address(offset)];
                result.append(&mut declaration);
                result.append(&mut vec![
                    W::i32_const(VarType::Function.to_i32()),
                    W::call("$declare_variable".to_string()),
                ]);
                result
            }
            Declaration::ClassDeclaration(class) => self.translate_class(
                class.source_span(),
                Some(class.name()),
                class.super_ref(),
                class.constructor(),
                class.elements(),
                false,
                None,
                None,
            ),
        }
    }

    fn additional_functions(&self) -> String {
        "".into()
    }

    pub fn insert_data_string(&mut self, s: &str) -> (i32, i32) {
        if s.is_empty() {
            (-1, 0)
        } else {
            let utf16_string: WString<LittleEndian> = WString::from(s);
            let bytes = utf16_string.into_bytes();
            let value = bytemuck::cast_slice(&bytes);
            self.insert_data(value)
        }
    }
    pub fn insert_data(&mut self, s: &[u16]) -> (i32, i32) {
        let length = s.len();
        let (offset, _) = self.module.add_data_bytes(bytemuck::cast_slice(s));
        (offset as i32, length as i32)
    }

    // The loop head shadows outer names even while the iterable is evaluated.
    fn predeclare_iteration_bindings(&mut self, binding: &Binding, var_type: VarType, localized: bool) -> InstructionsList {
        let helper = if localized { "$fs_predeclare_local_lexical" } else { "$fs_predeclare_lexical" };
        let mut result = vec![];
        for name in boa_ast::operations::bound_names(binding) {
            let offset = self.add_identifier(&name);
            result.extend([
                W::local_get("$scope"), self.module.data_address(offset),
                W::i32_const(var_type.to_i32()), W::call(helper),
            ]);
        }
        result
    }

    /// Push the frame of a for-in/of loop's lexical bindings, which the
    /// caller pops. Returns whether they were renamed (see
    /// `lexicals_localizable`): they must not escape from the iteration scope
    /// nor from the head's TDZ scope, and the loop then evaluates its head
    /// and iterations without environments.
    fn localize_iteration_bindings(
        &mut self,
        initializer: &boa_ast::statement::iteration::IterableLoopInitializer,
        scope: Option<&Scope>,
        head_scope: Option<&Scope>,
    ) -> bool {
        use boa_ast::statement::iteration::IterableLoopInitializer;
        let binding = match initializer {
            IterableLoopInitializer::Let(binding) | IterableLoopInitializer::Const(binding) => binding,
            IterableLoopInitializer::Using(binding) | IterableLoopInitializer::AwaitUsing(binding) => {
                self.push_lexical_shadows(boa_ast::operations::bound_names(binding));
                return false;
            }
            _ => {
                self.push_lexical_shadows([]);
                return false;
            }
        };
        let names = boa_ast::operations::bound_names(binding);
        let head_local = head_scope.is_none_or(|head| names.iter().all(|name| {
            let text = self.interner.resolve_expect(name.sym()).to_string();
            head.get_binding_reference(&text.as_str().into()).is_none_or(|reference| reference.local())
        }));
        if !head_local || !self.lexicals_localizable(scope, &names) {
            self.push_lexical_shadows(names);
            return false;
        }
        self.push_lexical_renames(&names);
        true
    }

    fn translate_for_of_loop(&mut self, for_of_loop: &ForOfLoop) -> InstructionsList {
        let asynchronous = for_of_loop.r#await();
        self.has_async_iteration |= asynchronous;
        self.enter_block();
        let pending_loop_labels = std::mem::take(&mut self.pending_loop_labels);

        let current_loop_break_name = self.current_loop_break_name();
        let current_continue_block_name = self.current_continue_block_name();
        let current_loop_name = self.current_loop_name();

        use boa_ast::declaration::Binding;
        use boa_ast::statement::iteration::IterableLoopInitializer;
        let localized = self.localize_iteration_bindings(
            for_of_loop.initializer(), for_of_loop.scope(), for_of_loop.iterable_scope());
        let target = self.translate_expression(for_of_loop.iterable(), true);
        let lexical = match for_of_loop.initializer() {
            IterableLoopInitializer::Let(binding) => Some((binding, VarType::Let)),
            IterableLoopInitializer::Const(binding) => Some((binding, VarType::Const)),
            IterableLoopInitializer::Using(binding)
            | IterableLoopInitializer::AwaitUsing(binding) => Some((binding, VarType::Const)),
            _ => None,
        };
        let using_resources = matches!(
            for_of_loop.initializer(),
            IterableLoopInitializer::Using(_) | IterableLoopInitializer::AwaitUsing(_)
        );
        let async_resources = matches!(
            for_of_loop.initializer(),
            IterableLoopInitializer::AwaitUsing(_)
        );
        if let Some((binding, _)) = &lexical {
            self.annex_b_lexical_scopes
                .push(boa_ast::operations::bound_names(*binding).into_iter().collect());
        }
        let predeclared = lexical.as_ref().map(|(binding, kind)|
            self.predeclare_iteration_bindings(binding, kind.clone(), localized)).unwrap_or_default();
        let outer = self.current_function().add_local("$for_of_scope", WasmType::r#ref("$Scope"));
        let iterable = self.current_function().add_local("$for_of_iterable", WasmType::Anyref);
        let close_needed = self.current_function().add_local("$for_of_close_needed", WasmType::I32);

        let current = self
            .current_function()
            .add_local("$current", WasmType::Anyref);
        let iterator = self
            .current_function()
            .add_local("$iterator", WasmType::Anyref);
        let iterator_result = self
            .current_function()
            .add_local("$iterator-result", WasmType::Anyref);
        let next_method = self
            .current_function()
            .add_local("$iterator-next", WasmType::Anyref);
        let resource_stack = using_resources.then(|| {
            self.current_function()
                .add_local("$for_of_resources", WasmType::Anyref)
        });

        let initializer = match for_of_loop.initializer() {
            IterableLoopInitializer::Identifier(identifier) => {
                let offset = self.add_identifier(identifier);
                vec![
                    W::local_get("$scope"),
                    self.module.data_address(offset),
                    W::local_get(&current),
                    W::call("$assign_variable"),
                ]
            }
            IterableLoopInitializer::Access(property_access) => {
                self.translate_property_access(property_access, Some(vec![W::local_get(&current)]))
            }
            IterableLoopInitializer::AnnexBCall(expression) => {
                let mut instructions = self.translate_expression(expression, true);
                instructions.extend([
                    W::Drop,
                    W::call("$fs_annexb_call_assignment_error"),
                    W::throw("$JSException"),
                ]);
                instructions
            }
            IterableLoopInitializer::Var(var) => match var.binding() {
                Binding::Identifier(identifier) => {
                    let s = self.interner.resolve(identifier.sym()).unwrap().to_string();
                    let (offset, _) = self.insert_data_string(&s);
                    vec![
                        W::local_get("$scope"),
                        self.module.data_address(offset),
                        W::local_get(&current),
                        W::i32_const(VarType::Var.to_i32()),
                        W::call("$declare_variable"),
                    ]
                }
                Binding::Pattern(pattern) => self.translate_pattern(
                    vec![W::local_get(&current)],
                    vec![W::ref_null_any()],
                    pattern,
                    Some(VarType::Var),
                ),
            },
            IterableLoopInitializer::Let(binding) => match binding {
                Binding::Identifier(identifier) => {
                    let s = self.interner.resolve(identifier.sym()).unwrap().to_string();
                    let (offset, _) = if localized { (self.add_identifier(identifier), 0) } else { self.insert_data_string(&s) };
                    vec![
                        W::local_get("$scope"),
                        self.module.data_address(offset),
                        W::local_get(&current),
                        W::i32_const(VarType::Let.to_i32()),
                        W::call("$declare_variable"),
                    ]
                }
                Binding::Pattern(pattern) => self.translate_pattern(
                    vec![W::local_get(&current)],
                    vec![W::ref_null_any()],
                    pattern,
                    Some(VarType::Let),
                ),
            },
            IterableLoopInitializer::Const(binding) => match binding {
                Binding::Identifier(identifier) => {
                    let s = self.interner.resolve(identifier.sym()).unwrap().to_string();
                    let (offset, _) = if localized { (self.add_identifier(identifier), 0) } else { self.insert_data_string(&s) };
                    vec![
                        W::local_get("$scope"),
                        self.module.data_address(offset),
                        W::local_get(&current),
                        W::i32_const(VarType::Const.to_i32()),
                        W::call("$declare_variable"),
                    ]
                }
                Binding::Pattern(pattern) => self.translate_pattern(
                    vec![W::local_get(&current)],
                    vec![W::ref_null_any()],
                    pattern,
                    Some(VarType::Const),
                ),
            },
            IterableLoopInitializer::Using(Binding::Identifier(identifier)) => {
                let offset = self.add_identifier(identifier);
                let Some(resources) = resource_stack.as_deref() else {
                    unreachable!("using for-of initializer must have an iteration resource stack");
                };
                vec![
                    W::local_get("$scope"), self.module.data_address(offset),
                    W::local_get(resources), W::local_get(&current),
                    W::call("$fs_declare_using"),
                ]
            }
            IterableLoopInitializer::AwaitUsing(Binding::Identifier(identifier)) => {
                let offset = self.add_identifier(identifier);
                let Some(resources) = resource_stack.as_deref() else {
                    unreachable!(
                        "await using for-of initializer must have an iteration resource stack"
                    );
                };
                vec![
                    W::local_get(resources),
                    W::local_get(&current),
                    W::call("$fs_async_resource_scope_add_await"),
                    W::local_set(&current),
                    W::local_get("$scope"),
                    self.module.data_address(offset),
                    W::local_get(&current),
                    W::i32_const(VarType::Const.to_i32()),
                    W::call("$declare_variable"),
                ]
            }
            IterableLoopInitializer::AwaitUsing(Binding::Pattern(_)) => {
                vec![W::call("$fs_unsupported_resource_management")]
            }
            IterableLoopInitializer::Using(Binding::Pattern(_)) => {
                vec![W::call("$fs_unsupported_resource_management")]
            }
            IterableLoopInitializer::Pattern(pattern) => self.translate_pattern(
                vec![W::local_get(&current)],
                vec![W::ref_null_any()],
                pattern,
                None,
            ),
        };

        let step = if asynchronous {
            // ForIn/OfBodyEvaluation awaits each next() result before
            // checking that it is an object.
            vec![
                W::local_get(&iterator), W::local_get(&next_method), W::call("$create_arguments_0"),
                W::call("$fs_async_iterator_call"),
                self.await_marker(true),
                W::call("$fs_async_iterator_result"),
            ]
        } else {
            // IteratorStepValue in one call, which takes Map and Set entries
            // without creating result objects (fs_iterator_step).
            vec![W::local_get(&iterator), W::local_get(&next_method), W::call("$fs_iterator_step")]
        };
        let mut block_instructions = if asynchronous {
            vec![
                ..step,
                W::local_tee(&iterator_result),
                W::call("$is_iterator_done"),
                W::br_if(&current_loop_break_name),
                W::local_get(&iterator_result), W::call("$get_iterator_result_value"), W::local_set(&current),
                W::ref_null_any(), W::local_set(&iterator_result),
                W::i32_const(1), W::local_set(&close_needed),
            ]
        } else {
            vec![
                ..step,
                W::local_tee(&iterator_result),
                W::call("$fs_iterator_step_done"),
                W::br_if(&current_loop_break_name),
                W::local_get(&iterator_result), W::local_set(&current),
                W::ref_null_any(), W::local_set(&iterator_result),
                W::i32_const(1), W::local_set(&close_needed),
            ]
        };
        let mut iteration_instructions = Vec::new();
        if lexical.is_some() {
            if !localized {
                iteration_instructions.extend([
                    W::local_get(&outer), W::call("$new_scope"), W::local_set("$scope"),
                ]);
            }
            iteration_instructions.extend(predeclared.clone());
        }
        if let Some(resources) = &resource_stack {
            iteration_instructions.extend([
                W::call(if async_resources {
                    "$fs_async_resource_scope_create"
                } else {
                    "$fs_create_disposable_resources"
                }),
                W::local_set(resources),
            ]);
            self.resource_stack_locals.push(resources.clone());
            self.resource_stack_async.push(async_resources);
        }
        iteration_instructions.extend(initializer);
        if using_resources {
            // The lexical binding and registered resource record own the
            // value after initialization. Drop this temporary root before
            // user code and any async disposal suspension.
            iteration_instructions.extend([W::ref_null_any(), W::local_set(&current)]);
        }
        self.pending_loop_labels = pending_loop_labels;
        let label_start = self.begin_iteration_body(
            &current_loop_break_name,
            &current_continue_block_name,
        );
        // A return from a for-of body performs IteratorClose. Keeping the
        // ordinary call frame preserves that completion before returning.
        self.tail_call_barrier_depth += 1;
        let body = self.translate_statement(for_of_loop.body());
        self.tail_call_barrier_depth -= 1;
        self.end_iteration_body(label_start);
        iteration_instructions.push(W::block(
            &current_continue_block_name, Signature::default(), body,
        ));
        if let Some(resources) = &resource_stack {
            self.resource_stack_locals.pop();
            self.resource_stack_async.pop();
            iteration_instructions = finally::lower_with_completion_and_value(
                self.current_function(),
                iteration_instructions,
                |function, kind, value| {
                    let disposal = if async_resources {
                        lower_async_resource_scope_disposal(function, resources, kind, value)
                    } else {
                        vec![
                            W::local_get(resources), W::local_get(kind), W::local_get(value),
                            W::call("$fs_dispose_resources"),
                        ]
                    };
                    finally::lower(
                        function,
                        disposal,
                        vec![
                            W::local_get(&outer), W::local_set("$scope"),
                            W::ref_null_any(),
                            W::local_set(resources),
                        ],
                    )
                },
            );
        }
        block_instructions.extend(iteration_instructions);
        block_instructions.extend([
            W::i32_const(0), W::local_set(&close_needed),
            W::local_get(&outer), W::local_set("$scope"), W::br(&current_loop_name),
        ]);

        let mut evaluation = vec![W::i32_const(0), W::local_set(&close_needed)];
        if lexical.is_some() {
            if !localized {
                evaluation.extend([W::local_get(&outer), W::call("$new_scope"), W::local_set("$scope")]);
            }
            evaluation.extend(predeclared);
        }
        evaluation.extend(target);
        evaluation.extend([
            W::local_set(&iterable), W::local_get(&outer), W::local_set("$scope"), W::local_get(&iterable),
            W::call(if asynchronous { "$fs_get_async_iterator" } else { "$get_iterator" }),
            W::local_set(&iterator),
            W::ref_null_any(), W::local_set(&iterable),
            W::local_get(&iterator), W::call("$get_iterator_next_method"), W::local_set(&next_method),
            W::r#loop(
                &current_loop_name,
                vec![W::block(
                    &current_loop_break_name,
                    Signature::default(),
                    block_instructions,
                )],
            ),
        ]);
        // Restore scope and drop roots before invoking user-controlled return.
        // The operand stack keeps the iterator alive until the close finishes.
        // `close_needed` guards IteratorClose for every abrupt exit after an
        // item was obtained, including break and a branch to an outer label.
        // Completion kind 2 is passed only as the original-throw precedence
        // flag; it does not decide whether close is performed.
        let awaits = asynchronous.then(|| (self.await_marker(true), self.await_marker(false)));
        let close = |kind: &str| match &awaits {
            Some((used, dropped)) => async_iterator_close(&iterator, &iterator_result, kind, used, dropped),
            None => vec![
                W::local_get(&iterator), W::ref_null_any(), W::local_set(&iterator),
                W::local_get(kind), W::i32_const(2), W::I32Eq,
                W::call("$fs_iterator_close"),
            ],
        };
        let result = vec![W::local_get("$scope"), W::local_set(&outer),
            ..finally::lower_with_completion(self.current_function(), evaluation, |kind| vec![
                W::local_get(&outer), W::local_set("$scope"),
                W::ref_null_any(), W::local_set(&iterable),
                W::ref_null_any(), W::local_set(&current),
                W::ref_null_any(), W::local_set(&iterator_result),
                W::ref_null_any(), W::local_set(&next_method),
                W::local_get(&close_needed),
                W::r#if(close(kind), Some(vec![W::ref_null_any(), W::local_set(&iterator)])),
            ])];

        self.exit_block();
        if lexical.is_some() {
            self.annex_b_lexical_scopes.pop();
        }
        self.pop_lexical_renames();

        result
    }
    fn translate_for_in_loop(&mut self, for_in_loop: &ForInLoop) -> InstructionsList {
        // TODO: current for..in implementation ignores array indexes at the moment
        self.enter_block();
        let pending_loop_labels = std::mem::take(&mut self.pending_loop_labels);

        let current_loop_break_name = self.current_loop_break_name();
        let current_continue_block_name = self.current_continue_block_name();
        let current_loop_name = self.current_loop_name();

        use boa_ast::declaration::Binding;
        use boa_ast::statement::iteration::IterableLoopInitializer;
        // Annex B.3.5: `for (var x = init in object)` evaluates the initializer
        // once, before the object expression, as `var x = init` would.
        let var_initializer = match for_in_loop.initializer() {
            IterableLoopInitializer::Var(var) if var.init().is_some() => {
                let list = VariableList::new(vec![var.clone()].into_boxed_slice())
                    .expect("a single variable is a valid list");
                self.translate_let_vars(&list, VarType::Var)
            }
            _ => Vec::new(),
        };
        let localized = self.localize_iteration_bindings(
            for_in_loop.initializer(), for_in_loop.scope(), for_in_loop.target_scope());
        let target = self.translate_expression(for_in_loop.target(), true);
        let lexical = match for_in_loop.initializer() {
            IterableLoopInitializer::Let(binding) => Some((binding, VarType::Let)),
            IterableLoopInitializer::Const(binding) => Some((binding, VarType::Const)),
            IterableLoopInitializer::Using(_) => None,
            _ => None,
        };
        if let Some((binding, _)) = &lexical {
            self.annex_b_lexical_scopes
                .push(boa_ast::operations::bound_names(*binding).into_iter().collect());
        }
        let predeclared = lexical.as_ref().map(|(binding, kind)|
            self.predeclare_iteration_bindings(binding, kind.clone(), localized)).unwrap_or_default();
        let outer = self.current_function().add_local("$for_in_scope", WasmType::r#ref("$Scope"));
        let iterable = self.current_function().add_local("$for_in_object", WasmType::Anyref);

        let current = self
            .current_function()
            .add_local("$current", WasmType::Anyref);
        let i = self.current_function().add_local("$i", WasmType::I32);
        let length = self.current_function().add_local("$length", WasmType::I32);
        let has_proxy = self.current_function().add_local("$for_in_has_proxy", WasmType::I32);
        let properties = self.current_function().add_local("$properties", WasmType::Anyref);
        let proxy_iterator = self.current_function().add_local("$for_in_proxy_iterator", WasmType::Anyref);
        // The snapshot path keeps the object so each key can be rechecked.
        let for_in_target = self.current_function().add_local("$for_in_target", WasmType::Anyref);
        let for_in_epoch = self.current_function().add_local("$for_in_epoch", WasmType::I32);

        let initializer = match for_in_loop.initializer() {
            IterableLoopInitializer::Identifier(identifier) => {
                let offset = self.add_identifier(identifier);
                vec![
                    W::local_get("$scope"),
                    self.module.data_address(offset),
                    W::local_get(&current),
                    W::call("$assign_variable"),
                ]
            }
            IterableLoopInitializer::Access(property_access) => {
                self.translate_property_access(property_access, Some(vec![W::local_get(&current)]))
            }
            IterableLoopInitializer::AnnexBCall(expression) => {
                let mut instructions = self.translate_expression(expression, true);
                instructions.extend([
                    W::Drop,
                    W::call("$fs_annexb_call_assignment_error"),
                    W::throw("$JSException"),
                ]);
                instructions
            }
            IterableLoopInitializer::Var(var) => match var.binding() {
                Binding::Identifier(identifier) => {
                    let s = self.interner.resolve(identifier.sym()).unwrap().to_string();
                    let (offset, _) = self.insert_data_string(&s);
                    vec![
                        W::local_get("$scope"),
                        self.module.data_address(offset),
                        W::local_get(&current),
                        W::i32_const(VarType::Var.to_i32()),
                        W::call("$declare_variable"),
                    ]
                }
                Binding::Pattern(pattern) => self.translate_pattern(
                    vec![W::local_get(&current)],
                    vec![W::ref_null_any()],
                    pattern,
                    Some(VarType::Var),
                ),
            },
            IterableLoopInitializer::Let(binding) => match binding {
                Binding::Identifier(identifier) => {
                    let s = self.interner.resolve(identifier.sym()).unwrap().to_string();
                    let (offset, _) = if localized { (self.add_identifier(identifier), 0) } else { self.insert_data_string(&s) };
                    vec![
                        W::local_get("$scope"),
                        self.module.data_address(offset),
                        W::local_get(&current),
                        W::i32_const(VarType::Let.to_i32()),
                        W::call("$declare_variable"),
                    ]
                }
                Binding::Pattern(pattern) => self.translate_pattern(
                    vec![W::local_get(&current)],
                    vec![W::ref_null_any()],
                    pattern,
                    Some(VarType::Let),
                ),
            },
            IterableLoopInitializer::Const(binding) => match binding {
                Binding::Identifier(identifier) => {
                    let s = self.interner.resolve(identifier.sym()).unwrap().to_string();
                    let (offset, _) = if localized { (self.add_identifier(identifier), 0) } else { self.insert_data_string(&s) };
                    vec![
                        W::local_get("$scope"),
                        self.module.data_address(offset),
                        W::local_get(&current),
                        W::i32_const(VarType::Const.to_i32()),
                        W::call("$declare_variable"),
                    ]
                }
                Binding::Pattern(pattern) => self.translate_pattern(
                    vec![W::local_get(&current)],
                    vec![W::ref_null_any()],
                    pattern,
                    Some(VarType::Const),
                ),
            },
            IterableLoopInitializer::Using(_) | IterableLoopInitializer::AwaitUsing(_) => {
                vec![W::call("$fs_unsupported_resource_management")]
            }
            IterableLoopInitializer::Pattern(pattern) => self.translate_pattern(
                vec![W::local_get(&current)],
                vec![W::ref_null_any()],
                pattern,
                None,
            ),
        };

        let mut block_instructions = vec![
            W::local_get(&has_proxy),
            W::I32Const(1),
            W::I32Eq,
            W::r#if(vec![
                W::local_get(&proxy_iterator),
                W::call("$fs_for_in_iterator_next"),
                W::local_tee(&current),
                W::RefTest(WasmType::NullRef),
                W::br_if(&current_loop_break_name),
            ], Some(vec![
                W::local_get(&i),
                W::local_get(&length),
                W::I32GeS,
                W::br_if(&current_loop_break_name),
                W::local_get(&properties),
                W::local_get(&i),
                W::call("$fs_for_in_iterator_array_next"),
                W::local_set(&current),
                // A key deleted after the snapshot is not visited. Only a delete since
                // the loop began (the epoch changed) needs the per-key check.
                W::call("$fs_property_delete_epoch_now"),
                W::local_get(&for_in_epoch),
                W::I32Ne,
                W::r#if(vec![
                    W::local_get(&for_in_target),
                    W::local_get(&current),
                    W::call("$fs_for_in_snapshot_key_live"),
                    W::I32Eqz,
                    W::r#if(vec![
                        W::local_get(&i),
                        W::I32Const(1),
                        W::I32Add,
                        W::local_set(&i),
                        W::br(&current_loop_name),
                    ], None),
                ], None),
            ])),
        ];
        if lexical.is_some() {
            if !localized {
                block_instructions.extend([
                    W::local_get(&outer), W::call("$new_scope"), W::local_set("$scope"),
                ]);
            }
            block_instructions.extend(predeclared.clone());
        }
        block_instructions.extend(initializer);
        self.pending_loop_labels = pending_loop_labels;
        let label_start = self.begin_iteration_body(
            &current_loop_break_name,
            &current_continue_block_name,
        );
        let body = self.translate_statement(for_in_loop.body());
        self.end_iteration_body(label_start);
        block_instructions.push(W::block(
            &current_continue_block_name, Signature::default(), body,
        ));
        block_instructions.extend([
            W::local_get(&has_proxy),
            W::I32Const(1),
            W::I32Eq,
            W::I32Eqz,
            W::r#if(vec![
                W::local_get(&i),
                W::I32Const(1),
                W::I32Add,
                W::local_set(&i),
            ], None),
            W::local_get(&outer), W::local_set("$scope"),
            W::br(&current_loop_name),
        ]);

        let mut evaluation = vec![];
        if lexical.is_some() {
            if !localized {
                evaluation.extend([W::local_get(&outer), W::call("$new_scope"), W::local_set("$scope")]);
            }
            evaluation.extend(predeclared);
        }
        evaluation.extend(var_initializer);
        evaluation.extend(target);
        evaluation.extend([
            W::local_set(&iterable), W::local_get(&outer), W::local_set("$scope"),
            W::local_get(&iterable), W::call("$is_null_or_undefined"),
            W::r#if(vec![W::ref_null_any(), W::local_set(&iterable)], Some(vec![W::local_get(&iterable), W::call("$ToObject"), W::local_set(&iterable)])),
            W::local_get(&iterable), W::call("$fs_for_in_strategy"),
            W::local_set(&has_proxy),
            W::local_get(&has_proxy),
            W::I32Const(1),
            W::I32Eq,
            W::r#if(vec![
                W::local_get(&iterable),
                W::call("$fs_for_in_iterator_new"),
                W::local_set(&proxy_iterator),
                W::I32Const(0),
                W::local_set(&i),
                W::I32Const(0),
                W::local_set(&length),
            ], Some(vec![
                W::local_get(&iterable),
                W::local_get(&has_proxy),
                W::call("$fs_get_enumerable_property_names_with_strategy"),
                W::local_tee(&properties),
                W::call("$fs_for_in_iterator_array_length"),
                W::local_set(&length),
                W::I32Const(0),
                W::local_set(&i),
            ])),
            W::local_get(&iterable), W::local_set(&for_in_target),
            W::call("$fs_property_delete_epoch_now"), W::local_set(&for_in_epoch),
            W::ref_null_any(), W::local_set(&iterable),
            W::r#loop(
                &current_loop_name,
                vec![W::block(
                    &current_loop_break_name,
                    Signature::default(),
                    block_instructions,
                )],
            ),
        ]);
        // Restore the outer environment on every completion and release temporary roots.
        let cleanup = vec![
            W::local_get(&outer), W::local_set("$scope"),
            W::ref_null_any(), W::local_set(&iterable),
            W::ref_null_any(), W::local_set(&current),
            W::ref_null_any(), W::local_set(&properties),
            W::ref_null_any(), W::local_set(&proxy_iterator),
        ];
        let result = vec![W::local_get("$scope"), W::local_set(&outer),
            ..finally::lower(self.current_function(), evaluation, cleanup)];

        self.exit_block();
        if lexical.is_some() {
            self.annex_b_lexical_scopes.pop();
        }
        self.pop_lexical_renames();

        result
    }

    /// A for loop whose let/const bindings can all be renamed (see
    /// `lexicals_localizable`). No closure can observe the per-iteration copies,
    /// so one renamed binding per name serves every iteration: the loop needs
    /// no environments and no cleanup region. Returns None otherwise.
    fn translate_local_lexical_for_loop(
        &mut self,
        for_loop: &ForLoop,
        declaration: &LexicalDeclaration,
        scope: &Scope,
    ) -> Option<InstructionsList> {
        let kind = match declaration {
            LexicalDeclaration::Const(_) => VarType::Const,
            LexicalDeclaration::Let(_) => VarType::Let,
            _ => return None,
        };
        let names = boa_ast::operations::bound_names(declaration);
        if !self.lexicals_localizable(Some(scope), &names) {
            return None;
        }
        self.annex_b_lexical_scopes.push(names.iter().copied().collect());
        let pending_loop_labels = std::mem::take(&mut self.pending_loop_labels);
        let offsets = self.push_lexical_renames(&names);
        let mut predeclared = Vec::new();
        for offset in offsets {
            predeclared.extend([
                W::local_get("$scope"), self.module.data_address(offset),
                W::i32_const(kind.to_i32()), W::call("$fs_predeclare_local_lexical"),
            ]);
        }
        let initializer = self.translate_lexical(declaration);
        let current_loop_break_name = self.current_loop_break_name();
        let current_continue_block_name = self.current_continue_block_name();
        let current_loop_name = self.current_loop_name();
        let condition = match for_loop.condition() {
            Some(expr) => vec![
                ..self.translate_expression(expr, true), W::call("$cast_ref_to_i32_bool"),
                W::i32_eqz(), W::br_if(&current_loop_break_name),
            ],
            None => vec![],
        };
        let update = for_loop.final_expr().map(|expr| self.translate_expression(expr, false)).unwrap_or_default();
        self.pending_loop_labels = pending_loop_labels;
        let label_start = self.begin_iteration_body(
            &current_loop_break_name,
            &current_continue_block_name,
        );
        let body = self.translate_statement(for_loop.body());
        self.end_iteration_body(label_start);
        self.pop_lexical_renames();
        self.annex_b_lexical_scopes.pop();
        Some(vec![
            ..predeclared, ..initializer,
            W::r#loop(&current_loop_name, vec![W::block(
                &current_loop_break_name, Signature::default(), vec![
                    ..condition,
                    W::block(&current_continue_block_name, Signature::default(), body),
                    ..update, W::br(&current_loop_name),
                ],
            )]),
        ])
    }

    // A three-clause lexical loop starts in a TDZ environment. Mutable head
    // bindings are copied into a sibling environment before the first test and
    // before each update, so closures retain the value from their own iteration.
    fn translate_lexical_for_loop(
        &mut self,
        for_loop: &ForLoop,
        declaration: &LexicalDeclaration,
    ) -> InstructionsList {
        self.annex_b_lexical_scopes.push(
            boa_ast::operations::bound_names(declaration).into_iter().collect(),
        );
        self.push_lexical_shadows(boa_ast::operations::bound_names(declaration));
        let pending_loop_labels = std::mem::take(&mut self.pending_loop_labels);
        let outer = self.current_function().add_local("$for_lexical_outer", WasmType::r#ref("$Scope"));
        // using and await using declarations are immutable bindings that own
        // a resource stack for the whole loop.
        let is_resource = declaration.is_using() || declaration.is_await_using();
        let async_resources = declaration.is_await_using()
            && self.async_function_scopes.last().copied().unwrap_or(false);
        let resource_stack = is_resource
            .then(|| self.current_function().add_local("$for_head_resources", WasmType::Anyref));
        let kind = if declaration.is_const() || is_resource { VarType::Const } else { VarType::Let };
        let mut predeclared = vec![];
        let mut offsets = vec![];
        for name in boa_ast::operations::bound_names(declaration) {
            let offset = self.add_identifier(&name);
            offsets.push(offset);
            predeclared.extend([
                W::local_get("$scope"), self.module.data_address(offset),
                W::i32_const(kind.to_i32()), W::call("$fs_predeclare_lexical"),
            ]);
        }
        // CreatePerIterationEnvironment copies each binding into a fresh
        // scope. Reading through `$scope` before replacing it keeps every
        // binding access relative to the current scope.
        let mut next_iteration = vec![];
        if let Some(resource_stack) = &resource_stack {
            predeclared.extend([
                W::call(if async_resources {
                    "$fs_async_resource_scope_create"
                } else {
                    "$fs_create_disposable_resources"
                }),
                W::local_set(resource_stack),
            ]);
            self.resource_stack_locals.push(resource_stack.clone());
            self.resource_stack_async.push(async_resources);
        }
        if !declaration.is_const() && !is_resource {
            let copies: Vec<tarnik_ast::Name> = offsets.iter()
                .map(|_| self.current_function().add_local("$for_lexical_copy", WasmType::Anyref))
                .collect();
            for (offset, copy) in offsets.iter().zip(&copies) {
                next_iteration.extend([
                    W::local_get("$scope"), self.module.data_address(*offset), W::call("$get_variable"),
                    W::local_set(copy),
                ]);
            }
            next_iteration.extend([W::local_get(&outer), W::call("$new_scope"), W::local_set("$scope")]);
            for (offset, copy) in offsets.iter().zip(&copies) {
                next_iteration.extend([
                    W::local_get("$scope"), self.module.data_address(*offset), W::local_get(copy),
                    W::i32_const(VarType::Let.to_i32()), W::call("$declare_variable"),
                    W::ref_null_any(), W::local_set(copy),
                ]);
            }
        }
        let initializer = self.translate_lexical(declaration);
        let current_loop_break_name = self.current_loop_break_name();
        let current_continue_block_name = self.current_continue_block_name();
        let current_loop_name = self.current_loop_name();
        let condition = match for_loop.condition() {
            Some(expr) => vec![
                ..self.translate_expression(expr, true), W::call("$cast_ref_to_i32_bool"),
                W::i32_eqz(), W::br_if(&current_loop_break_name),
            ],
            None => vec![],
        };
        let update = for_loop.final_expr().map(|expr| self.translate_expression(expr, false)).unwrap_or_default();
        self.pending_loop_labels = pending_loop_labels;
        let label_start = self.begin_iteration_body(
            &current_loop_break_name,
            &current_continue_block_name,
        );
        let body = self.translate_statement(for_loop.body());
        self.end_iteration_body(label_start);
        if resource_stack.is_some() {
            self.resource_stack_locals.pop();
            self.resource_stack_async.pop();
        }
        let evaluation = vec![
            W::local_get(&outer), W::call("$new_scope"), W::local_set("$scope"),
            ..predeclared, ..initializer, ..next_iteration.clone(),
            W::r#loop(&current_loop_name, vec![W::block(
                &current_loop_break_name, Signature::default(), vec![
                    ..condition,
                    W::block(&current_continue_block_name, Signature::default(), body),
                    ..next_iteration, ..update, W::br(&current_loop_name),
                ],
            )]),
        ];
        let cleanup = vec![W::local_get(&outer), W::local_set("$scope")];
        self.annex_b_lexical_scopes.pop();
        self.pop_lexical_renames();
        let mut result = vec![W::local_get("$scope"), W::local_set(&outer)];
        let suspendable = self.suspendable_function_scopes.last().copied().unwrap_or(false);
        if let Some(resource_stack) = resource_stack {
            // The loop ends, or the head or body completes abruptly: dispose
            // the head's resources with that completion, then restore scope.
            result.extend(finally::lower_with_completion_and_value(
                self.current_function(),
                evaluation,
                |function, kind, value| {
                    let disposal = if async_resources {
                        lower_async_resource_scope_disposal(function, &resource_stack, kind, value)
                    } else {
                        vec![
                            W::local_get(&resource_stack),
                            W::local_get(kind),
                            W::local_get(value),
                            W::call("$fs_dispose_resources"),
                        ]
                    };
                    let mut cleanup = cleanup;
                    cleanup.extend([W::ref_null_any(), W::local_set(&resource_stack)]);
                    finally::lower(function, disposal, cleanup)
                },
            ));
        } else if suspendable || finally::branches_out(&evaluation) {
            // As for var loops: an outer break or continue expects this loop's
            // scopes to have been exited, and suspension lowering relies on
            // the protected region.
            result.extend(finally::lower(self.current_function(), evaluation, cleanup));
        } else {
            // A break reaches the cleanup, a return leaves the function, and
            // an exception is handled only by an enclosing try statement,
            // which restores the scope it saved.
            result.extend(evaluation);
            result.extend(cleanup);
        }
        result
    }

    fn translate_for_loop(&mut self, for_loop: &ForLoop) -> InstructionsList {
        self.enter_block();
        if let Some(boa_ast::statement::iteration::ForLoopInitializer::Lexical(decl)) = for_loop.init() {
            let result = match self.translate_local_lexical_for_loop(for_loop, decl.declaration(), decl.scope()) {
                Some(result) => result,
                None => self.translate_lexical_for_loop(for_loop, decl.declaration()),
            };
            self.exit_block();
            return result;
        }

        let pending_loop_labels = std::mem::take(&mut self.pending_loop_labels);

        let current_loop_break_name = self.current_loop_break_name();
        let current_continue_block_name = self.current_continue_block_name();
        let current_loop_name = self.current_loop_name();

        use boa_ast::statement::iteration::ForLoopInitializer;
        let initializer_expr: InstructionsList = match for_loop.init() {
            Some(init) => match init {
                ForLoopInitializer::Expression(expr) => self.translate_expression(expr, false),
                ForLoopInitializer::Var(decl) => self.translate_var(decl),
                ForLoopInitializer::Lexical(decl) => self.translate_lexical(decl.declaration()),
            },
            None => vec![],
        };

        let outer = self.current_function().add_local("$try_scope", WasmType::r#ref("$Scope"));
        // Only a lexical declaration gives the loop bindings of its own, in
        // the loop's environment and a fresh copy per iteration. Without one
        // both environments stay empty, so the loop keeps the enclosing scope
        // (and the global scope's cached lookups in top-level code). The
        // binding optimizer removes these scopes anyway where it applies.
        // Suspendable functions keep them: their continue path below
        // restores the parent with $extract_parent_scope.
        let suspendable = self.suspendable_function_scopes.last().copied().unwrap_or(false);
        let loop_scopes = suspendable || matches!(for_loop.init(), Some(ForLoopInitializer::Lexical(_)));
        // `outer` was just saved from `$scope`. Deriving from `$scope` itself
        // keeps this an ordinary block scope for the binding optimizer, which
        // treats a scope derived from a snapshot as a catch environment.
        let mut initializer = Vec::new();
        if loop_scopes {
            initializer.extend([W::local_get("$scope"), W::call("$new_scope"), W::local_set("$scope")]);
        }
        initializer.extend(initializer_expr);

        let condition: InstructionsList = match for_loop.condition() {
            Some(expr) => vec![
                ..self.translate_expression(expr, true),
                W::call("$cast_ref_to_i32_bool"),
                W::i32_eqz(),
                W::br_if(&current_loop_break_name),
            ],
            None => vec![],
        };
        let final_instr: InstructionsList = match for_loop.final_expr() {
            Some(expr) => self.translate_expression(expr, false),
            None => vec![],
        };

        self.pending_loop_labels = pending_loop_labels;
        let label_start = self.begin_iteration_body(
            &current_loop_break_name,
            &current_continue_block_name,
        );
        let body = self.translate_statement(for_loop.body());
        self.end_iteration_body(label_start);
        // Suspension lowering resumes inside the body, so suspendable functions
        // keep deriving the iteration parent from the current scope.
        let iteration_parent = (!suspendable)
            .then(|| self.current_function().add_local("$iteration_scope", WasmType::r#ref("$Scope")));
        let mut iteration = Vec::new();
        if let Some(parent) = &iteration_parent {
            iteration.extend([W::local_get("$scope"), W::local_set(parent)]);
        }
        if loop_scopes {
            iteration.extend([W::local_get("$scope"), W::call("$new_scope"), W::local_set("$scope")]);
        }
        iteration.extend(body);
        // Continue exits the body block too, possibly from a nested block
        // scope, so restore the saved parent rather than relying on cleanup at
        // the end of the body.
        let restore_parent = match &iteration_parent {
            Some(parent) => vec![W::local_get(parent), W::local_set("$scope")],
            None => vec![W::local_get("$scope"), W::call("$extract_parent_scope"), W::local_set("$scope")],
        };
        let block_instructions = vec![
            ..condition,
            W::block(&current_continue_block_name, Signature::default(), iteration),
            ..restore_parent,
            ..final_instr,
            W::br(&current_loop_name),
        ];

        // Non-nullable locals set inside a block are unset after it; this
        // outer assignment keeps the restore after the body block valid.
        let initial_parent = iteration_parent
            .iter()
            .flat_map(|parent| [W::local_get("$scope"), W::local_set(parent)])
            .collect::<Vec<_>>();
        let evaluation = vec![
            ..initializer,
            ..initial_parent,
            W::r#loop(
                &current_loop_name,
                vec![W::block(
                    &current_loop_break_name,
                    Signature::default(),
                    block_instructions,
                )],
            ),
        ];
        let cleanup = vec![W::local_get(&outer), W::local_set("$scope")];
        let mut result = vec![W::local_get("$scope"), W::local_set(&outer)];
        if suspendable || finally::branches_out(&evaluation) {
            // A labelled break or continue leaves for an enclosing construct,
            // which expects this loop's scopes to have been exited. Suspension
            // lowering also depends on the protected region; it keeps lexical
            // scope storage, so the binding optimizations would not apply.
            result.extend(finally::lower(self.current_function(), evaluation, cleanup));
        } else {
            // Without a protected region, the binding and numeric optimizations
            // still apply. A break reaches the cleanup below, a return leaves
            // the function, and an exception is handled only by an enclosing
            // try statement, which restores the scope it saved.
            result.extend(evaluation);
            result.extend(cleanup);
        }

        self.exit_block();

        result
    }

    /// Whether statements being lowered contribute to an eval completion.
    fn completion_target(&self) -> Option<String> {
        self.completion
            .clone()
            .filter(|_| self.function_stack.len() == 1 && !self.in_static_initialization)
    }

    fn translate_statement(&mut self, statement: &Statement) -> InstructionsList {
        let Some(completion) = self.completion_target() else {
            return self.translate_statement_inner(statement);
        };
        match statement {
            // An expression statement's value becomes the completion value.
            Statement::Expression(expression) => {
                let mut instructions = self.translate_expression(expression, true);
                instructions.push(W::global_set(&completion));
                instructions
            }
            // UpdateEmpty(result, undefined): these produce undefined when
            // their bodies produce no value, replacing an earlier value.
            Statement::If(_)
            | Statement::DoWhileLoop(_)
            | Statement::WhileLoop(_)
            | Statement::ForLoop(_)
            | Statement::ForInLoop(_)
            | Statement::ForOfLoop(_)
            | Statement::Switch(_)
            | Statement::Try(_)
            | Statement::With(_) => {
                let mut instructions = vec![W::ref_null_any(), W::global_set(&completion)];
                instructions.extend(self.translate_statement_inner(statement));
                instructions
            }
            _ => self.translate_statement_inner(statement),
        }
    }

    fn translate_statement_inner(&mut self, statement: &Statement) -> InstructionsList {
        match statement {
            Statement::Block(block) => self.translate_block(block),
            Statement::Var(var_declaration) => self.translate_var(var_declaration),
            Statement::Empty => vec![],
            Statement::Expression(expression) => self.translate_expression(expression, false),
            Statement::If(if_statement) => self.translate_if_statement(if_statement),
            Statement::DoWhileLoop(do_while_loop) => self.translate_do_while_loop(do_while_loop),
            Statement::WhileLoop(while_loop) => self.translate_while_loop(while_loop),
            Statement::ForLoop(for_loop) => self.translate_for_loop(for_loop),
            Statement::ForInLoop(for_in_loop) => self.translate_for_in_loop(for_in_loop),
            Statement::ForOfLoop(for_of_loop) => self.translate_for_of_loop(for_of_loop),
            Statement::Switch(switch) => self.translate_switch_statement(switch),
            Statement::Continue(statement) => {
                let target = statement.label().map_or_else(
                    || self.active_continue_target(),
                    |label| {
                        self.labelled_continue_targets
                            .iter()
                            .rev()
                            .find(|(active, _)| *active == label)
                            .map(|(_, target)| target.clone())
                            .unwrap_or_else(|| self.active_continue_target())
                    },
                );
                vec![W::br(target)]
            }
            Statement::Break(statement) => {
                let target = statement.label().map_or_else(
                    || self.active_break_target(),
                    |label| {
                        self.labelled_break_targets
                            .iter()
                            .rev()
                            .find(|(active, _)| *active == label)
                            .map(|(_, target)| target.clone())
                            .unwrap_or_else(|| self.active_break_target())
                    },
                );
                vec![W::br(target)]
            }
            Statement::Return(ret) => self.translate_return(ret),
            Statement::Labelled(labelled) => self.translate_labelled_statement(labelled),
            Statement::Throw(throw) => self.translate_throw(throw),
            Statement::Try(r#try) => self.translate_try(r#try),
            Statement::With(with) => self.translate_with(with),
        }
    }

    /// `with (object) body`: the body runs with an object environment for
    /// ToObject(object) in front of the current scope. Its binding
    /// operations resolve through the object; they are rewritten when the
    /// function is finished (object_environments.rs), so the body is kept
    /// in a block that marks it.
    fn translate_with(&mut self, with: &With) -> InstructionsList {
        let object = self.current_function().add_local("$with_object", WasmType::Anyref);
        let outer = self.current_function().add_local("$with_outer_scope", WasmType::r#ref("$Scope"));
        let mut result = self.translate_expression(with.expression(), true);
        result.extend([W::call("$ToObject"), W::local_set(&object)]);
        self.with_depth += 1;
        let body = self.translate_statement(with.statement());
        self.with_depth -= 1;
        if self.with_depth == 0 {
            // Outermost in a function that is not itself inside `with`.
            let name = self.current_function().name.clone();
            self.with_functions.insert(name.to_string());
        }
        // Unique within the function, like the local's name.
        let label = format!(
            "{}{}",
            object_environments::BODY_LABEL,
            outer.trim_start_matches("$with_outer_scope")
        );
        let body = vec![W::block(&label, Signature::default(), body)];
        result.extend([
            W::local_get("$scope"), W::local_set(&outer),
            W::local_get("$scope"), W::local_get(&object), W::call("$fs_with_scope"), W::local_set("$scope"),
            W::ref_null_any(), W::local_set(&object),
        ]);
        let cleanup = vec![W::local_get(&outer), W::local_set("$scope")];
        let suspendable = self.suspendable_function_scopes.last().copied().unwrap_or(false);
        if suspendable || finally::branches_out(&body) {
            // A break or continue leaves for an enclosing construct, which
            // expects the object environment to have been exited.
            result.extend(finally::lower(self.current_function(), body, cleanup));
        } else {
            // A return leaves the function, and an exception is handled only
            // by an enclosing try statement, which restores its own scope.
            result.extend(body);
            result.extend(cleanup);
        }
        result
    }

    fn translate_catch(
        &mut self,
        catch: Option<&Catch>,
        _finally: Option<&Finally>,
    ) -> InstructionsList {
        use boa_ast::declaration::Binding;
        let catch_instr = if let Some(catch) = catch {
            self.push_lexical_shadows(catch.parameter().map(boa_ast::operations::bound_names).unwrap_or_default());
            let mut binding_instr = if let Some(binding) = catch.parameter() {
                let temp = self.current_function().add_local("$temp", WasmType::Anyref);
                match binding {
                    Binding::Identifier(identifier) => {
                        let offset = self.add_identifier(identifier);
                        vec![
                            W::local_set(&temp),
                            W::local_get("$scope"),
                            self.module.data_address(offset),
                            W::local_get(&temp),
                            W::i32_const(VarType::Param.to_i32()),
                            W::call("$declare_variable"),
                        ]
                    }
                    Binding::Pattern(pattern) => vec![
                        W::local_set(&temp),
                        ..self.translate_pattern(
                            vec![W::local_get(&temp)],
                            vec![W::ref_null_any()],
                            pattern,
                            Some(VarType::Param),
                        ),
                    ],
                }
            } else {
                vec![W::drop()]
            };
            // Destructuring catch bindings are lexical conflicts for Annex B
            // var copies. A simple BindingIdentifier has the B.3.5 exception.
            let pattern_scope = catch.parameter().and_then(|binding| match binding {
                Binding::Pattern(pattern) => Some(boa_ast::operations::bound_names(pattern).into_iter().collect()),
                Binding::Identifier(_) => None,
            });
            if let Some(names) = pattern_scope {
                self.annex_b_lexical_scopes.push(names);
            }
            binding_instr.append(&mut self.translate_block(catch.block()));
            if catch.parameter().is_some_and(|binding| matches!(binding, Binding::Pattern(_))) {
                self.annex_b_lexical_scopes.pop();
            }
            self.pop_lexical_renames();
            binding_instr
        } else {
            vec![]
        };
        catch_instr
    }

    fn translate_try(&mut self, r#try: &Try) -> InstructionsList {
        let scope = self.current_function().add_local("$try_scope", WasmType::r#ref("$Scope"));
        let enclosing_tail_barrier_depth = self.tail_call_barrier_depth;
        self.tail_call_barrier_depth = enclosing_tail_barrier_depth + 1;
        let mut body = self.translate_block(r#try.block());
        if let Some(catch) = r#try.catch() {
            // The thrown value remains on the operand stack while creating the
            // catch environment. Its binding must not overwrite an outer name.
            let mut handler = vec![W::local_get(&scope), W::call("$new_scope"), W::local_set("$scope")];
            // A handler does not catch throws from its own catch clause. When
            // there is no finally clause left to run, a return from the catch
            // can therefore use a tail call, provided no enclosing handler or
            // cleanup remains active.
            if r#try.finally().is_none() {
                self.tail_call_barrier_depth = enclosing_tail_barrier_depth;
            }
            handler.extend(self.translate_catch(Some(catch), None));
            self.tail_call_barrier_depth = enclosing_tail_barrier_depth + 1;
            body = vec![W::r#try(body, vec![("$JSException".into(), handler)], None)];
        }
        let mut result = vec![W::local_get("$scope"), W::local_set(&scope)];
        let mut cleanup = vec![W::local_get(&scope), W::local_set("$scope")];
        if let Some(finally) = r#try.finally() {
            // The current try's protected body and catch have completed before
            // its finalizer runs. A tail call returned by the finalizer
            // overrides the saved completion; only enclosing handlers and
            // cleanups can still observe its result or exception.
            self.tail_call_barrier_depth = enclosing_tail_barrier_depth;
            // A finalizer that completes normally keeps the try's completion.
            let completion = self.completion_target();
            let saved = completion.as_ref().map(|completion| {
                let saved = self.current_function().add_local("$completion", WasmType::Anyref);
                cleanup.extend([W::global_get(completion), W::local_set(&saved)]);
                saved
            });
            cleanup.extend(self.translate_block(finally.block()));
            if let (Some(completion), Some(saved)) = (completion, saved) {
                cleanup.extend([W::local_get(&saved), W::global_set(&completion)]);
            }
        }
        self.tail_call_barrier_depth = enclosing_tail_barrier_depth;
        // Restore the lexical environment on abrupt exits from a catch too.
        result.extend(finally::lower(self.current_function(), body, cleanup));
        result
    }

    fn translate_throw(&mut self, throw: &Throw) -> InstructionsList {
        let mut instructions = self.translate_expression(throw.target(), true);
        instructions.push(W::throw("$JSException"));
        instructions
    }

    fn translate_if_statement(&mut self, if_statement: &If) -> InstructionsList {
        let mut result = vec![];
        result.append(&mut self.translate_expression(if_statement.cond(), true));
        result.append(&mut vec![
            W::call("$cast_ref_to_i32_bool"),
            W::r#if(
                self.translate_statement(if_statement.body()),
                if_statement
                    .else_node()
                    .map(|e| self.translate_statement(e)),
            ),
        ]);
        result
    }

    fn translate_switch_statement(&mut self, switch: &Switch) -> InstructionsList {
        self.enter_block();
        let break_label = self.current_loop_break_name();

        let value_local = self
            .current_function()
            .add_local("$value", WasmType::Anyref);
        let selected_local = self
            .current_function()
            .add_local("$switch_selected", WasmType::I32);
        let default_index = switch.cases().iter().position(|case| case.is_default());
        let needs_environment = switch.cases().iter().any(|case| {
            case.body().statements().iter().any(|statement| {
                matches!(statement, StatementListItem::Declaration(
                    Declaration::Lexical(_) | Declaration::ClassDeclaration(_)
                    | Declaration::FunctionDeclaration(_) | Declaration::GeneratorDeclaration(_)
                    | Declaration::AsyncFunctionDeclaration(_) | Declaration::AsyncGeneratorDeclaration(_)
                ))
            })
        });
        if needs_environment {
            let mut names = HashSet::new();
            for case in switch.cases() {
                names.extend(block_scope_names(case.body().statements()));
            }
            self.annex_b_lexical_scopes.push(names);
        }
        let mut own_lexical_names = None;
        let superseded = superseded_block_functions(
            switch.cases().iter().flat_map(|case| case.body().statements()),
        );
        let mut item_index = 0usize;
        let mut instructions = self.translate_expression(switch.val(), true);
        instructions.push(W::local_set(&value_local));
        // Case selectors and bodies run in the case block's environment.
        self.push_lexical_shadows(if needs_environment {
            switch.cases().iter().flat_map(|case| block_scope_names(case.body().statements())).collect()
        } else {
            HashSet::new()
        });

        let outer_scope = needs_environment.then(|| {
            self.current_function()
                .add_local("$switch_scope", WasmType::r#ref("$Scope"))
        });
        let mut switch_body = Vec::new();
        if let Some(outer_scope) = &outer_scope {
            // Save the scope before entering the exception-protected body.
            // The Wasm validator must see it initialized on every catch edge.
            instructions.extend([W::local_get("$scope"), W::local_set(outer_scope)]);
            switch_body.extend([
                W::local_get("$scope"),
                W::call("$new_scope"),
                W::local_set("$scope"),
            ]);
        }

        let mut function_entries = Vec::new();
        for case in switch.cases() {
            for statement in case.body().statements() {
                let index = item_index;
                item_index += 1;
                let StatementListItem::Declaration(declaration) = statement else {
                    continue;
                };
                match declaration {
                    Declaration::Lexical(_) | Declaration::ClassDeclaration(_) => {
                        let var_type = match declaration {
                            Declaration::Lexical(
                                LexicalDeclaration::Const(_)
                                | LexicalDeclaration::Using(_)
                                | LexicalDeclaration::AwaitUsing(_),
                            ) => VarType::Const,
                            _ => VarType::Let,
                        };
                        for name in boa_ast::operations::bound_names(declaration) {
                            let offset = self.add_identifier(&name);
                            switch_body.extend([
                                W::local_get("$scope"),
                                self.module.data_address(offset),
                                W::i32_const(var_type.to_i32()),
                                W::call("$fs_predeclare_lexical"),
                            ]);
                        }
                    }
                    Declaration::FunctionDeclaration(_)
                    | Declaration::GeneratorDeclaration(_)
                    | Declaration::AsyncFunctionDeclaration(_)
                    | Declaration::AsyncGeneratorDeclaration(_) => {
                        let names = boa_ast::operations::bound_names(declaration);
                        if !superseded.get(index).copied().unwrap_or(false) {
                            let mut entry = self.translate_declaration(declaration);
                            let last = entry.len();
                            assert_eq!(entry[last - 2], W::i32_const(VarType::Function.to_i32()));
                            entry[last - 2] = W::i32_const(VarType::Let.to_i32());
                            function_entries.extend(entry);
                        }
                        if !self.strict
                            && matches!(declaration, Declaration::FunctionDeclaration(_))
                        {
                            let outer_scope = outer_scope
                                .as_ref()
                                .expect("switch function declarations require an environment");
                            let own = own_lexical_names.get_or_insert_with(|| {
                                let mut own = HashSet::new();
                                for case in switch.cases() {
                                    own.extend(lexical_names_in_statement_list(case.body()));
                                }
                                own
                            });
                            for name in names {
                                if self.annex_b_function_conflicts(&name, own) {
                                    continue;
                                }
                                let offset = self.add_identifier(&name);
                                function_entries.extend([
                                    W::local_get("$scope"),
                                    self.module.data_address(offset),
                                    W::ref_null_any(),
                                    W::i32_const(VAR_WITHOUT_INITIALIZER),
                                    W::call("$declare_variable"),
                                    W::local_get("$annex_b_var_scope"),
                                    self.module.data_address(offset),
                                    W::local_get("$scope"),
                                    self.module.data_address(offset),
                                    W::call("$get_variable"),
                                    W::call("$assign_variable"),
                                ]);
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        switch_body.append(&mut function_entries);

        // Case selectors run in source order until one matches. The default
        // clause is only a fallback, but executes in its source position once
        // selected so ordinary fall-through remains intact.
        switch_body.push(W::i32_const(-1));
        switch_body.push(W::local_set(&selected_local));
        for (index, case) in switch.cases().iter().enumerate() {
            if let Some(expr) = case.condition() {
                let mut compare = vec![W::local_get(&value_local)];
                compare.append(&mut self.translate_expression(expr, true));
                compare.extend([
                    W::call("$strict_equal"),
                    W::call("$cast_ref_to_i32_bool"),
                    W::r#if(
                        vec![W::i32_const(index as i32), W::local_set(&selected_local)],
                        None,
                    ),
                ]);
                switch_body.extend([
                    W::local_get(&selected_local),
                    W::i32_const(-1),
                    W::I32Eq,
                    W::r#if(compare, None),
                ]);
            }
        }
        if let Some(default_index) = default_index {
            switch_body.extend([
                W::local_get(&selected_local),
                W::i32_const(-1),
                W::I32Eq,
                W::r#if(
                    vec![
                        W::i32_const(default_index as i32),
                        W::local_set(&selected_local),
                    ],
                    None,
                ),
            ]);
        }

        self.break_targets.push(break_label.clone());
        let mut case_execution = Vec::new();
        for (index, case) in switch.cases().iter().enumerate() {
            let body = case
                .body()
                .statements()
                .iter()
                .filter(|statement| {
                    !matches!(statement, StatementListItem::Declaration(
                        Declaration::FunctionDeclaration(_) | Declaration::GeneratorDeclaration(_)
                        | Declaration::AsyncFunctionDeclaration(_) | Declaration::AsyncGeneratorDeclaration(_)
                    ))
                })
                .flat_map(|statement| self.translate_statement_list_item(statement))
                .collect();
            case_execution.extend([
                W::local_get(&selected_local),
                W::i32_const(index as i32),
                W::I32LeS,
                W::r#if(body, None),
            ]);
        }
        self.break_targets.pop();
        let execution = vec![
            W::local_get(&selected_local),
            W::i32_const(0),
            W::I32GeS,
            W::r#if(case_execution, None),
        ];
        switch_body.push(W::block(break_label, Signature::default(), execution));

        if let Some(outer_scope) = outer_scope {
            instructions.extend(finally::lower(
                self.current_function(),
                switch_body,
                vec![W::local_get(&outer_scope), W::local_set("$scope")],
            ));
        } else {
            instructions.append(&mut switch_body);
        }

        self.exit_block();
        if needs_environment {
            self.annex_b_lexical_scopes.pop();
        }
        self.pop_lexical_renames();

        instructions
    }

    fn translate_do_while_loop(&mut self, do_while_loop: &DoWhileLoop) -> InstructionsList {
        self.enter_block();
        let pending_loop_labels = std::mem::take(&mut self.pending_loop_labels);

        let current_loop_break_name = self.current_loop_break_name();
        let current_continue_block_name = self.current_continue_block_name();
        let current_loop_name = self.current_loop_name();

        let condition = self.translate_expression(do_while_loop.cond(), true);
        self.pending_loop_labels = pending_loop_labels;
        let label_start = self.begin_iteration_body(
            &current_loop_break_name,
            &current_continue_block_name,
        );
        let body = self.translate_statement(do_while_loop.body());
        self.end_iteration_body(label_start);
        let block_instructions = vec![
            W::local_get("$scope"),
            W::call("$new_scope"),
            W::local_set("$scope"),
            W::block(
                &current_continue_block_name,
                Signature::default(),
                body,
            ),
            W::local_get("$scope"),
            W::call("$extract_parent_scope"),
            W::local_set("$scope"),
            ..condition,
            W::call("$cast_ref_to_i32_bool"),
            W::i32_eqz(),
            W::br_if(&current_loop_break_name),
            W::br(&current_loop_name),
        ];

        self.exit_block();
        vec![W::r#loop(
            &current_loop_name,
            vec![W::block(
                &current_loop_break_name,
                Signature::default(),
                block_instructions,
            )],
        )]
    }

    fn translate_while_loop(&mut self, while_loop: &WhileLoop) -> InstructionsList {
        self.enter_block();
        let pending_loop_labels = std::mem::take(&mut self.pending_loop_labels);

        let current_loop_name = self.current_loop_name();
        let current_continue_block_name = self.current_continue_block_name();
        let current_loop_break_name = self.current_loop_break_name();

        let condition = self.translate_expression(while_loop.condition(), true);
        self.pending_loop_labels = pending_loop_labels;
        let label_start = self.begin_iteration_body(
            &current_loop_break_name,
            &current_continue_block_name,
        );
        let body = self.translate_statement(while_loop.body());
        self.end_iteration_body(label_start);
        let block_instructions = vec![
            ..condition,
            W::call("$cast_ref_to_i32_bool"),
            W::i32_eqz(),
            W::br_if(&current_loop_break_name),
            W::local_get("$scope"),
            W::call("$new_scope"),
            W::local_set("$scope"),
            W::block(
                &current_continue_block_name,
                Signature::default(),
                body,
            ),
            W::local_get("$scope"),
            W::call("$extract_parent_scope"),
            W::local_set("$scope"),
            W::br(&current_loop_name),
        ];

        self.exit_block();
        vec![W::r#loop(
            current_loop_name,
            vec![W::block(
                current_loop_break_name,
                Signature::default(),
                block_instructions,
            )],
        )]
    }

    /// Whether replacing a block function with `var name` would be an early
    /// error, so Annex B.3.3 gives it no var binding. The innermost scope is
    /// the declaring block, whose own function names are not a conflict; only
    /// its let/const/class names are.
    fn annex_b_function_conflicts(&self, name: &Identifier, own_lexical: &HashSet<Identifier>) -> bool {
        let enclosing = self.annex_b_lexical_scopes.len().saturating_sub(1);
        own_lexical.contains(name)
            || self.annex_b_lexical_scopes[..enclosing].iter().any(|scope| scope.contains(name))
    }

    fn translate_block(&mut self, block: &Block) -> InstructionsList {
        let has_using_resources = statement_list_has_using(block.statement_list());
        let async_resources = statement_list_has_await_using(block.statement_list())
            && self.async_function_scopes.last().copied().unwrap_or(false);
        // Blocks with lexical declarations own an environment captured by
        // closures. Ordinary blocks need no new environment; var/function
        // declarations are handled by the function/script hoisting pass.
        let needs_environment = block.statement_list().statements().iter().any(|statement| {
            matches!(statement, StatementListItem::Declaration(
                Declaration::Lexical(_) | Declaration::ClassDeclaration(_)
                | Declaration::FunctionDeclaration(_) | Declaration::GeneratorDeclaration(_)
                | Declaration::AsyncFunctionDeclaration(_) | Declaration::AsyncGeneratorDeclaration(_)
            ))
        });
        if !needs_environment {
            let statements: Vec<_> = block.statement_list().statements().iter()
                .map(|statement| self.translate_statement_list_item(statement)).collect();
            // Preserve safe statement boundaries inside very large protected
            // blocks too. A single try statement can otherwise defeat the
            // function-body splitting pass. Small blocks remain identical.
            let split = !has_using_resources && statements.len() > 1
                && self.derived_constructor_frames.last() != Some(&true)
                && !self.suspendable_function_scopes.last().copied().unwrap_or(false)
                && statements.iter().map(|code| tarnik_ast::instruction_count(code)).sum::<usize>() >= SPLIT_BODY_INSTRUCTIONS;
            return statements.into_iter().flat_map(|code| {
                if split && !code.is_empty() { vec![W::block(SPLIT_BLOCK_LABEL, Signature::default(), code)] }
                else { code }
            }).collect();
        }
        if let Some(instructions) = self.translate_local_lexical_block(block) {
            return instructions;
        }

        let mut own_lexical_names = None;
        self.push_lexical_shadows(block_scope_names(block.statement_list().statements()));
        self.annex_b_lexical_scopes
            .push(block_scope_names(block.statement_list().statements()));
        let superseded = superseded_block_functions(block.statement_list().statements().iter());

        let outer = self.current_function().add_local("$block_scope", WasmType::r#ref("$Scope"));
        let mut predeclared = vec![];
        for statement in block.statement_list().statements() {
            let declaration = match statement {
                StatementListItem::Declaration(declaration @ (Declaration::Lexical(_) | Declaration::ClassDeclaration(_))) => declaration,
                _ => continue,
            };
            let var_type = match declaration {
                Declaration::Lexical(
                    LexicalDeclaration::Const(_)
                    | LexicalDeclaration::Using(_)
                    | LexicalDeclaration::AwaitUsing(_),
                ) => VarType::Const,
                _ => VarType::Let,
            };
            for name in boa_ast::operations::bound_names(declaration) {
                let offset = self.add_identifier(&name);
                predeclared.extend([
                    W::local_get("$scope"), self.module.data_address(offset),
                    W::i32_const(var_type.to_i32()), W::call("$fs_predeclare_lexical"),
                ]);
            }
        }
        let mut entry = vec![];
        let resource_stack = if has_using_resources {
            Some(self.current_function().add_local("$block_resources", WasmType::Anyref))
        } else {
            None
        };
        let mut instructions = Vec::new();
        if let Some(resource_stack) = &resource_stack {
            instructions.extend([
                W::call(if async_resources {
                    "$fs_async_resource_scope_create"
                } else {
                    "$fs_create_disposable_resources"
                }),
                W::local_set(resource_stack),
            ]);
            self.resource_stack_locals.push(resource_stack.clone());
            self.resource_stack_async.push(async_resources);
        }
        for (index, statement) in block.statement_list().statements().iter().enumerate() {
            if let StatementListItem::Declaration(declaration @ (
                Declaration::FunctionDeclaration(_) | Declaration::GeneratorDeclaration(_)
                | Declaration::AsyncFunctionDeclaration(_) | Declaration::AsyncGeneratorDeclaration(_)
            )) = statement {
                // Lexical block functions are instantiated at block entry and
                // capture this block's scope, not the enclosing function scope.
                let names = boa_ast::operations::bound_names(declaration);
                if !superseded.get(index).copied().unwrap_or(false) {
                    let mut function = self.translate_declaration(declaration);
                    let last = function.len();
                    assert_eq!(function[last - 2], W::i32_const(VarType::Function.to_i32()));
                    function[last - 2] = W::i32_const(VarType::Let.to_i32());
                    entry.extend(function);
                }
                if !self.strict && matches!(declaration, Declaration::FunctionDeclaration(_)) {
                    // Annex B creates an enclosing var binding during script or
                    // function instantiation and updates it at this statement.
                    let own = own_lexical_names
                        .get_or_insert_with(|| lexical_names_in_statement_list(block.statement_list()));
                    for name in names {
                        if self.annex_b_function_conflicts(&name, own) {
                            continue;
                        }
                        let offset = self.add_identifier(&name);
                        instructions.extend([
                            W::local_get("$scope"), self.module.data_address(offset), W::ref_null_any(),
                            W::i32_const(VAR_WITHOUT_INITIALIZER), W::call("$declare_variable"),
                            W::local_get("$annex_b_var_scope"), self.module.data_address(offset),
                            W::local_get("$scope"), self.module.data_address(offset), W::call("$get_variable"),
                            W::call("$assign_variable"),
                        ]);
                    }
                }
            } else {
                instructions.append(&mut self.translate_statement_list_item(statement));
            }
        }
        if resource_stack.is_some() {
            self.resource_stack_locals.pop();
            self.resource_stack_async.pop();
        }
        let body = if let Some(resource_stack) = resource_stack {
            finally::lower_with_completion_and_value(
                self.current_function(),
                instructions,
                |function, kind, value| {
                    let mut disposal;
                    if async_resources {
                        disposal = lower_async_resource_scope_disposal(
                            function,
                            &resource_stack,
                            kind,
                            value,
                        );
                    } else {
                        disposal = vec![
                            W::local_get(&resource_stack),
                            W::local_get(kind),
                            W::local_get(value),
                        ];
                        disposal.push(W::call("$fs_dispose_resources"));
                    }
                    finally::lower(
                        function,
                        disposal,
                        vec![
                            W::local_get(&outer), W::local_set("$scope"),
                            W::ref_null_any(), W::local_set(&resource_stack),
                        ],
                    )
                },
            )
        } else {
            finally::lower(
                self.current_function(),
                instructions,
                vec![W::local_get(&outer), W::local_set("$scope")],
            )
        };
        self.annex_b_lexical_scopes.pop();
        self.pop_lexical_renames();
        vec![
            W::local_get("$scope"), W::local_tee(&outer),
            W::call("$new_scope"), W::local_set("$scope"),
            ..predeclared,
            ..entry,
            ..body,
        ]
    }

    /// The let/const bindings declared directly by `statements`, with their
    /// kinds, or None when the list declares anything else (functions,
    /// classes, using declarations).
    fn plain_lexical_declarations(statements: &[StatementListItem]) -> Option<Vec<(Identifier, VarType)>> {
        let mut names = Vec::new();
        for statement in statements {
            match statement {
                StatementListItem::Declaration(Declaration::Lexical(declaration @ LexicalDeclaration::Let(_))) => {
                    names.extend(boa_ast::operations::bound_names(declaration).into_iter().map(|name| (name, VarType::Let)));
                }
                StatementListItem::Declaration(Declaration::Lexical(declaration @ LexicalDeclaration::Const(_))) => {
                    names.extend(boa_ast::operations::bound_names(declaration).into_iter().map(|name| (name, VarType::Const)));
                }
                StatementListItem::Declaration(_) => return None,
                StatementListItem::Statement(_) => {}
            }
        }
        Some(names)
    }

    /// A block whose let/const bindings can all be renamed (see
    /// `lexicals_localizable`) needs no environment: its renamed bindings start
    /// uninitialized in the current scope each time the block is entered, and
    /// nothing has to be restored on exit. Returns None for any other block.
    fn translate_local_lexical_block(&mut self, block: &Block) -> Option<InstructionsList> {
        let statements = block.statement_list().statements();
        let declared = Self::plain_lexical_declarations(statements)?;
        let names: Vec<Identifier> = declared.iter().map(|(name, _)| *name).collect();
        if !self.lexicals_localizable(block.scope(), &names) {
            return None;
        }
        self.annex_b_lexical_scopes.push(block_scope_names(statements));
        let offsets = self.push_lexical_renames(&names);
        let mut instructions = Vec::new();
        for ((_, kind), offset) in declared.iter().zip(offsets) {
            instructions.extend([
                W::local_get("$scope"), self.module.data_address(offset),
                W::i32_const(kind.to_i32()), W::call("$fs_predeclare_local_lexical"),
            ]);
        }
        for statement in statements {
            instructions.extend(self.translate_statement_list_item(statement));
        }
        self.pop_lexical_renames();
        self.annex_b_lexical_scopes.pop();
        Some(instructions)
    }

    fn translate_statement_list_item(&mut self, statement: &StatementListItem) -> InstructionsList {
        match statement {
            StatementListItem::Statement(statement) => self.translate_statement(statement),
            StatementListItem::Declaration(declaration) => self.translate_declaration(declaration),
        }
    }
}

impl<'a> Visitor<'a> for WasmTranslator {
    type BreakTy = ();

    fn visit_var_declaration(&mut self, node: &'a VarDeclaration) -> ControlFlow<Self::BreakTy> {
        // println!(
        //     "visit_var_declaration: {}",
        //     node.to_interned_string(&self.interner)
        // );
        let instructions = self.translate_var(node);
        self.current_function().add_instructions(instructions);
        ControlFlow::Continue(())
    }

    fn visit_declaration(&mut self, node: &Declaration) -> ControlFlow<Self::BreakTy> {
        // println!(
        //     "visit_declaration: {}",
        //     node.to_interned_string(&self.interner)
        // );
        let instructions = self.translate_declaration(node);
        self.current_function().add_instructions(instructions);
        ControlFlow::Continue(())
    }

    fn visit_expression(&mut self, node: &Expression) -> ControlFlow<Self::BreakTy> {
        // println!(
        //     "visit_expression: {}",
        //     node.to_interned_string(&self.interner)
        // );
        let instructions = self.translate_expression(node, false);
        self.current_function().add_instructions(instructions);
        ControlFlow::Continue(())
    }

    fn visit_statement(&mut self, node: &'a Statement) -> ControlFlow<Self::BreakTy> {
        // println!(
        //     "visit_statement: {}",
        //     node.to_interned_string(&self.interner)
        // );
        let instructions = self.translate_statement(node);
        self.current_function().add_instructions(instructions);
        ControlFlow::Continue(())
    }

    fn visit_call(&mut self, node: &'a Call) -> ControlFlow<Self::BreakTy> {
        let instructions =
            self.translate_call(node, W::ref_null_any(), W::ref_null_any(), None, false, None);
        self.current_function().add_instructions(instructions);
        ControlFlow::Continue(())
    }
}

pub fn generate_data_string<'a, I>(pairs: I) -> Vec<u8>
where
    I: IntoIterator<Item = &'a (usize, Vec<u8>)>,
    I::IntoIter: Clone,
{
    let pairs = pairs.into_iter();
    let count = pairs.clone().count();
    let mut result: Vec<u8> = Vec::with_capacity(4 + count * 8);

    // First 4 bytes - length of entries (little-endian)
    result.extend_from_slice(&(count as i32).to_le_bytes());

    // For each pair, add offset (4 bytes) and length (4 bytes)
    for (offset, str) in pairs {
        let offset = *offset as i32;
        result.extend_from_slice(&offset.to_le_bytes());

        // length needs to be divided by 2 cause we're dealing with UTF-16 strings
        if str.len() % 2 == 1 {
            panic!("A data string has length not dividable by 2, it's not an UTF-16 string");
        }
        let len = (str.len() as i32) / 2;
        result.extend_from_slice(&len.to_le_bytes());
    }

    result
}
