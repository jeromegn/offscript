//! Names a script's references can only resolve in the global environment.
//!
//! A reference resolves through each environment between it and the global
//! one. When no declaration of the script binds a name below its top level,
//! and nothing can add a binding at run time (`with`, direct eval), every
//! environment in between lacks the name and the walk ends at the global
//! environment: the reference can start there. Top-level `var` and function
//! declarations are bindings of the global object and top-level lexical ones
//! of the global declarative record, which is where such a lookup starts, so
//! they do not count. Other scripts cannot add bindings to this script's
//! function or block environments.
//!
//! The scan is conservative where the syntax is ambiguous: identifiers in
//! assignment patterns, `for` heads that assign, class names (whose inner
//! binding shadows the outer one in the class body) and block-level function
//! declarations (which Annex B also hoists) count as bindings below the top
//! level.
use std::{collections::HashSet, ops::ControlFlow};

use boa_ast::{
    declaration::{LexicalDeclaration, VarDeclaration},
    expression::{
        literal::PropertyDefinition,
        operator::{assign::AssignTarget, update::UpdateTarget, Assign, Update},
        Call, Expression, Identifier,
    },
    function::{
        ArrowFunction, AsyncArrowFunction, AsyncFunctionDeclaration, AsyncFunctionExpression,
        AsyncGeneratorDeclaration, AsyncGeneratorExpression, ClassDeclaration, ClassExpression,
        FormalParameterList, FunctionBody, FunctionDeclaration, FunctionExpression,
        GeneratorDeclaration, GeneratorExpression,
    },
    statement::{iteration::IterableLoopInitializer, Statement, With},
    visitor::{VisitWith, Visitor},
    Script,
};
use ferroscript_interner::Sym;

/// The names some declaration of `script` binds below its top level, or None
/// when the script has `with` or a direct eval call.
pub fn nested_bindings(script: &Script) -> Option<HashSet<Sym>> {
    let mut scan = Scan { depth: 0, block: 0, mode: Mode::Other, nested: HashSet::new() };
    match script.visit_with(&mut scan) {
        ControlFlow::Continue(()) => Some(scan.nested),
        ControlFlow::Break(()) => None,
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    /// The binding identifiers of a `var` declaration.
    Var,
    /// The binding identifiers of a lexical declaration.
    Lexical,
    Other,
}

struct Scan {
    /// Function bodies and parameter lists the visit is inside.
    depth: usize,
    /// Statements other than `var` the visit is inside, at depth 0.
    block: usize,
    mode: Mode,
    nested: HashSet<Sym>,
}

impl Scan {
    /// A function declaration's name binds in the global environment only at
    /// the top level of the script.
    fn function_name(&mut self, name: Identifier) {
        if self.depth != 0 || self.block != 0 {
            self.nested.insert(name.sym());
        }
    }

    fn function<'ast>(
        &mut self,
        parameters: &'ast FormalParameterList,
        body: &'ast FunctionBody,
    ) -> ControlFlow<()> {
        boa_ast::try_break!(self.visit_formal_parameter_list(parameters));
        self.visit_function_body(body)
    }

    fn with_mode<'ast, N: VisitWith>(&mut self, mode: Mode, node: &'ast N) -> ControlFlow<()> {
        let previous = std::mem::replace(&mut self.mode, mode);
        let result = node.visit_with(self);
        self.mode = previous;
        result
    }
}

impl<'ast> Visitor<'ast> for Scan {
    type BreakTy = ();

    // Every identifier that reaches this is not an expression reference (see
    // below): a binding identifier, or conservatively an assignment pattern's.
    fn visit_identifier(&mut self, node: &'ast Identifier) -> ControlFlow<()> {
        let top = self.depth == 0
            && match self.mode {
                Mode::Var => true,
                Mode::Lexical => self.block == 0,
                Mode::Other => false,
            };
        if !top {
            self.nested.insert(node.sym());
        }
        ControlFlow::Continue(())
    }

    fn visit_expression(&mut self, node: &'ast Expression) -> ControlFlow<()> {
        match node {
            Expression::Identifier(_) => ControlFlow::Continue(()),
            _ => node.visit_with(self),
        }
    }

    fn visit_assign(&mut self, node: &'ast Assign) -> ControlFlow<()> {
        match node.lhs() {
            AssignTarget::Identifier(_) => self.visit_expression(node.rhs()),
            _ => node.visit_with(self),
        }
    }

    fn visit_update(&mut self, node: &'ast Update) -> ControlFlow<()> {
        match node.target() {
            UpdateTarget::Identifier(_) => ControlFlow::Continue(()),
            _ => node.visit_with(self),
        }
    }

    fn visit_property_definition(&mut self, node: &'ast PropertyDefinition) -> ControlFlow<()> {
        match node {
            PropertyDefinition::IdentifierReference(_) => ControlFlow::Continue(()),
            _ => node.visit_with(self),
        }
    }

