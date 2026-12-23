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
    "$fs_regexp_literal_record",
    "$fs_regexp_from_record",
    "$fs_new_site",
    "$fs_new_instance",
    "$fs_new_site_defer_receiver",
    "$fs_should_defer_receiver_allocation",
    "$fs_create_constructor_metadata",
    "$constructor_result",
    "$create_object_literal",
    "$fs_define_literal_named",
    "$fs_define_literal_method_named",
    "$fs_define_literal_accessor_named",
    "$fs_define_literal_method",
    "$fs_define_literal_property",
    "$create_array",
    "$logical_not",
    "$fs_resolve_binding",
    "$fs_box_number",
    "$is_null_or_undefined",
    "$fs_create_number_array",
    "$cast_ref_to_i32_bool",
    "$ToBoolean",
    "$fs_typeof_is",
    "$div",
    "$call_function",
    "$strict_equal",
    "$fs_global_typeof",
    "$greater_than_or_equal",
    "$get_variable_for_typeof",
    "$fs_operator_in_named",
    "$fs_script_lexicals_instantiated",
    "$add",
    "$type_of",
    "$arguments_declared",
    "$fs_define_private_field",
    "$fs_brand_private_element",
    "$fs_global_resolve_binding",
    "$fs_get_binding_reference",
    "$fs_intrinsic_slice_1",
    "$fs_template_set",
    "$fs_template_finish",
    "$fs_template_realm_cache",
    "$fs_template_native_get",
    "$fs_template_native_put",
    "$fs_tier0_recipe_template_get",
    "$fs_tier0_recipe_template_put",
    "$fs_tier0_run",
    "$fs_validate_global_lexical",
    "$fs_predeclare_global_lexical",
    "$fs_tier0_deferred",
    "$fs_tier0_script_bindings",
    "$fs_create_lexical_arrow_context",
    "$fs_tier0_eval_bindings",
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
    "$NewSite",
    "$Array",
    "$AnyrefArray",
];
// Reference-valued fields only. Their original null checks and casts remain
// explicit operations in the data program.
const FIELDS: &[(&str, &str)] = &[
    ("$NewSite", "$fast"),
    ("$NewSite", "$prototype"),
    ("$NewSite", "$metadata"),
    ("$Object", "$own_prototype"),
    ("$Array", "$array"),
    ("$FunctionMetadata", "$new_target"),
];
const GLOBALS: &[&str] = &[
    "$global_scope",
    "$global_this",
    "$current_home_object",
    "$PROPERTY_WRITABLE",
    "$PROPERTY_ENUMERABLE",
    "$PROPERTY_CONFIGURABLE",
    "$global_strict_mode",
    "$fs_eval_configurable",
    "$fs_tier0_completion",
    "$fs_empty_js_args",
    "$fs_tier0_eval_scope",
    "$fs_tier0_eval_var_scope",
    "$fs_tier0_eval_this",
    "$fs_tier0_eval_new_target",
    "$global_object",
];
// 0..=21 retain the setup ABI. Eval-specific operations occupy free slots.
const STORE_GLOBAL: u8 = 22;
const REGEXP: u8 = 23;
const ROOT_STRING: u8 = 24;
const NEW_ARGS: u8 = 25;
const SET_ARGS: u8 = 26;
const I31_SIGNED: u8 = 27;
// Reserve an unused opcode, keeping every typed call/global index stable.
const MODULE_REGISTER: u8 = 28;
const CALL: u8 = 32;

fn operand_bytes(op: u8) -> usize {
    match op {
        1..=4 | 7 | 8 | 12..=14 | 19 | STORE_GLOBAL | ROOT_STRING => 4,
        15 => 8,
        REGEXP => 16,
        MODULE_REGISTER => 20,
        _ => 0,
    }
}

fn runtime_global(name: &str) -> &str {
    match name {
        "$fs_completion" => "$fs_tier0_completion",
        "$fs_eval_scope" => "$fs_tier0_eval_scope",
        "$fs_eval_var_scope" => "$fs_tier0_eval_var_scope",
        "$fs_eval_this" => "$fs_tier0_eval_this",
        "$fs_eval_new_target" => "$fs_tier0_eval_new_target",
        name => name,
    }
}
const CAST: u8 = CALL + CALLS.len() as u8;
const TEST: u8 = CAST + TYPES.len() as u8;
const GLOBAL: u8 = TEST + TYPES.len() as u8;
const FIELD_GET: u8 = GLOBAL + GLOBALS.len() as u8;
const FIELD_SET: u8 = FIELD_GET + FIELDS.len() as u8;
const _: () = assert!((FIELD_SET as usize + FIELDS.len()) <= 256);

