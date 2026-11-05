//! Data programs for borrowed-frame setup helpers. The instruction vocabulary
//! is fixed in the shared runtime; unknown IR retains the native helper.
use anyhow::{Context, Result, ensure};
use std::collections::{HashMap, HashSet};
use tarnik_ast::{WasmType as T, WatInstruction as W, WatModule};

// Stable bytecode ABI. Calls carry their original typed ABI in the runtime,
// never a host crossing or a newly allocated JavaScript Function.
const CALLS: &[&str] = &[
    "$new_scope",
    "$declare_variable",
    "$assign_variable",
    "$get_variable",
    "$fs_declare_binding",
    "$fs_global_get",
    "$fs_call_scalar",
    "$get_variable_or_undefined",
    "$fs_tier0_initialize_binding",
    "$fs_put_binding_reference",
    "$fs_predeclare_lexical",
    "$fs_predeclare_parameter",
    "$fs_new_lazy_function_at",
    "$fs_nonconstructible_without_prototype",
    "$fs_tier0_recipe_function",
    "$bind_this",
    "$bind_derived_this_cell",
    "$fs_async_function",
    "$fs_generator_function",
    "$fs_async_generator_function",
    "$fs_function_with_site",
    "$fs_function_with_strict",
    "$fs_function_with_length",
    "$get_property_value",
    "$set_property_value",
    "$new_static_string",
    "$fs_mark_derived_class_constructor",
    "$is_null",
    "$fs_require_constructor",
    "$fs_check_superclass",
    "$fs_check_superclass_prototype",
    "$Object_create_simple",
    "$fs_define_class_constructor_link",
    "$fs_set_class_heritage_prototype",
    "$fs_class_prototype_readonly",
    "$fs_set_function_home_object",
    "$fs_set_function_name",
    "$fs_literal_function_name",
    "$fs_define_class_method_named",
    "$fs_define_class_accessor_named",
    "$fs_define_class_method",
    "$fs_define_class_accessor",
    "$fs_tier0_class_methods",
    "$ToPropertyKey",
    "$fs_install_private_environment",
    "$fs_private_environment_at",
    "$fs_configure_private_descriptor",
    "$fs_define_private_callable",
    "$fs_define_class_static_field",
    "$fs_define_class_static_field_str",
    "$fs_define_class_field",
    "$fs_read_named_property",
    "$fs_get_call_property",
    "$create_object",
    "$new_array",
    "$new_number",
    "$new_boolean",
    "$fs_new_function_at",
    "$fs_tier0_recipe_method",
    "$fs_call_scalar0",
    "$fs_call_scalar1",
    "$fs_call_scalar2",
    "$fs_call_scalar3",
    "$fs_validate_global_var",
    "$fs_validate_global_function",
    "$fs_eval_check_var",
    "$fs_eval_check_parameter",
    "$fs_wrap_generator_function",
    "$fs_wrap_async_function",
];
const TYPES: &[&str] = &[
    "$Scope",
    "$Function",
    "$Object",
    "$Number",
    "$String",
    "$StaticString",
    "$JSArgs",
    "$FunctionMetadata",
];
const GLOBALS: &[&str] = &[
    "$global_scope",
    "$global_object",
    "$current_home_object",
    "$PROPERTY_WRITABLE",
    "$PROPERTY_ENUMERABLE",
    "$PROPERTY_CONFIGURABLE",
    "$global_this",
    "$global_strict_mode",
    "$fs_eval_configurable",
    "$fs_tier0_completion",
    "$fs_empty_js_args",
    "$fs_tier0_eval_scope",
    "$fs_tier0_eval_var_scope",
    "$fs_tier0_eval_this",
    "$fs_tier0_eval_new_target",
];
const CALL: u8 = 32;
const CAST: u8 = CALL + CALLS.len() as u8;
const TEST: u8 = CAST + TYPES.len() as u8;
const GLOBAL: u8 = TEST + TYPES.len() as u8;

