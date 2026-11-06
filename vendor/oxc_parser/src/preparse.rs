//! Isolated, bounded parse-then-discard driver. Summaries own their data.
//! Unsupported bodies cross the scratch lifetime only through a deep clone
//! into the main arena.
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
        params: &FormalParameters<'a>,
        id: Option<&BindingIdentifier<'a>>,
        kind: FunctionKind,
        context: Context,
    ) -> Option<ArenaBox<'a, FunctionBody<'a>>> {
        let callback = self.options.preparse_function_body?;
        // A prefix, not a copied substring: all spans retain original offsets.
        // EOF within a token/production fails speculation and uses eager parsing.
        let limit = self.source_text.floor_char_boundary((start as usize).saturating_add(32 * 1024).min(self.source_text.len()));
        if self.cur_start() as usize >= limit { return None; }
        let main_allocated = self.options.measure_function_bodies.then(|| self.allocator().used_bytes());
        let mut scratch = self.function_scratch.take().unwrap_or_default();
        let summary = crate::parser_parse::summarize_function(&scratch, self.allocator(), &self.source_text[..limit],
            self.source_type, self.options, context, start, self.cur_start(), params, id, kind, callback);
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

        // A valid but unsupported leaf has already been parsed. Transfer its
        // cloned full AST rather than paying for lexing/grammar a second time.
        let summary = match summary {
            Ok(summary) => summary,
            Err(body) => {
                if let Some(allocated) = main_allocated {
                    self.function_body_allocations.push((span, self.allocator().used_bytes() - allocated));
                }
                return Some(body);
            }
        };
        let mut directives = ArenaVec::new_in(self);
        if let Some(span) = summary.strict {
            directives.push(Directive::new(span, StringLiteral::new(span, "use strict", None, self), "use strict", self));
        }
        use oxc_syntax::{reference::ReferenceFlags, symbol::SymbolFlags};
        let declarations = summary.declarations.into_iter().map(|declaration| {
            let name = self.summary_ident(declaration.span, &declaration.name);
            let flags = match declaration.kind {
                VariableDeclarationKind::Const => SymbolFlags::BlockScopedVariable | SymbolFlags::ConstVariable,
                VariableDeclarationKind::Let => SymbolFlags::BlockScopedVariable,
                _ => SymbolFlags::FunctionScopedVariable,
            };
            (declaration.span, name, flags)
        }).collect();
        let references = summary.references.into_iter().map(|reference| {
            let name = self.summary_ident(reference.span, &reference.name);
            let mut flags = ReferenceFlags::empty();
            if reference.read { flags |= ReferenceFlags::Read; }
            if reference.write { flags |= ReferenceFlags::Write; }
            (IdentifierReference::new(reference.span, name, self), flags)
        }).collect();
        self.preparsed_scopes.push(oxc_ast::preparse::ScopeSummary {
            span, declarations, references, this: summary.this, new_target: summary.new_target,
        });
        for name in summary.names {
            self.preparsed_names.push(self.allocator().alloc_str(&name));
        }
        self.preparsed_functions.push((Span::new(start, span.end), summary.nodes, summary.shareable));
        Some(FunctionBody::boxed(span, directives, ArenaVec::new_in(self), self))
    }
}
