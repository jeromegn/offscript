//! Realms in one runtime instance (docs/realms.md).
//!
//! The running realm's state lives in the runtime's Wasm globals, which the
//! runtime reads directly; a `$Realm` record keeps a copy of every per-realm
//! global while another realm runs. This module decides which globals are
//! per-realm and generates the functions that copy them, replacing the stubs
//! of `vendor/jawsm/src/wasm.rs`. Only the separately compiled runtime gets
//! them: its `init` runs the JavaScript preludes alone, which a new realm
//! runs again, while a whole module's `init` also runs the program.
use anyhow::{Context, Result, ensure};
use tarnik_ast::{Global, Nullable, TypeDefinition, WasmType as T, WatFunction, WatModule};

/// Reference globals shared by every realm of an agent: execution-context
/// state, the job queue, the symbol registry and well-known symbols, caches
/// keyed by structure rather than by realm, and host bookkeeping.
const AGENT_GLOBALS: &[&str] = &[
    "$fs_realm",
    "$current_function",
    "$current_home_object",
    "$current_generator_function",
    "$current_string_lookup",
    "$thenables",
    "$pollables",
    "$symbols",
    "$fs_property_shapes",
    "$fs_property_shape_hints",
    "$fs_empty_function_name",
    "$fs_error_data_marker",
    "$fs_regex_subject_text",
    "$fs_test_thrown",
    "$fs_benchmark_state",
    // Registers of dynamic code and modules (src/dynamic.rs) that hand a
    // value from one runtime function to the next within one operation.
    // Each realm's %eval% ($fs_intrinsic_eval) stays per realm.
    "$fs_dynamic_value",
    "$fs_dynamic_flags",
    "$fs_direct_eval_scope",
    "$fs_direct_eval_var_scope",
    "$fs_direct_eval_this",
    "$fs_direct_eval_new_target",
    "$fs_module_environment",
];

/// Agent-wide prefixes: the well-known symbols, and per-site caches that
/// script lowering adds (a unit's view of the runtime lacks the preludes').
const AGENT_PREFIXES: &[&str] = &["$symbol_", "$fs_template_site_", "$fs_regexp_site_"];

/// Numeric globals that describe one realm's global environment. Every other
/// numeric global is agent-wide.
const REALM_SCALARS: &[&str] = &[
    "$fs_global_lexical_filter",
    "$fs_global_slot_count",
    "$fs_global_property_hints",
];

/// The per-realm globals, references and numbers, each sorted by name; each
/// is a field of the realm record.
pub(crate) struct Classification {
    pub values: Vec<Global>,
    pub scalars: Vec<Global>,
}

fn is_func_type(module: &WatModule, name: &str) -> bool {
    if matches!(name, "func" | "nofunc" | "extern" | "noextern") {
        return true;
    }
    module.types.iter().any(|definition| match definition {
        TypeDefinition::Type(type_name, ty) => type_name == name && matches!(ty, T::Func { .. }),
        TypeDefinition::Rec(types) => types
            .iter()
            .any(|(type_name, ty)| type_name == name && matches!(ty, T::Func { .. })),
    })
}

pub(crate) fn classify(module: &WatModule) -> Classification {
    let mut values = Vec::new();
    let mut scalars = Vec::new();
    for global in module.globals.values() {
        if !global.mutable {
            continue;
        }
        let name = global.name.as_str();
        if REALM_SCALARS.contains(&name) {
            scalars.push(global.clone());
            continue;
        }
        let reference = match &global.ty {
            T::Anyref | T::I31Ref | T::NullRef => true,
            T::Ref(type_name, _) => !is_func_type(module, type_name),
            _ => false,
        };
        if !reference
            || AGENT_GLOBALS.contains(&name)
            || AGENT_PREFIXES.iter().any(|prefix| name.starts_with(prefix))
        {
            continue;
        }
        values.push(global.clone());
    }
    values.sort_by(|a, b| a.name.cmp(&b.name));
    scalars.sort_by(|a, b| a.name.cmp(&b.name));
    Classification { values, scalars }
}

fn realm_param() -> T {
    T::Ref("$Realm".into(), Nullable::False)
}

fn replace(module: &mut WatModule, function: WatFunction) -> Result<()> {
    let name = function.name.clone();
    module
        .get_function_mut(&name)
        .with_context(|| format!("missing realm stub {name}"))?
        .replace(function);
    Ok(())
}

fn raw(
    name: &str,
    params: &[(&str, T)],
    result: Option<T>,
    locals: &[(&str, T)],
    body: &str,
) -> WatFunction {
    let mut function = WatFunction::new(name);
    for (name, ty) in params {
        function.add_param(*name, ty);
    }
    if let Some(ty) = result {
        function.add_result(ty);
    }
    for (name, ty) in locals {
        function.add_local_exact(*name, ty.clone());
    }
    function.add_instruction(tarnik_ast::WatInstruction::Identifier(
        crate::allocator::flat_body(body),
    ));
    function
}