fn supported(ty: &T) -> bool {
    matches!(
        ty,
        T::I32 | T::F64 | T::Anyref | T::I31Ref | T::NullRef | T::Ref(_, _)
    ) && !matches!(ty, T::Ref(name, _) if name == "$JSFunc")
}
fn decode(ty: &T) -> String {
    match ty {
        T::I32 => "call $fs_tier0_recipe_int".into(),
        T::F64 => "ref.cast (ref $Number) struct.get $Number $value".into(),
        T::Anyref => String::new(),
        other => format!("ref.cast {other}"),
    }
}
fn encode(ty: &T) -> &'static str {
    match ty {
        T::I32 => "call $fs_tier0_recipe_box",
        T::F64 => "call $new_number",
        _ => "",
    }
}
fn signatures(module: &WatModule) -> Vec<Option<(Vec<T>, Vec<T>)>> {
    CALLS
        .iter()
        .map(|name| {
            // These helpers are installed by the final cleanup/lookup passes,
            // after the recipe runtime is generated. Use their fixed final ABI.
            match *name {
                "$fs_new_function_at" => return module.get_function("fs_tier0_recipe_function")
                    .map(|_| (vec![T::r#ref("$Scope"), T::I32, T::I32, T::I32], vec![T::Anyref])),
                name if name.starts_with("$fs_call_scalar") && name.len() == "$fs_call_scalar0".len() => {
                    let arity = name.as_bytes().last()? - b'0';
                    return module.get_function("fs_call_scalar").map(|_| (vec![T::Anyref; 2 + arity as usize], vec![T::Anyref]));
                }
                _ => {}
            }
            module.get_function(name).and_then(|function| {
                (function.results.len() <= 1
                    && function.params.iter().all(|(_, ty)| supported(ty))
                    && function.results.iter().all(supported))
                .then(|| {
                    (
                        function.params.iter().map(|(_, ty)| ty.clone()).collect(),
                        function.results.clone(),
                    )
                })
            })
        })
        .collect()
}

struct Program<'a> {
    code: Vec<u8>,
    relocations: Vec<usize>,
    names: Vec<(u32, bool)>,
    locals: HashMap<&'a str, u32>,
    signatures: &'a [Option<(Vec<T>, Vec<T>)>],
    constants: Vec<(usize, String)>,
    code_fixups: Vec<(usize, String)>,
    depth: usize,
    maximum: usize,
}
impl Program<'_> {
    fn op(&mut self, op: u8, operand: u32, inputs: usize, outputs: usize) -> Option<usize> {
        self.depth = self.depth.checked_sub(inputs)? + outputs;
        self.maximum = self.maximum.max(self.depth);
        let at = self.code.len();
        self.code.push(op);
        if matches!(op, 1..=4 | 7 | 8 | 12 | 13 | 16) {
            self.code.extend(operand.to_le_bytes());
        }
        Some(at)
    }
    fn branch(&mut self, at: usize) {
        let target = self.code.len() as u32;
        self.code[at + 1..at + 5].copy_from_slice(&target.to_le_bytes());
    }
    fn body(&mut self, body: &[W]) -> Option<()> {
        let mut index = 0;
        while index < body.len() {
            if let Some(inner) = scope_finally(&body[index..]) {
                self.body(&inner.borrow())?;
                self.body(&body[index + 3..index + 5])?;
                index += 13;
                continue;
            }
            // RegExp results are fresh objects. Rebuild the private record on
            // demand rather than retaining dead eval literals in a runtime table.
            if let [W::GlobalGet(site), pattern, W::I32Const(plen), flags, W::I32Const(flen),
                W::Call(record), W::GlobalSet(saved), W::GlobalGet(read), W::Call(create), ..] = &body[index..]
                && site.starts_with("$fs_regexp_site_") && site == saved && site == read
                && record == "$fs_regexp_literal_record" && create == "$fs_regexp_from_record"
                && let Some((pattern, pattern_relocated)) = super::creators::relocation_constant(pattern)
                && let Some((flags, flags_relocated)) = super::creators::relocation_constant(flags)
            {
                let at = self.op(15, 0, 0, 1)?;
                if pattern_relocated { self.relocations.push(at + 1); }
                if flags_relocated { self.relocations.push(at + 9); }
                self.code.extend(pattern.to_le_bytes()); self.code.extend(plen.to_le_bytes());
                self.code.extend(flags.to_le_bytes()); self.code.extend(flen.to_le_bytes());
                if pattern >= 0 { self.names.push((pattern as u32, true)); }
                if flags >= 0 { self.names.push((flags as u32, true)); }
                index += 9;
                continue;
            }
            let instruction = &body[index];
            match instruction {
                W::I32Const(value) => {
                    self.op(1, *value as u32, 0, 1)?;
                    self.names.push((
                        *value as u32,
                        super::creators::relocation_kind(body, index) == 2,
                    ));
                }
                W::GlobalGet(_)
                    if super::creators::relocation_constant(instruction)
                        .is_some_and(|(_, relocated)| relocated) =>
                {
                    let (value, _) = super::creators::relocation_constant(instruction)?;
                    let at = self.op(1, value as u32, 0, 1)?;
                    self.relocations.push(at + 1);
                    self.names.push((
                        value as u32,
                        super::creators::relocation_kind(body, index) == 2,
                    ));
                }
                W::Nop => {}
                W::GlobalGet(name) if name.starts_with("$fs_constant_number_") => {
                    let bits = u64::from_str_radix(name.strip_prefix("$fs_constant_number_")?, 16).ok()?;
                    self.op(14, 0, 0, 1)?;
                    self.code.extend(bits.to_le_bytes());
                }
                W::GlobalGet(name) if name.starts_with("$fs_constant_string_") => {
                    let at = self.op(12, 0, 0, 1)?;
                    self.constants.push((at + 1, name.to_string()));
                }
                W::GlobalGet(original) => {
                    let name = match original.as_str() {
                        "$fs_completion" => "$fs_tier0_completion",
                        "$fs_eval_scope" => "$fs_tier0_eval_scope",
                        "$fs_eval_var_scope" => "$fs_tier0_eval_var_scope",
                        "$fs_eval_this" => "$fs_tier0_eval_this",
                        "$fs_eval_new_target" => "$fs_tier0_eval_new_target",
                        name => name,
                    };
                    self.op(
                        GLOBAL
                            + GLOBALS
                                .iter()
                                .position(|candidate| *candidate == name)?
                                as u8,
                        0,
                        0,
                        1,
                    )?;
                }
                W::GlobalSet(name) => {
                    let name = if name == "$fs_completion" { "$fs_tier0_completion" } else { name.as_str() };
                    let index = GLOBALS.iter().position(|candidate| *candidate == name)?;
                    self.op(13, index as u32, 1, 0)?;
                }
                W::Block { instructions, signature, .. } if signature.params.is_empty() && signature.result.is_none() => {
                    // Branches are deliberately rejected by the recursive emitter.
                    self.body(&instructions.borrow())?;
                }
                W::F64Const(value) => {
                    self.op(14, 0, 0, 1)?;
                    self.code.extend(value.to_le_bytes());
                    // The VM stack already carries the number's boxed value.
                    // Avoid decoding/reboxing a numeric literal in the next call.
                    if matches!(body.get(index + 1), Some(W::Call(name)) if name == "$new_number") { index += 1; }
                }
                W::StructNew(name) if name == "$Number" => {}
                W::StructNew(name) if name == "$StaticString" => {
                    let call = CALLS.iter().position(|candidate| *candidate == "$new_static_string")?;
                    self.op(CALL + call as u8, 0, 2, 1)?;
                }
                W::LocalGet(name) => {
                    self.op(2, *self.locals.get(name.as_str())?, 0, 1)?;
                }
                W::LocalSet(name) => {
                    self.op(3, *self.locals.get(name.as_str())?, 1, 0)?;
                }
                W::LocalTee(name) => {
                    self.op(4, *self.locals.get(name.as_str())?, 1, 1)?;
                }
                W::RefNull(_) => {
                    self.op(5, 0, 0, 1)?;
                }
                W::Drop => {
                    self.op(6, 0, 1, 0)?;
                }
                W::RefCast(T::Ref(name, nullable)) => {
                    self.op(
                        CAST + TYPES
                            .iter()
                            .position(|candidate| *candidate == name.as_str())?
                            as u8,
                        0,
                        1,
                        1,
                    )?;
                    if *nullable == tarnik_ast::Nullable::False {
                        self.op(9, 0, 1, 1)?;
                    }
                }
                W::RefAsNonNull => {
                    self.op(9, 0, 1, 1)?;
                }
                W::RefTest(T::NullRef) => {
                    self.op(10, 0, 1, 1)?;
                }
                W::RefI31 => {
                    self.op(11, 0, 1, 1)?;
                }
                W::RefTest(T::Ref(name, tarnik_ast::Nullable::False)) => {
                    self.op(
                        TEST + TYPES
                            .iter()
                            .position(|candidate| *candidate == name.as_str())?
                            as u8,
                        0,
                        1,
                        1,
                    )?;
                }
                W::RefFunc(name) => {
                    self.signatures[CALLS
                        .iter()
                        .position(|&name| name == "$fs_tier0_recipe_function")?]
                    .as_ref()?;
                    let at = self.op(1, 0, 0, 1)?;
                    self.code_fixups
                        .push((at + 1, name.trim_start_matches('$').to_owned()));
                }
                W::Call(original) => {
                    let name = if original == "$new_function" {
                        "$fs_tier0_recipe_function"
                    } else if original == "$fs_read_method_at" {
                        "$fs_tier0_recipe_method"
                    } else {
                        original.as_str()
                    };
                    let call = CALLS.iter().position(|candidate| *candidate == name)?;
                    let (params, results) = self.signatures[call].as_ref()?;
                    self.op(CALL + call as u8, 0, params.len(), results.len())?;
                }
                W::If { then, r#else } => {
                    let jump = self.op(7, 0, 1, 0)?;
                    let start = self.depth;
                    self.body(&then.borrow())?;
                    let end = self.depth;
                    let skip = self.op(8, 0, 0, 0)?;
                    self.branch(jump);
                    self.depth = start;
                    if let Some(other) = r#else {
                        self.body(&other.borrow())?;
                    }
                    if self.depth != end {
                        return None;
                    }
                    self.branch(skip);
                }
                W::Identifier(text) if text == "local.get $parentScope" => {
                    self.op(2, *self.locals.get("$parentScope")?, 0, 1)?;
                }
                W::Identifier(text) if text == "local.get $parentScope local.set $scope" => {
                    self.op(2, *self.locals.get("$parentScope")?, 0, 1)?;
                    self.op(3, *self.locals.get("$scope")?, 1, 0)?;
                }
                _ => return None,
            }
            index += 1;
        }
        Some(())
    }
}

