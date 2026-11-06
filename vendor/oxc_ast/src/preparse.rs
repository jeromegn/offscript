//! Validated, non-executable body facts for engine-only lazy parsing.
//! Names borrow the main parse arena; no scratch pointers survive.
use crate::ast::IdentifierReference;
use oxc_span::Span;
use oxc_str::Ident;
use oxc_syntax::{reference::ReferenceFlags, symbol::SymbolFlags};

pub struct ScopeSummary<'a> {
    pub span: Span,
    pub declarations: Vec<(Span, Ident<'a>, SymbolFlags)>,
    pub references: Vec<(IdentifierReference<'a>, ReferenceFlags)>,
    pub this: bool,
    pub new_target: bool,
}
