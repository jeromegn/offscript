//! Isolated, bounded parse-then-discard driver. Owned summaries are the only
//! values allowed to escape the scratch parser/allocator lifetime.
use oxc_allocator::{ArenaBox, ArenaVec, GetAllocator};
use oxc_ast::ast::*;
use oxc_span::Span;
use oxc_str::Ident;

use crate::{Context, ParserConfig, ParserImpl, js::FunctionKind};

pub struct SummaryDeclaration {
    pub span: Span,
    pub name: String,
    pub kind: VariableDeclarationKind,
}
pub struct SummaryReference {
    pub span: Span,
    pub name: String,
    pub read: bool,
    pub write: bool,
}
/// Validated leaf facts. Declarations are function-scope bindings only; a
/// callback must fall back for layouts it cannot represent in this packet.
pub struct FunctionBodySummary {
    pub declarations: Vec<SummaryDeclaration>,
    pub references: Vec<SummaryReference>,
    pub names: Vec<String>,
    pub strict: Option<Span>,
    pub this: bool,
    pub new_target: bool,
    pub nodes: usize,
    pub shareable: bool,
}

impl<'a, C: ParserConfig> ParserImpl<'a, C> {
    fn summary_ident(&self, span: Span, decoded: &str) -> Ident<'a> {
        // Most spellings already belong to the caller's source. Only escaped
        // identifiers need an independently owned decoded copy in the main arena.
        match self.source_text.get(span.start as usize..span.end as usize) {
            Some(raw) if raw == decoded => Ident::from(raw),
            _ => Ident::from_str_in(decoded, self),
        }
    }

    pub(crate) fn preparse_general_function_body(
        &mut self,
        start: u32,
        parameters_start: u32,
        id: Option<&BindingIdentifier<'a>>,
        kind: FunctionKind,
        context: Context,
    ) -> Option<ArenaBox<'a, FunctionBody<'a>>> {
        let callback = self.options.preparse_function_body?;
        // A prefix, not a copied substring: all spans retain original offsets.
        // EOF within a token/production fails speculation and uses eager parsing.
        let limit = self.source_text.floor_char_boundary((start as usize).saturating_add(32 * 1024).min(self.source_text.len()));
        if parameters_start as usize >= limit { return None; }
        let mut scratch = self.function_scratch.take().unwrap_or_default();
        let summary = crate::parser_parse::summarize_function(&scratch, &self.source_text[..limit],
            self.source_type, self.options, context, start, parameters_start, id, kind, callback);
        scratch.reset();
        // Script-local reuse only. No additional thread-local roots or idle
        // timers: this arena dies with ParserImpl at the end of the script.
        if scratch.capacity() <= 2 * 1024 * 1024 { self.function_scratch = Some(scratch); }
        let (span, summary) = summary?;
        // Leave outside-body lexing to the main lexer: the next token can own
        // an escaped spelling which must live in the main allocator.
        self.lexer.seek_offset(span.end);
        self.prev_token_end = span.end;
        self.token = self.lexer.next_token();

        let mut directives = ArenaVec::new_in(self);
        if let Some(span) = summary.strict {
            directives.push(Directive::new(span, StringLiteral::new(span, "use strict", None, self), "use strict", self));
        }
        let mut statements = ArenaVec::with_capacity_in(summary.declarations.len() + summary.references.len() + 2, self);
        for declaration in summary.declarations {
            let name = self.summary_ident(declaration.span, &declaration.name);
            let pattern = BindingPattern::BindingIdentifier(BindingIdentifier::boxed(declaration.span, name, self));
            // Initializer expressions never execute. Const still needs a
            // syntactically valid witness for the outer semantic checker.
            let init = (declaration.kind == VariableDeclarationKind::Const)
                .then(|| Expression::BooleanLiteral(BooleanLiteral::boxed(declaration.span, true, self)));
            let mut bindings = ArenaVec::with_capacity_in(1, self);
            bindings.push(VariableDeclarator::new(declaration.span, pattern, None, init, false, self));
            statements.push(Statement::VariableDeclaration(VariableDeclaration::boxed(declaration.span, declaration.kind, bindings, false, self)));
        }
        for reference in summary.references {
            let name = self.summary_ident(reference.span, &reference.name);
            let id = IdentifierReference::boxed(reference.span, name, self);
            let expression = if reference.write {
                Expression::AssignmentExpression(AssignmentExpression::boxed(reference.span,
                    if reference.read { oxc_syntax::operator::AssignmentOperator::Addition } else { oxc_syntax::operator::AssignmentOperator::Assign },
                    AssignmentTarget::AssignmentTargetIdentifier(id),
                    Expression::BooleanLiteral(BooleanLiteral::boxed(reference.span, true, self)), self))
            } else { Expression::Identifier(id) };
            statements.push(Statement::ExpressionStatement(ExpressionStatement::boxed(reference.span, expression, self)));
        }
        if summary.this {
            statements.push(Statement::ExpressionStatement(ExpressionStatement::boxed(span,
                Expression::ThisExpression(ThisExpression::boxed(span, self)), self)));
        }
        if summary.new_target {
            statements.push(Statement::ExpressionStatement(ExpressionStatement::boxed(span,
                Expression::NewTarget(NewTarget::boxed(span, self)), self)));
        }
        for name in summary.names {
            self.preparsed_names.push(self.allocator().alloc_str(&name));
        }
        self.preparsed_functions.push((Span::new(start, span.end), summary.nodes, summary.shareable));
        Some(FunctionBody::boxed(span, directives, statements, self))
    }
}