// The backend wraps a private class-name Scope in a finally that restores
// only this helper's local $scope. On throw the entire borrowed frame is
// discarded. Supported inner programs cannot branch/return out of the wrapper,
// so the catch/rethrow envelope has no observable action to interpret.
fn scope_finally(body: &[W]) -> Option<tarnik_ast::InstructionsListWrapped> {
    let [
        W::I32Const(0),
        W::LocalSet(kind),
        W::Block {
            instructions,
            signature,
            ..
        },
        W::LocalGet(_outer),
        W::LocalSet(scope),
        W::LocalGet(kind1),
        W::I32Const(1),
        W::I32Eq,
        W::If {
            then: returned,
            r#else: None,
        },
        W::LocalGet(kind2),
        W::I32Const(2),
        W::I32Eq,
        W::If {
            then: thrown,
            r#else: None,
        },
        ..,
    ] = body
    else {
        return None;
    };
    if scope != "$scope"
        || kind != kind1
        || kind != kind2
        || !signature.params.is_empty()
        || signature.result.is_some()
    {
        return None;
    }
    let wrapped = instructions.borrow();
    let [
        W::Try {
            try_block,
            catches,
            catch_all: None,
        },
    ] = wrapped.as_slice()
    else {
        return None;
    };
    let [(tag, caught)] = catches.as_slice() else {
        return None;
    };
    let caught = caught.borrow();
    let [W::LocalSet(value), W::I32Const(2), W::LocalSet(caught_kind)] = caught.as_slice() else {
        return None;
    };
    if tag != "$JSException"
        || caught_kind != kind
        || *returned.borrow() != [W::LocalGet(value.clone()), W::Return]
        || *thrown.borrow() != [W::LocalGet(value.clone()), W::Throw("$JSException".into())]
    {
        return None;
    }
    Some(try_block.clone())
}