    fn visit_iterable_loop_initializer(
        &mut self,
        node: &'ast IterableLoopInitializer,
    ) -> ControlFlow<()> {
        match node {
            IterableLoopInitializer::Identifier(_) => ControlFlow::Continue(()),
            IterableLoopInitializer::Var(_) => self.with_mode(Mode::Var, node),
            IterableLoopInitializer::Let(_)
            | IterableLoopInitializer::Const(_)
            | IterableLoopInitializer::Using(_)
            | IterableLoopInitializer::AwaitUsing(_) => self.with_mode(Mode::Lexical, node),
            _ => self.with_mode(Mode::Other, node),
        }
    }

    fn visit_var_declaration(&mut self, node: &'ast VarDeclaration) -> ControlFlow<()> {
        self.with_mode(Mode::Var, node)
    }

    fn visit_lexical_declaration(&mut self, node: &'ast LexicalDeclaration) -> ControlFlow<()> {
        self.with_mode(Mode::Lexical, node)
    }

    // Only the direct statements of the script are its top level for lexical
    // and function declarations; `var` is hoisted to it from any statement.
    fn visit_statement(&mut self, node: &'ast Statement) -> ControlFlow<()> {
        if matches!(node, Statement::Var(_)) {
            return node.visit_with(self);
        }
        self.block += 1;
        let result = self.with_mode(Mode::Other, node);
        self.block -= 1;
        result
    }

    fn visit_formal_parameter_list(&mut self, node: &'ast FormalParameterList) -> ControlFlow<()> {
        self.depth += 1;
        let result = self.with_mode(Mode::Other, node);
        self.depth -= 1;
        result
    }

    fn visit_function_body(&mut self, node: &'ast FunctionBody) -> ControlFlow<()> {
        self.depth += 1;
        let result = self.with_mode(Mode::Other, node);
        self.depth -= 1;
        result
    }

    fn visit_function_declaration(&mut self, node: &'ast FunctionDeclaration) -> ControlFlow<()> {
        self.function_name(node.name());
        self.function(node.parameters(), node.body())
    }

    fn visit_generator_declaration(&mut self, node: &'ast GeneratorDeclaration) -> ControlFlow<()> {
        self.function_name(node.name());
        self.function(node.parameters(), node.body())
    }

    fn visit_async_function_declaration(
        &mut self,
        node: &'ast AsyncFunctionDeclaration,
    ) -> ControlFlow<()> {
        self.function_name(node.name());
        self.function(node.parameters(), node.body())
    }

    fn visit_async_generator_declaration(
        &mut self,
        node: &'ast AsyncGeneratorDeclaration,
    ) -> ControlFlow<()> {
        self.function_name(node.name());
        self.function(node.parameters(), node.body())
    }

    // A function expression's own name is a binding of its own environment.
    fn visit_function_expression(&mut self, node: &'ast FunctionExpression) -> ControlFlow<()> {
        if let Some(name) = node.name() {
            self.nested.insert(name.sym());
        }
        self.function(node.parameters(), node.body())
    }

    fn visit_generator_expression(&mut self, node: &'ast GeneratorExpression) -> ControlFlow<()> {
        if let Some(name) = node.name() {
            self.nested.insert(name.sym());
        }
        self.function(node.parameters(), node.body())
    }

    fn visit_async_function_expression(
        &mut self,
        node: &'ast AsyncFunctionExpression,
    ) -> ControlFlow<()> {
        if let Some(name) = node.name() {
            self.nested.insert(name.sym());
        }
        self.function(node.parameters(), node.body())
    }

    fn visit_async_generator_expression(
        &mut self,
        node: &'ast AsyncGeneratorExpression,
    ) -> ControlFlow<()> {
        if let Some(name) = node.name() {
            self.nested.insert(name.sym());
        }
        self.function(node.parameters(), node.body())
    }

    // An arrow function's name is only the inferred `name` property.
    fn visit_arrow_function(&mut self, node: &'ast ArrowFunction) -> ControlFlow<()> {
        self.function(node.parameters(), node.body())
    }

    fn visit_async_arrow_function(&mut self, node: &'ast AsyncArrowFunction) -> ControlFlow<()> {
        self.function(node.parameters(), node.body())
    }

    fn visit_class_declaration(&mut self, node: &'ast ClassDeclaration) -> ControlFlow<()> {
        self.nested.insert(node.name().sym());
        self.with_mode(Mode::Other, node)
    }

    fn visit_class_expression(&mut self, node: &'ast ClassExpression) -> ControlFlow<()> {
        if let Some(name) = node.name() {
            self.nested.insert(name.sym());
        }
        self.with_mode(Mode::Other, node)
    }

    fn visit_call(&mut self, node: &'ast Call) -> ControlFlow<()> {
        if let Expression::Identifier(identifier) = node.function().flatten() {
            if identifier.sym() == Sym::EVAL {
                return ControlFlow::Break(());
            }
        }
        node.visit_with(self)
    }

    fn visit_with(&mut self, _: &'ast With) -> ControlFlow<()> {
        ControlFlow::Break(())
    }
}
