//! Keep a module-local code index in Function objects, with closure state left
//! in their ordinary GC fields. This avoids storing/loading Wasm funcrefs in GC
//! objects, which otherwise crosses Wasmtime's funcref interning helpers.
use std::collections::{BTreeSet, HashMap, HashSet};

use anyhow::{Context, Result, bail, ensure};
use tarnik_ast::{
    Name, StaticFunctionTable, TypeDefinition, WasmType as T, WatInstruction as W, WatModule,
};

const SIGNATURE: &str = "$JSFunc";
const TABLE: &str = "$fs_js_code_table";

#[derive(Default, Debug)]
pub(crate) struct Stats {
    pub functions: usize,
    pub references: usize,
    pub dispatches: usize,
}

fn contains_code_reference(ty: &T) -> bool {
    match ty {
        T::Ref(name, _) => name == SIGNATURE,
        T::Array { ty, .. } => contains_code_reference(ty),
        T::Struct(fields) => fields.iter().any(|f| contains_code_reference(&f.ty)),
        T::Func { signature, .. } | T::Tag { signature, .. } => {
            signature
                .params
                .iter()
                .any(|(_, ty)| contains_code_reference(ty))
                || signature
                    .result
                    .as_ref()
                    .is_some_and(contains_code_reference)
        }
        _ => false,
    }
}

/// A runtime's code-table entries by `$name`, with their indices: what the
/// units compiled against it look up (`lower`), computed once.
pub(crate) struct RuntimeEntries {
    indices: HashMap<Name, i32>,
    object_codes: ObjectCodes,
}

// Built-ins with guarded call-site intrinsics worth selecting through an
// alias. Keep this small since the Store copies these codes when checking
// cached batches. The worker uses the same filter to key and compile them.
const OBJECT_METHODS: [(&str, &str); 8] = [
    ("$Array_isArray", "isArray"),
    ("$Object_create", "create"),
    ("$Object_defineProperty", "defineProperty"),
    ("$Object_defineProperties", "defineProperties"),
    ("$Object_hasOwn", "hasOwn"),
    ("$Object_getOwnPropertyDescriptor", "getOwnPropertyDescriptor"),
    ("$Object_hasOwnProperty", "hasOwnProperty"),
    ("$Object_propertyIsEnumerable", "propertyIsEnumerable"),
];

/// Built-ins whose scalar body a promoted site may call directly
/// (`call_feedback::natives`). They have no call-site intrinsic, or are often
/// called where the frontend cannot select one. A bounded list for the same
/// reason as `OBJECT_METHODS`: every kept site is part of a batch's cache key.
/// Entries the runtime lacks, or whose body needs the full call protocol, are
/// harmless: `call_protocol::native_targets` checks each one.
const DIRECT_NATIVES: [&str; 62] = [
    "$Boolean_constructor", "$String_constructor", "$Number_constructor",
    "$Number_isFinite", "$Number_isNaN", "$Number_isSafeInteger", "$Number_toString",
    "$Global_isNaN", "$Global_parseInt",
    "$Math_clz32", "$Math_round", "$Math_sign",
    "$Array_at", "$Array_concat", "$Array_entries", "$Array_every", "$Array_fill",
    "$Array_filter", "$Array_find", "$Array_findIndex", "$Array_flat", "$Array_flatMap",
    "$Array_forEach", "$Array_includes", "$Array_indexOf", "$Array_join", "$Array_map",
    "$Array_reduce", "$Array_reverse", "$Array_shift", "$Array_slice", "$Array_some",
    "$Array_splice", "$Array_unshift", "$Array_values",
    "$Map_entries", "$Map_forEach", "$Map_keys", "$Map_values", "$Set_forEach", "$Set_values",
    "$Object_entries", "$Object_fromEntries", "$Object_getOwnPropertyNames",
    "$Object_getPrototypeOf", "$Object_is", "$Object_keys", "$Object_setPrototypeOf",
    "$Object_toString", "$Object_values",
    "$Reflect_get", "$Reflect_has", "$Reflect_ownKeys",
    "$RegExp_exec",
    "$String_lastIndexOf", "$String_match", "$String_padStart", "$String_replace",
    "$String_replaceAll", "$String_toLowerCase", "$String_toUpperCase", "$String_trim",
];

