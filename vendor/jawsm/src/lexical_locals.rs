//! Function-unique lexical bindings.
//!
//! A `let` or `const` binding that no closure, direct eval or `with` can reach
//! (Boa's scope analysis marks such bindings non-escaping) is only ever named
//! by code in its own block. When its name is also declared exactly once in the
//! enclosing function, the translator renames the binding to a key no other
//! code uses. The binding then needs no block environment of its own, and the
//! binding optimizer can keep it in a Wasm local; the original key still
//! appears in error messages. Uniqueness avoids modelling every construct that
//! could shadow the name inside the block.
use std::{collections::HashMap, ops::ControlFlow};

use boa_ast::{
    declaration::Binding,
    function::{
        ArrowFunction, AsyncArrowFunction, AsyncFunctionDeclaration, AsyncFunctionExpression,
        AsyncGeneratorDeclaration, AsyncGeneratorExpression, ClassDeclaration, ClassExpression,
        FunctionDeclaration, FunctionExpression, GeneratorDeclaration, GeneratorExpression,
    },
    expression::literal::ObjectMethodDefinition,
    operations::bound_names,
    visitor::{VisitWith, Visitor},
};
use boa_interner::Sym;

/// Counts how often each name is declared by the code of one function,
/// excluding nested functions and classes (whose own names are counted).
#[derive(Default)]
pub(crate) struct DeclaredNames {
    pub counts: HashMap<Sym, u32>,
}

impl DeclaredNames {
    fn record(&mut self, name: Sym) {
        *self.counts.entry(name).or_default() += 1;
    }

    pub(crate) fn unique(&self, name: Sym) -> bool {
        self.counts.get(&name) == Some(&1)
    }
}

impl<'ast> Visitor<'ast> for DeclaredNames {
    type BreakTy = ();

    fn visit_binding(&mut self, node: &'ast Binding) -> ControlFlow<()> {
        for name in bound_names(node) {
            self.record(name.sym());
        }
        node.visit_with(self)
    }

    fn visit_function_declaration(&mut self, node: &'ast FunctionDeclaration) -> ControlFlow<()> {
        self.record(node.name().sym());
        ControlFlow::Continue(())
    }

    fn visit_generator_declaration(&mut self, node: &'ast GeneratorDeclaration) -> ControlFlow<()> {
        self.record(node.name().sym());
        ControlFlow::Continue(())
    }

    fn visit_async_function_declaration(
        &mut self,
        node: &'ast AsyncFunctionDeclaration,
    ) -> ControlFlow<()> {
        self.record(node.name().sym());
        ControlFlow::Continue(())
    }

    fn visit_async_generator_declaration(
        &mut self,
        node: &'ast AsyncGeneratorDeclaration,
    ) -> ControlFlow<()> {
        self.record(node.name().sym());
        ControlFlow::Continue(())
    }

    fn visit_class_declaration(&mut self, node: &'ast ClassDeclaration) -> ControlFlow<()> {
        self.record(node.name().sym());
        ControlFlow::Continue(())
    }

    fn visit_class_expression(&mut self, node: &'ast ClassExpression) -> ControlFlow<()> {
        if let Some(name) = node.name() {
            self.record(name.sym());
        }
        ControlFlow::Continue(())
    }

    fn visit_function_expression(&mut self, node: &'ast FunctionExpression) -> ControlFlow<()> {
        if let Some(name) = node.name() {
            self.record(name.sym());
        }
        ControlFlow::Continue(())
    }

    fn visit_generator_expression(&mut self, node: &'ast GeneratorExpression) -> ControlFlow<()> {
        if let Some(name) = node.name() {
            self.record(name.sym());
        }
        ControlFlow::Continue(())
    }

    fn visit_async_function_expression(
        &mut self,
        node: &'ast AsyncFunctionExpression,
    ) -> ControlFlow<()> {
        if let Some(name) = node.name() {
            self.record(name.sym());
        }
        ControlFlow::Continue(())
    }

    fn visit_async_generator_expression(
        &mut self,
        node: &'ast AsyncGeneratorExpression,
    ) -> ControlFlow<()> {
        if let Some(name) = node.name() {
            self.record(name.sym());
        }
        ControlFlow::Continue(())
    }

    fn visit_arrow_function(&mut self, _: &'ast ArrowFunction) -> ControlFlow<()> {
        ControlFlow::Continue(())
    }

    fn visit_async_arrow_function(&mut self, _: &'ast AsyncArrowFunction) -> ControlFlow<()> {
        ControlFlow::Continue(())
    }

    fn visit_object_method_definition(&mut self, _: &'ast ObjectMethodDefinition) -> ControlFlow<()> {
        ControlFlow::Continue(())
    }
}
