//! Scope facts used by bytecode emission. Validation/capture analysis owns the
//! full semantic tables; emission borrows the catalog and transfers references.
use crate::function_catalog::FunctionCatalog;
use std::cell::RefCell;
use oxc_semantic::{Reference, ReferenceId, ScopeFlags, ScopeId, Scoping, SymbolFlags, SymbolId};

pub(super) struct CompactScopes {
    references: Vec<Reference>,
    symbol_flags: Vec<SymbolFlags>,
    scope_flags: Vec<ScopeFlags>,
    // Most scopes never need a by-name query. Allocate one bounded flat index
    // on demand, then sort only the slices that actually receive wide lookups.
    index: RefCell<BindingIndex>,
}
#[derive(Default)]
struct BindingIndex {
    bindings: Vec<u32>,
    sorted: Vec<bool>,
}
impl CompactScopes {
    pub fn new(scopes: Scoping) -> Self {
        let symbol_flags = scopes.symbol_ids().map(|id| scopes.symbol_flags(id)).collect();
        let scope_flags = scopes.scope_descendants_from_root().map(|id| scopes.scope_flags(id)).collect();
        let references = scopes.into_references();
        // No names, hash maps, resolved-use lists, semantic arena or source
        // owners survive. The transferred reference buffer is never copied.
        Self { references, symbol_flags, scope_flags, index: RefCell::default() }
    }
}

