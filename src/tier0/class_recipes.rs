//! Share equal class setup shapes while preserving the complete island ABI.
//! Site thunks tail-call a five-argument native recipe. The final i32 is a
//! private immutable record; the original fourth argument remains the binding
//! initialization Scope, including across reentrant heritage evaluation.
use anyhow::{Context, Result, ensure};
use std::{collections::{HashMap, HashSet}, fmt::Write};
use tarnik_ast::{Global, WatFunction, WatInstruction as W, WatModule, WasmType as T};

pub(super) fn outline<'a>(module: &mut WatModule, creators: impl Iterator<Item = &'a jawsm::lazy::Tier0Creator>) -> Result<()> {
    struct Site { name: String, constants: Vec<(i32, bool)>, kinds: Vec<u32> }
    let mut groups = HashMap::<String, Vec<Site>>::new();
    let mut seen = HashSet::new();
    for creator in creators {
        if creator.derived_context || !matches!(creator.island, Some((1 | 7 | 12 | 13, _))) { continue; }
        if !seen.insert(creator.helper.as_str()) { continue; }
        let Some(function) = module.get_function(&creator.helper) else { continue; };
        if function.params.len() != 4 || function.results != [T::Anyref] { continue; }
        let mut key = format!("{:?}{:?}{:?}", function.params, function.results, function.locals);
        let mut constants = Vec::new();
        let mut kinds = Vec::new();
        if !shape(&function.body.borrow(), &mut key, &mut constants, &mut kinds, module.unit_lazy_sites.is_some()) || constants.is_empty() { continue; }
        groups.entry(key).or_default().push(Site { name: creator.helper.clone(), constants, kinds });
    }
    let mut groups: Vec<_> = groups.into_values().filter(|sites| sites.len() > 1).collect();
    groups.sort_unstable_by(|a,b| a[0].name.cmp(&b[0].name));
    let mut sites = 0;
    let mut bytes = 0;
    for (index, group) in groups.iter().enumerate() {
        let first = &group[0];
        let varying: Vec<_> = (0..first.constants.len()).filter(|&at| group.iter().any(|site| site.constants[at] != first.constants[at])).collect();
        // Trivial helpers are cheaper left native. Each retained site needs a
        // small tail-call thunk in addition to its immutable varying words.
        if module.get_function(&first.name).unwrap().body.borrow().len() < 24 { continue; }
        let name = format!("tier0_class_recipe_{index}");
        let signature = format!("$fs_tier0_class_recipe_type_{index}");
        let entry = format!("$fs_tier0_class_recipe_entry_{index}");
        let original = module.get_function(&first.name).context("class recipe")?;
        let mut recipe = WatFunction::new(&name);
        recipe.params = original.params.clone();
        recipe.add_param("$fs_class_record", &T::I32);
        recipe.results = original.results.clone();
        recipe.locals = original.locals.clone();
        recipe.locals_counters = original.locals_counters.clone();
        let mut constant = 0;
        recipe.set_body(rewrite(&original.body.borrow(), &varying, &mut constant));
        let params: Vec<_> = original.params.iter().map(|(name,_)| name.clone().expect("named island parameter")).collect();
        module.add_type(&signature, T::func(None, recipe.params.clone(), Some(T::Anyref)));
        // A direct tail call is module-wide-inlined by Full Wasmtime, which
        // duplicates the setup and its record loads at every site. A private
        // mutable typed code reference keeps the recipe outlined in both
        // native tiers. It never changes after instantiation and roots code
        // only, not a JavaScript Function, Scope or argument wrapper.
        module.globals.insert(entry.clone(), Global {
            name: entry.clone(), ty: T::r#ref(&signature), mutable: true,
            init: vec![W::ref_func(format!("${name}"))],
        });
        module.add_function(recipe);
        for site in group {
            let address = (module.data_offset + 3) & !3;
            ensure!(address.checked_add(varying.len()*4).is_some_and(|end| end < i32::MAX as usize), "class recipe data overflow");
            let mut data = Vec::with_capacity(varying.len()*4);
            for (slot, &at) in varying.iter().enumerate() {
                let (value, relocated) = site.constants[at];
                if relocated { module.unit_data_relocations.push((address + slot * 4, 0)); }
                if module.unit_lazy_sites.is_some() { module.unit_name_uses.push((value as u32, site.kinds[at] == 2)); }
                data.extend(value.to_le_bytes());
            }
            bytes += data.len();
            module.data_offset = address;
            // Even equal shapes without varying words use a valid address;
            // the recipe does not read it in that case.
            if !data.is_empty() { module.add_raw_data(data); }
            let address = module.data_address(address as i32);
            let function = module.get_function_mut(&site.name).context("class recipe thunk")?;
            let mut body: Vec<_> = params.iter().cloned().map(W::LocalGet).collect();
            body.push(address);
            body.push(W::global_get(&entry));
            body.push(W::Identifier(format!("return_call_ref {signature}")));
            function.set_body(body);
            function.locals.clear();
            function.locals_counters.clear();
            sites += 1;
        }
    }
    if std::env::var_os("FERROSCRIPT_TIER_STATS").is_some() {
        eprintln!("ferroscript-tier0-class-recipes: {sites} site thunks, {bytes} record bytes");
    }
    Ok(())
}

