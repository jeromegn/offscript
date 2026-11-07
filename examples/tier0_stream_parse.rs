//! Parser-only streaming experiment. This does not prepare executable units or
//! replace the preparation probe; scope/catalog/emission integration is pending.
#[path = "../bench/tier0/counters.rs"]
mod counters;

use anyhow::{Context, Result, ensure};
use oxc_parser::{Parser, StatementEvent};
use oxc_span::SourceType;
use std::time::Instant;

fn main() -> Result<()> { ferroscript::with_guest_stack(run) }

fn run() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    ensure!(args.len() >= 2, "usage: tier0_stream_parse whole|stream SOURCE.js [BODY_BRACE_OFFSET ...]");
    let source = std::fs::read_to_string(&args[1]).context("source")?;
    let bodies = args[2..].iter().map(|s| s.parse::<u32>()).collect::<std::result::Result<Vec<_>, _>>()?;
    let arena = oxc_allocator::Allocator::new();
    let mut counters = counters::Counters::open()?;
    counters.set(true)?;
    let start = Instant::now();
    let mut statements = 0;
    let mut peak_statement_bytes = 0;
    let mut peak_statement_capacity = 0;
    if args[0] == "stream" {
        let parsed = Parser::new(&arena, &source, SourceType::script())
            .parse_statements(&bodies, &mut |event| {
                if matches!(event, StatementEvent::Statement { .. }) { statements += 1; }
            }).context("unsupported streaming request")?;
        ensure!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
        ensure!(!parsed.needs_full_parse, "streamed statements require whole-file fallback");
        peak_statement_bytes = parsed.peak_statement_bytes;
        peak_statement_capacity = parsed.peak_statement_capacity;
    } else {
        ensure!(args[0] == "whole", "unknown mode");
        let parsed = Parser::new(&arena, &source, SourceType::script()).parse();
        ensure!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
        std::hint::black_box(&parsed.program);
    }
    let elapsed = start.elapsed();
    counters.set(false)?;
    println!("{}", serde_json::json!({"mode": args[0], "source_bytes": source.len(),
        "parse_ms": elapsed.as_secs_f64() * 1e3, "statements": statements,
        "stable_used": arena.used_bytes(), "stable_capacity": arena.capacity(),
        "peak_statement_bytes": peak_statement_bytes, "peak_statement_capacity": peak_statement_capacity}));
    Ok(())
}
