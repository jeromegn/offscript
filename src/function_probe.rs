//! Opt-in first-call instrumentation. Probes use checked oxc syntax and the
//! original function catalog, so profile coordinates and reflected source stay
//! intact. Measurement runs compile eagerly: deferred source must not discard
//! the injected AST. Nothing is allocated when the flag is absent.
use anyhow::Result;
use oxc_allocator::{Allocator, TakeIn, Vec};
use oxc_ast::{ast::*, builder::AstBuilder};
use oxc_ast_visit::{VisitMut, walk_mut};
use oxc_span::{GetSpan, SPAN};
use oxc_syntax::scope::ScopeFlags;
use oxc_syntax::{
    number::NumberBase,
    operator::{AssignmentOperator, LogicalOperator},
};
use std::fmt::Write;

struct Probe<'s, 'a> {
    arena: &'a Allocator,
    catalog: &'s crate::function_catalog::FunctionCatalog,
    script: usize,
    next: &'s mut usize,
    table: &'s mut String,
}

impl<'a> Probe<'_, 'a> {
    fn statement(&mut self, scope: usize) -> Statement<'a> {
        let function = &self.catalog.functions[self.catalog.scopes[scope].function as usize];
        let id = *self.next;
        *self.next += 1;
        let _ = writeln!(
            self.table,
            "{id} {} {} {} {} {}",
            self.script,
            function.start.line,
            function.start.column,
            function.end.line,
            function.end.column
        );
        // Construct only the fixed probe expression. Cloning a generic
        // Statement would retain clone implementations for every AST variant.
        let builder = AstBuilder::new(self.arena);
        let seen = || {
            StaticMemberExpression::boxed(
                SPAN,
                Expression::new_identifier(SPAN, "globalThis", &builder),
                IdentifierName::new(SPAN, "__fsProbeSeen", &builder),
                false,
                &builder,
            )
        };
        let number = |value| {
            Expression::new_numeric_literal(SPAN, value, None, NumberBase::Decimal, &builder)
        };
        let initialize = Expression::new_assignment_expression(
            SPAN,
            AssignmentOperator::Assign,
            AssignmentTarget::StaticMemberExpression(seen()),
            Expression::new_array_expression(SPAN, Vec::new_in(&builder), &builder),
            &builder,
        );
        let array = Expression::new_logical_expression(
            SPAN,
            Expression::StaticMemberExpression(seen()),
            LogicalOperator::Or,
            initialize,
            &builder,
        );
        let test = Expression::new_computed_member_expression(
            SPAN,
            array,
            number(id as f64),
            false,
            &builder,
        );
        let mark = Expression::new_assignment_expression(
            SPAN,
            AssignmentOperator::Assign,
            AssignmentTarget::ComputedMemberExpression(ComputedMemberExpression::boxed(
                SPAN,
                Expression::StaticMemberExpression(seen()),
                number(id as f64),
                false,
                &builder,
            )),
            number(1.0),
            &builder,
        );
        let text = self.arena.alloc_str(&format!("probe {id}"));
        let arguments = Vec::from_array_in(
            [Argument::StringLiteral(StringLiteral::boxed(
                SPAN, text, None, &builder,
            ))],
            &builder,
        );
        let print = Expression::new_call_expression(
            SPAN,
            Expression::new_identifier(SPAN, "print", &builder),
            None,
            arguments,
            false,
            &builder,
        );
        let first = Expression::new_sequence_expression(
            SPAN,
            Vec::from_array_in([mark, print], &builder),
            &builder,
        );
        let expression =
            Expression::new_logical_expression(SPAN, test, LogicalOperator::Or, first, &builder);
        Statement::ExpressionStatement(ExpressionStatement::boxed(SPAN, expression, &builder))
    }
}

impl<'a> VisitMut<'a> for Probe<'_, 'a> {
    fn visit_function(&mut self, function: &mut Function<'a>, flags: ScopeFlags) {
        walk_mut::walk_function(self, function, flags);
        if let Some(body) = &mut function.body {
            let statement = self.statement(
                function
                    .scope_id
                    .get()
                    .expect("checked function scope")
                    .index(),
            );
            body.statements.insert(0, statement);
        }
    }

    fn visit_arrow_function_expression(&mut self, function: &mut ArrowFunctionExpression<'a>) {
        walk_mut::walk_arrow_function_expression(self, function);
        let statement = self.statement(
            function
                .scope_id
                .get()
                .expect("checked arrow scope")
                .index(),
        );
        if let ArrowFunctionBody::FunctionBody(body) = &mut function.body {
            body.statements.insert(0, statement);
        } else {
            let builder = AstBuilder::new(self.arena);
            let expression = function.body.take_in(&self.arena).into_expression();
            let span = expression.span();
            let mut statements = oxc_allocator::Vec::with_capacity_in(2, &self.arena);
            statements.push(statement);
            statements.push(Statement::ReturnStatement(ReturnStatement::boxed(
                span,
                Some(expression),
                &builder,
            )));
            function.body = ArrowFunctionBody::FunctionBody(FunctionBody::boxed(
                span,
                oxc_allocator::Vec::new_in(&self.arena),
                statements,
                &builder,
            ));
        }
    }
}

#[cold]
#[inline(never)]
pub(crate) fn instrument<'a>(
    scripts: &mut [crate::oxc_native::Script<'a>],
    arena: &'a Allocator,
    path: &std::ffi::OsStr,
) -> Result<()> {
    let mut next = 0;
    let mut table = String::new();
    for (script, prepared) in scripts.iter_mut().enumerate() {
        Probe {
            arena,
            catalog: &prepared.catalog,
            script,
            next: &mut next,
            table: &mut table,
        }
        .visit_program(&mut prepared.program);
        prepared.refresh_after_probe()?;
    }
    std::fs::write(path, table)?;
    Ok(())
}
