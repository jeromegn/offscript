//! Experimental sparse semantic/catalog replay. No fragment AST, borrowed name,
//! or fragment-local ID survives its callback. Executable linking is separate.
use super::stream_scope::{self, Declaration, Summary};
use crate::function_catalog::{FunctionCatalog, Storage};
use oxc_allocator::Allocator;
use oxc_parser::{Parser, StatementEvent};
use oxc_semantic::Scoping;
use oxc_span::SourceType;
use oxc_syntax::{node::NodeId, scope::ScopeId};
use oxc_syntax::reference::ReferenceId;

type Pending<'s> = Vec<(ReferenceId, usize, &'s str, &'s Declaration)>;

fn retire<T>(buffer: &mut Vec<T>) {
    buffer.clear();
    if buffer.capacity() * std::mem::size_of::<T>() > 2 << 20 { *buffer = Vec::new(); }
}

#[derive(Default, Debug)]
pub(super) struct Replay {
    pub statements: usize,
    pub references: usize,
    pub bindings: usize,
    pub functions: usize,
    pub peak_catalog_bytes: usize,
    pub peak_statement_bytes: usize,
}

fn lookup<'s>(summary: &'s Summary, mut list: usize, name: &str) -> Option<(usize, &'s str, &'s Declaration)> {
    loop {
        if let Some((name, declaration)) = summary.lists[list].declarations.get_key_value(name) {
            return Some((list, name, declaration));
        }
        if name == "arguments" && list != 0 && !summary.lists[list].arrow { return None; }
        list = summary.lists[list].parent?;
    }
}

/// Resolve siblings on demand, after the fragment's own scopes have resolved.
/// Copying the complete list into every fragment would cost O(statements *
/// bindings). This pass costs O(unresolved uses * selected-list depth), plus
/// one symbol per distinct referenced sibling in this fragment.
fn link<'s>(summary: &'s Summary, list: usize, root: ScopeId, scopes: &mut Scoping, pending: &mut Pending<'s>) -> usize {
    debug_assert!(pending.is_empty());
    for (name, references) in scopes.root_unresolved_references() {
        let Some((owner, name, declaration)) = lookup(summary, list, name.as_str()) else { continue };
        for &id in references {
            if name == "arguments" && scopes.scope_ancestors(scopes.get_reference(id).scope_id())
                .take_while(|&scope| scope != root)
                .any(|scope| { let flags = scopes.scope_flags(scope); flags.is_function() && !flags.is_arrow() })
            { continue; }
            pending.push((id, owner, name, declaration));
        }
    }
    for &(id, owner, name, declaration) in pending.iter() {
        let scope = if owner == list { root } else { scopes.root_scope_id() };
        let symbol = scopes.get_binding(scope, name.into()).unwrap_or_else(|| {
            let symbol = scopes.create_symbol(declaration.span, name.into(), declaration.flags, scope, NodeId::DUMMY);
            scopes.add_binding(scope, name.into(), symbol);
            symbol
        });
        scopes.get_reference_mut(id).set_symbol_id(symbol);
        scopes.add_resolved_reference(symbol, id);
    }
    scopes.remove_resolved_root_references();
    let linked = pending.len();
    retire(pending);
    linked
}

pub(super) fn replay(source: &str, bodies: &[u32], summary: &Summary) -> Result<Replay, &'static str> {
    replay_with(source, bodies, summary, &mut |_, _, _, _| {})
}

pub(super) fn replay_with(source: &str, bodies: &[u32], summary: &Summary,
    observe: &mut dyn FnMut(usize, &FunctionCatalog, &Scoping, &[Option<u32>]),
) -> Result<Replay, &'static str> {
    replay_fragments(source, bodies, summary, false, &mut |list, catalog, scopes, canonical, _, _, _, _, _| {
        observe(list, catalog, scopes, canonical); Ok(())
    })
}

