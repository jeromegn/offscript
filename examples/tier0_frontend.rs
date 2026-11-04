//! Opt-in parser/scope/emission throughput probe, with unsupported AST operations
//! represented by a placeholder. This output is a sizing/throughput IR, not executable JS.
#[path = "../bench/tier0/counters.rs"]
mod counters;
use anyhow::{Context, Result, ensure};
use boa_ast::{
    Script,
    expression::Expression,
    visitor::{VisitWith, Visitor},
};
use boa_interner::Interner;
use boa_parser::{Parser, Source};
use std::{ops::ControlFlow, time::Instant};

#[derive(Default)]
struct Emitter {
    bytes: Vec<u8>,
    expressions: usize,
    placeholders: usize,
    functions: usize,
}
impl<'a> Visitor<'a> for Emitter {
    type BreakTy = ();
    fn visit_expression(&mut self, expr: &'a Expression) -> ControlFlow<()> {
        // Visit children first. A compact postorder stream contains an opcode
        // and a u32 operand. Placeholder subtrees are still fully traversed.
        expr.visit_with(self)?;
        let (op, operand) = match expr {
            Expression::Identifier(id) => (1, id.sym().get() as u32),
            Expression::Literal(_) => (2, 0),
            Expression::PropertyAccess(_) => (3, 0),
            Expression::Assign(_) => (4, 0),
            Expression::Binary(_) => (5, 0),
            Expression::Call(c) => (6, c.args().len() as u32),
            _ => {
                self.placeholders += 1;
                (0, 0)
            }
        };
        self.bytes.push(op);
        self.bytes.extend_from_slice(&operand.to_le_bytes());
        self.expressions += 1;
        ControlFlow::Continue(())
    }
    fn visit_function_body(
        &mut self,
        body: &'a boa_ast::function::FunctionBody,
    ) -> ControlFlow<()> {
        self.functions += 1;
        self.bytes.push(7);
        self.bytes
            .extend_from_slice(&(self.bytes.len() as u32).to_le_bytes());
        body.visit_with(self)
    }
}
fn main() -> Result<()> {
    ferroscript::with_guest_stack(run)
}
fn run() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let mode = args
        .first()
        .context("usage: tier0_frontend boa|tsrs SOURCE.js ...")?;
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
        ensure!(mode == "boa", "unknown parser");
        let mut interner = Interner::default();
        let mut scripts: Vec<Script> = sources
            .iter()
            .map(|s| Parser::new(Source::from_bytes(s)).parse_script_syntax(&mut interner))
            .collect::<std::result::Result<_, _>>()
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        let parse = start.elapsed();
        counters.set(false)?;
        counters.set(phase == "scope")?;
        let start = Instant::now();
        for script in &mut scripts {
            boa_parser::parser::analyze_script_scope(
                script,
                &boa_ast::scope::Scope::default(),
                &interner,
            )
            .map_err(|e| anyhow::anyhow!("{e}"))?;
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
            let _ = script.visit_with(&mut emitter);
        }
        let emit = start.elapsed();
        counters.set(false)?;
        println!(
            "{}",
            serde_json::json!({"parser":"boa", "bytes":bytes, "parse_ms":parse.as_secs_f64()*1e3,
            "scope_ms":scope.as_secs_f64()*1e3, "emit_ms":emit.as_secs_f64()*1e3,
            "bytecode_bytes":emitter.bytes.len(), "capacity":emitter.bytes.capacity(),
            "expressions":emitter.expressions, "placeholders":emitter.placeholders, "functions":emitter.functions})
        );
        std::hint::black_box(emitter);
    }
    Ok(())
}