// If nodes carry no named labels in this IR. Keep branches/loops/EH and raw
// instruction text on the general path. Named-property caches placed later
// require a literal key: never turn such a key into a varying record operand.
fn shape(body: &[W], key: &mut String, constants: &mut Vec<(i32, bool)>, kinds: &mut Vec<u32>, relocatable: bool) -> bool {
    for (index, instruction) in body.iter().enumerate() {
        match instruction {
            constant if super::creators::relocation_constant(constant).is_some() => {
                let value = super::creators::relocation_constant(constant).unwrap();
                constants.push(value);
                if relocatable { kinds.push(super::creators::relocation_kind(body, index)); }
                key.push_str(if value.1 { "address;" } else { "i32;" });
            }
            // Debug does not distinguish NaN payloads. They cannot be used
            // as evidence of equal code, even if JS ordinarily canonicalizes.
            W::F32Const(value) if value.is_nan() => return false,
            W::F64Const(value) if value.is_nan() => return false,
            // The extra parameter shifts local slots. This pass normally
            // runs before slot resolution; keep any already-resolved body
            // native rather than reinterpreting its numerical operands.
            W::LocalGetSlot(_) | W::LocalSetSlot(_) | W::LocalTeeSlot(_) => return false,
            W::If { then, r#else } => {
                key.push_str("if{");
                if !shape(&then.borrow(), key, constants, kinds, relocatable) { return false; }
                key.push('}');
                if let Some(other) = r#else {
                    key.push_str("else{");
                    if !shape(&other.borrow(), key, constants, kinds, relocatable) { return false; }
                    key.push('}');
                }
            }
            W::Block { .. } | W::Loop { .. } | W::Try { .. } | W::Br(_) | W::BrIf(_) => return false,
            W::Identifier(text) if !matches!(text.as_str(),
                "local.get $parentScope" | "local.get $parentScope local.set $scope" | "local.get $parentScope local.set $scope \n") => return false,
            W::Call(name) if matches!(name.as_str(), "$fs_read_named_property" | "$fs_get_call_property"
                | "$set_property_value" | "$fs_read_named_property_at" | "$fs_read_method_at"
                | "$set_property_value_at" | "$fs_local_string_method_at"
            | "$fs_property_split" | "$fs_property_split_at"
            | "$fs_length_read_at" | "$fs_length_split_at") => return false,
            other => { write!(key, "{other:?};").unwrap(); }
        }
    }
    true
}

fn rewrite(body: &[W], varying: &[usize], constant: &mut usize) -> Vec<W> {
    use std::{cell::RefCell, rc::Rc};
    body.iter().map(|instruction| match instruction {
        constant_instruction if super::creators::relocation_constant(constant_instruction).is_some() => {
            let index = *constant;
            *constant += 1;
            if let Some(slot) = varying.iter().position(|&at| at == index) {
                W::Identifier(format!("local.get $fs_class_record i32.load offset={}", slot*4))
            } else { instruction.clone() }
        }
        W::If { then, r#else } => W::If {
            then: Rc::new(RefCell::new(rewrite(&then.borrow(), varying, constant))),
            r#else: r#else.as_ref().map(|other| Rc::new(RefCell::new(rewrite(&other.borrow(), varying, constant)))),
        },
        other => other.clone(),
    }).collect()
}