pub(super) fn lower(
    module: &mut WatModule,
    patches: &mut Vec<(u32, String)>,
    creators: &[jawsm::lazy::Tier0Creator],
) -> Result<HashSet<String>> {
    if patches.is_empty() || creators.is_empty() {
        return Ok(HashSet::new());
    }
    let signatures = signatures(module);
    if let Some(path) = std::env::var_os("FERROSCRIPT_TIER_SETUP_DUMP") {
        use std::io::Write;
        let mut output = std::fs::File::create(path)?;
        for creator in creators {
            if let Some(function) = module.get_function(&creator.helper) {
                writeln!(
                    output,
                    "{} {:?} {:?}\n{:?}\n",
                    creator.helper,
                    creator.island,
                    function.locals,
                    function.body.borrow()
                )?;
            }
        }
    }
    let mut records = HashMap::new();
    let mut constants = HashMap::<String, u32>::new();
    let mut native = HashSet::new();
    let mut cells = Vec::new();
    let mut bytes = 0;
    let mut code_patches = Vec::new();
    let mut addresses: Vec<_> = patches.iter().map(|&(at, _)| at).collect();
    addresses.sort_unstable();
    let mut opcodes = HashMap::with_capacity(addresses.len());
    let mut next = 0;
    for (at, data) in &module.data {
        while let Some(&address) = addresses.get(next) {
            if address as usize <= *at || address as usize + 4 > *at + data.len() {
                break;
            }
            opcodes.insert(address, data[address as usize - *at - 1]);
            next += 1;
        }
    }
    ensure!(next == addresses.len(), "setup opcode missing");
    let eligible: HashSet<_> = patches.iter().map(|(_, name)| name.as_str()).collect();
    for creator in creators {
        // Field hooks and ordinary Functions have an externally visible code
        // ABI. This checkpoint handles only private borrowed-frame helpers.
        if creator.island == Some((jawsm::lazy::TIER0_FIELD_INITIALIZER, 0))
            || !eligible.contains(creator.helper.as_str())
            || records.contains_key(&creator.helper)
        {
            continue;
        }
        let Some(function) = module.get_function(&creator.helper) else {
            continue;
        };
        if function.params.len() != 4
            || function.params.iter().any(|(name, _)| name.is_none())
            || function.results != [T::Anyref]
            || function
                .locals
                .values()
                .any(|ty| !matches!(ty, T::Anyref | T::Ref(_, _) | T::I32))
        {
            continue;
        }
        let locals: HashMap<_, _> = function
            .params
            .iter()
            .filter_map(|(name, _)| name.as_ref())
            .chain(function.locals.keys())
            .enumerate()
            .map(|(i, name)| (name.as_str(), i as u32))
            .collect();
        let mut program = Program {
            code: vec![0; 8],
            relocations: Vec::new(),
            names: Vec::new(),
            locals,
            signatures: &signatures,
            constants: Vec::new(),
            code_fixups: Vec::new(),
            depth: 0,
            maximum: 0,
        };
        // Default primitive locals are zero, while reference locals are null.
        for (index, (_, ty)) in function.locals.iter().enumerate() {
            if *ty == T::I32 {
                program.op(1, 0, 0, 1);
                program.op(3, (4 + index) as u32, 1, 0);
            }
        }
        if program.body(&function.body.borrow()).is_none() || program.depth != 1 {
            continue;
        }
        let local_count = 4 + function.locals.len();
        // The shared register stack has the same fixed bound as fs_tier0_push.
        // Keep a helper native if its window cannot fit even an empty stack.
        if local_count + program.maximum > 65_536 {
            continue;
        }
        program.op(0, 0, 1, 0);
        program.code[..4].copy_from_slice(&(local_count as u32).to_le_bytes());
        program.code[4..8].copy_from_slice(&((local_count + program.maximum) as u32).to_le_bytes());
        let Program {
            mut code,
            mut relocations,
            names,
            constants: fixups,
            code_fixups,
            ..
        } = program;
        for (operand, name) in fixups {
            let address = if let Some(&address) = constants.get(&name) {
                address
            } else {
                let global = module
                    .globals
                    .get(name.as_str())
                    .context("setup string pool missing")?;
                let [address, W::I32Const(length), W::StructNew(ty)] = global.init.as_slice()
                else {
                    anyhow::bail!("setup string pool changed");
                };
                ensure!(
                    !global.mutable && ty == "$StaticString",
                    "setup string pool changed"
                );
                let (offset, relocated) = super::creators::relocation_constant(address)
                    .context("setup string address")?;
                let length = *length;
                let at = (module.data_offset + 3) & !3;
                if relocated {
                    module.unit_data_relocations.push((at, 0));
                }
                if module.unit_lazy_sites.is_some() {
                    module.unit_name_uses.push((offset as u32, true));
                }
                let mut data = Vec::with_capacity(12);
                data.extend(offset.to_le_bytes());
                data.extend(length.to_le_bytes());
                data.extend(0u32.to_le_bytes());
                module.data_offset = at;
                module.add_raw_data(data);
                constants.insert(name, at as u32);
                at as u32
            };
            code[operand..operand + 4].copy_from_slice(&address.to_le_bytes());
            relocations.push(operand);
        }
        let at = (module.data_offset + 3) & !3;
        ensure!(
            at.checked_add(code.len())
                .is_some_and(|end| end < i32::MAX as usize),
            "tier0 setup program overflow"
        );
        if module.unit_data_base.is_some() {
            module
                .unit_data_relocations
                .extend(relocations.into_iter().map(|offset| (at + offset, 0)));
        }
        if module.unit_lazy_sites.is_some() {
            module.unit_name_uses.extend(names);
        }
        code_patches.extend(
            code_fixups
                .into_iter()
                .map(|(offset, name)| ((at + offset) as u32, name)),
        );
        bytes += code.len();
        module.data_offset = at;
        module.add_raw_data(code);
        records.insert(creator.helper.clone(), at as u32);
    }
    if records.is_empty() {
        return Ok(HashSet::new());
    }
    // Verify every use has the private opcode ABI before removing any helper.
    for (address, helper) in patches.iter() {
        if let Some(&record) = records.get(helper) {
            let op = *opcodes.get(address).context("setup opcode missing")?;
            let replacement = match op {
                op if op == super::Op::Closure as u8 => super::Op::RecipeClosure,
                op if op == super::Op::Pattern as u8 => super::Op::RecipePattern,
                op if op == super::Op::DerivedClosure as u8 => super::Op::DerivedRecipeClosure,
                op if op == super::Op::DerivedPattern as u8 => super::Op::DerivedRecipePattern,
                _ => {
                    native.insert(helper.clone());
                    continue;
                }
            };
            cells.push((*address, record, replacement as u8));
        }
    }
    let native_addresses: HashSet<_> = patches
        .iter()
        .filter(|(_, name)| native.contains(name))
        .map(|&(at, _)| at)
        .collect();
    cells.retain(|(address, _, _)| !native_addresses.contains(address));
    let removed: HashSet<_> = records
        .keys()
        .filter(|name| !native.contains(*name))
        .cloned()
        .collect();
    patches.retain(|(_, name)| !removed.contains(name));
    cells.sort_unstable_by_key(|&(address, _, _)| address);
    let mut next = 0;
    for (at, data) in &mut module.data {
        while let Some(&(address, record, op)) = cells.get(next) {
            if address as usize <= *at || address as usize + 4 > *at + data.len() {
                break;
            }
            let offset = address as usize - *at;
            data[offset - 1] = op;
            data[offset..offset + 4].copy_from_slice(&record.to_le_bytes());
            next += 1;
        }
    }
    ensure!(next == cells.len(), "setup operand missing");
    if module.unit_data_base.is_some() {
        module
            .unit_data_relocations
            .extend(cells.iter().map(|&(address, _, _)| (address as usize, 0)));
    }
    patches.extend(code_patches);
    module.retain_defined_functions(|function| !removed.contains(function.name.as_str()));
    if !constants.is_empty() {
        // Retire pool globals that lost their last native user. Their immutable
        // value is materialized once, on demand, by the program's data cache.
        fn uses(body: &[W], live: &mut HashSet<String>) {
            for instruction in body {
                match instruction {
                W::GlobalGet(name) if name.starts_with("$fs_constant_string_") => {
                        live.insert(name.to_string());
                    }
                    W::Identifier(text) => {
                        live.extend(
                            text.split(|c: char| c.is_whitespace() || matches!(c, '(' | ')'))
                                .filter(|token| token.starts_with("$fs_constant_string_"))
                                .map(str::to_owned),
                        );
                    }
                    _ => {}
                }
                super::super::late_cleanup::for_each_list(instruction, |nested| uses(nested, live));
            }
        }
        let mut live = HashSet::new();
        for function in module.functions() {
            uses(&function.body.borrow(), &mut live);
        }
        for global in module.globals.values() {
            uses(&global.init, &mut live);
        }
        live.extend(
            module
                .exports
                .iter()
                .filter(|(_, kind, _)| kind == "global")
                .map(|(_, _, name)| name.to_string()),
        );
        module.globals.retain(|name, _| {
            !constants.contains_key(name.as_str()) || live.contains(name.as_str())
        });
    }
    if std::env::var_os("FERROSCRIPT_TIER_STATS").is_some() {
        eprintln!(
            "ferroscript-tier0-setup: {} interpreted helpers, {bytes} data bytes",
            removed.len()
        );
    }
    Ok(removed)
}

