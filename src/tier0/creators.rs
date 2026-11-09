//! Share native leaf creation sequences; their immediates belong to the site.
//!
//! This runs after scope/source resolution, before code-table lowering. The
//! helpers have no JavaScript identity, and borrowing exactly the same Scope
//! and frame arguments preserves the identity of every Function they allocate.
use anyhow::{Context, Result, ensure};
use std::collections::{HashMap, HashSet};
use std::fmt::Write;
use tarnik_ast::{WatInstruction as W, WatModule};

/// Bit 31 distinguishes a site record from an ordinary code-table index. A
/// record holds the shared helper's code index followed by varying i32 values.
/// Only expression/creation helpers that never read the fourth frame argument
/// can borrow it for the record address. Contextual arrows, field hooks and declaration
/// islands keep the original, fully general ABI.
pub(super) fn share<'a>(module: &mut WatModule, patches: &mut [(u32, String)], creators: impl Iterator<Item = &'a jawsm::lazy::Tier0Creator>) -> Result<()> {
    let allowed: HashSet<_> = creators.filter(|creator| !creator.derived_context
        && !matches!(creator.island, Some((11 | 12 | jawsm::lazy::TIER0_FIELD_INITIALIZER, _)))).map(|creator| creator.helper.as_str()).collect();
    struct Leaf { name: String, constants: Vec<(i32, bool)>, kinds: Vec<u32> }
    let mut groups = HashMap::<String, Vec<Leaf>>::new();
    let mut visited = HashSet::new();
    for (_, name) in patches.iter() {
        if !allowed.contains(name.as_str()) || !visited.insert(name.as_str()) { continue; }
        let function = module.get_function(name).context("tier0 helper")?;
        // Late site placement assumes a constant named-property key. Keep
        // those operations private to their original site rather than sharing
        // one cell across keys that could become record loads.
        if function.params.len() != 4 || function.params[3].0.as_ref().is_none_or(|name| name != "$meta") { continue; }
        let body = function.body.borrow();
        if body.iter().any(|instruction| matches!(instruction, W::Call(name) if matches!(name.as_str(),
            "$fs_read_named_property" | "$fs_get_call_property" | "$set_property_value"
            | "$fs_read_named_property_at" | "$fs_read_method_at" | "$set_property_value_at"
            | "$fs_local_string_method_at"
            | "$fs_property_split" | "$fs_property_split_at"
            | "$fs_length_read_at" | "$fs_length_split_at"))) { continue; }
        if body.len() > 64 || body.iter().any(|instruction| instruction.is_block_type()
            || matches!(instruction, W::LocalGet(name) | W::LocalSet(name) | W::LocalTee(name) if name == "$meta")
            || matches!(instruction, W::Identifier(text) if !matches!(text.as_str(), "local.get $parentScope local.set $scope" | "local.get $parentScope local.set $scope \n"))) {
            continue;
        }
        let mut constants = Vec::new();
        let mut kinds = Vec::new();
        // The key contains all operations, types and local names; only i32
        // immediates are site data. Avoid cloning the instruction tree just to
        // hash its shape. Locals have a stable insertion order.
        let mut key = format!("{:?}{:?}{:?}", function.params, function.results, function.locals);
        for (index, instruction) in body.iter().enumerate() {
            if let Some((value, relocated)) = relocation_constant(instruction) {
                constants.push((value, relocated));
                if module.unit_lazy_sites.is_some() { kinds.push(relocation_kind(&body, index)); }
                key.push_str(if relocated { "address;" } else { "i32;" });
            } else { write!(key, "{instruction:?};").unwrap(); }
        }
        if constants.is_empty() || constants.len() > 16 { continue; }
        groups.entry(key).or_default().push(Leaf { name: name.clone(), constants, kinds });
    }
    let mut replacements = HashMap::new();
    let mut removed = HashSet::new();
    let mut records = 0;
    let mut record_bytes = 0;
    // Hash-map iteration must never affect emitted data or function ordering.
    let mut groups: Vec<_> = groups.into_values().filter(|group| group.len() > 1).collect();
    groups.sort_unstable_by(|a, b| a[0].name.cmp(&b[0].name));
    for group in groups {
        let shared = &group[0];
        let shared_name = shared.name.clone();
        let varying: Vec<_> = (0..shared.constants.len()).filter(|&index|
            group.iter().any(|leaf| leaf.constants[index] != shared.constants[index])).collect();
        // Every original helper is referenced only by bytecode patch cells.
        // No Function, export or table may observe its native code identity.
        for leaf in &group {
            ensure!(!module.function_tables.values().any(|table| table.functions.iter()
                .any(|name| name.trim_start_matches('$') == leaf.name)), "tier0 helper already tabled");
        }
        let function = module.get_function_mut(&shared.name).context("shared tier0 helper")?;
        let mut constant = 0;
        let body = function.body.borrow().iter().flat_map(|instruction| {
            if relocation_constant(instruction).is_some() {
                let index = constant;
                constant += 1;
                if let Some(slot) = varying.iter().position(|&value| value == index) {
                    return vec![W::Identifier(format!("local.get $meta ref.cast (ref i31) i31.get_u i32.load offset={}", 4 + slot * 4))];
                }
            }
            vec![instruction.clone()]
        }).collect();
        function.set_body(body);
        for leaf in group {
            let at = (module.data_offset + 3) & !3;
            ensure!(at.checked_add(4 + varying.len() * 4).is_some_and(|end| end < 0x8000_0000), "tier0 creator record exceeds address space");
            let mut data = Vec::with_capacity(4 + varying.len() * 4);
            data.extend([0; 4]);
            for (slot, &index) in varying.iter().enumerate() {
                let (value, relocated) = leaf.constants[index];
                if relocated { module.unit_data_relocations.push((at + 4 + slot * 4, 0)); }
                if module.unit_lazy_sites.is_some() { module.unit_name_uses.push((value as u32, leaf.kinds[index] == 2)); }
                data.extend(value.to_le_bytes());
            }
            record_bytes += data.len();
            module.data_offset = at;
            module.add_raw_data(data);
            replacements.insert(leaf.name.clone(), (at as u32, shared_name.clone()));
            if leaf.name != shared_name { removed.insert(leaf.name); }
            records += 1;
        }
    }
    let mut bytecode = Vec::new();
    for (address, helper) in patches.iter_mut() {
        if let Some((record, shared)) = replacements.get(helper) {
            bytecode.push((*address, *record | 0x8000_0000));
            if module.unit_data_base.is_some() { module.unit_data_relocations.push((*address as usize, 0x8000_0000)); }
            // Existing code-table patching initializes word zero of the record.
            *address = *record;
            *helper = shared.clone();
        }
    }
    // A single ordered walk avoids searching all data segments for every site.
    write_cells(module, &mut bytecode)?;
    module.retain_defined_functions(|function| !removed.contains(function.name.as_str()));
    if std::env::var_os("FERROSCRIPT_TIER_STATS").is_some() {
        eprintln!("ferroscript-tier0-shared-creators: {} leaf helpers removed, {records} site records, {record_bytes} data bytes", removed.len());
    }
    Ok(())
}