fn cached_global(name: &str) -> bool {
    ["$fs_regexp_site_", "$fs_new_site_", "$fs_template_site_", jawsm::CLASS_SELF_PREFIX].iter().any(|prefix| name.starts_with(prefix))
}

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
            // Final cleanup installs these helpers after the recipe runtime.
            match *name {
                "$fs_new_function_at" => return module.get_function_exact("fs_tier0_recipe_function")
                    .map(|_| (vec![T::r#ref("$Scope"), T::I32, T::I32, T::I32], vec![T::Anyref])),
                name if name.starts_with("$fs_call_scalar") && name.len() == "$fs_call_scalar0".len() => {
                    let arity = name.as_bytes().last()? - b'0';
                    return module.get_function_exact("fs_call_scalar").map(|_| (vec![T::Anyref; 2 + arity as usize], vec![T::Anyref]));
                }
                _ => {}
            }
            module.get_function_exact(name).and_then(|function| {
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

type Calls = HashMap<&'static str, u8, foldhash::fast::RandomState>;

struct Program<'a> {
    code: Vec<u8>,
    relocations: Vec<usize>,
    namespaces: Vec<usize>,
    names: Vec<(u32, bool)>,
    locals: foldhash::HashMap<&'a str, u32>,
    signatures: &'a [Option<(Vec<T>, Vec<T>)>],
    calls: &'a Calls,
    constants: Vec<(usize, String)>,
    literals: Vec<(usize, i32, i32, bool)>,
    numbers: Vec<(usize, u64)>,
    code_fixups: Vec<(usize, String)>,
    cache_fixups: Vec<(usize, String)>,
    module: &'a WatModule,
    script: bool,
    eval: bool,
    cached_sites: bool,
    depth: usize,
    maximum: usize,
}
impl Program<'_> {
    fn op(&mut self, op: u8, operand: u32, inputs: usize, outputs: usize) -> Option<usize> {
        self.depth = self.depth.checked_sub(inputs)? + outputs;
        self.maximum = self.maximum.max(self.depth);
        let at = self.code.len();
        self.code.push(op);
        if operand_bytes(op) == 4 {
            self.code.extend(operand.to_le_bytes());
        }
        Some(at)
    }
    fn branch(&mut self, at: usize) {
        let target = self.code.len() as u32;
        self.code[at + 1..at + 5].copy_from_slice(&target.to_le_bytes());
    }
    fn number(&mut self, value: f64) -> Option<()> {
        if self.eval {
            self.op(15, 0, 0, 1)?;
            self.code.extend(value.to_le_bytes());
            return Some(());
        }
        let at = self.op(19, 0, 0, 1)?;
        self.numbers.push((at + 1, value.to_bits()));
        Some(())
    }
    fn body(&mut self, body: &[W]) -> Option<()> {
        let mut index = 0;
        while index < body.len() {
            if let [W::Call(marker), W::If { r#else, .. }, ..] = &body[index..]
                && marker == "$fs_template_native_cache" {
                if let Some(map) = r#else { self.body(&map.borrow())?; }
                index += 2;
                continue;
            }
            if matches!(&body[index..], [W::RefFunc(_), W::Drop, ..]) {
                // Compiler capture edges have served their purpose once
                // binding analysis completes; no function value escapes.
                index += 2;
                continue;
            }
            if let [W::GlobalGet(name), W::I64Const(0), W::I64Ne, ..] = &body[index..]
                && name == "$fs_global_lexical_filter"
            {
                self.op(20, 0, 0, 1)?;
                index += 3;
                continue;
            }
            if let [address, W::I32Const(length), W::Call(name), ..] = &body[index..]
                && name == "$new_static_string"
                && let Some((address, relocated)) = super::creators::relocation_constant(address)
            {
                let at = self.op(12, 0, 0, 1)?;
                self.literals.push((at + 1, address, *length, relocated));
                self.names.push((address as u32, true));
                index += 3;
                continue;
            }
            if let Some((inner, cleanup_end)) = scope_finally(&body[index..]) {
                self.body(&inner.borrow())?;
                self.body(&body[index + 3..index + cleanup_end])?;
                index += cleanup_end + 8;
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
                let at = self.op(REGEXP, 0, 0, 1)?;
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
                W::GlobalGet(name) if name == "$fs_tier0_template_namespace" => {
                    let global = self.module.globals.get(name.as_str())?;
                    if global.mutable || global.ty != T::I32 || global.init != [W::I32Const(0)] { return None; }
                    let at = self.op(1, 0, 0, 1)?;
                    self.namespaces.push(at + 1);
                }
                W::I64Const(value) => {
                    self.op(1, *value as u32, 0, 1)?;
                    self.op(1, (*value as u64 >> 32) as u32, 0, 1)?;
                }
                W::Nop => {}
                W::GlobalGet(name) if name.starts_with("$fs_constant_string_") => {
                    let at = self.op(12, 0, 0, 1)?;
                    self.constants.push((at + 1, name.to_string()));
                }
                W::GlobalGet(name) if name.starts_with("$fs_constant_number_") => {
                    let global = self.module.globals.get(name.as_str())?;
                    let [W::F64Const(value), W::StructNew(ty)] = global.init.as_slice() else { return None; };
                    if global.mutable || ty != "$Number" { return None; }
                    self.number(*value)?;
                }
                W::GlobalGet(name) | W::GlobalSet(name) if self.cached_sites && cached_global(name) => {
                    let global = self.module.globals.get(name.as_str())?;
                    if !global.mutable || !matches!(global.init.as_slice(), [W::RefNull(_)]) { return None; }
                    let get = matches!(instruction, W::GlobalGet(_));
                    let at = self.op(if get { 13 } else { 14 }, 0, usize::from(!get), usize::from(get))?;
                    self.cache_fixups.push((at + 1, name.to_string()));
                }
                W::GlobalGet(name) | W::GlobalSet(name) if self.script && name == "$fs_completion" => {
                    let get = matches!(instruction, W::GlobalGet(_));
                    self.op(if get { 2 } else { 3 }, 3, usize::from(!get), usize::from(get))?;
                }
                W::GlobalSet(name) if name == "$global_strict_mode" => { self.op(21, 0, 1, 0)?; }
                W::GlobalGet(name) => {
                    let name = runtime_global(name);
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
                    let name = runtime_global(name);
                    let index = GLOBALS.iter().position(|candidate| *candidate == name)?;
                    self.op(STORE_GLOBAL, index as u32, 1, 0)?;
                }
                W::Block { instructions, signature, .. } if signature.params.is_empty() && signature.result.is_none() => {
                    // Branches are deliberately rejected by the recursive emitter.
                    self.body(&instructions.borrow())?;
                }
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
                W::F64Const(value) => {
                    self.number(*value)?;
                    if matches!(body.get(index + 1), Some(W::Call(name)) if matches!(name.as_str(), "$new_number" | "$fs_box_number")) { index += 1; }
                }
                W::I32Eqz => { self.op(16, 0, 1, 1)?; }
                W::RefEq => { self.op(17, 0, 2, 1)?; }
                W::StructGet(ty, field) | W::StructSet(ty, field) => {
                    let get = matches!(instruction, W::StructGet(_, _));
                    if !get && (ty != "$Object" || field != "$own_prototype") { return None; }
                    let index = FIELDS.iter().position(|(t, f)| *t == ty.as_str() && *f == field.as_str())?;
                    self.op(if get { FIELD_GET } else { FIELD_SET } + index as u8, 0, if get { 1 } else { 2 }, usize::from(get))?;
                }
                W::ArraySet(ty) if ty == "$AnyrefArray" => { self.op(18, 0, 3, 0)?; }
                W::ArrayNew(ty) if ty == "$JSArgs" => { self.op(NEW_ARGS, 0, 2, 1)?; }
                W::ArraySet(ty) if ty == "$JSArgs" => { self.op(SET_ARGS, 0, 3, 0)?; }
                W::I31GetS => { self.op(I31_SIGNED, 0, 1, 1)?; }
                // The register representation already boxes f64 operands.
                W::StructNew(ty) if ty == "$Number" => { self.depth.checked_sub(1)?; }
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
                    self.signatures[*self.calls.get("$fs_tier0_recipe_function")? as usize].as_ref()?;
                    let at = self.op(1, 0, 0, 1)?;
                    self.code_fixups
                        .push((at + 1, name.trim_start_matches('$').to_owned()));
                }
                W::Call(name) if name == "$arguments_declared" => {}
                W::Call(original) => {
                    let name = match original.as_str() {
                        "$new_function" => "$fs_tier0_recipe_function",
                        "$fs_read_method_at" => "$fs_tier0_recipe_method",
                        "$fs_tier0_template_get" => "$fs_tier0_recipe_template_get",
                        "$fs_tier0_template_put" => "$fs_tier0_recipe_template_put",
                        other => other,
                    };
                    let call = *self.calls.get(name)?;
                    let (params, results) = self.signatures[call as usize].as_ref()?;
                    self.op(CALL + call, 0, params.len(), results.len())?;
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
                W::Identifier(text) if matches!(text.as_str(), "local.get $parentScope local.set $scope" | "local.get $parentScope local.set $scope \n") => {
                    self.op(2, *self.locals.get("$parentScope")?, 0, 1)?;
                    self.op(3, *self.locals.get("$scope")?, 1, 0)?;
                }
                W::Identifier(text) if text == "local.get $arguments drop" => {}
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
fn scope_finally(body: &[W]) -> Option<(tarnik_ast::InstructionsListWrapped, usize)> {
    let [
        W::I32Const(0),
        W::LocalSet(kind),
        W::Block {
            instructions,
            signature,
            ..
        },
        W::LocalGet(outer),
        ..,
    ] = body else { return None; };
    // Oxc stores a nullable saved Scope, restores it with a checked cast and
    // clears the local after use. Keep that cleanup in the data program too.
    let cleanup_end = match &body[4..] {
        [W::LocalSet(scope), ..] if scope == "$scope" => 5,
        [W::RefCast(T::Ref(ty, tarnik_ast::Nullable::False)), W::LocalSet(scope),
            W::RefNull(T::Ref(null, tarnik_ast::Nullable::True)), W::LocalSet(saved), ..]
            if ty == "$Scope" && scope == "$scope" && null == "$Scope" && saved == outer => 8,
        _ => return None,
    };
    let [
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
    ] = &body[cleanup_end..]
    else {
        return None;
    };
    if kind != kind1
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
    Some((try_block.clone(), cleanup_end))
}

pub(super) fn lower(
    module: &mut WatModule,
    patches: &mut Vec<(u32, String)>,
    creators: &[jawsm::lazy::Tier0Creator],
    script_roots: bool,
) -> Result<HashSet<String>> {
    let signatures = signatures(module);
    let calls: Calls = CALLS.iter().enumerate().map(|(index, &name)| (name, index as u8)).collect();
    if let Some(path) = std::env::var_os("OFFSCRIPT_TIER_SETUP_DUMP") {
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
        for name in crate::backend::top_level(module) {
            if let Some(function) = module.get_function(&name) {
                writeln!(output, "root {name} {:?}\n{:?}\n", function.locals, function.body.borrow())?;
            }
        }
        for function in module.functions() {
            if function.name.starts_with("function-") {
                writeln!(output, "native {} {:?} {:?}\n{:?}\n", function.name, function.params, function.locals, function.body.borrow())?;
            }
        }
    }
    let mut records = HashMap::new();
    let mut constants = HashMap::<String, u32>::new();
    let mut caches = HashMap::<String, u32>::new();
    let mut numbers = HashMap::<u64, u32>::new();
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
    let mut eligible: HashSet<_> = patches.iter().map(|(_, name)| name.as_str()).collect();
    let roots = crate::backend::top_level(module);
    fn observes_completion(body: &[W]) -> bool {
        body.iter().any(|instruction| {
            let direct = match instruction {
                W::GlobalGet(name) | W::GlobalSet(name) => name == "$fs_completion",
                W::Identifier(text) => text.split(|c: char| c.is_whitespace() || matches!(c, '(' | ')')).any(|word| word == "$fs_completion"),
                _ => false,
            };
            let mut nested = false;
            super::super::late_cleanup::for_each_list(instruction, |body| nested |= observes_completion(body));
            direct || nested
        })
    }
    // Completion is private to init and its generated entry, which saves and
    // restores it on recursive evaluation. Keep the native root if another
    // body/export could observe intermediate values of the unit global.
    let private_completion = !module.exports.iter().any(|(_, kind, name)| kind == "global" && name == "$fs_completion")
        && !module.functions().iter().any(|function| !roots.iter().any(|root| root == function.name.as_str()) && observes_completion(&function.body.borrow()));
    let mut entries: Vec<_> = creators.iter().map(|creator| (creator.helper.as_str(), false)).collect();
    for name in &roots {
        if !script_roots || !private_completion { continue; }
        eligible.insert(name);
        entries.push((name.as_str(), true));
    }
    let mut scripts = HashMap::new();
    let fields: HashSet<_> = creators.iter().filter(|creator| creator.island == Some((jawsm::lazy::TIER0_FIELD_INITIALIZER, 0))).map(|creator| creator.helper.as_str()).collect();
    for (helper, script) in entries {
        // Helpers retain their four borrowed frame arguments. Script roots
        // use a generated entry; field hooks use their tagged header cell.
        if !eligible.contains(helper) || records.contains_key(helper)
        {
            continue;
        }
        let Some(function) = module.get_function(helper) else {
            continue;
        };
        if (!script && (function.params.len() != 4 || function.results != [T::Anyref]))
            || (script && (!function.params.is_empty() || !function.results.is_empty()))
            || function.params.iter().any(|(name, _)| name.is_none())
            || function
                .locals
                .values()
                .any(|ty| !matches!(ty, T::Anyref | T::Ref(_, _) | T::I32))
        {
            continue;
        }
        let locals: foldhash::HashMap<_, _> = function
            .params
            .iter()
            .filter_map(|(name, _)| name.as_ref())
            .chain(function.locals.keys())
            .enumerate()
            .map(|(i, name)| (name.as_str(), (i + if script { 4 } else { 0 }) as u32))
            .collect();
        let mut program = Program {
            code: vec![0; 8],
            relocations: Vec::new(),
            namespaces: Vec::new(),
            names: Vec::new(),
            locals,
            signatures: &signatures,
            calls: &calls,
            constants: Vec::new(),
            literals: Vec::new(),
            numbers: Vec::new(),
            code_fixups: Vec::new(),
            cache_fixups: Vec::new(),
            module,
            script,
            eval: false,
            // Eval/Function groups must release constructor caches with their
            // native instance. The release pass clears native NewSite globals,
            // but cannot clear cells in the Store-wide recipe constant table.
            // Keep such helpers native until that table has group ownership.
            cached_sites: script_roots,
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
        if program.body(&function.body.borrow()).is_none() || program.depth != usize::from(!script) {
            continue;
        }
        if script {
            if module.globals.contains_key("$fs_completion") { program.op(2, 3, 0, 1); }
            else { program.op(5, 0, 0, 1); }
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
            namespaces,
            names,
            constants: fixups,
            literals,
            numbers: numeric_fixups,
            code_fixups,
            cache_fixups,
            ..
        } = program;
        for (operand, bits) in numeric_fixups {
            let address = if let Some(&address) = numbers.get(&bits) { address } else {
                let at = (module.data_offset + 3) & !3;
                let mut data = Vec::with_capacity(12);
                data.extend(bits.to_le_bytes());
                data.extend(0u32.to_le_bytes());
                module.data_offset = at;
                module.add_raw_data(data);
                numbers.insert(bits, at as u32);
                at as u32
            };
            code[operand..operand + 4].copy_from_slice(&address.to_le_bytes());
            relocations.push(operand);
        }
        for (operand, offset, length, relocated) in literals {
            // Pool by the immutable source range, shared with late pool
            // globals when any helper needs the general native passes.
            let name = format!("$fs_constant_string_{offset}_{length}");
            let address = if let Some(&address) = constants.get(&name) { address } else {
                let at = (module.data_offset + 3) & !3;
                if relocated { module.unit_data_relocations.push((at, 0)); }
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
        for (operand, name) in cache_fixups {
            let address = if let Some(&address) = caches.get(&name) { address } else {
                let at = (module.data_offset + 3) & !3;
                module.data_offset = at;
                module.add_raw_data(vec![0; 4]);
                caches.insert(name, at as u32);
                at as u32
            };
            code[operand..operand + 4].copy_from_slice(&address.to_le_bytes());
            relocations.push(operand);
        }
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
        module.unit_data_relocations.extend(namespaces.into_iter().map(|offset| (at + offset, 2)));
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
        if script { scripts.insert(helper.to_owned(), at as u32); }
        else { records.insert(helper.to_owned(), at as u32); }
    }
    if records.is_empty() && scripts.is_empty() {
        return Ok(HashSet::new());
    }
    // Verify every use has the private opcode ABI before removing any helper.
    for (address, helper) in patches.iter() {
        if let Some(&record) = records.get(helper) {
            if fields.contains(helper.as_str()) {
                cells.push((*address, record | 0x8000_0000, None));
                continue;
            }
            let op = *opcodes.get(address).context("setup opcode missing")?;
            let replacement = match op {
                op if op == super::Op::Closure.primary() => super::Op::RecipeClosure,
                op if op == super::Op::Pattern.primary() => super::Op::RecipePattern,
                op if op == super::Op::DerivedClosure.primary() => super::Op::DerivedRecipeClosure,
                op if op == super::Op::DerivedPattern.primary() => super::Op::DerivedRecipePattern,
                _ => {
                    native.insert(helper.clone());
                    continue;
                }
            };
            cells.push((*address, record, Some(replacement.primary())));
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
            if let Some(op) = op { data[offset - 1] = op; }
            data[offset..offset + 4].copy_from_slice(&record.to_le_bytes());
            next += 1;
        }
    }
    ensure!(next == cells.len(), "setup operand missing");
    if module.unit_data_base.is_some() {
        module
            .unit_data_relocations
            .extend(cells.iter().map(|&(address, _, opcode)| (address as usize, if opcode.is_none() { 0x8000_0000 } else { 0 })));
    }
    patches.extend(code_patches);
    if removed.iter().any(|name| fields.contains(name.as_str())) {
        fn remove_edges(body: &mut Vec<W>, fields: &HashSet<&str>) {
            let mut read = 0;
            let mut write = 0;
            while read < body.len() {
                if matches!(&body[read..], [W::RefFunc(name), W::Drop, ..] if fields.contains(name.trim_start_matches('$'))) {
                    read += 2;
                    continue;
                }
                super::super::late_cleanup::for_each_list(&body[read], |nested| remove_edges(nested, fields));
                if write != read { body.swap(write, read); }
                read += 1;
                write += 1;
            }
            body.truncate(write);
        }
        let retired: HashSet<_> = removed.iter().filter(|name| fields.contains(name.as_str())).map(String::as_str).collect();
        for function in module.functions_mut() { remove_edges(&mut function.body.borrow_mut(), &retired); }
    }
    module.retain_defined_functions(|function| !removed.contains(function.name.as_str()));
    for (name, address) in &scripts {
        let completion = module.globals.contains_key("$fs_completion");
        let address = module.data_address(*address as i32);
        let function = module.get_function_mut(name).context("setup script disappeared")?;
        function.locals.clear();
        function.set_body(vec![W::global_get("$global_scope"), W::ref_cast(T::r#ref("$Scope")),
            W::global_get("$global_this"), W::global_get("$fs_empty_js_args"),
            if completion { W::global_get("$fs_completion") } else { W::ref_null_any() },
            address, W::call("$fs_tier0_recipe"),
            if completion { W::global_set("$fs_completion") } else { W::Drop }]);
    }
    if !caches.is_empty() {
        // A cache can also occur in a helper that retained native code. Give
        // every remaining use the same cell rather than duplicating its state.
        fn rewrite(module: &WatModule, body: &tarnik_ast::InstructionsListWrapped, caches: &HashMap<String, W>) {
            tarnik_ast::rewrite::rewrite_list(module, body, &mut |rewriter, instruction| {
                let (name, get) = match &instruction {
                    W::GlobalGet(name) => (name, true),
                    W::GlobalSet(name) => (name, false),
                    _ => {
                        for nested in tarnik_ast::rewrite::nested_lists(&instruction) { rewrite(module, &nested, caches); }
                        return Some(instruction);
                    }
                };
                let Some(address) = caches.get(name.as_str()) else { return Some(instruction); };
                let global = &module.globals[name.as_str()];
                // Setter accepts value then address, preserving stack order.
                let mut code = vec![address.clone(), W::call(if get { "$fs_tier0_cache_get" } else { "$fs_tier0_cache_set" })];
                if get && global.ty != T::Anyref { code.push(W::ref_cast(global.ty.clone())); }
                rewriter.extend(code);
                None
            });
        }
        let addresses: HashMap<_, _> = caches.iter().map(|(name, &at)| (name.clone(), module.data_address(at as i32))).collect();
        for function in module.functions() { rewrite(module, &function.body, &addresses); }
        module.globals.retain(|name, _| !caches.contains_key(name.as_str()));
    }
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
    if std::env::var_os("OFFSCRIPT_TIER_STATS").is_some() {
        eprintln!(
            "offscript-tier0-setup: {} interpreted helpers, {} script roots, {bytes} data bytes",
            removed.len(), scripts.len()
        );
    }
    Ok(removed)
}

/// Translate only the known setup vocabulary. Unsupported statements keep the
/// original native body; no partially placed program survives rejection.
pub(super) fn eval_root(module: &mut WatModule) -> Result<Option<u32>> {
    let signatures = signatures(module);
    let calls: Calls = CALLS.iter().enumerate().map(|(index, &name)| (name, index as u8)).collect();
    let Some(function) = module.get_function("init") else { return Ok(None) };
    if !function.params.is_empty() || !function.results.is_empty()
        || function.locals.values().any(|ty| !matches!(ty, T::Anyref | T::Ref(_, _) | T::I32)) {
        return Ok(None);
    }
    let mut program = Program {
        code: vec![0; 8], relocations: Vec::new(), namespaces: Vec::new(), names: Vec::new(),
        locals: function.locals.keys().enumerate().map(|(i, name)| (name.as_str(), (4 + i) as u32)).collect(),
        signatures: &signatures, calls: &calls, constants: Vec::new(), literals: Vec::new(), numbers: Vec::new(),
        code_fixups: Vec::new(), cache_fixups: Vec::new(), module, script: false, eval: true, cached_sites: false, depth: 0, maximum: 0,
    };
    for (index, (_, ty)) in function.locals.iter().enumerate() {
        if *ty == T::I32 { program.op(1, 0, 0, 1); program.op(3, (4 + index) as u32, 1, 0); }
    }
    if program.body(&function.body.borrow()).is_none() || program.depth != 0
        || !program.code_fixups.is_empty() || !program.namespaces.is_empty() {
        return Ok(None);
    }
    let locals = 4 + function.locals.len();
    if locals + program.maximum > 65_536 { return Ok(None); }
    program.op(GLOBAL + GLOBALS.iter().position(|name| *name == "$fs_tier0_completion").unwrap() as u8, 0, 0, 1);
    program.op(0, 0, 1, 0);
    program.code[..4].copy_from_slice(&(locals as u32).to_le_bytes());
    program.code[4..8].copy_from_slice(&((locals + program.maximum) as u32).to_le_bytes());
    let Program { mut code, mut names, constants, literals: literal_fixups, .. } = program;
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
        code[operand - 1] = ROOT_STRING;
        code[operand..operand + 4].copy_from_slice(&address.to_le_bytes());
    }
    for (operand, source, length, _) in literal_fixups {
        let at = (module.data_offset + 3) & !3;
        module.data_offset = at;
        let mut data = Vec::with_capacity(8);
        data.extend(source.to_le_bytes()); data.extend(length.to_le_bytes());
        module.add_raw_data(data);
        code[operand - 1] = ROOT_STRING;
        code[operand..operand + 4].copy_from_slice(&(at as u32).to_le_bytes());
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

/// Bulk equivalent of the direct root's four declaration passes. Complete
/// validation still precedes every environment/global mutation.
///
/// `fs_tier0_eval_bindings` is the same for sloppy indirect eval code without
/// lexical declarations (`direct::emit_showing`): after validation, the var
/// and function declarations are made while `$fs_eval_configurable` is set, so
/// they are EvalDeclarationInstantiation's deletable global bindings; the flag
/// is cleared before any eval code runs.
fn install_script_bindings(module: &mut WatModule) {
    for (name, configurable, cleared) in [
        ("fs_tier0_script_bindings", "", ""),
        ("fs_tier0_eval_bindings", "i32.const 1 global.set $fs_eval_configurable", "i32.const 0 global.set $fs_eval_configurable"),
    ] {
        crate::ecmascript::raw(module, name,
        &[("$scope", T::r#ref("$Scope")), ("$base", T::I32)], None,
        &[("$at", T::I32), ("$bindings", T::I32), ("$functions", T::I32)],
        &format!("local.get $base i32.const 8 i32.add local.tee $at
         local.get $base i32.load i32.const 3 i32.shl i32.add local.tee $bindings
         local.get $base i32.load offset=4 i32.const 2 i32.shl i32.add local.set $functions
         block $validated_bindings loop $validate_binding
           local.get $at local.get $bindings i32.ge_u br_if $validated_bindings
           local.get $at i32.load offset=4 i32.const 3 i32.and
           if local.get $scope local.get $at i32.load call $fs_validate_global_lexical
           else local.get $scope local.get $at i32.load call $fs_validate_global_var end
           local.get $at i32.const 8 i32.add local.set $at br $validate_binding
         end end
         block $validated_functions loop $validate_function
           local.get $at local.get $functions i32.ge_u br_if $validated_functions
           local.get $at i32.load call $fs_validate_global_function
           local.get $at i32.const 4 i32.add local.set $at br $validate_function
         end end
         {configurable}
         local.get $base i32.const 8 i32.add local.set $at
         block $declared_bindings loop $declare_binding
           local.get $at local.get $bindings i32.ge_u br_if $declared_bindings
           local.get $at i32.load offset=4 i32.const 3 i32.and
           if
             local.get $scope local.get $at i32.load local.get $at i32.load offset=4 call $fs_predeclare_global_lexical
           else
             local.get $scope local.get $at i32.load ref.null any i32.const 4 call $declare_variable
           end
           local.get $at i32.const 8 i32.add local.set $at br $declare_binding
         end end
         block $declared_functions loop $declare_function
           local.get $at local.get $functions i32.ge_u br_if $declared_functions
           local.get $scope local.get $at i32.load ref.null any i32.const 16 call $declare_variable
           local.get $at i32.const 4 i32.add local.set $at br $declare_function
         end end
         {cleared}
         call $fs_script_lexicals_instantiated"));
    }
}

/// One shared implementation for the strict module generator passed to
/// __es.module_register. Its private receiver holds the relocated bytecode
/// address. The module itself always observes undefined as its receiver.
fn install_module_entry(module: &mut WatModule) {
    crate::ecmascript::raw(module, "fs_tier0_module_entry",
        &[("$scope", T::r#ref("$Scope")), ("$this", T::Anyref), ("$arguments", T::r#ref("$JSArgs")), ("$meta", T::Anyref)],
        Some(T::Anyref), &[],
        "local.get $this call $fs_tier0_recipe_int local.get $scope ref.null any
         local.get $arguments i32.const -1 ref.null any call $fs_tier0_run");
    crate::ecmascript::raw(module, "fs_tier0_module_register",
        &[("$pc", T::I32)], Some(T::Anyref), &[("$receiver", T::Anyref)],
        "global.get $global_scope ref.as_non_null local.get $pc i32.load offset=5 call $get_variable
         local.tee $receiver local.get $pc i32.load offset=9 call $fs_get_call_property
         local.get $receiver local.get $pc i32.load offset=13 local.get $pc i32.load offset=17 call $new_static_string");
    // Keep ref.func structured for the shared runtime's table lowering.
    module.get_function_mut("fs_tier0_module_register").unwrap().add_instructions(vec![
        W::global_get("$global_scope"), W::ref_cast(T::r#ref("$Scope")), W::ref_func("$fs_tier0_module_entry"),
        W::Identifier(crate::allocator::flat_body("local.get $pc i32.load offset=1 call $fs_tier0_recipe_box")),
        W::call("$new_function"), W::i32_const(1), W::call("$fs_function_with_strict"),
        W::i32_const(0), W::call("$fs_function_with_length"), W::call("$fs_generator_function"),
        W::call("$create_arguments_2"), W::ref_null_any(), W::call("$call_function"),
    ]);
}

pub(super) fn install(module: &mut WatModule, function_tables: bool) -> Result<()> {
    install_script_bindings(module);
    install_module_entry(module);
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
    crate::ecmascript::raw(module, "fs_tier0_cache_get", &[("$cell", T::I32)], Some(T::Anyref), &[("$index", T::I32)],
        "local.get $cell i32.load local.tee $index i32.eqz if (result anyref) ref.null any else local.get $index i32.const 1 i32.sub table.get $fs_tier0_constants end");
    crate::ecmascript::raw(module, "fs_tier0_cache_set", &[("$value", T::Anyref), ("$cell", T::I32)], None, &[("$index", T::I32)],
        "local.get $cell i32.load local.tee $index i32.eqz
         if
           local.get $value i32.const 1 table.grow $fs_tier0_constants local.tee $index i32.const -1 i32.eq if unreachable end
           local.get $cell local.get $index i32.const 1 i32.add i32.store
         else local.get $index i32.const 1 i32.sub local.get $value table.set $fs_tier0_constants end");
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
    crate::ecmascript::raw(module, "fs_tier0_recipe_template_get",
        &[("$base", T::I32), ("$low", T::I32), ("$high", T::I32)], Some(T::Anyref), &[],
        "local.get $base local.get $low i64.extend_i32_u local.get $high i64.extend_i32_u i64.const 32 i64.shl i64.or call $fs_tier0_template_get");
    crate::ecmascript::raw(module, "fs_tier0_recipe_template_put",
        &[("$base", T::I32), ("$low", T::I32), ("$high", T::I32), ("$value", T::Anyref)], None, &[],
        "local.get $base local.get $low i64.extend_i32_u local.get $high i64.extend_i32_u i64.const 32 i64.shl i64.or local.get $value call $fs_tier0_template_put");
    crate::ecmascript::raw(module, "fs_tier0_recipe_method",
        &[("$target", T::Anyref), ("$name", T::I32), ("$site", T::I32)], Some(T::Anyref), &[],
        "local.get $target local.get $name call $fs_get_call_property");
    super::direct_eval::install(module);
    install_loop(module);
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
    function.add_instruction(W::Identifier(crate::allocator::flat_body("local.get $record i32.load offset=4 local.tee $size i32.const 0 local.get $record call $fs_tier0_push local.set $base local.get $base local.get $scope table.set $fs_tier0_registers local.get $base i32.const 1 i32.add local.get $this table.set $fs_tier0_registers local.get $base i32.const 2 i32.add local.get $arguments table.set $fs_tier0_registers local.get $base i32.const 3 i32.add local.get $meta table.set $fs_tier0_registers")));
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
    // The recipe's private register window owns completion across reentry.
    crate::ecmascript::raw(module, "fs_tier0_script_record", &[("$record", T::I32)], Some(T::Anyref),
        &[("$strict", T::I32), ("$result", T::Anyref)], "");
    let entry = module.get_function_mut("fs_tier0_script_record").unwrap();
    entry.add_instruction(W::Identifier(crate::allocator::flat_body("global.get $global_strict_mode local.set $strict")));
    entry.add_instruction(W::r#try(
        vec![W::Identifier(crate::allocator::flat_body("global.get $global_scope ref.cast (ref $Scope) global.get $global_this global.get $fs_empty_js_args ref.null any local.get $record call $fs_tier0_recipe local.set $result"))],
        vec![("$JSException".into(), vec![W::Identifier(crate::allocator::flat_body("local.set $result i32.const 0 global.set $fs_eval_configurable local.get $result throw $JSException"))])], None));
    entry.add_instruction(W::Identifier(crate::allocator::flat_body("local.get $strict global.set $global_strict_mode i32.const 0 global.set $fs_eval_configurable local.get $result")));
    Ok(())
}

fn install_loop(module: &mut WatModule) {
    if !tarnik_ast::keep_body("fs_tier0_recipe_loop") {
    crate::ecmascript::raw(
        module,
        "fs_tier0_recipe_loop",
        &[("$record", T::I32), ("$base", T::I32)],
        Some(T::Anyref),
        &[], "",
    );
        return;
    }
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
    handlers.push(format!("local.get $pc i32.load offset=1 call $fs_tier0_cache_get local.set $value {push}"));
    handlers.push(format!("{pop} local.get $pc i32.load offset=1 call $fs_tier0_cache_set"));
    handlers.push(format!("local.get $pc f64.load offset=1 call $new_number local.set $value {push}"));
    handlers.push(format!("{top} {top} table.get $fs_tier0_registers call $fs_tier0_recipe_int i32.eqz call $fs_tier0_recipe_box table.set $fs_tier0_registers"));
    handlers.push(format!("{pop} local.set $value {top} {top} table.get $fs_tier0_registers ref.cast (ref null eq) local.get $value ref.cast (ref null eq) ref.eq call $fs_tier0_recipe_box table.set $fs_tier0_registers"));
    handlers.push(format!("local.get $sp i32.const 3 i32.sub local.tee $sp table.get $fs_tier0_registers ref.cast (ref $AnyrefArray) local.get $sp i32.const 1 i32.add table.get $fs_tier0_registers call $fs_tier0_recipe_int local.get $sp i32.const 2 i32.add table.get $fs_tier0_registers array.set $AnyrefArray"));
    handlers.push(format!("local.get $pc i32.load offset=1 local.tee $literal i32.load offset=8 local.tee $index i32.eqz
        if
          local.get $literal f64.load call $new_number local.set $value
          local.get $value i32.const 1 table.grow $fs_tier0_constants local.tee $index i32.const -1 i32.eq if unreachable end
          local.get $literal local.get $index i32.const 1 i32.add i32.store offset=8
        else local.get $index i32.const 1 i32.sub table.get $fs_tier0_constants local.set $value end {push}"));
    handlers.push(format!("global.get $fs_global_lexical_filter i64.const 0 i64.ne call $fs_tier0_recipe_box local.set $value {push}"));
    handlers.push(format!("{pop} call $fs_tier0_recipe_int global.set $global_strict_mode"));
    assert_eq!(handlers.len(), STORE_GLOBAL as usize);
    let mut stores = String::from("local.get $pc i32.load offset=1 local.set $index ");
    for (index, name) in GLOBALS.iter().enumerate() {
        if let Some(global) = module.globals.get(*name).filter(|global| global.mutable) {
            stores.push_str(&format!("local.get $index i32.const {index} i32.eq if {pop} {} global.set {name} end ", decode(&global.ty)));
        }
    }
    handlers.push(stores);
    assert_eq!(handlers.len(), REGEXP as usize);
    handlers.push(format!("ref.null any local.get $pc i32.load offset=1 local.get $pc i32.load offset=5 local.get $pc i32.load offset=9 local.get $pc i32.load offset=13 call $fs_regexp_literal_record call $fs_regexp_from_record local.set $value {push}"));
    assert_eq!(handlers.len(), ROOT_STRING as usize);
    handlers.push(format!("local.get $pc i32.load offset=1 local.tee $literal i32.load local.get $literal i32.load offset=4 call $new_static_string local.set $value {push}"));
    assert_eq!(handlers.len(), NEW_ARGS as usize);
    handlers.push(format!("{pop} call $fs_tier0_recipe_int local.set $index {top} {top} table.get $fs_tier0_registers local.get $index array.new $JSArgs table.set $fs_tier0_registers"));
    handlers.push(format!("local.get $sp i32.const 3 i32.sub local.tee $sp table.get $fs_tier0_registers ref.cast (ref $JSArgs) local.get $sp i32.const 1 i32.add table.get $fs_tier0_registers call $fs_tier0_recipe_int local.get $sp i32.const 2 i32.add table.get $fs_tier0_registers array.set $JSArgs"));
    handlers.push(format!("{top} {top} table.get $fs_tier0_registers ref.cast (ref i31) i31.get_s call $fs_tier0_recipe_box table.set $fs_tier0_registers"));
    assert_eq!(handlers.len(), MODULE_REGISTER as usize);
    handlers.push(format!("local.get $pc call $fs_tier0_module_register local.set $value {push}"));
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
    for (ty, field) in FIELDS {
        handlers.push(format!("{top} {top} table.get $fs_tier0_registers ref.cast (ref {ty}) struct.get {ty} {field} table.set $fs_tier0_registers"));
    }
    for (ty, field) in FIELDS {
        // Only own_prototype is mutable in this vocabulary. Other writes
        // retain native code rather than weakening the Wasm type contract.
        handlers.push(if *ty == "$Object" && *field == "$own_prototype" {
            format!("{pop} local.set $value {pop} ref.cast (ref $Object) local.get $value struct.set $Object $own_prototype")
        } else { "unreachable".into() });
    }
    let mut dispatch = format!(
        "local.get $pc i32.load8_u br_table {} $bad",
        (0..handlers.len())
            .map(|i| format!("$op{i}"))
            .collect::<Vec<_>>()
            .join(" ")
    );
    for (i, handler) in handlers.iter().enumerate() {
        let length = 1 + operand_bytes(i as u8);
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
}

/// Direct preparation writes this fixed vocabulary without allocating native
/// helper functions or walking native IR. Its callers use at most six stack
/// operands; the private window is bounded independently of source size.
pub(super) struct Direct {
    code: Vec<u8>,
    relocations: Vec<usize>,
}
impl Direct {
    pub fn new(locals: u32) -> Self { Self::with_capacity(locals, 128) }
    pub fn with_capacity(locals: u32, capacity: usize) -> Self {
        let mut code = Vec::with_capacity(capacity);
        code.extend(locals.to_le_bytes());
        code.extend((locals + 16).to_le_bytes());
        Self { code, relocations: Vec::new() }
    }
    /// Append the fixed deferred creator without a per-helper builder buffer.
    /// One immutable template has the same ABI as the general recipe builder.
    pub fn append_deferred(site: u32, code: &mut Vec<u8>) -> usize {
        static TEMPLATE: std::sync::LazyLock<([u8; 35], usize)> = std::sync::LazyLock::new(|| {
            let mut recipe = Direct::with_capacity(4, 35);
            for slot in 0..4 { recipe.local(slot); }
            recipe.address(0);
            recipe.call("$fs_tier0_deferred");
            recipe.code.push(0);
            (recipe.code.try_into().expect("deferred recipe ABI size"), recipe.relocations[0])
        });
        let start = code.len();
        code.extend_from_slice(&TEMPLATE.0);
        let operand = start + TEMPLATE.1;
        code[operand..operand + 4].copy_from_slice(&site.to_le_bytes());
        operand
    }
    pub fn module_register(&mut self, root: u32, es: u32, register: u32, info: u32, length: u32) {
        self.code.push(MODULE_REGISTER);
        for address in [root, es, register, info] {
            self.relocations.push(self.code.len());
            self.code.extend(address.to_le_bytes());
        }
        self.code.extend(length.to_le_bytes());
    }
    pub fn encoded_len(&self) -> usize { self.code.len() + 1 }
    fn word(&mut self, op: u8, value: u32) { self.code.push(op); self.code.extend(value.to_le_bytes()); }
    pub fn int(&mut self, value: u32) { self.word(1, value); }
    pub fn address(&mut self, value: u32) { self.relocations.push(self.code.len() + 1); self.int(value); }
    pub fn local(&mut self, slot: u32) { self.word(2, slot); }
    pub fn set(&mut self, slot: u32) { self.word(3, slot); }
    pub fn null(&mut self) { self.code.push(5); }
    pub fn call(&mut self, name: &str) {
        // The vocabulary belongs to the runtime ABI, not to a script. Setup
        // emits several calls per function; do not scan the vocabulary again
        // for every call. This immutable process-wide index has exactly one
        // entry per ABI call and retains no source or realm data.
        static INDICES: std::sync::LazyLock<foldhash::HashMap<&'static str, u8>> =
            std::sync::LazyLock::new(|| CALLS.iter().enumerate()
                .map(|(index, &name)| (name, index as u8)).collect());
        self.code.push(CALL + INDICES[name]);
    }
    pub fn global(&mut self, name: &str) {
        let index = GLOBALS.iter().position(|candidate| *candidate == name).expect("direct recipe ABI global");
        self.code.push(GLOBAL + index as u8);
    }
    pub fn global_set(&mut self, name: &str) {
        let index = GLOBALS.iter().position(|candidate| *candidate == name).expect("direct recipe ABI global");
        self.word(STORE_GLOBAL, index as u32);
    }
    /// Eval receives new.target as a value. Tier 0 expects constructor
    /// metadata in slot three, or the original null for an ordinary call.
    pub fn eval_metadata(&mut self) {
        self.global("$fs_tier0_eval_new_target");
        self.code.push(TEST + TYPES.iter().position(|ty| *ty == "$Function").unwrap() as u8);
        let branch = self.code.len();
        self.word(7, 0);
        self.global("$fs_tier0_eval_new_target");
        self.call("$fs_create_constructor_metadata");
        self.set(3);
        let end = self.code.len() as u32;
        self.code[branch + 1..branch + 5].copy_from_slice(&end.to_le_bytes());
    }
    pub fn finish(mut self, module: &mut WatModule) -> Result<u32> {
        self.code.push(0);
        let at = (module.data_offset + 3) & !3;
        ensure!(at.checked_add(self.code.len()).is_some_and(|end| end <= i32::MAX as usize), "direct recipe exceeds address space");
        if module.unit_data_base.is_some() {
            module.unit_data_relocations.extend(self.relocations.iter().map(|operand| (at + operand, 0)));
        }
        for &operand in &self.relocations {
            let key = u32::from_le_bytes(self.code[operand..operand + 4].try_into()?);
            module.unit_name_uses.push((key, false));
        }
        module.data_offset = at;
        module.add_raw_data(self.code);
        Ok(at as u32)
    }
}
