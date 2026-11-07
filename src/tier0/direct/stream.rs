//! Speculative executable preparation. Publish only after both parser passes
//! and whole-list linking succeed; a failure drops all owned output first.
use super::*;
use crate::function_catalog::{Capture, StaticNameSet};
use super::super::{stream_catalog, stream_emit::ListEmitter, stream_scope};
use oxc_syntax::scope::ScopeId;

struct Linker {
    catalog: PlacementCatalog,
    names: FastMap<compact_str::CompactString, u32>,
    contexts: Vec<HashSet<(u32, Option<u32>)>>,
    scopes: u32,
}
impl Linker {
    fn new(count: usize) -> Self {
        Self { catalog: PlacementCatalog { functions: Vec::new(), captures: Vec::new(), classes: Vec::new(),
            private_names: Vec::new(), names: Vec::new(), global_declarations: Vec::new(), global_names: true },
            names: FastMap::default(), contexts: (0..count).map(|_| HashSet::default()).collect(), scopes: count as u32 }
    }
    fn name(&mut self, name: &str) -> u32 {
        if let Some(&id) = self.names.get(name) { return id; }
        let id = self.catalog.names.len() as u32;
        self.catalog.names.push(name.into());
        self.names.insert(name.into(), id);
        id
    }
    fn import(&mut self, list: usize, local: &FunctionCatalog, root: ScopeId, summary: &stream_scope::Summary) -> Vec<u32> {
        if self.catalog.functions.is_empty() {
            self.catalog.functions.resize(summary.lists.len(), local.functions[0].clone());
            for (id, f) in self.catalog.functions.iter_mut().enumerate() {
                f.scope = id as u32; f.captures = 0..0;
                if id != 0 {
                    f.needs_arguments = false; f.captured_arguments = false; f.needs_this = false;
                    f.new_target = false; f.super_property = false; f.super_call = false;
                    f.direct_eval = false; f.with = false;
                }
            }
        }
        let names: Vec<_> = local.names.iter().map(|name| self.name(name)).collect();
        let mut scope_ids = Vec::with_capacity(local.scopes.len());
        for id in 0..local.scopes.len() {
            scope_ids.push(if id == 0 { 0 } else if id == root.index() { list as u32 }
                else { let next = self.scopes; self.scopes += 1; next });
        }
        let class_base = self.catalog.classes.len() as u32;
        for class in &local.classes {
            let start = self.catalog.private_names.len() as u32;
            self.catalog.private_names.extend(local.private_names[class.private_names.start as usize..class.private_names.end as usize]
                .iter().map(|&id| names[id as usize]));
            self.catalog.classes.push(crate::function_catalog::Class {
                parent: class.parent.map(|id| id + class_base), scope: scope_ids[class.scope as usize],
                start: class.start, end: class.end, derived: class.derived,
                private_names: start..self.catalog.private_names.len() as u32,
            });
        }
        let mut ids = vec![0; local.functions.len()];
        for (id, f) in local.functions.iter().enumerate().skip(1) {
            if list != 0 && id == 1 { ids[id] = list as u32; continue; }
            let selected = if f.parent == Some(0) && list == 0 {
                let at = summary.lists.partition_point(|facts| facts.body.is_none_or(|body| body < f.start.byte));
                summary.lists.get(at).and_then(|facts| facts.body.filter(|&body| body < f.end.byte).map(|_| at))
            } else { None };
            ids[id] = selected.map_or_else(|| {
                let next = self.catalog.functions.len() as u32;
                self.catalog.functions.push(f.clone()); next
            }, |id| id as u32);
        }
        for (id, f) in local.functions.iter().enumerate() {
            let global = ids[id] as usize;
            let context = id == 0 || list != 0 && id == 1;
            let mut record = f.clone();
            record.parent = f.parent.map(|id| ids[id as usize]);
            record.scope = scope_ids[f.scope as usize];
            record.class = f.class.map(|id| id + class_base);
            record.name = f.name.map(|id| names[id as usize]);
            let captures = &local.captures[f.captures.start as usize..f.captures.end as usize];
            if context || global < summary.lists.len() {
                for capture in captures {
                    self.contexts[global].insert((names[capture.name as usize], capture.scope().map(|id| scope_ids[id as usize])));
                }
                let prior = &self.catalog.functions[global];
                macro_rules! merge { ($($field:ident),*) => { $(record.$field |= prior.$field;)* }; }
                merge!(needs_arguments, captured_arguments, needs_this, new_target, super_property, super_call, direct_eval, with);
                if context && global != 0 {
                    let prior = &mut self.catalog.functions[global];
                    macro_rules! retain { ($($field:ident),*) => { $(prior.$field |= record.$field;)* }; }
                    retain!(needs_arguments, captured_arguments, needs_this, new_target, super_property, super_call);
                    continue;
                }
                // The actual selected header replaces the tiny witness record.
                if global < summary.lists.len() {
                    record.scope = global as u32;
                    record.strict = summary.lists[global].strict;
                }
            } else {
                let start = self.catalog.captures.len() as u32;
                self.catalog.captures.extend(captures.iter().map(|capture| Capture::new(names[capture.name as usize], None,
                    capture.scope().map(|id| scope_ids[id as usize]))));
                record.captures = start..self.catalog.captures.len() as u32;
            }
            self.catalog.functions[global] = record;
        }
        ids
    }
    fn finish(mut self, summary: &stream_scope::Summary) -> PlacementCatalog {
        for (id, captures) in self.contexts.into_iter().enumerate() {
            let start = self.catalog.captures.len() as u32;
            let mut captures: Vec<_> = captures.into_iter().collect();
            captures.sort_unstable();
            self.catalog.captures.extend(captures.into_iter().map(|(name, scope)| Capture::new(name, None, scope)));
            self.catalog.functions[id].captures = start..self.catalog.captures.len() as u32;
        }
        self.catalog.global_declarations = summary.lists[0].hoists.iter().map(|(_, name)| self.names[name]).collect();
        self.catalog.global_declarations.sort_unstable_by(|&a, &b| self.catalog.names[a as usize].cmp(&self.catalog.names[b as usize]));
        self.catalog.global_declarations.dedup();
        self.catalog
    }
}