enum Metadata<'s> { Full(&'s Scoping), Compact(&'s CompactScopes) }
pub(super) struct EmissionScopes<'s> {
    catalog: &'s FunctionCatalog,
    metadata: Metadata<'s>,
}
impl<'s> EmissionScopes<'s> {
    pub fn full(scopes: &'s Scoping, catalog: &'s FunctionCatalog) -> Self {
        Self { catalog, metadata: Metadata::Full(scopes) }
    }
    pub fn compact(scopes: &'s CompactScopes, catalog: &'s FunctionCatalog) -> Self {
        Self { catalog, metadata: Metadata::Compact(scopes) }
    }
    pub fn get_reference(&self, id: ReferenceId) -> &Reference {
        match self.metadata { Metadata::Full(scopes) => scopes.get_reference(id), Metadata::Compact(scopes) => &scopes.references[id.index()] }
    }
    pub fn symbol_flags(&self, id: SymbolId) -> SymbolFlags {
        match self.metadata { Metadata::Full(scopes) => scopes.symbol_flags(id), Metadata::Compact(scopes) => scopes.symbol_flags[id.index()] }
    }
    pub fn symbol_scope_id(&self, id: SymbolId) -> ScopeId {
        ScopeId::from_usize(self.catalog.bindings[id.index()].scope as usize)
    }
    pub fn symbol_name(&self, id: SymbolId) -> &str { self.catalog.name(self.catalog.bindings[id.index()].name) }
    pub fn scope_flags(&self, id: ScopeId) -> ScopeFlags {
        match self.metadata { Metadata::Full(scopes) => scopes.scope_flags(id), Metadata::Compact(scopes) => scopes.scope_flags[id.index()] }
    }
    pub fn scope_parent_id(&self, id: ScopeId) -> Option<ScopeId> {
        self.catalog.scopes[id.index()].parent.map(|id| ScopeId::from_usize(id as usize))
    }
    pub fn scope_ancestors(&self, id: ScopeId) -> impl Iterator<Item = ScopeId> + '_ {
        std::iter::successors(Some(id), |&id| self.scope_parent_id(id))
    }
    pub fn root_scope_id(&self) -> ScopeId { ScopeId::from_usize(0) }
    pub fn binding_count(&self, id: ScopeId) -> usize { self.catalog.scopes[id.index()].bindings.len() }
    pub fn binding(&self, id: ScopeId, name: &str) -> Option<SymbolId> {
        match self.metadata {
            Metadata::Full(scopes) => scopes.get_bindings(id).get(name).copied(),
            Metadata::Compact(scopes) => {
                let range = &self.catalog.scopes[id.index()].bindings;
                let range = range.start as usize..range.end as usize;
                // A handful of inline names costs less to scan than indexing
                // and allocating another representation of every small scope.
                if range.len() <= 8 {
                    return self.catalog.scope_bindings[range].iter().copied()
                        .find(|&symbol| self.symbol_name(SymbolId::from_usize(symbol as usize)) == name)
                        .map(|symbol| SymbolId::from_usize(symbol as usize));
                }
                let mut index = scopes.index.borrow_mut();
                if index.bindings.is_empty() {
                    index.bindings = self.catalog.scope_bindings.clone();
                    index.sorted.resize(self.catalog.scopes.len(), false);
                }
                if !index.sorted[id.index()] {
                    index.bindings[range.clone()].sort_unstable_by(|&a, &b| {
                        self.symbol_name(SymbolId::from_usize(a as usize))
                            .cmp(self.symbol_name(SymbolId::from_usize(b as usize)))
                    });
                    index.sorted[id.index()] = true;
                }
                let bindings = &index.bindings[range];
                let at = bindings.binary_search_by(|&id| self.symbol_name(SymbolId::from_usize(id as usize)).cmp(name)).ok()?;
                Some(SymbolId::from_usize(bindings[at] as usize))
            }
        }
    }
    pub fn parameter(&self, id: SymbolId) -> bool { self.catalog.bindings[id.index()].parameter }
    pub fn captured(&self, id: SymbolId) -> bool { self.catalog.bindings[id.index()].captured }
    pub fn capacity_bytes(&self) -> usize {
        match self.metadata {
            Metadata::Full(scopes) => scopes.capacity_bytes(),
            Metadata::Compact(scopes) => {
                let index = scopes.index.borrow();
                scopes.references.capacity() * std::mem::size_of::<Reference>()
                    + scopes.symbol_flags.capacity() * std::mem::size_of::<SymbolFlags>()
                    + scopes.scope_flags.capacity() * std::mem::size_of::<ScopeFlags>()
                    + index.bindings.capacity() * std::mem::size_of::<u32>()
                    + index.sorted.capacity() * std::mem::size_of::<bool>()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emission_scope_transfer_preserves_lookup_and_reference_identity() {
        let mut sources = vec![
            include_str!("../../tests/js/tier0-preparse-scratch.js").to_owned(),
            include_str!("../../tests/js/tier0-preparse-compact-references.js").to_owned(),
            include_str!("../../tests/js/tier0-direct-lazy-emission.js").to_owned(),
            include_str!("../../tests/js/oxc-lazy-closures.js").to_owned(),
            "var x; { function x() {} } class C { static #p; method() { return [C, () => arguments, this.#p]; } }".to_owned(),
        ];
        if let Some(path) = std::env::var_os("FERROSCRIPT_EMISSION_SCOPES_ORACLE_SOURCE") {
            sources.push(std::fs::read_to_string(path).unwrap());
        }
        for source in sources {
            let arena = oxc_allocator::Allocator::default();
            let parsed = oxc_parser::Parser::new(&arena, &source, oxc_span::SourceType::script()).parse();
            assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
            let checked = crate::early_errors::semantics(Default::default()).build(&parsed.program);
            assert!(checked.diagnostics.is_empty(), "{:?}", checked.diagnostics);
            let scopes = checked.semantic.into_scoping();
            let catalog = FunctionCatalog::build(&source, &parsed.program, &scopes);
            let expected: Vec<_> = scopes.scope_descendants_from_root().map(|id| {
                let names: Vec<_> = scopes.get_bindings(id).iter().map(|(name, &symbol)| (name.to_string(), symbol)).collect();
                (id, scopes.scope_flags(id), scopes.scope_parent_id(id), names)
            }).collect();
            let references: Vec<_> = (0..scopes.references_len()).map(|i| {
                let id = ReferenceId::from_usize(i);
                let reference = scopes.get_reference(id);
                (id, reference.symbol_id(), reference.scope_id())
            }).collect();
            let pointer = scopes.get_reference(ReferenceId::from_usize(0)) as *const Reference;
            let symbols: Vec<_> = scopes.symbol_ids().map(|id| (id, scopes.symbol_flags(id), scopes.symbol_scope_id(id), scopes.symbol_name(id).to_owned())).collect();
            let payloads = scopes.scope_payload_sizes();
            assert_eq!(payloads.iter().sum::<usize>(), scopes.scope_payload_bytes(&vec![true; scopes.scopes_len()]));
            // Large-source lookup oracles stay linear; small fixtures also
            // cross-check the old independently implemented attribution.
            if scopes.scopes_len() < 128 {
                for (id, _, _, _) in &expected {
                    let mut included = vec![false; scopes.scopes_len()];
                    included[id.index()] = true;
                    assert_eq!(payloads[id.index()], scopes.scope_payload_bytes(&included));
                }
            }
            let compact = CompactScopes::new(scopes);
            let view = EmissionScopes::compact(&compact, &catalog);
            assert_eq!(view.get_reference(ReferenceId::from_usize(0)) as *const Reference, pointer, "reference ownership must transfer without copying");
            for (id, flags, parent, names) in expected {
                assert_eq!(view.scope_flags(id), flags);
                assert_eq!(view.scope_parent_id(id), parent);
                assert_eq!(view.binding_count(id), names.len(), "scope {id:?}");
                for (name, symbol) in names { assert_eq!(view.binding(id, &name), Some(symbol)); }
                assert_eq!(view.binding(id, "__absent_scope_oracle_name__"), None);
            }
            for (id, symbol, scope) in references {
                assert_eq!(view.get_reference(id).symbol_id(), symbol);
                assert_eq!(view.get_reference(id).scope_id(), scope);
            }
            for (id, flags, scope, name) in symbols {
                assert_eq!(view.symbol_flags(id), flags);
                assert_eq!(view.symbol_scope_id(id), scope);
                assert_eq!(view.symbol_name(id), name);
            }
        }
    }
}
