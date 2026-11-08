//! Experimental sparse semantic/catalog replay. No fragment AST, borrowed name,
//! or fragment-local ID survives its callback. Executable linking is separate.
use super::stream_scope::{self, Declaration, Summary};
use crate::function_catalog::{FunctionCatalog, Storage};
use oxc_allocator::Allocator;
use oxc_parser::{Parser, StatementEvent};
use oxc_semantic::Scoping;
use oxc_span::SourceType;
use oxc_span::GetSpan;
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

pub(super) fn lookup<'s>(summary: &'s Summary, mut list: usize, name: &str) -> Option<(usize, &'s str, &'s Declaration)> {
    loop {
        if let Some((name, declaration)) = summary.lists[list].declarations.get_key_value(name) {
            return Some((list, name, declaration));
        }
        if name == "arguments" && list != 0 && !summary.lists[list].arrow { return None; }
        list = summary.lists[list].parent?;
    }
}

/// Parse, validate and consume each statement once. Sibling bindings remain
/// symbolic until all lists have ended; no fragment AST or semantic ID escapes.
pub(super) fn prepare_fragments(source: &str, bodies: &[u32], automatic: bool, legacy_timers: bool,
    names_union: &mut crate::function_catalog::StaticNameSet,
    consume: &mut dyn for<'a> FnMut(usize, &Summary, &mut FunctionCatalog, &Scoping,
        &'a [oxc_ast::ast::Statement<'a>], &'a [(oxc_span::Span, usize, bool)],
        &'a [oxc_ast::preparse::ScopeSummary<'a>], foldhash::HashSet<u32>) -> Result<(), &'static str>,
) -> Result<(Summary, Replay), &'static str> {
    let stable = Allocator::new();
    let header_arena = Allocator::new();
    let headers = stream_scope::context_headers(source, &header_arena);
    let mut empty: Vec<_> = stream_scope::CONTEXT_HEADERS.into_iter().enumerate().map(|(index, text)| {
        // Empty witnesses validate against their own source. Their strict
        // directive spans must never index a shorter application source.
        let header = stream_scope::context_header(text, text, &header_arena);
        let body = (index >= 2).then_some(u32::MAX - 1);
        let checked = crate::early_errors::semantics(Default::default()).build(&header);
        let scopes = checked.semantic.into_scoping();
        let (mut catalog, _) = FunctionCatalog::build_streamed(source, &header, &scopes, &[], body, &[]);
        for f in &mut catalog.functions { f.end.byte = source.len() as u32; f.end.utf16 = source.len() as u32; }
        catalog.direct = true;
        catalog.legacy_timers = legacy_timers;
        catalog.compact_creation_plans = true;
        (catalog, scopes)
    }).collect();
    let mut summary = Summary::default();
    summary.lists.push(stream_scope::List::default());
    let slots = if automatic { oxc_parser::MAX_AUTOMATIC_STREAM_BODIES } else { bodies.len() };
    summary.lists.extend((0..slots).map(|index| {
        let mut list = stream_scope::List::default();
        list.body = Some(if automatic { u32::MAX } else { bodies[index] });
        list
    }));
    let mut reusable = Scoping::default();
    let mut reusable_catalog = FunctionCatalog::default();
    let mut catalog_scratch = None;
    let mut output = Replay::default();
    let mut stack = Vec::new();
    let mut failure = None;
    let mut callback = |event: StatementEvent<'_>| {
        if failure.is_some() { return; }
        let (body, statements, packets, spellings, functions) = match event {
            StatementEvent::Header { body, arrow } => {
                let index = if automatic {
                    summary.lists.iter().position(|list| list.body == Some(body))
                        .or_else(|| summary.lists.iter().position(|list| list.body == Some(u32::MAX)))
                } else { bodies.binary_search(&body).ok().map(|index| index + 1) };
                if let Some(index) = index {
                    summary.lists[index].body = Some(body);
                    summary.lists[index].arrow = arrow;
                    summary.lists[index].replay_context = true;
                }
                return;
            }
            StatementEvent::Begin { body } => {
                let list = summary.lists.binary_search_by_key(&body, |list| list.body).unwrap();
                if list != 0 && !summary.lists[list].replay_context {
                    failure = Some("selected list requires a simple function header"); return;
                }
                summary.lists[list].strict = stack.last().is_some_and(|&parent: &usize| summary.lists[parent].strict);
                stack.push(list);
                return;
            }
            StatementEvent::End { .. } => { stack.pop(); return; }
            StatementEvent::Directive { directive, .. } => {
                if directive.directive == "use strict" { summary.lists[*stack.last().unwrap()].strict = true; }
                output.statements += 1;
                return;
            }
            StatementEvent::Statement { body, group, scopes, names, functions, .. } => (body, group, scopes, names, functions),
        };
        if statements.iter().any(|statement| super::preparse::contextual_statement(statement, functions)) {
            failure = Some("contextual deferred-body packet"); return;
        }
        let list = *stack.last().unwrap();
        let facts = &summary.lists[list];
        let header_index = if body.is_none() { 0 } else if facts.arrow { 4 } else { 2 } + usize::from(facts.strict);
        let header = &headers[header_index];
        let statement = &statements[0];
        match if statements.len() == 1 { stream_scope::flat::leaf_declaration(&mut summary, list, source, statement, packets, functions, names_union) } else { Ok(None) } {
            Ok(Some((function, packet, references))) => {
                let context = usize::from(body.is_some());
                let prefix = context + 1;
                let (catalog, scopes) = &mut empty[header_index];
                let root = ScopeId::from_usize(context);
                let strict = summary.lists[list].strict || function.has_use_strict_directive();
                let flags = oxc_syntax::scope::ScopeFlags::Function
                    | if strict { oxc_syntax::scope::ScopeFlags::StrictMode } else { oxc_syntax::scope::ScopeFlags::empty() };
                let child = ScopeId::from_usize(prefix);
                if scopes.scopes_len() == prefix { scopes.add_scope(Some(root), NodeId::DUMMY, flags); }
                else { *scopes.scope_flags_mut(child) = flags; }
                function.scope_id.set(Some(child));
                catalog.names.clear();
                catalog.captures.clear();
                if let Some(id) = &function.id { catalog.names.push(id.name.as_str().into()); }
                for reference in references {
                    let name = catalog.names.len() as u32;
                    catalog.names.push(reference.into());
                    catalog.captures.push(crate::function_catalog::Capture::new(name, None, None));
                }
                let child_captures = catalog.captures.len() as u32;
                for (reference, _) in &packet.references {
                    let name = catalog.names.len() as u32;
                    catalog.names.push(reference.name.as_str().into());
                    catalog.captures.push(crate::function_catalog::Capture::new(name, None, None));
                }
                for f in &mut catalog.functions { f.captures = 0..catalog.captures.len() as u32; }
                let mut record = catalog.functions[context].clone();
                record.kind = crate::function_catalog::Kind::Function;
                record.scope = prefix as u32;
                record.parent = Some(context as u32);
                record.name = function.id.as_ref().map(|_| 0);
                record.captures = child_captures..catalog.captures.len() as u32;
                record.start.byte = function.span.start; record.start.utf16 = function.span.start;
                record.end.byte = function.span.end; record.end.utf16 = function.span.end;
                record.parameters = function.params.items.len() as u32;
                record.length = record.parameters;
                record.strict = strict;
                record.own_strict = function.has_use_strict_directive();
                record.implicit_arguments = true;
                record.mapped_arguments = !strict;
                record.needs_this = packet.this;
                catalog.functions.push(record);
                catalog.scopes.push(crate::function_catalog::Scope { parent: Some(context as u32),
                    function: prefix as u32, strict, dynamic: false, in_with: false, bindings: 0..0 });
                output.peak_catalog_bytes = output.peak_catalog_bytes.max(catalog.retained_bytes());
                names_union.include_names(spellings.iter().copied());
                output.statements += 1;
                output.functions += 1;
                summary.fast_statements += 1;
                if let Err(reason) = consume(list, &summary, catalog, scopes, statements, functions, packets, Default::default()) {
                    failure = Some(reason);
                }
                catalog.functions.truncate(prefix);
                catalog.scopes.truncate(prefix);
                catalog.names.clear();
                catalog.captures.clear();
                return;
            }
            Ok(None) => {}
            Err(reason) => { failure = Some(reason); return; }
        }
        if statements.len() == 1 && functions.is_empty() && packets.is_empty() {
            match stream_scope::flat::collect(&mut summary, list, source, statement, names_union) {
                Ok(Some(references)) => {
                    let (catalog, scopes) = &mut empty[header_index];
                    // Only symbolic free uses are needed by placement. Their
                    // ownership is resolved once, after all sibling bindings.
                    catalog.names.clear();
                    catalog.captures.clear();
                    for (index, name) in references.into_iter().enumerate() {
                        catalog.names.push(name.into());
                        catalog.captures.push(crate::function_catalog::Capture::new(index as u32, None, None));
                    }
                    for f in &mut catalog.functions { f.captures = 0..catalog.captures.len() as u32; }
                    output.peak_catalog_bytes = output.peak_catalog_bytes.max(catalog.retained_bytes());
                    output.statements += 1;
                    summary.fast_statements += 1;
                    if let Err(reason) = consume(list, &summary, catalog, scopes, statements, functions, packets, Default::default()) {
                        failure = Some(reason);
                    }
                    catalog.names.clear();
                    catalog.captures.clear();
                    if catalog.names.capacity() * std::mem::size_of::<compact_str::CompactString>() > 2 << 20 { catalog.names = Vec::new(); }
                    if catalog.captures.capacity() * std::mem::size_of::<crate::function_catalog::Capture>() > 2 << 20 { catalog.captures = Vec::new(); }
                    return;
                }
                Ok(None) => {}
                Err(reason) => { failure = Some(reason); return; }
            }
        }
        let mut closed = Vec::with_capacity(statements.len());
        let mut ordinary = Vec::new();
        let (mut function_at, mut packet_at) = (0, 0);
        for statement in statements {
            let span = statement.span();
            // Source-ordered statements and packets share one forward cursor;
            // do not binary-search four times for every statement in a group.
            while function_at < functions.len() && functions[function_at].0.start < span.start { function_at += 1; }
            let a = function_at;
            while function_at < functions.len() && functions[function_at].0.start < span.end { function_at += 1; }
            let b = function_at;
            while packet_at < packets.len() && packets[packet_at].span.start < span.start { packet_at += 1; }
            let c = packet_at;
            while packet_at < packets.len() && packets[packet_at].span.start < span.end { packet_at += 1; }
            let d = packet_at;
            // Collect closed facts once, before sparse semantic analysis.
            // No AST or borrowed spelling survives this callback. The single-
            // statement fast paths above have already rejected these shapes.
            let facts = if statements.len() == 1 { Ok(None) } else {
                match stream_scope::flat::leaf_declaration(&mut summary, list, source, statement,
                    &packets[c..d], &functions[a..b], names_union) {
                    Ok(Some((function, packet, references))) => Ok(Some((Some((function, packet)), references))),
                    Ok(None) if a == b && c == d => stream_scope::flat::collect(&mut summary, list, source, statement, names_union)
                        .map(|facts| facts.map(|references| (None, references))),
                    Ok(None) => Ok(None),
                    Err(reason) => Err(reason),
                }
            };
            match facts {
                Ok(facts) => { if facts.is_none() { ordinary.push(statement); } closed.push(facts); }
                Err(reason) => { failure = Some(reason); return; }
            }
        }
        let checked = crate::early_errors::semantics(Default::default())
            .with_preparsed_scopes(packets)
            .with_streamed_statement_refs(body.map(|_| u32::MAX - 1), &ordinary)
            .with_reusable_scoping(std::mem::take(&mut reusable))
            .with_stats(oxc_semantic::Stats::new(0, 16, 32, 64)).build(header);
        if !checked.diagnostics.is_empty() { failure = Some("stream statement early error"); return; }
        let mut scopes = checked.semantic.into_scoping();
        let root = stream_scope::context_root(header, body);
        let scratch = catalog_scratch.get_or_insert_with(crate::preparation_memory::Catalog::new);
        let (mut catalog, mut names) = FunctionCatalog::build_streamed_reusing(source, header, &scopes, packets,
            body.map(|_| u32::MAX - 1), &ordinary, std::mem::take(&mut reusable_catalog), scratch);
        if !ordinary.is_empty() && let Err(reason) = stream_scope::collect_catalog_group(&mut summary, list, root, &scopes, &ordinary, &catalog) {
            failure = Some(reason); return;
        }
        let mut extra = Vec::new();
        for facts in closed.into_iter().flatten() {
            let (leaf, references) = facts;
            if let Some((function, packet)) = leaf {
                let strict = summary.lists[list].strict || function.has_use_strict_directive();
                let flags = oxc_syntax::scope::ScopeFlags::Function
                    | if strict { oxc_syntax::scope::ScopeFlags::StrictMode } else { oxc_syntax::scope::ScopeFlags::empty() };
                let child = scopes.add_scope(Some(root), NodeId::DUMMY, flags);
                function.scope_id.set(Some(child));
                let mut record = empty[header_index].0.functions[usize::from(body.is_some())].clone();
                record.kind = crate::function_catalog::Kind::Function;
                record.scope = child.index() as u32;
                record.parent = Some(usize::from(body.is_some()) as u32);
                record.name = function.id.as_ref().map(|id| {
                    let name = catalog.names.len() as u32; catalog.names.push(id.name.as_str().into()); name
                });
                let start = catalog.captures.len() as u32;
                for (reference, _) in &packet.references {
                    let name = catalog.names.len() as u32;
                    catalog.names.push(reference.name.as_str().into());
                    let capture = crate::function_catalog::Capture::new(name, None, None);
                    catalog.captures.push(capture); extra.push(capture);
                }
                record.captures = start..catalog.captures.len() as u32;
                record.start.byte = function.span.start; record.start.utf16 = function.span.start;
                record.end.byte = function.span.end; record.end.utf16 = function.span.end;
                record.parameters = function.params.items.len() as u32; record.length = record.parameters;
                record.strict = strict; record.own_strict = function.has_use_strict_directive();
                record.implicit_arguments = true; record.mapped_arguments = !strict; record.needs_this = packet.this;
                let id = catalog.functions.len() as u32;
                catalog.functions.push(record);
                catalog.scopes.push(crate::function_catalog::Scope { parent: Some(root.index() as u32), function: id,
                    strict, dynamic: false, in_with: false, bindings: 0..0 });
            }
            for reference in references {
                let name = catalog.names.len() as u32; catalog.names.push(reference.into());
                extra.push(crate::function_catalog::Capture::new(name, None, None));
            }
            summary.fast_statements += 1;
        }
        if !extra.is_empty() {
            for context in 0..1 + usize::from(body.is_some()) {
                let prior = catalog.functions[context].captures.clone();
                let start = catalog.captures.len() as u32;
                catalog.captures.extend_from_within(prior.start as usize..prior.end as usize);
                catalog.captures.extend_from_slice(&extra);
                catalog.functions[context].captures = start..catalog.captures.len() as u32;
            }
        }
        names_union.include_names(spellings.iter().copied());
        catalog.direct = true;
        catalog.legacy_timers = legacy_timers;
        catalog.compact_creation_plans = true;
        output.statements += statements.len();
        output.functions += catalog.functions.len() - 1 - usize::from(body.is_some());
        output.peak_catalog_bytes = output.peak_catalog_bytes.max(catalog.retained_bytes());
        let mut declarations = names.into_stream_names(names_union);
        if body.is_some() { declarations.remove(&(source.len() as u32)); }
        if let Err(reason) = consume(list, &summary, &mut catalog, &scopes, statements, functions, packets, declarations) {
            failure = Some(reason);
        }
        reusable_catalog = catalog.recycle_streamed();
        scratch.clear_streamed();
        scopes.clear_for_reuse(2 << 20);
        if scopes.reusable_capacity_bytes() <= 2 << 20 { reusable = scopes; }
    };
    let parser = Parser::new(&stable, source, SourceType::script())
        .with_options(oxc_parser::ParseOptions {
            preparse_function_body: Some(super::preparse::summarize_function),
            preparse_syntax_only: true,
            ..crate::early_errors::options(Default::default())
        });
    let group = std::env::var("FERROSCRIPT_STREAM_GROUP").ok().and_then(|s| s.parse().ok()).unwrap_or(128);
    let parsed = parser.parse_statement_groups(bodies, automatic, group, &mut callback).ok_or("unsupported streaming parser goal")?;
    if automatic { summary.lists.truncate(summary.lists.partition_point(|list| list.body != Some(u32::MAX))); }

    if let Some(reason) = failure { return Err(reason); }
    if !parsed.diagnostics.is_empty() || parsed.needs_full_parse { return Err("stream parser diagnostics or rewind"); }
    if summary.lists.iter().skip(1).any(|list| !list.replay_context) {
        return Err("stream requires direct anonymous simple function/arrow lists");
    }
    summary.resolve()?;
    summary.statements = parsed.statements;
    summary.deferred = parsed.preparsed_functions;
    summary.header_bytes = header_arena.used_bytes();
    summary.peak_statement_bytes = parsed.peak_statement_bytes;
    output.peak_statement_bytes = parsed.peak_statement_bytes;
    Ok((summary, output))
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
