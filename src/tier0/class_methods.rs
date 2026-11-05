//! Compact runs of ordinary named class methods after source resolution.
//! Keep the general native sequence for computed names, accessors, private
//! elements and any shape that differs from this exact factory sequence.
use anyhow::{Context, Result, ensure};
use tarnik_ast::{Name, WatInstruction as W, WatModule};

pub(super) fn outline(module: &mut WatModule, creators: &[jawsm::lazy::Tier0Creator]) -> Result<()> {
    if module.get_function("fs_tier0_class_methods").is_none() { return Ok(()); }
    let mut runs = 0;
    let mut methods = 0;
    let mut bytes = 0;
    for creator in creators {
        if !matches!(creator.island, Some((1 | 7 | 12 | 13, _))) { continue; }
        let Some(function) = module.get_function(&creator.helper) else { continue; };
        // These borrowed lists are replaced only after scanning, before code
        // sharing. No instruction or native Function identity escapes here.
        let body = function.body.clone();
        let body = body.borrow();
        if !body.windows(8).any(|window| method(window).is_some()) { continue; }
        let mut output = Vec::with_capacity(body.len());
        let mut at = 0;
        while at < body.len() {
            let Some((target, row)) = method(&body[at..]) else {
                output.push(body[at].clone()); at += 1; continue;
            };
            let target = target.clone();
            let mut end = at + 8;
            while let Some((next_target, _)) = method(&body[end..]) {
                if next_target != &target { break; }
                end += 8;
            }
            let count = (end - at) / 8;
            let mut records = Vec::with_capacity(4 + count * 12);
            records.extend((count as u32).to_le_bytes());
            records.extend(row.into_iter().flat_map(i32::to_le_bytes));
            for chunk in body[at + 8..end].chunks_exact(8) {
                let (_, row) = method(chunk).expect("class method run");
                records.extend(row.into_iter().flat_map(i32::to_le_bytes));
            }
            at = end;
            let address = module.data_offset.checked_add(3).context("class methods overflow")? & !3;
            ensure!(address.checked_add(records.len()).is_some_and(|end| end < i32::MAX as usize), "class methods exceed address space");
            module.data_offset = address;
            bytes += records.len();
            let record = module.add_raw_data(records);
            output.extend([W::local_get("$scope"), W::LocalGet(target), W::i32_const(record as i32), W::call("$fs_tier0_class_methods")]);
            runs += 1;
            methods += count;
        }
        drop(body);
        module.get_function_mut(&creator.helper).context("class methods owner")?.set_body(output);
    }
    if std::env::var_os("FERROSCRIPT_TIER_STATS").is_some() {
        eprintln!("ferroscript-tier0-class-methods: {methods} methods, {runs} runs, {bytes} record bytes");
    }
    Ok(())
}

fn method(body: &[W]) -> Option<(&Name, [i32; 3])> {
    let [W::LocalGet(target), W::I32Const(key), W::LocalGet(scope), W::I32Const(flags), W::I32Const(site), W::Call(factory), W::Call(nonconstructible), W::Call(define), ..] = body else { return None; };
    (scope == "$scope" && factory == "$fs_new_lazy_function_at"
        && nonconstructible == "$fs_nonconstructible_without_prototype"
        && define == "$fs_define_class_method_named")
        .then_some((target, [*key, *flags, *site]))
}