fn init_text(global: &Global) -> String {
    global.init.iter().map(ToString::to_string).collect::<Vec<_>>().join(" ")
}

const PRELUDES_ONLY: &str = "$fs_realm_preludes_only";
/// The type of a realm record's values (`$Realm.values`).
const RECORD: &str = "$RealmValues";
/// The hook `instrument_test262` installs.
const TEST262_HOOK: &str = "fs_test_create_realm_install";

/// Where a whole module's program starts in `init`, after the preludes:
/// realm creation runs `init` again with `$fs_realm_preludes_only` set.
pub(crate) fn program_start() -> Vec<tarnik_ast::WatInstruction> {
    use tarnik_ast::WatInstruction as W;
    vec![W::global_get(PRELUDES_ONLY), W::r#if(vec![W::r#return()], None)]
}

fn has_program_start(module: &WatModule) -> bool {
    let Some(init) = module.get_function("init") else {
        return false;
    };
    let body = init.body.borrow();
    body.windows(2).any(|pair| {
        pair[0] == tarnik_ast::WatInstruction::global_get(PRELUDES_ONLY)
            && matches!(pair[1], tarnik_ast::WatInstruction::If { .. })
    })
}

/// Replace the realm stubs with the copies of the per-realm globals and let
/// realm creation run the preludes. The separately compiled runtime's `init`
/// is the preludes; a whole module's `init` returns after them when asked.
/// Whole modules get this only when a host hook can create a realm, so
/// ordinary programs keep the stubs and their size.
pub(crate) fn install(module: &mut WatModule, runtime: bool) -> Result<()> {
    let prelude = if runtime {
        module.get_function("init").context("runtime init")?;
        "call $init".to_string()
    } else {
        if module.get_function(TEST262_HOOK).is_none() || !has_program_start(module) {
            return single_realm(module);
        }
        // The executor's phase marks run with the preludes; keep the phase
        // of the code that creates the realm.
        let phase = module.globals.contains_key("$fs_test_phase");
        let (save, restore) = if phase {
            ("global.get $fs_test_phase ", "global.set $fs_test_phase ")
        } else {
            ("", "")
        };
        format!(
            "{save}i32.const 1 global.set {PRELUDES_ONLY} call $init \
             i32.const 0 global.set {PRELUDES_ONLY} {restore}"
        )
    };
    let Classification { values, scalars } = classify(module);
    if std::env::var_os("FERROSCRIPT_REALMS_DEBUG").is_some() {
        let names = |globals: &[Global]| globals.iter().map(|g| g.name.clone()).collect::<Vec<_>>();
        eprintln!("ferroscript: per-realm globals {:?} {:?}", names(&values), names(&scalars));
    }
    // The record: one typed field per per-realm global, so that switching
    // needs no casts. Fields are nullable so that a fresh record has defaults.
    let fields = values
        .iter()
        .chain(&scalars)
        .map(|global| tarnik_ast::StructField {
            name: Some(global.name.clone()),
            ty: match &global.ty {
                T::Ref(name, _) => T::Ref(name.clone(), Nullable::True),
                ty => ty.clone(),
            },
            mutable: true,
        })
        .collect();
    module.add_type(RECORD, T::Struct(fields));
    let record = [("$record", T::Ref(RECORD.into(), Nullable::False))];
    let open = format!("local.get $realm struct.get $Realm $values ref.cast (ref {RECORD}) local.set $record ");
    let mut save = open.clone();
    let mut load = open;
    let mut reset = String::new();
    for global in values.iter().chain(&scalars) {
        let name = &global.name;
        save.push_str(&format!("local.get $record global.get {name} struct.set {RECORD} {name} "));
        let non_null = match &global.ty {
            T::Ref(_, Nullable::False) => "ref.as_non_null ",
            _ => "",
        };
        load.push_str(&format!("local.get $record struct.get {RECORD} {name} {non_null}global.set {name} "));
        reset.push_str(&format!("{} global.set {name} ", init_text(global)));
    }
    // fs_realm_find: the field of `to` that matches the field of `from`
    // holding `value`.
    let mut find = format!(
        "local.get $value ref.test (ref eq) i32.eqz if ref.null any return end \
         local.get $value ref.cast (ref eq) local.set $eq \
         local.get $from struct.get $Realm $values ref.cast (ref {RECORD}) local.set $source \
         local.get $to struct.get $Realm $values ref.cast (ref {RECORD}) local.set $target "
    );
    for global in &values {
        let name = &global.name;
        let hit = format!("if local.get $target struct.get {RECORD} {name} return end ");
        match &global.ty {
            T::Ref(..) => find.push_str(&format!(
                "local.get $source struct.get {RECORD} {name} local.get $eq ref.eq {hit}"
            )),
            _ => find.push_str(&format!(
                "local.get $source struct.get {RECORD} {name} ref.test (ref eq) if \
                 local.get $source struct.get {RECORD} {name} ref.cast (ref eq) local.get $eq ref.eq {hit}end "
            )),
        }
    }
    find.push_str("ref.null any");
    let realm = [("$realm", realm_param())];
    replace(module, raw("fs_realm_save", &realm, None, &record, &save))?;
    replace(module, raw("fs_realm_load", &realm, None, &record, &load))?;
    replace(module, raw("fs_realm_reset", &[], None, &[], &reset))?;
    replace(
        module,
        raw(
            "fs_realm_allocate",
            &[("$tag", T::I32)],
            Some(realm_param()),
            &[],
            &format!("local.get $tag struct.new_default {RECORD} struct.new $Realm"),
        ),
    )?;
    replace(
        module,
        raw(
            "fs_realm_find",
            &[("$value", T::Anyref), ("$from", realm_param()), ("$to", realm_param())],
            Some(T::Anyref),
            &[
                ("$eq", T::Ref("eq".into(), Nullable::False)),
                ("$source", T::Ref(RECORD.into(), Nullable::False)),
                ("$target", T::Ref(RECORD.into(), Nullable::False)),
            ],
            &find,
        ),
    )?;
    replace(module, raw("fs_realm_supported", &[], Some(T::I32), &[], "i32.const 1"))?;
    replace(module, raw("fs_realm_prelude", &[], None, &[], &prelude))?;
    Ok(())
}

/// A module that cannot create realms: its realm count and tag are constant
/// zeros, which `lookups::specialize_configuration` folds, so the realm
/// checks of calls and closure creation compile to nothing.
fn single_realm(module: &mut WatModule) -> Result<()> {
    replace(
        module,
        raw("fs_realm_create", &[], Some(T::Anyref), &[], "call $fs_realm_unsupported"),
    )?;
    replace(module, raw("fs_realm_enter", &[("$realm", realm_param())], None, &[], ""))?;
    for name in SINGLE_REALM_CONSTANTS {
        module.globals.get_mut(name).with_context(|| format!("missing {name}"))?.mutable = false;
    }
    // Drop the dead realm checks themselves rather than leave them to the
    // engine: Wasmtime's inlining budget counts them on the call path.
    let mut removed = 0;
    for function in module.functions() {
        removed += strip_realm_checks(&mut function.body.borrow_mut());
    }
    ensure!(removed > 0, "the realm checks of the runtime changed");
    Ok(())
}

/// Remove `if fs_realm_count != 0 { ... }` (without else) from a body.
fn strip_realm_checks(body: &mut Vec<tarnik_ast::WatInstruction>) -> usize {
    use tarnik_ast::WatInstruction as W;
    let gate = [W::global_get("$fs_realm_count"), W::I32Const(0), W::I32Ne];
    let mut removed = 0;
    let mut index = 0;
    while index < body.len() {
        if body[index..].starts_with(&gate)
            && matches!(body.get(index + 3), Some(W::If { r#else: None, .. }))
        {
            body.drain(index..index + 4);
            removed += 1;
            continue;
        }
        match &body[index] {
            W::Block { instructions, .. } | W::Loop { instructions, .. } => {
                removed += strip_realm_checks(&mut instructions.borrow_mut());
            }
            W::If { then, r#else } => {
                removed += strip_realm_checks(&mut then.borrow_mut());
                if let Some(other) = r#else {
                    removed += strip_realm_checks(&mut other.borrow_mut());
                }
            }
            W::Try { try_block, catches, catch_all } => {
                removed += strip_realm_checks(&mut try_block.borrow_mut());
                for (_, catch) in catches {
                    removed += strip_realm_checks(&mut catch.borrow_mut());
                }
                if let Some(all) = catch_all {
                    removed += strip_realm_checks(&mut all.borrow_mut());
                }
            }
            _ => {}
        }
        index += 1;
    }
    removed
}

/// Constant in modules that cannot create realms (their only writers are
/// `fs_realm_create` and `fs_realm_enter`).
pub(crate) const SINGLE_REALM_CONSTANTS: [&str; 2] = ["$fs_realm_count", "$fs_realm_tag"];

/// Test262 executor only: bind `fs_create_realm_builtin` to the const global
/// `__fs_test262_create_realm` of every realm, which the bootstrap reads for
/// `$262.createRealm`. Ordinary programs have no way to name it.
pub(crate) fn instrument_test262(module: &mut WatModule) -> Result<()> {
    use tarnik_ast::WatInstruction as W;
    let (name, _) = module.add_data(
        "__fs_test262_create_realm".encode_utf16().flat_map(u16::to_le_bytes).collect(),
    );
    let scope = || T::Ref("$Scope".into(), Nullable::False);
    let mut install = WatFunction::new("fs_test_create_realm_install");
    // Structured instructions let the function-table pass see the reference.
    install.add_instructions(vec![
        W::global_get("$global_scope"),
        W::ref_cast(scope()),
        W::i32_const(name as i32),
        W::global_get("$global_scope"),
        W::ref_cast(scope()),
        W::ref_func("$fs_create_realm_builtin"),
        W::ref_null_any(),
        W::call("$new_function"),
        W::i32_const(1),
        W::call("$declare_variable"),
    ]);
    module.add_function(install);
    module
        .get_function_mut("install_globals")
        .context("global initializer")?
        .add_instruction(W::call("$fs_test_create_realm_install"));
    Ok(())
}

#[cfg(test)]
mod tests {
    const REALMS: &str = r#"
        function check(condition, message) { if (!condition) throw new Error(message); }
        var other = $262.createRealm().global;
        check(other !== globalThis && other.Array !== Array, 'own intrinsics');
        check(Object.getPrototypeOf(new other.Array()) === other.Array.prototype, 'callee prototype');
        check(Array.isArray(new other.Array()), 'Array.isArray across realms');
        check(other.Symbol.iterator === Symbol.iterator, 'shared well-known symbols');
        check(other.Symbol.for('key') === Symbol.for('key'), 'shared registry');
        check(Error.isError(new other.TypeError()), 'shared [[ErrorData]] brand');
        var error;
        try { other.Array.prototype.map.call([], 1); } catch (e) { error = e; }
        check(error instanceof other.TypeError && !(error instanceof TypeError), 'errors of the callee realm');
        var mapped = other.Array.prototype.map.call([1], function () { return {}; });
        check(Object.getPrototypeOf(mapped[0]) === Object.prototype, 'callbacks run in their realm');
        check(Object.getPrototypeOf(mapped) === other.Array.prototype, 'another realm\'s %Array% is ignored');
        check(Object.getPrototypeOf(Array.prototype.map.call(new other.Array(1), function () {})) === Array.prototype,
              'ArraySpeciesCreate in the running realm');
        var proxy = new other.Proxy(function () {}, { apply: {} });
        try { proxy(); } catch (e) { error = e; }
        check(error instanceof TypeError, 'proxies run in the caller realm');
        var third = other.$262.createRealm().global;
        check(third.Object !== other.Object && third.Object !== Object, 'realm from a realm');
        check(other.$262.global === other, 'the new realm\'s $262');
        for (var i = 0; i < 20; i++) $262.createRealm();
        check([].concat === Array.prototype.concat, 'the creating realm is unchanged');
        print('realms ok');
    "#;

    fn request() -> crate::conformance::Request {
        crate::conformance::Request {
            source: REALMS.into(),
            harness: include_str!("../scripts/test262-bootstrap.js").into(),
            strict: false,
            raw: false,
            module: false,
            path: String::new(),
        }
    }

    fn assert_passes(outcome: &crate::conformance::Outcome) {
        assert_eq!(
            (outcome.status.as_str(), outcome.stdout.trim()),
            ("pass", "realms ok"),
            "{outcome:?}"
        );
    }

    #[test]
    fn realms_in_units_and_whole_modules() {
        let requests = [request()];
        let units = crate::conformance::execute_units(&requests)
            .unwrap()
            .expect("compiles as a unit");
        assert_passes(&units[0]);
        let whole = crate::conformance::compile_batch(&requests).unwrap();
        assert_passes(&crate::conformance::execute_batch(&whole.wasm, 1).unwrap()[0]);
    }

    #[test]
    fn classification_separates_intrinsics_from_agent_state() {
        let module = jawsm::wasm::generate_module();
        let classes = super::classify(&module);
        let values: Vec<_> = classes.values.iter().map(|g| g.name.as_str()).collect();
        let scalars: Vec<_> = classes.scalars.iter().map(|g| g.name.as_str()).collect();
        for intrinsic in [
            "$global_scope",
            "$global_this",
            "$global_object_prototype",
            "$global_array_prototype",
            "$fs_type_error_prototype",
            "$fs_global_slot_table",
        ] {
            assert!(values.contains(&intrinsic), "{intrinsic} must be per-realm");
        }
        for shared in ["$symbols", "$symbol_iterator", "$thenables", "$current_function", "$fs_realm"] {
            assert!(!values.contains(&shared), "{shared} must be agent-wide");
        }
        assert_eq!(scalars.len(), super::REALM_SCALARS.len());
        if std::env::var_os("FERROSCRIPT_REALMS_DEBUG").is_some() {
            eprintln!("per-realm values ({}): {values:?}", values.len());
            eprintln!("per-realm scalars: {scalars:?}");
        }
    }
}
