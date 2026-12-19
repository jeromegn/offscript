//! Speculative executable preparation. Publish only after parsing, validation
//! and whole-list linking succeed; a failure drops all owned output first.
use super::*;
use crate::function_catalog::{Capture, StaticNameSet};
use super::super::{stream_catalog, stream_emit::ListEmitter, stream_scope};
use oxc_syntax::scope::ScopeId;
use std::hash::BuildHasher;

// A context keeps the originating list until whole-list binding resolution.
// Pack the optional scope just like Capture; originating lists share the
// catalog's 32-bit index space. These keys never enter Prepared.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct ContextCapture {
    name: u32,
    scope: u32,
    list: u32,
}
impl ContextCapture {
    fn new(name: u32, scope: Option<u32>, list: usize) -> Self {
        Self { name, scope: scope.map_or(0, |id| id.checked_add(1).expect("catalog index overflow")), list: list as u32 }
    }
    fn scope(self) -> Option<u32> { self.scope.checked_sub(1) }
}
const _: () = assert!(std::mem::size_of::<ContextCapture>() == 12);

struct Linker {
    catalog: PlacementCatalog,
    // The catalog owns each spelling once. Buckets hold only its stable ID;
    // compare through the catalog so hash collisions preserve name identity.
    names: hashbrown::HashTable<u32>,
    name_hasher: foldhash::fast::RandomState,
    contexts: Vec<HashSet<ContextCapture>>,
    capture_lists: Vec<u32>,
    local_names: Vec<u32>,
    scope_ids: Vec<u32>,
    function_ids: Vec<u32>,
    scopes: u32,
}
impl Linker {
    fn new(count: usize) -> Self {
        Self { catalog: PlacementCatalog { functions: Vec::new(), captures: Vec::new(), classes: Vec::new(),
            private_names: Vec::new(), names: Vec::new(), global_declarations: Vec::new(), global_names: true, undefined_unbound: true },
            capture_lists: Vec::new(), local_names: Vec::new(), scope_ids: Vec::new(), function_ids: Vec::new(),
            names: hashbrown::HashTable::new(), name_hasher: Default::default(),
            contexts: (0..count).map(|_| HashSet::default()).collect(), scopes: count as u32 }
    }
    fn name(&mut self, name: &str) -> u32 {
        let hash = self.name_hasher.hash_one(name);
        match self.names.entry(hash, |&id| self.catalog.names[id as usize] == name,
            |&id| self.name_hasher.hash_one(self.catalog.names[id as usize].as_str())) {
            hashbrown::hash_table::Entry::Occupied(entry) => *entry.get(),
            hashbrown::hash_table::Entry::Vacant(entry) => {
                let id = self.catalog.names.len() as u32;
                self.catalog.names.push(name.into());
                entry.insert(id);
                id
            }
        }
    }
    fn import(&mut self, list: usize, local: &FunctionCatalog, root: ScopeId, summary: &stream_scope::Summary) -> &[u32] {
        fn scratch(buffer: &mut Vec<u32>) -> Vec<u32> {
            let mut result = std::mem::take(buffer);
            result.clear();
            if result.capacity() * 4 > 2 << 20 { result = Vec::new(); }
            result
        }
        self.catalog.undefined_unbound &= undefined_unbound(local);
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
        let mut names = scratch(&mut self.local_names);
        names.extend(local.names.iter().map(|name| self.name(name)));
        let mut scope_ids = scratch(&mut self.scope_ids);
        scope_ids.reserve(local.scopes.len());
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
        let mut ids = scratch(&mut self.function_ids);
        ids.resize(local.functions.len(), 0);
        let mut next_function = self.catalog.functions.len() as u32;
        for (id, f) in local.functions.iter().enumerate().skip(1) {
            if list != 0 && id == 1 { ids[id] = list as u32; continue; }
            let selected = if f.parent == Some(0) && list == 0 {
                let at = summary.lists.partition_point(|facts| facts.body.is_none_or(|body| body < f.start.byte));
                summary.lists.get(at).and_then(|facts| facts.body.filter(|&body| body < f.end.byte).map(|_| at))
            } else { None };
            ids[id] = selected.map_or_else(|| {
                let next = next_function;
                next_function += 1;
                next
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
                    self.contexts[global].insert(ContextCapture::new(names[capture.name as usize], capture.scope().map(|id| scope_ids[id as usize]), list));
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
                self.capture_lists.resize(self.catalog.captures.len(), list as u32);
                record.captures = start..self.catalog.captures.len() as u32;
            }
            if global == self.catalog.functions.len() { self.catalog.functions.push(record); }
            else { self.catalog.functions[global] = record; }
        }
        self.local_names = names;
        self.scope_ids = scope_ids;
        self.function_ids = ids;
        &self.function_ids
    }
    fn finish(mut self, summary: &stream_scope::Summary) -> PlacementCatalog {
        self.catalog.global_declarations = summary.lists[0].hoists.iter().map(|(_, name)| {
            *self.names.find(self.name_hasher.hash_one(name.as_str()),
                |&id| self.catalog.names[id as usize] == name.as_str()).unwrap()
        }).collect();
        // Imports have ended. Release lookup/remapping capacity before
        // allocating the final capture lists; none of it enters Prepared.
        drop(self.names);
        drop(self.local_names);
        drop(self.scope_ids);
        drop(self.function_ids);
        // Non-context functions were appended in ID order, with disjoint
        // capture ranges in that same order. Resolve and compact in place:
        // writing an earlier range cannot overwrite a later function's input.
        // Placement reads each function's range, not physical range order.
        let mut end = 0;
        for function in self.catalog.functions.iter_mut().skip(self.contexts.len()) {
            let range = function.captures.start as usize..function.captures.end as usize;
            debug_assert!(end <= range.start);
            for index in range.clone() {
                let capture = self.catalog.captures[index];
                let scope = capture.scope().or_else(|| stream_catalog::lookup(summary, self.capture_lists[index] as usize,
                    &self.catalog.names[capture.name as usize]).map(|(list, _, _)| list as u32));
                self.catalog.captures[index] = Capture::new(capture.name, None, scope);
            }
            self.catalog.captures[range.clone()].sort_unstable();
            let start = end;
            for index in range {
                let capture = self.catalog.captures[index];
                if end == start || self.catalog.captures[end - 1] != capture {
                    self.catalog.captures[end] = capture;
                    end += 1;
                }
            }
            function.captures = start as u32..end as u32;
        }
        self.catalog.captures.truncate(end);
        drop(self.capture_lists);
        // Context ranges are the last additions. Bound any growth by the raw
        // input count rather than geometrically retaining twice that storage.
        let context_count: usize = self.contexts.iter().map(HashSet::len).sum();
        self.catalog.captures.reserve_exact(context_count);
        // Context witnesses can repeat a free name from several statement
        // lists. Resolve first, then sort/deduplicate only the final captures;
        // the former intermediate tuple sort and full capture copy disappear.
        let mut pending = Vec::new();
        for (id, captures) in self.contexts.into_iter().enumerate() {
            let start = self.catalog.captures.len() as u32;
            for capture in captures {
                let scope = capture.scope().or_else(|| stream_catalog::lookup(summary, capture.list as usize,
                    &self.catalog.names[capture.name as usize]).map(|(list, _, _)| list as u32));
                if id < summary.lists.len() && scope.is_some_and(|scope| {
                    if scope as usize >= summary.lists.len() { return false; }
                    let mut parent = summary.lists[id].parent;
                    while let Some(ancestor) = parent {
                        if ancestor == scope as usize { return false; }
                        parent = summary.lists[ancestor].parent;
                    }
                    true
                }) { continue; }
                pending.push(Capture::new(capture.name, None, scope));
            }
            pending.sort_unstable();
            pending.dedup();
            self.catalog.captures.extend(pending.drain(..));
            self.catalog.functions[id].captures = start..self.catalog.captures.len() as u32;
        }
        for (function, list) in self.catalog.functions.iter_mut().zip(&summary.lists).skip(1) {
            if !list.arrow {
                function.implicit_arguments = list.implicit_arguments();
                function.mapped_arguments = function.implicit_arguments && !function.strict && function.simple_parameters;
                function.needs_arguments = list.needs_arguments();
                function.captured_arguments = function.needs_arguments && list.captured_arguments;
            }
        }
        for id in 0..self.catalog.functions.len() {
            if self.catalog.functions[id].kind != Kind::Arrow || !self.catalog.functions[id].needs_arguments { continue; }
            let mut owner = self.catalog.functions[id].parent;
            while let Some(parent) = owner {
                if self.catalog.functions[parent as usize].kind != Kind::Arrow { break; }
                owner = self.catalog.functions[parent as usize].parent;
            }
            if owner.is_some_and(|owner| owner != 0 && (owner as usize) < summary.lists.len()
                && !summary.lists[owner as usize].needs_arguments())
            { self.catalog.functions[id].needs_arguments = false; }
        }
        self.catalog.global_declarations.sort_unstable_by(|&a, &b| self.catalog.names[a as usize].cmp(&self.catalog.names[b as usize]));
        self.catalog.global_declarations.dedup();
        self.catalog
    }
}

/// Fragment catalogs keep byte offsets until all selected headers are linked.
/// Direct emission consumes UTF-16 positions only when placing descriptors.
/// Resolve endpoints once: no per-fragment source scans or persistent index.
fn utf16_positions(source: &str, functions: &mut [crate::function_catalog::Function]) {
    if source.is_ascii() { return; }
    let mut endpoints = Vec::with_capacity(functions.len() * 2);
    for (id, function) in functions.iter().enumerate() {
        endpoints.push((function.start.byte, id as u32 * 2));
        endpoints.push((function.end.byte, id as u32 * 2 + 1));
    }
    endpoints.sort_unstable();
    let (mut byte, mut units) = (0, 0);
    for (offset, endpoint) in endpoints {
        let text = &source[byte..offset as usize];
        units += if text.is_ascii() { text.len() as u32 } else { text.encode_utf16().count() as u32 };
        byte = offset as usize;
        let function = &mut functions[(endpoint / 2) as usize];
        if endpoint & 1 == 0 { function.start.utf16 = units; }
        else { function.end.utf16 = units; }
    }
}

pub(super) fn prepare(source: &str, legacy_timers: bool, selected: &[u32]) -> std::result::Result<Prepared, &'static str> {
    prepare_with(source, legacy_timers, selected, false)
}

