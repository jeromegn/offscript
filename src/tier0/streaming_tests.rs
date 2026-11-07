//! Parser protocol tests; production preparation still uses the complete AST.
use std::collections::BTreeMap;
use oxc_allocator::Allocator;
use oxc_ast::ast::*;
use oxc_ast_visit::{VisitMut, walk_mut};
use oxc_parser::{Parser, StatementEvent};
use oxc_span::{GetSpan, SourceType};

type Lists = BTreeMap<Option<u32>, Vec<String>>;

fn snapshots(source: &str, bodies: &[u32]) {
    snapshots_group(source, bodies, 1);
}

fn snapshots_group(source: &str, bodies: &[u32], count: usize) {
    let arena = Allocator::new();
    let mut parsed = Parser::new(&arena, source, SourceType::script()).parse();
    assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
    struct Oracle<'s> { bodies: &'s [u32], lists: Lists }
    impl<'a> VisitMut<'a> for Oracle<'_> {
        fn visit_function_body(&mut self, body: &mut FunctionBody<'a>) {
            walk_mut::walk_function_body(self, body);
            if self.bodies.contains(&body.span.start) {
                self.lists.insert(Some(body.span.start), body.statements.iter().map(|s| format!("{s:?}")).collect());
                body.statements.clear();
            }
        }
    }
    let mut oracle = Oracle { bodies, lists: Lists::new() };
    oracle.visit_program(&mut parsed.program);
    oracle.lists.insert(None, parsed.program.body.iter().map(|s| format!("{s:?}")).collect());
    let mut actual = Lists::new();
    let mut stack = Vec::new();
    let stream_arena = Allocator::new();
    let result = Parser::new(&stream_arena, source, SourceType::script()).parse_statement_groups(bodies, false, count, &mut |event| {
        match event {
            StatementEvent::Header { .. } => {}
            StatementEvent::Begin { body } => {
                stack.push(body);
                actual.insert(body, Vec::new());
            }
            StatementEvent::Statement { body, group, .. } => {
                assert_eq!(stack.last(), Some(&body));
                actual.get_mut(&body).unwrap().extend(group.iter().map(|statement| format!("{statement:?}")));
            }
            StatementEvent::Directive { body, directive } => {
                assert_eq!(stack.last(), Some(&body));
                assert!(!directive.expression.value.is_empty());
            }
            StatementEvent::End { body } => assert_eq!(stack.pop(), Some(body)),
        }
    }).unwrap();
    assert!(result.diagnostics.is_empty(), "{:?}", result.diagnostics);
    assert!(!result.needs_full_parse, "unexpected rewind: {source}");
    assert!(stack.is_empty());
    assert_eq!(actual, oracle.lists, "streamed syntax differs");
}

#[test]
fn streaming_groups_preserve_nested_lists_and_bound_storage() {
    let source = include_str!("../../tests/js/tier0-stream-flat-objects.js");
    for count in [2, 8, 32] { snapshots_group(source, &[source.find('{').unwrap() as u32], count); }
    let source = "var a = {x: 1, y: [2,3]};\n".repeat(20_000);
    let arena = Allocator::new();
    let mut statements = 0;
    let result = Parser::new(&arena, &source, SourceType::script())
        .parse_statement_groups(&[], false, 32, &mut |event| {
            if let StatementEvent::Statement { group, .. } = event { statements += group.len(); }
        }).unwrap();
    assert_eq!(statements, 20_000);
    assert!(result.diagnostics.is_empty() && !result.needs_full_parse);
    assert!(result.peak_statement_bytes < 80 << 10, "{}", result.peak_statement_bytes);
    assert!(arena.used_bytes() < 8192, "stable arena grew: {}", arena.used_bytes());
}

#[test]
fn streaming_parser_matches_whole_ast() {
    for source in [
        "'custom'; 'use strict'; var a = 1; a\n++a; /x+/u.test('xx');",
        "var a; ({a = 3} = input); var x = `a\r\nb${a}`; x?.method?.();",
        "for (let i = 0; i < 3; i++) { if (i) continue; } try { f(); } catch (e) { g(e); } finally { h(); }",
        "let f = (a = function(){ return 3; }) => a(); class C { #x = 1; static { this.x = 2; } m() { return this.#x; } }",
        "function f() { 'use strict'; return 1; } var z = async a => await a;",
    ] { snapshots(source, &[]); }
    let source = "'use strict'; (function(g){'use strict'; var window=this; function later(){return g;} var x = /x/.test(g); return later();})(this); print(3);";
    snapshots(source, &[source.find("{'use strict'").unwrap() as u32]);
    let source = "(function(){ var x = (function(){ var y = 2; return y; })(); return x; })();";
    snapshots(source, &source.match_indices('{').map(|(start, _)| start as u32).collect::<Vec<_>>());
}

