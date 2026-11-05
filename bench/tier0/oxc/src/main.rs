//! Separate probe crate: no new dependency in Ferroscript's normal build.
#[path = "../../counters.rs"]
mod counters;
use std::{hint::black_box, time::Instant};
fn main() {
    let sources: Vec<_> = std::env::args()
        .skip(1)
        .map(|p| std::fs::read_to_string(p).unwrap())
        .collect();
    let mut counters = counters::Counters::open().unwrap();
    counters.set(true).unwrap();
    let start = Instant::now();
    let allocator = oxc_allocator::Allocator::default();
    for source in &sources {
        let parsed =
            oxc_parser::Parser::new(&allocator, source, oxc_span::SourceType::cjs()).parse();
        assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
        black_box(parsed);
    }
    let elapsed = start.elapsed();
    counters.set(false).unwrap();
    println!(
        "{{\"parser\":\"oxc\",\"parse_ms\":{:.6}}}",
        elapsed.as_secs_f64() * 1000.0
    );
}
