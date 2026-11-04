//! Read-only scope sizing for the cold-load coverage report; no JS execution.
use anyhow::{Context, Result, ensure};
use oxc_ast::AstKind;
use oxc_ast_visit::Visit;
use serde::Serialize;
#[derive(Serialize)]
struct Row {
    start: u32,
    end: u32,
    bytes: u32,
    bindings: usize,
    parameters: usize,
    arrow: bool,
}
fn main() -> Result<()> {
    ferroscript::with_guest_stack(run)
}
fn run() -> Result<()> {
    let path = std::env::args().nth(1).context("source.js")?;
    let source = std::fs::read_to_string(&path)?;
    let allocator = oxc_allocator::Allocator::default();
    let parsed = oxc_parser::Parser::new(&allocator, &source, oxc_span::SourceType::cjs()).parse();
    ensure!(parsed.diagnostics.is_empty(), "parse diagnostics");
    let semantic = oxc_semantic::SemanticBuilder::new_compiler().build(&parsed.program);
    ensure!(semantic.diagnostics.is_empty(), "semantic diagnostics");
    struct Scan<'s> {
        scopes: &'s oxc_semantic::Scoping,
        rows: Vec<Row>,
    }
    impl<'a> Visit<'a> for Scan<'_> {
        fn enter_node(&mut self, node: AstKind<'a>) {
            let (span, scope, parameters, arrow) = match node {
                AstKind::Function(f) => (f.span, f.scope_id.get(), f.params.items.len(), false),
                AstKind::ArrowFunctionExpression(f) => {
                    (f.span, f.scope_id.get(), f.params.items.len(), true)
                }
                _ => return,
            };
            self.rows.push(Row {
                start: span.start,
                end: span.end,
                bytes: span.size(),
                bindings: scope.map_or(0, |id| self.scopes.get_bindings(id).len()),
                parameters,
                arrow,
            });
        }
    }
    let mut scan = Scan {
        scopes: semantic.semantic.scoping(),
        rows: Vec::new(),
    };
    scan.visit_program(&parsed.program);
    let functions = scan.rows.len();
    let over_register_limit = scan.rows.iter().filter(|r| r.bindings > 512).count();
    scan.rows.sort_by_key(|r| std::cmp::Reverse(r.bytes));
    scan.rows.truncate(10);
    println!(
        "{}",
        serde_json::json!({"path":path,"source_bytes":source.len(),"functions":functions,
        "function_scopes_over_512_bindings":over_register_limit,"largest":scan.rows})
    );
    Ok(())
}