pub(super) fn prepare(source: &str, legacy_timers: bool, selected: &[u32]) -> std::result::Result<Prepared, &'static str> {
    if !source.is_ascii() { return Err("Unicode replay needs a shared source-position index"); }
    let summary = crate::timings::time("stream scope pre-scan", || stream_scope::scan(source, selected))?;
    let mut emitters: Vec<_> = summary.lists.iter().map(|list| Some(ListEmitter::new(list, source.len() as u32))).collect();
    let mut linker = Linker::new(summary.lists.len());
    let mut bodies = Bodies::default();
    let mut declarations = HashSet::default();
    let mut names = StaticNameSet::default();
    let replay = crate::timings::time("stream executable replay", || stream_catalog::replay_fragments(source, selected, &summary, legacy_timers,
        &mut |list, catalog, scopes, _, statement, functions, packets, static_names, declared| {
            if let Some(f) = catalog.functions.iter().take(1 + usize::from(list != 0)).find(|f| f.direct_eval || f.with || f.new_target || f.super_call || f.super_property) {
                eprintln!("ferroscript-stream-context: list={list} span={:?} eval={} with={} new_target={} super_call={} super_property={}", statement.span(), f.direct_eval, f.with, f.new_target, f.super_call, f.super_property);
                return Err("streamed contextual function environment");
            }
            if catalog.scopes.iter().any(|scope| scope.dynamic || scope.in_with) {
                return Err("streamed dynamic scope needs whole-list liveness");
            }
            discover_fields(catalog, std::slice::from_ref(statement));
            let initializers = if catalog.field_initializers.is_empty() { FastMap::default() } else {
                let arena = oxc_allocator::Allocator::new();
                let builder = oxc_ast::builder::AstBuilder::new(&arena);
                let params = FormalParameters::boxed(Default::default(), FormalParameterKind::FormalParameter,
                    oxc_allocator::Vec::new_in(&builder), None, &builder);
                emit_initializers(&params, std::slice::from_ref(statement), scopes, catalog)
            };
            let root = if list == 0 { scopes.root_scope_id() } else {
                ScopeId::from_usize(catalog.functions[1].scope as usize)
            };
            let ids = linker.import(list, catalog, root, &summary);
            emitters[list].as_mut().unwrap().retain_captures(catalog, root);
            let mut wanted = emitters[list].as_mut().unwrap().statement(statement, &super::super::EmissionScopes::full(scopes, catalog), catalog, root, &ids)?;
            // Hoists were emitted before the first statement, including their
            // bytecode children. Only this statement's descendants are live now.
            if let Statement::FunctionDeclaration(f) = statement { wanted.push((f.span.start, f.span.end)); }
            let plans = functions.iter().map(|(span, nodes, shareable)| (span.start,
                super::super::deferred::Leaf { arrow: false, suspension: 0, constructor: 0, estimated: nodes * 8, shareable: *shareable })).collect();
            let local_bodies = emit_reachable(source, std::slice::from_ref(statement), &super::super::EmissionScopes::full(scopes, catalog), catalog,
                wanted.into_iter().collect(), plans, packets, None, initializers, false);
            for (id, body) in local_bodies.entries.into_iter().enumerate() {
                if let Some(mut body) = body {
                    if let Some(body) = body.full_mut() {
                        for source in &mut body.class_sources { source.3 = source.3.map(|id| ids[id as usize]); }
                    }
                    bodies.insert(ids[id], body);
                }
            }
            names.include(static_names);
            declarations.extend(declared);
            Ok(())
        }))?;
    if linker.catalog.functions.is_empty() { return Err("empty streamed catalog"); }
    for id in 1..emitters.len() {
        let mut body = emitters[id].take().unwrap().finish()?;
        body.source_end = linker.catalog.functions[id].end.byte;
        bodies.insert(id as u32, body.into());
    }
    let root = emitters[0].take().unwrap().finish()?;
    let catalog = linker.finish(&summary);
    eprintln!("ferroscript-stream: lists={} statements={} fast_scan={} functions={} statement_bytes={} catalog_bytes={} fallback=none",
        summary.lists.len(), replay.statements, summary.fast_statements, catalog.functions.len(), replay.peak_statement_bytes, replay.peak_catalog_bytes);
    Ok(Prepared { catalog, root, bodies, names: names.finish(), declarations, deferred_root: false })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streamed_executable_links_selected_headers_and_children() {
        let mut sources = vec![
            include_str!("../../../tests/js/tier0-stream-emission.js").to_owned(),
            include_str!("../../../tests/js/tier0-stream-packet-bindings.js").to_owned(),
        ];
        if let Ok(path) = std::env::var("FERROSCRIPT_STREAM_EMISSION_ORACLE") {
            sources.push(std::fs::read_to_string(path).unwrap());
        }
        for source in sources {
            let start = source.find("(function").unwrap();
            let selected = [(start + source[start..].find('{').unwrap()) as u32];
            let streamed = prepare(&source, false, &selected).unwrap();
            let whole = super::super::prepare_with_regions(&source, false, false).unwrap().unwrap();
            assert_eq!(streamed.catalog.functions.len(), whole.catalog.functions.len());
            assert_eq!(streamed.catalog.global_names, whole.catalog.global_names);
            for f in &whole.catalog.functions {
                let actual = streamed.catalog.functions.iter().find(|g| g.start.byte == f.start.byte && g.end.byte == f.end.byte).unwrap();
                assert_eq!((actual.kind, actual.strict, actual.parameters, actual.length, actual.simple_parameters),
                    (f.kind, f.strict, f.parameters, f.length, f.simple_parameters), "function {}..{}", f.start.byte, f.end.byte);
                let captures = |catalog: &PlacementCatalog, f: &crate::function_catalog::Function| {
                    let mut result: Vec<_> = catalog.captures[f.captures.start as usize..f.captures.end as usize].iter()
                        .map(|c| (catalog.name(c.name).to_owned(), c.scope().is_some_and(|s| s != catalog.functions[0].scope))).collect();
                    result.sort(); result.dedup(); result
                };
                assert_eq!(captures(&streamed.catalog, actual), captures(&whole.catalog, f), "captures {}..{}", f.start.byte, f.end.byte);
            }
            assert!(streamed.bodies.get(&1).unwrap().full().unwrap().code.len() > 36);
        }
    }
}