pub(super) fn replay_fragments(source: &str, bodies: &[u32], summary: &Summary, legacy_timers: bool,
    consume: &mut dyn for<'a> FnMut(usize, &mut FunctionCatalog, &Scoping, &[Option<u32>], &'a oxc_ast::ast::Statement<'a>,
        &'a [(oxc_span::Span, usize, bool)], &'a [oxc_ast::preparse::ScopeSummary<'a>],
        crate::function_catalog::StaticNames, foldhash::HashSet<u32>) -> Result<(), &'static str>,
) -> Result<Replay, &'static str> {
    if !source.is_ascii() { return Err("Unicode replay needs a shared source-position index"); }
    if summary.lists.iter().skip(1).any(|list| !list.replay_context) {
        return Err("replay requires direct anonymous simple function/arrow lists");
    }
    let stable = Allocator::new();
    let header_arena = Allocator::new();
    let headers = stream_scope::context_headers(source, &header_arena);
    let mut reusable = Scoping::default();
    let mut output = Replay::default();
    let mut pending = Pending::new();
    let mut canonical = Vec::new();
    let mut failure = None;
    let parsed = Parser::new(&stable, source, SourceType::script())
        .with_options(oxc_parser::ParseOptions {
            preparse_function_body: Some(super::preparse::summarize_function),
            preparse_syntax_only: true,
            ..crate::early_errors::options(Default::default())
        }).parse_statements(bodies, &mut |event| {
            if failure.is_some() { return; }
            if matches!(event, StatementEvent::Directive { .. }) { output.statements += 1; return; }
            let StatementEvent::Statement { body, statement, scopes: packets, names: spellings, functions, .. } = event else { return };
            if super::preparse::contextual_statement(statement, functions) {
                failure = Some("contextual deferred-body packet"); return;
            }
            let Ok(list) = summary.lists.binary_search_by_key(&body, |list| list.body) else {
                failure = Some("replay list missing from summary"); return;
            };
            let facts = &summary.lists[list];
            let header = &headers[if body.is_none() { 0 } else if facts.arrow { 4 } else { 2 } + usize::from(facts.strict)];
            let statements = std::slice::from_ref(statement);
            let checked = crate::early_errors::semantics(Default::default())
                .with_preparsed_scopes(packets)
                .with_streamed_statements(body.map(|_| u32::MAX - 1), statements)
                .with_reusable_scoping(std::mem::take(&mut reusable))
                .with_stats(oxc_semantic::Stats::new(0, 16, 32, 64)).build(header);
            if !checked.diagnostics.is_empty() { failure = Some("replay statement early error"); return; }
            let mut scopes = checked.semantic.into_scoping();
            let root = stream_scope::context_root(header, body);
            output.references += link(summary, list, root, &mut scopes, &mut pending);
            let (mut catalog, mut names) = FunctionCatalog::build_streamed(source, header, &scopes, packets,
                body.map(|_| u32::MAX - 1), statements);
            names.include_preparsed(spellings.iter().copied());
            catalog.direct = true;
            catalog.legacy_timers = legacy_timers;
            catalog.compact_creation_plans = true;
            // Canonical IDs cover whole-list bindings; lexical/child scopes
            // remain fragment-local. Keep their namespace explicitly absent.
            canonical.extend(scopes.symbol_ids().map(|symbol| {
                let scope = scopes.symbol_scope_id(symbol);
                let owner = if scope == root { Some(list) }
                    else if scope == scopes.root_scope_id() { Some(0) } else { None }?;
                let declaration = summary.lists[owner].declarations.get(scopes.symbol_name(symbol))?;
                let binding = &mut catalog.bindings[symbol.index()];
                binding.declaration = declaration.span.start;
                binding.captured |= declaration.captured;
                if binding.captured { binding.storage = Storage::Scope; }
                Some(declaration.id)
            }));
            output.statements += 1;
            output.bindings += canonical.iter().filter(|id| id.is_some()).count();
            output.functions += catalog.functions.len() - 1 - usize::from(body.is_some());
            output.peak_catalog_bytes = output.peak_catalog_bytes.max(catalog.retained_bytes());
            let (names, mut declarations) = names.into_names(&catalog);
            if body.is_some() { declarations.remove(&(source.len() as u32)); }
            if let Err(reason) = consume(list, &mut catalog, &scopes, &canonical, statement, functions, packets, names, declarations) {
                failure = Some(reason);
            }
            retire(&mut canonical);
            // These own/borrow only this fragment. Retire them before the
            // parser resets the statement arena; no global catalog cache.
            drop(catalog);
            scopes.clear_for_reuse(2 << 20);
            if scopes.reusable_capacity_bytes() <= 2 << 20 { reusable = scopes; }
        }).ok_or("unsupported replay parser goal")?;
    if let Some(reason) = failure { return Err(reason); }
    if !parsed.diagnostics.is_empty() || parsed.needs_full_parse || parsed.statements != summary.statements {
        return Err("replay parser diagnostics or changed statement lists");
    }
    output.peak_statement_bytes = parsed.peak_statement_bytes;
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn captures(catalog: &FunctionCatalog, function: &crate::function_catalog::Function) -> Vec<(String, Option<u32>)> {
        let mut result: Vec<_> = catalog.captures[function.captures.start as usize..function.captures.end as usize]
            .iter().map(|capture| (catalog.name(capture.name).to_owned(),
                capture.binding().map(|id| catalog.bindings[id as usize].declaration))).collect();
        result.sort();
        result
    }

    fn oracle(source: &str, bodies: &[u32]) {
        let summary = stream_scope::scan(source, bodies).unwrap();
        let arena = Allocator::new();
        let parsed = Parser::new(&arena, source, SourceType::script()).with_options(oxc_parser::ParseOptions {
            preparse_function_body: Some(super::super::preparse::summarize_function),
            preparse_syntax_only: true,
            ..crate::early_errors::options(Default::default())
        }).parse();
        assert!(parsed.diagnostics.is_empty());
        let checked = crate::early_errors::semantics(Default::default()).with_preparsed_scopes(&parsed.preparsed_scopes).build(&parsed.program);
        assert!(checked.diagnostics.is_empty());
        let (full, _) = FunctionCatalog::build_with_preparsed(source, &parsed.program, checked.semantic.scoping(), &parsed.preparsed_scopes);
        let selected: Vec<_> = bodies.iter().filter_map(|&body| full.functions.iter().skip(1)
            .filter(|f| f.start.byte <= body && body < f.end.byte)
            .min_by_key(|f| f.end.byte - f.start.byte).map(|f| (f.start.byte, f.end.byte))).collect();
        let expected: BTreeMap<_, _> = full.functions.iter().skip(1)
            // Selected bodies have their own replay transaction; their header
            // and implicit-environment records are not linked yet.
            .filter(|f| !selected.contains(&(f.start.byte, f.end.byte)))
            .map(|f| ((f.start.byte, f.end.byte), (f.kind, f.strict, f.parameters, captures(&full, f)))).collect();
        let mut actual = BTreeMap::new();
        let replay = replay_with(source, bodies, &summary, &mut |list, catalog, scopes, canonical| {
            for (symbol, id) in scopes.symbol_ids().zip(canonical) {
                if let Some(id) = id {
                    let binding = &catalog.bindings[symbol.index()];
                    let owner = if binding.scope == 0 { 0 } else { list };
                    let declaration = &summary.lists[owner].declarations[scopes.symbol_name(symbol)];
                    assert_eq!(*id, declaration.id);
                    assert_eq!(binding.captured, declaration.captured);
                }
            }
            for f in catalog.functions.iter().skip(1 + usize::from(list != 0)) {
                if expected.contains_key(&(f.start.byte, f.end.byte)) {
                    let value = (f.kind, f.strict, f.parameters, captures(catalog, f));
                    assert!(actual.insert((f.start.byte, f.end.byte), value).is_none());
                }
            }
        }).unwrap();
        assert_eq!(actual.len(), expected.len(), "{source}; missing {:?}", expected.keys().filter(|key| !actual.contains_key(key)).collect::<Vec<_>>());
        for (span, expected) in expected {
            assert_eq!(actual.get(&span), Some(&expected), "function {span:?}");
        }
        assert_eq!(replay.statements, summary.statements);
    }

    #[test]
    fn stream_catalog_sparse_siblings_match_whole_file_captures() {
        for source in [
            "print(later); var later = 1; function read() { return later; }",
            "var value; var value = (() => value)(); function read(){return value;}",
            "var \\u0061 = 1; var unused; function read(){ return a + missing; }",
            "var outside; (function(arg){ read(); var later = arg; function read(){ return later + outside + arg; } })();",
            "var outside; ((arg)=>{ 'use strict'; var later = arg; function read(){ return later + outside + arg; } })();",
            "var arguments; (()=>{ var f = () => arguments; var g = function(){ return arguments; }; })();",
            "var outside; (function(){ var later; var f = () => later; var arguments; var g = function(){ return arguments; }; })();",
        ] {
            let bodies = if source.contains("var outside;") || source.contains("var arguments;") {
                vec![source.find('{').unwrap() as u32]
            } else { vec![] };
            oracle(source, &bodies);
        }
    }

    #[test]
    fn stream_catalog_stable_ids_and_sparse_wide_lists() {
        let mut source = String::new();
        for index in 0..1000 { source.push_str(&format!("var local{index};\n")); }
        source.push_str("function read(){return local999 + local0;}\n");
        let a = stream_scope::scan(&source, &[]).unwrap();
        let b = stream_scope::scan(&source, &[]).unwrap();
        for (name, declaration) in &a.lists[0].declarations {
            assert_eq!(declaration.id, b.lists[0].declarations[name].id);
        }
        let replay = replay(&source, &[], &a).unwrap();
        assert_eq!(replay.references, 2);
        // 1,001 actual declarations plus two sparse sibling symbols, rather
        // than 1,001 whole-list symbols for every one of 1,001 statements.
        assert_eq!(replay.bindings, 1003);
        assert!(replay.peak_catalog_bytes < 8192);
    }

    #[test]
    fn stream_catalog_rejects_unlinked_contexts() {
        let unicode = "var café = 1;";
        assert!(replay(unicode, &[], &stream_scope::scan(unicode, &[]).unwrap()).is_err());
        for source in ["(async function(){ var value; })();", "(function named(){ var value; })();"] {
            let bodies = [source.find('{').unwrap() as u32];
            let summary = stream_scope::scan(source, &bodies).unwrap();
            assert!(replay(source, &bodies, &summary).is_err());
        }
        let source = "(function(){ (function(){ var value; })(); })();";
        let bodies: Vec<_> = source.match_indices('{').map(|(at, _)| at as u32).collect();
        let summary = stream_scope::scan(source, &bodies).unwrap();
        assert!(replay(source, &bodies, &summary).is_err());
    }

    #[test]
    #[ignore = "external catalog oracle; set FERROSCRIPT_STREAMING_SOURCE and FERROSCRIPT_STREAMING_BODIES"]
    fn stream_catalog_external_oracle() {
        let source = std::fs::read_to_string(std::env::var("FERROSCRIPT_STREAMING_SOURCE").unwrap()).unwrap();
        let bodies = std::env::var("FERROSCRIPT_STREAMING_BODIES").unwrap().split(',')
            .filter(|s| !s.is_empty()).map(|s| s.parse().unwrap()).collect::<Vec<_>>();
        oracle(&source, &bodies);
    }
}