/// Translate only the known setup vocabulary. Unsupported statements keep the
/// original native body; no partially placed program survives rejection.
pub(super) fn eval_root(module: &mut WatModule) -> Result<Option<u32>> {
    let signatures = signatures(module);
    let Some(function) = module.get_function("init") else { return Ok(None) };
    if !function.params.is_empty() || !function.results.is_empty()
        || function.locals.values().any(|ty| !matches!(ty, T::Anyref | T::Ref(_, _) | T::I32)) {
        return Ok(None);
    }
    let mut program = Program {
        code: vec![0; 8], relocations: Vec::new(), names: Vec::new(),
        locals: function.locals.keys().enumerate().map(|(i, name)| (name.as_str(), (4 + i) as u32)).collect(),
        signatures: &signatures, constants: Vec::new(), code_fixups: Vec::new(), depth: 0, maximum: 0,
    };
    for (index, (_, ty)) in function.locals.iter().enumerate() {
        if *ty == T::I32 { program.op(1, 0, 0, 1); program.op(3, (4 + index) as u32, 1, 0); }
    }
    if program.body(&function.body.borrow()).is_none() || program.depth != 0
        || !program.code_fixups.is_empty() {
        return Ok(None);
    }
    let locals = 4 + function.locals.len();
    if locals + program.maximum > 65_536 { return Ok(None); }
    program.op(GLOBAL + GLOBALS.iter().position(|name| *name == "$fs_tier0_completion").unwrap() as u8, 0, 0, 1);
    program.op(0, 0, 1, 0);
    program.code[..4].copy_from_slice(&(locals as u32).to_le_bytes());
    program.code[4..8].copy_from_slice(&((locals + program.maximum) as u32).to_le_bytes());
    let Program { mut code, mut names, constants, .. } = program;
    let mut literals = HashMap::new();
    for (operand, name) in constants {
        let address = if let Some(&address) = literals.get(&name) { address } else {
            let global = module.globals.get(name.as_str()).context("eval root string pool")?;
            let [source, W::I32Const(length), W::StructNew(ty)] = global.init.as_slice() else { anyhow::bail!("eval root string changed") };
            ensure!(!global.mutable && ty == "$StaticString", "eval root string changed");
            let (source, _) = super::creators::relocation_constant(source).context("eval root string address")?;
            let mut data = Vec::with_capacity(8);
            data.extend(source.to_le_bytes()); data.extend(length.to_le_bytes());
            if source >= 0 { names.push((source as u32, true)); }
            let at = (module.data_offset + 3) & !3;
            module.data_offset = at;
            module.add_raw_data(data);
            literals.insert(name, at as u32);
            at as u32
        };
        // Root literals do not become Store-lifetime roots in the helper pool.
        code[operand - 1] = 16;
        code[operand..operand + 4].copy_from_slice(&address.to_le_bytes());
    }
    let record = (module.data_offset + 3) & !3;
    ensure!(record.checked_add(code.len()).is_some_and(|end| end < i32::MAX as usize), "eval root overflow");
    module.data_offset = record;
    module.add_raw_data(code);
    module.unit_name_uses.extend(names);
    *module.get_function_mut("init").unwrap().body.borrow_mut() = vec![
        W::i32_const(record as i32), W::call("$fs_tier0_eval_root"), W::global_set("$fs_completion"),
    ];
    Ok(Some(record as u32))
}