pub(super) fn relocation_constant(instruction: &W) -> Option<(i32, bool)> {
    match instruction {
        W::I32Const(value) => Some((*value, false)),
        W::GlobalGet(name) => ["$fs_unit_data_", "$fs_unit_source_"].iter().find_map(|prefix|
            name.strip_prefix(prefix).and_then(|at| at.parse().ok()).map(|at| (at, true))),
        _ => None,
    }
}

/// Match the same static-string operand sequence the binary value-use scan
/// proves. When outlining replaces the operand with a record load, retain its
/// canonical-key versus string-value contract in the unit metadata.
pub(super) fn relocation_kind(body: &[W], index: usize) -> u32 {
    if matches!(body.get(index + 1), Some(W::I32Const(_)))
        && matches!(body.get(index + 2), Some(W::Call(name)) if name == "$new_static_string")
        || matches!(body.get(index + 1), Some(W::I32Const(_)))
        && matches!(body.get(index + 2), Some(W::StructNew(name)) if name == "$StaticString") { 2 } else { 3 }
}

/// Once table lowering has assigned code indices, serialize patch cells into
/// the existing bytecode/records. Initial units have a fixed runtime table base
/// (checked by their linker), so thousands of runtime stores need no native code.
/// The unoptimized funcref ABI still needs its runtime holder initialization.
pub(super) fn place_codes(module: &mut WatModule) -> Result<()> {
    let Some(function) = module.get_function("fs_tier0_patch_creators") else { return Ok(()) };
    let body = function.body.borrow();
    ensure!(body.len() % 3 == 0, "tier0 code patches changed");
    let mut patches = Vec::with_capacity(body.len() / 3);
    for patch in body.chunks_exact(3) {
        let [address, code, W::I32Store(None)] = patch else {
            anyhow::bail!("tier0 code patch did not lower to constants");
        };
        let address = address.i32_identity().context("tier0 code patch address")?;
        let code = code.i32_identity().context("tier0 code patch index")?;
        ensure!(address >= 0 && code >= 0, "invalid tier0 code patch");
        patches.push((address as u32, code as u32));
    }
    drop(body);
    if let Some(base) = module.unit_table_base {
        // Kind 1 is a code-table index, as distinct from an address/tag mask.
        module.unit_data_relocations.extend(patches.iter().filter(|&&(_, code)| code as usize >= base).map(|&(at, _)| (at as usize, 1)));
    }
    write_cells(module, &mut patches)?;
    module.retain_defined_functions(|function| function.name != "fs_tier0_patch_creators");
    Ok(())
}

fn write_cells(module: &mut WatModule, cells: &mut [(u32, u32)]) -> Result<()> {
    cells.sort_unstable_by_key(|&(address, _)| address);
    let mut next = 0;
    for (offset, data) in &mut module.data {
        while let Some(&(address, value)) = cells.get(next) {
            let address = address as usize;
            if address < *offset || address + 4 > *offset + data.len() { break; }
            data[address - *offset..address - *offset + 4].copy_from_slice(&value.to_le_bytes());
            next += 1;
        }
    }
    ensure!(next == cells.len(), "tier0 creator lost data operand");
    Ok(())
}
