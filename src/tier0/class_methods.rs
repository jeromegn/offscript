//! Compact runs of ordinary named class methods after source resolution.
//! Keep the general native sequence for computed names, accessors, private
//! elements and any shape that differs from this exact factory sequence.
use anyhow::{Context, Result, ensure};
use tarnik_ast::{Name, WatInstruction as W, WatModule};

pub(super) fn outline<'a>(
    module: &mut WatModule,
    creators: impl Iterator<Item = &'a jawsm::lazy::Tier0Creator>,
) -> Result<()> {
    if module.get_function("fs_tier0_class_methods").is_none() {
        return Ok(());
    }
    let mut runs = 0;
    let mut methods = 0;
    let mut bytes = 0;
    for creator in creators {
        if !matches!(creator.island, Some((1 | 7 | 12 | 13, _))) {
            continue;
        }
        let Some(function) = module.get_function(&creator.helper) else {
            continue;
        };
        // These borrowed lists are replaced only after scanning, before code
        // sharing. No instruction or native Function identity escapes here.
        let body = function.body.clone();
        let body = body.borrow();
        if !body.windows(8).any(|window| method(window).is_some()) {
            continue;
        }
        let mut output = Vec::with_capacity(body.len());
        let mut at = 0;
        while at < body.len() {
            let Some((target, row)) = method(&body[at..]) else {
                output.push(body[at].clone());
                at += 1;
                continue;
            };
            let target = target.clone();
            let mut end = at + 8;
            while let Some((next_target, _)) = method(&body[end..]) {
                if next_target != &target {
                    break;
                }
                end += 8;
            }
            let count = (end - at) / 8;
            if module.unit_lazy_sites.is_some() {
                for chunk in body[at..end].chunks_exact(8) {
                    let (_, row) = method(chunk).expect("class method name");
                    module.unit_name_uses.push((row[0] as u32, false));
                }
            }
            let mut records = Vec::with_capacity(4 + count * 12);
            records.extend((count as u32).to_le_bytes());
            records.extend(row.into_iter().flat_map(i32::to_le_bytes));
            for chunk in body[at + 8..end].chunks_exact(8) {
                let (_, row) = method(chunk).expect("class method run");
                records.extend(row.into_iter().flat_map(i32::to_le_bytes));
            }
            at = end;
            let address = module
                .data_offset
                .checked_add(3)
                .context("class methods overflow")?
                & !3;
            ensure!(
                address
                    .checked_add(records.len())
                    .is_some_and(|end| end < i32::MAX as usize),
                "class methods exceed address space"
            );
            module.data_offset = address;
            bytes += records.len();
            let record = module.add_raw_data(records);
            if module.unit_data_base.is_some() {
                for index in 0..count {
                    module.unit_data_relocations.extend([(record + 4 + index * 12, 0), (record + 12 + index * 12, 0)]);
                }
            }
            let record = module.data_address(record as i32);
            output.extend([
                W::local_get("$scope"),
                W::LocalGet(target),
                record,
                W::call("$fs_tier0_class_methods"),
            ]);
            runs += 1;
            methods += count;
        }
        drop(body);
        module
            .get_function_mut(&creator.helper)
            .context("class methods owner")?
            .set_body(output);
    }
    if std::env::var_os("FERROSCRIPT_TIER_STATS").is_some() {
        eprintln!(
            "ferroscript-tier0-class-methods: {methods} methods, {runs} runs, {bytes} record bytes"
        );
    }
    Ok(())
}

fn method(body: &[W]) -> Option<(&Name, [i32; 3])> {
    let [
        W::LocalGet(target),
        key,
        W::LocalGet(scope),
        W::I32Const(flags),
        site,
        W::Call(factory),
        W::Call(nonconstructible),
        W::Call(define),
        ..,
    ] = body
    else {
        return None;
    };
    (scope == "$scope"
        && factory == "$fs_new_lazy_function_at"
        && nonconstructible == "$fs_nonconstructible_without_prototype"
        && define == "$fs_define_class_method_named")
        .then(|| Some((target, [operand(key)?, *flags, operand(site)?])))?
}

fn operand(instruction: &W) -> Option<i32> {
    match instruction {
        W::GlobalGet(name) => name.strip_prefix("$fs_unit_source_").and_then(|at| at.parse().ok()).or_else(|| instruction.i32_identity()),
        _ => instruction.i32_identity(),
    }
}