pub(super) fn install(module: &mut WatModule, function_tables: bool) -> Result<()> {
    if function_tables {
        // new_function's code parameter becomes i32 in table lowering. This
        // private bridge supplies exactly that lowered ABI; source-created
        // Function objects still receive their independent environment/site.
        crate::ecmascript::raw(
            module,
            "fs_tier0_recipe_function",
            &[
                ("$scope", T::r#ref("$Scope")),
                ("$code", T::I32),
                ("$env", T::Anyref),
            ],
            Some(T::r#ref("$Function")),
            &[],
            "local.get $scope local.get $code local.get $env call $new_function",
        );
    }
    module
        .reference_tables
        .insert("$fs_tier0_constants".into(), (0, u32::MAX));
    crate::ecmascript::raw(
        module,
        "fs_tier0_initialize_binding",
        &[
            ("$scope", T::r#ref("$Scope")),
            ("$key", T::I32),
            ("$value", T::Anyref),
            ("$flags", T::I32),
            ("$function_scope", T::r#ref("$Scope")),
        ],
        None,
        &[],
        "local.get $flags i32.const 4 i32.and if local.get $flags i32.const 32 i32.and i32.eqz if local.get $function_scope local.get $key local.get $value call $fs_put_binding_reference end else local.get $scope local.get $key local.get $value local.get $flags call $declare_variable end",
    );
    crate::ecmascript::raw(
        module,
        "fs_tier0_recipe_box",
        &[("$value", T::I32)],
        Some(T::Anyref),
        &[],
        "local.get $value i32.const 1073741824 i32.lt_s local.get $value i32.const -1073741824 i32.ge_s i32.and if (result anyref) local.get $value ref.i31 else local.get $value f64.convert_i32_s call $new_number end",
    );
    crate::ecmascript::raw(
        module,
        "fs_tier0_recipe_int",
        &[("$value", T::Anyref)],
        Some(T::I32),
        &[],
        "local.get $value ref.test (ref i31) if (result i32) local.get $value ref.cast (ref i31) i31.get_s else local.get $value ref.cast (ref $Number) struct.get $Number $value i32.trunc_f64_s end",
    );
    crate::ecmascript::raw(module, "fs_tier0_recipe_method",
        &[("$target", T::Anyref), ("$name", T::I32), ("$site", T::I32)], Some(T::Anyref), &[],
        "local.get $target local.get $name call $fs_get_call_property");
    let signatures = signatures(module);
    let load = |slot: &str| format!("{slot} table.get $fs_tier0_registers");
    let pop = "local.get $sp i32.const 1 i32.sub local.tee $sp table.get $fs_tier0_registers";
    let push = "local.get $sp local.get $value table.set $fs_tier0_registers local.get $sp i32.const 1 i32.add local.set $sp";
    let top = "local.get $sp i32.const 1 i32.sub";
    let mut handlers = vec![
        format!("{pop} return"),
        format!(
            "local.get $pc i32.load offset=1 call $fs_tier0_recipe_box local.set $value {push}"
        ),
        format!(
            "{} local.set $value {push}",
            load("local.get $base local.get $pc i32.load offset=1 i32.add")
        ),
        format!(
            "{pop} local.set $value local.get $base local.get $pc i32.load offset=1 i32.add local.get $value table.set $fs_tier0_registers"
        ),
        format!(
            "{top} table.get $fs_tier0_registers local.set $value local.get $base local.get $pc i32.load offset=1 i32.add local.get $value table.set $fs_tier0_registers"
        ),
        format!("ref.null any local.set $value {push}"),
        "local.get $sp i32.const 1 i32.sub local.set $sp".into(),
        format!(
            "{pop} call $fs_tier0_recipe_int i32.eqz if local.get $record local.get $pc i32.load offset=1 i32.add local.set $pc br $dispatch end"
        ),
        "local.get $record local.get $pc i32.load offset=1 i32.add local.set $pc br $dispatch"
            .into(),
    ];
    handlers.push(format!(
        "{top} {top} table.get $fs_tier0_registers ref.as_non_null table.set $fs_tier0_registers"
    ));
    handlers.push(format!("{top} table.get $fs_tier0_registers ref.is_null call $fs_tier0_recipe_box local.set $value {top} local.get $value table.set $fs_tier0_registers"));
    handlers.push(format!("{top} table.get $fs_tier0_registers call $fs_tier0_recipe_int ref.i31 local.set $value {top} local.get $value table.set $fs_tier0_registers"));
    handlers.push(format!("local.get $pc i32.load offset=1 local.tee $literal i32.load offset=8 local.tee $index i32.eqz
        if
          local.get $literal i32.load local.get $literal i32.load offset=4 call $new_static_string local.set $value
          local.get $value i32.const 1 table.grow $fs_tier0_constants local.tee $index i32.const -1 i32.eq if unreachable end
          local.get $literal local.get $index i32.const 1 i32.add i32.store offset=8
        else local.get $index i32.const 1 i32.sub table.get $fs_tier0_constants local.set $value end {push}"));
    let mut stores = String::from("local.get $pc i32.load offset=1 local.set $index ");
    for (index, name) in GLOBALS.iter().enumerate() {
        if let Some(global) = module.globals.get(*name).filter(|global| global.mutable) {
            stores.push_str(&format!("local.get $index i32.const {index} i32.eq if {pop} {} global.set {name} end ", decode(&global.ty)));
        }
    }
    handlers.push(stores);
    handlers.push(format!("local.get $pc f64.load offset=1 call $new_number local.set $value {push}"));
    handlers.push(format!("ref.null any local.get $pc i32.load offset=1 local.get $pc i32.load offset=5 local.get $pc i32.load offset=9 local.get $pc i32.load offset=13 call $fs_regexp_literal_record call $fs_regexp_from_record local.set $value {push}"));
    handlers.push(format!("local.get $pc i32.load offset=1 local.tee $literal i32.load local.get $literal i32.load offset=4 call $new_static_string local.set $value {push}"));
    handlers.resize(CALL as usize, "unreachable".into());
    for (name, signature) in CALLS.iter().zip(signatures) {
        let Some((params, results)) = signature else {
            handlers.push("unreachable".into());
            continue;
        };
        let mut code = format!(
            "local.get $sp i32.const {} i32.sub local.set $sp ",
            params.len()
        );
        for (slot, ty) in params.iter().enumerate() {
            code.push_str(&format!(
                "local.get $sp i32.const {slot} i32.add table.get $fs_tier0_registers {} ",
                decode(ty)
            ));
        }
        code.push_str(&format!("call {name} "));
        if let Some(ty) = results.first() {
            code.push_str(&format!("{} local.set $value {push}", encode(ty)));
        }
        handlers.push(code);
    }
    for name in TYPES {
        handlers.push(format!("{top} {top} table.get $fs_tier0_registers ref.cast (ref null {name}) table.set $fs_tier0_registers"));
    }
    for name in TYPES {
        handlers.push(format!("{top} table.get $fs_tier0_registers ref.test (ref {name}) call $fs_tier0_recipe_box local.set $value {top} local.get $value table.set $fs_tier0_registers"));
    }
    for name in GLOBALS {
        handlers.push(if let Some(global) = module.globals.get(*name) {
            format!(
                "global.get {name} {} local.set $value {push}",
                encode(&global.ty)
            )
        } else {
            "unreachable".into()
        });
    }
    let mut dispatch = format!(
        "local.get $pc i32.load8_u br_table {} $bad",
        (0..handlers.len())
            .map(|i| format!("$op{i}"))
            .collect::<Vec<_>>()
            .join(" ")
    );
    for (i, handler) in handlers.iter().enumerate() {
        let length = if matches!(i, 1..=4 | 7 | 8 | 12 | 13 | 16) {
            5
        } else if i == 14 { 9 } else if i == 15 { 17 } else { 1 };
        dispatch = format!(
            "block $op{i} {dispatch} end {handler} local.get $pc i32.const {length} i32.add local.set $pc br $dispatch"
        );
    }
    crate::ecmascript::raw(
        module,
        "fs_tier0_recipe_loop",
        &[("$record", T::I32), ("$base", T::I32)],
        Some(T::Anyref),
        &[
            ("$literal", T::I32),
            ("$index", T::I32),
            ("$pc", T::I32),
            ("$sp", T::I32),
            ("$value", T::Anyref),
        ],
        &format!(
            "local.get $record i32.const 8 i32.add local.set $pc local.get $base local.get $record i32.load i32.add local.set $sp block $bad loop $dispatch {dispatch} end end unreachable"
        ),
    );
    crate::ecmascript::raw(
        module,
        "fs_tier0_recipe",
        &[
            ("$scope", T::r#ref("$Scope")),
            ("$this", T::Anyref),
            ("$arguments", T::r#ref("$JSArgs")),
            ("$meta", T::Anyref),
            ("$record", T::I32),
        ],
        Some(T::Anyref),
        &[("$base", T::I32), ("$size", T::I32), ("$result", T::Anyref)],
        "",
    );
    let function = module.get_function_mut("fs_tier0_recipe").unwrap();
    function.add_instruction(W::Identifier(crate::allocator::flat_body("local.get $record i32.load offset=4 local.tee $size call $fs_tier0_push local.set $base local.get $base local.get $scope table.set $fs_tier0_registers local.get $base i32.const 1 i32.add local.get $this table.set $fs_tier0_registers local.get $base i32.const 2 i32.add local.get $arguments table.set $fs_tier0_registers local.get $base i32.const 3 i32.add local.get $meta table.set $fs_tier0_registers")));
    let cleanup = |exception: &str| {
        vec![W::Identifier(crate::allocator::flat_body(&format!(
            "local.set $result local.get $base local.get $size call $fs_tier0_pop local.get $result throw {exception}"
        )))]
    };
    function.add_instruction(W::r#try(
        vec![W::Identifier(crate::allocator::flat_body(
            "local.get $record local.get $base call $fs_tier0_recipe_loop local.set $result",
        ))],
        vec![
            ("$JSException".into(), cleanup("$JSException")),
            ("$GeneratorReturn".into(), cleanup("$GeneratorReturn")),
        ],
        None,
    ));
    function.add_instruction(W::Identifier(crate::allocator::flat_body(
        "local.get $base local.get $size call $fs_tier0_pop local.get $result",
    )));
    Ok(())
}