#[test]
fn streaming_parser_preserves_syntax_errors() {
    for source in [
        "({a = 1}); print(2);", "function f(){ return {a = 1}; }",
        "let x = ;", "function f(){ var x = ; }", "var x = `unterminated",
        "({a = function(){ return {b = 2}; }});", "var x = /[/;",
        "throw\n1;", "function f(){ return /x/zz; }",
    ] {
        let arena = Allocator::new();
        let whole = Parser::new(&arena, source, SourceType::script()).parse();
        assert!(!whole.diagnostics.is_empty(), "whole parser unexpectedly accepted {source}");
        let bodies: Vec<_> = source.match_indices("{ ").map(|(start, _)| start as u32).collect();
        let arena = Allocator::new();
        let streamed = Parser::new(&arena, source, SourceType::script()).parse_statements(&bodies, &mut |_| {}).unwrap();
        let mut expected: Vec<_> = whole.diagnostics.iter().map(ToString::to_string).collect();
        let mut actual: Vec<_> = streamed.diagnostics.iter().map(ToString::to_string).collect();
        expected.sort(); actual.sort();
        assert_eq!(actual, expected, "diagnostics differ: {source}");
    }
}

#[test]
fn streaming_parser_bounds_statement_storage_and_falls_back() {
    let source = "var a = {x: 1, y: [2,3]};\n".repeat(20_000);
    let arena = Allocator::new();
    let mut count = 0;
    let result = Parser::new(&arena, &source, SourceType::script()).parse_statements(&[], &mut |event| {
        if let StatementEvent::Statement { statement, .. } = event {
            assert!(statement.span().end > statement.span().start);
            count += 1;
        }
    }).unwrap();
    assert_eq!(count, 20_000);
    assert_eq!(result.statements, count);
    assert!(result.diagnostics.is_empty());
    assert!(!result.needs_full_parse);
    assert!(result.peak_statement_bytes < 8192, "{}", result.peak_statement_bytes);
    assert!(arena.used_bytes() < 8192, "stable arena grew: {}", arena.used_bytes());
    // Missing bodies and ambiguous arrow/function reparses cannot publish
    // speculative output, even when the complete grammar accepts the source.
    let source = "var object = { x: 1 };";
    let arena = Allocator::new();
    let result = Parser::new(&arena, source, SourceType::script()).parse_statements(&[13], &mut |_| {}).unwrap();
    assert!(result.needs_full_parse);
    assert!(Parser::new(&arena, source, SourceType::mjs()).parse_statements(&[], &mut |_| {}).is_none());
    assert!(Parser::new(&arena, source, SourceType::script()).parse_statements(&[13,13], &mut |_| {}).is_none());
}

#[test]
fn streaming_parser_rewinds_discard_speculative_output() {
    // Cover grammar reparses this initializer. The first callback cannot be
    // published, even though the complete source is valid.
    let source = "var a; ({a = function(){ var x = 1; return x; }} = input);";
    let arena = Allocator::new();
    let bodies = [source.find("{ var").unwrap() as u32];
    let result = Parser::new(&arena, source, SourceType::script())
        .parse_statements(&bodies, &mut |_| {}).unwrap();
    assert!(result.diagnostics.is_empty());
    assert!(result.needs_full_parse);
    // Empty bodies still emit begin/end events and must invalidate a rewind.
    let source = "var a; ({a = function(){}} = input);";
    let arena = Allocator::new();
    let bodies = [source.find("{}").unwrap() as u32];
    let result = Parser::new(&arena, source, SourceType::script())
        .parse_statements(&bodies, &mut |_| {}).unwrap();
    assert!(result.diagnostics.is_empty());
    assert!(result.needs_full_parse);
}

#[test]
#[ignore = "external bundle AST oracle; set FERROSCRIPT_STREAMING_SOURCE and FERROSCRIPT_STREAMING_BODIES"]
fn streaming_parser_external_source() {
    let path = std::env::var("FERROSCRIPT_STREAMING_SOURCE").expect("source path");
    let bodies = std::env::var("FERROSCRIPT_STREAMING_BODIES").expect("comma-separated body offsets")
        .split(',').map(|s| s.parse::<u32>().unwrap()).collect::<Vec<_>>();
    snapshots(&std::fs::read_to_string(path).unwrap(), &bodies);
}