/// A copy lets the Store thread filter live feedback without the runtime's
/// metadata. Only the opt-in path allocates a sorted, shared native index.
#[derive(Clone)]
pub(crate) struct ObjectCodes {
    methods: [i32; OBJECT_METHODS.len()],
    natives: Option<std::sync::Arc<[(i32, u8)]>>,
}

impl ObjectCodes {
    fn method(&self, code: i32) -> Option<&'static str> {
        self.methods.iter().position(|&entry| entry == code && code >= 0)
            .map(|index| OBJECT_METHODS[index].1)
    }

    fn native(&self, code: i32) -> Option<&'static str> {
        let codes = self.natives.as_ref()?;
        let at = codes.binary_search_by_key(&code, |pair| pair.0).ok()?;
        Some(DIRECT_NATIVES[usize::from(codes[at].1)].trim_start_matches('$'))
    }

    /// Drop calls to built-ins that no pass specializes: they cannot affect a module's unit. Filters in place, without allocating.
    pub(crate) fn retain_module_sites(&self, calls: &mut crate::call_feedback::Snapshot) {
        calls.retain(|_, sites| {
            sites.retain(|site| crate::call_feedback::native_code(site.target)
                .is_none_or(|code| !site.construct && (self.method(code).is_some() || self.native(code).is_some())));
            !sites.is_empty()
        });
    }
}

impl RuntimeEntries {
    pub(crate) fn get(&self, name: &str) -> Option<i32> {
        self.indices.get(tarnik_ast::NameText::new(name)).copied()
    }

    pub(crate) fn new<N: AsRef<str>>(entries: impl ExactSizeIterator<Item = N>, scalar: impl Fn(&str) -> bool) -> Result<Self> {
        let mut indices = HashMap::with_capacity(entries.len());
        for (index, name) in entries.enumerate() {
            indices.insert(Name::from(name.as_ref()), i32::try_from(index)?);
        }
        Ok(Self { object_codes: Self::codes(&indices, crate::call_feedback::natives(), scalar), indices })
    }

    fn codes(indices: &HashMap<Name, i32>, natives: bool, scalar: impl Fn(&str) -> bool) -> ObjectCodes {
        let code = |name: &str| indices.get(tarnik_ast::NameText::new(name)).copied().unwrap_or(-1);
        ObjectCodes {
            methods: OBJECT_METHODS.map(|(name, _)| code(name)),
            natives: natives.then(|| {
                let mut codes: Vec<_> = DIRECT_NATIVES.iter().enumerate().filter_map(|(i, name)| {
                    let entry = code(name);
                    (entry >= 0 && scalar(&name[1..])).then_some((entry, i as u8))
                }).collect();
                codes.sort_unstable();
                codes.into()
            }),
        }
    }

    pub(crate) fn object_method(&self, code: i32) -> Option<&'static str> {
        self.object_codes.method(code)
    }

    /// The name (without `$`) of a built-in that sites may call directly.
    pub(crate) fn direct_native(&self, code: i32) -> Option<&'static str> {
        self.object_codes.native(code)
    }

    pub(crate) fn object_codes(&self) -> &ObjectCodes { &self.object_codes }
}

/// Functions with the JS code signature, by `$name`: the module's own and
/// the runtime's entries.
struct Eligible<'a> {
    own: HashSet<Name>,
    relocatable: bool,
    runtime: Option<&'a HashMap<Name, i32>>,
}

impl Eligible<'_> {
    fn contains(&self, name: &Name) -> bool {
        self.own.contains(name) || self.runtime.is_some_and(|runtime| runtime.contains_key(name))
    }
}

/// Code-table indices: the module's own functions' and the runtime's.
struct Indices<'a> {
    own: HashMap<Name, i32>,
    runtime: Option<&'a HashMap<Name, i32>>,
}

