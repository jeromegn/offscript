//! Opt-in parser/scope/emission throughput probe, with unsupported AST operations
//! represented by a placeholder. This output is a sizing/throughput IR, not executable JS.
#[path = "../bench/tier0/counters.rs"]
mod counters;
use anyhow::{Context, Result, ensure};
use oxc_ast::ast::{Expression, FunctionBody};
use oxc_ast_visit::{Visit, walk};
use std::time::Instant;

#[derive(Default)]
struct Emitter {
    bytes: Vec<u8>,
    expressions: usize,
    placeholders: usize,
    functions: usize,
}
impl<'a> Visit<'a> for Emitter {
    fn visit_expression(&mut self, expr: &Expression<'a>) {
        // Postorder sizing stream: placeholders still visit their subtrees.
        walk::walk_expression(self, expr);
        let (op, operand) = match expr {
            Expression::Identifier(id) => (1, id.reference_id.get().map_or(0, |id| id.index() as u32)),
            expr if expr.is_literal() => (2, 0),
            Expression::StaticMemberExpression(_) | Expression::ComputedMemberExpression(_)
                | Expression::PrivateFieldExpression(_) => (3, 0),
            Expression::AssignmentExpression(_) => (4, 0),
            Expression::BinaryExpression(_) | Expression::LogicalExpression(_) => (5, 0),
            Expression::CallExpression(call) => (6, call.arguments.len() as u32),
            _ => { self.placeholders += 1; (0, 0) }
        };
        self.bytes.push(op);
        self.bytes.extend_from_slice(&operand.to_le_bytes());
        self.expressions += 1;
    }
    fn visit_function_body(&mut self, body: &FunctionBody<'a>) {
        self.functions += 1;
        self.bytes.push(7);
        self.bytes.extend_from_slice(&(self.bytes.len() as u32).to_le_bytes());
        walk::walk_function_body(self, body);
    }
}
fn main() -> Result<()> {
    ferroscript::with_guest_stack(run)
}
fn run() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let mode = args
        .first()
        .context("usage: tier0_frontend oxc|tsrs SOURCE.js ...")?;
    let sources: Vec<_> = args[1..]
        .iter()
        .map(std::fs::read_to_string)
        .collect::<std::io::Result<_>>()?;
    let bytes: usize = sources.iter().map(String::len).sum();
    let mut counters = counters::Counters::open()?;
    let phase = std::env::var("TIER0_PHASE").unwrap_or_else(|_| "parse".into());
    counters.set(phase == "parse")?;
    let start = Instant::now();
    if mode == "tsrs" {
        let region = tsrs_core::arena::Region::new(1 << 20);
        let _scope = region.enter();
        for source in sources {
            let file = tsrs_parser::parse_source_file_owned(
                tsrs_ast::SourceFileParseOptions {
                    file_name: "/probe.js".into(),
                    ..Default::default()
                },
                source,
                tsrs_core::ScriptKind::JS,
            );
            ensure!(
                file.diagnostics().is_empty(),
                "tsrs parse diagnostics: {:?}",
                file.diagnostics()
            );
            std::hint::black_box(file);
        }
        let elapsed = start.elapsed();
        counters.set(false)?;
        println!(
            "{}",
            serde_json::json!({"parser":"tsrs", "bytes":bytes, "parse_ms":elapsed.as_secs_f64()*1e3})
        );
    } else {
        ensure!(mode == "oxc", "unknown parser");
        let arena = oxc_allocator::Allocator::default();
        let scripts = sources.iter().map(|source| {
            let parsed = oxc_parser::Parser::new(&arena, source, oxc_span::SourceType::script()).parse();
            ensure!(parsed.diagnostics.is_empty(), "oxc parse diagnostics: {:?}", parsed.diagnostics);
            Ok(parsed.program)
        }).collect::<Result<Vec<_>>>()?;
        let parse = start.elapsed();
        counters.set(false)?;
        counters.set(phase == "scope")?;
        let start = Instant::now();
        for script in &scripts {
            let checked = oxc_semantic::SemanticBuilder::new().with_check_syntax_error(true).build(script);
            ensure!(checked.diagnostics.is_empty(), "oxc scope diagnostics: {:?}", checked.diagnostics);
        }
        let scope = start.elapsed();
        counters.set(false)?;
        counters.set(phase == "emit")?;
        let start = Instant::now();
        // The source size is a cheap capacity estimate, not an extra AST pass.
        // Growth remains the general fallback for unusually dense syntax.
        let mut emitter = Emitter {
            bytes: Vec::with_capacity(bytes.saturating_add(bytes / 32)),
            ..Default::default()
        };
        for script in &scripts {
            emitter.visit_program(script);
        }
        let emit = start.elapsed();
        counters.set(false)?;
        println!(
            "{}",
            serde_json::json!({"parser":"oxc", "bytes":bytes, "parse_ms":parse.as_secs_f64()*1e3,
            "scope_ms":scope.as_secs_f64()*1e3, "emit_ms":emit.as_secs_f64()*1e3,
            "bytecode_bytes":emitter.bytes.len(), "capacity":emitter.bytes.capacity(),
            "expressions":emitter.expressions, "placeholders":emitter.placeholders, "functions":emitter.functions})
        );
        std::hint::black_box(emitter);
    }
    Ok(())
}