#[test]
fn streaming_parser_callbacks_can_parse_independent_sources() {
    let source = "(function(){ var first = 1; var second = 2; return first + second; })(); print(3);";
    let arena = Allocator::new();
    let mut calls = 0;
    let result = Parser::new(&arena, source, SourceType::script())
        .parse_statements(&[source.find('{').unwrap() as u32], &mut |event| {
            if let StatementEvent::Statement { statement, .. } = event {
                let before = format!("{statement:?}");
                let nested_arena = Allocator::new();
                let nested = Parser::new(&nested_arena, "var nested = 'different source';", SourceType::script()).parse();
                assert!(nested.diagnostics.is_empty());
                assert_eq!(before, format!("{statement:?}"));
                calls += 1;
            }
        }).unwrap();
    assert!(result.diagnostics.is_empty());
    assert!(!result.needs_full_parse);
    assert_eq!(calls, 5);
}

#[test]
fn streaming_parser_keeps_deferred_packets_until_statement_callback() {
    use oxc_allocator::CloneIn;
    let source = "var first = function(a) { return a + external; }; function second(b) { let local = b; return () => local + first; }";
    let arena = Allocator::new();
    let mut functions = 0;
    let mut scopes_seen = 0;
    let parsed = Parser::new(&arena, source, SourceType::script())
        .with_options(oxc_parser::ParseOptions {
            preparse_function_body: Some(super::preparse::summarize_function),
            preparse_syntax_only: true,
            ..crate::early_errors::options(Default::default())
        }).parse_statements(&[], &mut |event| {
            if let StatementEvent::Statement { statement, scopes, functions: leaves, names, .. } = event {
                assert!(!scopes.is_empty());
                assert!(scopes.windows(2).all(|w| w[0].span.start < w[1].span.start));
                functions += leaves.len();
                scopes_seen += scopes.len();
                assert!(names.iter().all(|name| !name.is_empty()));
                assert!(scopes.iter().flat_map(|p| &p.references).any(|(id, _)| id.name == "external" || id.name == "first"));
                // The callback can use the production semantic builder before
                // packet references and statement storage are retired together.
                let scratch = Allocator::new();
                let mut program = Parser::new(&scratch, "", SourceType::script()).parse().program;
                program.source_text = source;
                program.body.push(statement.clone_in(&scratch));
                let checked = crate::early_errors::semantics(Default::default())
                    .with_preparsed_scopes(scopes).build(&program);
                assert!(checked.diagnostics.is_empty(), "{:?}", checked.diagnostics);
                assert!(checked.semantic.scoping().symbols_len() > 0);
            }
        }).unwrap();
    assert!(!parsed.needs_full_parse);
    assert!(parsed.diagnostics.is_empty());
    assert_eq!(functions, 3);
    assert_eq!(parsed.preparsed_functions, functions);
    assert!(scopes_seen >= functions);
}

#[test]
fn streaming_parser_preserves_selected_lists_inside_preparsable_ancestors() {
    let source = "function outer() { function inner() { var value = 1; return value; } return inner; }";
    let body = source.find("{ var").unwrap() as u32;
    let arena = Allocator::new();
    let mut selected_statements = 0;
    let parsed = Parser::new(&arena, source, SourceType::script())
        .with_options(oxc_parser::ParseOptions {
            preparse_function_body: Some(super::preparse::summarize_function),
            preparse_syntax_only: true,
            ..crate::early_errors::options(Default::default())
        }).parse_statements(&[body], &mut |event| {
            if let StatementEvent::Statement { body: Some(at), .. } = event {
                assert_eq!(at, body);
                selected_statements += 1;
            }
        }).unwrap();
    assert!(!parsed.needs_full_parse);
    assert!(parsed.diagnostics.is_empty());
    assert_eq!(selected_statements, 2);
}

#[test]
fn streaming_parser_bounds_deferred_packet_storage() {
    let source = "var f = function(a) { return a + external; };\n".repeat(10_000);
    let arena = Allocator::new();
    let mut callbacks = 0;
    let parsed = Parser::new(&arena, &source, SourceType::script())
        .with_options(oxc_parser::ParseOptions {
            preparse_function_body: Some(super::preparse::summarize_function),
            preparse_syntax_only: true,
            ..crate::early_errors::options(Default::default())
        }).parse_statements(&[], &mut |event| {
            if let StatementEvent::Statement { scopes, functions, .. } = event {
                assert_eq!(scopes.len(), 1);
                assert_eq!(functions.len(), 1);
                callbacks += 1;
            }
        }).unwrap();
    assert!(!parsed.needs_full_parse);
    assert!(parsed.diagnostics.is_empty());
    assert_eq!(callbacks, 10_000);
    assert_eq!(parsed.preparsed_functions, callbacks);
    assert!(arena.used_bytes() < 8192, "stable arena grew: {}", arena.used_bytes());
    assert!(parsed.peak_statement_bytes < 8192);
}