impl Indices<'_> {
    fn get(&self, name: &Name) -> Option<i32> {
        self.own
            .get(name)
            .or_else(|| self.runtime?.get(name))
            .copied()
    }
}

// All edits replace exactly one instruction. Walking borrowed slices avoids
// per-reference replacement vectors and per-block cursor/child-list storage.
fn visit(
    list: &mut [W],
    eligible: &Eligible<'_>,
    referenced: &mut HashSet<Name>,
    indices: Option<&Indices<'_>>,
    stats: &mut Stats,
) -> Result<()> {
    for instruction in list {
        match instruction {
            W::RefFunc(name) if eligible.contains(name) => {
                if let Some(indices) = indices {
                    let index = indices.get(name).context("JS code reference without an index")?;
                    *instruction = if eligible.own.contains(name) && eligible.relocatable {
                        W::global_get(format!("$fs_unit_code_{index}"))
                    } else { W::I32Const(index) };
                    stats.references += 1;
                } else {
                    referenced.insert(name.clone());
                }
            }
            W::CallRef(name) if name == SIGNATURE && indices.is_some() => {
                *instruction = W::CallIndirect { table: TABLE.into(), signature: SIGNATURE.into() };
                stats.dispatches += 1;
            }
            W::RefNull(ty) | W::RefCast(ty) | W::RefTest(ty) if contains_code_reference(ty) => {
                bail!("function table cannot lower nullable or tested JS code references")
            }
            W::Local { ty, .. } if contains_code_reference(ty) => bail!("unhoisted JS code-reference local"),
            W::Block { instructions, .. } | W::Loop { instructions, .. } => visit(&mut instructions.borrow_mut(), eligible, referenced, indices, stats)?,
            W::If { then, r#else } => {
                visit(&mut then.borrow_mut(), eligible, referenced, indices, stats)?;
                if let Some(other) = r#else { visit(&mut other.borrow_mut(), eligible, referenced, indices, stats)?; }
            }
            W::Try { try_block, catches, catch_all } => {
                visit(&mut try_block.borrow_mut(), eligible, referenced, indices, stats)?;
                for (_, arm) in catches { visit(&mut arm.borrow_mut(), eligible, referenced, indices, stats)?; }
                if let Some(arm) = catch_all { visit(&mut arm.borrow_mut(), eligible, referenced, indices, stats)?; }
            }
            _ => {}
        }
    }
    Ok(())
}

fn holds_code_reference(function: &tarnik_ast::WatFunction) -> bool {
    function.params.iter().any(|(_, ty)| contains_code_reference(ty))
        || function.results.iter().any(contains_code_reference)
        || function.locals.values().any(contains_code_reference)
}

thread_local! {
    /// The holders among the last frozen runtime definitions scanned on this
    /// thread; the handle keeps that frozen set alive, so it cannot be reused.
    static FROZEN_HOLDERS: std::cell::RefCell<Option<(tarnik_ast::FrozenHandle, Vec<tarnik_ast::Name>)>> =
        const { std::cell::RefCell::new(None) };
}

/// The functions whose signature or locals hold a JS code reference, as the
/// `all_functions` scan finds them. A unit forks the frozen runtime: its
/// unchanged frozen definitions are scanned once per frozen set, then only
/// overridden and own definitions per unit.
fn code_reference_holders(module: &WatModule) -> Vec<tarnik_ast::Name> {
    let scan = |module: &WatModule| module.all_functions().into_iter()
        .filter(|function| holds_code_reference(function)).map(|function| function.name.clone()).collect();
    let Some(handle) = module.frozen_handle() else { return scan(module) };
    // An override that renames its function could change which name the
    // scan reports for that slot; keep the plain scan for that case.
    if module.frozen_overridden().any(|(base, current)| base.name != current.name) {
        return scan(module);
    }
    let overridden: HashSet<&str> = module.frozen_overridden().map(|(base, _)| base.name.as_str()).collect();
    let mut holders: Vec<tarnik_ast::Name> = FROZEN_HOLDERS.with(|memo| {
        let mut memo = memo.borrow_mut();
        if !memo.as_ref().is_some_and(|(known, _)| known.is(module)) {
            let base = module.frozen_base_functions().filter(|function| holds_code_reference(function))
                .map(|function| function.name.clone()).collect();
            *memo = Some((handle, base));
        }
        memo.as_ref().unwrap().1.iter().filter(|name| !overridden.contains(name.as_str())).cloned().collect()
    });
    holders.extend(module.frozen_overridden().filter(|(_, current)| holds_code_reference(current)).map(|(_, current)| current.name.clone()));
    holders.extend(module.own_function_values().filter(|function| holds_code_reference(function)).map(|function| function.name.clone()));
    holders
}