/// Synthetic constructors have no source body to tier up. Share only exactly
/// equal bodies; each creation keeps its independent Function/source descriptor
/// and passes its actual constructor through the existing metadata protocol.
pub(super) fn share_implicit(module: &mut WatModule, names: &[String]) -> Result<()> {
    use std::{
        collections::{HashMap, hash_map::DefaultHasher},
        fmt::Write,
        hash::Hasher,
    };
    struct Fingerprint(DefaultHasher);
    impl std::fmt::Write for Fingerprint {
        fn write_str(&mut self, text: &str) -> std::fmt::Result {
            self.0.write(text.as_bytes());
            Ok(())
        }
    }
    // Stream Debug into a compact bucket key rather than retaining another
    // text representation of every constructor body. Structural equality is
    // mandatory even when fingerprints match, including hash collisions.
    let mut shapes = HashMap::<u64, Vec<(&str, Name)>>::new();
    let mut replacements = HashMap::<&str, Name>::new();
    for name in names {
        let Some(function) = module.get_function(name) else {
            continue;
        };
        if let [W::LocalGet(scope), W::LocalGet(this), W::LocalGet(arguments), W::LocalGet(meta), W::ReturnCall(helper)] = function.body.borrow().as_slice()
            && scope == "$parentScope" && this == "$this" && arguments == "$arguments" && meta == "$meta"
            && matches!(helper.as_str(), "$fs_tier0_default_base" | "$fs_tier0_default_derived")
            && let Some(shared) = module.get_function(helper)
            && function.params.iter().map(|(_, ty)| ty).eq(shared.params.iter().map(|(_, ty)| ty))
            && function.results == shared.results
        {
            replacements.insert(name.as_str(), helper.clone());
            continue;
        }
        let mut fingerprint = Fingerprint(DefaultHasher::new());
        write!(
            &mut fingerprint,
            "{:?}{:?}{:?}{:?}",
            function.params,
            function.results,
            function.locals,
            function.body.borrow()
        )
        .unwrap();
        let candidates = shapes.entry(fingerprint.0.finish()).or_default();
        if let Some((original, reference)) = candidates.iter().find(|(original, _)| {
            let original = module
                .get_function(original)
                .expect("implicit constructor representative");
            original.params == function.params
                && original.results == function.results
                && original.locals == function.locals
                && *original.body.borrow() == *function.body.borrow()
        }) {
            if *original != name.as_str() {
                replacements.insert(name.as_str(), reference.clone());
            }
        } else {
            candidates.push((name.as_str(), Name::from(format!("${name}"))));
        }
    }
    if replacements.is_empty() {
        return Ok(());
    }
    ensure!(
        module.function_tables.is_empty(),
        "constructor sharing after code-table placement"
    );
    fn rewrite(body: &mut [W], replacements: &HashMap<&str, Name>) {
        for instruction in body {
            match instruction {
                W::RefFunc(name) | W::Call(name) | W::ReturnCall(name) => {
                    if let Some(original) = replacements.get(name.trim_start_matches('$')) {
                        *name = original.clone();
                    }
                }
                W::Block { instructions, .. } | W::Loop { instructions, .. } => {
                    rewrite(&mut instructions.borrow_mut(), replacements)
                }
                W::If { then, r#else } => {
                    rewrite(&mut then.borrow_mut(), replacements);
                    if let Some(other) = r#else {
                        rewrite(&mut other.borrow_mut(), replacements);
                    }
                }
                W::Try {
                    try_block,
                    catches,
                    catch_all,
                } => {
                    rewrite(&mut try_block.borrow_mut(), replacements);
                    for (_, arm) in catches {
                        rewrite(&mut arm.borrow_mut(), replacements);
                    }
                    if let Some(arm) = catch_all {
                        rewrite(&mut arm.borrow_mut(), replacements);
                    }
                }
                _ => {}
            }
        }
    }
    for function in module.functions_mut() {
        rewrite(&mut function.body.borrow_mut(), &replacements);
    }
    module.retain_defined_functions(|function| !replacements.contains_key(function.name.as_str()));
    if let Some(path) = std::env::var_os("FERROSCRIPT_TIER_SETUP_DUMP") {
        use std::io::Write;
        let mut output = std::fs::File::create(std::path::PathBuf::from(path).with_extension("implicit"))?;
        for (name, _) in shapes.values().flatten() {
            if let Some(function) = module.get_function(name) {
                writeln!(output, "{} {:?} {:?}\n{:?}\n", function.name, function.params, function.locals, function.body.borrow())?;
            }
        }
    }
    if std::env::var_os("FERROSCRIPT_TIER_STATS").is_some() {
        eprintln!(
            "ferroscript-tier0-implicit-constructors: {} bodies removed, {} shapes",
            replacements.len(),
            shapes.values().map(Vec::len).sum::<usize>()
        );
    }
    Ok(())
}
