//! Portable immutable runtime metadata. Only thread-local instruction handles
//! are restored per compiler thread, never per script.
use super::*;
use crate::owned::{OwnedFunction, OwnedInstructions};
use std::sync::Arc;

pub struct RuntimeView {
    tags: Shared<IndexMap<Name, Name>>,
    types: Shared<Vec<TypeDefinition>>,
    imports: Shared<Vec<(String, String, WasmType)>>,
    functions: Vec<OwnedFunction>,
    globals: Vec<(String, String, WasmType, bool, OwnedInstructions)>,
    data: Shared<Vec<(usize, Vec<u8>)>>,
    offsets: Vec<Arc<DataOffsets>>,
    data_offset: usize,
    exports: Vec<(String, String, Name)>,
    raw_data: std::collections::BTreeSet<usize>,
    data_literal_keys: Vec<usize>,
    data_offsets: DataOffsets,
    memories: HashMap<Name, (i32, Option<i32>)>,
    function_tables: IndexMap<Name, StaticFunctionTable>,
    growable_tables: bool,
    direct_only: &'static [&'static str],
    reference_tables: std::collections::BTreeMap<Name, (u32, u32)>,
}
impl RuntimeView {
    pub fn new(module: &WatModule) -> Self {
        // Runtime views have no request-specific placement or instruction state.
        assert!(module.inherited_data.is_none() && module.packed_data.is_none());
        assert!(
            module.data_lookups.is_none()
                && module.data_hints.is_none()
                && module.raw_hints.is_none()
        );
        assert!(
            module.data_hints_taken.is_empty()
                && module.unit_data_base.is_none()
                && module.unit_table_base.is_none()
        );
        assert!(
            module.unit_initializers.is_empty()
                && module.unit_data_relocations.is_empty()
                && module.unit_lazy_sites.is_none()
                && module.unit_name_uses.is_empty()
        );
        Self {
            tags: module.tags.clone(),
            types: module.types.clone(),
            imports: module.imports.clone(),
            functions: module
                .all_functions()
                .into_iter()
                .map(|function| OwnedFunction::take(&mut function.clone()))
                .collect(),
            globals: module
                .globals
                .iter()
                .map(|(key, g)| {
                    (
                        key.clone(),
                        g.name.clone(),
                        g.ty.clone(),
                        g.mutable,
                        OwnedInstructions::from_list(deep_clone_instructions(&g.init)),
                    )
                })
                .collect(),
            data: module.data.clone(),
            offsets: module.shared_data_offsets.clone(),
            data_offset: module.data_offset,
            exports: module.exports.clone(),
            raw_data: module.raw_data.clone(),
            data_literal_keys: module.data_literal_keys.clone(),
            data_offsets: module.data_offsets.clone(),
            memories: module.memories.clone(),
            function_tables: module.function_tables.clone(),
            growable_tables: module.growable_tables,
            direct_only: module.direct_only,
            reference_tables: module.reference_tables.clone(),
        }
    }
    pub fn restore(&self) -> WatModule {
        let mut module = WatModule::new();
        module.tags = self.tags.clone();
        module.types = self.types.clone();
        module.imports = self.imports.clone();
        for function in &self.functions {
            module.add_function(function.clone().into_function());
        }
        module.freeze_functions();
        module.globals = self
            .globals
            .iter()
            .map(|(key, name, ty, mutable, init)| {
                (
                    key.clone(),
                    Global {
                        name: name.clone(),
                        ty: ty.clone(),
                        mutable: *mutable,
                        init: init.clone().into_list(),
                    },
                )
            })
            .collect();
        module.globals.freeze();
        module.data = self.data.clone();
        module.shared_data_offsets = self.offsets.clone();
        module.data_offset = self.data_offset;
        module.exports = self.exports.clone();
        module.raw_data = self.raw_data.clone();
        module.data_literal_keys = self.data_literal_keys.clone();
        module.data_offsets = self.data_offsets.clone();
        module.memories = self.memories.clone();
        module.function_tables = self.function_tables.clone();
        module.growable_tables = self.growable_tables;
        module.direct_only = self.direct_only;
        module.reference_tables = self.reference_tables.clone();
        module
    }
}