/// Lower a whole module. For a script unit,
/// `runtime` lists the runtime table's entries, which keep their indices, and
/// the table's current length: the unit's own functions follow, in a table
/// the unit appends.
pub(crate) fn lower(module: &mut WatModule, runtime: Option<(&RuntimeEntries, usize)>) -> Result<Stats> {
    let base = runtime.map(|(_, base)| base);
    let runtime = runtime.map(|(table, _)| &table.indices);
    ensure!(
        module.function_tables.is_empty(),
        "existing function table before code lowering"
    );
    let Some(T::Func { signature, .. }) = module.get_type_by_name(SIGNATURE) else {
        bail!("missing JS function signature")
    };
    let expected = [
        T::r#ref("$Scope"),
        T::Anyref,
        T::r#ref("$JSArgs"),
        T::Anyref,
    ];
    ensure!(
        signature
            .params
            .iter()
            .map(|(_, ty)| ty)
            .eq(expected.iter())
            && signature.result == Some(T::Anyref),
        "JS function ABI changed"
    );
    let dispatch = module
        .get_function("fs_call_explicit")
        .ok_or_else(|| anyhow::anyhow!("missing JS dispatcher"))?;
    let dispatch_body = dispatch.body.borrow();
    let expected_code_load = [
        W::local_get("$function"),
        W::struct_get("$Function", "$func"),
        W::local_set("$js_func"),
    ];
    ensure!(
        dispatch_body.starts_with(&[
            W::local_get("$this"),
            W::local_set("$current_this"),
        ]) && dispatch_body
            .windows(expected_code_load.len())
            .any(|window| window == expected_code_load.as_slice()),
        "JS code local initialization changed"
    );
    drop(dispatch_body);

    // The code reference is private to Function, its two constructors and the
    // dispatch local. Reject new exposure through globals/imports/other types
    // rather than silently changing an external or nullable reference ABI.
    for (_, _, ty) in &module.imports {
        ensure!(
            !contains_code_reference(ty),
            "import exposes JS code reference"
        );
    }
    for global in module.globals.values() {
        ensure!(
            !contains_code_reference(&global.ty),
            "global exposes JS code reference"
        );
    }
    for (_, kind, name) in &module.exports {
        ensure!(
            kind != "func"
                || !matches!(name.as_str(), "$new_function" | "$create_property_function"),
            "export exposes JS code constructor"
        );
    }
    let code_type = T::r#ref(SIGNATURE);
    let mut field_count = 0;
    let mut check_type = |name: &Name, ty: &mut T| -> Result<()> {
        if name.as_str() == "$Function" {
            let T::Struct(fields) = ty else {
                bail!("Function is not a struct")
            };
            for field in fields {
                if field.name.as_deref() == Some("func") {
                    ensure!(
                        field.ty == code_type,
                        "Function code representation changed"
                    );
                    field.ty = T::I32;
                    field_count += 1;
                } else {
                    ensure!(
                        !contains_code_reference(&field.ty),
                        "extra Function code field"
                    );
                }
            }
        } else {
            ensure!(!contains_code_reference(ty), "extra JS code-reference type");
        }
        Ok(())
    };
    for definition in &mut module.types {
        match definition {
            TypeDefinition::Type(name, ty) => check_type(name, ty)?,
            TypeDefinition::Rec(types) => {
                for (name, ty) in types {
                    check_type(name, ty)?;
                }
            }
        }
    }
    ensure!(field_count == 1, "missing Function code field");

    let eligible = Eligible {relocatable:module.unit_table_base.is_some(),
        own: module
            .functions()
            .iter()
            .filter(|f| {
                f.params.iter().map(|(_, ty)| ty).eq(expected.iter()) && f.results == [T::Anyref]
            })
            .map(|f| Name::from(format!("${}", f.name)))
            .collect(),
        runtime,
    };
    for global in module.globals.values() {
        ensure!(
            !global
                .init
                .iter()
                .any(|w| matches!(w, W::RefFunc(name) if eligible.contains(name))),
            "global initializer exposes JS code reference"
        );
    }
    let mut parameter_count = 0;
    let mut local_count = 0;
    // Only functions that hold code references change; a unit shares every
    // other runtime function with its runtime's view.
    let holders = code_reference_holders(module);
    // Found by name: a defined function shadowing a runtime one would hide it.
    ensure!(
        holders.iter().collect::<BTreeSet<_>>().len() == holders.len(),
        "JS code-reference holders share a name"
    );
    for name in &holders {
        let function = module.get_function_mut(name).context("code-reference holder")?;
        for (index, (_, ty)) in function.params.iter_mut().enumerate() {
            if contains_code_reference(ty) {
                ensure!(
                    *ty == code_type
                        && index == 1
                        && matches!(
                            function.name.as_str(),
                            "new_function" | "create_property_function"
                        ),
                    "unexpected JS code-reference parameter"
                );
                *ty = T::I32;
                parameter_count += 1;
            }
        }
        ensure!(
            !function.results.iter().any(contains_code_reference),
            "JS code-reference result"
        );
        for (name, ty) in &mut function.locals {
            if contains_code_reference(ty) {
                // fs_call_explicit's dispatch, and call_function's for
                // protocol-free callees (src/call_protocol.rs).
                ensure!(
                    *ty == code_type
                        && matches!(function.name.as_str(), "fs_call_explicit" | "call_function")
                        && name == "$js_func",
                    "unexpected JS code-reference local"
                );
                *ty = T::I32;
                local_count += 1;
            }
        }
    }
    // A unit's view of the runtime keeps fs_call_explicit's body only.
    ensure!(
        parameter_count == 2 && (1..=2).contains(&local_count),
        "JS code-reference storage changed"
    );

    let keys = module.function_keys();
    let mut referenced = HashSet::new();
    let mut stats = Stats::default();
    for key in &keys {
        visit(&mut module.get_function_by_key_unchecked(*key).body.borrow_mut(), &eligible, &mut referenced, None, &mut stats)?;
    }
    let mut indices = Indices { own: HashMap::new(), runtime };
    let mut table = Vec::new();
    if let Some(runtime) = runtime {
        referenced.retain(|name| !runtime.contains_key(name));
    } else {
        ensure!(!referenced.is_empty(), "no JS code references");
    }
    let mut referenced: Vec<_> = referenced.into_iter().collect();
    referenced.sort_unstable(); // the only ordering that assigns code indices
    let runtime_entries = runtime.map_or(0, HashMap::len);
    let base = base.unwrap_or(runtime_entries);
    ensure!(base >= runtime_entries, "unit table base precedes runtime entries");
    // A unit compiled with a layout record (src/layout.rs) keeps the
    // previous version's indices; an index without a function is a hole,
    // an empty name.
    let numbered = (runtime.is_some() && crate::layout::active())
        .then(|| crate::layout::code_indices(&referenced.iter().map(ToString::to_string).collect::<Vec<_>>(), base))
        .flatten();
    if let Some(numbered) = numbered {
        let length = numbered.iter().map(|(_, index)| index - base + 1).max().unwrap_or(0);
        table = vec![Name::from(""); length];
        for (name, index) in numbered {
            indices.own.insert(Name::from(name.as_str()), i32::try_from(index)?);
            table[index - base] = name.into();
        }
    } else {
        for (index, name) in referenced.iter().enumerate() {
            indices.own.insert(name.clone(), i32::try_from(base + index)?);
            table.push(name.clone());
        }
    }
    if module.unit_table_base.is_some() {for value in indices.own.values() {let _=module.code_address(*value);}}
    stats.functions = table.len();
    module.function_tables.insert(
        TABLE.into(),
        StaticFunctionTable {
            growable: false,
            signature: SIGNATURE.into(),
            functions: table,
        },
    );
    let mut unused = HashSet::new();
    for key in keys {
        visit(&mut module.get_function_by_key_unchecked(key).body.borrow_mut(), &eligible, &mut unused, Some(&indices), &mut stats)?;
    }
    // A unit's calls dispatch through the runtime.
    ensure!(
        runtime.is_some() || stats.dispatches != 0,
        "missing JS function dispatch"
    );
    Ok(stats)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tarnik_ast::Global;

    #[test]
    fn module_sites_keep_only_used_builtins_and_all_non_builtin_targets() {
        use crate::call_feedback::{Site, Snapshot, WASM_SOURCE_MIN};
        let entries = RuntimeEntries::new(["$other", "$Object_hasOwn", "$Array_isArray"].into_iter(), |_| true).unwrap();
        assert_eq!(entries.object_method(1), Some("hasOwn"));
        assert_eq!(entries.object_method(2), Some("isArray"));
        let site = |target| Site { target, offset: 5, construct: false };
        let mut calls = Snapshot::from([
            (5, vec![site(0x8000_0000), site(0x8000_0002)]),
            (7, vec![site(0x8000_0001), site(22), site(WASM_SOURCE_MIN),
                     Site { construct: true, ..site(0x8000_0001) }]),
        ]);
        entries.object_codes().retain_module_sites(&mut calls);
        assert_eq!(calls, Snapshot::from([
            (5, vec![site(0x8000_0002)]),
            (7, vec![site(0x8000_0001), site(22), site(WASM_SOURCE_MIN)]),
        ]));
    }

    #[test]
    fn direct_natives_are_kept_only_when_enabled_and_never_as_constructors() {
        use crate::call_feedback::{Site, Snapshot};
        let entries = RuntimeEntries::new(["$other", "$Boolean_constructor", "$Array_isArray"].into_iter(), |_| true).unwrap();
        let call = Site { target: 0x8000_0001, offset: 5, construct: false };
        let calls = Snapshot::from([(5, vec![
            call.clone(), Site { target: 0x8000_0000, ..call.clone() }, Site { construct: true, ..call.clone() },
        ])]);
        assert_eq!(RuntimeEntries::codes(&entries.indices, true, |_| false).native(1), None);
        let retained = |enabled| {
            let codes = RuntimeEntries::codes(&entries.indices, enabled, |_| true);
            assert_eq!(codes.native(1), enabled.then_some("Boolean_constructor"));
            assert_eq!(codes.native(-1), None, "a missing built-in matches no code");
            assert_eq!(codes.native(2), None);
            let mut calls = calls.clone();
            codes.retain_module_sites(&mut calls);
            calls
        };
        assert_eq!(retained(true), Snapshot::from([(5, vec![call.clone()])]));
        assert!(retained(false).is_empty());
    }

    #[test]
    fn refuses_to_change_exposed_code_reference_abis() {
        std::thread::Builder::new()
            .stack_size(16 * 1024 * 1024)
            .spawn(|| {
                let module = jawsm::wasm::generate_module();
                let mut exported = module.clone();
                exported.add_export("code_constructor", "func", "$new_function");
                assert!(
                    lower(&mut exported, None)
                        .unwrap_err()
                        .to_string()
                        .contains("export exposes")
                );

                let mut global = module;
                global.globals.insert(
                    "$external_code".into(),
                    Global {
                        name: "$external_code".into(),
                        ty: T::r#ref(SIGNATURE),
                        init: vec![W::ref_func("$Object_constructor")],
                        mutable: true,
                    },
                );
                assert!(
                    lower(&mut global, None)
                        .unwrap_err()
                        .to_string()
                        .contains("global exposes")
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }
}
