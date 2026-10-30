//! A measurement aid for lazy compilation (docs/lazy-compilation.md): with
//! `FERROSCRIPT_PROBE_FUNCTIONS=<file>`, a unit's source-defined functions
//! print `probe <id>` the first time each runs, and `<file>` receives each
//! id's script index and source span (line and column of its first and last
//! token). Not for programs whose output matters: it changes their output
//! and their function bodies.
use anyhow::Result;
use boa_ast::{
    Script, StatementListItem,
    function::FunctionBody,
    visitor::{VisitWith, VisitorMut},
};
use boa_interner::Interner;
use boa_parser::{Parser, Source};
use std::fmt::Write;
use std::ops::ControlFlow;

struct Probe<'a> {
    interner: &'a mut Interner,
    script: usize,
    next: &'a mut usize,
    table: &'a mut String,
    error: Option<anyhow::Error>,
}

impl<'ast> VisitorMut<'ast> for Probe<'_> {
    type BreakTy = ();

    fn visit_function_body_mut(&mut self, body: &'ast mut FunctionBody) -> ControlFlow<()> {
        let _ = body.visit_with_mut(self);
        let Some(span) = body.source_span() else {
            return ControlFlow::Continue(());
        };
        let id = *self.next;
        *self.next += 1;
        let _ = writeln!(
            self.table,
            "{id} {} {} {} {} {}",
            self.script,
            span.start().line_number(),
            span.start().column_number(),
            span.end().line_number(),
            span.end().column_number()
        );
        let text = format!(
            "(globalThis.__fsProbeSeen || (globalThis.__fsProbeSeen = []))[{id}] || ((globalThis.__fsProbeSeen[{id}] = 1), print(\"probe {id}\"));"
        );
        let probe = match Parser::new(Source::from_bytes(&text)).parse_script(&boa_ast::scope::Scope::default(), self.interner) {
            Ok(script) => script.statements().statements()[0].clone(),
            Err(error) => {
                self.error = Some(anyhow::anyhow!("probe parse: {error}"));
                return ControlFlow::Break(());
            }
        };
        let mut items: Vec<StatementListItem> = Vec::with_capacity(body.statements().len() + 1);
        items.push(probe);
        items.extend(body.statements().iter().cloned());
        *body = FunctionBody::new(items, body.strict()).with_source_span(span);
        ControlFlow::Continue(())
    }
}

/// Instruments `scripts` when `FERROSCRIPT_PROBE_FUNCTIONS` names a file.
pub(crate) fn instrument(scripts: &mut [Script], interner: &mut Interner) -> Result<()> {
    let Some(path) = std::env::var_os("FERROSCRIPT_PROBE_FUNCTIONS") else {
        return Ok(());
    };
    let mut next = 0;
    let mut table = String::new();
    for (index, script) in scripts.iter_mut().enumerate() {
        let mut probe = Probe { interner, script: index, next: &mut next, table: &mut table, error: None };
        let _ = script.visit_with_mut(&mut probe);
        if let Some(error) = probe.error {
            return Err(error);
        }
    }
    std::fs::write(path, table)?;
    Ok(())
}