pub(super) fn prepare_automatically(source: &str, legacy_timers: bool) -> std::result::Result<Prepared, &'static str> {
    prepare_with(source, legacy_timers, &[], true)
}

fn prepare_with(source: &str, legacy_timers: bool, selected: &[u32], automatic: bool) -> std::result::Result<Prepared, &'static str> {
    let reserved = 1 + if automatic { oxc_parser::MAX_AUTOMATIC_STREAM_BODIES } else { selected.len() };
    let mut emitters: Vec<Option<ListEmitter>> = (0..reserved).map(|_| None).collect();
    let mut linker = Linker::new(emitters.len());
    let mut bodies = Bodies::default();
    let mut declarations = HashSet::default();
    let decoded_names = oxc_allocator::Allocator::new();
    let mut names = StaticNameSet::new(source, &decoded_names);
    let (summary, replay) = crate::timings::time("stream executable pass", || stream_catalog::prepare_fragments(source, selected, automatic, legacy_timers, &mut names,
        &mut |list, summary, catalog, scopes, statements, functions, packets, declared| {
            for statement in statements {
                if let Statement::FunctionDeclaration(function) = statement { declarations.insert(function.span.end); }
            }
            emitters[list].get_or_insert_with(|| ListEmitter::new(&summary.lists[list], source.len() as u32));
            if let Some(f) = catalog.functions.iter().take(1 + usize::from(list != 0)).find(|f| f.direct_eval || f.with || f.new_target || f.super_call || f.super_property) {
                if super::stream_stats() {
                    eprintln!("offscript-stream-context: list={list} span={:?} eval={} with={} new_target={} super_call={} super_property={}", statements[0].span(), f.direct_eval, f.with, f.new_target, f.super_call, f.super_property);
                }
                return Err("streamed contextual function environment");
            }
            if catalog.scopes.iter().any(|scope| scope.dynamic || scope.in_with) {
                return Err("streamed dynamic scope needs whole-list liveness");
            }
            discover_fields(catalog, statements);
            let initializers = if catalog.field_initializers.is_empty() { FastMap::default() } else {
                let arena = oxc_allocator::Allocator::new();
                let builder = oxc_ast::builder::AstBuilder::new(&arena);
                let params = FormalParameters::boxed(Default::default(), FormalParameterKind::FormalParameter,
                    oxc_allocator::Vec::new_in(&builder), None, &builder);
                emit_initializers(&params, statements, scopes, catalog)
            };
            let root = if list == 0 { scopes.root_scope_id() } else {
                ScopeId::from_usize(catalog.functions[1].scope as usize)
            };
            let ids = linker.import(list, catalog, root, summary);
            emitters[list].as_mut().unwrap().retain_captures(catalog, root);
            let mut wanted = Vec::new();
            emitters[list].as_mut().unwrap().statements(statements, &super::super::EmissionScopes::full(scopes, catalog), catalog, root, ids, &mut wanted)?;
            // Hoist closures are inserted after the list ends. Prepare their
            // children now, while this statement's AST and packets are live.
            let plans = LeafPlans::from_entries(functions.iter().map(|(span, nodes, shareable)| (span.start,
                super::super::deferred::Leaf { arrow: false, suspension: 0, constructor: 0, estimated: nodes * 8, shareable: *shareable })));
            let local_bodies = if wanted.is_empty() && initializers.is_empty() { Bodies::default() } else {
                emit_reachable(source, statements, &super::super::EmissionScopes::full(scopes, catalog), catalog,
                    Wanted::from_vec(wanted), plans, packets, None, initializers, false)
            };
            for (id, body) in local_bodies.entries.into_iter().enumerate() {
                if let Some(mut body) = body {
                    if let Some(body) = body.full_mut() {
                        for source in &mut body.class_sources { source.3 = source.3.map(|id| ids[id as usize]); }
                    }
                    bodies.insert(ids[id], body);
                }
            }
            declarations.extend(declared);
            Ok(())
        }))?;
    if linker.catalog.functions.is_empty() { return Err("empty streamed catalog"); }
    emitters.truncate(summary.lists.len());
    for (id, emitter) in emitters.iter_mut().enumerate() {
        emitter.get_or_insert_with(|| ListEmitter::new(&summary.lists[id], source.len() as u32)).resolve(&summary.lists[id]);
    }
    for id in 1..emitters.len() {
        let mut body = emitters[id].take().unwrap().finish()?;
        body.source_end = linker.catalog.functions[id].end.byte;
        bodies.insert(id as u32, body.into());
    }
    let mut root = emitters[0].take().unwrap().finish()?;
    let name_index_bytes = linker.names.allocation_size();
    let mut catalog = linker.finish(&summary);
    // Automatic discovery reserves a fixed, small function-ID prefix. Remove
    // its unused tail once every actual header has landed. Scope IDs remain
    // independent and need no renumbering.
    let used = summary.lists.len();
    if used < reserved {
        let removed = (reserved - used) as u32;
        catalog.functions.drain(used..reserved);
        for f in &mut catalog.functions {
            if let Some(parent) = &mut f.parent { if *parent >= reserved as u32 { *parent -= removed; } }
        }
        bodies.entries.drain(used.min(bodies.entries.len())..reserved.min(bodies.entries.len()));
        for body in std::iter::once(&mut root).chain(bodies.entries.iter_mut().flatten().filter_map(|body| body.full_mut())) {
            for source in &mut body.class_sources {
                if let Some(id) = &mut source.3 { if *id >= reserved as u32 { *id -= removed; } }
            }
        }
    }
    if super::stream_stats() {
        eprintln!("offscript-stream: lists={} statements={} fast={} passes=1 functions={} names={} name_index_bytes={} statement_bytes={} catalog_bytes={} fallback=none",
            summary.lists.len(), replay.statements, summary.fast_statements, catalog.functions.len(), catalog.names.len(), name_index_bytes,
            replay.peak_statement_bytes, replay.peak_catalog_bytes);
    }
    utf16_positions(source, &mut catalog.functions);
    names.include_names(catalog.names.iter().map(|name| name.as_ref()));
    Ok(Prepared { catalog, root, module_info: None, bodies, names: names.finish(), declarations, deferred_root: false, independent: false })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streamed_flat_statements_preserve_early_errors() {
        for source in [
            "'use strict'; var value = 010;",
            "'use strict'; var value = '\\1';",
            "'use strict'; implements = 1;",
            "'use strict'; var \\u0069mplements = 1;",
            "'use strict'; eval = 1;",
            "'use strict'; arguments = 1;",
            "'use strict'; delete missing;",
            "let value; var value;",
            "const value = 1; let value;",
            "const value;",
            "function f(a, a){ 'use strict'; }",
            "function f(value){ let value; }",
            "'use strict'; function f(eval){}",
            "({__proto__: null, __proto__: null});",
            "new.target;",
        ] {
            assert!(prepare(source, false, &[]).is_err(), "{source}");
            assert!(super::super::prepare_with_regions(source, false, false, false).is_err(), "oracle: {source}");
        }
    }

    #[test]
    fn automatic_streaming_removes_unused_function_slots() {
        let original = include_str!("../../../tests/js/tier0-stream-finalize.js");
        let source = original.replacen('{', &format!("{{/*{}*/", "padding ".repeat(5000)), 1);
        for (source, selected) in [
            (source, vec![original.find('{').unwrap() as u32]),
            ("var n = 1; function f(){ return n; } print(f());".to_owned(), vec![]),
        ] {
            let automatic = prepare_automatically(&source, false).unwrap();
            let explicit = prepare(&source, false, &selected).unwrap();
            assert_eq!(automatic.catalog.functions.len(), explicit.catalog.functions.len());
            assert_eq!(automatic.root.code, explicit.root.code);
            assert_eq!(automatic.bodies.entries.len(), explicit.bodies.entries.len());
            for (a, b) in automatic.bodies.entries.iter().zip(&explicit.bodies.entries) {
                if let (Some(a), Some(b)) = (a.as_ref().and_then(|b| b.full()), b.as_ref().and_then(|b| b.full())) {
                    assert_eq!(a.code, b.code);
                    assert_eq!(a.class_sources, b.class_sources);
                }
            }
        }
    }

    #[test]
    fn streamed_executable_links_selected_headers_and_children() {
        let mut sources = vec![
            include_str!("../../../tests/js/tier0-stream-emission.js").to_owned(),
            include_str!("../../../tests/js/tier0-stream-packet-bindings.js").to_owned(),
            include_str!("../../../tests/js/tier0-stream-capture-compaction.js").to_owned(),
            include_str!("../../../tests/js/tier0-stream-finalize.js").to_owned(),
            include_str!("../../../tests/js/tier0-stream-group-boundaries.js").to_owned(),
            include_str!("../../../tests/js/tier0-stream-emitter-groups.js").to_owned(),
            include_str!("../../../tests/js/tier0-stream-name-index.js").to_owned(),
            include_str!("../../../tests/js/tier0-stream-mixed-names.js").to_owned(),
            include_str!("../../../tests/js/tier0-stream-flat-objects.js").to_owned(),
            include_str!("../../../tests/js/tier0-stream-unicode.js").to_owned(),
            include_str!("../../../tests/js/tier0-stream-strict-unicode.js").to_owned(),
            "/*😀😀😀*/ 'use strict'; ((arg)=>{ 'use strict'; var café = arg; if (café !== 7) throw 0; })(7);".to_owned(),
            "var outside; ((arg)=>{ 'use strict'; var later = arg; function read(){ return later + outside + arg; } var arrow = () => arguments; return read(); })(3);".to_owned(),
            "(function(arguments){ var read = () => arguments; return read(); })(9);".to_owned(),
            "(function(){ let arguments = 9; var read = () => arguments; return read(); })();".to_owned(),
            "(function(){ var read = () => arguments; var arguments; return read(); })(9);".to_owned(),
        ];
        if let Ok(path) = std::env::var("OFFSCRIPT_STREAM_EMISSION_ORACLE") {
            sources.push(std::fs::read_to_string(path).unwrap());
        }
        for source in sources {
            let start = source.find("(function").or_else(|| source.find("((arg)")).unwrap();
            let selected = [(start + source[start..].find('{').unwrap()) as u32];
            let streamed = prepare(&source, false, &selected).unwrap();
            let whole = super::super::prepare_with_regions(&source, false, false, false).unwrap().unwrap();
            assert_eq!(streamed.catalog.functions.len(), whole.catalog.functions.len());
            assert_eq!(streamed.catalog.global_names, whole.catalog.global_names);
            assert_eq!(streamed.catalog.undefined_unbound, whole.catalog.undefined_unbound);
            for f in &whole.catalog.functions {
                let actual = streamed.catalog.functions.iter().find(|g| g.start.byte == f.start.byte && g.end.byte == f.end.byte).unwrap();
                assert_eq!((actual.kind, actual.strict, actual.parameters, actual.length, actual.simple_parameters),
                    (f.kind, f.strict, f.parameters, f.length, f.simple_parameters), "function {}..{}", f.start.byte, f.end.byte);
                assert_eq!((actual.needs_arguments, actual.captured_arguments, actual.needs_this, actual.implicit_arguments, actual.mapped_arguments),
                    (f.needs_arguments, f.captured_arguments, f.needs_this, f.implicit_arguments, f.mapped_arguments), "context {}..{}", f.start.byte, f.end.byte);
                if !source.is_ascii() {
                    // Synthetic field callbacks inherit the whole-file root's
                    // positions. Use the source, not that incomplete oracle.
                    let expected = (source[..f.start.byte as usize].encode_utf16().count() as u32,
                        source[..f.end.byte as usize].encode_utf16().count() as u32);
                    assert_eq!((actual.start.utf16, actual.end.utf16), expected, "UTF-16 endpoints {}..{}", f.start.byte, f.end.byte);
                }
                let captures = |catalog: &PlacementCatalog, f: &crate::function_catalog::Function| {
                    let mut result: Vec<_> = catalog.captures[f.captures.start as usize..f.captures.end as usize].iter()
                        .map(|c| (catalog.name(c.name).to_owned(), c.scope().is_some_and(|s| s != catalog.functions[0].scope))).collect();
                    result.sort(); result.dedup(); result
                };
                assert_eq!(captures(&streamed.catalog, actual), captures(&whole.catalog, f), "captures {}..{}", f.start.byte, f.end.byte);
            }
            assert!(streamed.bodies.get(&1).unwrap().full().unwrap().code.len() > 36);
            let names = |prefix: crate::function_catalog::StaticNames| {
                let mut result = Vec::new();
                prefix.for_each(|units, _| result.push(units.to_vec()));
                result
            };
            assert_eq!(names(streamed.names), names(whole.names), "static-name ABI");
        }
    }
}
