//! Realms in one runtime instance.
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
    // The cross-realm [[Construct]] on the stack, like the current function.
    "$fs_cross_construct",
    // Decimal primitives contain only their Latin-1 storage and scalar metadata.
    "$fs_decimal_strings",
    "$fs_key_strings",
    "$fs_key_numbers",
    // Literal text lives in the common arena. Share the conversion cache
    // so reclamation can invalidate it even for inactive realms.
    "$fs_literal_strings",
    "$fs_literal_keys",
    // Canonical names, watched map identities and epochs, all integers.
    "$fs_terminal_misses",
    "$fs_symbol_misses",
    "$fs_symbol_slots",
    // Cleared once, before a second realm exists. Holds pure Wasm setters.
    "$fs_template_first_caches",
    // A private per-store Trusted Types brand follows values across realms.
    "$bp_tt_brand",
    // JAWSM's embedder services are agent-wide. Their configuration and
    // timer registry must agree with their already shared numeric state.
    "$fs_web_fetch_handler",
    "$fs_web_evt_clock_hook",
    "$fs_web_evt_report_hook",
    "$fs_web_perf_clock_hook",
    "$fs_web_perf_origin",
    "$fs_web_nav_agent",
    "$fs_timeout_hook",
    "$fs_web_timer_registry",
    "$current_function",
    "$current_home_object",
    "$current_generator_function",
    "$current_string_lookup",
    "$thenables",
    // The queue's head/count/mask are agent-wide numeric globals. Splitting
    // its backing array by realm corrupts the ring during cross-realm jobs.
    "$fs_jobs",
    "$fs_first_a", "$fs_first_b", "$fs_first_c", "$fs_first_owner",
    "$fs_node_immediate",
    "$fs_node_batch",
    // Script VM timer ownership travels with the agent-wide job queue.
    "$fs_script_timer_turn",
    // Passed to an await continuation before its call switches realms.
    "$fs_async_resume_value",
    "$pollables",
    "$symbols",
    // Ordered primitive names are cached on the shared PropertyShape.
    // Charge the enumeration budget only once per cached layout.
    "$fs_property_shape_hints",
    "$fs_literal_shapes",
    "$fs_function_strict_initial_shape",
    "$fs_function_sloppy_initial_shape",
    // Field-run cells and the allocation count are agent-wide. The cache
    // stores structural shapes and numeric prototype identities, not realms.
    "$fs_field_caches",
    // These describe the agent's regexp buffers and host time-zone service.
    "$fs_rx_recent_text",
    "$fs_rx_recent_id",
    "$fs_rx_recent_result",
    "$fs_regex_held_refs",
    "$fs_regex_held_ints",
    "$fs_date_period_starts",
    "$fs_date_period_ends",
    "$fs_date_period_offsets",
    // Weak tables of any realm wait here for the Store's next collection.
    "$fs_weak_pending",
    // Weak notifications and watch IDs are shared by the Store.
    "$fs_web_abort_registry",
    // The holder keys and watch epoch are agent-wide; their GC roots must
    // follow the same lifetime when code reads an object across realms.
    "$fs_holder_refs",
    // Epoch-guarded rows index shared linear memory. GC clears the shared
    // records/holders and bumps the epoch; Realm banks must not pin old rows.
    "$fs_global_read_properties",
    // Immutable key identities must switch together with their canonical
    // offsets. The name table and both offset globals belong to the Store.
    "$fs_define_key_static",
    "$fs_define_key_text",
    "$fs_query_other_static",
    "$fs_empty_function_name",
    "$fs_error_data_marker",
    // Platform brands follow objects across realms; keys remain weak.
    "$fs_web_exc_brand",
    "$fs_web_url_brand",
    "$fs_web_url_params_brand",
    "$fs_web_pat_brand",
    "$fs_web_hdr_brand",
    "$fs_web_blob_brand",
    "$fs_web_form_brand",
    "$fs_web_fetch_brand",
    "$fs_web_asm_function_brand",
    "$fs_web_asm_brand",
    "$fs_web_asm_function_cache",
    "$fs_web_asm_object_cache",
    "$fs_web_asm_clone_brand",
    "$fs_web_asm_gc_handler",
    "$fs_web_fetch_watch_brand",
    "$fs_web_fetch_watch_map",
    "$fs_web_fetch_watch_serial",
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
    // Atomics.waitAsync promises pending in this agent, by host id.
    "$fs_atomics_promises",
];

/// Agent-wide prefixes: the well-known symbols, single-realm-only template
/// globals (cleared before the second realm exists; later writes are disabled),
/// immutable regexp records and other per-site caches that
/// script lowering adds (a unit's view of the runtime lacks the preludes'),
/// JSON's transient parse/stringify state and name caches,
/// and the program's global records (src/global_records.rs), which a realm
/// switch invalidates by changing the read epoch.
const AGENT_PREFIXES: &[&str] =
    // A typed text operation snapshots its wrapper, packed backing and exact
    // result key together. All three describe immutable primitive text.
    &["$bp_text_cache_", "$symbol_", "$fs_template_site_", "$fs_regexp_site_", "$fs_json_", crate::global_records::RECORD_PREFIX];

/// Numeric state tied to a realm's environment or pinned intrinsics.
/// Other numeric globals default to agent-wide.
const REALM_SCALARS: &[&str] = &[
    "$fs_global_lexical_filter",
    "$fs_global_slot_count",
    "$fs_global_property_hints",
    // The pinned shape and accessor are per realm; its unchecked compact
    // values-array index must belong to that same pin.
    "$fs_typedarray_length_index",
    // A matching watch epoch is meaningful only for the checked prototype(s).
    "$fs_array_return_epoch",
    "$fs_json_protos",
    "$fs_json_protos_epoch",
];

// Optional browser state: classify only globals actually present. The core
// runtime must keep exactly REALM_SCALARS, without browser-only fields.
const BROWSER_REALM_SCALARS: &[&str] = &["$bp_eval_allowed"];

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
    // Indexed lazy slots hold only code/strict bits under agent-wide IDs, just
    // like their bytecode headers and code table. Share publication across realm
    // switches. The unindexed fallback holds Function objects and stays local
    // so an agent-wide cache cannot retain otherwise dead realms.
    let indexed_lazy = module.get_type_by_name("$fs_LazyBodies").is_some();
    for global in module.globals.values() {
        if !global.mutable {
            continue;
        }
        let name = global.name.as_str();
        if REALM_SCALARS.contains(&name) || BROWSER_REALM_SCALARS.contains(&name) {
            scalars.push(global.clone());
            continue;
        }
        let reference = match &global.ty {
            T::Anyref | T::I31Ref | T::NullRef => true,
            T::Ref(type_name, _) => !is_func_type(module, type_name),
            _ => false,
        };
        if !reference
            // A NewSite validates its exact constructor. Keep a single
            // disposable agent cache, without copies in Realm value banks.
            || matches!(&global.ty,T::Ref(name,_)if name=="$NewSite")
            || AGENT_GLOBALS.contains(&name)
            || (indexed_lazy && name == "$fs_lazy_bodies")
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
    vec![
        W::call("$fs_register_js_intrinsics"),
        W::global_get(PRELUDES_ONLY),
        W::r#if(vec![W::r#return()], None),
    ]
}

/// The global names of the constructors the preludes implement in
/// JavaScript, registered in this order in every realm.
const JS_INTRINSICS: &[&str] =
    &["Map", "Set", "WeakMap", "WeakSet", "WeakRef", "FinalizationRegistry", "Date", "Promise"];

/// `fs_register_js_intrinsics`: register each prelude constructor, read from
/// the running realm's global object. Only names the module already has are
/// used: a new name would move every later name's data offset, which the
/// lookup caches hash.
fn register_js_intrinsics(module: &mut WatModule) -> Result<()> {
    let mut body = String::new();
    for name in JS_INTRINSICS {
        let bytes: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let Some(offset) = module.data_offset_of(&bytes) else { continue };
        body.push_str(&format!(
            "global.get $global_this i32.const {offset} call $get_property_value \
             call $fs_register_js_intrinsic "
        ));
    }
    replace(module, raw("fs_register_js_intrinsics", &[], None, &[], &body))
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

/// Select template ownership before native/recipe optimization. The marker
/// is emitted only by tagged-template lowering; this removes the unused cache
/// branch entirely, including its roots, from every linked or whole unit.
pub(crate) fn specialize_templates(module: &WatModule, multiple: bool) {
    specialize_template_marker(module, "$fs_template_realm_cache", multiple);
}

/// Recipe emission deliberately selects the map-only branch. Only physical
/// native globals can register their pure-Wasm clearing setter. Select this
/// after recipe lowering, before encoding the remaining native functions.
pub(crate) fn specialize_native_templates(module: &WatModule) {
    specialize_template_marker(module, "$fs_template_native_cache", true);
}
fn specialize_template_marker(module: &WatModule, marker: &str, enabled: bool) {
    // Every marker is emitted with its site's global, including in linked
    // units and partitions. Ordinary modules need no recursive IR walk.
    if !module.globals.keys().any(|name| name.starts_with("$fs_template_site_")) {
        return;
    }
    use tarnik_ast::WatInstruction as W;
    fn rewrite(body: &mut Vec<W>, marker: &str, enabled: bool) {
        let mut at = 0;
        while at < body.len() {
            if body[at] == W::call(marker) {
                if let Some(W::If { then, r#else }) = body.get(at + 1) {
                    let selected = if enabled { Some(then) } else { r#else.as_ref() };
                    let selected: Vec<_> = selected.map_or_else(Vec::new, |body| body.borrow().iter().map(W::deep_clone).collect());
                    body.splice(at..at + 2, selected);
                    continue;
                }
            }
            for child in tarnik_ast::rewrite::nested_lists(&body[at]) {
                rewrite(&mut child.borrow_mut(), marker, enabled);
            }
            at += 1;
        }
    }
    for function in module.functions() { rewrite(&mut function.body.borrow_mut(), marker, enabled); }
}

/// Replace the realm stubs with the copies of the per-realm globals and let
/// realm creation run the preludes. The separately compiled runtime's `init`
/// is the preludes; a whole module's `init` returns after them when asked.
/// Whole modules get this only when a host hook can create a realm, so
/// ordinary programs keep the stubs and their size.
pub(crate) fn install(module: &mut WatModule, runtime: bool) -> Result<()> {
    register_js_intrinsics(module)?;
    specialize_templates(module, runtime || (module.get_function(TEST262_HOOK).is_some() && has_program_start(module)));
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
    if std::env::var_os("OFFSCRIPT_REALMS_DEBUG").is_some() {
        let names = |globals: &[Global]| globals.iter().map(|g| g.name.clone()).collect::<Vec<_>>();
        eprintln!("offscript: per-realm globals {:?} {:?}", names(&values), names(&scalars));
        #[cfg(test)]
        {
            let mut globals: Vec<_> = module.globals.values().filter(|g| g.mutable).collect();
            globals.sort_by(|a, b| a.name.cmp(&b.name));
            for global in globals {
                let owner = if values.iter().chain(&scalars).any(|g| g.name == global.name) { "realm" } else { "agent" };
                eprintln!("realm-runtime-inventory\t{}\t{owner}\t{:?}", global.name, global.ty);
            }
        }
    }
    // The record: one typed field per per-realm global, so that switching
    // needs no casts. Fields are nullable so that a fresh record has defaults.
    let volatile = volatile_globals(module, values.iter().chain(&scalars));
    let page = runtime && module.get_function("page_init").is_some();
    let mut order: Vec<_> = values.iter().chain(&scalars).collect();
    if page {
        // Store fields written on a switch in one contiguous prefix. Align
        // the wide scalar first so the first value in the bank has natural eight-byte alignment.
        order.sort_by_key(|g| (!volatile.contains(g.name.as_str()), g.ty != T::I64));
    }
    let mut fields = Vec::with_capacity(order.len());
    for global in &order {
        let ty = match &global.ty {
            T::Ref(name, _) => T::Ref(name.clone(), Nullable::True),
            ty => ty.clone(),
        };
        fields.push(tarnik_ast::StructField {
            name: Some(global.name.as_str().into()),
            ty,
            mutable: true,
        });
        if page {
            // Match the stride of VMGlobalDefinition. Numeric padding contains
            // no GC roots. The portable paths still address each field by name.
            let padding = if global.ty == T::I64 { 2 } else { 3 };
            let ordinal = fields.len();
            fields.extend((0..padding).map(|i| tarnik_ast::StructField {
                name: Some(format!("$pad{ordinal}_{i}").into()), ty: T::I32, mutable: true,
            }));
        }
    }
    module.add_type(RECORD, T::Struct(fields));
    let record = [("$record", T::Ref(RECORD.into(), Nullable::False))];
    let open = format!("local.get $realm struct.get $Realm $values ref.cast (ref {RECORD}) local.set $record ");
    // A switch saves only the globals that can change after the realm's
    // creation, which saved them all.
    if std::env::var_os("OFFSCRIPT_REALMS_DEBUG").is_some() {
        eprintln!("offscript: globals saved on a realm switch {volatile:?}");
    }
    if page {
        install_bank_transfer(module, order.into_iter(), &volatile)?;
    }
    let mut save_all = open.clone();
    let mut save = open.clone();
    let mut load = open;
    let mut reset = String::new();
    for global in values.iter().chain(&scalars) {
        let name = &global.name;
        let copy = format!("local.get $record global.get {name} struct.set {RECORD} {name} ");
        save_all.push_str(&copy);
        if volatile.contains(name.as_str()) {
            save.push_str(&copy);
        }
        let non_null = match &global.ty {
            T::Ref(_, Nullable::False) => "ref.as_non_null ",
            _ => "",
        };
        load.push_str(&format!("local.get $record struct.get {RECORD} {name} {non_null}global.set {name} "));
        // Inherit the creator's gate at the instant of creation. This also
        // keeps the first realm's initializer (allowed) unchanged.
        if name != "$bp_eval_allowed" {
            reset.push_str(&format!("{} global.set {name} ", init_text(global)));
        }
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
    // The global read cache is agent-wide; its entries describe the
    // global environment that was running when they were filled.
    let invalidate = "global.get $fs_global_read_epoch i32.const 1 i32.add global.set $fs_global_read_epoch ";
    load.push_str(invalidate);
    reset.push_str(invalidate);
    replace(module, raw("fs_realm_save", &realm, None, &record, &save))?;
    replace(module, raw("fs_realm_save_all", &realm, None, &record, &save_all))?;
    replace(module, raw("fs_realm_load", &realm, None, &record, &load))?;
    replace(module, raw("fs_realm_reset", &[], None, &[], &reset))?;
    replace(
        module,
        raw(
            "fs_realm_allocate",
            &[("$tag", T::I32)],
            Some(realm_param()),
            &[],
            &format!("local.get $tag struct.new_default {RECORD} i64.const 0 struct.new $Realm"),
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

pub(crate) const BANK_TRANSFER_TYPE: &str = "$fs_bank_transfer_type";

/// Keep the portable typed field copies as the fallback. A host can bind
/// this nullable function after validating the exact field and global types.
fn install_bank_transfer<'a>(
    module: &mut WatModule,
    fields: impl Iterator<Item = &'a Global>,
    volatile: &std::collections::BTreeSet<String>,
) -> Result<()> {
    use tarnik_ast::WatInstruction as W;
    const HOOK: &str = "$fs_bank_transfer";
    let signature = BANK_TRANSFER_TYPE;
    module.add_type(
        signature,
        T::Func {
            name: None,
            signature: Box::new(tarnik_ast::Signature {
                params: vec![(None, T::r#ref(RECORD)); 2],
                result: Some(T::I32),
            }),
        },
    );
    module.globals.insert(
        HOOK.into(),
        Global {
            name: HOOK.into(),
            mutable: true,
            ty: T::Ref(signature.into(), Nullable::True),
            init: vec![W::RefNull(T::Ref(signature.into(), Nullable::True))],
        },
    );
    module.add_export("page_bank_transfer", "global", HOOK);
    for (i, field) in fields.enumerate() {
        let access = if volatile.contains(field.name.as_str()) {
            'w'
        } else {
            'r'
        };
        module.add_export(format!("bank/{i}{access}"), "global", field.name.as_str());
    }
    let run = module
        .get_function("fs_realm_enter")
        .context("realm entry")?;
    let mut body = run.body.borrow_mut();
    let save = body
        .iter()
        .position(|i| *i == W::call("$fs_realm_save"))
        .context("realm save")?;
    let load = body
        .iter()
        .position(|i| *i == W::call("$fs_realm_load"))
        .context("realm load")?;
    // The two operands of the original calls are the running and target
    // records. Only replace the copies; leave tag and host mirror updates.
    ensure!(
        save > 0
            && load == save + 2
            && matches!(&body[save - 1], W::LocalGet(_))
            && matches!(&body[load - 1], W::LocalGet(_)),
        "unexpected realm exchange operands"
    );
    let fallback: Vec<_> = body.drain(save - 1..=load).collect();
    let mut transfer = vec![W::Identifier(crate::allocator::flat_body(&format!(
        "global.get {HOOK} ref.is_null if (result i32) i32.const 0 else
         local.get $running struct.get $Realm $values ref.cast (ref {RECORD})
         local.get $realm struct.get $Realm $values ref.cast (ref {RECORD}) global.get {HOOK} call_ref {signature} end"
    )))];
    transfer.push(W::r#if(
        vec![
            W::global_get("$fs_global_read_epoch"),
            W::i32_const(1),
            W::I32Add,
            W::global_set("$fs_global_read_epoch"),
        ],
        Some(fallback),
    ));
    body.splice(save - 1..save - 1, transfer);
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
    replace(
        module,
        raw("fs_realm_create_with_host_id", &[("$id", T::I64)], Some(T::Anyref), &[], "call $fs_realm_unsupported"),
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

/// Per-realm globals that unit code writes: the conformance hook and the
/// native WebAssembly facade's lazily allocated intrinsic bank. A test keeps
/// units' writes to per-realm globals within this list.
const UNIT_WRITTEN: &[&str] = &["$fs_test_test262_error_prototype", "$fs_web_asm_realm_state"];

/// The per-realm globals that code other than realm creation writes. A
/// global written only by functions that run only while a realm is created
/// (called, directly or not, only from `install_globals`, and never
/// referenced, exported or in a table) keeps its value from the realm's
/// full save. Raw instruction text is scanned too.
fn volatile_globals<'a>(
    module: &WatModule,
    globals: impl Iterator<Item = &'a Global>,
) -> std::collections::BTreeSet<String> {
    use std::collections::{BTreeMap, BTreeSet};
    use tarnik_ast::WatInstruction as W;
    #[derive(Default)]
    struct Facts {
        calls: BTreeSet<String>,
        taken: BTreeSet<String>,
        writes: BTreeSet<String>,
    }
    fn words(text: &str, facts: &mut Facts) {
        let mut tokens = text.split_whitespace();
        while let Some(token) = tokens.next() {
            let target = match token {
                "call" | "return_call" => &mut facts.calls,
                "ref.func" => &mut facts.taken,
                "global.set" => &mut facts.writes,
                _ => continue,
            };
            if let Some(name) = tokens.next() {
                target.insert(name.trim_matches(|c| c == '(' || c == ')').to_owned());
            }
        }
    }
    fn walk(body: &[W], facts: &mut Facts) {
        for instruction in body {
            match instruction {
                W::Call(name) | W::ReturnCall(name) => {
                    facts.calls.insert(name.to_string());
                }
                W::RefFunc(name) => {
                    facts.taken.insert(name.to_string());
                }
                W::GlobalSet(name) => {
                    facts.writes.insert(name.to_string());
                }
                W::Identifier(text) => words(text, facts),
                W::Block { instructions, .. } | W::Loop { instructions, .. } => {
                    walk(&instructions.borrow(), facts)
                }
                W::If { then, r#else } => {
                    walk(&then.borrow(), facts);
                    if let Some(other) = r#else {
                        walk(&other.borrow(), facts);
                    }
                }
                W::Try { try_block, catches, catch_all } => {
                    walk(&try_block.borrow(), facts);
                    for (_, catch) in catches {
                        walk(&catch.borrow(), facts);
                    }
                    if let Some(all) = catch_all {
                        walk(&all.borrow(), facts);
                    }
                }
                _ => {}
            }
        }
    }
    let mut facts = BTreeMap::<String, Facts>::new();
    let mut taken = BTreeSet::<String>::new();
    for function in module.functions() {
        let mut found = Facts::default();
        walk(&function.body.borrow(), &mut found);
        taken.extend(found.taken.iter().cloned());
        facts.insert(format!("${}", function.name), found);
    }
    for (_, kind, name) in &module.exports {
        if kind == "func" {
            taken.insert(name.to_string());
        }
    }
    for table in module.function_tables.values() {
        taken.extend(table.functions.iter().map(ToString::to_string));
    }
    let mut callers = BTreeMap::<&str, BTreeSet<&str>>::new();
    for (caller, found) in &facts {
        for callee in &found.calls {
            callers.entry(callee.as_str()).or_default().insert(caller.as_str());
        }
    }
    // Functions reachable from install_globals, then pruned to those that
    // nothing else reaches.
    let root = "$install_globals";
    let mut creation = BTreeSet::from([root]);
    let mut pending = vec![root];
    while let Some(name) = pending.pop() {
        for callee in facts.get(name).map(|found| &found.calls).into_iter().flatten() {
            if facts.contains_key(callee) && creation.insert(callee.as_str()) {
                pending.push(callee.as_str());
            }
        }
    }
    loop {
        let outside: Vec<&str> = creation
            .iter()
            .copied()
            .filter(|name| {
                *name != root
                    && (taken.contains(*name)
                        || callers.get(name).into_iter().flatten().any(|caller| !creation.contains(caller)))
            })
            .collect();
        if outside.is_empty() {
            break;
        }
        for name in outside {
            creation.remove(name);
        }
    }
    let realm_copies = ["$fs_realm_load", "$fs_realm_reset", "$fs_realm_save", "$fs_realm_save_all"];
    let mut volatile = BTreeSet::new();
    for global in globals {
        let name = global.name.as_str();
        let written_later = facts.iter().any(|(function, found)| {
            found.writes.contains(name)
                && !creation.contains(function.as_str())
                && !realm_copies.contains(&function.as_str())
        });
        if written_later || UNIT_WRITTEN.contains(&name) {
            volatile.insert(name.to_owned());
        }
    }
    volatile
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

/// Constant in modules that cannot create realms: the creation and entry
/// writers are replaced with stubs by `single_realm`.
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
    if module.get_function(crate::backend::DYNAMIC_COMPILE_FUNCTION).is_some() {
        install_eval_script(module, &mut install);
    }
    module.add_function(install);
    module
        .get_function_mut("install_globals")
        .context("global initializer")?
        .add_instruction(W::call("$fs_test_create_realm_install"));
    Ok(())
}

/// `__fs_test262_eval_script(probe, source)`: ScriptEvaluation of `source`
/// as a script unit (`DynamicKind::Script`) in the realm of `probe`, a
/// function of that realm; the result is the script's completion value.
/// Only a runtime that compiles code at run time has it.
fn install_eval_script(module: &mut WatModule, install: &mut WatFunction) {
    use tarnik_ast::WatInstruction as W;
    let (name, _) = module.add_data(
        "__fs_test262_eval_script".encode_utf16().flat_map(u16::to_le_bytes).collect(),
    );
    let realm = T::Ref("$Realm".into(), Nullable::True);
    let mut eval = WatFunction::new("fs_test_eval_script");
    eval.add_param("$scope", &T::Ref("$Scope".into(), Nullable::False));
    eval.add_param("$this", &T::Anyref);
    eval.add_param("$arguments", &T::Ref("$JSArgs".into(), Nullable::False));
    eval.add_param("$meta", &T::Anyref);
    eval.add_result(T::Anyref);
    eval.add_local_exact("$previous", realm);
    eval.add_local_exact("$result", T::Anyref);
    eval.add_local_exact("$error", T::Anyref);
    let script = crate::units::DynamicKind::Script as i32;
    eval.add_instructions(vec![
        W::local_get("$arguments"),
        W::i32_const(1),
        W::call("$get_arguments_element"),
        W::call("$ToString"),
        W::local_set("$result"),
        W::local_get("$arguments"),
        W::i32_const(0),
        W::call("$get_arguments_element"),
        W::call("$fs_realm_enter_probe"),
        W::local_set("$previous"),
        W::r#try(
            vec![
                W::i32_const(script),
                W::i32_const(-1),
                W::i32_const(0),
                W::call("$new_static_string"),
                W::local_get("$result"),
                W::call(format!("${}", crate::backend::DYNAMIC_COMPILE_FUNCTION)),
                W::local_set("$result"),
            ],
            vec![(
                "$JSException".into(),
                vec![
                    W::local_set("$error"),
                    W::local_get("$previous"),
                    W::call("$fs_realm_restore"),
                    W::local_get("$error"),
                    W::throw("$JSException"),
                ],
            )],
            None,
        ),
        W::local_get("$previous"),
        W::call("$fs_realm_restore"),
        W::local_get("$result"),
    ]);
    module.add_function(eval);
    let scope = || T::Ref("$Scope".into(), Nullable::False);
    install.add_instructions(vec![
        W::global_get("$global_scope"),
        W::ref_cast(scope()),
        W::i32_const(name as i32),
        W::global_get("$global_scope"),
        W::ref_cast(scope()),
        W::ref_func("$fs_test_eval_script"),
        W::ref_null_any(),
        W::call("$new_function"),
        W::i32_const(1),
        W::call("$declare_variable"),
    ]);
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

    /// Needs code compiled at run time, which only units have.
    const DYNAMIC: &str = r#"
        function check(condition, message) { if (!condition) throw new Error(message); }
        var realm = $262.createRealm();
        var other = realm.global;
        check(realm.evalScript('var x = 1; x + 1;') === 2, 'the completion value');
        check(other.x === 1 && typeof x === 'undefined', 'a script runs in its realm');
        check(realm.evalScript('(function () { return []; })')() instanceof other.Array, 'its functions');
        var C = new other.Function();
        C.prototype = null;
        check(Object.getPrototypeOf(Reflect.construct(Map, [], C)) === other.Map.prototype, 'Map default');
        check(Object.getPrototypeOf(Reflect.construct(Date, [0], C)) === other.Date.prototype, 'Date default');
        check(Object.getPrototypeOf(Reflect.construct(Function, [], C)) === other.Function.prototype,
              'dynamic function default');
        var local = function () {};
        local.prototype = null;
        check(Object.getPrototypeOf(Reflect.construct(Set, [], local)) === Set.prototype, 'one realm');
        var generator = other.eval('(0, function* () {})');
        check(Object.getPrototypeOf(generator.prototype) ===
              Object.getPrototypeOf(other.eval('(function* () {})').prototype), 'lazy prototype objects');
        var thrower = Object.getOwnPropertyDescriptor(new other.Function('"use strict"; return arguments;')(),
                                                      'callee').get;
        var error;
        try { thrower(); } catch (e) { error = e; }
        check(error instanceof other.TypeError, 'the %ThrowTypeError% of the arguments object\'s realm');
        // Suspend a plain array loop in another realm, then install return.
        // Closing it must expose that realm's iterator, at the saved position.
        var loop = other.eval('(function* (a) { for (const v of a) yield v; })');
        var iter = loop(other.eval('["a", "b"]'));
        check(iter.next().value === 'a', 'first yield');
        var proto = other.eval('Object.getPrototypeOf([][Symbol.iterator]())');
        var saved = [];
        proto.return = function () {
            saved.push(Object.getPrototypeOf(this) === proto, this.next().value);
            return {};
        };
        try {
            iter.return('done');
            for (var item of new other.Array('c', 'd')) break;
            check(saved.join() === 'true,b,true,d', 'iterator realm and cursor');
        } finally {
            delete proto.return;
        }
        print('realms ok');
    "#;

    // Weak collections of several realms share one slot pool and one key table.
    const WEAK: &str = r#"
        function check(condition, message) { if (!condition) throw new Error(message); }
        var other = $262.createRealm().global;
        var key = {}, array = [], mine = new WeakMap(), theirs = new other.WeakMap(), set = new other.WeakSet();
        mine.set(key, 'a'); theirs.set(key, 'b'); set.add(key); theirs.set(array, 'c');
        check(mine.get(key) === 'a' && theirs.get(key) === 'b' && set.has(key), 'collections of two realms share a key');
        check(WeakMap.prototype.get.call(theirs, key) === 'b', 'a method accepts another realm\'s collection');
        check(other.WeakSet.prototype.has.call(set, key), 'and the reverse');
        check(mine.get(array) === undefined && theirs.get(array) === 'c', 'keys stay distinct');
        for (var round = 0; round < 8; round++) {
          for (var i = 0; i < 200; i++) { new other.WeakSet([key, array]); new WeakMap([[key, i]]); }
          JAWSM.collectGarbage();
          check(mine.get(key) === 'a' && theirs.get(key) === 'b' && set.has(key), 'entries survive purges across realms ' + round);
        }
        var late = new other.WeakSet();
        late.add(key);
        check(late.has(key) && !new WeakSet().has(key), 'a collection created after the churn');
        print('realms ok');
    "#;

    // A fresh %RegExp.prototype% for each change, made from the main realm.
    const REGEXP: &str = r#"
        function check(condition, message) { if (!condition) throw new Error(message); }
        var hits, split = RegExp.prototype[Symbol.split];
        var changes = {
          reflect: function (proto, key, get) { Reflect.defineProperty(proto, key, { get: get }); },
          legacy: function (proto, key, get) {
            proto.__defineGetter__(key, get);
            Object.defineProperty(proto, key, { enumerable: false });
          },
          // For sticky, the last key, this restores the keys and their order.
          replace: function (proto, key, get) {
            delete proto[key];
            Object.defineProperty(proto, key, { get: get, enumerable: false, configurable: true });
          }
        };
        ['flags', 'hasIndices', 'global', 'ignoreCase', 'multiline', 'dotAll', 'unicode', 'unicodeSets', 'sticky'].forEach(function (key) {
          for (var name in changes) {
            var other = $262.createRealm().global, proto = other.RegExp.prototype;
            var theirs = new other.RegExp('-'), otherSplit = proto[Symbol.split];
            var original = Object.getOwnPropertyDescriptor(proto, key).get;
            for (var i = 0; i < 3; i++) check(otherSplit.call(theirs, 'a-b').length === 2, 'warm');
            hits = 0;
            changes[name](proto, key, function () { hits++; return original.call(this); });
            check(split.call(/-/, 'a-b').length === 2 && hits === 0, 'the main realm is unchanged');
            check(otherSplit.call(theirs, 'a-b').length === 2 && hits === 1, name + ' ' + key);
          }
        });
        print('realms ok');
    "#;

    // [[Construct]] checks a derived constructor's result after the callee's
    // context is gone, so those errors belong to the realm that constructs.
    const CONSTRUCT: &str = r#"
        function check(condition, message) { if (!condition) throw new Error(message); }
        function thrown(f) { try { f(); } catch (e) { return e; } return 'nothing thrown'; }
        var other = $262.createRealm().global;
        var value = '(0, class extends Object { constructor() { return 1; } })';
        var uninitialized = '(0, class extends Object { constructor() {} })';
        var OtherValue = other.eval(value), OtherUninitialized = other.eval(uninitialized);
        check(thrown(() => new OtherValue()) instanceof TypeError, 'a primitive result');
        check(thrown(() => new OtherUninitialized()) instanceof ReferenceError, 'this was never bound');
        check(thrown(() => Reflect.construct(OtherValue, [])) instanceof TypeError, 'Reflect.construct');
        check(thrown(() => new (class extends OtherValue {})()) instanceof TypeError, 'super() of a default constructor');
        check(thrown(() => new (class extends OtherValue { constructor() { super(); } })()) instanceof TypeError, 'super()');
        // The reverse direction, and both constructors in the other realm.
        other.Value = class extends Object { constructor() { return 1; } };
        check(other.eval('try { new Value() } catch (e) { e instanceof TypeError }') === true, 'into the main realm');
        check(thrown(() => other.eval('new ' + value)) instanceof other.TypeError, 'within the other realm');
        // The body itself runs in the constructor's realm.
        var Early = other.eval('(0, class extends Object { constructor() { this.x; } })');
        check(thrown(() => new Early()) instanceof other.ReferenceError, 'this inside the body');
        // A same-realm construct inside a cross-realm one, before and after it
        // has made a cross-realm call of its own.
        other.local = function () { return thrown(() => new OtherUninitialized()); };
        other.OtherValue = OtherValue;
        other.errors = [];
        var Outer = other.eval(`(0, class extends Object {
            constructor() {
                try { new OtherValue(); } catch (e) { errors.push(e); }
                errors.push(local());
                try { new OtherValue(); } catch (e) { errors.push(e); }
                return 1;
            }
        })`);
        check(thrown(() => new Outer()) instanceof TypeError, 'the outer construct');
        check(other.errors[0] instanceof other.TypeError && other.errors[2] instanceof other.TypeError, 'the nested constructs');
        check(other.errors[1] instanceof ReferenceError, 'a nested call back into the main realm');
        check([].concat === Array.prototype.concat && thrown(() => null.x) instanceof TypeError, 'the realm is restored');
        print('realms ok');
    "#;

    // Jobs of another realm's `finally`, drained by the main realm.
    const FINALLY: &str = r#"
        var other = $262.createRealm().global, failures = [];
        function check(condition, message) { if (!condition) failures.push(message); }
        async function turns(promise) {
            var settled = false, count = 0;
            function done() { settled = true; }
            promise.then(done, done);
            while (!settled && count < 40) { await undefined; count++; }
            return count;
        }
        // The closure form of the specification, with the promise's own realm.
        function reference(promise, onFinally) {
            var P = promise.constructor;
            return promise.then(function (value) {
                return P.resolve(onFinally()).then(function () { return value; });
            }, function (reason) {
                return P.resolve(onFinally()).then(function () { throw reason; });
            });
        }
        (async function () {
            var inner = other.Promise.resolve('inner');
            var callbacks = {
                nothing: function () {},
                sameRealm: function () { return inner; },
                mainRealm: function () { return Promise.resolve('main'); },
                thrown: function () { throw 'thrown'; }
            };
            for (var method of ['resolve', 'reject']) for (var name in callbacks) {
                var native = await turns(other.Promise[method]('v').finally(callbacks[name]));
                var closures = await turns(reference(other.Promise[method]('v'), callbacks[name]));
                check(native === closures && native < 40, method + ' ' + name + ': ' + native + ' turns, not ' + closures);
            }

            // onFinally patches its realm's `then`: the last step must find it.
            var third = $262.createRealm().global, thirdThen = third.Promise.prototype.then;
            var receivers = [], kept;
            var late = third.Promise.resolve('kept').finally(function () {
                third.Promise.prototype.then = function (a, b) {
                    receivers.push(Object.getPrototypeOf(this) === third.Promise.prototype);
                    return thirdThen.call(this, a, b);
                };
            });
            thirdThen.call(late, function (value) { kept = value; });
            for (var i = 0; i < 20; i++) await undefined;
            check(kept === 'kept', 'the outcome is ' + kept);
            check(receivers.length > 0 && receivers.every(Boolean), 'patched then: ' + receivers);

            // Turns the main realm's fast paths off for good, so it comes last.
            var calls = 0, settled = false, mainThen = Promise.prototype.then;
            Promise.prototype.then = function (a, b) { calls++; return mainThen.call(this, a, b); };
            other.Promise.resolve(1).finally(function () {}).then(function () { settled = true; });
            for (i = 0; i < 20; i++) await undefined;
            Promise.prototype.then = mainThen;
            check(settled && calls === 0, 'the main realm\'s then was called ' + calls + ' times');
            print(failures.length ? failures.join('; ') : 'realms ok');
        })().catch(function (error) { print('threw ' + error); });
    "#;

    fn request_for(source: &str) -> crate::conformance::Request {
        crate::conformance::Request {
            source: source.into(),
            harness: include_str!("../scripts/test262-bootstrap.js").into(),
            strict: false,
            raw: false,
            module: false,
            path: String::new(),
        }
    }

    fn request() -> crate::conformance::Request {
        request_for(REALMS)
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
    fn scripts_and_constructors_of_other_realms() {
        let units = crate::conformance::execute_units(&[request_for(DYNAMIC)])
            .unwrap()
            .expect("compiles as a unit");
        assert_passes(&units[0]);
    }

    #[test]
    fn derived_construct_errors_of_other_realms() {
        let units = crate::conformance::execute_units(&[request_for(CONSTRUCT)])
            .unwrap()
            .expect("compiles as a unit");
        assert_passes(&units[0]);
    }

    #[test]
    fn weak_collections_of_several_realms() {
        let requests = [request_for(WEAK)];
        let units = crate::conformance::execute_units(&requests)
            .unwrap()
            .expect("compiles as a unit");
        assert_passes(&units[0]);
        let whole = crate::conformance::compile_batch(&requests).unwrap();
        assert_passes(&crate::conformance::execute_batch(&whole.wasm, 1).unwrap()[0]);
    }

    #[test]
    fn regexp_prototype_changes_in_other_realms() {
        let requests = [request_for(REGEXP)];
        let units = crate::conformance::execute_units(&requests)
            .unwrap()
            .expect("compiles as a unit");
        assert_passes(&units[0]);
        let whole = crate::conformance::compile_batch(&requests).unwrap();
        assert_passes(&crate::conformance::execute_batch(&whole.wasm, 1).unwrap()[0]);
    }

    #[test]
    fn promise_finally_steps_of_other_realms() {
        let requests = [request_for(FINALLY)];
        let units = crate::conformance::execute_units(&requests)
            .unwrap()
            .expect("compiles as a unit");
        assert_passes(&units[0]);
        let whole = crate::conformance::compile_batch(&requests).unwrap();
        assert_passes(&crate::conformance::execute_batch(&whole.wasm, 1).unwrap()[0]);
    }

    /// The first realm registers before any second realm (and so before its
    /// own record) exists; the new realm then drains the queue.
    #[test]
    fn promise_finally_registered_before_the_second_realm() {
        let mut f = PolicyFixture::new();
        f.script(r#"
            globalThis.finallyLog = [];
            globalThis.finallyInner = Promise.resolve('inner');
            function follow(label, promise) {
                promise.then(function (v) { finallyLog.push(label + ' ok ' + v); },
                             function (e) { finallyLog.push(label + ' bad ' + e); });
            }
            follow('fulfilled', Promise.resolve('value').finally(function () { return finallyInner; }));
            follow('rejected', Promise.reject('reason').finally(function () { return finallyInner; }));
            follow('thrown', Promise.resolve('value').finally(function () { throw 'error'; }));
        "#);
        let child = f.child();
        f.script("if (finallyLog.length !== 0) throw new Error('the jobs ran too early');");
        let probe = f.get(child, "Object");
        let previous = f.call("func/fs_realm_enter_probe", &[probe])[0];
        f.script(r#"
            globalThis.childCalls = 0;
            globalThis.childThen = Promise.prototype.then;
            Promise.prototype.then = function (a, b) { childCalls++; return childThen.call(this, a, b); };
        "#);
        f.call("func/fs_promise_drain", &[]);
        // Also after the callback that throws.
        let running = f.global();
        assert!(wasmtime::Rooted::ref_eq(&f.store, running.unwrap_anyref().unwrap(), child.unwrap_anyref().unwrap()).unwrap(),
            "the draining realm must be running again");
        f.script("if (childCalls !== 0) throw new Error('the draining realm\\'s then was called ' + childCalls + ' times');");
        f.call("func/fs_realm_restore", &[previous]);
        f.script(r#"
            var finallyResult = finallyLog.sort().join();
            if (finallyResult !== 'fulfilled ok value,rejected bad reason,thrown bad error') throw new Error(finallyResult);
        "#);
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
        for shared in [
            "$symbols",
            "$symbol_iterator",
            "$thenables",
            "$current_function",
            "$fs_realm",
            "$fs_cross_construct",
            "$fs_field_caches",
            "$fs_define_key_static",
            "$fs_define_key_text",
            "$fs_query_other_static",
        ] {
            assert!(!values.contains(&shared), "{shared} must be agent-wide");
        }
        assert_eq!(scalars.len(), super::REALM_SCALARS.len());
        if std::env::var_os("OFFSCRIPT_REALMS_DEBUG").is_some() {
            eprintln!("per-realm values ({}): {values:?}", values.len());
            eprintln!("per-realm scalars: {scalars:?}");
            let mut globals: Vec<_> = module.globals.values().filter(|g| g.mutable).collect();
            globals.sort_by(|a, b| a.name.cmp(&b.name));
            for global in globals {
                let owner = if values.contains(&global.name.as_str()) || scalars.contains(&global.name.as_str()) { "realm" } else { "agent" };
                eprintln!("realm-inventory\t{}\t{owner}\t{:?}", global.name, global.ty);
            }
        }
    }

    #[cfg(target_os="linux")]
    mod admission_study { include!("realms/admission_study.rs"); }
    #[cfg(target_os="linux")]
    mod name_workloads { include!("realms/name_workloads.rs"); }

    // This fixture drives the Browser runtime directly, without a DOM adapter
    // or the Test262 runner. Host compilation is trusted script loading, not eval.
    struct PolicyFixture {
        store: wasmtime::Store<crate::host::Host>,
        runtime: wasmtime::Instance,
    }
    // Current thread's user-mode hardware instruction counter. Only opt-in
    // Linux performance probes require access to the PMU.
    #[cfg(target_os = "linux")]
    fn instruction_counter() -> std::fs::File {
        use std::os::fd::FromRawFd;
        // perf_event_attr v0, PERF_TYPE_HARDWARE, PERF_COUNT_HW_INSTRUCTIONS.
        let mut attr = [0u64; 8];
        attr[0] = 64u64 << 32;
        attr[1] = 1;
        attr[5] = (1 << 5) | (1 << 6);
        let fd = unsafe { libc::syscall(libc::SYS_perf_event_open, attr.as_ptr(), 0, -1, -1, 8) };
        assert!(fd >= 0, "perf_event_open: {}", std::io::Error::last_os_error());
        unsafe { std::fs::File::from_raw_fd(fd as i32) }
    }
    #[cfg(target_os = "linux")]
    fn instructions(counter: &mut std::fs::File) -> u64 {
        use std::io::Read;
        let mut bytes = [0; 8];
        counter.read_exact(&mut bytes).unwrap();
        u64::from_ne_bytes(bytes)
    }
    impl PolicyFixture {
        fn new() -> Self { Self::with_options(Default::default()) }
        fn with_options(options: crate::JavascriptOptions) -> Self {
            Self::with_imports(options, |_| {})
        }
        fn with_imports(options: crate::JavascriptOptions, imports: impl FnOnce(&mut wasmtime::Linker<crate::host::Host>)) -> Self {
            use crate::units::{Variant, testing};
            let linked = testing::linked(Variant::Browser, options);
            Self::with_module(options, &linked.module, imports)
        }
        fn with_module(options: crate::JavascriptOptions, module: &wasmtime::Module, imports: impl FnOnce(&mut wasmtime::Linker<crate::host::Host>)) -> Self {
            use crate::units::Variant;
            let mut linker = crate::host::linker(module.engine()).unwrap();
            // Browser bridges are deliberately inert: the probes use only JS.
            linker.alias("wasi_snapshot_preview1", "fd_write", "bowser_console_v1", "fd_write").unwrap();
            for ns in ["bowser_document_v1", "bowser_page_io_v1"] {
                linker.func_wrap(ns, "call", |_: i32, _: i32, _: i32, _: i32| -> i32 { 0 }).unwrap();
            }
            linker.func_wrap("bowser_document_v1", "console", |_id: i32, _: i32| {
                #[cfg(target_os="linux")]
                name_workloads::trace_define_mark(_id);
            }).unwrap();
            linker.func_wrap("bowser_document_v1", "authorize_trusted_staged", |_: i32, _: i32, _: i32, _: i32| -> i32 { 0 }).unwrap();
            linker.func_wrap("bowser_document_v1", "authorize_trusted_sink", |_: i32, _: i32| -> i32 { 0 }).unwrap();
            linker.func_wrap("bowser_document_v1", "trusted_script_next", |_: i64, _: i32, _: i32| -> i32 { -1 }).unwrap();
            linker.func_wrap("bowser_document_v1", "trusted_script_finish", |_: i64, _: i32, _: i32, _: i32| -> i32 { 0 }).unwrap();
            imports(&mut linker);
            let mut store = wasmtime::Store::new(module.engine(), crate::host::Host::default());
            store.set_epoch_deadline(1);
            #[cfg(target_os = "linux")]
            let probe = std::env::var_os("OFFSCRIPT_PAGE_START_PROBE").map(|_| {
                let mut counter = instruction_counter();
                let rss = crate::load_timings::resident().0;
                let before = instructions(&mut counter);
                (counter, before, rss)
            });
            let runtime = linker.instantiate(&mut store, module).unwrap();
            crate::dynamic::enable(&mut store, runtime, Variant::Browser, options).unwrap();
            store.data_mut().embedded.enable_lazy_profiling(true);
            runtime.get_typed_func::<(), ()>(&mut store, "func/fs_runtime_start").unwrap().call(&mut store, ()).unwrap();
            let mut fixture = Self { store, runtime };
            fixture.call("page_init", &[]);
            #[cfg(target_os = "linux")]
            if let Some((mut counter, before, rss)) = probe {
                eprintln!("Browser Store start {} instructions, RssAnon {} -> {} KiB",
                    instructions(&mut counter) - before, rss, crate::load_timings::resident().0);
            }
            fixture.script("__offscriptTTInstall(function(x){return x}, function(x){return x});");
            fixture
        }
        fn call(&mut self, name: &str, args: &[wasmtime::Val]) -> Vec<wasmtime::Val> {
            let f = self.runtime.get_func(&mut self.store, name).unwrap_or_else(|| panic!("missing {name}"));
            let mut out = vec![wasmtime::Val::null_any_ref(); f.ty(&self.store).results().len()];
            f.call(&mut self.store, args, &mut out).unwrap_or_else(|e| panic!("{name}: {e:#}"));
            out
        }
        fn script(&mut self, text: &str) {
            // Explicit modes avoid mutating process environment inside parallel tests.
            if let Ok(threshold) = std::env::var("OFFSCRIPT_TIER_THRESHOLD") {
                let threshold = if threshold == "inf" { u32::MAX } else { threshold.parse().unwrap() };
                let policy = crate::lazy::LazyOptions { tier_threshold: Some(threshold), batch_bytes: 1, ..Default::default() };
                let unit = crate::dynamic::compile_lazy_script_unit(&mut self.store, text, 0, &policy).unwrap();
                let module = crate::units::quick_module(self.store.engine(), &unit.unit.wasm).unwrap();
                let entry = crate::dynamic::link_lazy_script_unit(&mut self.store, &unit, &module).unwrap();
                entry.call(&mut self.store, &[], &mut [wasmtime::Val::null_any_ref()]).unwrap_or_else(|e| self.script_error(e, text));
            } else {
                let unit = crate::dynamic::compile_script_unit(&mut self.store, text).unwrap();
                let module = crate::units::quick_module(self.store.engine(), &unit.wasm).unwrap();
                let entry = crate::dynamic::link_script_unit(&mut self.store, &unit, &module).unwrap();
                entry.call(&mut self.store, &[], &mut [wasmtime::Val::null_any_ref()]).unwrap_or_else(|e| self.script_error(e, text));
            }
        }
        fn script_error(&mut self, error: wasmtime::Error, text: &str) -> ! {
            let exception = wasmtime::AsContextMut::as_context_mut(&mut self.store).take_pending_exception();
            let mut message = String::new();
            if let Some(exception) = exception {
                let value = exception.field(&mut self.store, 0).unwrap();
                let p = self.call("page_alloc", &[wasmtime::Val::I32(65536)])[0].unwrap_i32();
                let n = self.call("func/br_encode", &[value, wasmtime::Val::I32(p)])[0].unwrap_i32();
                let memory = self.runtime.get_memory(&mut self.store, "memory").unwrap();
                message = String::from_utf8_lossy(&memory.data(&self.store)[p as usize..(p+n) as usize]).into_owned();
            }
            panic!("script: {message}\n{error:#}\n{text}");
        }
        fn text(&mut self, text: &str) -> wasmtime::Val {
            let p=self.call("page_alloc", &[wasmtime::Val::I32(text.len() as i32)])[0].unwrap_i32();
            self.runtime.get_memory(&mut self.store,"memory").unwrap().write(&mut self.store,p as usize,text.as_bytes()).unwrap();
            self.call("func/br_decode", &[wasmtime::Val::I32(p),wasmtime::Val::I32(text.len() as i32)])[0]
        }
        fn module_url(&mut self) -> String {
            let key=self.text("shared-policy-key");
            let empty=self.text("");
            let value=self.call("func/fs_dynamic_compile", &[wasmtime::Val::I32(7 | (8 << 8)), key, empty])[0];
            let p=self.call("page_alloc", &[wasmtime::Val::I32(65536)])[0].unwrap_i32();
            let n=self.call("func/br_encode", &[value,wasmtime::Val::I32(p)])[0].unwrap_i32();
            let memory=self.runtime.get_memory(&mut self.store,"memory").unwrap();
            String::from_utf8_lossy(&memory.data(&self.store)[p as usize..(p+n) as usize]).into_owned()
        }
        fn get(&mut self, object: wasmtime::Val, key: &str) -> wasmtime::Val {
            let bytes = key.as_bytes();
            let p = self.call("page_alloc", &[wasmtime::Val::I32(bytes.len() as i32)])[0].unwrap_i32();
            self.runtime.get_memory(&mut self.store, "memory").unwrap().write(&mut self.store, p as usize, &bytes).unwrap();
            let key = self.call("func/br_decode", &[wasmtime::Val::I32(p), wasmtime::Val::I32(bytes.len() as i32)])[0];
            self.call("func/get_property_value_str", &[object, key])[0]
        }
        fn global(&mut self) -> wasmtime::Val {
            self.runtime.get_global(&mut self.store, "global/global_this").unwrap().get(&mut self.store)
        }
        fn expose(&mut self, name: &str, value: wasmtime::Val) {
            let global = self.global();
            // Decode an ordinary string with the existing bridge, then define
            // a property in the currently entered realm.
            let bytes = name.as_bytes();
            let p = self.call("page_alloc", &[wasmtime::Val::I32(bytes.len() as i32)])[0].unwrap_i32();
            self.runtime.get_memory(&mut self.store, "memory").unwrap().write(&mut self.store, p as usize, &bytes).unwrap();
            let key = self.call("func/br_decode", &[wasmtime::Val::I32(p), wasmtime::Val::I32(bytes.len() as i32)])[0];
            self.call("func/set_property_value_str", &[global, key, value]);
        }
        fn child(&mut self) -> wasmtime::Val {
            let child = self.call("func/fs_realm_create", &[])[0];
            let probe = self.get(child, "Object");
            let previous = self.call("func/fs_realm_enter_probe", &[probe])[0];
            self.call("func/fs_realm_restore", &[previous]);
            child
        }
    }

    // These functions live in the runtime image and are installed anew in each
    // realm. A page unit can also call one with an object from another realm.
    const QUERY_PRELUDE: &str = r#"
        globalThis.self = globalThis.window = globalThis;
        globalThis.qHolder = {__proto__:null, has:Object.prototype.hasOwnProperty,
            own:Object.hasOwn, descriptor:Object.getOwnPropertyDescriptor};
        globalThis.qKeys = ['queryApple','queryBerry'].map(s => [s.slice(0,3),s.slice(3)].join(''));
        const descriptor = Object.create(null);
        descriptor.value = 17;
        const fields = Object.create(null);
        fields.queryApple = descriptor;
        globalThis.qRecord = Object.create(null, fields);
        globalThis.qMember = function(o,k){return k in o};
        globalThis.qOwn = function(o,k){return qHolder.has.call(o,k)};
        globalThis.qCheck = function(ok,label){if(!ok) throw Error(label)};
        globalThis.qGlobal = function(g,k,present){
            qCheck(qMember(g,k) === present, 'in ' + k);
            qCheck(qOwn(g,k) === present, 'has.call ' + k);
            qCheck(qHolder.own(g,k) === present, 'hasOwn ' + k);
            qCheck((qHolder.descriptor(g,k) !== undefined) === present, 'descriptor ' + k);
        };
        globalThis.qDeleted = function(){};
        qGlobal(globalThis,'qDeleted',true);
        delete globalThis.qDeleted;
    "#;

    fn typed_page_query_checks(f: &mut PolicyFixture, child: wasmtime::Val) {
        fn page(f: &mut PolicyFixture, source: &str) {
            let policy = crate::lazy::LazyOptions { tier_threshold: Some(10_000), ..Default::default() };
            let unit = crate::dynamic::compile_lazy_script_unit(&mut f.store, source, 0, &policy).unwrap();
            let module = crate::units::quick_module(f.store.engine(), &unit.unit.wasm).unwrap();
            let entry = crate::dynamic::link_lazy_script_unit(&mut f.store, &unit, &module).unwrap();
            entry.call(&mut f.store, &[], &mut [wasmtime::Val::null_any_ref()])
                .unwrap_or_else(|error| f.script_error(error, source));
        }
        let other = crate::embedding::create_realm(&mut f.store, f.runtime, 789).unwrap();
        let other = wasmtime::Val::AnyRef(other);
        f.expose("otherPage", other);
        for realm in [child, other] {
            let probe = f.get(realm, "Object");
            let parent = f.call("func/fs_realm_enter_probe", &[probe])[0];
            f.call("func/bp_install", &[]);
            f.script("__offscriptTTInstall(function(x){return x},function(x){return x});");
            f.call("func/fs_realm_restore", &[parent]);
        }
        page(f, r#"
            const qr=globalThis,qc=frame,qs=otherPage;
            for (const keys of [g => g.qKeys, g => g.Function("return ['queryApple','queryBerry']")()]) {
                for (const [here, away] of [[qr,qc], [qc,qs], [qs,qr]]) {
                    const [present] = keys(here), [, absent] = keys(away);
                    qCheck(here.qMember(here.qRecord,present),'initial member');
                    qCheck(!away.qMember(away.qRecord,absent),'other member');
                    qCheck(here.qMember(here.qRecord,present),'member after realm switch');
                }
            }
            qCheck(qHostField(42,'title')===undefined,'typed call then field read');
            for(const g of [qr,qc,qs]){
                const source="['qDeleted','__pageHost_pair','queryNeverDefined'].every(k=>!(k in globalThis))";
                qCheck(g.eval(source) && g.Function('return '+source)(),'dynamic membership');
            }
            qr.queryRootOnly=1;
            for(const test of [qr.qGlobal,qc.qGlobal,qs.qGlobal])
                for(const g of [qr,qc,qs,qc,qr]) test(g.window,'queryRootOnly',g.self===qr);
            qc.eval("Object.defineProperty(globalThis,'queryToggle',{value:42,configurable:true})");
            qGlobal(qc,'queryToggle',true);
            qCheck(qc.eval("delete globalThis.queryToggle"),'delete in owner');
            qGlobal(qc,'queryToggle',false);
            Object.defineProperty(qc,'queryToggle',{value:7,configurable:true}); qGlobal(qc,'queryToggle',true);
            qCheck(qc.pair.call(null,3)===4 && qc.realmId()===456,'pair and realm');
            qGlobal(qr,'queryLaterVar',false); qGlobal(qr,'queryLaterFn',false);
        "#);
        page(f, "var queryLaterVar; function queryLaterFn(){}");
        page(f, r#"
            qGlobal(qr,'queryLaterVar',true); qGlobal(qr,'queryLaterFn',true);
            qGlobal(qc,'queryLaterVar',false); qGlobal(qs,'queryLaterFn',false);
        "#);
        page(f, r#"
            let visible=true, probes=0;
            const collection=new Proxy({},{
                has(_,key){ ++probes; return visible && key==='0' },
                getOwnPropertyDescriptor(_,key){
                    ++probes;
                    if(visible && key==='0') return {value:17,configurable:true};
                }
            });
            for(visible of [true,false,true]){
                qCheck(qc.qMember(Object.create(collection),'0')===visible,'prototype trap');
                qCheck(qs.qOwn(collection,'0')===visible,'own trap');
                qCheck(!!qr.qHolder.descriptor(collection,'0')===visible,'descriptor trap');
            }
            qCheck(probes===9,'one trap per query');
            let hostError;
            try { frame.qHostField(1,'title') } catch(e) { hostError=e }
            qCheck(hostError instanceof frame.SyntaxError,'typed exception realm');

            let observed=0;
            globalThis.onReaction=()=>{
                frame.qGlobal(frame,'qDeleted',false);
                ++observed;
            };
            qCheck(react(15)===15 && observed===1 && realmId()===123,'host re-entry');
            function invoke(f,o){ return f.call(o,'leaf') }
            function identity(x){return this.id + x}
            const receiver={id:'root-'}, wrapped=new Proxy(identity,{});
            function checkInvoke(){
                qCheck(invoke(wrapped,receiver)==='root-leaf','proxy call');
                qCheck(invoke(qc.qHolder.has,{leaf:0}),'borrowed method');
            }
            checkInvoke();
        "#);
        f.store.data_mut().embedded.take_lazy_totals();
        crate::dynamic::take_tier_up_totals(&mut f.store);
        page(f, "for(let i=0;i<10005;++i) checkInvoke()");
        crate::dynamic::finish_tier_up(&mut f.store).unwrap();
        let compiled = f.store.data_mut().embedded.take_lazy_totals().heat_promotions;
        let installed = crate::dynamic::take_tier_up_totals(&mut f.store).installations;
        assert!(compiled > 0 || installed > 0, "exercise the call site after tier-up");
        page(f, "checkInvoke()");
    }

    // One compiler configuration per process. Test the real freeze point while
    // allowing the other library tests to keep their ordinary Browser runtime.
    #[test]
    fn browser_typed_bindings() {
        use crate::browser::typed::{self, Binding, Scalar::*};
        if std::env::var_os("OFFSCRIPT_TYPED_CHILD").is_none() {
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "realms::tests::browser_typed_bindings",
                    "--nocapture",
                ])
                .env("OFFSCRIPT_TYPED_CHILD", "1")
                .status()
                .unwrap();
            assert!(status.success());
            let legacy = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "realms::tests::browser_typed_bindings"])
                .env("OFFSCRIPT_TYPED_CHILD", "1").env("OFFSCRIPT_TYPED_LEGACY", "1").status().unwrap();
            assert!(legacy.success());
            return;
        }
        const OPS: &[Binding] = &[
            Binding { name: "attrwrite", params: &[Handle,String], results: &[] },
            Binding { name: "void1", params: &[Number], results: &[] },
            Binding { name: "void4", params: &[Handle, Number, Number, Number], results: &[] },
            Binding { name: "void8", params: &[Handle, Number, Number, Number, Number, Number, Number, Number], results: &[] },
            Binding { name: "number", params: &[Handle], results: &[Number] },
            Binding { name: "parent", params: &[Handle], results: &[Handle] },
            Binding { name: "flag", params: &[Handle], results: &[Boolean] },
            Binding { name: "nullret", params: &[Handle], results: &[Null] },
            Binding { name: "undefret", params: &[Handle], results: &[Undefined] },
            Binding { name: "widekey", params: &[I32,Handle,Boolean,Number,I32,I32,I32,I32], results: &[Boolean] },
            Binding { name: "realmleafconst", params: &[], results: &[Handle] },
            Binding { name: "voidhandle", params: &[Handle], results: &[] },
            Binding { name: "realmcaller", params: &[], results: &[Handle] },
            Binding { name: "realmconst", params: &[], results: &[Handle] },
            Binding { name: "legacyrealm", params: &[], results: &[Handle] },
            Binding { name: "discardpair", params: &[Handle], results: &[I32,I32] },
            Binding { name: "edges", params: &[], results: &[I32,Handle,Boolean,Null,Undefined,Number,Number,I32] },
            Binding { name: "mixed", params: &[Boolean,I32], results: &[Null,Boolean,I32,Undefined] },

            Binding {
                name: "count",
                params: &[Handle],
                results: &[I32],
            },
            Binding {
                name: "attr",
                params: &[Handle, String],
                results: &[StringOrNull],
            },
            Binding {
                name: "pair",
                params: &[Handle],
                results: &[I32, I32],
            },
            Binding {
                name: "node",
                params: &[Handle],
                results: &[Handle, I32, Boolean, Number, I32, I32, I32],
            },
            Binding {
                name: "realm",
                params: &[],
                results: &[Handle],
            },
            Binding {
                name: "react",
                params: &[I32],
                results: &[I32, I32],
            },
            Binding {
                name: "collect",
                params: &[],
                results: &[],
            },
            Binding {
                name: "values",
                params: &[Number, Boolean, Null, Undefined, StringOrNull],
                results: &[Number],
            },
        ];
        const INSTALL: &str = r#"
                globalThis.attrwrite=function(h,s){__pageHost_attrwrite(h,s);return h};
                globalThis.controlAttrwrite=function(h,s){return h};
                globalThis.void1=function(a){return __pageHost_void1(a)};
                globalThis.void4=function(a,b,c,d){return __pageHost_void4(a,b,c,d)};
                globalThis.void8=function(a,b,c,d,e,f,g,h){return __pageHost_void8(a,b,c,d,e,f,g,h)};
                globalThis.controlVoid1=function(a){};
                globalThis.controlVoid4=function(a,b,c,d){};
                globalThis.controlVoid8=function(a,b,c,d,e,f,g,h){};
                globalThis.number=function(h){return __pageHost_number(h)};
                globalThis.controlNumber=function(h){return 0.5};
                globalThis.parent=function(h){return __pageHost_parent(h)};
                globalThis.controlParent=function(h){return h};
                globalThis.flag=function(h){return __pageHost_flag(h)};
                globalThis.controlFlag=function(h){return true};
                globalThis.nullret=function(h){return __pageHost_nullret(h)};
                globalThis.controlNullret=function(h){return null};
                globalThis.undefret=function(h){return __pageHost_undefret(h)};
                globalThis.controlUndefret=function(h){};
                globalThis.realm=function(){return __pageHost_realm()};
                globalThis.widekey=function(){return __pageHost_widekey(-7,9007199254740991,true,-0,4,5,6,7)};
                globalThis.realmleafconst=function(){return __pageHost_realmleafconst()};
                globalThis.voidhandle=function(h){__pageHost_voidhandle(h);return h};
                globalThis.controlVoidhandle=function(h){return h};
                globalThis.realmcaller=function(){return __pageHost_realmcaller()};
                globalThis.realmconst=function(){return __pageHost_realmconst()};
                globalThis.legacyrealm=function(){return __pageHost_legacyrealm()};
                globalThis.controlRealm=globalThis.controlRealmcaller=globalThis.controlRealmconst=globalThis.controlRealmleafconst=globalThis.controlLegacyrealm=function(){return 123};
                globalThis.discardpair=function(h){__pageHost_discardpair(h);return h};
                globalThis.controlDiscardpair=function(h){return h};
                globalThis.pairdrop=function(h){__pageHost_pair(h);return h};
                globalThis.controlPairdrop=function(h){return h};
                globalThis.edges=function(){__pageHost_edges();return __pageHost_edges$0()===-2147483648 &&
                    __pageHost_edges$1()===9007199254740991 && __pageHost_edges$2()===false &&
                    __pageHost_edges$3()===null && __pageHost_edges$4()===undefined &&
                    Object.is(__pageHost_edges$5(),-0) && Number.isNaN(__pageHost_edges$6()) && __pageHost_edges$7()===2147483647};
                globalThis.mixed=function(b,i){__pageHost_mixed(b,i);return __pageHost_mixed$0()===null &&
                    __pageHost_mixed$1()===b && __pageHost_mixed$2()===i && __pageHost_mixed$3()===undefined};
                globalThis.count = function(h){return __pageHost_count(h)};
                globalThis.attr = function(h,s){return __pageHost_attr(h,s)};
                globalThis.pair = function(h){__pageHost_pair(h);return __pageHost_pair$0()+__pageHost_pair$1()};
                globalThis.node = function(h){__pageHost_node(h);return __pageHost_node$0()+__pageHost_node$1()+__pageHost_node$2()+__pageHost_node$3()+__pageHost_node$4()+__pageHost_node$5()+__pageHost_node$6()};
                globalThis.realmId = function(){return __pageHost_realm()};
                globalThis.react = function(i){__pageHost_react(i);return __pageHost_react$0()+__pageHost_react$1()};
                globalThis.collect = function(){__pageHost_collect()};
                globalThis.values = function(n,b,s){return __pageHost_values(n,b,null,undefined,s)};
                globalThis.burst = function(h){
                    __pageHost_count(h); __pageHost_count(h); __pageHost_count(h); __pageHost_count(h);
                    __pageHost_count(h); __pageHost_count(h); __pageHost_count(h); return __pageHost_count(h);
                };
                globalThis.evalOrder = function(){
                    let calls=0;
                    try { __pageHost_values({},++calls===1,null,undefined,null) } catch(e) { if(!(e instanceof TypeError))throw e }
                    return __pageHost_count(2147483648) === -2147483648 ? calls : -1;
                };
                globalThis.controlCount = function(h){return h};
                globalThis.controlAttr = function(h,s){return 'value'};
                globalThis.controlPair = function(h){return h+1};
                globalThis.controlNode = function(h){return h+1+true+0.5+4+5+6};
                globalThis.oldCount = function(h){return JSON.parse(__offscriptDocument(JSON.stringify(['count',h])))};
                globalThis.oldAttr = function(h,s){return JSON.parse(__offscriptDocument(JSON.stringify(['attr',h,s])))};
                globalThis.oldPair = function(h){var a=JSON.parse(__offscriptDocument(JSON.stringify(['pair',h])));return a[0]+a[1]};
                globalThis.oldNode = function(h){var a=JSON.parse(__offscriptDocument(JSON.stringify(['node',h])));return a[0]+a[1]+a[2]+a[3]+a[4]+a[5]+a[6]};
            "#;
        let direct = std::env::var_os("OFFSCRIPT_TYPED_LEGACY").is_none();
        let query_fixture = direct && std::env::var_os("OFFSCRIPT_TYPED_BENCH").is_none();
        let packed = direct && std::env::var_os("OFFSCRIPT_TEXT_BEFORE").is_none();
        const TEXT_OPS: &[&str] = &["getText", "labelText", "putText", "putKey", "getStatus", "fieldsText", "getKeyed"];
        const NAMES: &[&str] = &["title", "value"];
        let (ops, install): (&'static [Binding], &'static str) = if direct {
            let mut ops = OPS.to_vec();
            ops.extend([
                Binding {
                    name: "getText",
                    params: &[Handle, String],
                    results: &[StringOrNull],
                },
                Binding {
                    name: "labelText",
                    params: &[Handle],
                    results: &[String],
                },
                Binding {
                    name: "putText",
                    params: &[Handle, String, String],
                    results: &[],
                },
                Binding {
                    name: "putKey",
                    params: &[Handle, String],
                    results: &[],
                },
            ]);
            if packed {
                ops.push(Binding {
                    name: "getStatus",
                    params: &[Handle, String],
                    results: &[I32, StringOrNull],
                });
            }
            if packed {
                ops.push(Binding {
                    name: "getKeyed",
                    params: &[Handle, String],
                    results: &[StringOrNull],
                });
                ops.push(Binding {
                    name: "fieldsText",
                    params: &[Handle, StringOrNull],
                    results: &[Boolean, StringOrNull, Handle, Number],
                });
            }
            let mut source = INSTALL.to_owned();
            if query_fixture {
                source.push_str(r#"
                    globalThis.qHostField = function(handle, key) {
                        const answer = __pageHost_attr(handle, key);
                        return answer.value;
                    };
                "#);
            }
            source.push_str(
                r#"
            globalThis.gettext=function(h,n){return __pageHost_getText(h,n)};
            globalThis.labeltext=function(h){return __pageHost_labelText(h)};
            globalThis.puttext=function(h,n,v){__pageHost_putText(h,n,v);return h};
            globalThis.putkey=function(h,n){__pageHost_putKey(h,n);return h};
            globalThis.controlGettext=function(h,n){return 'value'};
            globalThis.controlLabeltext=function(h){return 'value'};
            globalThis.controlPuttext=function(h,n,v){return h};
            globalThis.controlPutkey=function(h,n){return h};
            globalThis.controlGetstatus=globalThis.controlGettext;
        "#,
            );
            for (name, units, unit) in [
                ("L5", 5, "a"),
                ("L32", 32, "a"),
                ("L256", 256, "a"),
                ("W5", 5, "\\ud8d8"),
                ("W32", 32, "\\ud8d8"),
                ("W256", 256, "\\ud8d8"),
            ] {
                source.push_str(&format!(
                    "globalThis.control{name}=function(h,n){{return '{}'}};",
                    unit.repeat(units)
                ));
            }
            source.push_str("globalThis.controlNullText=function(h,n){return null};");
            if packed {
                source.push_str(r#"
            globalThis.getkeyed=function(h,n){return __pageHost_getKeyed(h,n)};
            globalThis.getstatus=function(h,n){return __pageHost_getStatus(h,n)};
            globalThis.getstatususe=function(h,n){const v=__pageHost_getStatus(h,n);return __pageHost_getStatus$0()===0?v:null};
            globalThis.fieldstext=function(h,n){let v=__pageHost_fieldsText(h,n);
                return __pageHost_fieldsText$0() && __pageHost_fieldsText$1()===v &&
                    __pageHost_fieldsText$2()===h && Object.is(__pageHost_fieldsText$3(),-0) && v===n};
            globalThis.outcome=function(h,n){__pageHost_getStatus(h,n);let s=__pageHost_getStatus$0(),v=__pageHost_getStatus$1();return [s,v]};
        "#);
            }
            (ops.leak(), source.leak())
        } else {
            (OPS, INSTALL)
        };
        if query_fixture {
            crate::browser::page::configure_bindings(&[QUERY_PRELUDE]).unwrap();
        }
        for _ in 0..2 {
            if packed {
                typed::configure_text(
                    ops,
                    install,
                    &["realm", "widekey", "getStatus", "getKeyed"],
                    TEXT_OPS,
                    NAMES,
                )
                .unwrap();
            } else if direct {
                typed::configure_direct(ops, install, &["realm", "widekey"]).unwrap();
            } else {
                typed::configure(ops, install).unwrap();
            }
        }
        assert!(typed::configure(&[], "").is_err());
        let snapshot = crate::dynamic::ScriptSnapshot::independent(
            crate::units::Variant::Browser,
            Default::default(),
            "1".into(),
        );
        let mut bytes = snapshot.encode().unwrap();
        assert!(crate::dynamic::ScriptSnapshot::decode(&bytes).is_ok());
        bytes.pop();
        assert!(crate::dynamic::ScriptSnapshot::decode(&bytes).is_err());
        fn count(mut c: wasmtime::Caller<'_,crate::host::Host>, h: i64) -> wasmtime::Result<i32> {
            match h {
                0 => typed::throw_error(&mut c,"RangeError","invalid handle"),
                1 => typed::throw_error(&mut c,"NodeError","removed"),
                4 => typed::throw_error(&mut c,"AccessError",&format!("\u{feff}{}", "ß".repeat(257))),
                _ => Ok(h as i32),
            }
        }
        fn leaf_count(h: i64) -> Option<i32> {
            (!matches!(h, 0 | 1 | 4 | 5)).then_some(h as i32)
        }
        let callback = std::sync::Arc::new(std::sync::OnceLock::<wasmtime::Func>::new());
        let fixture = || {
            let options = if query_fixture {
                crate::JavascriptOptions {
                    host_fetch: true, web_fetch: Some(true), web_fetch_browser_rules: true,
                    web_headers: Some(true), web_blob: Some(true), web_form_data: Some(true),
                    web_abort: Some(true), web_events: Some(true), web_streams: true,
                    web_url: true, text_codecs: true, web_clone: true, ..Default::default()
                }
            } else { Default::default() };
            PolicyFixture::with_imports(options, |linker| {
                type Caller<'a> = wasmtime::Caller<'a, crate::host::Host>;
                use typed::{IMPORT_MODULE as NS, Reply};
                // This linker instantiates exactly one runtime. Keep its Memory
                // handle, never its base address, across grows/collections.
                let cached = std::sync::Arc::new(std::sync::OnceLock::new());
                let memory = move |c: &mut Caller<'_>| {
                    *cached.get_or_init(|| c.get_export("memory").unwrap().into_memory().unwrap())
                };
                let reaction = callback.clone();
                let slow_count = move |mut c: Caller<'_>, h: i64| {
                    if h == 5 {
                        reaction.get().unwrap().call(&mut c, &[], &mut [wasmtime::Val::null_any_ref()])?;
                    }
                    count(c, h)
                };
                if std::env::var_os("OFFSCRIPT_TYPED_STOCK").is_some() {
                    linker.func_wrap(NS, "count", count).unwrap();
                } else if direct {
                    typed::link_with_caller(
                        linker,
                        "count",
                        |h: u64| leaf_count(h as i64),
                        move |c, h| slow_count(c, h as i64),
                    )
                    .unwrap();
                } else {
                    typed::link_handle_i32(linker, "count", leaf_count, slow_count).unwrap();
                }
                typed::link(linker, "realmleafconst", |()| 123u64).unwrap();
                if direct {
                    assert!(typed::link_with_caller(linker, "pair", |_: i32| Some(2i32), |_, _| Ok(3)).is_err());
                    typed::link(
                        linker,
                        "widekey",
                        |(r, i, h, b, v, a, c, d, e): (
                            typed::CallingRealm,
                            i32,
                            u64,
                            bool,
                            f64,
                            i32,
                            i32,
                            i32,
                            i32,
                        )| {
                            r.0 == u64::MAX
                                && (i, h, b, v.to_bits(), a, c, d, e)
                                    == (-7, 9007199254740991, true, (-0.0f64).to_bits(), 4, 5, 6, 7)
                        },
                    )
                    .unwrap();
                    typed::link(linker, "voidhandle", |h: u64| {
                        std::hint::black_box(h);
                    })
                    .unwrap();
                } else {
                    linker
                        .func_wrap(NS, "widekey", |_: i32, _: i64, _: i32, _: f64, _: i32, _: i32, _: i32, _: i32| 0i32)
                        .unwrap();
                    linker
                        .func_wrap(NS, "voidhandle", |_: Caller, h: i64| {
                            std::hint::black_box(h);
                        })
                        .unwrap();
                }
                typed::link(linker, "void1", |v: f64| {
                    std::hint::black_box(v);
                })
                .unwrap();
                typed::link(linker, "void4", |v: (u64, f64, f64, f64)| {
                    std::hint::black_box(v);
                })
                .unwrap();
                typed::link(linker, "void8", |v: (u64, f64, f64, f64, f64, f64, f64, f64)| {
                    std::hint::black_box(v);
                })
                .unwrap();
                typed::link(linker, "number", |_: u64| 0.5f64).unwrap();
                typed::link(linker, "parent", |h: u64| h).unwrap();
                typed::link(linker, "flag", |_: u64| true).unwrap();
                typed::link(linker, "nullret", |_: u64| typed::Null).unwrap();
                typed::link(linker, "undefret", |_: u64| typed::Undefined).unwrap();
                if direct {
                    type Value = Option<wasmtime::Rooted<wasmtime::AnyRef>>;
                    fn sample(h: u64) -> typed::ShortText<'static> {
                        use typed::ShortText::*;
                        let (n, wide) = match h & !1 {
                            32 => (32, false),
                            64 => (32, true),
                            256 => (256, false),
                            512 => (256, true),
                            10 => (5, true),
                            _ => (5, false),
                        };
                        if h == 0 {
                            return Null;
                        }
                        if h == 2 {
                            return Latin1(&[b'x'; 257]);
                        }
                        if h == 6 {
                            return Latin1(b"");
                        }
                        if h == 7 {
                            return Latin1(b"missing");
                        }
                        if h == 8 {
                            return Latin1(b"denied");
                        }
                        if h == 9 {
                            return Latin1(b"\0\xff");
                        }
                        if wide {
                            Utf16Le(if h & 1 == 0 {
                                &[0xd8; 512][..2 * n]
                            } else {
                                &[0xdc; 512][..2 * n]
                            })
                        } else if h == 17 {
                            Latin1(b"value")
                        } else {
                            Latin1(if h & 1 == 0 {
                                &[b'a'; 256][..n]
                            } else {
                                &[b'b'; 256][..n]
                            })
                        }
                    }
                    let value = std::sync::Arc::new(std::sync::OnceLock::<
                        wasmtime::OwnedRooted<wasmtime::AnyRef>,
                    >::new());
                    let pre = std::sync::Arc::new(std::sync::OnceLock::<typed::Strings>::new());
                    let ordinary = move |c: &mut Caller<'_>, h: u64| -> wasmtime::Result<Value> {
                        let rt = c.offscript_instance();
                        let alloc = pre.get_or_init(|| typed::Strings::new(&mut *c, rt).unwrap());
                        if h == 17 {
                            return Ok(Some(
                                value
                                    .get_or_init(|| alloc.cache(&mut *c, rt, sample(h)).unwrap())
                                    .to_rooted(c),
                            ));
                        }
                        match sample(h) {
                            typed::ShortText::Null => Ok(None),
                            typed::ShortText::Latin1(b) => alloc.latin1(c, b),
                            typed::ShortText::Utf16Le(b) => alloc.utf16_le(c, b),
                        }
                    };
                    if packed {
                        for getter in ["getText", "getKeyed"] {
                            let r = ordinary.clone();
                            let m = memory.clone();
                            typed::link_text(
                                linker,
                                getter,
                                |_, h, a: &mut typed::TextCall<1>| {
                                    if h == 17 && a.name(0) == Some(0) {
                                        return a.set(typed::ShortText::Latin1(b"value"));
                                    }
                                    let known = a
                                        .name(0)
                                        .map(|n| n == 0)
                                        .or_else(|| a.read(0, |s| s.eq_ascii(b"title")))?;
                                    a.set(sample(if known { h } else { 0 }))
                                },
                                move |c, _, h, [arg]| {
                                    let mem = m(c);
                                    let known = match arg {
                                        typed::TextArgument::Name(n) => n == 0,
                                        _ => arg.read(c, mem, |s| s.eq_ascii(b"title"))?,
                                    };
                                    Ok(((), r(c, if known { h } else { 0 })?))
                                },
                            )
                            .unwrap();
                        }
                        let r = ordinary.clone();
                        typed::link_text(
                            linker,
                            "labelText",
                            |_, h, a: &mut typed::TextCall<0>| a.set(sample(h)),
                            move |c, _, h, []| Ok(((), r(c, h)?)),
                        )
                        .unwrap();
                        typed::link_text(
                            linker,
                            "putText",
                            |_, h, a: &mut typed::TextCall<2>| {
                                let key = a
                                    .name(0)
                                    .map(|id| id == 0)
                                    .or_else(|| a.read(0, |s| s.eq_ascii(b"title")))?;
                                let val = a
                                    .name(1)
                                    .map(|id| id == 1)
                                    .or_else(|| a.read(1, |s| s.eq_ascii(b"value")))?;
                                std::hint::black_box((h, key, val));
                                Some(())
                            },
                            |_, _, _, _| Ok(((), None)),
                        )
                        .unwrap();
                        typed::link_text(
                            linker,
                            "putKey",
                            |_, h, a: &mut typed::TextCall<1>| {
                                let key = a
                                    .name(0)
                                    .map(|id| id == 0)
                                    .or_else(|| a.read(0, |s| s.eq_ascii(b"title")))?;
                                std::hint::black_box((h, key));
                                Some(())
                            },
                            |_, _, _, _| Ok(((), None)),
                        )
                        .unwrap();
                        typed::link_text(
                            linker, "fieldsText",
                            |_, h, a: &mut typed::TextCall<1>| {
                                let present = a.read(0, |s| !matches!(s, typed::ShortText::Null))?;
                                a.set(if present { typed::ShortText::Latin1(b"title") } else { typed::ShortText::Null })?;
                                Some((true, h, -0.0))
                            },
                            |_, _, _, _| wasmtime::bail!("unexpected fallback"),
                        ).unwrap();
                        let cb = callback.clone();
                        let m = memory.clone();
                        typed::link_text(
                            linker,
                            "getStatus",
                            |realm, h, a: &mut typed::TextCall<1>| {
                                if h == 17 && a.name(0) == Some(0) {
                                    a.set(typed::ShortText::Latin1(b"value"))?;
                                    return Some(0);
                                }
                                if h == 99 || h == 98 {
                                    return None;
                                }
                                let key = a
                                    .name(0)
                                    .map(|id| id == 0)
                                    .or_else(|| a.read(0, |s| s.eq_ascii(b"title")))?;
                                let status = if !key {
                                    1
                                } else {
                                    match h {
                                        0 => 1,
                                        1 => 2,
                                        3 => 3,
                                        _ => 0,
                                    }
                                };
                                std::hint::black_box(realm);
                                a.set(if status == 0 {
                                    sample(h)
                                } else {
                                    typed::ShortText::Null
                                })?;
                                Some(status)
                            },
                            move |c, realm, h, [arg]| {
                                if h == 98 {
                                    return typed::throw_error(c, "AccessError", "denied");
                                }
                                if h == 99 {
                                    cb.get().unwrap().call(
                                        &mut *c,
                                        &[],
                                        &mut [wasmtime::Val::null_any_ref()],
                                    )?;
                                    c.gc(None)?;
                                    if let typed::TextArgument::Borrowed { .. } = arg {
                                        let mem = m(c);
                                        assert!(arg.read(c, mem, |s| s.eq_ascii(b"title"))?);
                                    }
                                }
                                let name_ok = match arg {
                                    typed::TextArgument::Name(id) => id == 0,
                                    _ => { let mem = m(c); arg.read(c, mem, |s| s.eq_ascii(b"title"))? }
                                };
                                let status = match (name_ok, h) {
                                    (false, _) | (_, 0) => 1,
                                    (_, 1) => 2,
                                    (_, 3) => 3,
                                    _ => 0,
                                };
                                let value = if status == 0 { ordinary(c, h)? } else { None };
                                Ok((if h == 99 { realm.0 as i32 } else { status }, value))
                            },
                        )
                        .unwrap();
                    } else {
                        let m = memory.clone();
                        let r = ordinary.clone();
                        linker
                            .func_wrap(
                                NS,
                                "getText",
                                move |mut c: Caller,
                                      h: i64,
                                      a: Option<wasmtime::Rooted<wasmtime::ArrayRef>>,
                                      p: i32,
                                      n: i32| {
                                    let mem = m(&mut c);
                                    let known =
                                        typed::with_string(&mut c, mem, a, p, n, |s| s.eq_ascii(b"title"))?;
                                    r(&mut c, if known { h as u64 } else { 0 })
                                },
                            )
                            .unwrap();
                        linker
                            .func_wrap(NS, "labelText", move |mut c: Caller, h: i64| {
                                ordinary(&mut c, h as u64)
                            })
                            .unwrap();
                        let m = memory.clone();
                        linker
                            .func_wrap(
                                NS,
                                "putKey",
                                move |mut c: Caller,
                                      h: i64,
                                      a: Option<wasmtime::Rooted<wasmtime::ArrayRef>>,
                                      p: i32,
                                      n: i32|
                                      -> wasmtime::Result<()> {
                                    let mem = m(&mut c);
                                    std::hint::black_box((
                                        h,
                                        typed::with_string(&mut c, mem, a, p, n, |s| s.eq_ascii(b"title"))?,
                                    ));
                                    Ok(())
                                },
                            )
                            .unwrap();
                        let m = memory.clone();
                        linker
                            .func_wrap(
                                NS,
                                "putText",
                                move |mut c: Caller,
                                      h: i64,
                                      a: Option<wasmtime::Rooted<wasmtime::ArrayRef>>,
                                      p: i32,
                                      n: i32,
                                      b: Option<wasmtime::Rooted<wasmtime::ArrayRef>>,
                                      q: i32,
                                      k: i32|
                                      -> wasmtime::Result<()> {
                                    let mem = m(&mut c);
                                    std::hint::black_box((
                                        h,
                                        typed::with_string(&mut c, mem, a, p, n, |s| s.eq_ascii(b"title"))?,
                                        typed::with_string(&mut c, mem, b, q, k, |s| s.eq_ascii(b"value"))?,
                                    ));
                                    Ok(())
                                },
                            )
                            .unwrap();
                    }
                }
                let mem = memory.clone();
                let allocators = std::sync::OnceLock::<typed::Strings>::new();
                let cached_value = std::sync::OnceLock::<wasmtime::OwnedRooted<wasmtime::AnyRef>>::new();
                let cached_backing = std::sync::OnceLock::new();
                let reply =
                    move |mut c: Caller, h: i64, known: bool, len: usize| -> wasmtime::Result<typed::TextResult> {
                        if h == 0 {
                            return Ok(None);
                        }
                        if h == 1 {
                            return typed::throw_error(&mut c, "SyntaxError", "host error");
                        }
                        let rt = c.offscript_instance();
                        let strings = allocators.get_or_init(|| typed::Strings::new(&mut c, rt).unwrap());
                        if h == 2 {
                            return strings.latin1(&mut c, &[0; 257]);
                        }
                        if known {
                            if h == 21 {
                                let cached = cached_backing.get_or_init(|| {
                                    strings.latin1(&mut c, b"value").unwrap().unwrap().to_owned_rooted(&mut c).unwrap()
                                });
                                return Ok(Some(cached.to_rooted(&mut c)));
                            }
                            if direct && h != 18 {
                                let cached = cached_value.get_or_init(|| {
                                    strings.cache(&mut c, rt, typed::ShortText::Latin1(b"value")).unwrap()
                                });
                                return Ok(Some(cached.to_rooted(&mut c)));
                            }
                            strings.latin1(&mut c, b"value")
                        } else {
                            let [lo, hi] = (len as u16).to_le_bytes();
                            strings.utf16_le(&mut c, &[lo, hi, 0, 0xd8])
                        }
                    };
                let write_mem = memory.clone();
                if direct {
                    linker
                        .func_wrap(
                            NS,
                            "attrwrite",
                            move |mut c: Caller,
                                  h: i64,
                                  array: Option<wasmtime::Rooted<wasmtime::ArrayRef>>,
                                  p: i32,
                                  n: i32|
                                  -> wasmtime::Result<()> {
                                if h == 19 {
                                    return Ok(());
                                }
                                let memory = write_mem(&mut c);
                                if h == 20 {
                                    assert!(array.is_some(), "flat input was staged");
                                }
                                typed::with_string(&mut c, memory, array, p, n, |s| {
                                    if h == 20 {
                                        assert!(matches!(s, typed::ShortText::Utf16Le([0, 1, 0, 0xd8])));
                                    }
                                    std::hint::black_box(s.eq_ascii(b"title"));
                                })
                            },
                        )
                        .unwrap();
                    linker
                        .func_wrap(
                            NS,
                            "attr",
                            move |mut c: Caller,
                                  h: i64,
                                  backing: Option<wasmtime::Rooted<wasmtime::ArrayRef>>,
                                  p: i32,
                                  len: i32| {
                                if h == 19 {
                                    return reply(c, h, true, 5);
                                }
                                let memory = mem(&mut c);
                                let (known, n) = typed::with_string(&mut c, memory, backing, p, len, |text| {
                                    (text.eq_ascii(b"title"), text.len_units().unwrap())
                                })?;
                                reply(c, h, known, n)
                            },
                        )
                        .unwrap();
                    typed::link(linker, "edges", |()| (i32::MIN, 9007199254740991u64, false,
                        typed::Null, typed::Undefined, -0.0f64, f64::NAN, i32::MAX)).unwrap();
                    typed::link(linker, "discardpair", |h: u64| (h as i32, 1i32)).unwrap();
                    typed::link(linker, "pair", |h: u64| (h as i32, 1i32)).unwrap();
                    typed::link(linker, "node", |h: u64| (h, 1i32, true, 0.5f64, 4i32, 5i32, 6i32)).unwrap();
                    typed::link(linker, "mixed", |(b, i): (bool, i32)| (typed::Null, b, i, typed::Undefined)).unwrap();
                    typed::link(linker, "realm", |id: typed::CallingRealm| id.0).unwrap();
                    let cb = callback.clone();
                    typed::link_with_caller(
                        linker,
                        "react",
                        |_: i32| None,
                        move |mut c: Caller, i| {
                            cb.get().unwrap().call(&mut c, &[], &mut [wasmtime::Val::null_any_ref()])?;
                            Ok((i, 0i32))
                        },
                    )
                    .unwrap();
                    typed::link_with_caller(linker, "collect", |()| None, |mut c: Caller, ()| c.gc(None)).unwrap();
                } else {
                    linker
                        .func_wrap(NS, "attrwrite", move |mut c: Caller, h: i64, p: i32, n: i32| {
                            if h == 19 {
                                return;
                            }
                            let memory = write_mem(&mut c);
                            std::hint::black_box(
                                typed::string_units(memory.data(&c), p, n).unwrap().eq("title".encode_utf16()),
                            );
                        })
                        .unwrap();
                    linker
                        .func_wrap(NS, "attr", move |mut c: Caller, h: i64, p: i32, len: i32| {
                            if h == 19 {
                                return reply(c, h, true, 5);
                            }
                            let memory = mem(&mut c);
                            let known =
                                typed::string_units(memory.data(&c), p, len).unwrap().eq("title".encode_utf16());
                            reply(c, h, known, len as usize)
                        })
                        .unwrap();
                    let edge_mem = memory.clone();
                    linker.func_wrap(NS,"edges", move |mut c: Caller, ptr: i32| {
                        let mut fields = Reply::at(edge_mem(&mut c).data_mut(&mut c),ptr).unwrap();
                        fields.i32(0,i32::MIN);
                        fields.handle(1,9007199254740991);
                        fields.boolean(2,false);
                        fields.number(5,-0.0);
                        fields.number(6,f64::NAN);
                        fields.i32(7,i32::MAX);
                    }).unwrap();
                    let mem = memory.clone();
                    linker
                        .func_wrap(NS, "mixed", move |mut c: Caller, b: i32, i: i32, p: i32| {
                            let mut r = Reply::at(mem(&mut c).data_mut(&mut c), p).unwrap();
                            r.boolean(1, b != 0);
                            r.i32(2, i);
                        })
                        .unwrap();
                    // This probe never reads either field. Select the no-write and
                    // write paths of the same Rust closure using different inputs.
                    for (op, fields) in [("pair", 2), ("node", 7), ("discardpair", 2)] {
                        let mem = memory.clone();
                        linker
                            .func_wrap(NS, op, move |mut c: Caller, h: i64, p: i32| {
                                if op == "discardpair" && h == 16 {
                                    return;
                                }
                                let mut r = Reply::at(mem(&mut c).data_mut(&mut c), p).unwrap();
                                if fields == 2 {
                                    r.i32(0, h as i32);
                                    r.i32(1, 1);
                                } else {
                                    r.handle(0, h as u64);
                                    r.i32(1, 1);
                                    r.boolean(2, true);
                                    r.number(3, 0.5);
                                    r.i32(4, 4);
                                    r.i32(5, 5);
                                    r.i32(6, 6);
                                }
                            })
                            .unwrap();
                    }
                    linker
                        .func_wrap(NS, "realm", |mut c: Caller| typed::calling_realm(&mut c).unwrap() as i64)
                        .unwrap();
                    let cb = callback.clone();
                    let mem = memory.clone();
                    linker
                        .func_wrap(NS, "react", move |mut c: Caller, i: i32, out: i32| -> wasmtime::Result<()> {
                            cb.get().unwrap().call(&mut c, &[], &mut [wasmtime::Val::null_any_ref()])?;
                            let mut r = Reply::at(mem(&mut c).data_mut(&mut c), out).unwrap();
                            r.i32(0, i);
                            r.i32(1, 0);
                            Ok(())
                        })
                        .unwrap();
                    linker.func_wrap(NS, "collect", |mut c: Caller| c.gc(None)).unwrap();
                }
                linker
                    .func_wrap(NS, "realmcaller", |mut c: Caller| typed::calling_realm(&mut c).unwrap() as i64)
                    .unwrap();
                linker.func_wrap(NS, "realmconst", |_: Caller| 123i64).unwrap();
                linker
                    .func_wrap(NS, "legacyrealm", |mut c: Caller| {
                        let rt = c.offscript_instance();
                        crate::embedding::current_realm_id(&mut c, rt).unwrap() as i64
                    })
                    .unwrap();
                if direct {
                    linker
                        .func_wrap(
                            NS,
                            "values",
                            |n: f64,
                             b: i32,
                             null: i32,
                             undef: i32,
                             _: Option<wasmtime::Rooted<wasmtime::ArrayRef>>,
                             _: i32,
                             len: i32| {
                                assert_eq!((null, undef, len), (2, 0, -1));
                                if b == 1 { n } else { -n }
                            },
                        )
                        .unwrap();
                } else {
                    linker
                        .func_wrap(NS, "values", |n: f64, b: i32, null: i32, undef: i32, _: i32, len: i32| {
                            assert_eq!((null, undef, len), (2, 0, -1));
                            if b == 1 { n } else { -n }
                        })
                        .unwrap();
                }
                linker.allow_shadowing(true);
                linker
                    .func_wrap(
                        "bowser_document_v1",
                        "call",
                        move |mut c: Caller, p: i32, n: i32, out: i32, cap: i32| {
                            let m = memory(&mut c);
                            let data = m.data_mut(&mut c);
                            let args: serde_json::Value =
                                serde_json::from_slice(&data[p as usize..][..n as usize]).unwrap();
                            let h = args[1].as_i64().unwrap();
                            let result = match args[0].as_str().unwrap() {
                                "count" => serde_json::json!(h),
                                "attr" if h != 0 && args[2].as_str() == Some("title") => serde_json::json!("value"),
                                "attr" => serde_json::Value::Null,
                                "pair" => serde_json::json!([h, 1]),
                                "node" => serde_json::json!([h, 1, true, 0.5, 4, 5, 6]),
                                _ => unreachable!(),
                            };
                            let mut writer =
                                std::io::Cursor::new(&mut data[out as usize..][..cap as usize]);
                            serde_json::to_writer(&mut writer, &result).unwrap();
                            writer.position() as i32
                        },
                    )
                    .unwrap();
            })
        };
        let mut f = fixture();
        crate::embedding::set_realm_id(&mut f.store, f.runtime, 123).unwrap();
        f.script(r#"
                function check(x){if(!x)throw Error('typed host assertion')}
                check(void1(1)===undefined && void4(1,2,3,4)===undefined && void8(1,2,3,4,5,6,7,8)===undefined);
                check(nullret(3)===null && undefret(3)===undefined && parent(9007199254740991)===9007199254740991);
                check(edges() && mixed(true,-2147483648) && mixed(false,2147483647) && number(7)===0.5 && flag(7));
                check(realm()===123 && legacyrealm()===123);
                globalThis.flatTitle=['ti','tle'].join('');
                check(attrwrite(20,['\u0100','\ud800'].join(''))===20);
                check(count(2147483647)===2147483647 && count(2147483648)===-2147483648 && count(9007199254740991)===-1);
                check(count(42)===42 && attr(42,'title')==='value' && attr(0,'title')===null);
                check(attr(42,['ti','tle'].join(''))==='value');
                check(attr(42,('x'.repeat(64)+'title'+'y'.repeat(64)).slice(64,69))==='value');
                check(attr(42,'a'.repeat(256))==='\u0100\ud800');
                check(attr(42,'')==='\u0000\ud800');
                var failed=0;try{attr(42,'a'.repeat(257))}catch(e){failed+=e instanceof RangeError}
                try{count(0)}catch(e){failed+=e instanceof RangeError && e.message==='invalid handle'}
                try{count(1)}catch(e){failed+=e instanceof Error && e.name==='NodeError' && e.message==='removed'}
                for(const h of [-1,1.25,NaN,Infinity,9007199254740992,'2']){try{count(h)}catch(e){failed+=e instanceof TypeError}}
                try{attr(1,'test')}catch(e){failed+=e instanceof SyntaxError && e.message==='host error'}
                try{attr(2,'test')}catch(e){failed+=e instanceof RangeError}
                try{count(4)}catch(e){failed+=e.name==='AccessError' && e.message==='\ufeff'+'ß'.repeat(257)}
                check(failed===12 && evalOrder()===1);
                check(pair(2)===3 && node(3)===20.5 && node(9007199254740991)>9007199254740991);
                check(oldCount(17)===count(17) && oldAttr(17,'title')===attr(17,'title'));
                check(oldPair(17)===pair(17) && oldNode(17)===node(17));
                check(values(Infinity,false,null)===-Infinity && Object.is(values(-0,true,null),-0));
                check(typeof __pageHost_count==='undefined' && !('__pageHost_node$0' in globalThis));
                globalThis.__pageHost_count=()=>99;
                check(__pageHost_count(42)===99 && count(42)===42);
                check(count.toString().includes('[native code]') && realmId()===123);
            "#);
        if direct {
            crate::embedding::set_realm_id(&mut f.store, f.runtime, u64::MAX).unwrap();
            f.script("check(widekey())");
            crate::embedding::set_realm_id(&mut f.store, f.runtime, 123).unwrap();
        }
        let child = wasmtime::Val::AnyRef(
            crate::embedding::create_realm(&mut f.store, f.runtime, 456).unwrap(),
        );
        f.expose("frame", child);
        f.script("check(frame.realmId()===456 && frame.realmcaller()===456 && realmcaller()===123 && realmId()===123 && frame.count(3)===3 && typeof frame.__pageHost_count==='undefined');");
        let unit = crate::dynamic::compile_script_unit(&mut f.store, "onReaction();").unwrap();
        let module = crate::units::quick_module(crate::units::testing::engine(), &unit.wasm).unwrap();
        callback
            .set(crate::dynamic::link_script_unit(&mut f.store, &unit, &module).unwrap())
            .unwrap();
        if query_fixture {
            typed_page_query_checks(&mut f, child);
        }
        f.script(r#"
                var token={};globalThis.onReaction=function(){frame.collect();check(realmId()===123);frame.node(11);};
                function keepAlive(){let held={v:17};let n=react(23);return n+held.v}check(keepAlive()===40);
                globalThis.onReaction=function(){frame.collect();throw token};var caught;
                try{react(3)}catch(e){caught=e}check(caught===token && realmId()===123 && count(3)===3);
            "#);
        if std::env::var_os("OFFSCRIPT_TYPED_STOCK").is_none() {
            f.script(r#"
                caught=null;try{count(5)}catch(e){caught=e}check(caught===token && realmId()===123);
                globalThis.onReaction=function(){frame.collect();frame.node(11);frame.pair(19)};
                function scalarKeepsRoot(){const v={x:17};return count(5)+v.x}check(scalarKeepsRoot()===22);
            "#);
        }
        if packed {
            f.script(r#"
                // Equal tiny result keys and equal long-result prefixes in different realms.
                check(labeltext(7)==='missing');
                check(frame.labeltext(8)==='denied');
                const tiny = labeltext(8); if(tiny!=='denied') throw Error('tiny text: '+tiny);
                check(labeltext(256)==='a'.repeat(256));
                check(frame.labeltext(32)==='a'.repeat(32));
                const flat = labeltext(32); if(flat!=='a'.repeat(32)) throw Error('flat text length: '+flat.length);
                check(gettext(17,'title')==='value' && gettext(17,flatTitle)==='value' && gettext(17,'other')===null);
                check(labeltext(32)==='a'.repeat(32) && labeltext(256)==='a'.repeat(256));
                check(labeltext(64).charCodeAt(31)===0xd8d8 && labeltext(513).charCodeAt(255)===0xdcdc);
                for(let h of [0,1,3,17,256]){let a=outcome(h,'title');check(a[0]===(h===0?1:h===1?2:h===3?3:0));check(a[1]===gettext(h===1||h===3?0:h,'title'))}
                let textOversized=false;try{labeltext(2)}catch(e){textOversized=e instanceof RangeError}check(textOversized);
                globalThis.onReaction=function(){frame.collect();frame.outcome(32,'title')};
                let outer=outcome(99,flatTitle);check(outer[0]===123 && outer[1]==='b'.repeat(5));
                try{outcome(98,'title');check(false)}catch(e){check(e.name==='AccessError' && e.message==='denied')}
                check(outcome(6,'title')[1]==='' && outcome(7,'title')[1]==='missing' && outcome(8,'title')[1]==='denied');
                check(labeltext(9).charCodeAt(0)===0 && labeltext(9).charCodeAt(1)===255);
                let previous=labeltext(512); check(labeltext(513)!==previous && previous.charCodeAt(255)===0xd8d8);
                globalThis.onReaction=function(){frame.collect();throw token};let textThrown;
                try{outcome(99,flatTitle)}catch(e){textThrown=e}check(textThrown===token);
                check(typeof __pageHost_getStatus==='undefined');
                check(fieldstext(9007199254740991,null) && fieldstext(17,'title'));
            "#);
        }
        #[cfg(feature = "http")]
        if packed {
            use wasmtime::CallHook;
            let transitions = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let seen = transitions.clone();
            f.store.call_hook(move |_, event| {
                if matches!(event, CallHook::CallingHost | CallHook::ReturningFromHost) {
                    seen.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                }
                Ok(())
            });
            f.script("check(gettext(32,flatTitle)==='a'.repeat(32) && gettext(33,flatTitle)==='b'.repeat(32));check(outcome(512,'title')[1].charCodeAt(255)===0xd8d8)");
            assert!(transitions.load(std::sync::atomic::Ordering::Relaxed) >= 6);
            f.store.call_hook(|_, _| Ok(()));
        }
        let mut worker = fixture();
        worker.script("if(realmId()!==0 || pair(8)!==9 || typeof __pageHost_count!=='undefined')throw Error('worker installation');");
        if packed {
            worker.script("if(!fieldstext(17,null) || outcome(17,'title')[1]!=='value' || typeof __pageHost_getStatus!=='undefined')throw Error('worker text installation')");
        }
        worker.script(INSTALL);
        worker.script("var privateDenied=false;try{count(3)}catch(e){privateDenied=e instanceof ReferenceError}if(!privateDenied)throw Error('installer text conferred authority');");
        #[cfg(target_os = "linux")]
        if std::env::var_os("OFFSCRIPT_TYPED_BENCH").is_some() {
            let promoted = std::env::var("OFFSCRIPT_TIER_THRESHOLD").as_deref() == Ok("2");
            if promoted {
                crate::dynamic::enable_background_tier_up_workers(
                    &mut f.store,
                    64,
                    1,
                    true,
                    crate::units::script_module,
                )
                .unwrap();
            }
            // The optional debugger probe stops on the next Wasm entry. It
            // runs before warm-up and outside both PMU counter reads.
            fn trace_module(label: &str, module: &wasmtime::Module) {
                if std::env::var_os("OFFSCRIPT_TYPED_TRACE").is_none() { return; }
                #[inline(never)]
                extern "C" fn typed_trace_entry(pcs: *const usize, n: usize, label: *const u8, len: usize) {
                    std::hint::black_box((pcs, n, label, len));
                }
                let pcs: Vec<_> = module.functions().map(|f| module.text().as_ptr() as usize + f.offset).collect();
                typed_trace_entry(pcs.as_ptr(), pcs.len(), label.as_ptr(), label.len());
            }
            let mut counter = instruction_counter();
            eprintln!("page-host native layout ArrayType={} GcArrayLayout={} TextCall1={}",
                std::mem::size_of::<wasmtime::ArrayType>(),
                std::mem::size_of::<wasmtime_environ::GcArrayLayout>(),
                std::mem::size_of::<typed::TextCall<1>>());
            // Same Rust import, same Store, direct call from a plain Wasm loop.
            // Comparing to a Wasm identity function separates the host adapter
            // from JavaScript call protocol and argument/result representation.
            for label in ["identity", "import", "plain", "caller_plain", "result", "caller_result", "leaf"] {
                let target = if label == "identity" {
                    "(func $op (param i64) (result i32) local.get 0 i32.wrap_i64)"
                } else {
                    "(import \"bench\" \"count\" (func $op (param i64) (result i32)))"
                };
                let engine=crate::units::testing::engine();
                let module=wasmtime::Module::new(engine,format!(
                    "(module {target} (func (export \"run\") (param $h i64) (param $n i32) (result i32) (local $sum i32)
                       loop $next local.get $sum local.get $h call $op i32.add local.set $sum
                       local.get $n i32.const 1 i32.sub local.tee $n br_if $next end local.get $sum))")).unwrap();
                let mut linker=wasmtime::Linker::new(engine);
                type Caller<'a> = wasmtime::Caller<'a, crate::host::Host>;
                match label {
                    "plain" => { linker.func_wrap("bench", "count", |h: i64| h as i32).unwrap(); }
                    "caller_plain" => { linker.func_wrap("bench", "count", |_: Caller, h: i64| h as i32).unwrap(); }
                    "result" => { linker.func_wrap("bench", "count", |h: i64| -> wasmtime::Result<i32> { Ok(h as i32) }).unwrap(); }
                    "caller_result" => { linker.func_wrap("bench", "count", |_: Caller, h: i64| -> wasmtime::Result<i32> { Ok(h as i32) }).unwrap(); }
                    "leaf" => { linker.offscript_scalar_i64_i32("bench", "count", leaf_count, count).unwrap(); }
                    _ => { linker.func_wrap("bench", "count", count).unwrap(); }
                };
                let instance=linker.instantiate(&mut f.store,&module).unwrap();
                let run=instance.get_typed_func::<(i64,i32),i32>(&mut f.store,"run").unwrap();
                trace_module(label, &module);
                assert_eq!(run.call(&mut f.store,(17,8)).unwrap(),136);
                let n=65536;
                let before=instructions(&mut counter);
                assert_eq!(run.call(&mut f.store,(17,n)).unwrap(),17*n);
                eprintln!("page-host raw {label} {} instructions/call",(instructions(&mut counter)-before)/n as u64);
            }
            // Identical Wasm driver, no JS or string work. A live array
            // exercises root creation on input and raw exposure on output.
            for (sig, param, value, result) in [
                ("i32-i32", "i32", "i32.const 1", "i32"),
                ("ref-i32", "arrayref", "global.get $a", "i32"),
                ("ref-null", "arrayref", "global.get $a", "anyref"),
                ("ref-ref", "arrayref", "global.get $a", "anyref"),
            ] {
                let engine = crate::units::testing::engine();
                let module = wasmtime::Module::new(
                    engine,
                    format!(
                        r#"(module
                (type $bytes (array (mut i8)))
                (import "bench" "op" (func $op (param {param}) (result {result})))
                (global $a (ref $bytes) (array.new_fixed $bytes 0))
                (func (export "run") (param $n i32)
                  loop $next {value} call $op drop local.get $n i32.const 1 i32.sub
                  local.tee $n br_if $next end))"#
                    ),
                )
                .unwrap();
                let mut linker = wasmtime::Linker::<crate::host::Host>::new(engine);
                type A = Option<wasmtime::Rooted<wasmtime::ArrayRef>>;
                type V = Option<wasmtime::Rooted<wasmtime::AnyRef>>;
                match sig {
                    "i32-i32" => linker.func_wrap("bench", "op", |v: i32| std::hint::black_box(v)),
                    "ref-i32" => linker.func_wrap("bench", "op", |v: A| {
                        i32::from(std::hint::black_box(v).is_some())
                    }),
                    "ref-null" => linker.func_wrap("bench", "op", |v: A| -> V {
                        std::hint::black_box(v);
                        None
                    }),
                    _ => linker.func_wrap("bench", "op", |v: A| -> V {
                        std::hint::black_box(v).map(Into::into)
                    }),
                }
                .unwrap();
                let instance = linker.instantiate(&mut f.store, &module).unwrap();
                let run = instance
                    .get_typed_func::<i32, ()>(&mut f.store, "run")
                    .unwrap();
                run.call(&mut f.store, 8).unwrap();
                let before = instructions(&mut counter);
                run.call(&mut f.store, 65536).unwrap();
                eprintln!(
                    "page-host raw {sig} {} instructions/call",
                    (instructions(&mut counter) - before) / 65536
                );
            }
            for packed in [false, true] {
                let engine = crate::units::testing::engine();
                let (results, consume) = if packed {
                    ("i64", "local.tee $both i32.wrap_i64 local.get $both i64.const 32 i64.shr_u i32.wrap_i64")
                } else {
                    ("i32 i32", "")
                };
                let module = wasmtime::Module::new(
                    engine,
                    format!(
                        r#"(module
                (import "bench" "revision" (func $op (param i64) (result {results})))
                (func (export "run") (param $h i64) (param $n i32) (result i32) (local $sum i32) (local $both i64)
                  loop $next local.get $sum local.get $h call $op {consume} i32.add i32.add local.set $sum
                  local.get $n i32.const 1 i32.sub local.tee $n br_if $next end local.get $sum))"#
                    ),
                )
                .unwrap();
                let mut linker = wasmtime::Linker::<crate::host::Host>::new(engine);
                use wasmtime::{ValRaw, ValType};
                let ret = if packed { vec![ValType::I64] } else { vec![ValType::I32; 2] };
                let ty = wasmtime::FuncType::new(engine, [ValType::I64], ret);
                // SAFETY: the Wasm signature above selects exactly the slots written here.
                unsafe {
                    linker
                        .offscript_scalar_import(
                            "bench",
                            "revision",
                            ty,
                            move |p| {
                                let a = (*p).get_i64() as u32;
                                if packed {
                                    p.write(ValRaw::u64(u64::from(a) | (1u64 << 32)))
                                } else {
                                    p.write(ValRaw::u32(a));
                                    p.add(1).write(ValRaw::i32(1))
                                }
                                true
                            },
                            |_, _| unreachable!(),
                        )
                        .unwrap();
                }
                let instance = linker.instantiate(&mut f.store, &module).unwrap();
                let run = instance.get_typed_func::<(i64, i32), i32>(&mut f.store, "run").unwrap();
                assert_eq!(run.call(&mut f.store, (17, 8)).unwrap(), 144);
                let before = instructions(&mut counter);
                assert_eq!(run.call(&mut f.store, (17, 65536)).unwrap(), 18 * 65536);
                eprintln!(
                    "page-host raw pair-packed={packed} {} instructions/call",
                    (instructions(&mut counter) - before) / 65536
                );
            }
            for (name, args, extra) in [
                ("Count", "17", ""),
                ("Attr", "17,'title'", ".length"),
                ("AttrMiss", "0,'title'", "===null"),
                ("AttrHit", "17,'title'", "===null"),
                ("Pair", "17", ""),
                ("Node", "17", ""),
                ("Void1","1","===undefined"),("Void4","17,2,3,4","===undefined"),
                ("Void8","17,2,3,4,5,6,7,8","===undefined"),
                ("Number","17",""),("Parent","17",""),("Flag","17",""),
                ("Nullret","17","===null"),("Undefret","17","===undefined"),
                ("Realm","",""),("Realmcaller","",""),("Realmleafconst","",""),("Voidhandle","17",""),("Realmconst","",""),("Legacyrealm","",""),
                ("Pairdrop","17",""),("PairNoWrite","16",""),("Discardpair","17",""),
                ("AttrSkipRead","19,'title'",".length"),("AttrBacking","21,'title'",".length"),
                ("AttrFlatSkip","19,flatTitle",".length"),("Attrwrite","17,'title'",""),
                ("AttrWriteSkip","19,'title'",""),("AttrWriteFlat","17,flatTitle",""),("AttrFresh","18,'title'",".length"),("AttrFlat","17,flatTitle",".length"),
                ("Gettext","17,'title'",".length"),("FlatText","17,flatTitle",".length"),
                ("NullText","0,'title'","===null"),
                ("LongHit","512,'title'",".length"),("L5","4+(i&1),'title'",".length"),("L32","32+(i&1),'title'",".length"),("L256","256+(i&1),'title'",".length"),
                ("W5","10+(i&1),'title'",".length"),("W32","64+(i&1),'title'",".length"),("W256","512+(i&1),'title'",".length"),
                ("Labeltext","17",".length"),("Puttext","17,'title','value'",""),("Putflat","17,'title',flatTitle",""),("Putkey","17,'title'",""),
                ("Getkeyed","17,'title'",".length"), ("Getstatus","17,'title'",".length"),
                ("Getstatususe","17,'title'",".length"),
                ("Burst", "17", ""),
            ] {
                // Identical null tests isolate the incremental string result
                // cost above the same import and short-string input.
                if !direct && matches!(name,"Gettext"|"FlatText"|"NullText"|"LongHit"|"L5"|"L32"|"L256"|"W5"|"W32"|"W256"|"Labeltext"|"Puttext"|"Putflat"|"Putkey"|"Getstatus") {continue;}
                if matches!(name,"Getstatus"|"Getkeyed"|"Getstatususe") && !packed {continue;}
                let facade = match name {
                    "FlatText"|"NullText"|"LongHit"|"L5"|"L32"|"L256"|"W5"|"W32"|"W256"=>"Gettext",
                    "Putflat"=>"Puttext",
                    "AttrMiss" | "AttrHit" | "AttrSkipRead" | "AttrBacking" | "AttrFlatSkip" | "AttrFresh" | "AttrFlat" => "Attr",
                    "PairNoWrite" => "Discardpair",
                    "AttrWriteSkip" | "AttrWriteFlat" => "Attrwrite",
                    _ => name,
                };
                let control=if matches!(name,"Getkeyed"|"Getstatususe") {"Gettext"} else if name=="LongHit" {"W256"} else if matches!(name,"L5"|"L32"|"L256"|"W5"|"W32"|"W256"|"NullText"){name}else{facade};
                for (prefix, method) in [
                    ("control", format!("control{control}")),
                    ("typed", facade.to_ascii_lowercase()),
                    ("text", format!("old{facade}")),
                ] {
                    if prefix == "text" && !matches!(name,"Count"|"Attr"|"AttrMiss"|"AttrHit"|"Pair"|"Node") { continue; }
                    if name=="Burst" && prefix!="typed" {continue;}
                    f.script(&format!("globalThis.runCalls=function(n){{var sum=0;for(var i=0;i<n;i++)sum+={method}({args}){extra};return sum}};"));
                    f.script("runCalls(8);runCalls(8);runCalls(8);runCalls(8);");
                    crate::dynamic::finish_tier_up(&mut f.store).unwrap();
                    let unit =
                        crate::dynamic::compile_script_unit(&mut f.store, "runCalls(8192);").unwrap();
                    let module =
                        crate::units::quick_module(crate::units::testing::engine(), &unit.wasm)
                            .unwrap();
                    let entry = crate::dynamic::link_script_unit(&mut f.store, &unit, &module).unwrap();
                    let run = entry
                        .typed::<(), Option<wasmtime::Rooted<wasmtime::AnyRef>>>(&f.store)
                        .unwrap();
                    if prefix=="typed" && std::env::var_os("OFFSCRIPT_STRING_TRACE").is_some()
                        && matches!(name,"Gettext"|"Getkeyed"|"Getstatususe"|"LongHit"|"FlatText"|"NullText"|"Labeltext"|"Puttext"|"Putkey"|"Putflat"|"L5"|"L32"|"L256"|"W5"|"W32"|"W256"|"Getstatus") {
                        trace_module(name,&module);
                    }
                    if name == "Count" && prefix != "text" {
                        trace_module(prefix, &module);
                    }
                    run.call(&mut f.store, ()).unwrap();
                    if matches!(name, "Pair" | "Node" | "Attr" | "AttrFresh" | "AttrBacking" | "Gettext" | "Getstatus" | "L32" | "L256" | "W32" | "W256" | "LongHit") {
                        let unit = crate::dynamic::compile_script_unit(&mut f.store, "runCalls(128);")
                            .unwrap();
                        let module =
                            crate::units::quick_module(crate::units::testing::engine(), &unit.wasm)
                                .unwrap();
                        let entry =
                            crate::dynamic::link_script_unit(&mut f.store, &unit, &module).unwrap();
                        let mut ids = Vec::new();
                        let string_census = !matches!(name,"Pair"|"Node");
                        let constructors: &[&str] = if string_census { &["func/fs_string_wrap", "func/fs_memory_bytes"] } else { &[
                            "func/create_array",
                            "func/create_object",
                            "func/create_arguments_1",
                            "func/new_number",
                        ] };
                        for &constructor in constructors {
                            let func = f.runtime.get_func(&mut f.store, constructor).unwrap();
                            let ty = func.ty(&f.store).result(0).unwrap();
                            ids.push(
                                f.store
                                    .gc_heap_type_id(ty.unwrap_ref().heap_type())
                                    .unwrap(),
                            );
                        }
                        if string_census {
                            let sig=f.runtime.get_func(&mut f.store,"page_host_string_types").unwrap().ty(&f.store);
                            ids.push(f.store.gc_heap_type_id(sig.param(1).unwrap().unwrap_ref().heap_type()).unwrap());
                        }
                        let census = |store: &wasmtime::Store<crate::host::Host>| {
                            let rows = store.gc_heap_object_statistics().unwrap();
                            ids.iter()
                                .map(|id| rows.iter().find(|r| r.0 == *id).map_or(0, |r| r.1))
                                .collect::<Vec<_>>()
                        };
                        f.store.gc(None).unwrap();
                        let before = census(&f.store);
                        entry
                            .call(&mut f.store, &[], &mut [wasmtime::Val::null_any_ref()])
                            .unwrap();
                        let after = census(&f.store);
                        eprintln!(
                            "page-host census {name} {prefix} 128 calls {:?}",
                            after
                                .iter()
                                .zip(before)
                                .map(|(a, b)| (*a as i64) - (b as i64))
                                .collect::<Vec<_>>()
                        );
                    }
                    let mut samples = [0; 3];
                    for s in &mut samples {
                        let before = instructions(&mut counter);
                        run.call(&mut f.store, ()).unwrap();
                        *s = instructions(&mut counter) - before;
                    }
                    samples.sort();
                    eprintln!(
                        "page-host {name} {prefix} {} instructions/call",
                        samples[1] / 8192
                    );
                }
            }
            let totals = crate::dynamic::take_tier_up_totals(&mut f.store);
            eprintln!("page-host promotions {}", totals.installations);
            if promoted {
                assert!(totals.installations > 0);
            }
        }
    }

    #[test]
    fn typed_scalar_epoch_and_unwind() {
        let mut config = wasmtime::Config::new();
        config.epoch_interruption(true).consume_fuel(true);
        let engine = wasmtime::Engine::new(&config).unwrap();
        let module = wasmtime::Module::new(&engine, r#"(module
            (import "t" "count" (func $count (param i64) (result i32)))
            (func (export "one") (param i64) (result i32) local.get 0 call $count)
            (func (export "spin") loop i64.const 1 call $count drop br 0 end))"#).unwrap();
        let mut linker = wasmtime::Linker::<()>::new(&engine);
        let clock = engine.clone();
        linker.offscript_scalar_i64_i32("t", "count", move |h| match h {
            0 => Some(17),
            1 => { clock.increment_epoch(); Some(1) }
            2 => panic!("scalar panic"),
            _ => None,
        }, |_, _| wasmtime::bail!("slow error")).unwrap();
        let mut store = wasmtime::Store::new(&engine, ());
        store.set_epoch_deadline(1);
        store.set_fuel(10_000).unwrap();
        let instance = linker.instantiate(&mut store, &module).unwrap();
        let spin = instance.get_typed_func::<(), ()>(&mut store, "spin").unwrap();
        let trap = spin.call(&mut store, ()).unwrap_err();
        assert_eq!(trap.downcast_ref::<wasmtime::Trap>(), Some(&wasmtime::Trap::Interrupt));
        store.set_epoch_deadline(1);
        let one = instance.get_typed_func::<i64, i32>(&mut store, "one").unwrap();
        let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| one.call(&mut store, 2)));
        assert!(panic.is_err());
        assert!(format!("{:#}", one.call(&mut store, 3).unwrap_err()).contains("slow error"));
        assert_eq!(one.call(&mut store, 0).unwrap(), 17);
        store.set_fuel(0).unwrap();
        let exhausted = one.call(&mut store, 0).unwrap_err();
        assert_eq!(exhausted.downcast_ref::<wasmtime::Trap>(), Some(&wasmtime::Trap::OutOfFuel));
        store.set_fuel(10_000).unwrap();
        #[cfg(feature = "http")]
        {
            let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
            let events = seen.clone();
            store.call_hook(move |_, event| { events.lock().unwrap().push(event); Ok(()) });
            assert_eq!(one.call(&mut store, 0).unwrap(), 17);
            use wasmtime::CallHook::*;
            assert!(matches!(&seen.lock().unwrap()[..], [CallingWasm, CallingHost, ReturningFromHost, ReturningFromWasm]));
            store.call_hook(|_, event| {
                if matches!(event, CallingHost) { wasmtime::bail!("hook denied"); }
                Ok(())
            });
            assert!(format!("{:#}", one.call(&mut store, 0).unwrap_err()).contains("hook denied"));
        }
    }

    #[test]
    fn realm_field_runs_share_site_indices() {
        fn lazy(f: &mut PolicyFixture, source: &str, threshold: u32) {
            let policy = crate::lazy::LazyOptions { tier_threshold: Some(threshold), batch_bytes: 1, ..Default::default() };
            let unit = crate::dynamic::compile_lazy_script_unit(&mut f.store, source, 0, &policy).unwrap();
            let module = crate::units::quick_module(crate::units::testing::engine(), &unit.unit.wasm).unwrap();
            let entry = crate::dynamic::link_lazy_script_unit(&mut f.store, &unit, &module).unwrap();
            entry.call(&mut f.store, &[], &mut [wasmtime::Val::null_any_ref()]).unwrap_or_else(|e| f.script_error(e, source));
            crate::dynamic::finish_tier_up(&mut f.store).unwrap();
        }
        fn constructors(prefix: &str) -> String {
            let mut source = String::new();
            for i in 0..24 {
                source.push_str(&format!("function {prefix}{i}(x){{this.a{i}=x;this.b{i}=x+1;this.c{i}=x+2;}}"));
            }
            source.push_str("globalThis.exercise=function(){");
            for i in 0..24 {
                source.push_str(&format!("var o=new {prefix}{i}({i});if(o.a{i}!=={i}||o.b{i}!=={}||o.c{i}!=={})throw new Error('fields {prefix}{i}');", i+1, i+2));
            }
            source.push_str("};exercise();exercise();");
            source
        }
        for threshold in [u32::MAX, 2] {
            for child_first in [false, true] {
                let mut f = PolicyFixture::new();
                if threshold != u32::MAX {
                    crate::dynamic::enable_background_tier_up_workers(&mut f.store, 64, 1, true, crate::units::script_module).unwrap();
                }
                let child = f.child();
                let probe = f.get(child, "Object");
                let parent = f.call("func/fs_realm_enter_probe", &[probe])[0];
                f.call("func/bp_install", &[]);
                f.script("__offscriptTTInstall(function(x){return x},function(x){return x});");
                f.call("func/fs_realm_restore", &[parent]);
                if child_first { f.call("func/fs_realm_enter_probe", &[probe]); }
                lazy(&mut f, &constructors("First"), threshold);
                if child_first { f.call("func/fs_realm_restore", &[parent]); }
                else { f.call("func/fs_realm_enter_probe", &[probe]); }
                // New cells after the shared count exceeds a fresh table's 16
                // entries, then the first realm's already recorded cells.
                lazy(&mut f, &constructors("Second"), threshold);
                lazy(&mut f, "exercise();", threshold);
                if child_first { f.call("func/fs_realm_enter_probe", &[probe]); }
                else { f.call("func/fs_realm_restore", &[parent]); }
                lazy(&mut f, "exercise();", threshold);
                if threshold != u32::MAX {
                    assert!(crate::dynamic::take_tier_up_totals(&mut f.store).installations > 0, "the threshold-two case must install native code");
                }
            }
        }
    }

    /// The linear-memory bridge encoders (bulk ASCII runs)
    /// against TextEncoder, at the slot limits, for every string storage
    /// kind; and the decoder's ASCII path against the original text.
    #[test]
    fn bridge_utf8_transfer_matches_text_encoder() {
        use wasmtime::Val;
        let mut f = PolicyFixture::new();
        f.script(r#"
            const cases = [];
            const add = (value, limit) => cases.push([value, limit]);
            const a = n => "a".repeat(n);
            for (const n of [0, 1, 7, 8, 15, 16, 17, 31, 63, 64, 65, 255, 256, 257, 4095, 4096, 4097]) add(a(n));
            add(a(65535)); add(a(65536)); add(a(65537));
            add("é".repeat(32768)); add("é".repeat(32768) + "a"); add(a(65535) + "é");
            add("日".repeat(21845)); add("日".repeat(21845) + "a"); add("日".repeat(21845) + "é");
            add("😀".repeat(16384)); add("😀".repeat(16384) + "a"); add(a(65533) + "😀");
            add("café"); add("ÿ".repeat(300)); add(("abcé" + a(40)).repeat(30));
            add("é" + a(100)); add(a(100) + "é"); add("\u0080ÿ\u0001\u007f");
            add("日本語"); add("a—b"); add("😀x"); add("x😀");
            add("a\ud800"); add("\ud800a"); add("\udc00"); add("\udc00\ud800"); add("\ud800𐀀");
            add(a(40) + "\ud800" + a(40)); add(a(40) + "\udfff" + a(40) + "ࠀ߿￿");
            add(("日" + a(50)).slice(1)); add(("é" + a(50)).slice(1)); add(("é" + a(50)).slice(1, 30));
            add(("日" + a(50) + "é" + a(20)).slice(3, 60));
            let rope = a(100); for (let i = 0; i < 20; i++) rope = rope + "é" + a(i) + "日";
            add(rope); add(a(300) + a(300)); add(a(300) + "\ud83d" + "\ude00" + a(300));
            add(12345); add({ toString() { return "objé"; } }); add(true);
            add(a(70000), 1); add("日".repeat(30000), 1); add(a(65530) + "\ud800" + a(20), 1);
            const encoder = new TextEncoder();
            cases.forEach(([value, tt], i) => {
                globalThis["__bridgeCase" + i] = value;
                const bytes = encoder.encode(String(value));
                globalThis["__bridgeTT" + i] = tt ? "1" : "";
                globalThis["__bridgeExpect" + i] = bytes.length > (tt ? 1 << 27 : 65536) ? "throw" : Array.from(bytes).join(",");
            });
            globalThis.__bridgeCount = String(cases.length);
        "#);
        let scratch = f.call("page_alloc", &[Val::I32(1 << 19)])[0].unwrap_i32();
        let p = f.call("page_alloc", &[Val::I32(1 << 19)])[0].unwrap_i32();
        let read = |f: &mut PolicyFixture, value: Val| {
            let p = scratch;
            let n = f.call("func/bp_tt_encode", &[value, Val::I32(p)])[0].unwrap_i32();
            let memory = f.runtime.get_memory(&mut f.store, "memory").unwrap();
            String::from_utf8(memory.data(&f.store)[p as usize..(p + n) as usize].to_vec()).unwrap()
        };
        let global = f.global();
        let count = f.get(global, "__bridgeCount");
        let count: usize = read(&mut f, count).parse().unwrap();
        assert!(count > 50, "{count} cases");
        for i in 0..count {
            let value = f.get(global, &format!("__bridgeCase{i}"));
            let expect = f.get(global, &format!("__bridgeExpect{i}"));
            let expect = read(&mut f, expect);
            let tt = f.get(global, &format!("__bridgeTT{i}"));
            let tt = !read(&mut f, tt).is_empty();
            let name = if tt { "func/bp_tt_encode" } else { "func/br_encode" };
            let encode = f.runtime.get_func(&mut f.store, name).unwrap();
            let mut out = [Val::I32(0)];
            let result = encode.call(&mut f.store, &[value, Val::I32(p)], &mut out);
            if expect == "throw" {
                assert!(result.is_err(), "case {i}: expected the slot limit to throw");
                continue;
            }
            result.unwrap_or_else(|e| panic!("case {i}: {e:#}"));
            let n = out[0].unwrap_i32() as usize;
            let memory = f.runtime.get_memory(&mut f.store, "memory").unwrap();
            let bytes = memory.data(&f.store)[p as usize..p as usize + n].to_vec();
            let joined = bytes.iter().map(u8::to_string).collect::<Vec<_>>().join(",");
            assert!(joined == expect, "case {i}: {n} bytes differ from TextEncoder");
            // Encoding again uses any ASCII fact the first pass retained.
            let again = f.call(name, &[value, Val::I32(p)])[0].unwrap_i32() as usize;
            let memory = f.runtime.get_memory(&mut f.store, "memory").unwrap();
            assert_eq!(&memory.data(&f.store)[p as usize..p as usize + again], &bytes[..], "case {i}: second pass");
            // Valid UTF-8 decodes back to the same string.
            if let Ok(text) = std::str::from_utf8(&bytes) && !text.contains('\u{fffd}') {
                let decoded = f.text(text);
                f.expose("__bridgeDecoded", decoded);
                f.script(&format!("if (__bridgeDecoded !== String(__bridgeCase{i})) throw new Error('decode {i}');"));
            }
        }
        // Invalid input still takes the replacement decoder.
        for (bytes, expect) in [(&b"a\xffb"[..], "a\u{fffd}b"), (b"\xe6\x97", "\u{fffd}"), (b"\xef\xbb\xbfab", "ab"), (b"", "")] {
            let p = f.call("page_alloc", &[Val::I32(bytes.len().max(1) as i32)])[0].unwrap_i32();
            f.runtime.get_memory(&mut f.store, "memory").unwrap().write(&mut f.store, p as usize, bytes).unwrap();
            let decoded = f.call("func/br_decode", &[Val::I32(p), Val::I32(bytes.len() as i32)])[0];
            assert_eq!(read(&mut f, decoded), expect);
        }
    }

    /// A private bridge still needs UTF-8 kernels when public codecs are disabled.
    #[test]
    fn bridge_utf8_transfer_without_codecs() {
        use wasmtime::Val;
        let options = crate::JavascriptOptions { text_codecs: false, web_crypto: false, ..Default::default() };
        let mut f = PolicyFixture::with_options(options);
        f.script(r#"globalThis.__bridgeText = "a".repeat(40) + "café 日😀\ud800" + "b".repeat(20);"#);
        let global = f.global();
        let value = f.get(global, "__bridgeText");
        let p = f.call("page_alloc", &[Val::I32(1024)])[0].unwrap_i32();
        let n = f.call("func/br_encode", &[value, Val::I32(p)])[0].unwrap_i32() as usize;
        let memory = f.runtime.get_memory(&mut f.store, "memory").unwrap();
        let expect = format!("{}caf\u{e9} \u{65e5}\u{1f600}\u{fffd}{}", "a".repeat(40), "b".repeat(20));
        assert_eq!(&memory.data(&f.store)[p as usize..p as usize + n], expect.as_bytes());
        let decoded = f.text("plain ascii text");
        f.expose("__bridgeDecoded", decoded);
        f.script("if (__bridgeDecoded !== 'plain ascii text') throw new Error('decode');");
        let mixed = f.text("café 日😀");
        f.expose("__bridgeMixed", mixed);
        f.script(r#"
            if (__bridgeMixed !== "café 日😀") throw new Error("UTF-8 decode");
            if (typeof TextEncoder !== "undefined" || typeof TextDecoder !== "undefined")
                throw new Error("private bridge exposed text codecs");
        "#);
    }

    /// Bridge transfer cost probe: instructions per byte for 16 KiB of HTML.
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore]
    fn bridge_utf8_transfer_cost() {
        use wasmtime::Val;
        let mut f = PolicyFixture::new();
        f.script(r#"
            const row = '<li class="todo" data-id="17"><div class="view"><input class="toggle" type="checkbox"><label>Item</label></div></li>';
            globalThis.__costAscii = row.repeat(Math.ceil(16384 / row.length)).slice(0, 16384);
            globalThis.__costLatin = (row + "café").repeat(140).slice(0, 16384);
            globalThis.__costWide = (row + "—").repeat(140).slice(0, 16384);
        "#);
        let global = f.global();
        let p = f.call("page_alloc", &[Val::I32(1 << 17)])[0].unwrap_i32();
        let mut counter = instruction_counter();
        for (name, key) in [("func/br_encode", "__costAscii"), ("func/bp_tt_encode", "__costAscii"), ("func/br_encode", "__costLatin"), ("func/br_encode", "__costWide")] {
            let value = f.get(global, key);
            let mut n = 0;
            let rounds = 200;
            f.call(name, &[value, Val::I32(p)]);
            let before = instructions(&mut counter);
            for _ in 0..rounds { n = f.call(name, &[value, Val::I32(p)])[0].unwrap_i32(); }
            let spent = instructions(&mut counter) - before;
            eprintln!("{name} {key}: {n} bytes, {:.2} instructions/byte", spent as f64 / rounds as f64 / n as f64);
        }
        let value = f.get(global, "__costAscii");
        let n = f.call("func/br_encode", &[value, Val::I32(p)])[0].unwrap_i32();
        let before = instructions(&mut counter);
        for _ in 0..200 { f.call("func/br_decode", &[Val::I32(p), Val::I32(n)]); }
        let spent = instructions(&mut counter) - before;
        eprintln!("func/br_decode ascii: {n} bytes, {:.2} instructions/byte", spent as f64 / 200.0 / n as f64);
    }

    #[test]
    fn realm_field_run_cache_indices_and_budget() {
        use wasmtime::Val;
        let mut f = PolicyFixture::new();
        let child = f.child();
        let probe = f.get(child, "Object");
        let cell = f.call("page_alloc", &[Val::I32(8 * 4200)])[0].unwrap_i32();
        let memory = f.runtime.get_memory(&mut f.store, "memory").unwrap();
        memory.write(&mut f.store, cell as usize, &vec![0; 8 * 4200]).unwrap();
        f.store.gc(None).unwrap();
        let before = f.store.gc_heap_allocated_bytes();
        // A single bytecode cell must keep its cache identity in both realms.
        let first = f.call("func/fs_field_cache", &[Val::I32(cell)])[0];
        let previous = f.call("func/fs_realm_enter_probe", &[probe])[0];
        let second = f.call("func/fs_field_cache", &[Val::I32(cell)])[0];
        assert!(wasmtime::Rooted::ref_eq(&f.store, first.unwrap_anyref().unwrap(), second.unwrap_anyref().unwrap()).unwrap());
        // Fill actual records directly. Failed proofs now allocate no record;
        // once full, attempted recording must mark the general fallback.
        for index in 1..4096 { f.call("func/fs_field_cache", &[Val::I32(cell + index * 8)]); }
        for index in 4096..4200 {
            f.call("func/fs_field_cache_record", &[Val::null_any_ref(), Val::I32(cell + index * 8), Val::null_any_ref(), Val::I32(0), Val::I32(0)]);
        }
        let count = f.runtime.get_global(&mut f.store, "global/fs_field_cache_count").unwrap();
        assert_eq!(count.get(&mut f.store).unwrap_i32(), 4096);
        f.call("func/fs_realm_restore", &[previous]);
        assert_eq!(count.get(&mut f.store).unwrap_i32(), 4096);
        f.store.gc(None).unwrap();
        eprintln!("field-cache budget: 4096 records and table retain {} GC bytes", f.store.gc_heap_allocated_bytes() - before);
        let state = &memory.data(&f.store)[cell as usize + 4199 * 8 + 4..cell as usize + 4200 * 8];
        assert_eq!(i32::from_le_bytes(state.try_into().unwrap()), -1);
        let source = "function BeyondBudget(v){this.x=v;this.y=v+1;}for(var n=0;n<4;n++){var o=new BeyondBudget(n);if(o.x!==n||o.y!==n+1)throw new Error('budget fallback');}";
        let policy = crate::lazy::LazyOptions { tier_threshold: Some(u32::MAX), ..Default::default() };
        let unit = crate::dynamic::compile_lazy_script_unit(&mut f.store, source, 0, &policy).unwrap();
        let module = crate::units::quick_module(crate::units::testing::engine(), &unit.unit.wasm).unwrap();
        let entry = crate::dynamic::link_lazy_script_unit(&mut f.store, &unit, &module).unwrap();
        entry.call(&mut f.store, &[], &mut [Val::null_any_ref()]).unwrap_or_else(|e| f.script_error(e, source));
        assert_eq!(count.get(&mut f.store).unwrap_i32(), 4096);
    }

    // Install this same source in the Browser image, a linked lazy unit and two
    // dynamic namespaces. The caller supplies live objects from either realm.
    macro_rules! cache_audit_function {
        () => { r#"function(target, source, template) {
            const own = Object.prototype.hasOwnProperty;
            if (auditLexical !== globalThis.auditSeed) throw Error('lexical slot');
            if (auditText(source.sequence) !== (source.sequence & 1 ? 'larch' : 'cedar'))
                throw Error('typed result');
            const odd = auditLexical & 1;
            if (JSON.stringify({items:[1]}) !== (odd ? '{"items":3}' : '{"items":[1]}'))
                throw Error('nested JSON');
            const start = auditCloses;
            for (const item of [1,2].values()) break;
            if (auditCloses !== start + odd) throw Error('iterator return');
            function Cell(n) { this.a=n; this.b=n+1 }
            const cell = new Cell(source.sequence);
            if (cell.a + 1 !== cell.b) throw Error('constructor transition');
            const dictionary = {prefix:1};
            const long = 'field'.repeat(20);
            dictionary[long] = source.sequence;
            if (own.call(dictionary,'absent') || !own.call(dictionary,long)) throw Error('dictionary presence');
            const protector = Object.create(null);
            const inherited = Object.create(protector);
            const stamp = {stamp:source.sequence};
            function copyField() {
                for (var k in stamp) inherited[k] = stamp[k];
            }
            copyField();
            if (inherited.stamp !== source.sequence) throw Error('initial add');
            delete inherited.stamp;
            let received;
            Object.defineProperty(protector,'stamp',{set(v){received=v}});
            copyField();
            if (received !== source.sequence || own.call(inherited,'stamp')) throw Error('prototype setter');
            // The common defaults destination has Object.prototype directly.
            const plain = {};
            for (var field in source) if (plain[field] === void 0) plain[field] = source[field];
            if (template(plain) !== false || !('completed' in plain) ||
                plain.completed !== false || typeof plain.completed !== 'boolean')
                throw Error('defaults copy: '+Object.keys(plain));
            for (var key in source) {
                if (target[key] === void 0) target[key] = source[key];
            }
            const desc = Object.getOwnPropertyDescriptor(target, 'completed');
            const bag = {sample:{__proto__:null,value:target.sequence,configurable:true}};
            const wrapper = Object.create(target, bag);
            function args(a) { return Array.prototype.slice.call(arguments)[1] }
            const m = new Map();
            m.set(target, target.sequence);
            const read = m.get.bind(m);
            const s = String(42);
            const digits = {42:target.sequence};
            const closure = (delta) => target.sequence + delta;
            return [Object.keys(target).join('/'), template(target), target.completed,
                'completed' in target, typeof target.completed, own.call(target,'completed'),
                desc && desc.value, Object.hasOwn(wrapper,'sample'), wrapper.sample,
                wrapper.method(), typeof wrapper.missing, digits[s], args(1,target.sequence),
                Reflect.apply(read,null,[target]), closure(1), target.guarded].join('|');
        }"# };
    }

    #[test]
    fn realm_audit_cache_generations() {
        const PRELUDE: &str = concat!("globalThis.auditImage = ", cache_audit_function!(), ";");
        // The compiler freezes page bindings process-wide. Keep both the
        // custom image and the dynamic tier policy local to this test.
        let executable = std::env::current_exe().unwrap();
        if std::env::var_os("OFFSCRIPT_REALM_AUDIT_CHILD").is_none() {
            for threshold in ["inf", "2"] {
                let ok = std::process::Command::new(&executable)
                    .args([
                        "--exact",
                        "realms::tests::realm_audit_cache_generations",
                        "--nocapture",
                    ])
                    .env("OFFSCRIPT_REALM_AUDIT_CHILD", "1")
                    .env("OFFSCRIPT_TIER_THRESHOLD", threshold)
                    .status()
                    .unwrap();
                assert!(ok.success(), "threshold {threshold}");
            }
            return;
        }

        use crate::dynamic as js;
        use wasmtime::{AsContextMut, Val};
        crate::browser::page::configure_bindings(&[PRELUDE]).unwrap();
        use crate::browser::typed;
        typed::configure_text(
            &[typed::Binding {
                name: "text",
                params: &[typed::Scalar::Handle],
                results: &[typed::Scalar::String],
            }],
            "globalThis.auditText=function(n){return __pageHost_text(n)};",
            &[],
            &["text"],
            &[],
        )
        .unwrap();
        fn fixture() -> PolicyFixture {
            fn text(n: u64) -> &'static [u8] {
                if n & 1 == 0 { b"cedar" } else { b"larch" }
            }
            PolicyFixture::with_imports(Default::default(), |linker| {
                typed::link_text(
                    linker,
                    "text",
                    |_, n, call: &mut typed::TextCall<0>| call.set(typed::ShortText::Latin1(text(n))),
                    |caller, _, n, []| {
                        let rt = caller.offscript_instance();
                        Ok(((), typed::Strings::new(caller, rt)?.latin1(caller, text(n))?))
                    },
                )
                .unwrap();
            })
        }
        let threshold = if std::env::var("OFFSCRIPT_TIER_THRESHOLD").unwrap() == "inf" {
            u32::MAX
        } else {
            2
        };
        let policy = crate::lazy::LazyOptions {
            tier_threshold: Some(threshold),
            batch_bytes: 1,
            ..Default::default()
        };
        // Same source in every generation. Only data and the actual prototype
        // differ. A separately compiled template performs with-environment lookup.
        let quoted = serde_json::to_string(cache_audit_function!()).unwrap();
        let source = format!(
            r#"
            (function(){{
                const linked = {};
                const indirect = (0,eval)('('+{quoted}+')');
                const constructed = Function('return ('+{quoted}+')')();
                const template = Function('obj','with (obj || {{}}) {{ return completed }}');
                const seed = globalThis.auditSeed;
                globalThis.auditCloses=0;
                if (seed & 1) {{
                    Array.prototype.toJSON = () => seed;
                    Object.getPrototypeOf([].values()).return = () => {{ ++auditCloses; return {{}} }};
                }}
                const parent = {{__proto__:null,method() {{return seed}}}};
                if (seed & 1) Object.defineProperty(parent,'guarded',{{value:seed+2}});
                const src = {{sequence:seed,completed:false,guarded:seed+1}};
                function run() {{
                    for (const probe of [auditImage, linked, indirect, constructed, auditBorrowed || linked]) {{
                        const dst = Object.create(parent);
                        console.log(probe(dst,src,template));
                    }}
                }}
                globalThis.auditAgain = run;
                globalThis.auditLinked = linked;
                run(); run(); run();
            }})();
        "#,
            cache_audit_function!()
        );
        fn setup(f: &mut PolicyFixture, seed: i32) {
            f.script(&format!("globalThis.auditSeed={seed}; let auditLexical=globalThis.auditSeed; globalThis.auditBorrowed=null;"));
        }
        let mut reference = Vec::new();
        for seed in [2, 3] {
            let mut fresh = fixture();
            setup(&mut fresh, seed);
            fresh.store.data_mut().stdout.clear();
            retention_script(&mut fresh.store, &source, None);
            let bytes = fresh.store.data().stdout.clone();
            let expected = if seed == 2 {
                "sequence/completed/guarded|false|false|true|boolean|true|false|true|2|2|undefined|2|2|2|3|3"
            } else {
                "sequence/completed|false|false|true|boolean|true|false|true|3|3|undefined|3|3|3|4|5"
            };
            let text = std::str::from_utf8(&bytes).unwrap();
            assert_eq!(text.lines().count(), 15);
            assert!(text.lines().all(|s| s == expected), "{text}");
            reference.push(bytes);
        }
        let mut f = fixture();
        let runtime = f.runtime;
        if threshold == 2 {
            js::enable_background_tier_up_workers(&mut f.store, 32, 1, true, crate::units::script_module)
                .unwrap();
        }
        let object = f.text("Object");
        let borrowed = f.text("auditBorrowed");
        setup(&mut f, 2);
        let snapshot = js::snapshot_independent_lazy_script_unit(&mut f.store, &source, 0, &policy).unwrap();
        let unit = js::compile_lazy_script_snapshot(&snapshot).unwrap();
        let module = crate::units::quick_module(f.store.engine(), &unit.unit.wasm).unwrap();
        let root = f.global();
        let linked_key = f.text("auditLinked");
        for generation in 0..32 {
            let variant = generation % 2;
            // Warm precisely the entry to be executed in the child. Neither the
            // raw entry nor a child function handle survives maintenance.
            {
                let entry = js::link_lazy_script_unit(&mut f.store, &unit, &module).unwrap();
                f.store.data_mut().stdout.clear();
                entry
                    .call(&mut f.store, &[], &mut [Val::null_any_ref()])
                    .unwrap_or_else(|e| f.script_error(e, &source));
                assert_eq!(f.store.data().stdout, reference[0]);
                js::finish_tier_up(&mut f.store).unwrap();
                retention_child(&mut f, object, 7, |scope| {
                    runtime
                        .get_typed_func::<(), ()>(&mut *scope, "func/bp_install")
                        .unwrap()
                        .call(&mut *scope, ())
                        .unwrap();
                    retention_script(
                        scope,
                        if variant == 0 {
                            "__offscriptTTInstall(x=>x,x=>x);globalThis.auditSeed=2;let auditLexical=globalThis.auditSeed"
                        } else {
                            "__offscriptTTInstall(x=>x,x=>x);globalThis.auditSeed=3;let auditLexical=globalThis.auditSeed"
                        },
                        None,
                    );
                    let child = runtime
                        .get_global(&mut *scope, "global/global_this")
                        .unwrap()
                        .get(&mut *scope);
                    let mut linked = [Val::null_any_ref()];
                    runtime
                        .get_func(&mut *scope, "func/get_property_value_str")
                        .unwrap()
                        .call(&mut *scope, &[root, linked_key], &mut linked)
                        .unwrap();
                    runtime
                        .get_func(&mut *scope, "func/set_property_value_str")
                        .unwrap()
                        .call(&mut *scope, &[child, borrowed, linked[0]], &mut [])
                        .unwrap();
                    scope.as_context_mut().data_mut().stdout.clear();
                    entry.call(&mut *scope, &[], &mut [Val::null_any_ref()]).unwrap();
                    assert_eq!(
                        scope.as_context_mut().data().stdout,
                        reference[variant],
                        "child {generation}, threshold {threshold}"
                    );
                    js::finish_tier_up(&mut *scope).unwrap();
                    scope.as_context_mut().data_mut().stdout.clear();
                    retention_script(scope, "auditAgain();auditAgain();auditAgain()", None);
                    assert_eq!(
                        scope.as_context_mut().data().stdout,
                        reference[variant],
                        "after checkpoint {generation}"
                    );
                });
            }
            let (realms, _) = retire_module_frame(&mut f);
            assert_eq!(realms, 1, "generation {generation}");
        }
        if threshold == 2 {
            assert!(js::take_tier_up_totals(&mut f.store).installations > 0);
        }
    }

    #[test]
    fn realm_audit_json_prototype_proof() {
        let mut f = PolicyFixture::new();
        let child = f.child();
        let probe = f.get(child, "Object");
        let parent = f.call("func/fs_realm_enter_probe", &[probe])[0];
        f.script("Array.prototype.toJSON = () => 'child';");
        f.call("func/fs_realm_restore", &[parent]);
        let stringify = "JSON.stringify({list:[1]})";
        f.script(&format!(
            "if({stringify} !== '{{\"list\":[1]}}') throw Error('root JSON')"
        ));
        f.call("func/fs_realm_enter_probe", &[probe]);
        f.script(&format!(
            "if({stringify} !== '{{\"list\":\"child\"}}') throw Error('child JSON '+{stringify})"
        ));
    }

    #[test]
    fn realm_audit_json_foreign_ancestor() {
        let mut f = PolicyFixture::new();
        let child = f.child();
        let probe = f.get(child, "Object");
        let parent = f.call("func/fs_realm_enter_probe", &[probe])[0];
        f.script("globalThis.middle = {}");
        let middle = f.get(child, "middle");
        f.call("func/fs_realm_restore", &[parent]);
        f.expose("middle", middle);
        f.script("Object.setPrototypeOf(Array.prototype, middle); if(JSON.stringify([1]) !== '[1]') throw Error('initial JSON')");
        f.call("func/fs_realm_enter_probe", &[probe]);
        f.script("middle.toJSON = function(){return 7}");
        f.call("func/fs_realm_restore", &[parent]);
        f.script("const got = JSON.stringify({nested:[1]}); if(got !== '{\"nested\":7}') throw Error(got)");
    }

    #[test]
    fn realm_audit_iterator_close_proof() {
        let mut f = PolicyFixture::new();
        let child = f.child();
        let probe = f.get(child, "Object");
        let close = "for(const v of [1].values()) { break; }";
        f.script(close);
        f.script("globalThis.closed = 0; Object.getPrototypeOf([].values()).return = function(){++closed;return {}};");
        let parent = f.call("func/fs_realm_enter_probe", &[probe])[0];
        f.script(close);
        f.call("func/fs_realm_restore", &[parent]);
        f.script(close);
        f.script("if(closed !== 1) throw Error('iterator close '+closed)");
    }

    #[test]
    fn realm_audit_shared_enumeration_budget() {
        let mut f = PolicyFixture::new();
        let child = f.child();
        let probe = f.get(child, "Object");
        let enumerate = "for(const k in {auditFirst:1,auditNext:2,auditLast:3}) {}";
        f.script(enumerate);
        f.call("func/fs_realm_enter_probe", &[probe]);
        let budget = f
            .runtime
            .get_global(&mut f.store, "global/fs_shape_names_budget")
            .unwrap();
        let before = budget.get(&mut f.store).unwrap_i32();
        f.script(enumerate);
        assert_eq!(
            budget.get(&mut f.store).unwrap_i32(),
            before,
            "identical ordered names already charged to the Store"
        );
    }

    #[test]
    fn realm_cache_regexp_subject_buffers() {
        let mut f = PolicyFixture::new();
        f.script("globalThis.regexA='A'.repeat(100);if(!/^A+$/.test(regexA))throw new Error('initial A');");
        let child = f.child();
        let probe = f.get(child, "Object");
        let previous = f.call("func/fs_realm_enter_probe", &[probe])[0];
        f.script("globalThis.regexB='B'.repeat(100);if(!/^B+$/.test(regexB))throw new Error('initial B');");
        f.call("func/fs_realm_restore", &[previous]);
        f.script("if(!/^A+$/.test(regexA)||/^B+$/.test(regexA))throw new Error('A subject replaced by B');");
        f.call("func/fs_realm_enter_probe", &[probe]);
        f.script("if(!/^B+$/.test(regexB)||/^A+$/.test(regexB))throw new Error('B subject replaced by A');");
    }

    #[test]
    fn realm_cache_typedarray_length_slot() {
        let mut f = PolicyFixture::new();
        let prototype = f.runtime.get_global(&mut f.store, "global/global_typedarray_prototype").unwrap().get(&mut f.store);
        assert_eq!(f.call("func/fs_typedarray_length_pin", &[prototype])[0].unwrap_i32(), 1);
        let child = f.child();
        let probe = f.get(child, "Object");
        let previous = f.call("func/fs_realm_enter_probe", &[probe])[0];
        // Pin the intrinsic getter again after moving its property beyond the
        // first realm's compact values array. The two realms have different slots.
        f.script("var tp=Object.getPrototypeOf(Uint8Array.prototype);var ld=Object.getOwnPropertyDescriptor(tp,'length');delete tp.length;for(var k=0;k<40;k++)tp['extra'+k]=k;Object.defineProperty(tp,'length',ld);");
        let child_prototype = f.runtime.get_global(&mut f.store, "global/global_typedarray_prototype").unwrap().get(&mut f.store);
        assert_eq!(f.call("func/fs_typedarray_length_pin", &[child_prototype])[0].unwrap_i32(), 1);
        f.call("func/fs_realm_restore", &[previous]);
        assert_eq!(f.call("func/fs_typedarray_length_intact", &[prototype])[0].unwrap_i32(), 1);
        f.script("if(new Uint8Array(7).length!==7)throw new Error('parent length');");
        f.call("func/fs_realm_enter_probe", &[probe]);
        f.script("if(new Uint8Array(9).length!==9)throw new Error('child length');");
    }

    #[test]
    fn realm_cache_date_zone_reset() {
        let mut f = PolicyFixture::new();
        let set_zone = "function zone(s){for(var i=0;i<s.length;i++)JAWSM.hostLocalZonePush(s.charCodeAt(i));if(!JAWSM.hostLocalZoneSelect())throw new Error('zone');}";
        f.script(set_zone);
        f.script("zone('UTC');if(new Date(0).getTimezoneOffset()!==0)throw new Error('initial UTC');");
        let child = f.child();
        let probe = f.get(child, "Object");
        let previous = f.call("func/fs_realm_enter_probe", &[probe])[0];
        f.script(set_zone);
        f.script("zone('America/New_York');if(new Date(0).getTimezoneOffset()!==300)throw new Error('initial NY');");
        f.call("func/fs_realm_restore", &[previous]);
        f.script("if(new Date(0).getTimezoneOffset()!==300)throw new Error('stale UTC');zone('UTC');");
        f.call("func/fs_realm_enter_probe", &[probe]);
        f.script("if(new Date(0).getTimezoneOffset()!==0)throw new Error('stale NY');");
    }

    #[test]
    fn realm_cache_abort_watch_registry() {
        let mut f = PolicyFixture::with_options(crate::JavascriptOptions { web_abort: Some(true), web_events: Some(true), ..Default::default() });
        f.script("globalThis.abortSource=new AbortController();globalThis.abortDependent=AbortSignal.any([abortSource.signal]);abortDependent.addEventListener('abort',function(){});");
        let registry = f.runtime.get_global(&mut f.store, "global/fs_web_abort_registry").unwrap();
        let first = registry.get(&mut f.store);
        assert!(first.unwrap_anyref().is_some());
        let child = f.child();
        let probe = f.get(child, "Object");
        let previous = f.call("func/fs_realm_enter_probe", &[probe])[0];
        let second = registry.get(&mut f.store);
        assert!(second.unwrap_anyref().is_some(), "agent weak notifications must find the first realm's watches");
        assert!(wasmtime::Rooted::ref_eq(&f.store, first.unwrap_anyref().unwrap(), second.unwrap_anyref().unwrap()).unwrap());
        f.call("func/fs_realm_restore", &[previous]);
        f.script("abortSource.abort('cross-realm cleanup');if(!abortDependent.aborted||abortDependent.reason!=='cross-realm cleanup')throw new Error('abort');abortSource=null;abortDependent=null;");
        f.store.gc(None).unwrap();
        f.call("func/fs_realm_enter_probe", &[probe]);
        f.script("__fsDrain();");
        let pending = f.runtime.get_global(&mut f.store, "global/fs_web_abort_pending_watchers").unwrap();
        assert_eq!(pending.get(&mut f.store).unwrap_i32(), 0, "dead watches are drained in another realm");
    }

    #[test]
    fn inherited_method_site_follows_foreign_prototypes() {
        let mut f = PolicyFixture::new();
        let child = f.child();
        let object = f.get(child, "Object");
        let parent = f.call("func/fs_realm_enter_probe", &[object])[0];
        f.script(r#"
            const proto = {method() { return 'child' }};
            globalThis.instance = Object.create(proto);
            globalThis.childMap = new Map();
            globalThis.readString = x => x.method;
            String.prototype.method = proto.method;
        "#);
        f.call("func/fs_realm_restore", &[parent]);
        f.expose("foreign", child);
        f.script(r#"
            const proto = {method() { return 'parent' }};
            const local = Object.create(proto), localMap = new Map();
            const method = r => r.method, mapMethod = r => r.get;
            String.prototype.method = proto.method;
            for (let i = 0; i < 32; ++i) {
                if (method(local)() !== 'parent' || method(foreign.instance)() !== 'child' ||
                    method('s') !== proto.method || foreign.readString('s') !== foreign.instance.method ||
                    mapMethod(localMap) !== Map.prototype.get || mapMethod(foreign.childMap) !== foreign.Map.prototype.get)
                    throw Error('wrong prototype at polymorphic read site');
            }
            const newPrototype = {get method() { return this === foreign.instance ? proto.method : null }};
            Object.setPrototypeOf(foreign.instance, newPrototype);
            if (method(foreign.instance)() !== 'parent' || method(local) !== proto.method)
                throw Error('foreign receiver after prototype change');
        "#);
    }

    #[test]
    fn borrowed_collection_methods_keep_their_error_realm() {
        let mut f = PolicyFixture::new();
        let child = f.child();
        let object = f.get(child, "Object");
        let parent = f.call("func/fs_realm_enter_probe", &[object])[0];
        f.script("globalThis.collectPair = function(x) { return [this,x] }");
        f.call("func/fs_realm_restore", &[parent]);
        f.expose("foreign", child);
        f.script(r#"
            const key = {}, local = new WeakMap(), apply = Reflect.apply;
            const write = foreign.WeakMap.prototype.set, read = foreign.WeakMap.prototype.get;
            const bound = write.bind(local);
            if (bound(key, 39) !== local || apply(read, local, [key]) !== 39)
                throw Error('cross-realm collection slots');
            const factory = foreign.collectPair;
            const ownCall = apply(factory, key, [7]);
            const foreignCall = foreign.Reflect.apply(factory, key, [8]);
            const localCall = foreign.Function.prototype.apply.call(function(x){return [x]}, key, [9]);
            if (Object.getPrototypeOf(ownCall) !== foreign.Array.prototype || ownCall[0] !== key ||
                Object.getPrototypeOf(foreignCall) !== foreign.Array.prototype || foreignCall[1] !== 8 ||
                Object.getPrototypeOf(localCall) !== Array.prototype || localCall[0] !== 9)
                throw Error('adapter or target realm');
            const viaMethod = (fn, value) => fn.apply(key, [value]);
            function own(x) { return x; }
            for (let i=0; i<9; i++) {
                if (viaMethod(own, i) !== i || viaMethod(factory, i)[1] !== i)
                    throw Error('prototype lookup before replacement');
            }
            const desc = Object.getOwnPropertyDescriptor(Function.prototype, 'apply');
            try {
                Object.defineProperty(Function.prototype, 'apply', {configurable:true, get() {
                    if (this !== own) throw Error('getter receiver');
                    return function(self, args) { return 100 + args[0]; };
                }});
                if (viaMethod(own, 7) !== 107 || viaMethod(factory, 7)[1] !== 7)
                    throw Error('prototype lookup after replacement');
            } finally { Object.defineProperty(Function.prototype, 'apply', desc); }
            for (const call of [
                () => apply(read, new Map(), [key]),
                () => write.call(local, 3, 4),
                () => bound(3, 4)
            ]) {
                let failed = false;
                try { call(); } catch (e) {
                    if (Object.getPrototypeOf(e) !== foreign.TypeError.prototype)
                        throw Error('wrong error realm');
                    failed = true;
                }
                if (!failed) throw Error('missing brand check');
            }
        "#);
    }

    #[test]
    fn browser_linked_names_initial_index() {
        use crate::units::{Variant, testing};
        let source = include_str!("../tests/js/linked-name-index.js");
        let expected = include_str!("../tests/js/linked-name-index.stdout");
        for variant in [Variant::Browser, Variant::Script] {
            for options in [Default::default(), crate::JavascriptOptions::UNOPTIMIZED] {
                // Fresh runtime, no constructor prefix, eager / interpreter / tier-up.
                for threshold in [None, Some(u32::MAX), Some(2)] {
                    let mut f = if variant == Variant::Browser {
                        PolicyFixture::with_options(options)
                    } else {
                        let linked = testing::linked(variant, options);
                        let linker = crate::host::linker(testing::engine()).unwrap();
                        let mut store = wasmtime::Store::new(testing::engine(), crate::host::Host::default());
                        let runtime = linker.instantiate(&mut store, &linked.module).unwrap();
                        crate::dynamic::enable(&mut store, runtime, variant, options).unwrap();
                        runtime.get_typed_func::<(), ()>(&mut store, "func/fs_runtime_start").unwrap().call(&mut store, ()).unwrap();
                        PolicyFixture { store, runtime }
                    };
                    if threshold == Some(2) {
                        crate::dynamic::enable_background_tier_up_workers(&mut f.store, 64, 1, true, crate::units::script_module).unwrap();
                    }
                    let entry = if let Some(threshold) = threshold {
                        let policy = crate::lazy::LazyOptions { tier_threshold: Some(threshold), batch_bytes: 1, ..Default::default() };
                        let unit = crate::dynamic::compile_lazy_script_unit(&mut f.store, source, 0, &policy).unwrap();
                        let module = crate::units::quick_module(testing::engine(), &unit.unit.wasm).unwrap();
                        crate::dynamic::link_lazy_script_unit(&mut f.store, &unit, &module).unwrap()
                    } else {
                        let unit = crate::dynamic::compile_script_unit(&mut f.store, source).unwrap();
                        let module = crate::units::quick_module(testing::engine(), &unit.wasm).unwrap();
                        crate::dynamic::link_script_unit(&mut f.store, &unit, &module).unwrap()
                    };
                    f.store.data_mut().stdout.clear();
                    entry.call(&mut f.store, &[], &mut [wasmtime::Val::null_any_ref()]).unwrap();
                    crate::dynamic::finish_tier_up(&mut f.store).unwrap();
                    assert_eq!(String::from_utf8_lossy(&f.store.data().stdout), expected,
                        "{variant:?}, optimize_lookups={:?}, threshold={threshold:?}", options.optimize_lookups);
                }
            }
        }
    }

    // A small ordinary-corpus replay catches ownership mistakes that whole
    // modules and fresh-Store-per-case tests cannot exercise.
    #[test]
    fn realm_cache_constructor_corpus_twice() {
        let selected = std::env::var("OFFSCRIPT_REALM_CORPUS_CASES").ok();
        let names = selected.as_deref().unwrap_or("constructor-fields,constructor-fields-derived,class-field-runs,class-construction-sites,shape-constructor-stores,enumeration-shape-cache");
        for name in names.split(',') {
            let mut source = String::new();
            for i in 0..24 {
                source.push_str(&format!("function Seed{i}(x){{this.left=x;this.right=x;}}new Seed{i}({i});new Seed{i}({i});"));
            }
            let path = format!("tests/js/{name}");
            source.push_str(&std::fs::read_to_string(format!("{path}.js")).unwrap());
            let expected = std::fs::read_to_string(format!("{path}.stdout")).unwrap();
            let mut f = PolicyFixture::new();
            let policy = crate::lazy::LazyOptions { tier_threshold: Some(u32::MAX), ..Default::default() };
            let unit = crate::dynamic::compile_lazy_script_unit(&mut f.store, &source, 0, &policy).unwrap();
            let module = crate::units::quick_module(crate::units::testing::engine(), &unit.unit.wasm).unwrap();
            let entry = crate::dynamic::link_lazy_script_unit(&mut f.store, &unit, &module).unwrap();
            f.script("globalThis.print=console.log;");
            f.store.data_mut().stdout.clear();
            entry.call(&mut f.store, &[], &mut [wasmtime::Val::null_any_ref()]).unwrap_or_else(|e| f.script_error(e, &source));
            assert_eq!(String::from_utf8_lossy(&f.store.data().stdout), expected, "{name}");
            let child = f.child();
            let probe = f.get(child, "Object");
            let previous = f.call("func/fs_realm_enter_probe", &[probe])[0];
            f.script("globalThis.print=console.log;");
            f.store.data_mut().stdout.clear();
            entry.call(&mut f.store, &[], &mut [wasmtime::Val::null_any_ref()]).unwrap_or_else(|e| f.script_error(e, &source));
            assert_eq!(String::from_utf8_lossy(&f.store.data().stdout), expected, "{name}");
            f.call("func/fs_realm_restore", &[previous]);
        }
    }

    #[test]
    fn realm_cache_field_shapes_do_not_retain_realms() {
        use wasmtime::{RootScope, Val};
        let mut f = PolicyFixture::new();
        let runtime = f.runtime;
        let key = f.text("Object");
        let realm_type = runtime.get_global(&mut f.store, "global/fs_realm").unwrap().ty(&f.store);
        let realm_id = f.store.gc_heap_type_id(realm_type.content().as_ref().unwrap().heap_type()).unwrap();
        for _ in 0..3 {
            {
                let mut scope = RootScope::new(&mut f.store);
                let child = crate::embedding::create_realm(&mut scope, runtime, 222).unwrap();
                let mut probe = [Val::null_any_ref()];
                runtime.get_func(&mut scope, "func/get_property_value_str").unwrap().call(&mut scope, &[Val::AnyRef(child), key], &mut probe).unwrap();
                let mut previous = [Val::null_any_ref()];
                runtime.get_func(&mut scope, "func/fs_realm_enter_probe").unwrap().call(&mut scope, &probe, &mut previous).unwrap();
                let policy = crate::lazy::LazyOptions { tier_threshold: Some(u32::MAX), ..Default::default() };
                let unit = crate::dynamic::compile_lazy_script_unit(&mut scope, "function Fields(x){this.a=x;this.b=x;}globalThis.savedFields=new Fields(1);new Fields(2);", 0, &policy).unwrap();
                let module = crate::units::quick_module(crate::units::testing::engine(), &unit.unit.wasm).unwrap();
                let entry = crate::dynamic::link_lazy_script_unit(&mut scope, &unit, &module).unwrap();
                entry.call(&mut scope, &[], &mut [Val::null_any_ref()]).unwrap();
                runtime.get_func(&mut scope, "func/fs_realm_restore").unwrap().call(&mut scope, &previous, &mut []).unwrap();
            }
            f.store.gc(None).unwrap();
            let count = f.store.gc_heap_object_statistics().unwrap().iter().find(|r| r.0 == realm_id).map_or(0, |r| r.1);
            assert_eq!(count, 1, "field-run shapes must not retain a retired realm");
        }
    }

    #[test]
    fn realm_cache_metadata_ownership_pairs() {
        let mut module = jawsm::wasm::generate_module();
        crate::shared_memory::install(&mut module).unwrap();
        let classes = super::classify(&module);
        let is_realm = |name: &str| {
            assert!(module.globals.contains_key(name), "inventory name disappeared: {name}");
            classes.values.iter().chain(&classes.scalars).any(|g| g.name == name)
        };
        // Unchecked indices and external buffer identities must have exactly
        // the backing storage's ownership. Validated hints are deliberately
        // not in this list; the note enumerates those separate cases.
        for (table, metadata) in [
            ("$fs_field_caches", "$fs_field_cache_count"),
            ("$fs_script_timer_turn", "$fs_script_in_turn"),
            ("$thenables", "$fs_thenables_pending"),
            ("$fs_first_a", "$fs_first_tag"), ("$fs_first_b", "$fs_first_tag"),
            ("$fs_first_c", "$fs_first_tag"), ("$fs_first_owner", "$fs_first_tag"),
            ("$fs_jobs", "$fs_jobs_head"), ("$fs_jobs", "$fs_jobs_count"), ("$fs_jobs", "$fs_jobs_mask"),
            ("$fs_property_shape_hints", "$fs_property_shape_count"),
            ("$fs_property_shape_hints", "$fs_shape_names_budget"),
            ("$fs_array_return_checked", "$fs_array_return_epoch"),
            ("$global_object_prototype", "$fs_json_protos"),
            ("$global_array_prototype", "$fs_json_protos_epoch"),
            ("$fs_holder_refs", "$fs_watch_epoch"),
            ("$fs_weak_pending", "$fs_weak_pending_count"),
            ("$fs_regex_held_refs", "$fs_regex_subject_slot"), ("$fs_regex_held_ints", "$fs_regex_held_clock"),
            ("$fs_date_period_starts", "$fs_date_period_next"), ("$fs_date_period_ends", "$fs_date_period_next"), ("$fs_date_period_offsets", "$fs_date_period_next"),
            ("$fs_typedarray_length_shape", "$fs_typedarray_length_index"),
            ("$fs_web_abort_registry", "$fs_web_abort_pending_watchers"), ("$fs_web_abort_registry", "$fs_web_abort_serial"),
            ("$fs_web_timer_registry", "$fs_web_timer_serial"),
            ("$fs_atomics_promises", "$fs_atomics_next_slot"),
            ("$fs_atomics_promises", "$fs_atomics_waiters"),
            ("$fs_web_asm_object_cache", "$fs_web_asm_memory_views"),
            ("$fs_json_nodes", "$fs_json_top"), ("$fs_json_stack", "$fs_json_frame"),
        ] {
            assert_eq!(is_realm(table), is_realm(metadata), "split cache ownership: {table} / {metadata}");
        }
        // These function slots address Store-owned accessors/queues. The
        // selected per-backing table and its slot map are also Store-owned in
        // shared_memory::State; a wrapper's selector never indexes realm data.
        for slot in ["$fs_shared_alloc","$fs_shared_host","$fs_shared_memory","$fs_shared_copy"] {
            assert!(!is_realm(slot),"shared backing slot must be agent-wide: {slot}");
        }
        for local in ["$global_sharedarraybuffer_prototype","$fs_shared_detached","$fs_shared_detached_growable"] {
            assert!(is_realm(local),"shared buffer intrinsic/sentinel must follow its realm: {local}");
        }
        // Activation storage/indices live in the Rust Store. Private code
        // provenance is a weak Engine-owned table, with no realm GC roots.
        // Exercise both owners across a realm switch, not banked globals.
        #[cfg(offscript_jspi)]
        {
            assert!(module.globals.keys().all(|name| !name.starts_with("$fs_web_asm_jspi_")),
                "promising activation slots belong to the Store and reactions belong to the heap");
            owned_continuation_realm_ownership();
        }
    }

    #[cfg(offscript_jspi)]
    fn owned_continuation_realm_ownership() {
        use std::sync::{Arc, Mutex};
        use wasmtime::{ExternRef, OwnedContinuation, Val};
        let mut f = PolicyFixture::new();
        let runtime = f.runtime;
        crate::embedding::set_realm_id(&mut f.store, runtime, 111).unwrap();
        f.script("globalThis.jspiMark=73;globalThis.jspiCalls=0;function jspiCallback(){if(Function('return globalThis.jspiMark')()!==73)throw Error('activation callback realm');jspiCalls++;}");
        let owner = f.global();
        let callback = f.get(owner, "jspiCallback");
        let seen = Arc::new(Mutex::new(Vec::new()));
        let policy = seen.clone();
        f.store.data_mut().compilation_policy = Some(Box::new(move |id, _| { policy.lock().unwrap().push(id); true }));
        let boundary = wasmtime::Func::wrap(&mut f.store, move |mut c: wasmtime::Caller<'_, crate::host::Host>| -> wasmtime::Result<()> {
            let mut args = [Val::null_any_ref()];
            runtime.get_func(&mut c, "func/create_arguments_0").unwrap().call(&mut c, &[], &mut args)?;
            runtime.get_func(&mut c, "func/call_function").unwrap().call(&mut c,
                &[callback, Val::null_any_ref(), args[0], Val::null_any_ref()], &mut [Val::null_any_ref()])?;
            OwnedContinuation::check_current_suspend_boundary(&mut c)
        });
        let bytes = wat::parse_str(crate::web_assembly::jspi_tests::ADAPTER).unwrap();
        let mut builder = wasmtime::CodeBuilder::new(crate::units::testing::engine());
        // SAFETY: fixed private template; each suspension follows the boundary gate.
        unsafe { builder.wasm_binary(&bytes, None).unwrap().offscript_owned_continuations(); }
        let module = builder.compile_module().unwrap();
        let adapter = wasmtime::Instance::new(&mut f.store, &module, &[boundary.into()]).unwrap();
        assert_eq!(OwnedContinuation::usage(&mut f.store), Default::default());
        let activation = OwnedContinuation::new(&mut f.store, adapter, 1, &[]).unwrap();
        let value = ExternRef::convert_any(&mut f.store, owner.unwrap_anyref().copied().unwrap()).unwrap();
        let start = adapter.get_func(&mut f.store, "start").unwrap();
        let resume = adapter.get_func(&mut f.store, "resume").unwrap();
        let mut out = [Val::null_extern_ref()];
        let budget = runtime.get_global(&mut f.store, "global/fs_call_budget").unwrap();
        let depth = budget.get(&mut f.store).unwrap_i32();
        activation.call(&mut f.store, &start, &[Val::ExternRef(Some(value))], &mut out).unwrap();
        let pending = OwnedContinuation::usage(&mut f.store);
        assert_eq!(pending.active_handles, 1);
        assert_eq!(pending.allocated_stacks, 1);
        // The activation predates the second realm: cover the single-realm
        // specialization transition as well as the shared-storage indices.
        let child = f.prepared_child(222);
        let previous = f.enter(child);
        // Reuse A's private code provenance to admit a new instance in B.
        let second = wasmtime::Instance::new(&mut f.store, &module, &[boundary.into()]).unwrap();
        let second_lease = OwnedContinuation::new(&mut f.store, second, 1, &[]).unwrap();
        assert_eq!(OwnedContinuation::usage(&f.store).active_handles, 2);
        drop(second_lease);
        f.script("globalThis.jspiMark=901;globalThis.jspiCalls=0;");
        assert_eq!(OwnedContinuation::usage(&mut f.store), pending);
        f.store.gc(None).unwrap();
        activation.call(&mut f.store, &resume, &[Val::null_extern_ref()], &mut out).unwrap();
        assert_eq!(OwnedContinuation::usage(&mut f.store), pending);
        assert_eq!(crate::embedding::current_realm_id(&mut f.store, runtime).unwrap(), 222);
        assert_eq!(budget.get(&mut f.store).unwrap_i32(), depth);
        f.script("if(jspiMark!==901||jspiCalls!==0)throw Error('ambient realm changed');");
        f.store.gc(None).unwrap();
        activation.call(&mut f.store, &resume, &[Val::null_extern_ref()], &mut out).unwrap();
        assert_eq!(crate::embedding::current_realm_id(&mut f.store, runtime).unwrap(), 222);
        assert_eq!(budget.get(&mut f.store).unwrap_i32(), depth);
        let returned = wasmtime::AnyRef::convert_extern(&mut f.store, out[0].unwrap_externref().copied().unwrap()).unwrap();
        assert!(wasmtime::Rooted::ref_eq(&f.store, &returned, owner.unwrap_anyref().unwrap()).unwrap());
        assert_eq!(OwnedContinuation::usage(&mut f.store).allocated_stacks, 0);
        f.call("func/fs_realm_restore", &[previous]);
        f.script("if(jspiCalls!==2||jspiMark!==73)throw Error('owner realm changed');");
        assert_eq!(*seen.lock().unwrap(), vec![111, 111]);
        drop(activation);
        f.store.gc(None).unwrap();
        assert_eq!(OwnedContinuation::usage(&mut f.store).active_handles, 0);
    }

    #[test]
    fn realm_equality_sites_across_retirement() {
        use crate::embedding as js;
        use wasmtime::{AsContextMut, Val};

        // Give each document its own host-defined falsy callable. The stock
        // Browser fixture has no DOM installer. Use the runtime's designated
        // host marker and keep the JavaScript values distinct across realms.
        let bytes = crate::units::on_compiler_thread(crate::units::testing::browser_with_falsy_callable).unwrap();
        let runtime_module =
            crate::units::quick_module(crate::units::testing::engine(), &bytes).unwrap();
        const SETUP: &str = r#"
            globalThis.allValue=function all(){};
            let ownKey; for (ownKey in (globalThis.alternate ? {eqAmberLeaf:1} : {eqGreenLeaf:1})) {}
            globalThis.ownBundle={key:ownKey, text:JSON.parse('"gr\\u0065en"'),
                box:new String('green'), object:{}, all:allValue, missing:({}).absent};
        "#;
        const SITES: &str = r#"
            (() => {
                function compare(a,b) {
                    return [a.key==='eqGreenLeaf',a.key===b.key,a.text===b.text,a.text==='green',
                        a.box===b.box,a.object===b.object,a.all===b.all,a.all===undefined,
                        a.all==null,typeof a.all==='undefined',!a.all,typeof b.all==='function',
                        a.missing===undefined,b.missing==null,a.object===a.object,
                        typeof a.box==='object'].map(x=>+x).join('');
                }
                globalThis.localProbe=compare;
                const probe=globalThis.rootProbe||compare, a=ownBundle,b=globalThis.donor||a;
                for(let i=0;i<4;i++) {
                    const local=compare(a,b), shared=probe(a,b);
                    if(local!==shared) throw Error('foreign comparison '+local+' '+shared);
                    if(i===3) console.log(local);
                }
            })();
        "#;
        for threshold in [u32::MAX, 2] {
            let run = |warm: bool, generations: &[bool]| {
                let mut f = PolicyFixture::with_module(Default::default(), &runtime_module, |_| {});
                let runtime = f.runtime;
                if threshold == 2 {
                    js::enable_background_tier_up_workers(
                        &mut f.store,
                        64,
                        1,
                        true,
                        crate::units::script_module,
                    )
                    .unwrap();
                }
                let obj_key = f.text("Object");
                let all_key = f.text("allValue");
                let donor_key = f.text("donor");
                let probe_key = f.text("rootProbe");
                if warm {
                    // Move the next unit's name placement. The same deferred
                    // body must be patched against this Store's actual names.
                    f.script("globalThis.padding={aPreviouslyUnregisteredComparisonFixtureName:1};");
                }
                f.script(SETUP);
                let root = f.global();
                let all = f.get(root, "allValue");
                f.call("mark_document_all", &[all]);
                let donor = f.get(root, "ownBundle");
                let key = f.get(donor, "key");
                let offset = f.call("func/fs_string_key_offset", &[key])[0].unwrap_i32();
                assert!(offset > 0);
                let options = crate::lazy::LazyOptions {
                    tier_threshold: Some(threshold),
                    batch_bytes: 1,
                    ..Default::default()
                };
                let snapshot = js::snapshot_independent_lazy_script_unit(&mut f.store, SITES, 0, &options).unwrap();
                let unit = js::compile_lazy_script_snapshot(&snapshot).unwrap();
                let module = crate::units::quick_module(f.store.engine(), &unit.unit.wasm).unwrap();
                let mut answers = Vec::new();
                for &alternate in generations {
                    // A raw linked entry belongs to this maintenance interval.
                    let entry = js::link_lazy_script_unit(&mut f.store, &unit, &module).unwrap();
                    let root_probe = if warm {
                        for _ in 0..2 {
                            f.store.data_mut().stdout.clear();
                            entry
                                .call(&mut f.store, &[], &mut [Val::null_any_ref()])
                                .unwrap_or_else(|e| f.script_error(e, SITES));
                            assert_eq!(
                                f.store.data().stdout,
                                b"1111111011101111\n",
                                "root at {threshold}"
                            );
                            js::finish_tier_up(&mut f.store).unwrap();
                        }
                        Some(f.get(root, "localProbe"))
                    } else {
                        None
                    };
                    retention_child(&mut f, obj_key, 17, |scope| {
                        let child = runtime
                            .get_global(&mut *scope, "global/global_this")
                            .unwrap()
                            .get(&mut *scope);
                        let set = runtime
                            .get_func(&mut *scope, "func/set_property_value_str")
                            .unwrap();
                        set.call(&mut *scope, &[child, donor_key, donor], &mut [])
                            .unwrap();
                        if let Some(probe) = root_probe {
                            set.call(&mut *scope, &[child, probe_key, probe], &mut [])
                                .unwrap();
                        }
                        retention_script(
                            scope,
                            if alternate {
                                "globalThis.alternate=true"
                            } else {
                                "globalThis.alternate=false"
                            },
                            None,
                        );
                        retention_script(scope, SETUP, None);
                        let mut all = [Val::null_any_ref()];
                        runtime
                            .get_func(&mut *scope, "func/get_property_value_str")
                            .unwrap()
                            .call(&mut *scope, &[child, all_key], &mut all)
                            .unwrap();
                        runtime
                            .get_func(&mut *scope, "mark_document_all")
                            .unwrap()
                            .call(&mut *scope, &all, &mut [])
                            .unwrap();
                        for _ in 0..2 {
                            scope.as_context_mut().data_mut().stdout.clear();
                            entry
                                .call(&mut *scope, &[], &mut [Val::null_any_ref()])
                                .unwrap();
                            answers.push(scope.as_context_mut().data().stdout.clone());
                            js::finish_tier_up(&mut *scope).unwrap();
                        }
                    });
                    assert_eq!(retire_module_frame(&mut f).0, 1);
                }
                if threshold == 2 {
                    assert!(js::take_tier_up_totals(&mut f.store).installations > 0);
                }
                (answers, offset)
            };
            let mut oracle = Vec::new();
            let mut fresh_offsets = Vec::new();
            for alternate in [false, true] {
                let (fresh, offset) = run(false, &[alternate]);
                fresh_offsets.push(offset);
                let expected = if alternate {
                    "0011000011101111\n"
                } else {
                    "1111000011101111\n"
                };
                assert!(fresh.iter().all(|s| s == expected.as_bytes()), "{fresh:?}");
                oracle.extend(fresh);
            }
            let (warmed, offset) = run(true, &[false, true]);
            assert!(fresh_offsets.iter().all(|&fresh| fresh != offset));
            assert_eq!(warmed, oracle, "threshold {threshold}");
        }
    }

    #[test]
    fn realm_equality_preserves_eval_undefined() {
        let mut f = PolicyFixture::new();
        f.script(r#"
            function make(undefined) { return eval("(function(value) { return value === undefined; })"); }
            const fromEval = make(9);
            function globalCheck(value) { return value === undefined; }
            for (let i = 0; i < 8; ++i) {
                if (!fromEval(9) || fromEval(void 0) || !globalCheck() || globalCheck(9))
                    throw new Error('lost the environment for undefined');
            }
        "#);
    }

    #[test]
    fn realm_equality_foreign_has_instance() {
        let mut f = PolicyFixture::new();
        let child = f.child();
        let probe = f.get(child, "Object");
        let previous = f.call("func/fs_realm_enter_probe", &[probe])[0];
        f.script(r#"
            globalThis.C = class C {};
            globalThis.sample = new C();
            globalThis.bound = C.bind(null);
        "#);
        f.call("func/fs_realm_restore", &[previous]);
        f.expose("other", child);
        f.script(r#"
            const {C, sample, bound} = other;
            if (!(sample instanceof C) || !(sample instanceof bound) || ({} instanceof C))
                throw Error("foreign ordinary constructor");
            let calls = 0;
            Object.defineProperty(C, Symbol.hasInstance, {get() {
                ++calls;
                return x => x !== sample;
            }});
            if (sample instanceof C || !({} instanceof C) || calls !== 2)
                throw Error("foreign hasInstance getter");
        "#);
    }

    #[test]
    fn realm_instanceof_memo() {
        let mut f = PolicyFixture::new();
        let child = f.child();
        let probe = f.get(child, "Object");
        let previous = f.call("func/fs_realm_enter_probe", &[probe])[0];
        f.script(r#"
            globalThis.family = () => { class A {} class B extends A {} return { A, B, v: new B() }; };
            globalThis.older = () => { function A() {} function B() {} Object.setPrototypeOf(B, A); Object.setPrototypeOf(B.prototype, A.prototype); return { A, B, v: new B() }; };
            globalThis.warm = (v, C) => { let n = 0; for (let i = 0; i < 4; i++) n += v instanceof C; return n; };
        "#);
        f.call("func/fs_realm_restore", &[previous]);
        f.expose("other", child);
        f.script(r#"
            const check = (ok, what) => { if (!ok) throw Error(what); };
            const warm = (v, C) => { let n = 0; for (let i = 0; i < 4; i++) n += v instanceof C; return n; };
            const hook = { value: v => v === 1, configurable: true };
            const hooked = () => class { static [Symbol.hasInstance](v) { return v === 1; } };
            class Mine {} class MineToo extends Mine {}
            const mine = new MineToo();
            const older = () => { function A() {} function B() {} Object.setPrototypeOf(B, A); Object.setPrototypeOf(B.prototype, A.prototype); return { A, B, v: new B() }; };
            for (const make of [other.family, () => ({ A: Mine, B: MineToo, v: mine }), other.older, older]) {
                const { A, B, v } = make(), intrinsic = Object.getPrototypeOf(A);
                const all = () => [warm(v, B), other.warm(v, B), warm({}, B), other.warm({}, B)].join();
                check(all() === '4,4,0,0', 'remembered');
                Object.defineProperty(A, Symbol.hasInstance, hook);
                check(1 instanceof B && other.warm(1, B) === 4 && all() === '0,0,0,0', 'hook from another realm');
                delete A[Symbol.hasInstance];
                check(all() === '4,4,0,0', 'hook deleted');
                for (const set of [Object.setPrototypeOf, other.Object.setPrototypeOf]) {
                    set(A, hooked());
                    check(1 instanceof B && other.warm(1, B) === 4 && all() === '0,0,0,0', 'parent moved');
                    // Either realm's intrinsic hook gives the ordinary answer.
                    for (const root of [Function.prototype, other.Function.prototype]) {
                        set(A, root);
                        check(all() === '4,4,0,0' && !(1 instanceof B), 'intrinsic parent');
                    }
                }
                // The error belongs to the realm of the inherited intrinsic.
                for (const root of [Function.prototype, other.Function.prototype]) {
                    Object.setPrototypeOf(A, root);
                    warm(v, B); other.warm(v, B);
                    const { proxy, revoke } = Proxy.revocable({}, {});
                    revoke();
                    for (const run of [warm, other.warm]) {
                        let error;
                        try { run(Object.create(proxy), B); } catch (e) { error = e; }
                        const expected = root === Function.prototype ? TypeError : other.TypeError;
                        check(error && error.constructor === expected, 'realm of the error');
                    }
                }
                Object.setPrototypeOf(A, intrinsic);
                check(all() === '4,4,0,0', 'restored');
                if (make !== other.older && make !== older) continue;
                // Either realm can replace a writable `prototype`.
                const first = B.prototype;
                for (const set of [Reflect.set, other.Reflect.set]) {
                    const next = {};
                    set(B, 'prototype', next);
                    check(all() === '0,0,0,0' && warm(Object.create(next), B) === 4 && other.warm(Object.create(next), B) === 4, 'prototype replaced');
                    set(B, 'prototype', 1);
                    for (const run of [warm, other.warm]) {
                        let error;
                        try { run(v, B); } catch (e) { error = e; }
                        const expected = make === older ? TypeError : other.TypeError;
                        check(error && error.constructor === expected, 'realm of the primitive prototype error');
                    }
                    set(B, 'prototype', first);
                    check(all() === '4,4,0,0', 'prototype restored');
                }
            }
        "#);
    }

    #[test]
    fn instanceof_memo_stops_at_its_last_epoch() {
        let mut f = PolicyFixture::new();
        let epoch = f.runtime.get_global(&mut f.store, "global/fs_hook_epoch").unwrap();
        epoch.set(&mut f.store, wasmtime::Val::I32(1_073_741_822)).unwrap();
        f.script(r#"
            class A {} class B extends A {}
            const v = new B();
            const is = (v, C) => v instanceof C;
            function F() {}
            const first = F.prototype, f = new F();
            const older = round => {
                for (let i = 0; i < 4; i++) if (!is(f, F) || is({}, F) || is(1, F)) throw Error('function ' + round);
                F.prototype = {};
                if (is(f, F) || !is(new F(), F)) throw Error('function prototype ' + round);
                F.prototype = first;
            };
            for (let i = 0; i < 4; i++) if (!is(v, B) || is(1, B)) throw Error('before');
            older('before');
            for (let round = 0; round < 3; round++) {
                Object.defineProperty(A, Symbol.hasInstance, { value: v => v === 1, configurable: true });
                if (is(v, B) || !is(1, B)) throw Error('hook ' + round);
                delete A[Symbol.hasInstance];
                for (let i = 0; i < 4; i++) if (!is(v, B) || is(1, B) || !is(v, A)) throw Error('deleted ' + round);
                older(round);
            }
        "#);
        assert_eq!(epoch.get(&mut f.store).i32(), Some(0));
    }

    #[test]
    fn realm_tierup_sequential_captures() {
        fn lazy(f: &mut PolicyFixture, text: &str) {
            let policy = crate::lazy::LazyOptions { tier_threshold: Some(32), batch_bytes: 1, ..Default::default() };
            let unit = crate::dynamic::compile_lazy_script_unit(&mut f.store, text, 0, &policy).unwrap();
            let module = crate::units::quick_module(crate::units::testing::engine(), &unit.unit.wasm).unwrap();
            let entry = crate::dynamic::link_lazy_script_unit(&mut f.store, &unit, &module).unwrap();
            entry.call(&mut f.store, &[], &mut [wasmtime::Val::null_any_ref()]).unwrap_or_else(|e| f.script_error(e, text));
            crate::dynamic::finish_tier_up(&mut f.store).unwrap();
        }
        fn source(prefix: &str) -> String {
            let vars = (0..240).map(|i| format!("{prefix}v{i}={i}")).collect::<Vec<_>>().join(",");
            let mut s = format!("(function(){{var {vars};");
            for i in 0..400 {
                let sum = (0..154).map(|j| format!("{prefix}v{}", (i + j) % 240)).collect::<Vec<_>>().join("+");
                s.push_str(&format!("function {prefix}f{i}(){{return {sum}}}"));
            }
            s.push_str("globalThis.captureFunctions=[");
            s.push_str(&(0..10).map(|i|format!("{prefix}f{i}")).collect::<Vec<_>>().join(","));
            s.push_str("];})();");
            s
        }
        // Same-realm sequential scripts are sufficient; the Browser report
        // used separate realms. Also catch a silent wrong-global read when
        // the missing capture's spelling exists on the second realm's global.
        for (second_realm, shadow_global) in [(false, false), (true, false), (true, true)] {
            let mut f = PolicyFixture::new();
            crate::dynamic::enable_background_tier_up_workers(&mut f.store, 64, 1, true, crate::units::script_module).unwrap();
            lazy(&mut f, &source("first"));
            lazy(&mut f, "globalThis.firstCapture=captureFunctions[0];for(var n=0;n<40;n++)firstCapture();");
            assert_eq!(crate::dynamic::take_tier_up_totals(&mut f.store).installations, 1);
            let previous = second_realm.then(|| {
                let child = f.child();
                let probe = f.get(child, "Object");
                let previous = f.call("func/fs_realm_enter_probe", &[probe])[0];
                f.call("func/bp_install", &[]);
                f.script("__offscriptTTInstall(function(x){return x},function(x){return x});");
                previous
            });
            lazy(&mut f, &source("second"));
            if shadow_global { lazy(&mut f, "globalThis.secondv2=900000;"); }
            for group in ["[0]", "[1,2,3]", "[4,5,6,7,8]"] {
                lazy(&mut f, &format!("var group={group};for(var n=0;n<40;n++)for(var k=0;k<group.length;k++){{var id=group[k];var value=captureFunctions[id]();if(value!==11781+154*id)throw new Error('capture '+id+': '+value);}}"));
                // Verify each installed group before warming the next one.
                lazy(&mut f, "for(var k=0;k<group.length;k++){var id=group[k];var value=captureFunctions[id]();if(value!==11781+154*id)throw new Error('native capture '+id+': '+value);}");
            }
            assert_eq!(crate::dynamic::take_tier_up_totals(&mut f.store).installations, 3);
            if let Some(previous) = previous { f.call("func/fs_realm_restore", &[previous]); }
            lazy(&mut f, "if(firstCapture()!==11781)throw new Error('first script capture changed');");
        }
    }

    #[test]
    #[ignore = "requires captured React bundle via OFFSCRIPT_CAPTURE_PROBE_SOURCE"]
    fn realm_tierup_react_receipt_probe() {
        fn lazy(f: &mut PolicyFixture, text: &str) {
            let policy = crate::lazy::LazyOptions { tier_threshold: Some(32), batch_bytes: 1, ..Default::default() };
            let unit = crate::dynamic::compile_lazy_script_unit(&mut f.store, text, 0, &policy).unwrap();
            let module = crate::units::quick_module(crate::units::testing::engine(), &unit.unit.wasm).unwrap();
            let entry = crate::dynamic::link_lazy_script_unit(&mut f.store, &unit, &module).unwrap();
            entry.call(&mut f.store, &[], &mut [wasmtime::Val::null_any_ref()]).unwrap_or_else(|e| f.script_error(e, text));
            crate::dynamic::finish_tier_up(&mut f.store).unwrap();
        }
        let mut f = PolicyFixture::new();
        crate::dynamic::enable_background_tier_up_workers(&mut f.store, 64, 1, true, crate::units::script_module).unwrap();
        lazy(&mut f, "function firstCapture(x){return x+1}for(var i=0;i<40;i++)firstCapture(i);");
        let child=f.child();let probe=f.get(child,"Object");
        let previous=f.call("func/fs_realm_enter_probe",&[probe])[0];
        f.call("func/bp_install",&[]);
        f.script("__offscriptTTInstall(function(x){return x},function(x){return x});");
        let source=std::fs::read_to_string(std::env::var("OFFSCRIPT_CAPTURE_PROBE_SOURCE").unwrap()).unwrap();
        use sha2::Digest;
        assert_eq!(format!("{:x}", sha2::Sha256::digest(source.as_bytes())),
            "80c43f227da4583ffe8ebf73dfb29ae9dd9fa4a3717749b11ae18d5e89b5cb32");
        // Keep the real reconciler and dependency bodies, but replace the
        // TodoMVC/DOM startup with initialization of the ReactDOM module.
        // The five functions retain their original source offsets and ids.
        let source=source.replacen("t.render=function(e,t,n){",
            "globalThis.reactCaptureProbe=[Oa,ii,Nu,Lu,Ki];t.render=function(e,t,n){",1);
        let end=source.find(",(()=>{\"use strict\";var e,t=l(294),n=l.t(t,2),r=l(935);").unwrap();
        let source=format!("{};l(448);}})();",&source[..end]);
        lazy(&mut f,&source);
        lazy(&mut f,"for(var i=0;i<40;i++)for(var j=0;j<5;j++)try{reactCaptureProbe[j]()}catch(e){}");
        lazy(&mut f,"var sameProps={};var current={memoizedProps:sameProps,dependencies:null};var next={pendingProps:sameProps,tag:99,lanes:0,childLanes:0};if(reactCaptureProbe[4](current,next,0)!==null)throw new Error('React Ki result');");
        f.call("func/fs_realm_restore",&[previous]);
    }

    #[test]
    #[ignore = "perf stat instruction probe; REALM_POLICY_BENCH_N controls the loop"]
    fn realm_policy_switch_instruction_probe() {
        let mut f = PolicyFixture::new();
        let child = f.child();
        f.expose("other", child);
        let n = std::env::var("REALM_POLICY_BENCH_N").unwrap_or_else(|_| "200000".into());
        f.script(&format!("function realmPolicyLoop(n) {{ var o={{}}; for(var i=0;i<n;i++) other.Object.getPrototypeOf(o); }} realmPolicyLoop({n});"));
    }


    #[test]
    #[ignore = "template instruction probe; REALM_TEMPLATE_N and REALM_TEMPLATE_TWO"]
    fn realm_template_instruction_probe() {
        let mut f=PolicyFixture::new();
        let source="function templateTag(s){return s}globalThis.templateSite=Function('return templateTag`bench`');";
        f.script(source);
        let two=std::env::var_os("REALM_TEMPLATE_TWO").is_some();
        if two {
            let child=f.prepared_child(222);
            let previous=f.enter(child);
            f.script(source);
            f.call("func/fs_realm_restore",&[previous]);
            f.expose("other",child);
        }
        let n=std::env::var("REALM_TEMPLATE_N").unwrap_or_else(|_|"200000".into());
        let foreign=if two {"other.templateSite();"}else{""};
        f.script(&format!("function templateLoop(n){{for(var i=0;i<n;i++){{templateSite();{foreign}}}}}templateLoop({n});"));
    }

    #[test]
    fn realm_template_browser_identity_and_promotion() {
        let mut f=PolicyFixture::new();
        f.script(POLICY_PROBES);
        let root=f.global();
        let source=r#"function templateTag(s){if(s[0]==='inner')globalThis.nestedInner=s;return s}
          globalThis.templateSite=Function('return templateTag`site${42}tail`');
          globalThis.nestedTemplate=Function('return templateTag`outer${templateTag`inner`}`');
          globalThis.readTemplate=function(fn){return fn()};
          globalThis.firstTemplate=templateSite();
          globalThis.firstNested=nestedTemplate();globalThis.firstInner=nestedInner;
          globalThis.literalIslandFactory=Function('seed','return eval("() => ((tag) => tag`island${seed}`)")');
          globalThis.literalIsland=literalIslandFactory(42)();globalThis.firstIsland=literalIsland(templateTag);"#;
        f.script(source);
        let many_body=format!("return [{}]",(0..24).map(|i|format!("templateTag`site{i}`")).collect::<Vec<_>>().join(","));
        let many=format!("globalThis.manyTemplate=Function({});globalThis.firstMany=manyTemplate();",serde_json::to_string(&many_body).unwrap());
        f.script(&many);
        f.script("globalThis.prototypeKeys=new Map([[Array.prototype,11],[Object.prototype,12]]);");
        f.call("func/fs_template_leave_single_realm",&[]);
        f.script("check(templateSite()===firstTemplate,'native cache repopulation');check(nestedTemplate()===firstNested,'nested cache repopulation');");
        let child=f.prepared_child(222);
        let previous=f.enter(child);
        f.script(source);
        f.script(&many);
        f.expose("other",root);
        f.script("check(readTemplate(other.templateSite)===other.firstTemplate,'foreign callee template realm');");
        f.call("func/fs_realm_restore",&[previous]);
        f.expose("other",child);
        f.script("check(prototypeKeys.get(Array.prototype)===11 && prototypeKeys.get(Object.prototype)===12,'prototype identity hash survives marking');");
        f.script(r#"check(firstTemplate!==other.firstTemplate,'distinct arrays per realm');
          check(firstTemplate.raw!==other.firstTemplate.raw,'distinct raw arrays');
          check(firstIsland!==other.firstIsland && Object.getPrototypeOf(other.firstIsland)===other.Array.prototype,'literal island realm');
          check(firstInner!==other.firstInner && Object.getPrototypeOf(other.firstInner)===other.Array.prototype,'inner nested realm');
          check(Object.getPrototypeOf(firstTemplate)===Array.prototype,'root prototype');
          check(Object.getPrototypeOf(firstTemplate.raw)===Array.prototype,'root raw prototype');
          check(Object.getPrototypeOf(other.firstTemplate)===other.Array.prototype,'child prototype');
          check(Object.getPrototypeOf(other.firstTemplate.raw)===other.Array.prototype,'child raw prototype');
          for(var i=0;i<20;i++) {
            check(templateSite()===firstTemplate,'root identity across tier-up');
            check(other.templateSite()===other.firstTemplate,'child identity across tier-up');
            check(literalIsland(templateTag)===firstIsland && other.literalIsland(other.templateTag)===other.firstIsland,'literal islands across tiers');
            check(readTemplate(other.templateSite)===other.firstTemplate,'foreign function keeps its realm');
            check(nestedTemplate()===firstNested,'nested root identity');
            check(other.nestedTemplate()===other.firstNested,'nested child identity');
            check(nestedInner===firstInner && other.nestedInner===other.firstInner,'inner nested identities');
            var ownMany=manyTemplate(),foreignMany=other.manyTemplate();
            for(var k=0;k<24;k++) {
              check(ownMany[k]===firstMany[k] && foreignMany[k]===other.firstMany[k],'identity after map growth/tier-up');
              check(ownMany[k]!==foreignMany[k],'separate grown maps');
            }
          }
          check(Object.isFrozen(firstTemplate)&&Object.isFrozen(firstTemplate.raw),'frozen root');
          check(Object.isFrozen(other.firstTemplate)&&Object.isFrozen(other.firstTemplate.raw),'frozen child');
          other.Array.prototype[0]=17;
          var holes=new other.Array(2);
          check(Array.prototype.map.call(holes,function(x){return x+1})[0]===18,'foreign Array prototype invalidation');
          Object.defineProperty(other.Object.prototype,'1',{value:25,writable:true,configurable:true});
          check(Array.prototype.map.call(holes,function(x){return x+1})[1]===26,'foreign Object prototype invalidation');
          delete other.Array.prototype[0];delete other.Object.prototype[1];"#);
        let totals=f.store.data_mut().embedded.take_lazy_totals();
        if let Ok(threshold)=std::env::var("OFFSCRIPT_TIER_THRESHOLD") {
            assert!(totals.bytecode_requests>0,"interpreter execution was exercised");
            if threshold=="2" {assert!(totals.heat_promotions>0,"tier-up was exercised");}
            if threshold=="inf" {assert_eq!(totals.heat_promotions,0);}
        }
    }

    #[test]
    fn realm_template_browser_allocates_only_for_evaluated_sites() {
        let mut f=PolicyFixture::new();
        f.script(POLICY_PROBES);
        let map_global=f.runtime.get_global(&mut f.store,"global/fs_templates").unwrap();
        let ty=map_global.ty(&f.store);
        let map_id=f.store.gc_heap_type_id(ty.content().as_ref().unwrap().heap_type()).unwrap();
        let source=format!("function dormantTemplateSites(tag){{{}}}function evaluatedTemplateSite(tag){{return tag`used`}}",
            (0..100).map(|i|format!("tag`unused{i}`;")).collect::<String>());
        f.script(&source);
        assert!(map_global.get(&mut f.store).unwrap_anyref().is_none(),"linking dormant sites must not allocate a map");
        let child=f.prepared_child(222);
        let previous=f.enter(child);
        f.script(&source);
        assert!(map_global.get(&mut f.store).unwrap_anyref().is_none(),"realm creation must not allocate a map");
        f.call("func/fs_realm_restore",&[previous]);
        f.store.gc(None).unwrap();
        assert_eq!(f.store.gc_heap_object_statistics().unwrap().iter().find(|r|r.0==map_id).map_or(0,|r|r.1),0);
        for foreign in [false,true] {
            let previous=foreign.then(||f.enter(child));
            f.script("for(var i=0;i<10;i++)globalThis.evaluatedTemplate=evaluatedTemplateSite(function(s){return s});");
            let map=map_global.get(&mut f.store).unwrap_anyref().unwrap().as_struct(&f.store).unwrap().unwrap();
            assert_eq!(map.field(&mut f.store,1).unwrap().unwrap_i32(),1,"one evaluated site, regardless of dormant sites or tier-up");
            let entries=map.field(&mut f.store,0).unwrap().unwrap_anyref().unwrap().as_array(&f.store).unwrap().unwrap();
            assert_eq!(entries.len(&f.store).unwrap(),16,"initial capacity must not depend on the program's site count");
            if let Some(previous)=previous {f.call("func/fs_realm_restore",&[previous]);}
        }
        f.store.gc(None).unwrap();
        assert_eq!(f.store.gc_heap_object_statistics().unwrap().iter().find(|r|r.0==map_id).map_or(0,|r|r.1),2,"one map per used realm, not per linked module");
    }

    #[test]
    fn realm_retention_reclaims_shapes_and_preserves_sites() {
        use wasmtime::{RootScope, Val};

        let mut f = PolicyFixture::new();
        let runtime = f.runtime;
        f.script(include_str!("../tests/js/shape_reclamation_sites.js"));
        let object_key = f.text("Object");
        let shape_global = |store: &mut wasmtime::Store<crate::host::Host>, name| {
            runtime.get_global(&mut *store, name).unwrap().get(store).unwrap_i32()
        };
        let census = |store: &mut wasmtime::Store<crate::host::Host>| {
            (shape_global(store, "global/fs_property_shape_count"),
             shape_global(store, "global/fs_property_shape_words"))
        };
        let mut reclaimed = 0;
        for round in 0..3 {
            let before_release;
            {
                let mut scope = RootScope::new(&mut f.store);
                let child = crate::embedding::create_realm(&mut scope, runtime, 1000 + round).unwrap();
                let mut object = [Val::null_any_ref()];
                runtime.get_func(&mut scope, "func/get_property_value_str").unwrap()
                    .call(&mut scope, &[Val::AnyRef(child), object_key], &mut object).unwrap();
                let mut previous = [Val::null_any_ref()];
                runtime.get_func(&mut scope, "func/fs_realm_enter_probe").unwrap()
                    .call(&mut scope, &object, &mut previous).unwrap();

                let make = runtime.get_func(&mut scope, "func/fs_property_transition").unwrap();
                let root = runtime.get_global(&mut scope, "global/fs_empty_property_shape")
                    .unwrap().get(&mut scope);
                // Unique branches with 16 words of key storage each. Saturate
                // the 32,768-shape registry on each round without hitting the
                // unrelated interned-name budget, then verify census reclamation
                // and monotonic wide IDs (> 65,535).
                let mut output = [Val::null_any_ref()];
                let mut created = 0usize;
                'fill: for i in 0..4200 {
                    let mut parent = root;
                    for depth in 0..8 {
                        let key = Val::I32((1 << 30) + i * 8 + depth);
                        make.call(&mut scope, &[parent, key], &mut output).unwrap();
                        if output[0].anyref().unwrap().is_none() {
                            break 'fill;
                        }
                        parent = output[0];
                        created += 1;
                    }
                }
                assert!(created >= 30000, "expected to saturate the 32,768 shape table (created {created})");
                let read = |scope: &mut RootScope<_>, name| {
                    runtime.get_global(&mut *scope, name).unwrap().get(scope).unwrap_i32()
                };
                before_release = (read(&mut scope, "global/fs_property_shape_count"),
                                  read(&mut scope, "global/fs_property_shape_words"));
                runtime.get_func(&mut scope, "func/fs_realm_restore").unwrap()
                    .call(&mut scope, &previous, &mut []).unwrap();
            }
            unsafe { crate::embedding::release_unused_script_units(&mut f.store) }.unwrap();
            let after_release = census(&mut f.store);
            assert!(before_release.0 - after_release.0 >= 30000);
            assert!(before_release.1 - after_release.1 >= 30000);
            reclaimed += before_release.0 - after_release.0;
            f.script("shapeReclamationSites(true);");
        }
        assert!(reclaimed > 32768);
        assert!(shape_global(&mut f.store, "global/fs_property_shape_last_id") > 65535);
    }

    #[test]
    fn realm_retention_linked_ingredients() {
        use wasmtime::{RootScope, Val};
        let cases = [
            ("empty", ""),
            ("object", "globalThis.retirePayload={value:1};"),
            ("declaration", "function RetiredFunction(){return 1;}"),
            ("closure", "var captured=1;globalThis.retirePayload=function(){return captured;};"),
            ("called-function", "function RetiredFunction(){return 1;}for(var i=0;i<3;i++)RetiredFunction();"),
            ("global-const", "const retiredObject={value:1};function getRetired(){return retiredObject;}for(var i=0;i<3;i++)getRetired();"),
            ("constructor", "function RetiredConstructor(x){this.field=x;}new RetiredConstructor(1);new RetiredConstructor(2);"),
            ("accessor", "var captured=1;Object.defineProperty(globalThis,'retiredGetter',{get:function(){return captured;}});"),
            // A method that reads its class's own name caches the binding per site (src/class_self.rs).
            ("class-self", "class RetiredClass{static make(){return new RetiredClass;}again(){return RetiredClass;}}for(var i=0;i<3;i++)RetiredClass.make().again();"),
            ("combined", "var captured=1;function RetiredConstructor(x){this.field=x;}new RetiredConstructor(1);new RetiredConstructor(2);globalThis.retirePayload=function(){return captured;};Object.defineProperty(globalThis,'retiredGetter',{get:function(){return captured;}});"),
        ];
        let mut failures=Vec::new();
        for (pass,threshold) in [None,None,None,Some(u32::MAX),Some(2)].into_iter().enumerate() {
            for (label,source) in cases {
                let mut f=PolicyFixture::new();let runtime=f.runtime;let key=f.text("Object");
                let ty=runtime.get_global(&mut f.store,"global/fs_realm").unwrap().ty(&f.store);
                let realm_id=f.store.gc_heap_type_id(ty.content().as_ref().unwrap().heap_type()).unwrap();
                let mut diagnostic_names=Vec::new();
                {
                    let mut scope=RootScope::new(&mut f.store);
                    let child=crate::embedding::create_realm(&mut scope,runtime,777).unwrap();
                    let mut object=[Val::null_any_ref()];
                    runtime.get_func(&mut scope,"func/get_property_value_str").unwrap().call(&mut scope,&[Val::AnyRef(child),key],&mut object).unwrap();
                    let mut previous=[Val::null_any_ref()];
                    runtime.get_func(&mut scope,"func/fs_realm_enter_probe").unwrap().call(&mut scope,&object,&mut previous).unwrap();
                    if !source.is_empty() {
                        let entry=if let Some(threshold)=threshold {
                            let policy=crate::lazy::LazyOptions{tier_threshold:Some(threshold),batch_bytes:1,..Default::default()};
                            let unit=crate::dynamic::compile_lazy_script_unit(&mut scope,source,0,&policy).unwrap();
                            let module=crate::units::quick_module(crate::units::testing::engine(),&unit.unit.wasm).unwrap();
                            crate::dynamic::link_lazy_script_unit(&mut scope,&unit,&module).unwrap()
                        } else {
                            let mut unit=crate::dynamic::compile_script_unit(&mut scope,source).unwrap();
                            if pass==2 {unit.wasm=crate::wasm_names::without_names(unit.wasm).unwrap();}
                            let module=crate::units::quick_module(crate::units::testing::engine(),&unit.wasm).unwrap();
                            let mut names=Vec::new();
                            for payload in wasmparser::Parser::new(0).parse_all(&unit.wasm) {
                                if let wasmparser::Payload::CustomSection(section)=payload.unwrap() {
                                    if let wasmparser::KnownCustom::Name(reader)=section.as_known() {
                                        for part in reader {if let wasmparser::Name::Global(map)=part.unwrap() {for entry in map {
                                            let entry=entry.unwrap(); names.resize(names.len().max(entry.index as usize+1),String::new());names[entry.index as usize]=entry.name.into();
                                        }}}
                                    }
                                }
                            }
                            diagnostic_names.push((module.clone(),names));
                            let restored=(pass==1).then(||crate::dynamic::decode_script_unit(&crate::dynamic::encode_script_unit(&unit)).unwrap());
                            crate::dynamic::link_script_unit(&mut scope,restored.as_ref().unwrap_or(&unit),&module).unwrap()
                        };
                        entry.call(&mut scope,&[],&mut[Val::null_any_ref()]).unwrap();
                    }
                    runtime.get_func(&mut scope,"func/fs_realm_restore").unwrap().call(&mut scope,&previous,&mut[]).unwrap();
                }
                crate::dynamic::finish_tier_up(&mut f.store).unwrap();
                
                f.store.gc(None).unwrap();
                let count=f.store.gc_heap_object_statistics().unwrap().iter().find(|r|r.0==realm_id).map_or(0,|r|r.1);
                eprintln!("retention {threshold:?} {label}: realms={count} bytes={}",f.store.gc_heap_allocated_bytes());
                if count!=1 {
                    for path in f.store.gc_retaining_paths(realm_id,&diagnostic_names).unwrap(){eprintln!("  {path}");}
                    failures.push((threshold,label,count));
                }
            }
        }
        assert!(failures.is_empty(),"retained realms: {failures:?}");
    }

    #[cfg(offscript_jspi)]
    #[test]
    fn owned_continuations_protect_units_and_release_abandoned_realms() {
        use wasmtime::{CodeBuilder, ExternRef, Func, Instance, OwnedContinuation, RootScope, Val};
        use crate::units::{self, testing};
        for threshold in [None, Some(u32::MAX), Some(2)] {
            let mut f = PolicyFixture::new();
            let runtime = f.runtime;
            let realm_ty = runtime.get_global(&mut f.store, "global/fs_realm").unwrap().ty(&f.store);
            let realm_id = f.store.gc_heap_type_id(realm_ty.content().as_ref().unwrap().heap_type()).unwrap();
            let object_key = f.text("Object");
            let closure_key = f.text("suspendedClosure");
            if threshold == Some(2) {
                crate::dynamic::enable_background_tier_up_workers(&mut f.store, 64, 1, true, units::script_module).unwrap();
            }
            f.store.data_mut().module_loader = Some(Box::new(|_, _, key, _| crate::embedding::ModuleAnswer::Ready {
                key: key.into(), url: key.into(), source:
                    "const linkedClosure=globalThis.suspendedClosure; export function read(){return linkedClosure()} globalThis.suspendedClosure=read;".into(),
            }));
            let boundary = Func::wrap(&mut f.store, |mut c: wasmtime::Caller<'_, crate::host::Host>| OwnedContinuation::check_current_suspend_boundary(&mut c));
            let bytes = wat::parse_str(crate::web_assembly::jspi_tests::ADAPTER).unwrap();
            let mut builder = CodeBuilder::new(testing::engine());
            // SAFETY: original fixed adapter; every suspend follows its returned gate.
            unsafe { builder.wasm_binary(&bytes, None).unwrap().offscript_owned_continuations(); }
            let module = builder.compile_module().unwrap();
            let adapter = Instance::new(&mut f.store, &module, &[boundary.into()]).unwrap();
            let activation = OwnedContinuation::new(&mut f.store, adapter, 1, &[]).unwrap();
            let start = adapter.get_func(&mut f.store, "start").unwrap();
            let resume = adapter.get_func(&mut f.store, "resume").unwrap();
            {
                let mut scope = RootScope::new(&mut f.store);
                let child = crate::embedding::create_realm(&mut scope, runtime, 123).unwrap();
                let mut probe = [Val::null_any_ref()];
                runtime.get_func(&mut scope, "func/get_property_value_str").unwrap().call(&mut scope, &[Val::AnyRef(child), object_key], &mut probe).unwrap();
                let mut previous = [Val::null_any_ref()];
                runtime.get_func(&mut scope, "func/fs_realm_enter_probe").unwrap().call(&mut scope, &probe, &mut previous).unwrap();
                let source = "(function(){var captured=40;globalThis.suspendedClosure=function(){return captured+2};for(var i=0;i<12;i++)suspendedClosure();})();";
                let entry = if let Some(threshold) = threshold {
                    let policy = crate::lazy::LazyOptions { tier_threshold: Some(threshold), batch_bytes: 1, ..Default::default() };
                    let unit = crate::dynamic::compile_lazy_script_unit(&mut scope, source, 0, &policy).unwrap();
                    let native = units::quick_module(testing::engine(), &unit.unit.wasm).unwrap();
                    crate::dynamic::link_lazy_script_unit(&mut scope, &unit, &native).unwrap()
                } else {
                    let unit = crate::dynamic::compile_script_unit(&mut scope, source).unwrap();
                    let native = units::quick_module(testing::engine(), &unit.wasm).unwrap();
                    crate::dynamic::link_script_unit(&mut scope, &unit, &native).unwrap()
                };
                entry.call(&mut scope, &[], &mut [Val::null_any_ref()]).unwrap();
                assert_eq!(crate::embedding::import_module(&mut scope, runtime, "parked").unwrap(), crate::embedding::ModuleEntry::Evaluated);
                let mut closure = [Val::null_any_ref()];
                runtime.get_func(&mut scope, "func/get_property_value_str").unwrap().call(&mut scope, &[Val::AnyRef(child), closure_key], &mut closure).unwrap();
                let value = ExternRef::convert_any(&mut scope, closure[0].unwrap_anyref().copied().unwrap()).unwrap();
                activation.call(&mut scope, &start, &[Val::ExternRef(Some(value))], &mut [Val::null_extern_ref()]).unwrap();
                runtime.get_func(&mut scope, "func/fs_realm_restore").unwrap().call(&mut scope, &previous, &mut []).unwrap();
                // No raw script-unit or child-realm handle escapes this scope.
            }
            crate::dynamic::finish_tier_up(&mut f.store).unwrap();
            // SAFETY: all ordinary script-entry handles are discarded. The
            // continuation roots a JS Function, not a raw foreign Wasm import.
            unsafe { crate::embedding::release_unused_script_units(&mut f.store).unwrap(); }
            let paths = f.store.gc_retaining_paths(realm_id, &[]).unwrap();
            for path in &paths { eprintln!("pending activation {threshold:?}: {path}"); }
            assert_eq!(paths.len(), 2, "captured closure keeps its realm alive");
            assert!(paths.iter().any(|p| p.starts_with("continuation stack/payload")), "{paths:?}");
            {
                let mut scope = RootScope::new(&mut f.store);
                let mut out = [Val::null_extern_ref()];
                for _ in 0..2 { activation.call(&mut scope, &resume, &[Val::null_extern_ref()], &mut out).unwrap(); }
                let closure = wasmtime::AnyRef::convert_extern(&mut scope, out[0].unwrap_externref().copied().unwrap()).unwrap();
                let mut args = [Val::null_any_ref()];
                runtime.get_func(&mut scope, "func/create_arguments_0").unwrap().call(&mut scope, &[], &mut args).unwrap();
                let mut result = [Val::null_any_ref()];
                runtime.get_func(&mut scope, "func/call_function").unwrap().call(&mut scope, &[Val::AnyRef(Some(closure)), Val::null_any_ref(), args[0], Val::null_any_ref()], &mut result).unwrap();
                let mut expected = [Val::null_any_ref()];
                runtime.get_func(&mut scope, "func/new_number").unwrap().call(&mut scope, &[Val::F64(42.0f64.to_bits())], &mut expected).unwrap();
                let mut equal = [Val::null_any_ref()];
                runtime.get_func(&mut scope, "func/strict_equal").unwrap().call(&mut scope, &[result[0], expected[0]], &mut equal).unwrap();
                assert_eq!(equal[0].unwrap_anyref().unwrap().unwrap_i31(&scope).unwrap().get_i32(), 1);
                // Abandon a genuinely suspended activation, not a completed one.
                let captured = out[0];
                activation.call(&mut scope, &start, &[captured], &mut out).unwrap();
            }
            drop(activation);
            assert_eq!(OwnedContinuation::usage(&f.store).allocated_stacks, 1, "physical census does not perform cleanup");
            unsafe { crate::embedding::release_unused_script_units(&mut f.store).unwrap(); }
            let paths = f.store.gc_retaining_paths(realm_id, &[]).unwrap();
            for path in &paths { eprintln!("abandoned activation {threshold:?}: {path}"); }
            assert_eq!(paths.len(), 1, "abandoned stack must release the discarded realm");
            assert_eq!(crate::dynamic::retention_host_counts(&f.store).2, 0, "abandoned module graph");
            assert_eq!(OwnedContinuation::usage(&f.store).allocated_stacks, 0);
        }
    }

    #[cfg(offscript_jspi)]
    #[test]
    fn promising_reaction_owns_native_stack_and_child_realm() {
        use wasmtime::{OwnedContinuation, RootScope, Val};
        let mut f = PolicyFixture::new();
        let runtime = f.runtime;
        let realm_ty = runtime.get_global(&mut f.store, "global/fs_realm").unwrap().ty(&f.store);
        let realm_id = f.store.gc_heap_type_id(realm_ty.content().as_ref().unwrap().heap_type()).unwrap();
        let bytes = wat::parse_str(r#"(module
            (import "env" "pause" (func $pause (param externref)))
            (func (export "keep") (param externref) (result externref)
                local.get 0 call $pause local.get 0)
        )"#).unwrap();
        f.script(&format!(r#"
            globalThis.awaited = null;
            globalThis.unblock = null;
            globalThis.hold = WebAssembly.promising(new WebAssembly.Instance(
                new WebAssembly.Module(new Uint8Array({bytes:?})), {{env: {{
                    pause: new WebAssembly.Suspending(held => {{
                        const pair = Promise.withResolvers();
                        held.backToPromise = pair.promise;
                        globalThis.awaited = pair.promise;
                        globalThis.unblock = pair.resolve;
                        return pair.promise;
                    }})
                }}}}
            ).exports.keep);
        "#));
        assert_eq!(OwnedContinuation::usage(&f.store).allocated_stacks, 0);
        {
            let key = f.text("heldRealm");
            let global = f.global();
            let mut scope = RootScope::new(&mut f.store);
            let child = crate::embedding::create_realm(&mut scope, runtime, 731).unwrap();
            runtime.get_func(&mut scope, "func/set_property_value_str").unwrap()
                .call(&mut scope, &[global, key, Val::AnyRef(child)], &mut []).unwrap();
        }
        f.script(r#"
            globalThis.output = hold(heldRealm);
            delete globalThis.heldRealm;
        "#);
        assert_eq!(OwnedContinuation::usage(&f.store).allocated_stacks, 1);
        // Reclaim linked script instances while the only surviving edge to
        // realm 731 should run through the native stack's GC snapshot.
        unsafe { crate::embedding::release_unused_script_units(&mut f.store).unwrap(); }
        let paths = f.store.gc_retaining_paths(realm_id, &[]).unwrap();
        assert_eq!(paths.len(), 2, "{paths:?}");
        assert!(paths.iter().all(|p| !p.starts_with("continuation stack/payload")), "{paths:?}");
        eprintln!("parked realm: {paths:?}");

        // The snapshot was moved by GC. Resume through it, call the child
        // realm's intrinsic, and park the recovered value a second time.
        f.script(r#"
            globalThis.moved = false;
            output.then(value => {
                moved = value.Object !== Object && typeof value.Object === "function";
                globalThis.output = hold(value);
            });
            unblock();
            __fsDrain();
            if (!moved) throw new Error("lost parked realm reference");
        "#);
        assert_eq!(OwnedContinuation::usage(&f.store).allocated_stacks, 1);

        // Keep the returned promise live. The awaited promise and child
        // realm now have only the cycle through reaction and snapshot.
        f.script(r#"
            globalThis.awaited = null;
            globalThis.unblock = null;
            if (!(output instanceof Promise)) throw new Error("lost result capability");
        "#);
        f.store.gc(None).unwrap();
        unsafe { crate::embedding::release_unused_script_units(&mut f.store).unwrap(); }
        let paths = f.store.gc_retaining_paths(realm_id, &[]).unwrap();
        assert_eq!(paths.len(), 1, "{paths:?}");
        assert_eq!(OwnedContinuation::usage(&f.store).allocated_stacks, 0);
        assert_eq!(OwnedContinuation::usage(&f.store).active_handles, 0);
    }

    #[cfg(offscript_jspi)]
    #[test]
    fn promising_export_resumes_in_its_realm_at_store_limit() {
        use wasmtime::OwnedContinuation;
        let mut f = PolicyFixture::new();
        let other = f.child();
        f.expose("other", other);
        let bytes = wat::parse_str(r#"(module
            (import "env" "pause" (func $pause))
            (func (export "trap") call $pause unreachable)
        )"#).unwrap();
        let budget = f.runtime.get_global(&mut f.store, "global/fs_call_budget").unwrap();
        let before = budget.get(&mut f.store).unwrap_i32();
        f.script(&format!(r#"
            globalThis.results = [];
            const pair = Promise.withResolvers();
            globalThis.releaseWait = pair.resolve;
            const instance = new WebAssembly.Instance(new WebAssembly.Module(new Uint8Array({bytes:?})), {{
                env: {{pause: new WebAssembly.Suspending(() => pair.promise)}}
            }});
            globalThis.run = other.WebAssembly.promising(instance.exports.trap);
            for (let i=0; i<33; i++) {{
                const pending = run();
                if (!(pending instanceof other.Promise)) throw new Error("wrong promising realm");
                pending.catch(e => results.push(e));
            }}
        "#));
        let usage = OwnedContinuation::usage(&f.store);
        assert_eq!(usage.allocated_stacks, 32);
        assert_eq!(usage.reserved_stack_bytes, 64 << 20);
        f.store.gc(None).unwrap();
        assert_eq!(OwnedContinuation::usage(&f.store).allocated_stacks, 32);
        unsafe { crate::embedding::release_unused_script_units(&mut f.store).unwrap(); }
        f.script(r#"
            releaseWait();
            __fsDrain();
            const limited = results.filter(e => e instanceof other.RangeError);
            const trapped = results.filter(e => e instanceof other.WebAssembly.RuntimeError);
            if (limited.length !== 1 || trapped.length !== 32) throw new Error("wrong realm or limit");
        "#);
        assert_eq!(budget.get(&mut f.store).unwrap_i32(), before);
        assert_eq!(OwnedContinuation::usage(&f.store).allocated_stacks, 0);
        assert_eq!(OwnedContinuation::usage(&f.store).active_handles, 0);
    }

    #[test]
    fn realm_retention_release_preserves_escaped_functions_and_generators() {
        use wasmtime::{RootScope,Val};
        for threshold in [None,Some(u32::MAX),Some(2)] {
            let mut f=PolicyFixture::new();let runtime=f.runtime;let parent=f.global();let object_key=f.text("Object");
            let function_key=f.text("retentionEscaped");let generator_key=f.text("retentionGenerator");
            let ty=runtime.get_global(&mut f.store,"global/fs_realm").unwrap().ty(&f.store);let id=f.store.gc_heap_type_id(ty.content().as_ref().unwrap().heap_type()).unwrap();
            let mut retained_artifacts=Vec::new();
            if threshold==Some(2) {crate::embedding::enable_background_tier_up(&mut f.store,32).unwrap();}
            {
                let mut scope=RootScope::new(&mut f.store);let child=crate::embedding::create_realm(&mut scope,runtime,123).unwrap();
                let mut object=[Val::null_any_ref()];runtime.get_func(&mut scope,"func/get_property_value_str").unwrap().call(&mut scope,&[Val::AnyRef(child),object_key],&mut object).unwrap();
                let mut previous=[Val::null_any_ref()];runtime.get_func(&mut scope,"func/fs_realm_enter_probe").unwrap().call(&mut scope,&object,&mut previous).unwrap();
                for source in ["var captured=40;globalThis.retentionEscaped=function(x){return captured+x};for(var i=0;i<8;i++)retentionEscaped(i);", "globalThis.retentionGenerator=(function*(){yield captured;return captured+2})();retentionGenerator.next();"] {
                let entry=if let Some(threshold)=threshold {
                    let policy=crate::lazy::LazyOptions{tier_threshold:Some(threshold),batch_bytes:1,..Default::default()};
                    let unit=crate::dynamic::compile_lazy_script_unit(&mut scope,source,0,&policy).unwrap();let module=crate::units::quick_module(crate::units::testing::engine(),&unit.unit.wasm).unwrap();
                    let entry=crate::dynamic::link_lazy_script_unit(&mut scope,&unit,&module).unwrap();
                    retained_artifacts.push(unit);entry
                } else {
                    let unit=crate::dynamic::compile_script_unit(&mut scope,source).unwrap();let module=crate::units::quick_module(crate::units::testing::engine(),&unit.wasm).unwrap();
                    crate::dynamic::link_script_unit(&mut scope,&unit,&module).unwrap()
                };
                entry.call(&mut scope,&[],&mut[Val::null_any_ref()]).unwrap();
                }
                for key in [function_key,generator_key] {
                    let mut value=[Val::null_any_ref()];runtime.get_func(&mut scope,"func/get_property_value_str").unwrap().call(&mut scope,&[Val::AnyRef(child),key],&mut value).unwrap();
                    runtime.get_func(&mut scope,"func/set_property_value_str").unwrap().call(&mut scope,&[parent,key,value[0]],&mut[]).unwrap();
                }
                runtime.get_func(&mut scope,"func/fs_realm_restore").unwrap().call(&mut scope,&previous,&mut[]).unwrap();
            }
            crate::dynamic::finish_tier_up(&mut f.store).unwrap();
            let pending=crate::embedding::take_tier_up_requests(&mut f.store).unwrap();
            if threshold==Some(2) {assert!(!pending.is_empty(),"a pending request must pin compiler input, not the realm");}

            // SAFETY: no public script-entry handles escape the RootScope.
            unsafe{crate::embedding::release_unused_script_units(&mut f.store).unwrap();}
            f.script("if(retentionEscaped(2)!==42)throw Error('escaped function');var result=retentionGenerator.next();if(result.value!==42||!result.done)throw Error('suspended generator');result=null;");
            f.store.gc(None).unwrap();assert_eq!(f.store.gc_heap_object_statistics().unwrap().iter().find(|r|r.0==id).map_or(0,|r|r.1),2);
            f.script("delete globalThis.retentionEscaped;delete globalThis.retentionGenerator;");
            unsafe{crate::embedding::release_unused_script_units(&mut f.store).unwrap();}
            f.store.gc(None).unwrap();let count=f.store.gc_heap_object_statistics().unwrap().iter().find(|r|r.0==id).map_or(0,|r|r.1);
            if count!=1 {for path in f.store.gc_retaining_paths(id,&[]).unwrap(){eprintln!("escaped path {threshold:?}: {path}");}}
            assert_eq!(count,1,"last escaped reference dropped, {threshold:?}");
            assert_eq!(crate::dynamic::retention_host_counts(&f.store).0,0,"cached artifacts must not pin instantiated namespaces");
            for request in pending {assert!(!crate::embedding::cancel_tier_up(&mut f.store,request.ticket()),"maintenance must cancel dead tickets");}
            drop(retained_artifacts);

        }
    }

    #[test]
    fn realm_retention_shared_feedback_preserves_installed_modes() {
        let mut f=PolicyFixture::new();f.script("var feedbackOverwrite=false;");
        let source="function FeedbackCtor(a,b,c){this.x=a;this.y=b;this.z=c} FeedbackCtor.call(feedbackOverwrite?{x:0,y:0,z:0}:{},1,2,3);";
        let policy=crate::lazy::LazyOptions{tier_threshold:Some(u32::MAX),batch_bytes:1,..Default::default()};
        for second in [false,true] {
            if second {f.script("globalThis.savedFeedbackCtor=FeedbackCtor;feedbackOverwrite=true;");}
            let unit=crate::dynamic::compile_lazy_script_unit(&mut f.store,source,0,&policy).unwrap();
            let module=crate::units::quick_module(crate::units::testing::engine(),&unit.unit.wasm).unwrap();
            crate::dynamic::link_lazy_script_unit(&mut f.store,&unit,&module).unwrap().call(&mut f.store,&[],&mut[wasmtime::Val::null_any_ref()]).unwrap();
        }
        f.script("for(var i=0;i<3;i++){var o={x:0,y:0,z:0};savedFeedbackCtor.call(o,7,8,9);if(o.x!==7||o.y!==8||o.z!==9)throw Error('shared feedback mode');}");
    }

    #[test]
    fn realm_retention_host_module_partitions() {
        use wasmtime::{RootScope,Val};
        let mut f=PolicyFixture::new();let runtime=f.runtime;let key=f.text("Object");
        f.store.data_mut().module_loader=Some(Box::new(|_,_,_,_|crate::embedding::ModuleAnswer::Ready {
            key:"retention-module".into(),url:"https://example.test/module.js".into(),source:"export const n=42".into(),
        }));
        assert!(matches!(crate::embedding::import_module(&mut f.store,runtime,"m").unwrap(),crate::embedding::ModuleEntry::Evaluated));
        for _ in 0..5 {
            {
                let mut scope=RootScope::new(&mut f.store);let child=crate::embedding::create_realm(&mut scope,runtime,555).unwrap();
                let mut object=[Val::null_any_ref()];runtime.get_func(&mut scope,"func/get_property_value_str").unwrap().call(&mut scope,&[Val::AnyRef(child),key],&mut object).unwrap();
                let mut previous=[Val::null_any_ref()];runtime.get_func(&mut scope,"func/fs_realm_enter_probe").unwrap().call(&mut scope,&object,&mut previous).unwrap();
                assert!(matches!(crate::embedding::import_module(&mut scope,runtime,"m").unwrap(),crate::embedding::ModuleEntry::Evaluated));
                runtime.get_func(&mut scope,"func/fs_realm_restore").unwrap().call(&mut scope,&previous,&mut[]).unwrap();
            }
            // No public script-link handles remain; retain the parent's module.
            unsafe{crate::embedding::release_unused_script_units(&mut f.store).unwrap();}
            assert_eq!(crate::dynamic::retention_host_counts(&f.store).2,1);
            assert_eq!(crate::dynamic::retention_host_counts(&f.store).7,1);
        }
    }

    #[test]
    fn realm_retention_runtime_constructor_cache() {
        use wasmtime::{RootScope,Val};
        let mut f=PolicyFixture::new();let runtime=f.runtime;let parent=f.global();let promise=f.get(parent,"Promise");let resolve=f.get(promise,"resolve");let object_key=f.text("Object");let key=f.text("ForeignPromise");
        let ty=runtime.get_global(&mut f.store,"global/fs_realm").unwrap().ty(&f.store);let id=f.store.gc_heap_type_id(ty.content().as_ref().unwrap().heap_type()).unwrap();
        {
            let mut scope=RootScope::new(&mut f.store);let child=crate::embedding::create_realm(&mut scope,runtime,999).unwrap();
            let mut object=[Val::null_any_ref()];runtime.get_func(&mut scope,"func/get_property_value_str").unwrap().call(&mut scope,&[Val::AnyRef(child),object_key],&mut object).unwrap();
            let mut previous=[Val::null_any_ref()];runtime.get_func(&mut scope,"func/fs_realm_enter_probe").unwrap().call(&mut scope,&object,&mut previous).unwrap();
            let unit=crate::dynamic::compile_script_unit(&mut scope,"function ForeignPromise(executor){executor(function(){},function(){})};globalThis.ForeignPromise=ForeignPromise;").unwrap();
            let module=crate::units::quick_module(crate::units::testing::engine(),&unit.wasm).unwrap();
            crate::dynamic::link_script_unit(&mut scope,&unit,&module).unwrap().call(&mut scope,&[],&mut[Val::null_any_ref()]).unwrap();
            let mut constructor=[Val::null_any_ref()];runtime.get_func(&mut scope,"func/get_property_value_str").unwrap().call(&mut scope,&[Val::AnyRef(child),key],&mut constructor).unwrap();
            runtime.get_func(&mut scope,"func/fs_realm_restore").unwrap().call(&mut scope,&previous,&mut[]).unwrap();
            let mut args=[Val::null_any_ref()];runtime.get_func(&mut scope,"func/create_arguments_1").unwrap().call(&mut scope,&[Val::null_any_ref()],&mut args).unwrap();
            for _ in 0..3 {runtime.get_func(&mut scope,"func/call_function").unwrap().call(&mut scope,&[resolve,constructor[0],args[0],Val::null_any_ref()],&mut[Val::null_any_ref()]).unwrap();}
            runtime.get_func(&mut scope,"func/fs_promise_drain").unwrap().call(&mut scope,&[],&mut[]).unwrap();
        }
        f.store.gc(None).unwrap();let count=f.store.gc_heap_object_statistics().unwrap().iter().find(|r|r.0==id).map_or(0,|r|r.1);
        if count!=1 {for path in f.store.gc_retaining_paths(id,&[]).unwrap(){eprintln!("runtime-constructor path: {path}");}}
        assert_eq!(count,1,"a runtime constructor site must not own a foreign constructor's realm");
    }

    #[test]
    fn interpreted_property_sites_follow_foreign_receivers() {
        use wasmtime::Val;

        let mut f = PolicyFixture::new();
        let source = "function readSite(o){return o.field}
            function writeSite(o,v){return o.field=v}
            var parentReceiver={field:7};
            for(var i=0;i<20;i++)readSite(parentReceiver);";
        let policy = crate::lazy::LazyOptions { tier_threshold: Some(u32::MAX), ..Default::default() };
        let unit = crate::dynamic::compile_lazy_script_unit(&mut f.store, source, 0, &policy).unwrap();
        let module = crate::units::quick_module(crate::units::testing::engine(), &unit.unit.wasm).unwrap();
        let entry = crate::dynamic::link_lazy_script_unit(&mut f.store, &unit, &module).unwrap();
        entry.call(&mut f.store, &[], &mut [Val::null_any_ref()]).unwrap_or_else(|e| f.script_error(e, source));

        let parent = f.global();
        let child = f.child();
        for name in ["readSite", "writeSite", "parentReceiver"] {
            let value = f.get(parent, name);
            let key = f.text(name);
            f.call("func/set_property_value_str", &[child, key, value]);
        }
        let probe = f.get(child, "Object");
        let previous = f.call("func/fs_realm_enter_probe", &[probe])[0];
        f.script("var proto={field:11}, middle=Object.create(proto), childReceiver=Object.create(middle);
            for(var i=0;i<20;i++){
                if(readSite(childReceiver)!==11 || readSite(parentReceiver)!==7)throw Error('foreign holder');
            }
            writeSite(childReceiver,13);
            if(readSite(childReceiver)!==13 || proto.field!==11)throw Error('foreign own');
            delete childReceiver.field;
            Object.defineProperty(middle,'field',{get(){return readSite(parentReceiver)+1}});
            if(readSite(childReceiver)!==8)throw Error('foreign reentrant getter');");
        f.call("func/fs_realm_restore", &[previous]);
        f.script("if(readSite(parentReceiver)!==7)throw Error('restored receiver');");
    }

    #[test]
    fn realm_retention_foreign_holder_cache() {
        use wasmtime::{RootScope,Val};
        let mut f=PolicyFixture::new();f.script("function retentionRead(o){if(o.deepField!==42)throw Error('cache refill');return o.deepField}");
        let runtime=f.runtime;let parent=f.global();let read=f.get(parent,"retentionRead");let object_key=f.text("Object");let key=f.text("foreignChain");
        let ty=runtime.get_global(&mut f.store,"global/fs_realm").unwrap().ty(&f.store);
        let id=f.store.gc_heap_type_id(ty.content().as_ref().unwrap().heap_type()).unwrap();
        {
            let mut scope=RootScope::new(&mut f.store);let child=crate::embedding::create_realm(&mut scope,runtime,999).unwrap();
            let mut object=[Val::null_any_ref()];runtime.get_func(&mut scope,"func/get_property_value_str").unwrap().call(&mut scope,&[Val::AnyRef(child),object_key],&mut object).unwrap();
            let mut previous=[Val::null_any_ref()];runtime.get_func(&mut scope,"func/fs_realm_enter_probe").unwrap().call(&mut scope,&object,&mut previous).unwrap();
            let unit=crate::dynamic::compile_script_unit(&mut scope,"globalThis.foreignChain=Object.create(Object.create(Object.create(Object.create(Object.create(Object.create({deepField:42}))))));").unwrap();
            let module=crate::units::quick_module(crate::units::testing::engine(),&unit.wasm).unwrap();
            crate::dynamic::link_script_unit(&mut scope,&unit,&module).unwrap().call(&mut scope,&[],&mut[Val::null_any_ref()]).unwrap();
            let mut chain=[Val::null_any_ref()];runtime.get_func(&mut scope,"func/get_property_value_str").unwrap().call(&mut scope,&[Val::AnyRef(child),key],&mut chain).unwrap();
            runtime.get_func(&mut scope,"func/fs_realm_restore").unwrap().call(&mut scope,&previous,&mut[]).unwrap();
            let mut args=[Val::null_any_ref()];runtime.get_func(&mut scope,"func/create_arguments_1").unwrap().call(&mut scope,&chain,&mut args).unwrap();
            for i in 0..20 {
                if i==10 {wasmtime::AsContextMut::as_context_mut(&mut scope).gc(None).unwrap();}
                runtime.get_func(&mut scope,"func/call_function").unwrap().call(&mut scope,&[read,Val::null_any_ref(),args[0],Val::null_any_ref()],&mut[Val::null_any_ref()]).unwrap();
            }
        }
        f.store.gc(None).unwrap();let count=f.store.gc_heap_object_statistics().unwrap().iter().find(|r|r.0==id).map_or(0,|r|r.1);
        if count!=1 {for path in f.store.gc_retaining_paths(id,&[]).unwrap(){eprintln!("foreign-holder path: {path}");}}
        assert_eq!(count,1,"a deep-holder cache must not own a foreign prototype chain");
    }

    #[test]
    fn realm_retention_deleted_global_property() {
        use wasmtime::{RootScope,Val};
        let mut f=PolicyFixture::new();let runtime=f.runtime;let parent=f.global();let object_key=f.text("Object");let key=f.text("retiredForeign");
        let ty=runtime.get_global(&mut f.store,"global/fs_realm").unwrap().ty(&f.store);
        let id=f.store.gc_heap_type_id(ty.content().as_ref().unwrap().heap_type()).unwrap();
        {
            let mut scope=RootScope::new(&mut f.store);let child=crate::embedding::create_realm(&mut scope,runtime,999).unwrap();
            let mut object=[Val::null_any_ref()];runtime.get_func(&mut scope,"func/get_property_value_str").unwrap().call(&mut scope,&[Val::AnyRef(child),object_key],&mut object).unwrap();
            runtime.get_func(&mut scope,"func/set_property_value_str").unwrap().call(&mut scope,&[parent,key,object[0]],&mut[]).unwrap();
            let unit=crate::dynamic::compile_script_unit(&mut scope,"for(var i=0;i<4;i++){if(typeof retiredForeign!=='function')throw Error('binding')}delete globalThis.retiredForeign;").unwrap();
            let module=crate::units::quick_module(crate::units::testing::engine(),&unit.wasm).unwrap();
            crate::dynamic::link_script_unit(&mut scope,&unit,&module).unwrap().call(&mut scope,&[],&mut[Val::null_any_ref()]).unwrap();
        }
        f.store.gc(None).unwrap();let count=f.store.gc_heap_object_statistics().unwrap().iter().find(|r|r.0==id).map_or(0,|r|r.1);
        if count!=1 {for path in f.store.gc_retaining_paths(id,&[]).unwrap(){eprintln!("deleted-global path: {path}");}}
        assert_eq!(count,1,"a deleted global's read-cache entry must not own its old value");
    }

    #[test]
    fn realm_retention_lazy_cast_diagnostic_identifies_both_operands() {
        use wasmtime::{Func,Val};
        let mut f=PolicyFixture::new();let runtime=f.runtime;
        crate::dynamic::lazy_diagnostic::enable_for_test(&mut f.store,runtime).unwrap();
        let compiler=runtime.get_global(&mut f.store,"global/fs_dynamic_compiler").unwrap();
        let original=compiler.get(&mut f.store);
        let wrong=runtime.get_func(&mut f.store,"func/fs_lazy_compile").unwrap();
        let invoke=wrong.typed::<i32,()>(&f.store).unwrap();
        // A wrong compiler signature is diagnosed before its original cast.
        compiler.set(&mut f.store,Val::FuncRef(Some(wrong))).unwrap();
        let error=invoke.call(&mut f.store,77).unwrap_err();
        assert!(format!("{error:#}").contains("cast failure"));
        assert_eq!(crate::dynamic::lazy_diagnostic::last_failure(&f.store),Some((77,0)));
        // A correctly typed compiler can return a non-entry function. Keep
        // the failing operand's actual signature and owner available to the
        // diagnostic, rather than replacing the original cast with a trap.
        let returns_wrong=Func::wrap(&mut f.store,move |_:i32,_:i32,_:i32,_:i32|Some(wrong));
        compiler.set(&mut f.store,Val::FuncRef(Some(returns_wrong))).unwrap();
        let error=invoke.call(&mut f.store,78).unwrap_err();
        assert!(format!("{error:#}").contains("cast failure"));
        assert_eq!(crate::dynamic::lazy_diagnostic::last_failure(&f.store),Some((78,1)));
        compiler.set(&mut f.store,original).unwrap();
        f.script("if((function(){return 42})()!==42)throw Error('after diagnostic');");
    }

    #[test]
    fn realm_retention_reloads_deferred_functions() {
        use wasmtime::{RootScope, Val};
        let source = "function warmed(x){return x+1}function cold(){return 'retire-native-collision-value'}function later(){return cold()}for(var i=0;i<20010;i++)warmed(i);globalThis.retentionLater=later;";
        for threshold in [None,Some(u32::MAX),Some(2),Some(10_000)] { for managed in [false,true] {
            let mut f=PolicyFixture::new();let runtime=f.runtime;let object_key=f.text("Object");
            let parent=f.global();let delayed_key=f.text("retentionDelayed");let later_key=f.text("retentionLater");
            if managed {crate::dynamic::enable_background_tier_up_workers(&mut f.store,32,1,true,crate::units::script_module).unwrap();}
            else {crate::embedding::enable_background_tier_up(&mut f.store,32).unwrap();}
            let mut late=Vec::new();
            for round in 0..6 {
                {
                    let mut scope=RootScope::new(&mut f.store);
                    let child=crate::embedding::create_realm(&mut scope,runtime,round+10).unwrap();
                    let mut object=[Val::null_any_ref()];runtime.get_func(&mut scope,"func/get_property_value_str").unwrap().call(&mut scope,&[Val::AnyRef(child),object_key],&mut object).unwrap();
                    let mut previous=[Val::null_any_ref()];runtime.get_func(&mut scope,"func/fs_realm_enter_probe").unwrap().call(&mut scope,&object,&mut previous).unwrap();
                    let policy=crate::lazy::LazyOptions{tier_threshold:threshold,batch_bytes:1,..Default::default()};
                    let snapshot=crate::dynamic::snapshot_independent_lazy_script_unit(&mut scope,source,round as usize*17,&policy).unwrap();
                    let unit=crate::dynamic::compile_lazy_script_snapshot(&snapshot).unwrap();
                    let unit=crate::dynamic::LazyScriptUnit::restore(unit.unit.wasm.clone(),&unit.link_metadata().unwrap(),source).unwrap();
                    let module=crate::units::quick_module(crate::units::testing::engine(),&unit.unit.wasm).unwrap();
                    {let entry=crate::dynamic::link_lazy_script_unit(&mut scope,&unit,&module).unwrap();entry.call(&mut scope,&[],&mut[Val::null_any_ref()]).unwrap();}
                    for compiled in late.drain(..) {assert!(!crate::embedding::install_tier_up(&mut scope,compiled).unwrap(),"retired ticket cannot install in a new same-source namespace");}
                    crate::dynamic::finish_tier_up(&mut scope).unwrap();
                    let requests=crate::embedding::take_tier_up_requests(&mut scope).unwrap();
                    let compiled=requests.iter().map(|r|r.compile(crate::units::testing::engine(),crate::units::script_module).unwrap()).collect::<Vec<_>>();
                    if round==2 && !managed && threshold.is_some() {
                        // Force the shared bytecode directory to grow while
                        // a previously linked namespace and worker input live.
                        let padding=(0..16_400).map(|i|format!("function padding{i}(){{return {i};}}" )).collect::<String>();
                        let unit=crate::dynamic::compile_lazy_script_unit(&mut scope,&padding,100,&policy).unwrap();
                        let module=crate::units::quick_module(crate::units::testing::engine(),&unit.unit.wasm).unwrap();
                        let _discarded_entry=crate::dynamic::link_lazy_script_unit(&mut scope,&unit,&module).unwrap();
                    }
                    // Cold Functions and completed but uninstalled worker inputs
                    // survive maintenance between the page's script links.
                    unsafe{crate::embedding::release_unused_script_units(&mut scope).unwrap();}
                    for compiled in compiled {assert!(crate::embedding::install_tier_up(&mut scope,compiled).unwrap());}
                    let mut later=[Val::null_any_ref()];runtime.get_func(&mut scope,"func/get_property_value_str").unwrap().call(&mut scope,&[Val::AnyRef(child),later_key],&mut later).unwrap();
                    runtime.get_func(&mut scope,"func/set_property_value_str").unwrap().call(&mut scope,&[parent,delayed_key,later[0]],&mut[]).unwrap();
                    let probe="var marker={};marker[['retire','native','collision','value'].join('-')]=1;if(retentionLater()!==['retire','native','collision','value'].join('-'))throw Error('later');";
                    let unit=crate::dynamic::compile_lazy_script_unit(&mut scope,probe,0,&policy).unwrap();
                    let module=crate::units::quick_module(crate::units::testing::engine(),&unit.unit.wasm).unwrap();
                    {let entry=crate::dynamic::link_lazy_script_unit(&mut scope,&unit,&module).unwrap();entry.call(&mut scope,&[],&mut[Val::null_any_ref()]).unwrap_or_else(|e|panic!("threshold={threshold:?} round={round} managed={managed}: {e:?}"));}
                    runtime.get_func(&mut scope,"func/fs_realm_restore").unwrap().call(&mut scope,&previous,&mut[]).unwrap();
                }
                unsafe{crate::embedding::release_unused_script_units(&mut f.store).unwrap();}
                // The host no longer owns the child. A retained JS callback is
                // still supported, including its previously uncompiled callees.
                f.script("for(var i=0;i<4;i++)if(retentionDelayed()!==['retire','native','collision','value'].join('-'))throw Error('escaped lazy');delete globalThis.retentionDelayed;");
                let requests=crate::embedding::take_tier_up_requests(&mut f.store).unwrap();
                late.extend(requests.iter().map(|r|r.compile(crate::units::testing::engine(),crate::units::script_module).unwrap()));
                unsafe{crate::embedding::release_unused_script_units(&mut f.store).unwrap();}
            }
            for compiled in late {assert!(!crate::embedding::install_tier_up(&mut f.store,compiled).unwrap());}
        }}
    }

    /// The browser's sequence around a `Function` unit (a compiled template)
    /// or an indirect eval's: manual background tier-up, installed between turns, then the frame's
    /// realm dies and maintenance runs. The unit stays in the dynamic reuse
    /// map, so the next realm's identical source runs the same unit again and
    /// creates closures over the same lazy IDs. Their bytecode headers still
    /// say "installed", so the bodies maintenance leaves behind must still be
    /// published: the foreground compile request used to be answered with
    /// the background acknowledgement, which is not an entry (a cast failure
    /// in `fs_lazy_compile`). In the second mode the worker's result crosses
    /// the teardown and installs in the next realm's first checkpoint.
    #[test]
    fn realm_retention_reused_dynamic_unit_keeps_installed_bodies() {
        use wasmtime::{RootScope, Val};
        let body="function item(x){return x+1}var total=0;for(var i=0;i<count;i++)total+=item(i);return total";
        let again="if(retentionRender(3)!==6)throw Error('later render');";
        for (kind,make) in [("Function",format!("Function('count','{body}')")),("eval",format!("(0,eval)('(function(count){{{body}}})')"))] {
        let source=format!("__offscriptTTInstall(function(x){{return x}},function(x){{return x}});var render={make};if(render(20010)!==200210055)throw Error('first render');globalThis.retentionRender=render;");
        let source=source.as_str();
        for threshold in [2,10_000] { for across in [false,true] {
            let mut f=PolicyFixture::new();let runtime=f.runtime;let object_key=f.text("Object");
            crate::embedding::enable_background_tier_up(&mut f.store,64).unwrap();
            let policy=crate::lazy::LazyOptions{tier_threshold:Some(threshold),batch_bytes:1,..Default::default()};
            let turns:&[&str]=if across {&[source]} else {&[source,again,again,again]};
            let mut finished:Vec<crate::embedding::CompiledTierUp>=Vec::new();
            let (mut installed,mut settled)=(0,None);
            for round in 0..5 {
                {
                    let mut scope=RootScope::new(&mut f.store);
                    let child=crate::embedding::create_realm(&mut scope,runtime,round+20).unwrap();
                    let mut object=[Val::null_any_ref()];runtime.get_func(&mut scope,"func/get_property_value_str").unwrap().call(&mut scope,&[Val::AnyRef(child),object_key],&mut object).unwrap();
                    let mut previous=[Val::null_any_ref()];runtime.get_func(&mut scope,"func/fs_realm_enter_probe").unwrap().call(&mut scope,&object,&mut previous).unwrap();
                    runtime.get_func(&mut scope,"func/bp_install").unwrap().call(&mut scope,&[],&mut[]).unwrap();
                    // Each script is one turn; the checkpoint after it installs
                    // what the worker finished and dispatches what became hot.
                    for (turn,text) in turns.iter().enumerate() {
                        let unit=crate::dynamic::compile_lazy_script_unit(&mut scope,text,turn,&policy).unwrap();
                        let module=crate::units::quick_module(crate::units::testing::engine(),&unit.unit.wasm).unwrap();
                        {let entry=crate::dynamic::link_lazy_script_unit(&mut scope,&unit,&module).unwrap();
                        entry.call(&mut scope,&[],&mut[Val::null_any_ref()]).unwrap_or_else(|e|panic!("{kind} threshold={threshold} across={across} round={round} turn={turn}: {e:?}"));}
                        for compiled in finished.drain(..) {
                            assert!(crate::embedding::install_tier_up(&mut scope,compiled).unwrap(),"{kind} threshold={threshold} across={across} round={round}: a dynamic namespace's ticket stays valid");
                            installed+=1;
                        }
                        let requests=crate::embedding::take_tier_up_requests(&mut scope).unwrap();
                        finished.extend(requests.iter().map(|r|r.compile(crate::units::testing::engine(),crate::units::script_module).unwrap()));
                    }
                    assert!(across || finished.is_empty(),"{kind} threshold={threshold} round={round}: a request was still outstanding at teardown");
                    runtime.get_func(&mut scope,"func/fs_realm_restore").unwrap().call(&mut scope,&previous,&mut[]).unwrap();
                }
                unsafe{crate::embedding::release_unused_script_units(&mut f.store).unwrap();}
                // The reused unit's functions tier up once: later realms run
                // the bodies already published, with nothing compiled again,
                // in the background or on demand.
                let compiled=(installed,f.store.data().embedded.dynamic.as_ref().unwrap().lazy_translation_attempts);
                if round==u64::from(across)+1 {
                    assert!(installed>0,"{kind} threshold={threshold} across={across}: the dynamic unit's hot function must have tiered up");
                    settled=Some(compiled);
                } else if round>u64::from(across)+1 {
                    assert_eq!(Some(compiled),settled,"{kind} threshold={threshold} across={across} round={round}: reused bodies were compiled again");
                    assert!(finished.is_empty(),"{kind} threshold={threshold} across={across} round={round}: reused bodies were requested again");
                }
            }
        }}}
    }

    /// `fs_lazy_compile` runs what the host returns as an entry, so its
    /// request is compiled at once even when the function's bytecode header
    /// says that its body is installed. Remove the published bodies behind
    /// installed headers directly (no maintenance): an ordinary function's
    /// and a `Function` unit's are compiled again, not acknowledged.
    #[test]
    fn lazy_demand_request_is_never_acknowledged() {
        use wasmtime::Val;
        let mut f=PolicyFixture::new();let runtime=f.runtime;
        crate::embedding::enable_background_tier_up(&mut f.store,64).unwrap();
        let policy=crate::lazy::LazyOptions{tier_threshold:Some(2),batch_bytes:1,..Default::default()};
        let turn=|f:&mut PolicyFixture,index:usize,text:&str| {
            let unit=crate::dynamic::compile_lazy_script_unit(&mut f.store,text,index,&policy).unwrap();
            let module=crate::units::quick_module(crate::units::testing::engine(),&unit.unit.wasm).unwrap();
            let entry=crate::dynamic::link_lazy_script_unit(&mut f.store,&unit,&module).unwrap();
            entry.call(&mut f.store,&[],&mut[Val::null_any_ref()]).unwrap_or_else(|e|panic!("turn {index}: {e:?}"));
        };
        turn(&mut f,0,"function demandHot(x){return x+1}var demandDynamic=Function('x','function twice(y){return y*2}return twice(x)');for(var i=0;i<20010;i++){demandHot(i);demandDynamic(i)}");
        let requests=crate::embedding::take_tier_up_requests(&mut f.store).unwrap();
        let mut installed=0;
        for request in &requests {
            let compiled=request.compile(crate::units::testing::engine(),crate::units::script_module).unwrap();
            installed+=usize::from(crate::embedding::install_tier_up(&mut f.store,compiled).unwrap());
        }
        assert!(installed>=2,"the ordinary and the dynamic function must both be installed: {installed}");
        runtime.get_typed_func::<(i32,i32),()>(&mut f.store,"func/fs_lazy_clear_range").unwrap().call(&mut f.store,(0,i32::MAX)).unwrap();
        turn(&mut f,1,"if(demandHot(1)!==2||demandDynamic(4)!==8)throw Error('recompiled bodies');");
        turn(&mut f,2,"for(var i=0;i<50;i++)if(demandHot(i)!==i+1||demandDynamic(i)!==i*2)throw Error('published again');");
        assert!(crate::embedding::take_tier_up_requests(&mut f.store).unwrap().is_empty(),"a demand compile is not queued as well");
    }

    // External captures stay outside the repository; no third-party test or
    // library is embedded in the regression corpus.
    #[test]
    #[ignore = "optional local captured-source retirement probe"]
    fn realm_retention_captured_source_probe() {
        use wasmtime::{AsContext,RootScope,Val};
        let sources=std::env::var("OFFSCRIPT_RETIRE_PROBE_SOURCES").expect("semicolon-separated script paths").split(';').map(|p|std::fs::read_to_string(p).unwrap()).collect::<Vec<_>>();
        let threshold=std::env::var("OFFSCRIPT_TIER_THRESHOLD").ok().map(|s|if s=="inf"{u32::MAX}else{s.parse().unwrap()}).unwrap_or(10_000);
        let mut f=PolicyFixture::with_options(crate::JavascriptOptions{web_blob:Some(true),..Default::default()});let runtime=f.runtime;let object_key=f.text("Object");
        crate::embedding::enable_background_tier_up(&mut f.store,64).unwrap();
        let scan=std::env::var_os("OFFSCRIPT_RETIRE_PROBE_SCAN").is_some();
        for round in 0..if scan {1}else{20} {
            {
                let mut scope=RootScope::new(&mut f.store);let child=crate::embedding::create_realm(&mut scope,runtime,round+100).unwrap();
                let mut object=[Val::null_any_ref()];runtime.get_func(&mut scope,"func/get_property_value_str").unwrap().call(&mut scope,&[Val::AnyRef(child),object_key],&mut object).unwrap();
                let mut previous=[Val::null_any_ref()];runtime.get_func(&mut scope,"func/fs_realm_enter_probe").unwrap().call(&mut scope,&object,&mut previous).unwrap();
                runtime.get_func(&mut scope,"func/bp_install").unwrap().call(&mut scope,&[],&mut[]).unwrap();
                let bootstrap="__offscriptTTInstall(function(x){return x},function(x){return x});globalThis.window=globalThis;".to_string();
                for (index,source) in std::iter::once(&bootstrap).chain(sources.iter()).enumerate() {
                    let policy=crate::lazy::LazyOptions{tier_threshold:Some(threshold),batch_bytes:1,..Default::default()};
                    let snapshot=crate::dynamic::snapshot_independent_lazy_script_unit(&mut scope,source,index,&policy).unwrap();
                    let unit=crate::dynamic::compile_lazy_script_snapshot(&snapshot).unwrap();
                    let unit=crate::dynamic::LazyScriptUnit::restore(unit.unit.wasm.clone(),&unit.link_metadata().unwrap(),source).unwrap();
                    let module=crate::units::quick_module(crate::units::testing::engine(),&unit.unit.wasm).unwrap();
                    {let entry=crate::dynamic::link_lazy_script_unit(&mut scope,&unit,&module).unwrap();
                    if scan && index!=0 {
                        let state=scope.as_context().data().embedded.dynamic.as_ref().unwrap();
                        let base=state.lazy_scripts.last().map(|s|s.base).unwrap_or(0);
                        let memory=runtime.get_memory(&mut scope,"memory").unwrap();
                        let directory=runtime.get_global(&mut scope,"global/fs_tier0_directory").unwrap().get(&mut scope).unwrap_i32() as usize;
                        let word=|at:usize|u32::from_le_bytes(memory.data(&scope)[at..at+4].try_into().unwrap());
                        for id in 0..unit.program.functions() {
                            let record=word(directory+(base as usize+id)*4) as usize;
                            if record==0 || word(record+20)&0x80000000==0 {continue;}
                            let function=unit.program.function(id).unwrap();let candidate=&function.candidate;
                            let source=&unit.program.scripts[candidate.script as usize].text[candidate.start as usize..candidate.end as usize];
                            if crate::tier0::deferred::cached(source,candidate.kind,function.enclosing_strict,function.dynamic_scope,false).is_none() {
                                eprintln!("capture-native-fallback script={index} id={id} kind={:?} strict={} source={source}",candidate.kind,function.enclosing_strict);
                                std::fs::write(format!("target/retire-lazy-cast/fallback-{index}-{id}.js"),source).unwrap();
                            }
                        }
                    } else {entry.call(&mut scope,&[],&mut[Val::null_any_ref()]).unwrap_or_else(|e|panic!("capture round={round} source={index}: {e:?}"));}}

                    let requests=crate::embedding::take_tier_up_requests(&mut scope).unwrap();
                    let compiled=requests.iter().map(|r|r.compile(crate::units::testing::engine(),crate::units::script_module).unwrap()).collect::<Vec<_>>();
                    unsafe{crate::embedding::release_unused_script_units(&mut scope).unwrap();}
                    for compiled in compiled {assert!(crate::embedding::install_tier_up(&mut scope,compiled).unwrap());}
                }
                runtime.get_func(&mut scope,"func/fs_realm_restore").unwrap().call(&mut scope,&previous,&mut[]).unwrap();
            }
            let released=unsafe{crate::embedding::release_unused_script_units(&mut f.store).unwrap()};
            eprintln!("capture round={round} released={released}");
        }
    }

    #[test]
    fn weak_ref_browser_job_and_finalization() {
        let mut fixture = PolicyFixture::new();
        fixture.script(r#"
            var first, second, outer, inner, symbol, strong, cleaned = 0, checkpointProgress = 0;
            var registry = new FinalizationRegistry(function (held) {
                if (held !== 42 || first.deref() !== undefined || second.deref() !== undefined)
                    throw Error('finalizer ran while target was alive');
                cleaned++;
            });
            function __offscriptJobs() { __fsDrain(); }
            (function () {
                strong = {value: 42};
                first = new WeakRef(strong);
                second = new WeakRef(strong);
                registry.register(strong, 42);
                var child = {};
                outer = new WeakRef({child: child});
                inner = new WeakRef(child);
                symbol = new WeakRef(Symbol());
            })();
            JAWSM.collectGarbage();
            if (first.deref() !== strong || second.deref() !== strong ||
                outer.deref().child !== inner.deref() || typeof symbol.deref() !== 'symbol')
                throw Error('target moved or died in its creating job');
            Promise.resolve().then(function () {
                JAWSM.collectGarbage();
                if (outer.deref().child !== inner.deref())
                    throw Error('checkpoint cleared targets before reactions');
                checkpointProgress++;
                return Promise.resolve();
            }).then(function () {
                JAWSM.collectGarbage();
                if (outer.deref().child !== inner.deref())
                    throw Error('checkpoint cleared targets between reactions');
                checkpointProgress++;
            });
        "#);
        assert_eq!(fixture.call("page_jobs", &[])[0].unwrap_i32(), 0);
        fixture.store.gc(None).unwrap();
        fixture.script(r#"
            if (outer.deref() !== undefined || inner.deref() !== undefined ||
                symbol.deref() !== undefined || first.deref() !== strong ||
                cleaned !== 0 || checkpointProgress !== 2)
                throw Error('incorrect liveness after the first checkpoint');
            strong = null;
            JAWSM.collectGarbage();
            if (first.deref().value !== 42 || second.deref() !== first.deref())
                throw Error('deref did not keep the target until the checkpoint');
        "#);
        // A custom host loop can mark the equivalent checkpoint explicitly.
        crate::embedding::clear_kept_objects(&mut fixture.store).unwrap();
        fixture.store.gc(None).unwrap();
        fixture.script(r#"
            if (first.deref() !== undefined || second.deref() !== undefined)
                throw Error('the weak target survived the completed job');
        "#);
        assert_eq!(fixture.call("page_jobs", &[])[0].unwrap_i32(), 0);
        fixture.script(r#"
            if (cleaned !== 1 || first.deref() !== undefined || second.deref() !== undefined)
                throw Error('weak targets and finalization disagree');
        "#);
    }

    #[test]
    fn weak_ref_browser_module_checkpoint() {
        let mut fixture = PolicyFixture::new();
        fixture.store.data_mut().module_loader = Some(Box::new(|_, _, _, _| {
            crate::embedding::ModuleAnswer::Ready {
                key: "weak-target-module".into(),
                url: "https://example.test/weak.js".into(),
                source: r#"
                    globalThis.moduleWeak = new WeakRef({});
                    Promise.resolve().then(function () {
                        JAWSM.collectGarbage();
                        globalThis.moduleSawTarget = moduleWeak.deref() !== undefined;
                    });
                "#.into(),
            }
        }));
        assert_eq!(
            crate::embedding::import_module(&mut fixture.store, fixture.runtime, "weak.js").unwrap(),
            crate::embedding::ModuleEntry::Evaluated,
        );
        fixture.store.gc(None).unwrap();
        fixture.script(r#"
            if (moduleSawTarget !== true || moduleWeak.deref() !== undefined)
                throw Error('module checkpoint did not keep and then release its target');
        "#);
    }

    #[test]
    fn weak_ref_generational_pressure() {
        if crate::host::collector_from_environment() != wasmtime::Collector::Generational {
            return;
        }
        let mut fixture = PolicyFixture::new();
        fixture.script(r#"
            function __offscriptJobs() { __fsDrain(); }
            var weak, strong, keep = [], discarded = [], oldMap = new WeakMap(), oldKey = {};
            oldMap.set(oldKey, {});
            (function () {
                strong = {number: 42};
                weak = new WeakRef(strong);
                for (var i = 0; i < 25000; i++) {
                    keep.push({index: i, box: {index: -i}});
                    discarded.push({index: i});
                }
            })();
        "#);
        fixture.call("page_jobs", &[]);
        fixture.store.gc(None).unwrap();
        fixture.script(r#"
            discarded = null;
            oldMap.set(oldKey, {young:42});
            (function () {
                var young = {target: strong};
                globalThis.youngWeak = new WeakRef(young);
            })();
        "#);
        fixture.call("page_jobs", &[]);
        for _ in 0..3 {
            fixture.script(r#"
                (function () {
                    for (var i = 0; i < 35000; i++) {
                        keep[i % keep.length] = {index: i, box: {index: -i}};
                    }
                })();
                if (weak.deref() !== strong) throw Error('live target lost under allocation pressure');
                if (oldMap.get(oldKey).young !== 42) throw Error('lost young value in old key table');
            "#);
            fixture.call("page_jobs", &[]);
        }
        let diagnostics = fixture.store.gc_heap_diagnostics();
        let count = |key| diagnostics.iter().find(|(name, _)| *name == key).map_or(0, |(_, count)| *count);
        if std::env::var_os("OFFSCRIPT_WEAK_REF_INCREMENTAL_TEST").is_some() {
            assert!(count("incremental_marks") > 0, "{diagnostics:?}");
        } else if std::env::var_os("OFFSCRIPT_GC_SWEEP").is_none() {
            assert!(count("minor_collections") > 0, "{diagnostics:?}");
        }
        fixture.script("if (youngWeak.deref() !== undefined) throw Error('young weak target survived');");
        fixture.script("strong = null;");
        fixture.call("page_jobs", &[]);
        fixture.store.gc(None).unwrap();
        fixture.script("if (weak.deref() !== undefined) throw Error('old weak target survived');");
    }

    #[test]
    fn weak_ref_browser_realm_collectability() {
        use wasmtime::RootScope;
        let mut fixture = PolicyFixture::new();
        fixture.script("function __offscriptJobs() { __fsDrain(); } var childWeak;");
        let runtime = fixture.runtime;
        let realm_type = runtime.get_global(&mut fixture.store, "global/fs_realm").unwrap().ty(&fixture.store);
        let realm_id = fixture.store.gc_heap_type_id(realm_type.content().as_ref().unwrap().heap_type()).unwrap();
        // The weak target is the child's Object constructor, whose own realm
        // reference reaches the child record. The embedder drops its only root.
        {
            let mut scope = RootScope::new(&mut fixture.store);
            let child = crate::embedding::create_realm(&mut scope, runtime, 991).unwrap();
            let source = "(function (child) { childWeak = new WeakRef(child.Object); })";
            let unit = crate::dynamic::compile_script_unit(&mut scope, source).unwrap();
            let module = crate::units::quick_module(crate::units::testing::engine(), &unit.wasm).unwrap();
            let entry = crate::dynamic::link_script_unit(&mut scope, &unit, &module).unwrap();
            let mut function = [wasmtime::Val::null_any_ref()];
            entry.call(&mut scope, &[], &mut function).unwrap();
            let args = runtime.get_typed_func::<_, Option<wasmtime::Rooted<wasmtime::AnyRef>>>(
                &mut scope, "func/create_arguments_1"
            ).unwrap().call(&mut scope, child).unwrap();
            runtime.get_func(&mut scope, "func/call_function").unwrap().call(
                &mut scope,
                &[function[0], wasmtime::Val::null_any_ref(), wasmtime::Val::AnyRef(args), wasmtime::Val::null_any_ref()],
                &mut [wasmtime::Val::null_any_ref()],
            ).unwrap();
        }
        fixture.store.gc(None).unwrap();
        let paths = fixture.store.gc_retaining_paths(realm_id, &[]).unwrap();
        assert_eq!(paths.len(), 2, "{paths:?}");
        assert!(paths.iter().any(|path| path.starts_with("WeakRef kept object")), "{paths:?}");
        fixture.call("page_jobs", &[]);
        fixture.store.gc(None).unwrap();
        let paths = fixture.store.gc_retaining_paths(realm_id, &[]).unwrap();
        assert_eq!(paths.len(), 1, "{paths:?}");
        let rows = fixture.store.gc_heap_object_statistics().unwrap();
        assert_eq!(rows.iter().find(|row| row.0 == realm_id).unwrap().1, 1);
        fixture.script("if (childWeak.deref() !== undefined) throw Error('child is reachable');");
    }

    fn retention_script(store: &mut impl wasmtime::AsContextMut<Data=crate::host::Host>, source:&str, threshold:Option<u32>) {
        let entry=if let Some(threshold)=threshold {
            let policy=crate::lazy::LazyOptions{tier_threshold:Some(threshold),batch_bytes:1,..Default::default()};
            let unit=crate::dynamic::compile_lazy_script_unit(store,source,0,&policy).unwrap();
            let module=crate::units::quick_module(crate::units::testing::engine(),&unit.unit.wasm).unwrap();
            crate::dynamic::link_lazy_script_unit(store,&unit,&module).unwrap()
        } else {
            let unit=crate::dynamic::compile_script_unit(store,source).unwrap();
            if std::env::var_os("OFFSCRIPT_RETENTION_DEBUG").is_some() {
                for payload in wasmparser::Parser::new(0).parse_all(&unit.wasm) {
                    if let wasmparser::Payload::CustomSection(section)=payload.unwrap() {if let wasmparser::KnownCustom::Name(parts)=section.as_known() {
                        for part in parts {if let wasmparser::Name::Global(names)=part.unwrap() {for name in names {let name=name.unwrap();eprintln!("unit-global {} {}",name.index,name.name);}}}
                    }}
                }
            }
            let module=crate::units::quick_module(crate::units::testing::engine(),&unit.wasm).unwrap();
            crate::dynamic::link_script_unit(store,&unit,&module).unwrap()
        };
        entry.call(store,&[],&mut[wasmtime::Val::null_any_ref()]).unwrap();
    }

    // The body runs with the child's realm current. Its transient host roots
    // go out of scope after the parent has been restored.
    fn retention_child(f: &mut PolicyFixture, object_key: wasmtime::Val, tag: u64,
        body: impl FnOnce(&mut wasmtime::RootScope<&mut wasmtime::Store<crate::host::Host>>)) {
        use wasmtime::Val;
        let runtime = f.runtime;
        let mut scope = wasmtime::RootScope::new(&mut f.store);
        let child = crate::embedding::create_realm(&mut scope, runtime, tag).unwrap();
        let mut object = [Val::null_any_ref()];
        runtime.get_func(&mut scope, "func/get_property_value_str").unwrap()
            .call(&mut scope, &[Val::AnyRef(child), object_key], &mut object).unwrap();
        let mut previous = [Val::null_any_ref()];
        runtime.get_func(&mut scope, "func/fs_realm_enter_probe").unwrap().call(&mut scope, &object, &mut previous).unwrap();
        body(&mut scope);
        runtime.get_func(&mut scope, "func/fs_realm_restore").unwrap().call(&mut scope, &previous, &mut []).unwrap();
    }

    #[test]
    fn realm_instanceof_singletons_and_error_frames_after_retirement() {
        use wasmtime::AsContextMut;

        const PROBE: &str = r#"
            (function () {
                function check(value, label) { if (!value) throw Error(label); }
                function firstFrame(e) { return e.stack.split('\n')[1]; }
                function C() {}
                C.prototype = 7;
                let error;
                try { void ({} instanceof C); } catch (e) { error = e; }
                check(error instanceof TypeError, "primitive prototype");
                check(!(42 instanceof C), "primitive left operand");
                C.prototype = {};
                check(Object.create(C.prototype) instanceof C, "object prototype");

                const root = globalThis.referenceRealm;
                function singleton(value, foreign, label) {
                    check(!root || value !== foreign, label + " identity");
                    if (Object.getPrototypeOf(value) !== null) {
                        check(value instanceof Object, label + " prototype chain");
                    }
                }
                for (const name of Object.getOwnPropertyNames(globalThis)) {
                    if (name === "referenceRealm") continue;
                    const value = globalThis[name];
                    if (value && typeof value === "object" && value !== globalThis) {
                        singleton(value, root && root[name], name);
                    }
                }
                if (typeof crypto !== "undefined") {
                    check(crypto instanceof Crypto && crypto.subtle instanceof SubtleCrypto, "crypto");
                }
                check(performance instanceof Performance, "performance");
                const w = WebAssembly;
                for (const name of Object.getOwnPropertyNames(w)) {
                    const member = w[name];
                    if (typeof member === "function") {
                        check(member instanceof Function, "WebAssembly." + name);
                        check(!root || member !== root.WebAssembly[name], name + " identity");
                        if (member.prototype) check(member.prototype instanceof Object, name + ".prototype");
                    }
                }
                w.JSTag = 3;
                const d = Object.getOwnPropertyDescriptor(w, "JSTag");
                check(!d.writable && !d.enumerable && d.configurable && w.JSTag === d.value, "descriptor");
                check(Object.getPrototypeOf(d.value) === w.Tag.prototype, "JSTag prototype");
                check(!root || d.value !== root.WebAssembly.JSTag, "JSTag identity");
                // Import (tag (param externref)) as m.t and export it as t.
                const bytes = [0,97,115,109,1,0,0,0,1,5,1,96,1,111,0,2,8,1,1,109,1,116,4,0,0,7,5,1,1,116,4,0];
                const module = new w.Module(new Uint8Array(bytes));
                const t = root ? root.WebAssembly.JSTag : d.value;
                if (root) delete w.JSTag;
                check(new w.Instance(module, {m:{t}}).exports.t === d.value, "tag re-export");

                class Sample extends Error { constructor() { super("message"); } }
                function buildSample() { return new Sample(); }
                const make = Function("return new Error('generated');");
                for (let i = 0; i < 8; ++i) {
                    check(firstFrame(buildSample()).includes("buildSample"), "constructor frame");
                    check(firstFrame(make()).includes("anonymous ("), "Function frame");
                }
            })();
        "#;
        // Report the JS exception text in the assertion, even in the child.
        let source = format!("try {{ {PROBE} console.log('ok'); }} catch (e) {{ console.log(e.stack); }}");
        for threshold in [2, u32::MAX] {
            let mut f = PolicyFixture::with_options(crate::JavascriptOptions {
                web_performance: Some(true), web_navigator: Some(true), ..Default::default()
            });
            f.store.data_mut().stdout.clear();
            retention_script(&mut f.store, &source, Some(threshold));
            assert_eq!(String::from_utf8_lossy(&f.store.data().stdout), "ok\n", "root, {threshold}");
            let key = f.text("referenceRealm");
            let object = f.text("Object");
            let root = f.global();
            let runtime = f.runtime;
            for generation in 1..=2 {
                retention_child(&mut f, object, 17, |scope| {
                    runtime.get_typed_func::<(), ()>(&mut *scope, "func/bp_install").unwrap()
                        .call(&mut *scope, ()).unwrap();
                    retention_script(scope, "__offscriptTTInstall(x => x, x => x);", None);
                    let child = runtime.get_global(&mut *scope, "global/global_this").unwrap().get(&mut *scope);
                    runtime.get_func(&mut *scope, "func/set_property_value_str").unwrap()
                        .call(&mut *scope, &[child, key, root], &mut []).unwrap();
                    scope.as_context_mut().data_mut().stdout.clear();
                    retention_script(scope, &source, Some(threshold));
                    assert_eq!(String::from_utf8_lossy(&scope.as_context_mut().data().stdout), "ok\n",
                        "child {generation}, {threshold}");
                });
                f.store.gc(None).unwrap();
                // SAFETY: each linked entry and all child host handles have left scope.
                unsafe { crate::embedding::release_unused_script_units(&mut f.store).unwrap(); }
            }
        }
    }

    const CHURN_FIELDS: &str = "var rows = {}; for (var i=0;i<512;i++) rows['widgetField'+(frameSequence*512+i)]=i;";

    fn churn_named_frames(
        f: &mut PolicyFixture, rounds: usize, retired: impl FnMut(&mut PolicyFixture, usize),
    ) { churn_source_frames(f, rounds, CHURN_FIELDS, retired); }

    fn churn_source_frames(
        f: &mut PolicyFixture,
        rounds: usize,
        source: &str,
        mut retired: impl FnMut(&mut PolicyFixture, usize),
    ) {
        use crate::embedding as js;
        use wasmtime::Val;
        let runtime = f.runtime;
        let engine = crate::units::testing::engine();
        let object = f.text("Object");
        let frame_key = f.text("frameSequence");

        let unit =
            js::compile_script_snapshot(&js::snapshot_independent_script_unit(&mut f.store, source).unwrap())
                .unwrap();
        let module = crate::units::quick_module(engine, &unit.wasm).unwrap();
        for frame in 0..rounds {
            retention_child(f, object, frame as u64 + 1, |scope| {
                let child = runtime.get_global(&mut *scope, "global/global_this").unwrap().get(&mut *scope);
                let mut number = [Val::null_any_ref()];
                runtime
                    .get_func(&mut *scope, "func/new_number")
                    .unwrap()
                    .call(&mut *scope, &[Val::F64((frame as f64).to_bits())], &mut number)
                    .unwrap();
                runtime
                    .get_func(&mut *scope, "func/set_property_value_str")
                    .unwrap()
                    .call(&mut *scope, &[child, frame_key, number[0]], &mut [])
                    .unwrap();
                let entry = js::link_script_unit(scope, &unit, &module).unwrap();
                entry.call(scope, &[], &mut [Val::null_any_ref()]).unwrap();
            });
            // SAFETY: no raw entry handle survives the child scope.
            unsafe {
                js::release_unused_script_units(&mut f.store).unwrap();
            }
            retired(f, frame + 1);
        }
    }

    #[test]
    #[ignore = "imports 700 ES modules with 100 new property names each"]
    fn module_link_failures_by_frame() {
        use crate::embedding as js;
        use std::fmt::Write;
        let mut f = PolicyFixture::new();
        let runtime = f.runtime;
        let mut total = 0;
        churn_named_frames(&mut f, 40, |f, frame| {
            if ![32, 33, 34, 35, 37, 38, 40].contains(&frame) {
                return;
            }
            let mut failures = 0;
            let document = frame - 1;
            for sample in 0..100 {
                let mut source = String::from("export function inspect(o){return 0");
                for i in 0..100 {
                    let seed = ((document * 100 + sample) * 100 + i) as u32;
                    write!(source, "+o.renderItem{:08x}", seed.wrapping_mul(2654435761)).unwrap();
                }
                source.push('}');
                f.store.data_mut().module_loader = Some(Box::new(move |_, _, name, _| {
                    js::ModuleAnswer::Ready { key: name.into(), url: name.into(), source: source.clone() }
                }));
                if !matches!(
                    js::import_module(&mut f.store, runtime, &format!("probe-{document}-{sample}")),
                    Ok(js::ModuleEntry::Evaluated)
                ) {
                    failures += 1;
                    f.store.take_pending_exception();
                }
            }
            eprintln!("frame={frame} failed_modules={failures}/100");
            total += failures;
        });
        assert_eq!(total, 0);
    }

    #[test]
    fn computed_admission_preserves_live_dictionaries_and_nested_json() {
        fn admitted(f: &mut PolicyFixture) -> i32 {
            f.runtime
                .get_global(&mut f.store, "global/fs_runtime_name_count")
                .unwrap()
                .get(&mut f.store)
                .unwrap_i32()
        }

        let mut f = PolicyFixture::new();
        f.script(r#"
            var wide = {};
            for (var i = 0; i < 90; i++) wide['widePrefix' + i] = i;
            var numberKey = ['000', '9527'].join('');
        "#);
        let before = admitted(&mut f);
        f.script(r#"
            wide[['one', 'DictionaryOnly'].join('')] = 91;
            wide[numberKey] = 92;
            var numeric = {};
            numeric[numberKey] = 1;
        "#);
        assert_eq!(admitted(&mut f), before);
        f.script("var numbered = ['articleField', '98765'].join(''); var first = {}; first[numbered] = 37;");
        assert_eq!(admitted(&mut f), before);
        f.script("var second = {}; second[numbered] = 41;");
        assert_eq!(admitted(&mut f), before + 1);
        f.script(r#"
            if (first.articleField98765 !== 37 || second.articleField98765 !== 41 ||
                wide.oneDictionaryOnly !== 91 || wide[numberKey] !== 92) throw Error('physical key');
        "#);

        // Repeated deletion keeps this sampled dictionary narrow.
        let before = admitted(&mut f);
        f.script(r#"
            var sampled = {};
            for (var i = 0; i < 160; i++) {
                var key = 'sampleField' + i.toString(36);
                sampled[key] = i;
                delete sampled[key];
            }
        "#);
        assert!((1..=64).contains(&(admitted(&mut f) - before)));

        f.script(r#"
            var alone = {}, longKey = 'n'.repeat(80);
            alone[longKey] = 1;
            delete alone[longKey];
            alone[longKey + 'x'] = 2;
            if (JSON.stringify(alone) !== '{' + JSON.stringify(longKey + 'x') + ':2}')
                throw Error('local row reuse');
        "#);
        f.script(r#"
            var repeated = JSON.parse('[{"":1,"a":2,"accent":3},{"accented":4,"accent":5,"a":6,"":7,"abca":8,"axca":9}]');
            var row = repeated[1];
            if (row.accent !== 5 || row.accented !== 4 || row[''] !== 7 ||
                row.abca !== 8 || row.axca !== 9) throw Error('JSON cache collision');
            for (const bad of ['{"accent', '{"accentX":', '{"accent"x:1}']) {
                try { JSON.parse(bad); throw Error('accepted truncated member'); }
                catch (error) { if (!(error instanceof SyntaxError)) throw error; }
            }
        "#);

        // A wide dictionary gets the spelling first. A later narrow receiver
        // in the same parse can publish it without changing the first value.
        let field = "freshNestedField";
        let wide = (0..70)
            .map(|i| format!(r#""wideJson{i}":{i}"#))
            .collect::<Vec<_>>()
            .join(",");
        let wire = format!(r#"[{{{wide},"{field}":11}},{{"{field}":12,"{field}":13}},{{"{field}":14}}]"#);
        let payload = f.text(&wire);
        f.expose("admissionPayload", payload);
        let before = admitted(&mut f);
        f.script("var result = JSON.parse(admissionPayload);");
        assert_eq!(admitted(&mut f), before + 1);
        f.script(r#"
            if (result[0].freshNestedField !== 11 || result[1].freshNestedField !== 13 ||
                result[2].freshNestedField !== 14) throw Error('staged keys');
            if (Object.keys(result[0]).pop() !== 'freshNestedField') throw Error('order');
        "#);
    }

    #[test]
    fn retired_frame_names_do_not_block_links() {
        use crate::embedding as js;
        use wasmtime::Val;
        let mut f = PolicyFixture::new();
        let runtime = f.runtime;
        let rounds: usize =
            std::env::var("OFFSCRIPT_NAME_FRAMES").ok().and_then(|n| n.parse().ok()).unwrap_or(40);
        let memory = runtime.get_memory(&mut f.store, "memory").unwrap();
        let global = |f: &mut PolicyFixture, name: &str| {
            runtime.get_global(&mut f.store, name).unwrap().get(&mut f.store).unwrap_i32() as usize
        };
        let mut settled = None;
        churn_named_frames(&mut f, rounds, |f, frame| {
            let count = global(f, "global/fs_runtime_name_count");
            let table = global(f, "global/fs_unit_names");
            let names = u32::from_le_bytes(memory.data(&f.store)[table..table + 4].try_into().unwrap());
            let bytes: u64 = f.store.gc_heap_object_statistics().unwrap().iter().map(|r| r.2).sum();
            if frame >= 32 {
                assert!(count < 512, "stream of fresh IDs occupied {count} names");
                let sample = (names, bytes);
                assert_eq!(*settled.get_or_insert(sample), sample, "retained names and GC bytes at frame {frame}");
            }
            if [1, 10, 32, 40, 100, 500, 1000].contains(&frame) {
                eprintln!("frame={} runtime={count} table={names} heap={bytes}", frame);
            }
        });
        // Exercise genuine local keys in both dictionary widths even when the
        // selective admission policy has kept the churn budget almost empty.
        runtime.get_global(&mut f.store, "global/fs_runtime_name_count").unwrap()
            .set(&mut f.store, Val::I32(32_768)).unwrap();
        // A live dictionary can escape its frame. Keep both an indexed
        // dictionary and one small map, which uses the linear interner probe.
        let object = f.text("Object");
        let survivor_key = f.text("survivor");
        let parent = f.global();
        retention_child(&mut f, object, rounds as u64 + 1, |scope| {
            retention_script(
                scope,
                r#"
                var survivor=Object.create(null);
                survivor.small=Object.create(null);
                for (var i=0;i<20;i++) survivor['projectionKey'+i]=41;
                for (var i=0;i<4;i++) survivor.small['projectionKey'+i]=41;
            "#,
                None,
            );
            let child = runtime.get_global(&mut *scope, "global/global_this").unwrap().get(&mut *scope);
            let mut map = [Val::null_any_ref()];
            runtime
                .get_func(&mut *scope, "func/get_property_value_str")
                .unwrap()
                .call(&mut *scope, &[child, survivor_key], &mut map)
                .unwrap();
            runtime
                .get_func(&mut *scope, "func/set_property_value_str")
                .unwrap()
                .call(scope, &[parent, survivor_key, map[0]], &mut [])
                .unwrap();
        });
        // SAFETY: the parent holds only a JS object; no unit handles escaped.
        unsafe {
            js::release_unused_script_units(&mut f.store).unwrap();
        }
        f.script("for (var i=0;i<4;i++) globalThis['projectionGlobal'+i]=40;");
        // Each of these uncreated texts hit the main filter at frame 40.
        let false_hits =
            ["renderIteme6d5c492", "renderItem850d3e43", "renderItemca4d5fa2", "renderItem4bfc7463"];
        for (i, route) in ["classic", "module", "eval", "Function"].into_iter().enumerate() {
            for (present, key) in [(true, format!("projectionKey{i}")), (false, false_hits[i].to_owned())] {
                let setup = if present { "" } else { "survivor[text]=41; survivor.small[text]=41;" };
                let code = format!(
                    r#"
                    let {key}=1, text="{key}"; {setup}
                    if (projectionGlobal{i}!==40 || survivor.{key}+{key}!==42 ||
                        survivor.small.{key}!==41 || !(text in survivor)) throw Error("lookup");
                    if (!delete globalThis.projectionGlobal{i}) throw Error("delete global");
                    globalThis.projectionGlobal{i}=42;
                    if (projectionGlobal{i}!==42) throw Error("reinsert global");
                    globalThis.projectionGlobal{i}=40;
                    let before=Object.keys(survivor).join();
                    Object.defineProperty(survivor,text,{{configurable:true,enumerable:true,
                        get(){{return 43}},set(x){{this.saved=x}}}});
                    if (Object.keys(survivor).join()!==before) throw Error("key order");
                    let child=Object.create(survivor);
                    child.{key}=44;
                    if (child.saved!==44 || child.{key}!==43 || Object.hasOwn(child,text)) throw Error("receiver");
                    class Derived {{ {key}(){{return 45}} }}
                    if (new Derived().{key}()!==45 || !delete survivor.{key} || text in child) throw Error("delete");
                    survivor[text]=46;
                    if (survivor.{key}!==46 || Object.keys(survivor).pop()!==text) throw Error("reinsert");
                "#
                );
                match route {
                    "classic" => f.script(&format!("{{{code}}}")),
                    "module" => {
                        f.store.data_mut().module_loader =
                            Some(Box::new(move |_, _, name, _| js::ModuleAnswer::Ready {
                                key: name.into(),
                                url: name.into(),
                                source: code.clone(),
                            }));
                        assert_eq!(
                            js::import_module(&mut f.store, runtime, &format!("mod-{present}")).unwrap(),
                            js::ModuleEntry::Evaluated
                        );
                    }
                    "eval" => f.script(&format!("eval({});", serde_json::to_string(&code).unwrap())),
                    _ => f.script(&format!("new Function({})();", serde_json::to_string(&code).unwrap())),
                }
            }
        }
    }

    #[test]
    fn cached_dictionary_misses_survive_new_keys_and_prototype_changes() {
        let mut f = PolicyFixture::new();
        f.script(r#"
            var parent = { inheritedMethod() { return 17 } };
            var dictionary = Object.create(parent);
            var localText = "x".repeat(65);
            dictionary[localText] = 2;
            for (let j=0;j<100;j++) globalThis[localText+j] = j;
            var oddText = String.fromCharCode(0xd800) + localText;
            dictionary[oddText] = 3;
        "#);
        let x = "x".repeat(65);
        f.script(&format!(r#"
            function verifyMiss(o) {{
                if (o.absentField !== undefined || 'absentField' in o ||
                    Object.prototype.hasOwnProperty.call(o, 'absentField')) throw Error('missing');
            }}
            for (const o of [dictionary, globalThis]) {{
                verifyMiss(o); verifyMiss(o);
                Object.defineProperty(o, 'absentField', {{configurable:true, get(){{return 42}}}});
                if (o.absentField !== 42 || !('absentField' in o) ||
                    !o.hasOwnProperty('absentField')) throw Error('new descriptor');
                delete o.absentField; verifyMiss(o);
            }}
            if (dictionary.xMissing !== undefined || dictionary.{x} !== 2 ||
                dictionary['\ud800{x}'] !== 3 || globalThis.{x}99 !== 99)
                throw Error('late exact match');
            if (dictionary.inheritedMethod() !== 17) throw Error('initial prototype');
            verifyMiss(dictionary);
            parent.absentField = 19;
            if (dictionary.absentField !== 19 || !('absentField' in dictionary) ||
                dictionary.hasOwnProperty('absentField')) throw Error('new inherited value');
            dictionary.absentField = 20;
            if (dictionary.absentField !== 20 || !dictionary.hasOwnProperty('absentField')) throw Error('shadow');
            delete dictionary.absentField;
            if (dictionary.absentField !== 19) throw Error('unshadow');
            // The fixed-length typed-array shortcut uses a precomputed
            // dictionary mask for the receiver and its direct prototype.
            let view = new Uint8Array(3);
            view[localText] = 1;
            function viewLength() {{ return view.length }}
            if (viewLength() !== 3) throw Error('intrinsic length');
            Object.defineProperty(view, 'length', {{value:7, configurable:true}});
            if (view.otherField !== undefined || viewLength() !== 7) throw Error('shadow length');
            delete view.length;
            if (viewLength() !== 3) throw Error('restore length');

        "#));
    }

    #[test]
    fn promotion_keeps_dictionary_probe_chains_across_deleted_slots() {
        let mut f = PolicyFixture::new();
        f.script(r#"
            var bag = Object.create(null), prefix = 'column'.repeat(11);
            for (let i=0;i<128;i++) bag[prefix+i]=i;
            for (let i=0;i<128;i+=4) delete bag[prefix+i];
            var order = Object.keys(bag).join();
        "#);
        let prefix = "column".repeat(11);
        let mut reads = String::new();
        // Visit every old bucket in a different order from insertion, with
        // holes already in the dictionary index. Repeat after all promotions.
        for n in 0..128 {
            let i = (73*n)%128;
            let expected = if i%4 == 0 { "undefined".into() } else { i.to_string() };
            reads.push_str(&format!("if(bag.{prefix}{i}!=={expected}) throw Error('slot {i}');"));
        }
        f.script(&format!("function verifyPromotions(){{{reads}}} verifyPromotions(); verifyPromotions();"));
        f.script("if(Object.keys(bag).join()!==order)throw Error('order'); for(let i=0;i<128;i++)delete bag[prefix+i]; if(Object.keys(bag).length)throw Error('delete');");
    }

    #[test]
    fn foreign_global_promotes_keys_while_its_index_is_saved() {
        let mut f = PolicyFixture::new();
        let child = f.child();
        let probe = f.get(child, "Object");
        let previous = f.call("func/fs_realm_enter_probe", &[probe])[0];
        f.script("for (let i=0;i<16;i++) globalThis['x'.repeat(65)+i]=i; var last=globalThis.Object;");
        f.call("func/fs_realm_restore", &[previous]);
        f.expose("otherGlobal", child);
        let prefix = "x".repeat(65);
        let reads = (0..16).map(|i| format!("if(otherGlobal.{prefix}{i}!=={i})throw Error('foreign {i}');")).collect::<String>();
        f.script(&reads);
        let previous = f.call("func/fs_realm_enter_probe", &[probe])[0];
        // Consult the suspended index through the global binding path.
        let reads = (0..16).map(|i| format!("if({prefix}{i}!=={i})throw Error('restored {i}');")).collect::<String>();
        f.script(&reads);
        f.script(&format!("delete globalThis.{prefix}4; globalThis.{prefix}4=41; if({prefix}4!==41)throw Error('reinsert')"));
        f.call("func/fs_realm_restore", &[previous]);
    }

    #[test]
    fn later_descriptor_getter_promotes_a_snapshotted_local_key() {
        let mut f = PolicyFixture::new();
        // This name exceeds the run-time admission limit even in a fresh Store.
        // The first descriptor getter links an eval that names the second key.
        f.script(r#"
            var text = "projection" + "x".repeat(65);
            var descriptors = {};
            Object.defineProperty(descriptors, "first", {
                enumerable:true, get:function() {
                    if (eval("descriptors." + text + ".value") !== 42) throw Error("late read");
                    return {value:1};
                }
            });
            descriptors[text] = {value:42};
            var obj = Object.defineProperties({}, descriptors);
            if (obj[text] !== 42 || Object.getOwnPropertyNames(obj).join() !== "first," + text)
                throw Error("stale descriptor key");
        "#);
    }

    #[test]
    #[ignore = "native dictionary access and independent link timing"]
    fn late_name_costs() {
        use crate::embedding as js;
        use std::time::Instant;
        let mut f = PolicyFixture::new();
        let engine = crate::units::testing::engine();
        let source = (0..100).map(|i| format!("var viewField{i}={i};")).collect::<String>();
        let snapshot = js::snapshot_independent_script_unit(&mut f.store, &source).unwrap();
        let unit = js::compile_script_snapshot(&snapshot).unwrap();
        let module = crate::units::quick_module(engine, &unit.wasm).unwrap();
        let runtime = crate::units::testing::linked(crate::units::Variant::Browser, Default::default());
        let mut linker = wasmtime::Linker::new(engine);
        linker.define_unknown_imports_as_traps(&runtime.module).unwrap();
        let mut empty = wasmtime::Store::new(engine, crate::host::Host::default());
        let instance = linker.instantiate(&mut empty, &runtime.module).unwrap();
        empty.gc(None).unwrap();
        let heap: u64 = empty.gc_heap_object_statistics().unwrap().iter().map(|r| r.2).sum();
        let storage = wasmtime::offscript::instance_retention_statistics(&empty);
        eprintln!(
            "empty instance heap={heap} linear={} vmctx={} native_text={}",
            instance.get_memory(&mut empty, "memory").unwrap().data_size(&empty),
            storage.instance_allocation_bytes,
            storage.native_text_bytes
        );
        let mut links = Vec::new();
        for _ in 0..101 {
            let mut fresh = PolicyFixture::new();
            let start = Instant::now();
            js::link_script_unit(&mut fresh.store, &unit, &module).unwrap();
            links.push(start.elapsed().as_nanos());
        }
        links.sort_unstable();
        eprintln!("100-name independent link median {} ns", links[50]);
        if std::env::var_os("OFFSCRIPT_LINK_COST_ONLY").is_some() {
            return;
        }
        // Keep dictionary size, key position and executed JS identical. Force
        // the old local key by length, including in single-realm Stores.
        let key = "lateProjection".repeat(6);
        f.script("var before={}, after={}, target; for (var i=0;i<80;i++) {before['pad'+i]=i; after['pad'+i]=i} before['lateProjection'.repeat(6)]=17;");
        f.script(&format!("after.{key}=17; function readLate(o){{let sum=0; for(let i=0;i<100000;i++)sum+=o.{key}; if(sum!==1700000)throw Error('sum')}}"));
        for (name, label) in [("after", "canonical"), ("before", "local")] {
            f.script(&format!("target={name}"));
            let unit = js::compile_script_unit(&mut f.store, "readLate(target);").unwrap();
            let module = crate::units::quick_module(engine, &unit.wasm).unwrap();
            let entry = js::link_script_unit(&mut f.store, &unit, &module).unwrap();
            let mut times = Vec::new();
            for _ in 0..11 {
                let start = Instant::now();
                entry.call(&mut f.store, &[], &mut [wasmtime::Val::null_any_ref()]).unwrap();
                times.push(start.elapsed().as_nanos());
            }
            times.sort_unstable();
            eprintln!("{label} named read including loop {:.2} ns/op", times[5] as f64 / 100000.);
        }
    }

    #[test]
    fn dead_weak_maps_release_frame_values_on_surviving_keys() {
        use crate::embedding::{RetainingPathLabels, named_retaining_paths};
        use wasmtime::{RootScope, Val};

        let artifact =
            crate::units::runtime(crate::units::Variant::Browser, Default::default()).unwrap();
        for host_closure in [false, true] {
            let mut f = PolicyFixture::new();
            let runtime = f.runtime;
            let parent = f.global();
            let object = f.text("Object");
            let shared = f.text("sharedKey");
            let map_name = f.text("frameMap");
            let mut guard = None;
            {
                let mut scope = RootScope::new(&mut f.store);
                let init = if host_closure {
                    "globalThis.sharedKey={}; globalThis.owner=(function(){const m=new Map([[1,globalThis.sharedKey]]);return ()=>m.get(1)})()"
                } else {
                    "globalThis.sharedKey={}"
                };
                retention_script(&mut scope, init, None);
            }
            // Keep only the returned closure in the host's outer root scope.
            if host_closure {
                let _closure = f.get(parent, "owner");
                let mut scope = RootScope::new(&mut f.store);
                retention_script(&mut scope, "delete globalThis.owner", None);
            }
            retention_child(&mut f, object, 742, |scope| {
                let child = runtime
                    .get_global(&mut *scope, "global/global_this")
                    .unwrap()
                    .get(&mut *scope);
                let mut key = [Val::null_any_ref()];
                runtime
                    .get_func(&mut *scope, "func/get_property_value_str")
                    .unwrap()
                    .call(&mut *scope, &[parent, shared], &mut key)
                    .unwrap();
                runtime
                    .get_func(&mut *scope, "func/set_property_value_str")
                    .unwrap()
                    .call(&mut *scope, &[child, shared, key[0]], &mut [])
                    .unwrap();
                retention_script(
                    scope,
                    "var frameMap=new WeakMap();frameMap.set(sharedKey,Object.create({onmessage:function frameHandler(){}}))",
                    None,
                );
                // Positive control: keep just the collection identity alive.
                // It has no route to the child's realm except the conditional
                // edge from the surviving key to this collection's value.
                let mut map = [Val::null_any_ref()];
                runtime
                    .get_func(&mut *scope, "func/get_property_value_str")
                    .unwrap()
                    .call(&mut *scope, &[child, map_name], &mut map)
                    .unwrap();
                let object = map[0]
                    .unwrap_anyref()
                    .unwrap()
                    .as_struct(&*scope)
                    .unwrap()
                    .unwrap();
                let owner = object.field(&mut *scope, 8).unwrap();
                guard = Some(
                    owner
                        .unwrap_anyref()
                        .unwrap()
                        .to_owned_rooted(&mut *scope)
                        .unwrap(),
                );
                runtime
                    .get_func(&mut *scope, "page_jobs")
                    .unwrap()
                    .call(&mut *scope, &[], &mut [Val::I32(0)])
                    .unwrap();
            });
            if host_closure {
                let mut scope = RootScope::new(&mut f.store);
                retention_script(&mut scope, "delete globalThis.sharedKey", None);
            }
            f.store.gc(None).unwrap();
            let positive = named_retaining_paths(
                &mut f.store,
                runtime,
                &artifact.wasm,
                "Realm",
                &RetainingPathLabels::default(),
            )
            .unwrap();
            let path = positive.iter().find(|p| p.contains("host ID 742")).unwrap();
            let holder = if host_closure {
                "Map entry 0 value"
            } else {
                "sharedKey"
            };
            assert!(
                path.contains(holder)
                    && path.contains("frameHandler")
                    && path.contains("weak collection value (slot "),
                "{path}"
            );
            eprintln!("live collection, host closure={host_closure}: {path}");
            drop(guard);
            unsafe {
                crate::embedding::release_unused_script_units(&mut f.store).unwrap();
            }
            f.store.gc(None).unwrap();
            let paths = named_retaining_paths(
                &mut f.store,
                runtime,
                &artifact.wasm,
                "Realm",
                &RetainingPathLabels::default(),
            )
            .unwrap();
            let ty = runtime
                .get_global(&mut f.store, "global/fs_realm")
                .unwrap()
                .ty(&f.store);
            let realm_id = f
                .store
                .gc_heap_type_id(ty.content().unwrap_ref().heap_type())
                .unwrap();
            let stats = f.store.gc_heap_object_statistics().unwrap();
            let count = stats.iter().find(|row| row.0 == realm_id).unwrap().1;
            assert_eq!(
                count,
                1,
                "host closure={host_closure}\n{}",
                paths.join("\n")
            );
            assert_eq!(paths.len(), 1);
        }
    }

    // Read the actual occupancy and backing length without any WeakMap
    // operation (in particular, without an opportunity to poll or purge).
    fn weak_table_size(f: &mut PolicyFixture, key: &str) -> (i32, u32) {
        let parent = f.global();
        let value = f.get(parent, key);
        let table = f.call("func/fs_weak_map_table", &[value])[0]
            .unwrap_anyref()
            .unwrap()
            .as_struct(&f.store)
            .unwrap()
            .unwrap();
        let backing = table
            .field(&mut f.store, 0)
            .unwrap()
            .unwrap_anyref()
            .unwrap()
            .as_array(&f.store)
            .unwrap()
            .unwrap();
        (
            table.field(&mut f.store, 1).unwrap().unwrap_i32(),
            backing.len(&f.store).unwrap(),
        )
    }

    #[test]
    fn dead_weak_maps_shrink_idle_keys_and_preserve_platform_brands() {
        let mut f = PolicyFixture::new();
        f.script(
            r#"
            var key = {}, setKey = {}, errorKey = new DOMException('message', 'AbortError'),
                live = new WeakMap, held = [];
            for (let i=0; i<256; i++) {
                const m=new WeakMap; m.set(key, {i}); held.push(m);
                const s=new WeakSet; s.add(setKey); held.push(s);
            }
            live.set(key, 42);
            new WeakMap().set(errorKey, {});
            void 0; // The embedding call cannot return and root the map.
        "#,
        );
        let (before, large) = weak_table_size(&mut f, "key");
        assert_eq!(before, 257);
        f.script("held=null;");
        f.call("page_jobs", &[]);
        f.store.gc(None).unwrap();
        let (after, small) = weak_table_size(&mut f, "key");
        assert_eq!(after, 1);
        assert!(small < large && small <= 4, "{large} -> {small}");
        assert_eq!(weak_table_size(&mut f, "setKey"), (0, 0));
        assert_eq!(weak_table_size(&mut f, "errorKey").0, 1);
        f.script("if (errorKey.message!=='message' || errorKey.name!=='AbortError' || live.get(key)!==42) throw Error('live owner lost');");
        // Observe the private record itself. No host reference to its key or
        // value escapes the scope. The agent still owns the brand after GC.
        f.script("var privateOnly = new DOMException('separate'); void 0;");
        let name = f.text("privateOnly");
        let parent = f.global();
        let guard = {
            use wasmtime::Val;
            let rt = f.runtime;
            let mut scope = wasmtime::RootScope::new(&mut f.store);
            let mut key = [Val::null_any_ref()];
            rt.get_func(&mut scope, "func/get_property_value_str").unwrap()
                .call(&mut scope, &[parent, name], &mut key).unwrap();
            let brand = rt.get_global(&mut scope, "global/fs_web_exc_brand").unwrap().get(&mut scope);
            let mut record = [Val::null_any_ref()];
            rt.get_func(&mut scope, "func/fs_weak_lookup").unwrap()
                .call(&mut scope, &[brand, key[0], Val::null_any_ref()], &mut record).unwrap();
            wasmtime::offscript::weak_ref_new_scoped(&mut scope, *record[0].unwrap_anyref().unwrap())
                .unwrap().to_owned_rooted(&mut scope).unwrap()
        };
        f.script("privateOnly=null;");
        f.call("page_jobs", &[]);
        f.store.gc(None).unwrap();
        let guard = guard.to_rooted(&mut f.store);
        assert!(wasmtime::offscript::weak_ref_get_scoped(&mut f.store, guard).unwrap().is_none());
        // Reuse an emptied and a trimmed backing, including recycled slots.
        f.script("var again=new WeakSet; again.add(setKey); if (!again.has(setKey) || live.delete(key)!==true) throw Error('reuse');");
    }

    #[test]
    fn dead_weak_maps_and_ephemeron_chains() {
        let mut f = PolicyFixture::new();
        f.script(
            r#"
            var key = {}, first = new WeakMap(), watch, garbage;
            (function () {
                const next = new WeakMap(), middle = {}, last = {};
                // Keeping the first value makes both another key and its map live.
                first.set(key, {middle, next}); next.set(middle, last);
                watch = new WeakRef(last);
                const dead = new WeakMap(), self = {dead};
                dead.set(key, self); garbage = new WeakRef(self);
                for (let i=0; i<256; ++i) new WeakMap().set(key, {i});
                new WeakSet().add(key);
            })();
        "#,
        );
        f.call("page_jobs", &[]);
        f.store.gc(None).unwrap();
        f.script(r#"
            if (garbage.deref() !== undefined) throw Error('dead collection retained its value');
            const pair=first.get(key);
            if (!watch.deref() || pair.next.get(pair.middle) !== watch.deref()) throw Error('ephemeron chain lost');
        "#);
    }

    #[test]
    fn dead_weak_maps_long_chain_closes_without_a_self_supporting_cycle() {
        let mut f = PolicyFixture::new();
        f.script(
            r#"
            var seed = {}, weakChain, weakTail;
            (function () {
                const root = new WeakMap(), keys = [seed], owners = [root];
                weakChain = root;
                for (let i=1; i<512; i++) { keys.push({}); owners.push(new WeakMap); }
                const tail = {v:512}; weakTail = new WeakRef(tail);
                for (let i=511; i>=0; --i) {
                    owners[i].set(keys[i], i===511 ? tail : {key:keys[i+1], map:owners[i+1]});
                }
            })();
        "#,
        );
        f.call("page_jobs", &[]);
        f.store.gc(None).unwrap();
        f.script(r#"
            (function () {
                let key=seed, map=weakChain;
                for (let i=0; i<511; i++) { const next=map.get(key); key=next.key; map=next.map; }
                if (map.get(key)!==weakTail.deref() || map.get(key).v!==512) throw Error('lost chain');
            })();
            weakChain = null;
        "#);
        f.call("page_jobs", &[]);
        f.store.gc(None).unwrap();
        f.script("if (weakTail.deref() !== undefined) throw Error('retained chain');");
    }

    #[test]
    fn named_retaining_paths_identify_frame_owners() {
        use crate::embedding::{RetainingPathLabels, named_retaining_paths};
        use wasmtime::{RootScope, Val};
        let artifact =
            crate::units::runtime(crate::units::Variant::Browser, Default::default()).unwrap();
        for owner in [
            "property",
            "builtin",
            "host",
            "job",
            "symbol",
            "weak",
            "collection",
            "local key",
        ] {
            let mut f = PolicyFixture::new();
            let rt = f.runtime;
            let parent = f.global();
            let object = f.text("Object");
            let key = f.text("heldHandler");
            let mut host = None;
            retention_child(&mut f, object, 742, |scope| {
                let source = match owner {
                    "builtin" => "globalThis.heldHandler=Object.prototype.hasOwnProperty",
                    "host" => "globalThis.heldHandler=function editorCallback(){return 42};Object.defineProperty(heldHandler,'name',{get(){throw Error('inspected name getter')}})",
                    _ => "globalThis.heldHandler=function editorCallback(){return 42}",
                };
                crate::script_sources::register_named(source, "https://fixture.test/editor.js");
                retention_script(scope, source, None);
                let child = rt
                    .get_global(&mut *scope, "global/global_this")
                    .unwrap()
                    .get(&mut *scope);
                let mut function = [Val::null_any_ref()];
                rt.get_func(&mut *scope, "func/get_property_value_str")
                    .unwrap()
                    .call(&mut *scope, &[child, key], &mut function)
                    .unwrap();
                if owner == "host" {
                    host = Some(
                        function[0]
                            .unwrap_anyref()
                            .unwrap()
                            .to_owned_rooted(&mut *scope)
                            .unwrap(),
                    );
                } else {
                    rt.get_func(&mut *scope, "func/set_property_value_str")
                        .unwrap()
                        .call(&mut *scope, &[parent, key, function[0]], &mut [])
                        .unwrap();
                }
            });
            if owner == "local key" {
                rt.get_global(&mut f.store, "global/fs_runtime_name_count").unwrap()
                    .set(&mut f.store, wasmtime::Val::I32(32_768)).unwrap();
            }
            let install = match owner {
                "job" => Some("Promise.resolve().then(heldHandler)"),
                "symbol" => Some("globalThis.holder = { [Symbol('listener')]: heldHandler }"),
                "local key" => {
                    Some("globalThis.holder = {}; holder[['local','name'].join('-')] = heldHandler")
                }
                "weak" => Some(
                    "globalThis.longLivedKey = {}; globalThis.editorMap = new WeakMap; editorMap.set(longLivedKey, Object.create({callback: heldHandler}))",
                ),
                "collection" => Some("globalThis.callbacks = new Map([['editor',heldHandler]])"),
                _ => None,
            };
            if let Some(install) = install {
                let mut scope = RootScope::new(&mut f.store);
                retention_script(
                    &mut scope,
                    &format!("{install}; delete globalThis.heldHandler"),
                    None,
                );
            }
            unsafe {
                crate::embedding::release_unused_script_units(&mut f.store).unwrap();
            }
            f.store.gc(None).unwrap();
            let hosts: Vec<_> = host.iter().map(|r| (&**r, "test frame root")).collect();
            let labels = RetainingPathLabels {
                roots: &hosts,
                ..Default::default()
            };
            let paths =
                named_retaining_paths(&mut f.store, rt, &artifact.wasm, "Realm", &labels).unwrap();
            let path = paths.iter().find(|p| p.contains("host ID 742")).unwrap();
            eprintln!("named path {owner}: {path}");
            if owner == "builtin" {
                assert!(path.contains("Function hasOwnProperty (realm 256"), "{path}");
                continue;
            }
            assert!(
                path.contains("editorCallback")
                    && path.contains("editor.js:1:")
                    && path.contains("scope"),
                "{path}"
            );
            let expected = match owner {
                "property" => "property [\"heldHandler\"]",
                "host" => "test frame root",
                "symbol" => "Symbol(\"listener\")",
                "weak" => "weak collection value (slot 0)",
                "local key" => "property [\"local-name\"]",
                "collection" => "Map entry 0 value",
                _ => "job queue",
            };
            if owner == "property" {
                assert!(
                    path.contains("[realm 0 → 256]") && path.contains("Property / value"),
                    "{path}"
                );
            }
            if owner == "weak" {
                assert!(
                    path.contains("own_prototype") && path.contains("longLivedKey"),
                    "{path}"
                );
                f.script("new URL('https://fixture.test/brand')");
                let maps =
                    named_retaining_paths(&mut f.store, rt, &artifact.wasm, "WeakCollection", &labels)
                        .unwrap();
                assert!(
                    maps.iter()
                        .any(|p| p.contains("editorMap") && p.contains("WeakMap slot 0")),
                    "{maps:?}"
                );
                assert!(maps.iter().any(|p| p.contains("fs_web_url_brand") && p.contains("engine weak table")), "{maps:?}");
            }
            assert!(path.contains(expected), "{path}");
        }
    }

    #[test]
    fn realm_retention_same_module_reloaded_after_retirement() {
        use crate::embedding::{ModuleAnswer, ModuleEntry};
        // A module-local constant array, its elements, and the exported
        // closure's home scope all die with the frame.
        let payload = "const rows=[]; function row(n){return {label:'row-'+n,values:[n,n+1,n+2]}} for(let i=0;i<16000;i++) rows.push(row(i)); globalThis.readRow=function(i){return rows[i].label};";
        let mut failures = Vec::new();
        for threshold in [None, Some(2), Some(u32::MAX)] {
            for route in ["classic", "module", "cached-module"] {
                let mut f = PolicyFixture::new();
                let runtime = f.runtime;
                let key = f.text("Object");
                let ty = runtime.get_global(&mut f.store, "global/fs_realm").unwrap().ty(&f.store);
                let realm = f.store.gc_heap_type_id(ty.content().as_ref().unwrap().heap_type()).unwrap();
                f.store.data_mut().module_cache = Some(route == "cached-module");
                f.store.data_mut().module_loader = Some(Box::new(move |_, _, name, _| ModuleAnswer::Ready {
                    key: name.into(), url: "https://frame.test/payload.js".into(), source: payload.into(),
                }));
                if threshold == Some(2) {
                    crate::dynamic::enable_background_tier_up_workers(&mut f.store, 32, 1, true, crate::units::script_module).unwrap();
                }
                let mut warm_instances = None;
                let mut settled_heap = None;
                for round in 1..=20 {
                    retention_child(&mut f, key, round, |scope| {
                        if route == "classic" {
                            retention_script(scope, payload, threshold);
                        } else {
                            assert_eq!(crate::embedding::import_module(&mut *scope, runtime, "payload").unwrap(), ModuleEntry::Evaluated);
                        }
                        retention_script(scope, "function __offscriptJobs(){__fsDrain()} function lookup(){return readRow(15999)} for(let i=0;i<4;i++) if(lookup()!=='row-15999') throw Error('reload')", threshold);
                        assert_eq!(runtime.get_typed_func::<(),i32>(&mut *scope,"page_jobs").unwrap().call(scope,()).unwrap(),0);
                    });
                    crate::dynamic::finish_tier_up(&mut f.store).unwrap();
                    // No Wasmtime entry or export handles escape the child.
                    unsafe { crate::embedding::release_unused_script_units(&mut f.store).unwrap(); }
                    f.store.gc(None).unwrap();
                    let realms = f.store.gc_heap_object_statistics().unwrap().iter().find(|r| r.0 == realm).unwrap().1;
                    let instances = wasmtime::offscript::instance_retention_statistics(&f.store).instances;
                    let heap = f.store.gc_heap_allocated_bytes();
                    if matches!(round, 1 | 2 | 10 | 20) {
                        eprintln!("module-retention {threshold:?} {route} round={round} realms={realms} instances={instances} heap={heap}");
                    }
                    if round >= 10 {
                        assert_eq!(heap, *settled_heap.get_or_insert(heap), "settled module heap: {threshold:?} {route} frame {round}");
                    }
                    if round == 1 && realms > 1 {
                        for path in f.store.gc_retaining_paths(realm, &[]).unwrap() { eprintln!("module-retention path {path}"); }
                    }
                    if realms != 1 || instances != *warm_instances.get_or_insert(instances) {
                        failures.push((threshold, route, round, realms, instances));
                    }
                }
            }
        }
        assert!(failures.is_empty(), "module retirement: {failures:?}");
    }

    // Count after the host has dropped all child handles. The debug
    // maintenance walk also checks all surviving functions' code slots.
    fn retire_module_frame(f: &mut PolicyFixture) -> (u64, usize) {
        unsafe { crate::embedding::release_unused_script_units(&mut f.store).unwrap(); }
        f.store.gc(None).unwrap();
        let ty = f.runtime.get_global(&mut f.store, "global/fs_realm").unwrap().ty(&f.store);
        let realm = f.store.gc_heap_type_id(ty.content().as_ref().unwrap().heap_type()).unwrap();
        let count = f.store.gc_heap_object_statistics().unwrap().iter().find(|r| r.0 == realm).unwrap().1;
        (count, wasmtime::offscript::instance_retention_statistics(&f.store).instances)
    }

    #[test]
    fn realm_retention_module_exports_and_suspended_evaluation() {
        use crate::embedding::{ModuleAnswer, ModuleEntry};
        for cached in [false, true] {
            let mut f = PolicyFixture::new();
            let runtime = f.runtime;
            let object = f.text("Object");
            let parent = f.global();
            let parent_key = f.text("parentState");
            let saved_key = f.text("saved");
            f.script("globalThis.seed=1;globalThis.finished=0;function __offscriptJobs(){__fsDrain()}");
            f.store.data_mut().module_cache = Some(cached);
            f.store.data_mut().module_loader = Some(Box::new(|_, _, name, _| {
                let source = match name {
                    "lib" => "const item={seed:globalThis.seed}; export function read(){return item.seed} export function* iterate(){yield read();yield read()+1} globalThis.localRead=read;",
                    "function" => "import {read} from 'lib';globalThis.saved=read;",
                    "namespace" => "import * as ns from 'lib';globalThis.saved=ns;",
                    "iterator" => "import {iterate} from 'lib';const gen=iterate();if(gen.next().value!==40)throw Error('initial yield');globalThis.saved=gen;",
                    "dynamic" => "globalThis.saved=import('lib');",
                    "unobserved" => "await new Promise(()=>{});",
                    "pending" => "const input=await new Promise(resolve=>{globalThis.saved=resolve});globalThis.parentState.finished=input+2;",
                    _ => return ModuleAnswer::Failed(name.into()),
                };
                ModuleAnswer::Ready {key:name.into(),url:name.into(),source:source.into()}
            }));
            assert_eq!(crate::embedding::import_module(&mut f.store, runtime, "lib").unwrap(), ModuleEntry::Evaluated);
            for (round, (escape, check)) in [
                ("function", "saved()===40"),
                ("namespace", "saved.read()===40"),
                ("iterator", "saved.next().value===41 && saved.next().done"),
                ("pending", "finished===42"),
                ("dynamic", "(()=>{let value;saved.then(ns=>{value=ns.read()});__fsDrain();return value===40})()"),
            ].into_iter().enumerate() {
                retention_child(&mut f, object, round as u64 + 1, |scope| {
                    let global = runtime.get_global(&mut *scope, "global/global_this").unwrap().get(&mut *scope);
                    runtime.get_func(&mut *scope, "func/set_property_value_str").unwrap()
                        .call(&mut *scope, &[global, parent_key, parent], &mut []).unwrap();
                    retention_script(scope, "globalThis.seed=40", None);
                    let expected = if escape == "pending" { ModuleEntry::Pending } else { ModuleEntry::Evaluated };
                    assert_eq!(crate::embedding::import_module(&mut *scope, runtime, escape).unwrap(), expected);
                    let mut value = [wasmtime::Val::null_any_ref()];
                    runtime.get_func(&mut *scope,"func/get_property_value_str").unwrap().call(&mut *scope,&[global,saved_key],&mut value).unwrap();
                    assert!(value[0].unwrap_anyref().is_some(), "module did not publish {escape}");
                    runtime.get_func(&mut *scope,"func/set_property_value_str").unwrap().call(&mut *scope,&[parent,saved_key,value[0]],&mut []).unwrap();
                });
                f.script(&format!("if(!globalThis.saved)throw Error('escape {round} was never published')"));
                assert_eq!(retire_module_frame(&mut f).0, 2, "the escaped value keeps the graph: {round}");
                if escape == "pending" {
                    f.script("saved(40)");
                    assert_eq!(f.call("page_jobs", &[])[0].unwrap_i32(), 0);
                }
                f.script(&format!("if(localRead()!==1 || !({check}))throw Error('module was released early');delete globalThis.saved"));
                let (realms, instances) = retire_module_frame(&mut f);
                assert_eq!(realms, 1, "dropped export or settled evaluation retained its realm: {round}");
                // The runtime, parent's policy and __offscriptJobs scripts and lib.
                assert_eq!(instances, 4, "dead module instance survived: {round}");
                assert_eq!(crate::dynamic::retention_host_counts(&f.store).2, 1);
                assert_eq!(crate::dynamic::retention_host_counts(&f.store).7, 1);
            }
            // The suspended graph has no observer outside the detached realm.
            retention_child(&mut f, object, 100, |scope| {
                assert_eq!(crate::embedding::import_module(scope, runtime, "unobserved").unwrap(), ModuleEntry::Pending);
            });
            assert_eq!(retire_module_frame(&mut f), (1, 4));
        }
    }

    #[test]
    fn realm_retention_evaluated_wasm_module_graph() {
        use crate::embedding::{ModuleAnswer, ModuleEntry};
        use wasmtime::Val;
        let mut f = PolicyFixture::new();
        let runtime = f.runtime;
        let object = f.text("Object");
        let export = f.text("wasmExport");
        let parent = f.global();
        let bytes: std::sync::Arc<[u8]> = wat::parse_str(r#"(module
            (type $row (struct (field i32)))
            (func $initialize) (start $initialize)
            (func $value (export "value") (result i32) i32.const 42)
            (func (export "nullable") (result (ref null $row)) ref.null $row)
            (export "alias" (func $value)))"#).unwrap().into();
        let failed: std::sync::Arc<[u8]> = wat::parse_str("(module (func $initialize unreachable) (start $initialize))").unwrap().into();
        f.store.data_mut().module_loader = Some(Box::new(move |_,_,name,_| {
            if name == "entry" {
                ModuleAnswer::Ready { key:name.into(), url:name.into(), source:
                    "import * as ns from 'binary';const instance=WebAssembly.namespaceInstance(ns);if(ns.value()!==42||ns.value!==ns.alias||ns.value!==instance.exports.value||ns.nullable.type().results[0]!=='(ref null 0)')throw Error('Wasm export');globalThis.wasmExport=ns.value;".into() }
            } else if name == "failed" {
                ModuleAnswer::Wasm { key:name.into(), url:name.into(), bytes:failed.clone() }
            } else {
                ModuleAnswer::Wasm { key:name.into(), url:name.into(), bytes:bytes.clone() }
            }
        }));
        // First materialize WebAssembly in a child. The shared native facade
        // may survive, but its first caller and the binary module must collect.
        unsafe { crate::embedding::release_unused_script_units(&mut f.store).unwrap(); }
        let baseline = wasmtime::offscript::instance_retention_statistics(&f.store).instances;
        retention_child(&mut f, object, 50, |scope| {
            let outcome = crate::embedding::import_module(scope, runtime, "failed").unwrap();
            assert!(matches!(outcome, ModuleEntry::Threw(_)), "start trap: {outcome:?}");
        });
        assert_eq!(retire_module_frame(&mut f), (1, baseline + 1), "trapped start retained an instance");
        for round in 1..=4 {
            retention_child(&mut f, object, round, |scope| {
                assert_eq!(crate::embedding::import_module(&mut *scope, runtime, "entry").unwrap(), ModuleEntry::Evaluated);
                let child = runtime.get_global(&mut *scope, "global/global_this").unwrap().get(&mut *scope);
                let mut function = [Val::null_any_ref()];
                runtime.get_func(&mut *scope,"func/get_property_value_str").unwrap().call(&mut *scope,&[child,export],&mut function).unwrap();
                runtime.get_func(&mut *scope,"func/set_property_value_str").unwrap().call(&mut *scope,&[parent,export,function[0]],&mut []).unwrap();
            });
            assert_eq!(retire_module_frame(&mut f).0, 2);
            {
                // The completion value can be a promising wrapper. Its native
                // handle is a genuine owner until this host RootScope ends.
                let mut scope = wasmtime::RootScope::new(&mut f.store);
                retention_script(&mut scope, "if(wasmExport()!==42||wasmExport.type().results[0]!=='i32')throw Error('discarded live Wasm function');if(WebAssembly.promising)WebAssembly.promising(wasmExport)", None);
            }
            if round == 4 {
                f.script("globalThis.nativeTable=new WebAssembly.Table({element:'anyfunc',initial:1});wasmExport.marker=17;nativeTable.set(0,wasmExport);delete globalThis.wasmExport");
                assert_eq!(retire_module_frame(&mut f).0, 2);
                f.script("if(nativeTable.get(0).marker!==17||nativeTable.get(0)()!==42)throw Error('lost native table entry')");
            } else {
                f.script("delete globalThis.wasmExport");
                let (realms, instances) = retire_module_frame(&mut f);
                eprintln!("wasm-module-retention round={round} realms={realms} instances={instances}");
                assert_eq!(realms, 1);
                let owners = crate::web_assembly::esm_native_owners(&f.store.data().embedded);
                assert_eq!(owners, (0, 0), "private instance and type reflection context retired");
                assert_eq!(instances, baseline + 1, "only the shared facade remains");
                assert_eq!(crate::dynamic::retention_host_counts(&f.store).2, 0);
            }
        }
    }

    #[test]
    fn realm_retention_browser_churn() {
        use wasmtime::{RootScope,Val};
        let sources=[
            "__offscriptTTInstall(function(x){return x},function(x){return x});var captured={value:1};function RetiredConstructor(x){this.field=x;}class RetiredClass{constructor(x){this.x=x}value(){return this.x}}function realmClosure(){return captured.value}function childReentry(){return retentionParent(realmClosure)}function retentionColdLater(x){return captured.value+x}retentionParent(realmClosure,true);",
            "for(var i=0;i<12;i++){new RetiredConstructor(i);new RetiredClass(i).value();realmClosure();childReentry()}Object.defineProperty(globalThis,'retiredGetter',{get:function(){return captured}});var retiredDynamic=Function('return function lateDynamic(x){return x+1}')();var target=new EventTarget();target.addEventListener('ping',function(){captured.value++});target.dispatchEvent(new Event('ping'));Promise.resolve().then(function(){captured.value++});setTimeout(function(){captured.value++},0);",
            "if(moduleAnswer!==42)throw Error('dynamic module job');for(var i=0;i<12;i++){realmClosure();childReentry()}if(retentionColdLater(41)!==captured.value+41||retiredDynamic(41)!==42)throw Error('cold after maintenance');globalThis.retirePayload=function(){return captured.value};if(retiredGetter!==captured)throw Error('getter');",
        ];
        // Run the synchronous tier twice for cold and process-cache hits.
        for (threshold, background) in [(None,false),(Some(u32::MAX),false),(Some(2),false),(Some(2),false),(Some(2),true)] {
            let mut f=PolicyFixture::with_options(crate::JavascriptOptions{web_events:Some(true),web_timers:Some(true),..Default::default()});
            f.script("var retentionWeak;function retentionParent(fn,remember){if(remember)retentionWeak=new WeakRef(fn);return fn()}function checkWeak(){if(retentionWeak.deref()!==undefined)throw Error('retired closure still reachable')}var retentionTimers=[];void setTimeout;JAWSM.setAbortTimeout(function(cb){var record={cb:cb};retentionTimers.push(record);return function(){record.cb=null}});function __offscriptJobs(){while(retentionTimers.length){var r=retentionTimers.shift(),cb=r.cb;r.cb=null;if(cb)cb()}__fsDrain()}");
            // Reload a cyclic module graph and an asynchronously imported third
            // module in every child. Access the imported class and its closure
            // after a maintenance pass just as a later script on the page can.
            f.store.data_mut().module_loader = Some(Box::new(|_,_,name,_| {
                let source = match name {
                    "frame" => "import {View} from 'view';export function read(){return 42}const v=new View();import('late').then(m=>Promise.resolve().then(()=>{globalThis.moduleAnswer=m.run(v)}));",
                    "view" => "import {read} from 'frame';export class View {get lookup(){return ()=>read()}}",
                    "late" => "export function run(view){return view.lookup()}",
                    _ => return crate::embedding::ModuleAnswer::Failed(name.into()),
                };
                crate::embedding::ModuleAnswer::Ready {key:name.into(),url:name.into(),source:source.into()}
            }));
            if background {
                crate::dynamic::enable_background_tier_up_workers(&mut f.store,32,1,true,crate::units::script_module).unwrap();
            }
            let runtime=f.runtime;let key=f.text("Object");let parent=f.global();let callback=f.get(parent,"retentionParent");let callback_key=f.text("retentionParent");let check_weak=f.get(parent,"checkWeak");let empty_args=f.call("func/create_arguments_0",&[])[0];
            let ty=runtime.get_global(&mut f.store,"global/fs_realm").unwrap().ty(&f.store);
            let realm_id=f.store.gc_heap_type_id(ty.content().as_ref().unwrap().heap_type()).unwrap();
            let mut counts=Vec::new();let mut bytes=Vec::new();let mut initial_types=std::collections::BTreeMap::new();let mut native_warm=None;
            for round in 0..100 {
                {
                    let mut scope=RootScope::new(&mut f.store);
                    let child=crate::embedding::create_realm(&mut scope,runtime,1000+round).unwrap();
                    let mut object=[Val::null_any_ref()];runtime.get_func(&mut scope,"func/get_property_value_str").unwrap().call(&mut scope,&[Val::AnyRef(child),key],&mut object).unwrap();
                    let mut previous=[Val::null_any_ref()];runtime.get_func(&mut scope,"func/fs_realm_enter_probe").unwrap().call(&mut scope,&object,&mut previous).unwrap();
                    runtime.get_func(&mut scope,"func/set_property_value_str").unwrap().call(&mut scope,&[Val::AnyRef(child),callback_key,callback],&mut[]).unwrap();
                    runtime.get_func(&mut scope,"func/bp_install").unwrap().call(&mut scope,&[],&mut[]).unwrap();
                    assert_eq!(crate::embedding::import_module(&mut scope,runtime,"frame").unwrap(),crate::embedding::ModuleEntry::Evaluated);
                    for (index,source) in sources.iter().enumerate() {
                        retention_script(&mut scope,source,threshold);
                        if index==(round as usize % 3) {
                            unsafe{crate::embedding::release_unused_script_units(&mut scope).unwrap();}
                        }
                    }
                    runtime.get_func(&mut scope,"func/fs_realm_restore").unwrap().call(&mut scope,&previous,&mut[]).unwrap();
                }
                crate::dynamic::finish_tier_up(&mut f.store).unwrap();
                assert_eq!(f.call("page_jobs", &[])[0].unwrap_i32(), 0);
                // SAFETY: root entry handles were discarded above; JS Function
                // objects are the remaining supported reachability channel.
                if std::env::var_os("OFFSCRIPT_RETENTION_REFERENCE").is_none() {
                    unsafe {crate::embedding::release_unused_script_units(&mut f.store).unwrap();}
                }
                f.store.gc(None).unwrap();
                if std::env::var_os("OFFSCRIPT_RETENTION_REFERENCE").is_none() {
                    let mut scope = RootScope::new(&mut f.store);
                    runtime.get_func(&mut scope, "func/call_function").unwrap().call(
                        &mut scope, &[check_weak, Val::null_any_ref(), empty_args, Val::null_any_ref()],
                        &mut [Val::null_any_ref()],
                    ).unwrap();
                }
                let count=f.store.gc_heap_object_statistics().unwrap().iter().find(|r|r.0==realm_id).map_or(0,|r|r.1);
                counts.push(count);bytes.push(f.store.gc_heap_allocated_bytes());
                if round==0 {initial_types=f.store.gc_heap_object_statistics().unwrap().into_iter().map(|(id,count,bytes)|(id,(count,bytes))).collect();}
                if round==99 {for (id,count,bytes) in f.store.gc_heap_object_statistics().unwrap() {
                    let initial=initial_types.get(&id).copied().unwrap_or((0,0));
                    if initial!=(count,bytes) {eprintln!("churn-type {threshold:?} type={id} {:?} -> {:?}",initial,(count,bytes)); if threshold.is_none() {for path in f.store.gc_retaining_paths(id,&[]).unwrap().into_iter().rev().take(6){eprintln!("growth-path {path}");}}}
                }}
                let maintained = std::env::var_os("OFFSCRIPT_RETENTION_REFERENCE").is_none();
                let host_counts=crate::dynamic::retention_host_counts(&f.store);
                if maintained {
                    assert_eq!((host_counts.2, host_counts.7), (0, 0), "retired module keys or URLs");
                }
                let outside=wasmtime::offscript::instance_retention_statistics(&f.store);
                let native = (outside.instances, outside.instance_allocation_bytes, outside.native_image_bytes, outside.native_text_bytes,
                    outside.host_globals, outside.host_global_bytes, outside.private_i32_imports, outside.reference_global_scan_candidates);
                if round==9 {native_warm=Some(native);}
                if round>=9 && maintained {assert_eq!(Some(native),native_warm,"native instance retention: {threshold:?}");}
                if round==0 || round==9 || round==49 || round==99 {
                    let linear=runtime.get_memory(&mut f.store,"memory").unwrap().data_size(&f.store);
                    eprintln!("churn {threshold:?} round={} realms={count} heap={} linear={linear} outside={outside:?}",round+1,bytes.last().unwrap());
                    let memory=runtime.get_memory(&mut f.store,"memory").unwrap();
                    let resident=crate::embedding::resident_pages(memory.data_ptr(&f.store) as usize,linear);
                    let tables:u64=["table/fs_js_code_table","table/fs_scalar_code_table","table/fs_typed_code_table","table/fs_wide_code_table"].iter().filter_map(|name|runtime.get_table(&mut f.store,name).map(|t|t.size(&f.store)*8)).sum();
                    if std::env::var_os("OFFSCRIPT_RETENTION_SETTLED").is_some() {
                        crate::preparation_memory::release();
                        crate::native_allocator::purge_unused_memory();
                    }
                    let anon=std::fs::read_to_string("/proc/self/status").ok().and_then(|s|s.lines().find(|l|l.starts_with("RssAnon:")).map(str::to_owned));
                    eprintln!("churn-host {threshold:?} lazy={} linked={} module_realms={} names={:?} lazy_bytes={} names_bytes={} linear_resident={resident:?} code_table_bytes={tables} native_hits={} {anon:?}",host_counts.0,host_counts.1,host_counts.2,host_counts.3,host_counts.4,host_counts.5,host_counts.6);
                }
                if count!=1 && round==0 {for path in f.store.gc_retaining_paths(realm_id,&[]).unwrap(){eprintln!("churn-path {threshold:?}: {path}");}}
            }
            eprintln!("churn {threshold:?} counts={counts:?} bytes={bytes:?}");
            if std::env::var_os("OFFSCRIPT_RETENTION_REFERENCE").is_none() {
                assert!(counts.iter().all(|&n|n==1),"churn retains realms: {threshold:?} {counts:?}");
                assert!(bytes[9..].iter().all(|n| *n == bytes[9]),"unbounded live heap: {threshold:?} {bytes:?}");
            }
        }
    }

    #[test]
    fn literal_words_at_end_of_runtime_memory() {
        let mut f = PolicyFixture::new();
        let memory = f.runtime.get_memory(&mut f.store, "memory").unwrap();
        memory.grow(&mut f.store, 1).unwrap();
        let end = memory.data_size(&f.store);
        let compare = f.runtime.get_typed_func::<(i32, i32, i32), i32>(
            &mut f.store, "func/fs_memory_equals",
        ).unwrap();
        for units in 0..=17 {
            let left = end - 2 * units;
            let right = end - 121;
            let bytes: Vec<u8> = (0..2 * units).map(|i| (i * 23) as u8).collect();
            memory.write(&mut f.store, left, &bytes).unwrap();
            memory.write(&mut f.store, right, &bytes).unwrap();
            let args = (left as i32, right as i32, units as i32);
            assert_eq!(compare.call(&mut f.store, args).unwrap(), 1, "{units} units");
            for (offset, &byte) in bytes.iter().enumerate() {
                memory.write(&mut f.store, right + offset, &[byte ^ 0x80]).unwrap();
                assert_eq!(compare.call(&mut f.store, args).unwrap(), 0, "{units} units at byte {offset}");
                memory.write(&mut f.store, right + offset, &[byte]).unwrap();
            }
        }
    }

    #[test]
    fn cached_decimal_strings_survive_collection_without_their_creating_realm() {
        use wasmtime::{RootScope, Val};
        let mut f = PolicyFixture::new();
        let runtime = f.runtime;
        let realm = runtime.get_global(&mut f.store, "global/fs_realm").unwrap();
        let realm_type = realm.ty(&f.store);
        let realm_id = f.store.gc_heap_type_id(realm_type.content().as_ref().unwrap().heap_type()).unwrap();
        let object_key = f.text("Object");
        {
            let mut scope = RootScope::new(&mut f.store);
            let child = crate::embedding::create_realm(&mut scope, runtime, 222).unwrap();
            let mut object = [Val::null_any_ref()];
            runtime.get_func(&mut scope, "func/get_property_value_str").unwrap()
                .call(&mut scope, &[Val::AnyRef(child), object_key], &mut object).unwrap();
            let mut previous = [Val::null_any_ref()];
            runtime.get_func(&mut scope, "func/fs_realm_enter_probe").unwrap()
                .call(&mut scope, &object, &mut previous).unwrap();
            let decimal = runtime.get_func(&mut scope, "func/fs_integer_string").unwrap();
            for i in 0..256 {
                decimal.call(&mut scope, &[Val::I32(i)], &mut [Val::null_any_ref()]).unwrap();
            }
            runtime.get_func(&mut scope, "func/fs_realm_restore").unwrap()
                .call(&mut scope, &previous, &mut []).unwrap();
        }
        f.store.gc(None).unwrap();
        let rows = f.store.gc_heap_object_statistics().unwrap();
        assert_eq!(rows.iter().find(|r| r.0 == realm_id).map_or(0, |r| r.1), 1);
        f.script("if (String(255) !== '255') throw Error('cached decimal after GC')");
    }

    #[test]
    fn realm_template_browser_collectability() {
        use wasmtime::{RootScope, Val};
        let mut f=PolicyFixture::new();
        let runtime=f.runtime;
        let key=f.text("Object");
        let realm_type=runtime.get_global(&mut f.store,"global/fs_realm").unwrap().ty(&f.store);
        let realm_id=f.store.gc_heap_type_id(realm_type.content().as_ref().unwrap().heap_type()).unwrap();
        let map_type=runtime.get_global(&mut f.store,"global/fs_templates").unwrap().ty(&f.store);
        let map_id=f.store.gc_heap_type_id(map_type.content().as_ref().unwrap().heap_type()).unwrap();
        for templates in [false,true,true,true] {
            {
                let mut scope=RootScope::new(&mut f.store);
                let child=crate::embedding::create_realm(&mut scope,runtime,222).unwrap();
                let mut object=[Val::null_any_ref()];
                runtime.get_func(&mut scope,"func/get_property_value_str").unwrap().call(&mut scope,&[Val::AnyRef(child),key],&mut object).unwrap();
                let mut previous=[Val::null_any_ref()];
                runtime.get_func(&mut scope,"func/fs_realm_enter_probe").unwrap().call(&mut scope,&object,&mut previous).unwrap();
                if templates {
                    // A local tag avoids the independent native global-property read
                    // cache: this oracle isolates template-map ownership.
                    let source="(function(tag){function site(){return tag`collected`}for(var i=0;i<10;i++)site()})(function(s){return s});";
                    let entry=if let Ok(threshold)=std::env::var("OFFSCRIPT_TIER_THRESHOLD") {
                        let threshold=if threshold=="inf"{u32::MAX}else{threshold.parse().unwrap()};
                        let policy=crate::lazy::LazyOptions{tier_threshold:Some(threshold),batch_bytes:1,..Default::default()};
                        let unit=crate::dynamic::compile_lazy_script_unit(&mut scope,source,0,&policy).unwrap();
                        let module=crate::units::quick_module(crate::units::testing::engine(),&unit.unit.wasm).unwrap();
                        crate::dynamic::link_lazy_script_unit(&mut scope,&unit,&module).unwrap()
                    }else {
                        let unit=crate::dynamic::compile_script_unit(&mut scope,source).unwrap();
                        let module=crate::units::quick_module(crate::units::testing::engine(),&unit.wasm).unwrap();
                        crate::dynamic::link_script_unit(&mut scope,&unit,&module).unwrap()
                    };
                    entry.call(&mut scope,&[],&mut[Val::null_any_ref()]).unwrap();
                    let value=runtime.get_global(&mut scope,"global/fs_templates").unwrap().get(&mut scope);
                    assert!(value.unwrap_anyref().is_some(),"realm evaluated its template map");
                }
                runtime.get_func(&mut scope,"func/fs_realm_restore").unwrap().call(&mut scope,&previous,&mut[]).unwrap();
            }
            f.store.gc(None).unwrap();
            let rows=f.store.gc_heap_object_statistics().unwrap();
            let count=|id|rows.iter().find(|row|row.0==id).map_or(0,|row|row.1);
            assert_eq!(count(realm_id),1,"only the current parent Realm survives, templates={templates}");
            assert_eq!(count(map_id),0,"dead realm's template map must be reclaimed");
        }
    }

    #[test]
    fn realm_template_browser_modules() {
        let mut f=PolicyFixture::new();
        f.script(POLICY_PROBES);
        let source="function moduleTag(s){return s}globalThis.moduleTemplateSite=function(){return moduleTag`module`};globalThis.moduleTemplate=moduleTemplateSite();export const n=0;";
        f.store.data_mut().module_loader=Some(Box::new(move |_,_,_,_|crate::embedding::ModuleAnswer::Ready {
            key:"realm-template-module".into(),url:"https://example.test/template.js".into(),source:source.into(),
        }));
        assert!(matches!(crate::embedding::import_module(&mut f.store,f.runtime,"template").unwrap(),crate::embedding::ModuleEntry::Evaluated));
        let child=f.prepared_child(222);
        let previous=f.enter(child);
        assert!(matches!(crate::embedding::import_module(&mut f.store,f.runtime,"template").unwrap(),crate::embedding::ModuleEntry::Evaluated));
        f.call("func/fs_realm_restore",&[previous]);
        f.expose("other",child);
        f.script("check(moduleTemplate!==other.moduleTemplate,'module sites per realm');check(Object.getPrototypeOf(moduleTemplate)===Array.prototype,'root module prototype');check(Object.getPrototypeOf(other.moduleTemplate)===other.Array.prototype,'child module prototype');check(Object.getPrototypeOf(other.moduleTemplate.raw)===other.Array.prototype,'child module raw prototype');for(var i=0;i<10;i++){check(moduleTemplateSite()===moduleTemplate,'root module identity');check(other.moduleTemplateSite()===other.moduleTemplate,'child module identity')}");
    }

    #[test]
    fn linked_global_records_follow_the_active_realm_and_later_lexicals() {
        use crate::embedding;
        use wasmtime::Val;

        let mut f = PolicyFixture::new();
        // Both instances execute exactly the same portable code. Each realm
        // also gets a closure that can be called while the other is current.
        let source = r#"
            function readShared() { return pageBinding; }
            function writeShared(v) { pageBinding = v; }
            function readStandard() { return parseFloat; }
            function writeStandard(v) { parseFloat = v; }
        "#;
        let snapshot = embedding::snapshot_independent_script_unit(&mut f.store, source).unwrap();
        let unit = embedding::compile_script_snapshot(&snapshot).unwrap();
        // Cover a linker-supplied name and a canonical runtime builtin.
        assert_eq!(crate::global_records::reader_wasm_stats(&unit.wasm).unwrap().0, 1);
        assert_eq!(crate::dynamic::unit_gc_caches(&unit.wasm).unwrap().iter().filter(|(_, reset)| reset.is_none()).count(), 2);
        let module = crate::units::quick_module(crate::units::testing::engine(), &unit.wasm).unwrap();
        let link = |f: &mut PolicyFixture| {
            let entry = embedding::link_script_unit(&mut f.store, &unit, &module).unwrap();
            entry.call(&mut f.store, &[], &mut [Val::null_any_ref()]).unwrap();
        };
        f.script("globalThis.pageBinding = 11; globalThis.parseFloat = 101;");
        link(&mut f);
        f.script(r#"
            if (readShared() !== 11 || readStandard() !== 101) throw Error('parent read');
            writeShared(12);
            writeStandard(102);
        "#);
        let parent = f.global();
        let parent_read = f.get(parent, "readShared");
        f.store.gc(None).unwrap();
        f.script("if (readShared() !== globalThis.pageBinding || readStandard() !== globalThis.parseFloat) throw Error('refill after GC');");
        let child = f.child();
        let probe = f.get(child, "Object");
        let previous = f.call("func/fs_realm_enter_probe", &[probe])[0];
        f.script("globalThis.pageBinding = 21; globalThis.parseFloat = 201;");
        link(&mut f);
        f.expose("parentRead", parent_read);
        f.script(r#"
            if (readShared() !== 21 || readStandard() !== 201 || parentRead() !== 12) throw Error('child read');
            writeShared(22);
            writeStandard(202);
        "#);
        f.script(r#"
            var tdz = 0;
            try { readShared(); } catch (e) { if (e instanceof ReferenceError) tdz++; }
            try { writeShared(90); } catch (e) { if (e instanceof ReferenceError) tdz++; }
            try { readStandard(); } catch (e) { if (e instanceof ReferenceError) tdz++; }
            try { writeStandard(999); } catch (e) { if (e instanceof ReferenceError) tdz++; }
            let pageBinding = 31, parseFloat = 301;
            if (tdz !== 4 || readShared() !== 31 || readStandard() !== 301 || parentRead() !== 12) throw Error('later lexical');
            writeShared(32);
            writeStandard(302);
            if (pageBinding !== 32 || globalThis.pageBinding !== 22) throw Error('page binding');
            if (parseFloat !== 302 || globalThis.parseFloat !== 202) throw Error('standard binding');
        "#);
        f.call("func/fs_realm_restore", &[previous]);
        f.script(r#"
            if (readShared() !== 12 || globalThis.pageBinding !== 12 || readStandard() !== 102)
                throw Error('restored parent');
        "#);
    }

    #[test]
    fn realm_template_browser_reused_unit_data() {
        let mut f=PolicyFixture::new();
        let marker=f.call("page_alloc",&[wasmtime::Val::I32(8)])[0];
        let memory=f.runtime.get_memory(&mut f.store,"memory").unwrap();
        let at=marker.unwrap_i32() as usize;
        memory.write(&mut f.store,at,&[0;8]).unwrap();
        let array=f.call("func/create_array",&[wasmtime::Val::I32(1)])[0];
        f.call("func/fs_template_native_put",&[marker,array]);
        assert!(f.call("func/fs_template_native_get",&[marker])[0].unwrap_anyref().is_some());
        // Linking a new native unit resets its marker even if the allocator
        // reuses exactly the old unit's address. Its Parse Node must be new.
        memory.write(&mut f.store,at,&[0;8]).unwrap();
        assert!(f.call("func/fs_template_native_get",&[marker])[0].unwrap_anyref().is_none());
        let record=memory.data_size(&f.store);
        memory.grow(&mut f.store,1).unwrap();
        let literal_record=|site:u32| [123,site,0,1,0,u32::MAX,0,u32::MAX,0].into_iter().flat_map(u32::to_le_bytes).collect::<Vec<_>>();
        memory.write(&mut f.store,record,&literal_record(456)).unwrap();
        let first=f.call("func/fs_tier0_template_literal",&[wasmtime::Val::I32(record as i32)])[0];
        // Reuse the exact descriptor address with a fresh zero token and a
        // different Parse Node. A pointer-only cache would return first.
        memory.write(&mut f.store,record,&literal_record(457)).unwrap();
        let second=f.call("func/fs_tier0_template_literal",&[wasmtime::Val::I32(record as i32)])[0];
        assert!(!wasmtime::Rooted::ref_eq(&f.store,first.unwrap_anyref().unwrap(),second.unwrap_anyref().unwrap()).unwrap());
    }

    #[test]
    fn realm_template_browser_interrupted_transition() {
        use std::sync::{Arc,atomic::{AtomicUsize,Ordering}};
        let mut f=PolicyFixture::new();
        let attempts=Arc::new(AtomicUsize::new(0));
        let observed=attempts.clone();
        // Fault injection models a fuel/epoch trap in a clearing callback.
        // The actual callbacks are pure guest setters with the same ABI.
        let clear=wasmtime::Func::wrap(&mut f.store,move || -> wasmtime::Result<()> {
            if observed.fetch_add(1,Ordering::SeqCst)==0 {wasmtime::bail!("interrupted template clear");}
            Ok(())
        });
        f.call("func/fs_template_register_cache",&[wasmtime::Val::FuncRef(Some(clear))]);
        let drain=f.runtime.get_typed_func::<(),()>(&mut f.store,"func/fs_template_leave_single_realm").unwrap();
        assert!(drain.call(&mut f.store,()).is_err());
        let head=f.runtime.get_global(&mut f.store,"global/fs_template_first_caches").unwrap();
        assert!(head.get(&mut f.store).unwrap_anyref().is_some(),"unfinished clear must remain registered");
        drain.call(&mut f.store,()).unwrap();
        assert_eq!(attempts.load(Ordering::SeqCst),2);
        assert!(head.get(&mut f.store).unwrap_anyref().is_none());
    }

    const POLICY_PROBES: &str = r#"
        function check(x, message) { if (!x) throw Error(message); }
        function result(f) { try { return f(); } catch(e) { return e.name; } }
        function direct() { var policyLocal=40; return eval('policyLocal+2'); }
        function indirect() { return (0,eval)('40+2'); }
        function makeFunction() { return Function('return 42')(); }
        var GF = (function*(){}).constructor;
        var AF = (async function(){}).constructor;
        var AGF = (async function*(){}).constructor;
        function makeGenerator() { return GF('yield 42')().next().value; }
        function makeAsync() { return typeof AF('return 42'); }
        function makeAsyncGenerator() { return typeof AGF('yield 42'); }
        function newTargetLocal() {}
        newTargetLocal.prototype = null;
        function reenter(callback) {
            var nestedLocal=40,before,after;
            try{before=eval('nestedLocal+2')}catch(e){before=e.name}
            var inner=callback();
            try{after=eval('nestedLocal+2')}catch(e){after=e.name}
            return [before,inner,after].join('/');
        }
        function nested(other) {
            var nestedLocal=40,before,after;
            try{before=eval('nestedLocal+2')}catch(e){before=e.name}
            var inside=other.reenter(function(){var callbackLocal=40;try{return eval('callbackLocal+2')}catch(e){return e.name}});
            try{after=eval('nestedLocal+2')}catch(e){after=e.name}
            return [before,inside,after].join('/');
        }
        function throwCrossRealm(){throw 1}
        function* suspended() { var bodyLocal=42;try {yield eval('bodyLocal')}catch(e){yield e.name}try{yield eval('bodyLocal')}catch(e){yield e.name} }
        function* abrupt() {var bodyLocal=42;try{yield 1}finally{try{globalThis.finalPolicy=eval('bodyLocal')}catch(e){globalThis.finalPolicy=e.name}}}
        async function suspendedAsync() {
            var bodyLocal=42,before,after;
            try{before=eval('bodyLocal')}catch(e){before=e.name}
            var resumed = await 42;
            check(resumed===42,'await value across realms');
            try{after=eval('bodyLocal')}catch(e){after=e.name}
            globalThis.asyncPolicy=before+'/'+after;
        }
        async function* suspendedAsyncGenerator() {var bodyLocal=42;try{yield eval('bodyLocal')}catch(e){yield e.name}await 0;try{yield eval('bodyLocal')}catch(e){yield e.name}}
        function reaction(){var jobLocal=42;try{globalThis.jobPolicy=eval('jobLocal')}catch(e){globalThis.jobPolicy=e.name}}
        function microtask(){var jobLocal=42;try{globalThis.microPolicy=eval('jobLocal')}catch(e){globalThis.microPolicy=e.name}}
        function thenableJob(){return {then:function(resolve){var jobLocal=42;try{globalThis.thenablePolicy=eval('jobLocal')}catch(e){globalThis.thenablePolicy=e.name}resolve(1)}}}
        function makeOps(other, expected, foreignExpected) {
            function checkResult(f, want, label) { check(result(f) === want, label + ':' + result(f)); }
            // Callee realm, even when the caller uses another realm's call/apply.
            var funcs = [direct, indirect, makeFunction, makeGenerator, makeAsync, makeAsyncGenerator,
                         globalThis.cachedPolicyDirect || direct, globalThis.cachedPolicyIndirect || indirect];
            for(var k=0;k<funcs.length;k++) {
                var want = expected === 42 && k>=4 && k<=5 ? 'function' : expected;
                checkResult(funcs[k], want, 'ordinary '+k);
                checkResult(funcs[k].bind(null), want, 'bound '+k);
                checkResult(new Proxy(funcs[k], {}), want, 'proxy target '+k);
                checkResult(function(){ return other.Function.prototype.call.call(funcs[k], null); }, want, 'foreign call '+k);
            }
            checkResult(function(){return other.eval('40+2')}, foreignExpected, 'foreign eval');
            checkResult(function(){var eval=other.eval;return eval('40+2')},foreignExpected,'foreign syntactic binding');
            var setter={};Object.defineProperty(setter,'x',{set:function(){var setterLocal=40;try{this.observed=eval('setterLocal+2')}catch(e){this.observed=e.name}}});
            other.Reflect.set(setter,'x',1);check(setter.observed===expected,'setter');
            var constructors=[other.Function, other.GF, other.AF, other.AGF];
            for(var c=0;c<constructors.length;c++) {
                checkResult(function(){return typeof Reflect.construct(constructors[c], ['return 42'],newTargetLocal)},
                            foreignExpected===42 ? 'function' : foreignExpected, 'foreign constructor '+c);
                checkResult(function(){return typeof constructors[c].bind(null)('return 42')},
                            foreignExpected===42 ? 'function' : foreignExpected,'bound constructor '+c);
                checkResult(function(){return typeof new (new Proxy(constructors[c],{}))('return 42')},
                            foreignExpected===42 ? 'function' : foreignExpected,'proxy constructor '+c);
            }
            var getter={}; Object.defineProperty(getter,'x',{get:direct});
            checkResult(function(){return other.Reflect.get(getter,'x')},expected,'getter');
            var proxy=new Proxy(function(){return 0},{apply:direct});
            checkResult(function(){return other.Reflect.apply(proxy,null,[])},expected,'proxy trap');
            var mapped=other.Array.prototype.map.call([1],function(){var mapLocal=40;try{return eval('mapLocal+2')}catch(e){return e.name}});
            check(mapped[0]===expected,'builtin callback');
            var restoreLocal=40,restored;
            try{other.throwCrossRealm()}catch(e){}
            try{restored=eval('restoreLocal+2')}catch(e){restored=e.name}
            check(restored===expected,'exception restores caller realm');
            // The next method's realm is different from the suspended body.
            var gen=suspended(), next=Object.getPrototypeOf(other.suspended()).next;
            check(next.call(gen).value===expected,'generator first resume');
            check(next.call(gen).value===expected,'generator second resume');
            var end=abrupt(); next.call(end); other.Object.getPrototypeOf(end).return.call(end);
            check(finalPolicy===expected,'generator return/finally');
            var thrown=abrupt(); next.call(thrown); try { other.Object.getPrototypeOf(thrown).throw.call(thrown,1); } catch(e) {}
            check(finalPolicy===expected,'generator throw/finally');
            suspendedAsync();
            other.Promise.resolve().then(reaction);
            other.Promise.resolve(thenableJob());
            other.queueMicrotask(microtask);
            var agen=suspendedAsyncGenerator();
            var anext=Object.getPrototypeOf(other.suspendedAsyncGenerator()).next;
            globalThis.agPolicy='';
            anext.call(agen).then(function(r){check(r.value===expected,'async generator first');globalThis.agPolicy+='a'});
            anext.call(agen).then(function(r){check(r.value===expected,'async generator second');globalThis.agPolicy+='b'});
            return 42;
        }
    "#;

    impl PolicyFixture {
        fn enter(&mut self, global: wasmtime::Val) -> wasmtime::Val {
            let probe = self.get(global, "direct");
            self.call("func/fs_realm_enter_probe", &[probe])[0]
        }
        fn gate(&mut self, allowed: bool) {
            self.call("page_set_eval_allowed", &[wasmtime::Val::I32(allowed as i32)]);
        }
        fn prepared_child(&mut self, id: u64) -> wasmtime::Val {
            let child = wasmtime::Val::AnyRef(crate::embedding::create_realm(&mut self.store, self.runtime, id).unwrap());
            let probe = self.get(child, "Object");
            let previous = self.call("func/fs_realm_enter_probe", &[probe])[0];
            assert_eq!(crate::embedding::current_realm_id(&mut self.store, self.runtime).unwrap(), id);
            self.call("func/bp_install", &[]);
            self.script("__offscriptTTInstall(function(x){return x}, function(x){return x});");
            self.script(POLICY_PROBES);
            self.call("func/fs_realm_restore", &[previous]);
            child
        }
    }

    #[test]
    fn page_entry_unoptimized_callback_arguments() {
        let mut f = PolicyFixture::with_options(crate::JavascriptOptions::UNOPTIMIZED);
        let entry = crate::embedding::PageEntry::new(&mut f.store, f.runtime).unwrap();
        f.script("var calls=''; function listener(arg){calls+=arguments.length; if(arg!==undefined) throw Error('argument'); return 17}");
        let global = f.global();
        let listener = *f.get(global, "listener").unwrap_anyref().unwrap();
        assert_eq!(entry.call_i32(&mut f.store, listener).unwrap(), 17);
        entry.call(&mut f.store, listener, None, Some(None)).unwrap();
        entry.listeners(&mut f.store, &[listener, listener]).unwrap()
            .dispatch(&mut f.store, None, Some(None)).unwrap();
        f.script("if(calls!=='0111') throw Error('listener arguments')");
    }

    /// The host reads the runtime's queues to skip an empty checkpoint. It
    /// must recognize the real runtime, not only a fixture with its layout.
    #[test]
    fn page_checkpoint_recognizes_the_idle_runtime() {
        let mut f = PolicyFixture::new();
        let entry = crate::embedding::PageEntry::new(&mut f.store, f.runtime).unwrap();
        let idle = wasmtime::offscript::PageIdle::new(&mut f.store, f.runtime).expect("runtime layout");
        entry.drain_jobs(&mut f.store).unwrap();
        assert!(idle.is_idle(&mut f.store), "an empty queue must not enter Wasm");
        f.script("globalThis.ran = 0; (async () => { await 0; ran++; await 0; ran++; })();");
        assert!(!idle.is_idle(&mut f.store), "the first job is outside the ring");
        entry.drain_jobs(&mut f.store).unwrap();
        f.script("if (ran !== 2) throw Error('jobs');");
        assert!(idle.is_idle(&mut f.store), "a drained queue must not enter Wasm");
    }

    #[test]
    fn page_checkpoint_observes_epoch_and_fuel() {
        // The same empty producer state must actually enter Wasm when
        // entry itself can cause an interruption.
        let wat = r#"(module
            (type $q (array (mut anyref)))
            (global (export "global/thenables") (ref $q) i32.const 5 array.new_default $q)
            (global (export "global/fs_jobs_count") (export "global/fs_jobs_head")
                (export "global/fs_finalization_poll") (export "global/fs_atomics_waiters")
                (export "global/fs_weak_kept") (export "page_idle_abort")
                (export "page_idle_task") (export "page_idle_rejections")
                (export "page_idle_fetch") (export "global/fs_jobs_mask") i32 (i32.const 0))
            (func (export "func/fs_realm_enter_probe") (param anyref) (result anyref) ref.null any)
            (func (export "page_restore_realm") (param anyref))
            (func (export "page_call_listener") (param anyref anyref anyref i32) (result anyref) ref.null any)
            (func (export "page_call_i32") (param anyref) (result i32) i32.const 0)
            (func (export "page_notify") (param anyref))
            (func (export "page_listener_list") (param i32) (result anyref) ref.null any)
            (func (export "page_listener_set") (param anyref i32 anyref))
            (func (export "page_dispatch_listeners") (param anyref anyref anyref i32))
            (global $kept (mut (ref null $q)) ref.null $q)
            (func (export "page_drain_jobs") (local $again i32)
                ;; The real one checks the deadline as well when its loop
                ;; repeats.
                (loop $twice (br_if $twice (local.tee $again (i32.eqz (local.get $again)))))
                i32.const 5 array.new_default $q global.set $kept))"#;
        for (epoch, fuel) in [(false, false), (true, false), (false, true)] {
            let mut config = crate::runtime_config();
            config.epoch_interruption(epoch).consume_fuel(fuel);
            let engine = wasmtime::Engine::new(&config).unwrap();
            let module = wasmtime::Module::new(&engine, wat).unwrap();
            let mut store = wasmtime::Store::new(&engine, ());
            store.set_epoch_deadline(1);
            if fuel { store.set_fuel(200).unwrap(); }
            let instance = wasmtime::Instance::new(&mut store, &module, &[]).unwrap();
            let entry = crate::embedding::PageEntry::new(&mut store, instance).unwrap();
            if !epoch && !fuel {
                assert!(wasmtime::offscript::PageIdle::new(&mut store, instance)
                    .unwrap().is_idle(&mut store));
                entry.drain_jobs(&mut store).unwrap();
                continue;
            }
            if epoch { engine.increment_epoch(); }
            if fuel { store.set_fuel(0).unwrap(); }
            let error = entry.drain_jobs(&mut store).unwrap_err();
            let trap = if epoch { wasmtime::Trap::Interrupt } else { wasmtime::Trap::OutOfFuel };
            assert_eq!(error.downcast_ref::<wasmtime::Trap>(), Some(&trap));
        }
    }

    // Expire the deadline *after* the Wasm entry check and immediately before
    // call_ref. Inspect the host leaf's result before running any Wasm copy.
    #[cfg(target_arch = "x86_64")]
    #[test]
    fn page_epoch_expires_at_bank_transfer() {
        use wasmtime::{Collector, Trap, UpdateDeadline};
        let wat = r#"(module
          (type $bank (struct (field (mut i64)) (field (mut i32)) (field (mut i32))))
          (type $hook (func (param (ref $bank) (ref $bank)) (result i32)))
          (import "host" "tick" (func $tick))
          (global $hook (export "page_bank_transfer") (mut (ref null $hook)) ref.null $hook)
          (global $g (export "bank/0w") (mut i64) i64.const 77)
          (global $left (ref $bank) struct.new_default $bank)
          (global $right (ref $bank) i64.const 42 i32.const 0 i32.const 0 struct.new $bank)
          (global $hit (export "hit") (mut i32) i32.const -1)
          (func $copy (local $again i32)
            ;; Checks the deadline when it repeats.
            loop $twice local.get $again i32.eqz local.tee $again br_if $twice end
            global.get $left global.get $g struct.set $bank 0
            global.get $right struct.get $bank 0 global.set $g)
          (func (export "run") (param i32)
            local.get 0 if call $tick end
            global.get $left global.get $right global.get $hook call_ref $hook global.set $hit
            global.get $hit i32.eqz if call $copy end))"#;
        for collector in [
            Collector::Copying,
            Collector::MarkCompact,
            Collector::Generational,
        ] {
            let mut config = crate::runtime_config();
            config
                .collector(collector)
                .epoch_interruption(true)
                .compiler_inlining(wasmtime::Inlining::No);
            let engine = wasmtime::Engine::new(&config).unwrap();
            let module = wasmtime::Module::new(&engine, wat).unwrap();
            for reject in [true, false] {
                let mut store = wasmtime::Store::new(&engine, 0usize);
                store.set_epoch_deadline(1);
                store.epoch_deadline_callback(move |mut ctx| {
                    *ctx.data_mut() += 1;
                    if reject {
                        return Err(Trap::Interrupt.into());
                    }
                    Ok(UpdateDeadline::Continue(1))
                });
                let clock = engine.clone();
                let tick = wasmtime::Func::wrap(&mut store, move || clock.increment_epoch());
                let instance =
                    wasmtime::Instance::new(&mut store, &module, &[tick.into()]).unwrap();
                wasmtime::offscript::prepare_realm_transfers(&mut store, instance).unwrap();
                let hit = instance.get_global(&mut store, "hit").unwrap();
                let g = instance.get_global(&mut store, "bank/0w").unwrap();
                let run = instance
                    .get_typed_func::<i32, ()>(&mut store, "run")
                    .unwrap();
                let result = run.call(&mut store, 1);
                assert_eq!(hit.get(&mut store).unwrap_i32(), 0);
                assert_eq!(*store.data(), 1);
                if reject {
                    assert_eq!(
                        result.unwrap_err().downcast_ref::<Trap>(),
                        Some(&Trap::Interrupt)
                    );
                    assert_eq!(g.get(&mut store).unwrap_i64(), 77);
                } else {
                    result.unwrap();
                    assert_eq!(g.get(&mut store).unwrap_i64(), 42);
                }
                store.gc(None).unwrap();
                store.set_epoch_deadline(1);
                run.call(&mut store, 0).unwrap();
                assert_eq!(hit.get(&mut store).unwrap_i32(), 1);
                assert_eq!(g.get(&mut store).unwrap_i64(), 42);
            }
        }
    }

    // Compare the complete live bank against an exchange through the portable
    // save/load functions, including reference identity after a moving GC.
    fn check_page_bank(
        f: &mut PolicyFixture,
        entry: &crate::embedding::PageEntry,
        other: wasmtime::Rooted<wasmtime::AnyRef>,
        hook: wasmtime::Global,
        installed: wasmtime::Val,
        lanes: &[wasmtime::Global],
    ) {
        use wasmtime::{AsContextMut, RootScope, Rooted, Store, Val};
        let mut scope = RootScope::new(&mut f.store);
        let snapshot = |s: &mut RootScope<&mut Store<crate::host::Host>>| {
            lanes.iter().map(|g| g.get(&mut *s)).collect::<Vec<_>>()
        };
        let equal = |s: &RootScope<&mut Store<crate::host::Host>>, a: &[Val], b: &[Val]| {
            for (i, (a, b)) in a.iter().zip(b).enumerate() {
                let matches = match (a, b) {
                    (Val::I32(a), Val::I32(b)) => a == b,
                    (Val::I64(a), Val::I64(b)) => a == b,
                    (Val::AnyRef(None), Val::AnyRef(None)) => true,
                    (Val::AnyRef(Some(a)), Val::AnyRef(Some(b))) => {
                        Rooted::ref_eq(s, a, b).unwrap()
                    }
                    _ => false,
                };
                assert!(matches, "bank lane {i}");
            }
        };
        let active = snapshot(&mut scope);
        hook.set(&mut scope, installed).unwrap();
        let token = entry.enter_realm(&mut scope, other).unwrap();
        let switched = snapshot(&mut scope);
        scope.as_context_mut().gc(None).unwrap();
        entry.restore_realm(&mut scope, token).unwrap();
        let restored = snapshot(&mut scope);
        equal(&scope, &restored, &active);
        hook.set(&mut scope, Val::FuncRef(None)).unwrap();
        let token = entry.enter_realm(&mut scope, other).unwrap();
        let portable = snapshot(&mut scope);
        equal(&scope, &switched, &portable);
        entry.restore_realm(&mut scope, token).unwrap();
        let restored = snapshot(&mut scope);
        equal(&scope, &restored, &active);
    }

    #[test]
    fn page_epoch_deadlines_and_banks() {
        use crate::embedding::PageEntry;
        use std::sync::{
            Arc,
            atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst},
        };
        use wasmtime::{Collector, Func, Trap, UpdateDeadline, Val};

        let wasm = crate::units::on_compiler_thread(|| {
            Ok(
                crate::units::runtime(crate::units::Variant::Browser, Default::default())?
                    .wasm
                    .clone(),
            )
        })
        .unwrap();
        for collector in [
            Collector::Copying,
            Collector::MarkCompact,
            Collector::Generational,
        ] {
            let mut config = crate::runtime_config();
            config.collector(collector).epoch_interruption(true);
            let engine = wasmtime::Engine::new(&config).unwrap();
            let module = wasmtime::Module::new(&engine, &wasm).unwrap();
            let tick = Arc::new(AtomicBool::new(false));
            let clock = engine.clone();
            let armed = tick.clone();
            let mut f = PolicyFixture::with_module(Default::default(), &module, |linker| {
                linker.allow_shadowing(true);
                linker
                    .func_wrap(
                        "bowser_page_io_v1",
                        "call",
                        move |_: i32, _: i32, _: i32, _: i32| {
                            if armed.swap(false, SeqCst) {
                                clock.increment_epoch();
                            }
                            0i32
                        },
                    )
                    .unwrap();
            });
            let calls = Arc::new(AtomicUsize::new(0));
            let trap = Arc::new(AtomicBool::new(false));
            let (seen, reject) = (calls.clone(), trap.clone());
            f.store.epoch_deadline_callback(move |_| {
                seen.fetch_add(1, SeqCst);
                if reject.load(SeqCst) {
                    return Err(Trap::Interrupt.into());
                }
                Ok(UpdateDeadline::Continue(1))
            });
            // Preparation contains no guest execution, even if already due.
            f.store.set_epoch_deadline(0);
            let entry = PageEntry::new(&mut f.store, f.runtime).unwrap();
            assert_eq!(calls.load(SeqCst), 0);
            entry.drain_jobs(&mut f.store).unwrap();
            assert_eq!(calls.load(SeqCst), 1);
            // A second PageEntry for this instance is pure host preparation
            // too. Race its resolution with a tick, then consume the deadline
            // at the first guest checkpoint. Neither operation owns the clock.
            for reject in [false, true] {
                f.store.set_epoch_deadline(1);
                trap.store(reject, SeqCst);
                calls.store(0, SeqCst);
                let (started, waiting) = std::sync::mpsc::sync_channel(0);
                let prepared = std::thread::scope(|scope| {
                    let clock = &engine;
                    scope.spawn(move || {
                        waiting.recv().unwrap();
                        clock.increment_epoch();
                    });
                    started.send(()).unwrap();
                    PageEntry::new(&mut f.store, f.runtime).unwrap()
                });
                assert_eq!(calls.load(SeqCst), 0);
                let result = prepared.drain_jobs(&mut f.store);
                if reject {
                    assert_eq!(result.unwrap_err().downcast_ref::<Trap>(), Some(&Trap::Interrupt));
                } else {
                    result.unwrap();
                }
                assert_eq!(calls.load(SeqCst), 1);
            }
            f.store.set_epoch_deadline(1);
            // Race an external engine clock against consecutive bounded idle
            // decisions. The tick can land on either side of a decision. The
            // first crossing that sees the due deadline must deliver the trap.
            trap.store(true, SeqCst);
            calls.store(0, SeqCst);
            let ticked = AtomicBool::new(false);
            let (entered, start) = std::sync::mpsc::sync_channel(0);
            std::thread::scope(|scope| {
                let (clock, ticked) = (&engine, &ticked);
                scope.spawn(move || {
                    start.recv().unwrap();
                    clock.increment_epoch();
                    ticked.store(true, SeqCst);
                });
                entered.send(()).unwrap();
                loop {
                    let already_due = ticked.load(SeqCst);
                    if let Err(e) = entry.drain_jobs(&mut f.store) {
                        assert_eq!(e.downcast_ref::<Trap>(), Some(&Trap::Interrupt));
                        break;
                    }
                    assert!(!already_due, "idle entry skipped an expired deadline");
                    std::thread::yield_now();
                }
            });
            assert_eq!(calls.load(SeqCst), 1);
            f.store.set_epoch_deadline(1);
            trap.store(false, SeqCst);
            let hook = f
                .runtime
                .get_global(&mut f.store, "page_bank_transfer")
                .unwrap();
            let installed = hook.get(&mut f.store);
            assert_eq!(
                installed.unwrap_funcref().is_some(),
                cfg!(target_arch = "x86_64")
            );
            let lanes: Vec<_> = f
                .runtime
                .exports(&mut f.store)
                .filter(|e| e.name().starts_with("bank/"))
                .map(|e| e.into_global().unwrap())
                .collect();
            assert!(!lanes.is_empty());
            let source =
                "function epochListener(){__offscriptIo('tick');for(let i=0;i<3;i++){}return 7}";
            f.script(source);
            let parent = f.global();
            let local = *f.get(parent, "epochListener").unwrap_anyref().unwrap();
            let child =
                Val::AnyRef(crate::embedding::create_realm(&mut f.store, f.runtime, 73).unwrap());
            let object = *f.get(child, "Object").unwrap_anyref().unwrap();
            let parent_token = entry.enter_realm(&mut f.store, object).unwrap();
            f.call("func/bp_install", &[]);
            f.script("__offscriptTTInstall(function(x){return x},function(x){return x});");
            f.script(source);
            let foreign = *f.get(child, "epochListener").unwrap_anyref().unwrap();
            entry.restore_realm(&mut f.store, parent_token).unwrap();
            let list = entry.listeners(&mut f.store, &[foreign; 100]).unwrap();
            let drain: Func = f.runtime.get_func(&mut f.store, "page_drain_jobs").unwrap();
            let mut expected = Vec::new();
            for fast in [false, true] {
                let mut outcomes = Vec::new();
                for row in ["local", "child", "dispatch", "idle", "job"] {
                    for when in ["before", "inside", "after"] {
                        // An idle leaf has no callback, loop or interruptible midpoint.
                        if row == "idle" && when == "inside" {
                            continue;
                        }
                        for reject in [false, true] {
                            hook.set(
                                &mut f.store,
                                if fast { installed } else { Val::FuncRef(None) },
                            )
                            .unwrap();
                            f.store.set_epoch_deadline(1);
                            if row == "job" {
                                f.script("queueMicrotask(epochListener);");
                            }
                            tick.store(when == "inside", SeqCst);
                            trap.store(reject, SeqCst);
                            calls.store(0, SeqCst);
                            if when == "before" {
                                engine.increment_epoch();
                            }
                            let result = match row {
                                "local" | "child" => entry
                                    .call_i32(
                                        &mut f.store,
                                        if row == "local" { local } else { foreign },
                                    )
                                    .map(|i| assert_eq!(i, 7)),
                                "dispatch" => list.dispatch(&mut f.store, None, None),
                                _ if fast => entry.drain_jobs(&mut f.store),
                                _ => drain.call(&mut f.store, &[], &mut []),
                            };
                            let result = if when == "after" {
                                result.unwrap();
                                assert_eq!(calls.load(SeqCst), 0);
                                engine.increment_epoch();
                                if fast {
                                    entry.drain_jobs(&mut f.store)
                                } else {
                                    drain.call(&mut f.store, &[], &mut [])
                                }
                            } else {
                                result
                            };
                            assert_eq!(calls.load(SeqCst), 1, "{collector:?} {fast} {row} {when}");
                            if reject {
                                assert_eq!(
                                    result.unwrap_err().downcast_ref::<Trap>(),
                                    Some(&Trap::Interrupt)
                                );
                            } else {
                                result.unwrap();
                            }
                            tick.store(false, SeqCst);
                            trap.store(false, SeqCst);
                            let active =
                                crate::embedding::current_realm_id(&mut f.store, f.runtime)
                                    .unwrap();
                            outcomes.push(active);
                            // A Wasmtime trap aborts the guest activation, including
                            // its guest cleanup. Rearm before explicit host recovery.
                            f.store.set_epoch_deadline(1);
                            check_page_bank(
                                &mut f,
                                &entry,
                                if active == 0 { foreign } else { local },
                                hook,
                                installed,
                                &lanes,
                            );
                            entry.restore_realm(&mut f.store, parent_token).unwrap();
                            // An entry trap leaves the queued job pending.
                            entry.drain_jobs(&mut f.store).unwrap();
                        }
                    }
                }
                if fast {
                    assert_eq!(outcomes, expected);
                } else {
                    expected = outcomes;
                }
            }
        }
    }

    #[test]
    fn page_entry_callbacks_realms_roots_and_checkpoints() {
        use crate::embedding::PageEntry;
        use std::sync::{Arc, OnceLock};
        use wasmtime::{AnyRef, Caller, OwnedRooted, Rooted};
        let nested: Arc<OnceLock<(Arc<PageEntry>, OwnedRooted<AnyRef>)>> = Default::default();
        let handle = nested.clone();
        let mut f = PolicyFixture::with_imports(Default::default(), |linker| {
            linker.allow_shadowing(true);
            linker
                .func_wrap(
                    "bowser_page_io_v1",
                    "call",
                    move |mut caller: Caller<'_, crate::host::Host>,
                          _: i32,
                          _: i32,
                          _: i32,
                          _: i32|
                          -> wasmtime::Result<i32> {
                        let (entry, function) = handle.get().unwrap();
                        let mut scope = wasmtime::RootScope::new(&mut caller);
                        let rooted = function.to_rooted(&mut scope);
                        entry.notify(&mut scope, rooted)?;
                        Ok(0)
                    },
                )
                .unwrap();
        });
        let entry = Arc::new(PageEntry::new(&mut f.store, f.runtime).unwrap());
        f.script("var calls=0, hooks=0, jobs=0; function __offscriptJobs(){hooks++;__fsDrain()} function parentCall(){calls++; JAWSM.collectGarbage()}");
        let parent = f.global();
        let call = *f.get(parent, "parentCall").unwrap_anyref().unwrap();
        nested
            .set((entry.clone(), call.to_owned_rooted(&mut f.store).unwrap()))
            .ok()
            .unwrap();
        let child = f.prepared_child(71);
        let previous = f.enter(child);
        f.script("var marker={}, visits=0; function visit(x){'use strict'; if(arguments.length!==1 || x!==undefined || this!==marker) throw Error('arguments'); visits++; __offscriptIo('nested'); return this} function fail(){throw marker}");
        let get = |f: &mut PolicyFixture, name| *f.get(child, name).unwrap_anyref().unwrap();
        let visit = get(&mut f, "visit");
        let fail = get(&mut f, "fail");
        let marker = get(&mut f, "marker");
        f.call("func/fs_realm_restore", &[previous]);
        let value = entry
            .call(&mut f.store, visit, Some(marker), Some(None))
            .unwrap()
            .unwrap();
        assert!(Rooted::ref_eq(&f.store, &value, &marker).unwrap());
        let list = entry
            .listeners(&mut f.store, &[visit, fail, visit])
            .unwrap();
        f.store.gc(None).unwrap();
        assert!(
            list.dispatch(&mut f.store, Some(marker), Some(None))
                .is_err()
        );
        let exception = f.store.take_pending_exception().unwrap();
        let reason = *exception
            .field(&mut f.store, 0)
            .unwrap()
            .unwrap_anyref()
            .unwrap();
        assert!(Rooted::ref_eq(&f.store, &reason, &marker).unwrap());
        assert_eq!(
            crate::embedding::current_realm_id(&mut f.store, f.runtime).unwrap(),
            0
        );
        f.expose("childHostEntry", child);
        f.script("if(calls!==2 || childHostEntry.visits!==2) throw Error('dispatch order'); Promise.resolve().then(function(){jobs++})");
        entry.drain_jobs(&mut f.store).unwrap();
        entry.drain_jobs(&mut f.store).unwrap();
        f.script("if(jobs!==1 || hooks!==0) throw Error('engine checkpoint')");
        assert_eq!(f.call("page_jobs", &[])[0].unwrap_i32(), 0);
        f.script("if(hooks!==1) throw Error('host checkpoint')");
        f.call("offscript.microtask_budget", &[wasmtime::Val::I32(1)]);
        f.script("queueMicrotask(function(){jobs++}); queueMicrotask(function(){jobs++})");
        assert!(entry.drain_jobs(&mut f.store).is_err());
        assert!(f.store.take_pending_exception().is_some());
        entry.drain_jobs(&mut f.store).unwrap();
        f.script("if(jobs!==3) throw Error('budget lost pending job'); function recurse(n){return n ? 1+recurse(n-1) : 1} function deep(){return recurse(10)}");
        let deep = *f.get(parent, "deep").unwrap_anyref().unwrap();
        f.call("offscript.max_call_depth", &[wasmtime::Val::I32(4)]);
        assert!(entry.call_i32(&mut f.store, deep).is_err());
        assert!(f.store.take_pending_exception().is_some());
        f.call("offscript.max_call_depth", &[wasmtime::Val::I32(1000)]);
        assert_eq!(entry.call_i32(&mut f.store, deep).unwrap(), 11);
    }

    #[test]
    fn realm_policy_browser_calls_jobs_and_inheritance() {
        use std::sync::{Arc, Mutex};
        let mut f = PolicyFixture::new();
        crate::embedding::set_realm_id(&mut f.store, f.runtime, u64::MAX).unwrap();
        f.script(POLICY_PROBES);
        let parent = f.global();
        let child = f.prepared_child(222);
        f.expose("other", child);
        let cached = r#"globalThis.cachedPolicyDirect=Function('var cacheLocal=40;return eval("cacheLocal+2")');globalThis.cachedPolicyIndirect=Function('return (0,eval)("40+2")');"#;
        f.script(cached);
        let previous = f.enter(child);
        f.expose("other", parent);
        // Identical source reuses code, but each Function has its own realm.
        f.script(cached);
        f.call("func/fs_realm_restore", &[previous]);
        let log = Arc::new(Mutex::new(Vec::new()));
        let seen = log.clone();
        let denied = Arc::new(std::sync::atomic::AtomicU64::new(222));
        let denied_hook = denied.clone();
        f.store.data_mut().compilation_policy = Some(Box::new(move |realm, kind| {
            seen.lock().unwrap().push((realm,kind));
            realm != denied_hook.load(std::sync::atomic::Ordering::Relaxed)
        }));
        // Each operation crosses in both directions, repeatedly, including
        // warmed source caches and promoted native callers at threshold 2.
        for parent_allowed in [false,true] {
            denied.store(if parent_allowed {222} else {u64::MAX}, std::sync::atomic::Ordering::Relaxed);
            f.gate(parent_allowed);
            let previous = f.enter(child);
            f.gate(!parent_allowed);
            f.call("func/fs_realm_restore", &[previous]);
            let (a,b)=if parent_allowed {("42","'EvalError'")} else {("'EvalError'","42")};
            for _ in 0..4 {
                f.script(&format!("makeOps(other,{a},{b}); other.makeOps(globalThis,{b},{a}); check(nested(other)===[{a},{b},{a},{b},{a}].join('/'),'nested returns'); __fsDrain(); check(asyncPolicy===[{a},{a}].join('/'),'async resume'); check(other.asyncPolicy===[{b},{b}].join('/'),'foreign async resume'); check(jobPolicy==={a} && other.jobPolicy==={b},'reaction jobs'); check(thenablePolicy==={a} && other.thenablePolicy==={b},'thenable jobs'); check(agPolicy==='ab' && other.agPolicy==='ab','async generator jobs');check(microPolicy==={a} && other.microPolicy==={b},'microtask jobs');"));
            }
        }
        let entries=log.lock().unwrap();
        for id in [u64::MAX,222] {
            for kind in [crate::units::DynamicKind::DirectEval,crate::units::DynamicKind::Eval,crate::units::DynamicKind::Function,crate::units::DynamicKind::Generator,crate::units::DynamicKind::AsyncFunction,crate::units::DynamicKind::AsyncGenerator] {
                assert!(entries.contains(&(id,Some(kind))),"missing host identity {id} {kind:?}");
            }
        }
        drop(entries);
        // The creator's value is snapshotted, and the identity is supplied
        // before creation runs its preludes. Script-created keys inherit.
        f.gate(false);
        let inherited = f.prepared_child(333);
        let previous=f.enter(inherited);
        f.script("check(result(direct)==='EvalError','initial inherited denial');");
        assert_eq!(crate::embedding::current_realm_id(&mut f.store,f.runtime).unwrap(),333);
        let script_child=f.child();
        let probe=f.get(script_child,"Object");
        let back=f.call("func/fs_realm_enter_probe",&[probe])[0];
        assert_eq!(crate::embedding::current_realm_id(&mut f.store,f.runtime).unwrap(),333);
        f.call("func/fs_realm_restore",&[back]);
        f.call("func/fs_realm_restore",&[previous]);
        f.gate(true);
        let previous=f.enter(inherited);
        f.script("check(result(direct)==='EvalError','independent inherited denial');");
        f.call("func/fs_realm_restore",&[previous]);
        let allowed=f.prepared_child(444);
        let previous=f.enter(allowed);
        f.script("check(direct()===42,'initial inherited allow');");
        f.call("func/fs_realm_restore",&[previous]);
        let totals=f.store.data_mut().embedded.take_lazy_totals();
        if let Ok(threshold)=std::env::var("OFFSCRIPT_TIER_THRESHOLD") {
            assert!(totals.bytecode_requests>0,"interpreter path was not exercised: {totals:?}");
            if threshold=="2" { assert!(totals.heat_promotions>0,"native tier-up was not exercised: {totals:?}"); }
            if threshold=="inf" { assert_eq!(totals.heat_promotions,0); }
        }
    }


    #[test]
    fn realm_policy_browser_host_gates_cache_hits() {
        use std::sync::{Arc, Mutex, atomic::{AtomicU64, Ordering}};
        let mut f=PolicyFixture::new();
        crate::embedding::set_realm_id(&mut f.store,f.runtime,111).unwrap();
        f.script(POLICY_PROBES);
        let child=f.prepared_child(222);
        f.expose("other",child);
        let denied=Arc::new(AtomicU64::new(0));
        let seen=Arc::new(Mutex::new(Vec::new()));
        let (deny,log)=(denied.clone(),seen.clone());
        f.store.data_mut().compilation_policy=Some(Box::new(move |id,kind| {
            log.lock().unwrap().push((id,kind)); id!=deny.load(Ordering::Relaxed)
        }));
        // Warm each cache under allow, then deny without changing the source.
        f.script("check(direct()===42 && other.direct()===42,'warm eval'); check(makeFunction()===42 && other.makeFunction()===42,'warm function');");
        for id in [111,222] {
            denied.store(id,Ordering::Relaxed);
            let (a,b)=if id==111 {("'TypeError'","42")} else {("42","'TypeError'")};
            f.script(&format!("for(var i=0;i<5;i++) {{ check(result(direct)==={a},'host direct cache'); check(result(other.direct)==={b},'foreign host direct cache'); check(result(makeFunction)==={a},'host function cache'); check(result(other.makeFunction)==={b},'foreign host function cache'); }}"));
        }
        let entries=seen.lock().unwrap();
        assert!(entries.iter().any(|&(id,kind)| id==111 && kind.is_some()));
        assert!(entries.iter().any(|&(id,kind)| id==222 && kind.is_some()));
    }

    #[test]
    fn realm_policy_browser_wasm_host_identity() {
        use std::sync::{Arc, Mutex, atomic::{AtomicU64, Ordering}};
        let mut observed=std::collections::BTreeSet::new();
        // Both native materialization orders must retain each realm's own
        // intrinsics, and permission must follow the pristine callee's realm.
        for child_first in [false,true] {
            let mut f=PolicyFixture::with_options(crate::JavascriptOptions {web_timers:Some(true),..Default::default()});
            crate::embedding::set_realm_id(&mut f.store,f.runtime,111).unwrap();
            f.script(POLICY_PROBES);
            let child=f.prepared_child(222);
            f.expose("other",child);
            if child_first {
                let previous=f.enter(child);
                f.script("void WebAssembly.Module;");
                f.call("func/fs_realm_restore",&[previous]);
            }
            f.script("var bytes=new Uint8Array([0,97,115,109,1,0,0,0]);globalThis.rootWasm=WebAssembly;globalThis.childWasm=other.WebAssembly;globalThis.policyTimers=[];globalThis.policyScheduler=function(cb){policyTimers.push(cb);return function(){}};function policyTick(){var n=policyTimers.length;for(var i=0;i<n;i++)policyTimers.shift()();__fsDrain()}void setTimeout;JAWSM.setAbortTimeout(policyScheduler);");
            // These pristine intrinsic functions inherit their own realm's
            // Function.prototype. Use that public, independent realm oracle.
            f.script("function wasmExpected(f,id){var p=Object.getPrototypeOf(f);if(p!==Function.prototype&&p!==other.Function.prototype)p=Object.getPrototypeOf(p);check(p===Function.prototype||p===other.Function.prototype,'Wasm function realm prototype');return p===(id===111?Function.prototype:other.Function.prototype)?'CompileError':'object'}");
            let denied=Arc::new(AtomicU64::new(0));
            let seen=Arc::new(Mutex::new(Vec::new()));
            let (deny,log)=(denied.clone(),seen.clone());
            f.store.data_mut().compilation_policy=Some(Box::new(move |id,kind| {
                log.lock().unwrap().push((id,kind));id!=deny.load(Ordering::Relaxed)
            }));
            f.script("check(Object.getPrototypeOf(Object.getPrototypeOf(rootWasm.Module))===Function.prototype,'root Wasm intrinsic realm');check(Object.getPrototypeOf(Object.getPrototypeOf(childWasm.Module))===other.Function.prototype,'child Wasm intrinsic realm');new rootWasm.Module(bytes);new childWasm.Module(bytes);");
            for id in [111,222] {
                denied.store(id,Ordering::Relaxed);
                f.script(&format!("globalThis.__wasmDeniedId={id};"));
                f.script(include_str!("../tests/js/web-assembly-realm-policy.js"));
                f.script(&format!("var wasmRootExpected=wasmExpected(rootWasm.Module,{id}),wasmChildExpected=wasmExpected(childWasm.Module,{id});check(result(function(){{return typeof new rootWasm.Module(bytes)}})===wasmRootExpected,'root wasm callee policy');check(result(function(){{return typeof new childWasm.Module(bytes)}})===wasmChildExpected,'child wasm callee policy');var rootAsyncWasm='',childAsyncWasm='';rootWasm.compile(bytes).then(function(){{rootAsyncWasm='object'}},function(e){{rootAsyncWasm=e.name}});childWasm.compile(bytes).then(function(){{childAsyncWasm='object'}},function(e){{childAsyncWasm=e.name}});__fsDrain();"));
                for _ in 0..20 {f.script("policyTick();");}
                f.script(&format!("check(rootAsyncWasm===wasmExpected(rootWasm.compile,{id}) && childAsyncWasm===wasmExpected(childWasm.compile,{id}),'async wasm callee policy');"));
            }
            for &(id,kind) in seen.lock().unwrap().iter() {if kind.is_none(){observed.insert(id);}}
        }
        assert_eq!(observed,std::collections::BTreeSet::from([111,222]));
    }

    // Parsed keys must agree with a linked script's static member names.
    #[test]
    fn browser_json_member_lookup_for_wasm_metadata() {
        let mut f=PolicyFixture::new();
        f.script("var x=JSON.parse('{\"module\":\"m\",\"name\":\"f\",\"kind\":\"function\"}');if(x.module!=='m')throw Error('JSON module field');");
    }

    #[test]
    fn realm_policy_browser_trusted_types_cross_realm_brand() {
        let mut f=PolicyFixture::new();
        f.script(POLICY_PROBES);
        let root=f.global();
        let child=f.prepared_child(222);
        f.expose("other",child);
        f.script("globalThis.trusted=__offscriptTTMint('40+2',1,null);check(__offscriptTTKind(trusted)===1,'native brand');");
        let previous=f.enter(child);
        f.expose("other",root);
        f.script("check(__offscriptTTKind(other.trusted)===1,'cross realm brand');check(__offscriptTTData(other.trusted,1)==='40+2','cross realm text');globalThis.trusted=__offscriptTTMint('return 42',2,null);check(__offscriptTTKind({})===0,'unbranded object');check(__offscriptTTKind(new Proxy(other.trusted,{}))===0,'proxy cannot forge');");
        f.call("func/fs_realm_restore",&[previous]);
        f.script("check(__offscriptTTKind(other.trusted)===2,'reverse realm brand');check(__offscriptTTData(other.trusted,2)==='return 42','reverse realm text');");
    }

    #[test]
    fn realm_policy_browser_module_instances_and_urls_are_local() {
        use std::sync::{Arc, atomic::{AtomicUsize,Ordering}};
        let mut f=PolicyFixture::new();
        f.script(POLICY_PROBES);
        crate::embedding::set_realm_id(&mut f.store,f.runtime,777).unwrap();
        // Host policy keys may repeat. Module maps use internal realm tags.
        let count=Arc::new(AtomicUsize::new(0));
        let loads=count.clone();
        f.store.data_mut().module_loader=Some(Box::new(move |_,_,_,_| {
            let n=loads.fetch_add(1,Ordering::Relaxed)+1;
            crate::embedding::ModuleAnswer::Ready {key:"shared-policy-key".into(),url:format!("https://example.test/{n}"),
                source:"globalThis.moduleResult=globalThis.moduleValue; export const n=0;".into()}
        }));
        f.script("globalThis.moduleValue=1;globalThis.moduleResult=0;globalThis.moduleUrl='';");
        let outcome=crate::embedding::import_module(&mut f.store,f.runtime,"same").unwrap();
        assert!(matches!(outcome,crate::embedding::ModuleEntry::Evaluated),"{outcome:?}");
        f.script("check(globalThis.moduleResult===1,'parent module');");
        assert_eq!(f.module_url(), "https://example.test/1");
        let child=f.prepared_child(777);
        let previous=f.enter(child);
        f.script("globalThis.moduleValue=2;globalThis.moduleResult=0;globalThis.moduleUrl='';");
        let outcome=crate::embedding::import_module(&mut f.store,f.runtime,"same").unwrap();
        assert!(matches!(outcome,crate::embedding::ModuleEntry::Evaluated),"{outcome:?}");
        f.script("check(globalThis.moduleResult===2,'child module');");
        assert_eq!(f.module_url(), "https://example.test/2");
        f.call("func/fs_realm_restore",&[previous]);
        f.script("check(globalThis.moduleResult===1,'parent module survives child');");
        assert_eq!(f.module_url(), "https://example.test/1");
        f.store.data_mut().allow_module_load=Some(false);
        assert!(matches!(crate::embedding::import_module(&mut f.store,f.runtime,"refused").unwrap(),crate::embedding::ModuleEntry::Threw(_)));
        assert_eq!(count.load(Ordering::Relaxed),2);
    }

    #[test]
    fn wasm_esm_browser_realms_cache_policy_and_callee_identity() {
        use crate::embedding::{ModuleAnswer,ModuleEntry};
        use std::sync::{Arc,Mutex,atomic::{AtomicBool,Ordering}};
        let mut f=PolicyFixture::new();
        crate::embedding::set_realm_id(&mut f.store,f.runtime,11).unwrap();
        f.script(POLICY_PROBES);
        f.gate(false);
        let denied=Arc::new(AtomicBool::new(false));let block=denied.clone();
        let loads=Arc::new(Mutex::new(Vec::new()));let seen=loads.clone();
        f.store.data_mut().module_loader=Some(Box::new(move |realm,_,specifier,_| {
            seen.lock().unwrap().push(realm);
            if realm==22 && block.load(Ordering::Relaxed) {return ModuleAnswer::Failed("document policy denied module".into())}
            if specifier=="entry" {
                ModuleAnswer::Ready{key:"same-entry-key".into(),url:format!("https://example.test/{realm}/entry"),source:
                    "import source m from './bytes';import * as ns from './bytes';globalThis.esmSource=m;globalThis.esmNamespace=ns;globalThis.esmValue=ns.answer();globalThis.esmRead=function(){return import.source('./bytes')};".into()}
            }else{
                ModuleAnswer::Wasm{key:"same-blob-key".into(),url:format!("https://example.test/{realm}/bytes"),
                    bytes:wat::parse_str(format!("(module(func(export \"answer\")(result i32)i32.const {realm}))")).unwrap().into()}
            }
        }));
        let hooks=Arc::new(Mutex::new(Vec::new()));let seen=hooks.clone();
        f.store.data_mut().compilation_policy=Some(Box::new(move |realm,kind|{seen.lock().unwrap().push((realm,kind));kind.is_some()}));
        assert_eq!(crate::embedding::import_module(&mut f.store,f.runtime,"entry").unwrap(),ModuleEntry::Evaluated);
        let child=f.prepared_child(22);let previous=f.enter(child);
        assert_eq!(crate::embedding::import_module(&mut f.store,f.runtime,"entry").unwrap(),ModuleEntry::Evaluated);
        f.call("func/fs_realm_restore",&[previous]);f.expose("other",child);
        f.script(r#"
          check(esmValue===11&&other.esmValue===22,'bytes digest, not host key or length');
          check(esmSource!==other.esmSource&&esmNamespace!==other.esmNamespace,'realm records and namespaces');
          check(Object.getPrototypeOf(esmSource)===WebAssembly.Module.prototype,'parent source prototype');
          check(Object.getPrototypeOf(other.esmSource)===other.WebAssembly.Module.prototype,'child source prototype');
          const a=WebAssembly.namespaceInstance(esmNamespace),b=WebAssembly.namespaceInstance(other.esmNamespace);
          check(a!==b&&Object.getPrototypeOf(b)===other.WebAssembly.Instance.prototype,'realm instances');
          other.esmRead().then(function(m){check(m===other.esmSource,'foreign callee source identity');globalThis.sourceReturned=true});
          __fsDrain();check(sourceReturned,'cross-realm source job');
        "#);
        assert!(hooks.lock().unwrap().iter().all(|(_,kind)|kind.is_some()),"ESM must not call unsafe-eval's Wasm hook");
        denied.store(true,Ordering::Relaxed);
        f.script("other.esmRead().catch(function(e){check(e instanceof other.TypeError,'callee realm load error');globalThis.cacheDenied=true});__fsDrain();check(cacheDenied,'host policy rechecked on cache hit');");
        assert_eq!(loads.lock().unwrap().last(),Some(&22));
        f.script("try{new WebAssembly.Module(new Uint8Array([0,97,115,109,1,0,0,0]));throw new Error('allowed byte compilation')}catch(e){check(e instanceof WebAssembly.CompileError,'byte hook remains denied')}");
        assert_eq!(hooks.lock().unwrap().iter().filter(|(_,kind)|kind.is_none()).copied().collect::<Vec<_>>(),vec![(11,None)]);
    }

    #[test]
    fn wasm_esm_browser_source_records_do_not_retain_dead_realms() {
        use wasmtime::{RootScope,Val};
        let mut f=PolicyFixture::new();let runtime=f.runtime;
        f.script(POLICY_PROBES);
        let bytes:std::sync::Arc<[u8]>=wat::parse_str("(module)").unwrap().into();
        f.store.data_mut().module_loader=Some(Box::new(move |_,_,specifier,_| {
            if specifier=="entry" {crate::embedding::ModuleAnswer::Ready{key:"source-entry".into(),url:String::new(),source:"import source m from './bytes';export {m};".into()}}
            else{crate::embedding::ModuleAnswer::Wasm{key:"source-bytes".into(),url:String::new(),bytes:bytes.clone()}}
        }));
        let key=f.text("Object");
        let ty=runtime.get_global(&mut f.store,"global/fs_realm").unwrap().ty(&f.store);
        let realm_type=f.store.gc_heap_type_id(ty.content().as_ref().unwrap().heap_type()).unwrap();
        for _ in 0..3 {
            {
                let mut scope=RootScope::new(&mut f.store);
                let child=crate::embedding::create_realm(&mut scope,runtime,22).unwrap();
                let mut object=[Val::null_any_ref()];
                runtime.get_func(&mut scope,"func/get_property_value_str").unwrap().call(&mut scope,&[Val::AnyRef(child),key],&mut object).unwrap();
                let mut previous=[Val::null_any_ref()];
                runtime.get_func(&mut scope,"func/fs_realm_enter_probe").unwrap().call(&mut scope,&object,&mut previous).unwrap();
                // Keep this oracle about module/code-cache ownership;
                // property-site collection has separate realm regressions.
                assert_eq!(crate::embedding::import_module(&mut scope,runtime,"entry").unwrap(),crate::embedding::ModuleEntry::Evaluated);
                runtime.get_func(&mut scope,"func/fs_realm_restore").unwrap().call(&mut scope,&previous,&mut[]).unwrap();
            }
            f.store.gc(None).unwrap();
            let rows=f.store.gc_heap_object_statistics().unwrap();
            assert_eq!(rows.iter().find(|r|r.0==realm_type).map_or(0,|r|r.1),1,"only the parent Realm survives");
            assert_eq!(crate::web_assembly::esm_statistics(&f.store.data().embedded).unwrap().2,0,"weak compiled-code cache has no live source Module");
        }
    }

    #[test]
    fn realm_policy_browser_classification() {
        crate::units::on_compiler_thread(|| {
            let runtime=crate::units::runtime(crate::units::Variant::Browser,Default::default())?;
            for name in ["$bp_eval_allowed","$bp_tt_eval","$bp_tt_function","$bp_tt_dynamic_function"] {
                assert!(runtime.manifest.globals.iter().any(|entry|entry.name==name),"missing {name}");
            }
            Ok(())
        }).unwrap();
    }


    // The five lazy Intl members (docs/intl-parts.md) are runtime setup, not
    // author code: CSP, Trusted Types and a host's dynamic-code policy must
    // neither block them nor see their private source or capabilities.
    const INTL_PARTS_PROBE: &str = r#"
        (function () {
            function check(ok, label) { if (!ok) throw Error('Intl parts: ' + label); }
            var d = Object.getOwnPropertyDescriptor(Intl, 'Locale');
            check(typeof d.value === 'function' && d.writable === !Object.isFrozen(Intl) && !d.enumerable && d.configurable === Object.isExtensible(Intl), 'Locale descriptor ' + [typeof d.value, d.writable, d.enumerable, d.configurable]);
            check(new Intl.Locale('en-latn-us').toString() === 'en-Latn-US', 'Locale');
            var segments = 0;
            for (var it = new Intl.Segmenter('en', { granularity: 'word' }).segment('a b')[Symbol.iterator](); !it.next().done;) segments++;
            check(segments === 3, 'Segmenter');
            check(new Intl.DisplayNames('en', { type: 'region' }).of('US') === 'United States', 'DisplayNames');
            check(new Intl.DurationFormat('en', { style: 'digital' }).format({ hours: 1, minutes: 2, seconds: 3 }) === '1:02:03', 'DurationFormat');
            check(Intl.supportedValuesOf('calendar').indexOf('gregory') >= 0, 'supportedValuesOf');
            var members = [Intl.Locale, Intl.Segmenter, Intl.DisplayNames, Intl.DurationFormat, Intl.supportedValuesOf];
            for (var i = 0; i < members.length; i++) {
                check(Object.getPrototypeOf(members[i]) === Function.prototype, 'realm Function.prototype ' + i);
                check(!/context|slotsOf/.test(Function.prototype.toString.call(members[i])), 'native source ' + i);
            }
            check(Object.getPrototypeOf(Intl.Locale.prototype) === Object.prototype, 'realm Object.prototype');
            check(!('partContext' in globalThis) && !('context' in globalThis), 'no leaked context');
        })();
    "#;

    // The Script fixture has no page bridge to decode an exception, so
    // report the probe's outcome on stdout.
    // ==== Ephyra cross-realm / Trusted Types hardening ====

    fn try_script(f: &mut PolicyFixture, text: &str) -> wasmtime::Result<()> {
        let unit = crate::dynamic::compile_script_unit(&mut f.store, text).unwrap();
        let module = crate::units::quick_module(f.store.engine(), &unit.wasm).unwrap();
        let entry = crate::dynamic::link_script_unit(&mut f.store, &unit, &module).unwrap();
        entry.call(&mut f.store, &[], &mut [wasmtime::Val::null_any_ref()])
    }

    fn decode(f: &mut PolicyFixture, value: wasmtime::Val) -> String {
        let p = f.call("page_alloc", &[wasmtime::Val::I32(65536)])[0].unwrap_i32();
        let n = f.call("func/br_encode", &[value, wasmtime::Val::I32(p)])[0].unwrap_i32();
        let memory = f.runtime.get_memory(&mut f.store, "memory").unwrap();
        String::from_utf8_lossy(&memory.data(&f.store)[p as usize..(p + n) as usize]).into_owned()
    }

    /// A child realm with the page bindings but no Trusted Types hooks yet.
    /// Returns its global object and the token that restores the caller.
    fn browser_tt_bare_child(f: &mut PolicyFixture, id: u64) -> (wasmtime::Val, wasmtime::Val) {
        let child = wasmtime::Val::AnyRef(crate::embedding::create_realm(&mut f.store, f.runtime, id).unwrap());
        let probe = f.get(child, "Object");
        let previous = f.call("func/fs_realm_enter_probe", &[probe])[0];
        f.call("func/bp_install", &[]);
        (child, previous)
    }

    const BROWSER_TT_HIDDEN: &str = r#"
        (function () {
            var hidden = ['dynamic_compile', 'dynamic_function', 'scoped_function', 'module_compile',
                'module_set_compile', 'module_link_entry', 'module_evaluate_entry', 'module_check',
                'intl_call', 'intl_builtin', 'intl_init', 'intl_slots', 'intl_install'];
            for (var i = 0; i < hidden.length; i++)
                if (hidden[i] in __es) throw Error('__es still exposes ' + hidden[i]);
            var kept = ['module_import', 'module_host', 'module_register', 'module_native', 'module_parse'];
            for (var i = 0; i < kept.length; i++)
                if (typeof __es[kept[i]] !== 'function') throw Error('__es lost ' + kept[i]);
            var raw;
            try { __es.module_link_entry('injected', 'globalThis.injected = 1'); __es.module_evaluate_entry(); raw = 'ran'; }
            catch (e) { raw = e.name; }
            if (raw !== 'TypeError' || globalThis.injected !== undefined) throw Error('module entry ' + raw);
            if (new Intl.NumberFormat('en').format(1234.5) !== '1,234.5') throw Error('Intl after hiding');
            if (new Intl.Locale('en-latn-us').script !== 'Latn') throw Error('Intl lazy part after hiding');
        })();
    "#;

    #[test]
    fn browser_tt_hides_raw_compilers_and_intl_natives() {
        let mut f = PolicyFixture::new();
        f.script(BROWSER_TT_HIDDEN);
        f.script(r#"
            var names = [];
            function t(f) { try { f(); names.push('ok'); } catch (e) { names.push(e.name); } }
            t(function () { __es.intl_call('x'); });
            t(function () { __es.intl_builtin({}); });
            t(function () { __es.intl_init(1, 0, []); });
            if (names.join() !== 'TypeError,TypeError,TypeError') throw Error('intl natives ' + names);
        "#);
        let child = f.prepared_child(2);
        let probe = f.get(child, "Object");
        let previous = f.call("func/fs_realm_enter_probe", &[probe])[0];
        f.script(BROWSER_TT_HIDDEN);
        f.call("func/fs_realm_restore", &[previous]);
        // The embedder's module entry still loads, links and evaluates, in
        // the root and in the child realm.
        f.store.data_mut().module_loader = Some(Box::new(|_, _, _, _| crate::embedding::ModuleAnswer::Ready {
            key: "browser-tt-module".into(), url: "https://example.test/tt.js".into(),
            source: "import.meta; globalThis.moduleRealmRuns = (globalThis.moduleRealmRuns || 0) + 1; export const n = 1;".into(),
        }));
        assert_eq!(crate::embedding::import_module(&mut f.store, f.runtime, "tt.js").unwrap(), crate::embedding::ModuleEntry::Evaluated);
        f.script("if (moduleRealmRuns !== 1) throw Error('root module');");
        let previous = f.call("func/fs_realm_enter_probe", &[probe])[0];
        assert_eq!(crate::embedding::import_module(&mut f.store, f.runtime, "tt.js").unwrap(), crate::embedding::ModuleEntry::Evaluated);
        f.script("if (moduleRealmRuns !== 1) throw Error('child module');");
        f.call("func/fs_realm_restore", &[previous]);
    }

    #[test]
    fn browser_tt_constructors_before_install_and_atomic_install() {
        let mut f = PolicyFixture::new();
        let (_, previous) = browser_tt_bare_child(&mut f, 3);
        f.script(r#"
            globalThis.before = (function () {
                var GF = (function* () {}).constructor, AF = (async function () {}).constructor,
                    AGF = (async function* () {}).constructor;
                var makers = [function () { return eval('1'); }, function () { return Function('return 1'); },
                    function () { return GF('yield 1'); }, function () { return AF('return 1'); },
                    function () { return AGF('yield 1'); }, function () { return new Function('return 1'); }];
                var names = [];
                for (var i = 0; i < makers.length; i++) {
                    try { makers[i](); names.push('ok'); } catch (e) { names.push(e instanceof TypeError ? 'TypeError' : String(e)); }
                }
                return names.join();
            })();
            if (before !== 'TypeError,TypeError,TypeError,TypeError,TypeError,TypeError') throw Error('before install: ' + before);
            var hook = function (x) { return x; };
            var rejected = [];
            [[hook, null], [1, hook], [hook, {}], [undefined, undefined]].forEach(function (args) {
                try { __offscriptTTInstall(args[0], args[1]); rejected.push('installed'); }
                catch (e) { rejected.push(e instanceof TypeError ? 'TypeError' : String(e)); }
            });
            if (rejected.join() !== 'TypeError,TypeError,TypeError,TypeError') throw Error('install validation: ' + rejected);
            if (typeof __es.dynamic_compile !== 'function' || typeof __es.dynamic_function !== 'function')
                throw Error('a rejected install changed __es');
            var stillBlocked; try { Function('return 1'); stillBlocked = 'ok'; } catch (e) { stillBlocked = e.name; }
            if (stillBlocked !== 'TypeError') throw Error('a rejected install changed Function: ' + stillBlocked);
            __offscriptTTInstall(hook, hook);
            if (eval('1') !== 1 || Function('return 2')() !== 2 || (function* () {}).constructor('yield 3')().next().value !== 3)
                throw Error('valid retry');
            if ('dynamic_compile' in __es) throw Error('valid retry kept the compiler');
            var again; try { __offscriptTTInstall(hook, hook); again = 'ok'; } catch (e) { again = e.name; }
            if (again !== 'TypeError') throw Error('second install ' + again);
        "#);
        f.call("func/fs_realm_restore", &[previous]);
    }

    #[test]
    fn browser_tt_host_reply_length_is_bounded() {
        use std::sync::{Arc, atomic::{AtomicI32, Ordering}};
        let reply = Arc::new(AtomicI32::new(0));
        let (document, io) = (reply.clone(), reply.clone());
        let mut f = PolicyFixture::with_imports(Default::default(), move |linker| {
            linker.allow_shadowing(true);
            linker.func_wrap("bowser_document_v1", "call", move |_: i32, _: i32, _: i32, _: i32| -> i32 { document.load(Ordering::SeqCst) }).unwrap();
            linker.func_wrap("bowser_page_io_v1", "call", move |_: i32, _: i32, _: i32, _: i32| -> i32 { io.load(Ordering::SeqCst) }).unwrap();
        });
        for (length, expected) in [(-1, "TypeError"), (65537, "TypeError"), (i32::MAX, "TypeError"), (i32::MIN, "TypeError"),
                                   (65536, "65536"), (0, "0")] {
            reply.store(length, Ordering::SeqCst);
            f.script(&format!(r#"
                [__offscriptDocument, __offscriptIo].forEach(function (call) {{
                    var got; try {{ got = String(call('{{}}').length); }} catch (e) {{ got = e instanceof TypeError ? 'TypeError' : String(e); }}
                    if (got !== '{expected}') throw Error('reply {length}: ' + got);
                }});
            "#));
        }
    }

    #[test]
    fn browser_tt_cross_realm_trap_restores_caller_realm() {
        use std::sync::{Arc, atomic::{AtomicBool, Ordering}};
        let trap = Arc::new(AtomicBool::new(false));
        let host = trap.clone();
        // A document call that fails the way an epoch interrupt does.
        let mut f = PolicyFixture::with_imports(Default::default(), move |linker| {
            linker.allow_shadowing(true);
            linker.func_wrap("bowser_document_v1", "call", move |_: i32, _: i32, _: i32, _: i32| -> wasmtime::Result<i32> {
                if host.load(Ordering::SeqCst) { return Err(wasmtime::Trap::Interrupt.into()); }
                Ok(0)
            }).unwrap();
        });
        crate::embedding::set_realm_id(&mut f.store, f.runtime, 1).unwrap();
        f.script("globalThis.realmMarker = 'root';");
        let child = f.prepared_child(2);
        let probe = f.get(child, "Object");
        let previous = f.call("func/fs_realm_enter_probe", &[probe])[0];
        let wasm = wat::parse_str(r#"(module (func (export "trap") unreachable))"#).unwrap();
        f.script(&format!(r#"
            globalThis.realmMarker = 'child';
            var instance = new WebAssembly.Instance(new WebAssembly.Module(new Uint8Array({wasm:?})));
            globalThis.boom = function () {{ instance.exports.trap(); }};
            globalThis.hostTrap = function () {{ __offscriptDocument('x'); }};
            globalThis.fail = function () {{ throw 'exact cross-realm exception'; }};
            globalThis.deep = function (callback) {{ return callback(); }};
        "#));
        f.call("func/fs_realm_restore", &[previous]);
        f.gate(false);
        f.expose("frame", child);
        f.script("globalThis.rootReenter = function () { return frame.boom(); };");
        trap.store(true, Ordering::SeqCst);
        let check_root = |f: &mut PolicyFixture, label: &str| {
            assert_eq!(crate::embedding::current_realm_id(&mut f.store, f.runtime).unwrap(), 1, "{label}");
            f.script(r#"
                if (realmMarker !== 'root' || typeof frame.boom !== 'function') throw Error('root globals');
                var denied; try { eval('1'); denied = 'ok'; } catch (e) { denied = e.name; }
                if (denied !== 'EvalError') throw Error('root CSP gate: ' + denied);
            "#);
        };
        for (source, wasm_trap) in [("frame.boom()", true), ("frame.hostTrap()", false),
                                    ("frame.deep(rootReenter)", true), ("frame.deep(function () { return frame.hostTrap(); })", false),
                                    ("frame.deep(function () { return frame.deep(frame.hostTrap); })", false)] {
            let error = try_script(&mut f, source).unwrap_err();
            if wasm_trap {
                // Offscript reports a Wasm instance's trap to JS as a
                // WebAssembly.RuntimeError, a catchable exception.
                assert!(error.downcast_ref::<wasmtime::Trap>().is_none(), "{source}: {error:#}");
                assert!(wasmtime::AsContextMut::as_context_mut(&mut f.store).take_pending_exception().is_some());
            } else {
                assert_eq!(error.downcast_ref::<wasmtime::Trap>(), Some(&wasmtime::Trap::Interrupt), "{source}: {error:#}");
            }
            check_root(&mut f, source);
        }
        // An embedder module entry gets the same protection.
        f.store.data_mut().module_loader = Some(Box::new(|_, _, _, _| crate::embedding::ModuleAnswer::Ready {
            key: "browser-tt-trap".into(), url: "https://example.test/trap.js".into(), source: "frame.hostTrap();".into(),
        }));
        assert!(crate::embedding::import_module(&mut f.store, f.runtime, "trap.js").is_err());
        check_root(&mut f, "module");
        // A JS exception is not a trap: the guest restored the realm and the
        // exact pending exception is still the host's to take.
        trap.store(false, Ordering::SeqCst);
        let error = try_script(&mut f, "frame.fail()").unwrap_err();
        assert!(error.downcast_ref::<wasmtime::Trap>().is_none(), "{error:#}");
        let exception = wasmtime::AsContextMut::as_context_mut(&mut f.store).take_pending_exception().expect("pending exception");
        let value = exception.field(&mut f.store, 0).unwrap();
        assert_eq!(decode(&mut f, value), "exact cross-realm exception");
        check_root(&mut f, "exception");
        // The child itself still runs in its own realm afterwards.
        let previous = f.call("func/fs_realm_enter_probe", &[probe])[0];
        assert_eq!(crate::embedding::current_realm_id(&mut f.store, f.runtime).unwrap(), 2);
        f.script("if (realmMarker !== 'child' || eval('40+2') !== 42) throw Error('child realm');");
        f.call("func/fs_realm_restore", &[previous]);
    }

    /// Fuel and epoch exhaustion: the guard lends the restoring call its own
    /// budget and hands the Store back exhausted, as the trap left it.
    #[test]
    fn browser_tt_realm_guard_restores_after_fuel_and_epoch() {
        let wat = r#"(module
            (type $realm (struct (field anyref)))
            (global $root (mut (ref null $realm)) (ref.null $realm))
            (global $child (mut (ref null $realm)) (ref.null $realm))
            (global (export "global/fs_realm") (mut (ref null $realm)) (ref.null $realm))
            (global (export "global/global_this") (mut anyref) (ref.null any))
            (func $init (export "init")
                i32.const 1 ref.i31 struct.new $realm global.set $root
                i32.const 2 ref.i31 struct.new $realm global.set $child
                global.get $root call $restore)
            (func $restore (export "func/fs_realm_restore") (param $realm (ref null $realm)) (local $i i32)
                ;; A loop with an interruption check, as the real realm copy has.
                loop $l local.get $i i32.const 1 i32.add local.tee $i i32.const 8 i32.lt_u br_if $l end
                local.get $realm global.set 2
                local.get $realm ref.as_non_null struct.get $realm 0 global.set 3)
            (func (export "func/fs_realm_enter_probe") (param anyref) (result (ref null $realm)) ref.null $realm)
            (func (export "spin") global.get $child call $restore loop $forever br $forever end)
            (func (export "which") (result i32) global.get 3 ref.cast (ref i31) i31.get_s))"#;
        for (epoch, fuel) in [(true, false), (false, true)] {
            let mut config = wasmtime::Config::new();
            config.wasm_gc(true).wasm_function_references(true).epoch_interruption(epoch).consume_fuel(fuel);
            let engine = wasmtime::Engine::new(&config).unwrap();
            let module = wasmtime::Module::new(&engine, wat).unwrap();
            let mut store = wasmtime::Store::new(&engine, ());
            store.set_epoch_deadline(1 << 20);
            if fuel { store.set_fuel(1_000_000).unwrap(); }
            let instance = wasmtime::Instance::new(&mut store, &module, &[]).unwrap();
            instance.get_typed_func::<(), ()>(&mut store, "init").unwrap().call(&mut store, ()).unwrap();
            let guard = crate::dynamic::RealmTrapGuard::new(&mut store, instance).unwrap();
            let inner = instance.get_func(&mut store, "spin").unwrap();
            let spin = guard.wrap(&mut store, inner);
            if epoch {
                let clock = engine.clone();
                std::thread::spawn(move || { std::thread::sleep(std::time::Duration::from_millis(20)); clock.increment_epoch(); });
                store.set_epoch_deadline(1);
            }
            let error = spin.call(&mut store, &[], &mut []).unwrap_err();
            let expected = if epoch { wasmtime::Trap::Interrupt } else { wasmtime::Trap::OutOfFuel };
            assert_eq!(error.downcast_ref::<wasmtime::Trap>(), Some(&expected));
            if fuel { assert_eq!(store.get_fuel().unwrap(), 0, "the lent fuel is taken back"); store.set_fuel(1_000).unwrap(); }
            if epoch { store.set_epoch_deadline(1 << 20); }
            let which = instance.get_typed_func::<(), i32>(&mut store, "which").unwrap();
            assert_eq!(which.call(&mut store, ()).unwrap(), 1, "epoch {epoch} fuel {fuel}: caller realm restored");
        }
    }

    fn intl_parts_probe_stdout(f: &mut PolicyFixture, variant: crate::units::Variant) {
        f.store.data_mut().stdout.clear();
        f.script(&format!("try {{ {INTL_PARTS_PROBE} print('intl ok'); }} catch (e) {{ print('intl ' + e); }}"));
        let out = String::from_utf8_lossy(&f.store.data().stdout).into_owned();
        assert_eq!(out, "intl ok\n", "{variant:?}");
    }

    fn intl_parts_author_gates(f: &mut PolicyFixture, expected: &str) {
        // The author's own dynamic code stays gated after the parts load.
        f.store.data_mut().stdout.clear();
        f.script(&format!(r#"
            (function () {{
                function name(f) {{ try {{ f(); return 'ok'; }} catch (e) {{ return e.name; }} }}
                var gates = [name(function () {{ return eval('1'); }}), name(function () {{ return Function('return 1')(); }}),
                    name(function () {{ return Intl.Locale.constructor('return 1')(); }})];
                print('gates ' + gates.join());
            }})();
        "#));
        let out = String::from_utf8_lossy(&f.store.data().stdout).into_owned();
        assert_eq!(out, format!("gates {expected},{expected},{expected}\n"));
    }

    #[test]
    fn intl_parts_load_under_csp_and_trusted_types() {
        let mut f = PolicyFixture::new();
        f.gate(false);
        intl_parts_author_gates(&mut f, "EvalError");
        f.script(INTL_PARTS_PROBE);
        intl_parts_author_gates(&mut f, "EvalError");
        // A child realm whose Trusted Types hooks record every call: reading
        // the parts must call neither hook nor hand either one Intl's source.
        let child = wasmtime::Val::AnyRef(crate::embedding::create_realm(&mut f.store, f.runtime, 444).unwrap());
        let probe = f.get(child, "Object");
            let previous = f.call("func/fs_realm_enter_probe", &[probe])[0];
        f.call("func/bp_install", &[]);
        f.script(r#"
            globalThis.ttSeen = [];
            __offscriptTTInstall(function (x) { ttSeen.push('eval:' + x); return x; },
                function (args) { ttSeen.push('function:' + Array.prototype.join.call(args, '|')); return args; });
        "#);
        f.gate(false);
        f.script(INTL_PARTS_PROBE);
        f.script("if (ttSeen.length !== 0) throw Error('Trusted Types hook saw ' + ttSeen.join(';').slice(0, 200));");
        intl_parts_author_gates(&mut f, "EvalError");
        f.script(r#"
            if (ttSeen.length !== 3 || ttSeen[0] !== 'eval:1' || ttSeen[1] !== 'function:return 1' || ttSeen[2] !== 'function:return 1')
                throw Error('author hooks ' + ttSeen.join(';'));
            for (var i = 0; i < ttSeen.length; i++) if (/slotsOf|context|createLocale/.test(ttSeen[i])) throw Error('leaked source');
        "#);
        f.call("func/fs_realm_restore", &[previous]);
        // Each realm materializes its own intrinsics.
        f.expose("frame", child);
        f.script(r#"
            (function () {
                function check(ok, label) { if (!ok) throw Error('Intl realms: ' + label); }
                var names = ['Locale', 'Segmenter', 'DisplayNames', 'DurationFormat', 'supportedValuesOf'];
                for (var i = 0; i < names.length; i++) {
                    check(frame.Intl[names[i]] !== Intl[names[i]], 'distinct ' + names[i]);
                    check(Object.getPrototypeOf(frame.Intl[names[i]]) === frame.Function.prototype, 'child Function.prototype ' + names[i]);
                }
                var locale = new frame.Intl.Locale('en');
                check(locale instanceof frame.Intl.Locale && !(locale instanceof Intl.Locale), 'instance realm');
                check(Object.getPrototypeOf(frame.Intl.Locale.prototype) === frame.Object.prototype, 'child Object.prototype');
                check(Object.getPrototypeOf(frame.Intl.supportedValuesOf('unit')) === frame.Array.prototype, 'child Array');
                var error; try { frame.Intl.Locale(); } catch (e) { error = e; }
                check(error instanceof frame.TypeError, 'child TypeError');
            })();
        "#);
        // Cold integrity operations and reflection materialize all members
        // in a realm that blocks dynamic code.
        for (id, first) in [(445, "Object.freeze(Intl); if (!Object.isFrozen(Intl)) throw Error('freeze');"),
                            (446, "Object.seal(Intl); if (!Object.isSealed(Intl)) throw Error('seal');"),
                            (447, "if (typeof Object.getOwnPropertyDescriptor(Intl, 'DurationFormat').value !== 'function') throw Error('descriptor');")] {
            let child = wasmtime::Val::AnyRef(crate::embedding::create_realm(&mut f.store, f.runtime, id).unwrap());
            let probe = f.get(child, "Object");
            let previous = f.call("func/fs_realm_enter_probe", &[probe])[0];
            f.call("func/bp_install", &[]);
            f.script("globalThis.ttSeen = []; __offscriptTTInstall(function (x) { ttSeen.push(x); return x; }, function (a) { ttSeen.push(a); return a; });");
            f.gate(false);
            f.script(first);
            f.script(INTL_PARTS_PROBE);
            f.script("if (ttSeen.length !== 0) throw Error('Trusted Types hook called');");
            intl_parts_author_gates(&mut f, "EvalError");
            f.call("func/fs_realm_restore", &[previous]);
        }
    }

    #[test]
    fn intl_parts_load_when_host_denies_dynamic_code() {
        use crate::units::{Variant, testing};
        use std::sync::{Arc, Mutex};
        for variant in [Variant::Browser, Variant::Script] {
            let mut f = if variant == Variant::Browser {
                let mut f = PolicyFixture::new();
                f.gate(true);
                f
            } else {
                let options = Default::default();
                let linked = testing::linked(variant, options);
                let linker = crate::host::linker(testing::engine()).unwrap();
                let mut store = wasmtime::Store::new(testing::engine(), crate::host::Host::default());
                let runtime = linker.instantiate(&mut store, &linked.module).unwrap();
                crate::dynamic::enable(&mut store, runtime, variant, options).unwrap();
                runtime.get_typed_func::<(), ()>(&mut store, "func/fs_runtime_start").unwrap().call(&mut store, ()).unwrap();
                PolicyFixture { store, runtime }
            };
            let log = Arc::new(Mutex::new(Vec::new()));
            let seen = log.clone();
            f.store.data_mut().compilation_policy = Some(Box::new(move |_, kind| {
                seen.lock().unwrap().push(kind);
                kind.is_none()
            }));
            // The lazy factories also define their properties with
            // null-prototype descriptors: poison every descriptor field first.
            f.script(r#"
                globalThis.intlPoison = { get: function () { return 1; }, set: function () {}, value: 'poison',
                    writable: false, enumerable: false, configurable: false };
                for (var key in intlPoison) {
                    var descriptor = Object.create(null);
                    descriptor.value = intlPoison[key]; descriptor.writable = true; descriptor.configurable = true;
                    Object.defineProperty(Object.prototype, key, descriptor);
                }
            "#);
            intl_parts_probe_stdout(&mut f, variant);
            f.script("for (var key in intlPoison) delete Object.prototype[key];");
            assert!(log.lock().unwrap().is_empty(), "{variant:?}: Intl asked the author-code policy: {:?}", log.lock().unwrap());
            intl_parts_author_gates(&mut f, "TypeError");
            assert!(log.lock().unwrap().contains(&Some(crate::units::DynamicKind::Function)), "{variant:?}: author Function consults the policy");
            // A second realm reuses the compiled factories, still ungated. The
            // fixture's realm helpers use the browser page bridge.
            if variant != Variant::Browser { continue; }
            let child = wasmtime::Val::AnyRef(crate::embedding::create_realm(&mut f.store, f.runtime, 555).unwrap());
            let probe = f.get(child, "Object");
            let previous = f.call("func/fs_realm_enter_probe", &[probe])[0];
            log.lock().unwrap().clear();
            intl_parts_probe_stdout(&mut f, variant);
            assert!(log.lock().unwrap().is_empty(), "{variant:?}: child realm asked the policy");
            f.call("func/fs_realm_restore", &[previous]);
        }
    }

    fn host_fetch_fixture() -> PolicyFixture {
        let mut f = PolicyFixture::with_options(crate::JavascriptOptions {
            web_abort:Some(true),web_headers:Some(true),web_blob:Some(true),web_form_data:Some(true),
            web_fetch:Some(true),web_fetch_browser_rules:true,host_fetch:true,..Default::default()
        });
        crate::embedding::set_realm_id(&mut f.store,f.runtime,111).unwrap();
        f.script("function __offscriptJobs(){__fsDrain()}");
        f.store.data_mut().fetch_probe=Some(crate::host_fetch::Probe{limit:4,..Default::default()});
        f
    }

    fn fetch_head(kind:crate::embedding::FetchKind)->crate::embedding::FetchHead {
        crate::embedding::FetchHead{kind,status:201,status_text:"Created".into(),url:Some("https://answer.test/final#private".into()),
            redirected:true,headers:vec![("x-visible".into(),"yes".into()),("Set-Cookie".into(),"secret".into())]}
    }

    #[test]
    fn host_fetch_buffers_stream_uploads() {
        let mut f = host_fetch_fixture();
        f.script(POLICY_PROBES);
        f.script(r#"
            globalThis.post = function(body, signal) {
                return fetch('https://upload.test', {method:'POST',duplex:'half',body,signal});
            };
            globalThis.reason = undefined;
            globalThis.ac = new AbortController();
            globalThis.source = new ReadableStream({
                start(c){globalThis.u = c}, cancel(r){globalThis.cancelled = r}
            });
            post(source,ac.signal).catch(e=>globalThis.reason=e);
            u.enqueue(new Uint8Array([1,2]));__fsDrain();
        "#);
        assert!(f.store.data().fetch_probe.as_ref().unwrap().starts.is_empty());
        f.script("u.enqueue(new Uint8Array([3,4]));u.close();__fsDrain()");
        assert_eq!(f.store.data().fetch_probe.as_ref().unwrap().starts[0].2.body.as_deref(),Some(&[1,2,3,4][..]));
        f.script(r#"
            const req=new Request('https://upload.test',{method:'POST',body:'abc'});
            req.body;fetch(req);__fsDrain();
            globalThis.makeSource=()=>new ReadableStream({
                start(c){globalThis.u=c},cancel(r){globalThis.cancelled=r}
            });
            post(makeSource()).catch(e=>globalThis.reason=e);
            u.enqueue(new Uint8Array([1,2,3]));u.enqueue(new Uint8Array([4,5]));
            __fsDrain();check(reason instanceof TypeError && cancelled instanceof TypeError,'over limit');
            reason=undefined;cancelled=undefined;
            post(makeSource(),ac.signal).catch(e=>globalThis.reason=e);
            u.enqueue(new Uint8Array([1]));__fsDrain();ac.abort('stopped');__fsDrain();
            check(reason==='stopped' && cancelled==='stopped','abort during read');
        "#);
        f.script(r#"
            const big=new Uint8Array(1024);
            const built=new Request('https://snapshot.test',{method:'POST',body:big});
            big[0]=42;built.bytes().then(v=>check(v[0]===0,'standalone snapshot'));__fsDrain();
            function refuse(body){let error;post(body).catch(e=>error=e);__fsDrain();check(error instanceof TypeError,'direct body limit')}
            refuse(big);refuse(new URLSearchParams([['x','ééé']]));
            let local;fetch('data:,local',{method:'POST',body:big}).then(r=>r.text()).then(v=>local=v);
            __fsDrain();check(local==='local','local URL has no network upload quota');
            const form=new FormData();form.append('x','field');refuse(form);
        "#);
        let probe=f.store.data_mut().fetch_probe.as_mut().unwrap();
        assert_eq!(probe.starts.len(),2);
        assert_eq!(probe.starts[1].2.body.as_deref(),Some(&b"abc"[..]));
        probe.limit=100_000;
        f.script("post(makeSource());u.enqueue(new Uint8Array([42]));u.enqueue(new Uint8Array(99998));u.enqueue(new Uint8Array([43]));u.close();__fsDrain()");
        let bytes=f.store.data().fetch_probe.as_ref().unwrap().starts[2].2.body.as_ref().unwrap();
        assert_eq!((bytes.len(),bytes[0],bytes[99999]),(100000,42,43));
        f.script("post(makeSource()).then(()=>reason='retired',()=>reason='retired');u.enqueue(new Uint8Array([9]));__fsDrain()");
        assert_eq!(crate::embedding::retire_fetches(&mut f.store,111).unwrap(),3);
        f.script("let closed=false;try{u.close()}catch(e){closed=true}__fsDrain();check(closed && reason==='stopped','retirement')");
        assert_eq!(f.store.data().fetch_probe.as_ref().unwrap().starts.len(),3);
        let child=f.prepared_child(222);
        f.expose("frame",child);
        f.script("frame.fetch('https://frame.test',{method:'POST',duplex:'half',body:makeSource()});u.enqueue(new Uint8Array([7]));u.close();__fsDrain()");
        let last=f.store.data().fetch_probe.as_ref().unwrap().starts.last().unwrap();
        assert_eq!((last.0,last.2.body.as_deref()),(222,Some(&[7][..])));

    }

    #[test]
    fn host_fetch_incremental_upload() {
        use crate::embedding::{pull_fetch_upload,deliver_fetch,retire_fetches,FetchReply,FetchUpload};
        let mut f=host_fetch_fixture();
        f.script(POLICY_PROBES);
        f.store.data_mut().fetch_probe.as_mut().unwrap().stream_uploads=true;
        f.script(r#"
            globalThis.begin=function(){
              globalThis.reads=0;globalThis.cancelReason=undefined;globalThis.outcome=undefined;
              globalThis.ac=new AbortController();
              globalThis.stream=new ReadableStream({start(c){globalThis.ctl=c},
                  pull(){reads++},cancel(reason){cancelReason=reason}},{highWaterMark:0});
              fetch('https://upload.test',{method:'POST',duplex:'half',body:stream,signal:ac.signal})
                .then(r=>outcome=r.status,e=>outcome=e);
            };
            begin();__fsDrain();check(reads===0 && stream.locked,'stall before first read');
        "#);
        let latest=|f:&PolicyFixture| {let start=f.store.data().fetch_probe.as_ref().unwrap().starts.last().unwrap();
            assert!(start.2.streaming_body && start.2.body.is_none());start.1};
        let id=latest(&f);
        assert!(pull_fetch_upload(&mut f.store,id,0).is_err());
        assert!(pull_fetch_upload(&mut f.store,id,2).unwrap());
        assert!(pull_fetch_upload(&mut f.store,id,2).is_err());
        f.script("check(reads===1,'one credit');globalThis.chunk=new Uint8Array([0,1,2,3,4,5]);ctl.enqueue(chunk.subarray(1,5));__fsDrain();chunk.fill(99)");
        assert!(pull_fetch_upload(&mut f.store,id,5).unwrap());
        f.script("check(reads===1,'remainder uses no extra read');ctl.close()");
        assert!(pull_fetch_upload(&mut f.store,id,1).unwrap());
        f.script("__fsDrain()");
        let events=&f.store.data().fetch_probe.as_ref().unwrap().uploads;
        assert!(matches!(&events[..],[(_,_,FetchUpload::Chunk(a)),(_,_,FetchUpload::Chunk(b)),(_,_,FetchUpload::End)] if a[..]==[1,2] && b[..]==[3,4]));
        assert!(!pull_fetch_upload(&mut f.store,id,1).unwrap());
        let head=||crate::embedding::FetchHead{kind:crate::embedding::FetchKind::Basic,status:200,status_text:String::new(),url:None,redirected:false,headers:vec![]};
        deliver_fetch(&mut f.store,id,FetchReply::Complete(head(),None)).unwrap();
        f.script("__fsDrain();check(outcome===200,'completion');begin()");
        let id=latest(&f);pull_fetch_upload(&mut f.store,id,1).unwrap();
        f.script("ac.abort('stop');__fsDrain();check(cancelReason==='stop' && outcome==='stop','abort reason')");
        assert!(!pull_fetch_upload(&mut f.store,id,1).unwrap());
        f.script("begin()");let id=latest(&f);
        deliver_fetch(&mut f.store,id,FetchReply::Head(head())).unwrap();
        f.script("__fsDrain();check(outcome===200 && cancelReason.name==='AbortError','early head')");
        deliver_fetch(&mut f.store,id,FetchReply::End).unwrap();
        f.script("begin()");let id=latest(&f);
        deliver_fetch(&mut f.store,id,FetchReply::NetworkError).unwrap();
        f.script("__fsDrain();check(outcome instanceof TypeError && cancelReason instanceof TypeError,'early error');begin()");
        let id=latest(&f);pull_fetch_upload(&mut f.store,id,1).unwrap();
        f.script("ctl.enqueue(new Uint8Array(65537));__fsDrain();check(outcome instanceof TypeError && cancelReason instanceof TypeError,'oversized chunk')");
        assert!(matches!(f.store.data().fetch_probe.as_ref().unwrap().uploads.last().unwrap().2,FetchUpload::Failed));
        f.script("begin()");let id=latest(&f);pull_fetch_upload(&mut f.store,id,1).unwrap();
        assert_eq!(retire_fetches(&mut f.store,111).unwrap(),1);
        f.script("__fsDrain();check(outcome===undefined && cancelReason===undefined && !stream.locked,'silent retirement')");
        assert!(!pull_fetch_upload(&mut f.store,id,1).unwrap());
        let memory=wasmtime::Memory::new(&mut f.store,wasmtime::MemoryType::new(1,None)).unwrap();
        memory.write(&mut f.store,11,&[7,8,9]).unwrap();
        let ext=crate::embedding::ExternalMemory::new(&mut f.store,f.runtime,memory).unwrap();
        let buffer=ext.buffer(&mut f.store,f.runtime).unwrap();
        f.expose("external",wasmtime::Val::AnyRef(Some(buffer)));
        f.script("begin();ctl.enqueue(new Uint8Array(external,11,3));ctl.close()");
        let id=latest(&f);pull_fetch_upload(&mut f.store,id,4).unwrap();f.script("__fsDrain()");
        let event=f.store.data_mut().fetch_probe.as_mut().unwrap().uploads.pop().unwrap();
        assert!(matches!(event.2,FetchUpload::Chunk(b) if b[..]==[7,8,9]));
        deliver_fetch(&mut f.store,id,FetchReply::Complete(head(),None)).unwrap();
        f.script(r#"
            const bs=new ReadableStream({type:'bytes',pull(c){
                const q=c.byobRequest;check(q.view.byteLength===3,'BYOB credit');
                q.view.set([8,9,10]);q.respond(3);c.close();
            }});
            fetch('https://upload.test',{method:'POST',duplex:'half',body:bs});
        "#);
        let id=latest(&f);
        pull_fetch_upload(&mut f.store,id,3).unwrap();f.script("__fsDrain()");
        let event=f.store.data_mut().fetch_probe.as_mut().unwrap().uploads.pop().unwrap();
        assert!(matches!(event.2,FetchUpload::Chunk(b) if b[..]==[8,9,10]));
        pull_fetch_upload(&mut f.store,id,1).unwrap();f.script("__fsDrain()");
        assert!(matches!(f.store.data().fetch_probe.as_ref().unwrap().uploads.last().unwrap().2,FetchUpload::End));

    }

    #[test]
    fn host_fetch_snapshot_limits_and_ranges() {
        let mut f=host_fetch_fixture();
        f.script(POLICY_PROBES);
        f.store.data_mut().fetch_probe.as_mut().unwrap().snapshot_limit=Some(4);
        f.script(r#"
            function trial(b,ok){
                for(const make of [v=>new Request('https://body.test',{method:'POST',body:v}),v=>new Response(v)]){
                    let accepted=false;try{make(b);accepted=true}catch(e){check(e instanceof TypeError,'constructor TypeError')}
                    check(accepted===ok,'snapshot limit');
                }
            }
            trial('🦊',true);trial('🦊a',false);trial(new Uint8Array(5),false);trial(new ArrayBuffer(4),true);
            trial(new Blob(['12345']),false);trial(new URLSearchParams([['x',' ']]),true);
            trial(new URLSearchParams([['x','%']]),false);trial(new FormData(),false);
        "#);
        let p=f.store.data_mut().fetch_probe.as_mut().unwrap();p.snapshot_limit=None;p.limit=1<<20;
        f.script(r#"
            const params=new URLSearchParams([['x','é %'],['🦊','z']]);
            fetch('https://params.test',{method:'POST',body:params});
            const large=new Uint8Array(100000);large[5000]=42;large[99998]=77;
            const blob=new Blob(['hi',new Blob([large]).slice(5000,99999),'end']);
            fetch('https://parts.test',{method:'POST',body:blob});
            const form=new FormData();form.append('x"\r','🦊\n');form.append('f',new File(['abc'],'a"b'));
            fetch('https://form.test',{method:'POST',body:form});
        "#);
        let p=f.store.data_mut().fetch_probe.as_mut().unwrap();
        assert_eq!(p.starts[0].2.body.as_deref(),Some(&b"x=%C3%A9+%25&%F0%9F%A6%8A=z"[..]));
        let bytes=p.starts[1].2.body.as_ref().unwrap();
        assert_eq!((&bytes[..3],&bytes[bytes.len()-4..]),(&b"hi*" [..],&b"Mend"[..]));
        let length=p.starts[2].2.body.as_ref().unwrap().len();
        p.snapshot_limit=Some(length);p.limit=0;
        f.script("trial(form,true)");
        f.store.data_mut().fetch_probe.as_mut().unwrap().snapshot_limit=Some(length-1);
        f.script("trial(form,false)");
        let p=f.store.data_mut().fetch_probe.as_mut().unwrap();p.limit=4096;p.snapshot_limit=None;
        f.script(r#"
            const text=('x'.repeat(100)+'é🦊'+'y'.repeat(100)).slice(99,105);
            fetch('https://unicode.test',{method:'PATCH',body:text,headers:[['x-delimiter','a:b|c,é']],integrity:'é'});
        "#);
        let request=&f.store.data().fetch_probe.as_ref().unwrap().starts.last().unwrap().2;
        assert_eq!(request.integrity,"é");assert_eq!(request.method,"PATCH");
        assert!(request.headers.chunks_exact(2).any(|p|p==["x-delimiter","a:b|c,é"]));
        assert_eq!(request.body.as_deref(),Some("xé🦊yy".as_bytes()));
        f.script("const w=new Uint32Array([0x04030201]);fetch('https://view.test',{method:'POST',body:new DataView(w.buffer,1,2)});w.fill(0)");
        assert_eq!(f.store.data().fetch_probe.as_ref().unwrap().starts.last().unwrap().2.body.as_deref(),Some(&[2,3][..]));


    }

    #[test]
    fn host_fetch_headers_priority_and_local_integrity() {
        use crate::embedding::FetchPriority::{Auto, High, Low};
        let mut f = host_fetch_fixture();
        f.script(POLICY_PROBES);
        f.script(r#"
            const plain = new Request('https://site.test/', {priority:'high'});
            const clone = plain.clone();
            function noDefaults(r) { return ['accept','accept-language','user-agent','content-length'].every(n=>!r.headers.has(n)) }
            check(noDefaults(plain), 'headers before fetch');
            fetch(plain);
            check(noDefaults(plain) && noDefaults(clone) && noDefaults(plain.clone()), 'headers after fetch');
            fetch(plain, {priority:'low',method:'POST',body:'hi',headers:{
                'Accept-Language':'*','Accept':'text/plain','User-Agent':'mine','Content-Length':'500'
            }});
            fetch('https://site.test/', {priority:'high',method:'POST',keepalive:true});
            let rejected; fetch(plain,{priority:'urgent'}).catch(e=>rejected=e.name); __fsDrain();
            check(rejected==='TypeError','invalid priority');
            const hash='sha256-ungWv48Bz+pBQUDeXa4iI7ADYaOWF3qctBD/YfIAFa0=';
            const wrong='sha256-2SmKENGwc1g33EvYXaxkGw887yekfl1TpU8vP1svz/o=';
            const url=URL.createObjectURL(new Blob(['ab','c']));
            async function verify() {
                for(const u of [url,'data:,a%62c']) {
                    for(const integrity of ['sha512-! '+hash, wrong+'\t'+hash, 'sha512-!!! unknown-x',hash+'?v']) {
                        check(await (await fetch(u,{integrity})).text()==='abc','integrity acceptance');
                    }
                    let bad;try{await fetch(u,{integrity:wrong})}catch(e){bad=e.name}
                    check(bad==='TypeError','integrity mismatch');
                }
                globalThis.done=true;
            }
            verify();__fsDrain();check(globalThis.done===true,'local verification');URL.revokeObjectURL(url);
        "#);
        let p=f.store.data().fetch_probe.as_ref().unwrap();
        assert_eq!(p.starts.len(),3);
        assert_eq!([p.starts[0].2.priority,p.starts[1].2.priority,p.starts[2].2.priority], [Auto,Low,High]);
        assert!(p.starts[2].2.keepalive && !p.starts[1].2.keepalive);
        assert!(p.starts[0].2.headers.is_empty() && p.starts[2].2.headers.is_empty());
        assert_eq!(p.starts[1].2.headers, ["accept","text/plain","accept-language","*",
            "content-type","text/plain;charset=UTF-8","user-agent","mine"]);
    }

    #[test]
    fn host_fetch_document_schemes() {
        use crate::embedding::{deliver_fetch, retire_fetches, FetchEvent, FetchKind, FetchReply};
        let mut f = host_fetch_fixture();
        f.script(POLICY_PROBES);
        let child = f.prepared_child(222);
        f.expose("frame", child);
        let probe = f.store.data_mut().fetch_probe.as_mut().unwrap();
        probe.bases.insert(222, "file:///tmp/site/index.html".into());
        f.script(r#"
            globalThis.failure = undefined;
            frame.fetch('data.json').catch(e => failure = e.name);
            __fsDrain(); check(failure === 'TypeError', 'default refusal');
        "#);
        let probe = f.store.data_mut().fetch_probe.as_mut().unwrap();
        assert!(probe.starts.is_empty());
        probe.extra_scheme_realm = Some(222);
        f.script(r#"
            check(new frame.Request('file:///x').url === 'file:///x', 'file Request');
            frame.fetch('data.json', {referrer: './from'}).then(r => globalThis.kind = r.type);
            globalThis.ac = new AbortController();
            frame.fetch('APP://assets:25/item#fragment', {method:'POST', body:'yes', signal:ac.signal})
                .catch(e => globalThis.why = e);
            function refused(p) {
                let reason; p.catch(e => reason = e.name); __fsDrain();
                check(reason === 'TypeError', 'refused before dispatch');
            }
            refused(fetch('file:///parent'));
            refused(frame.fetch('about:blank'));
            refused(frame.fetch('javascript:void(0)'));
            refused(frame.fetch('http://assets:25/item'));
            refused(frame.fetch('app://assets/large', {method:'POST', body:'12345'}));
            refused(frame.fetch('app://assets/body', {method:'GET', body:'x'}));
            frame.fetch('app:pending');
        "#);
        let p = f.store.data().fetch_probe.as_ref().unwrap();
        assert_eq!(p.scheme_checks.borrow().as_slice(), &[(222,"file".into()), (222,"file".into()), (222,"app".into()),
                            (111,"file".into()), (222,"app".into())]);
        assert_eq!(p.starts.len(), 3);
        let (realm, file_id, file) = &p.starts[0];
        assert_eq!((*realm,file.url.as_str(),file.referrer.as_str()), (222,"file:///tmp/site/data.json","file:///tmp/site/from"));
        assert_eq!((file.mode.as_str(),file.credentials.as_str()), ("cors","same-origin"));
        let (realm, app_id, app) = &p.starts[1];
        assert_eq!((*realm,app.url.as_str(),app.body.as_deref()), (222,"app://assets:25/item",Some(&b"yes"[..])));
        let (file_id, app_id, retired_id) = (*file_id, *app_id, p.starts[2].1);
        deliver_fetch(&mut f.store, file_id, FetchReply::Complete(fetch_head(FetchKind::Opaque), None)).unwrap();
        f.script("ac.abort('bye'); __fsDrain(); check(kind==='opaque' && why==='bye','host result and abort')");
        assert_eq!(retire_fetches(&mut f.store,222).unwrap(), 1);
        let events = &f.store.data().fetch_probe.as_ref().unwrap().events;
        assert!(events.contains(&(222,app_id,FetchEvent::Aborted)));
        assert!(events.contains(&(222,retired_id,FetchEvent::Retired)));
    }

    #[test]
    fn host_fetch_body_source_survives_buffering_and_clone() {
        let mut f = host_fetch_fixture();
        f.store.data_mut().fetch_probe.as_mut().unwrap().limit = 4096;
        f.script(r#"
            function init(body) {return {method:'POST', duplex:'half', body}}
            const url='https://upload.test/';
            function send(path,body) {fetch(url+path,init(body));__fsDrain()}
            function stream(){return new ReadableStream({start(c){c.enqueue(new Uint8Array([42]));c.close()}})}
            fetch(url+'none');
            send('string','a'); send('view',new Uint8Array([1])); send('buffer',new ArrayBuffer(1));
            send('blob',new Blob(['a'])); const form=new FormData();form.append('a','b');send('form',form);
            send('params',new URLSearchParams('a=b')); send('stream',stream());
            const known=new Request(url+'known-clone',init('a')); known.body; fetch(known.clone());__fsDrain();
            const unknown=new Request(url+'stream-clone',init(stream())); fetch(unknown.clone());__fsDrain();
            send('explicit-stream',new Request(url,init('a')).body);
            send('stream-upload',stream());
        "#);
        let p = f.store.data().fetch_probe.as_ref().unwrap();
        let seen: Vec<_> = p.starts.iter().map(|(_,_,r)| {
            (r.url.strip_prefix("https://upload.test/").unwrap(), r.body_source_is_stream, r.streaming_body)
        }).collect();
        assert_eq!(seen, [
            ("none",false,false), ("string",false,false), ("view",false,false), ("buffer",false,false),
            ("blob",false,false), ("form",false,false), ("params",false,false), ("stream",true,false),
            ("known-clone",false,false), ("stream-clone",true,false), ("explicit-stream",true,false),
            ("stream-upload",true,true),
        ]);
    }

    #[test]
    fn host_fetch_document_base() {
        let mut f = host_fetch_fixture();
        f.script(POLICY_PROBES);
        let child = f.prepared_child(222);
        f.expose("frame", child);
        let bases = &mut f.store.data_mut().fetch_probe.as_mut().unwrap().bases;
        bases.insert(111, "https://parent.test/root/".into());
        bases.insert(222, "https://child.test/docs/page".into());
        let old = f.enter(child);
        f.script("globalThis.relative=function(){return fetch('child.json')}");
        f.call("func/fs_realm_restore", &[old]);
        f.script(r#"
            check(new Request('data.json').url==='https://parent.test/root/data.json','parent base');
            check(new frame.Request('data.json').url==='https://child.test/docs/data.json','borrowed Request');
            check(frame.Response.redirect('/next').headers.get('location')==='https://child.test/next','redirect base');
            check(new Request('https://x.test',{referrer:'../from'}).referrer==='https://parent.test/from','referrer');
            frame.relative(); fetch('/api');
        "#);
        let probe=f.store.data_mut().fetch_probe.as_mut().unwrap();
        assert_eq!(probe.base_calls.get(),6);
        assert_eq!(probe.starts[0].2.url,"https://child.test/docs/child.json");
        assert_eq!(probe.starts[1].2.url,"https://parent.test/api");
        probe.bases.insert(111,"https://new.test/path/".into());
        f.script(r#"check(new Request('data.json').url==='https://new.test/path/data.json','changed base');
            new Request('https://absolute.test');try{new Request('https://[invalid')}catch(e){}
            Response.redirect('https://absolute.test/');"#);
        let probe=f.store.data_mut().fetch_probe.as_mut().unwrap();
        assert_eq!(probe.base_calls.get(),7);
        probe.bases.insert(111,"bad base".into());
        f.script("let bad=false;try{new Request('x')}catch(e){bad=e instanceof TypeError}check(bad,'invalid base')");
    }

    #[test]
    fn host_fetch_realm_dispatch_and_responses() {
        use crate::embedding::{deliver_fetch, FetchKind::*, FetchReply::*};
        let mut f=host_fetch_fixture();
        f.script(POLICY_PROBES);
        let child=f.prepared_child(222);
        f.expose("other",child);
        let old=f.enter(child);
        f.script("check(typeof JAWSM.setFetchHandler==='undefined','child setter');check(fetch.toString().includes('[native code]'),'fetch source');globalThis.foreignFetch=function(){return fetch('https://child.test')};globalThis.back=function(callback){return callback()};");
        f.call("func/fs_realm_restore",&[old]);
        f.script(r#"
            check(typeof JAWSM.setFetchHandler==='undefined','parent setter');
            JAWSM.setFetchHandler=function(){throw Error('replacement')};
            globalThis.out=[];
            function collect(p){p.then(async function(r){const clone=r.clone();
                const line=[r.type,r.status,r.statusText,r.ok,r.url,r.redirected,r.headers.get('x-visible'),r.headers.has('set-cookie'),r.body===null,await clone.text()].join('|');
                out.push(line)},function(e){out.push(e.name)})}
            collect(other.fetch('https://child.test/post',{method:'POST',body:'ü',credentials:'include'}));
            collect(other.foreignFetch());
            collect(other.back(function(){return fetch('https://parent.test')}));
            collect(fetch('https://redirect.test')); collect(fetch('https://error.test'));
            check(out.length===0,'pending');
        "#);
        let starts=std::mem::take(&mut f.store.data_mut().fetch_probe.as_mut().unwrap().starts);
        assert_eq!(starts.iter().map(|e|e.0).collect::<Vec<_>>(),[222,222,111,111,111]);
        assert_eq!(starts[0].2.body.as_deref(),Some("ü".as_bytes()));
        assert_eq!(starts[0].2.credentials,"include");
        for ((_,id,_),kind) in starts.into_iter().zip([Some(Basic),Some(Cors),Some(Opaque),Some(OpaqueRedirect),None]){
            let reply=kind.map_or(NetworkError,|k|Complete(fetch_head(k),Some(b"hi")));
            assert!(deliver_fetch(&mut f.store,id,reply).unwrap());
            assert!(!deliver_fetch(&mut f.store,id,NetworkError).unwrap());
            f.call("page_jobs",&[]);
        }
        f.script(r#"
            check(out[0]==='basic|201|Created|true|https://answer.test/final|true|yes|false|false|hi','basic '+out);
            check(out[1]==='cors|201|Created|true|https://answer.test/final|true|yes|false|false|hi','cors '+out);
            check(out[2]==='opaque|0||false||false||false|true|','opaque '+out);
            check(out[3]==='opaqueredirect|0||false|https://answer.test/final|true||false|true|','redirect '+out);
            check(out[4]==='TypeError','error '+out);
        "#);
    }

    #[test]
    fn host_fetch_streams_abort_retire_and_local_policy() {
        use crate::embedding::{FetchEvent, FetchKind::Basic, FetchReply::*, deliver_fetch, retire_fetches};
        let mut f=host_fetch_fixture();
        f.script(POLICY_PROBES);
        f.script(r#"
            globalThis.events=[];
            function opened(){
                globalThis.ac=new AbortController();
                fetch('https://stream.test',{signal:ac.signal}).then(function(r){globalThis.res=r},e=>events.push(e.name))
            }
            opened();
        "#);
        let id=f.store.data().fetch_probe.as_ref().unwrap().starts[0].1;
        assert!(deliver_fetch(&mut f.store,id,Head(fetch_head(Basic))).unwrap());
        f.call("page_jobs",&[]);
        assert!(deliver_fetch(&mut f.store,id,Chunk(b"no credit")).is_err());
        f.script("globalThis.reader=res.body.getReader();reader.read().then(r=>events.push(r.value[0]));__fsDrain()");
        assert_eq!(f.store.data().fetch_probe.as_ref().unwrap().events.last(),Some(&(111,id,FetchEvent::Pull(65536))));
        assert!(deliver_fetch(&mut f.store,id,Chunk(&[42])).unwrap());
        f.call("page_jobs",&[]);
        f.script("check(events.join()==='42','chunk');reader.read().then(r=>events.push(r.done));__fsDrain()");
        assert!(deliver_fetch(&mut f.store,id,End).unwrap());
        f.call("page_jobs",&[]);
        f.script("check(events.join()==='42,true','end');opened();ac.abort();__fsDrain()");
        let id=f.store.data().fetch_probe.as_ref().unwrap().starts.last().unwrap().1;
        assert_eq!(f.store.data().fetch_probe.as_ref().unwrap().events.last(),Some(&(111,id,FetchEvent::Aborted)));
        assert!(!deliver_fetch(&mut f.store,id,NetworkError).unwrap());
        f.script("check(events.pop()==='AbortError','abort');opened()");
        let id=f.store.data().fetch_probe.as_ref().unwrap().starts.last().unwrap().1;
        deliver_fetch(&mut f.store,id,Head(fetch_head(Basic))).unwrap();f.call("page_jobs",&[]);
        f.script("ac.abort('after head');res.text().catch(e=>events.push(e));__fsDrain();check(events.pop()==='after head','body abort');opened()");
        assert_eq!(f.store.data().fetch_probe.as_ref().unwrap().events.last(),Some(&(111,id,FetchEvent::Aborted)));
        let id=f.store.data().fetch_probe.as_ref().unwrap().starts.last().unwrap().1;
        deliver_fetch(&mut f.store,id,Head(fetch_head(Basic))).unwrap();f.call("page_jobs",&[]);
        f.script("res.body.cancel();__fsDrain();opened()");
        assert_eq!(f.store.data().fetch_probe.as_ref().unwrap().events.last(),Some(&(111,id,FetchEvent::Cancelled)));
        let id=f.store.data().fetch_probe.as_ref().unwrap().starts.last().unwrap().1;
        deliver_fetch(&mut f.store,id,Head(fetch_head(Basic))).unwrap();f.call("page_jobs",&[]);
        f.script("res=undefined;ac=undefined;");
        for _ in 0..4{f.store.gc(None).unwrap();f.call("page_jobs",&[]);}
        assert_eq!(f.store.data().fetch_probe.as_ref().unwrap().events.last(),Some(&(111,id,FetchEvent::Collected)));

        let child=f.prepared_child(222);f.expose("child",child);
        f.store.data_mut().fetch_probe.as_mut().unwrap().deny_local=Some(222);
        f.script(r#"
            globalThis.blobURL=URL.createObjectURL(new Blob(['local']));
            child.fetch('data:,private').catch(e=>events.push(e.name));
            child.fetch(blobURL).catch(e=>events.push(e.name));
            fetch(blobURL).then(r=>r.text()).then(t=>events.push(t));
            fetch('https://too-large.test',{method:'POST',body:'12345'}).catch(e=>events.push(e.name));
            __fsDrain();
            check(events.slice(-4).sort().join()==='TypeError,TypeError,TypeError,local','local policy/buffer bound '+events);
            child.fetch('https://retire.test').then(()=>events.push('ran'),()=>events.push('ran'));
            opened();
        "#);
        let starts=&f.store.data().fetch_probe.as_ref().unwrap().starts;
        let child_id=starts[starts.len()-2].1;let parent_id=starts.last().unwrap().1;
        assert_eq!(retire_fetches(&mut f.store,222).unwrap(),1);
        assert!(!deliver_fetch(&mut f.store,child_id,NetworkError).unwrap());
        assert!(deliver_fetch(&mut f.store,parent_id,NetworkError).unwrap());
        f.call("page_jobs",&[]);
        f.script("check(events.indexOf('ran')===-1,'retired callbacks');check(events.pop()==='TypeError','live parent')");
    }
    #[test]
    fn host_fetch_cross_document_blobs() {
        let mut f = host_fetch_fixture();
        f.script(POLICY_PROBES);
        let child = f.prepared_child(222);
        f.expose("frame", child);
        f.script(r#"
            globalThis.parentURL=URL.createObjectURL(new Blob(['parent']));
            globalThis.childURL=frame.URL.createObjectURL(new frame.Blob(['child']));
            globalThis.otherURL=frame.URL.createObjectURL(new frame.Blob(['other']));
            globalThis.out=[];
            function read(p){p.then(r=>r.text()).then(s=>out.push(s),e=>out.push(e.name))}
            read(fetch(childURL));__fsDrain();check(out.pop()==='TypeError','default denial');
        "#);
        f.store.data_mut().fetch_probe.as_mut().unwrap().share_blobs=true;
        f.script(r#"
            read(fetch(childURL+'#part',{headers:{range:'bytes=1-3'}}));__fsDrain();
            check(out.pop()==='hil','parent reads child range');
            read(frame.fetch(parentURL));__fsDrain();check(out.pop()==='parent','child reads parent');
            frame.URL.revokeObjectURL(childURL);
            read(fetch(childURL));__fsDrain();check(out.pop()==='TypeError','revocation');
            read(fetch(otherURL));__fsDrain();check(out.pop()==='other','sibling registration');
        "#);
        let p=f.store.data().fetch_probe.as_ref().unwrap();
        let checks=p.blob_checks.borrow();
        assert_eq!(checks.iter().map(|(a,_,b)|(*a,*b)).collect::<Vec<_>>(),[(111,222),(111,222),(222,111),(111,222)]);
        assert!(checks[1].1.ends_with("#part"));
        drop(checks);
        crate::embedding::retire_fetches(&mut f.store,222).unwrap();
        f.script("read(fetch(otherURL));__fsDrain();check(out.pop()==='TypeError','retired owner')");
    }

    #[test]
    fn retired_host_fetch_releases_child_realm() {
        use crate::embedding::{deliver_fetch,FetchKind,FetchReply,retire_fetches};
        use wasmtime::{RootScope,Val};
        let mut f=host_fetch_fixture();
        let runtime=f.runtime;
        f.script("function startInChild(child){globalThis.frameBlob=child.URL.createObjectURL(new child.Blob(['frame']));child.fetch('https://pending.test');child.fetch('https://unread.test').then(r=>{globalThis.hadHead=true});child.fetch('https://child.test/stream-upload',{method:'POST',duplex:'half',body:new child.ReadableStream({cancel(){throw Error('retire callback')}},{highWaterMark:0})})}");
        f.script("function registerOnly(child){globalThis.orphanURL=child.URL.createObjectURL(new child.Blob(['orphan']))}");
        let parent=f.global();let start=f.get(parent,"startInChild");let register=f.get(parent,"registerOnly");
        let ty=runtime.get_global(&mut f.store,"global/fs_realm").unwrap().ty(&f.store);
        let ty=f.store.gc_heap_type_id(ty.content().as_ref().unwrap().heap_type()).unwrap();
        for (key, callback) in [(222,start),(333,register)] {
            let mut s=RootScope::new(&mut f.store);
            let child=crate::embedding::create_realm(&mut s,runtime,key).unwrap();
            let args=runtime.get_typed_func::<_,Option<wasmtime::Rooted<wasmtime::AnyRef>>>(&mut s,"func/create_arguments_1").unwrap().call(&mut s,child).unwrap();
            runtime.get_func(&mut s,"func/call_function").unwrap().call(&mut s,&[callback,Val::null_any_ref(),Val::AnyRef(args),Val::null_any_ref()],&mut[Val::null_any_ref()]).unwrap();
        }
        let starts=&f.store.data().fetch_probe.as_ref().unwrap().starts;
        assert_eq!(starts.len(),3);let second=starts[1].1;let upload=starts[2].1;
        assert!(crate::embedding::pull_fetch_upload(&mut f.store,upload,1).unwrap());
        deliver_fetch(&mut f.store,second,FetchReply::Head(fetch_head(FetchKind::Basic))).unwrap();
        f.call("page_jobs",&[]);
        f.script("if(!globalThis.hadHead)throw Error('missing head')");
        assert_eq!(retire_fetches(&mut f.store,222).unwrap(),3);
        for _ in 0..3{f.store.gc(None).unwrap();f.call("page_jobs",&[]);}
        f.store.gc(None).unwrap();
        let rows=f.store.gc_heap_object_statistics().unwrap();
        assert_eq!(rows.iter().find(|r|r.0==ty).map_or(0,|r|r.1),1,"{:?}",f.store.gc_retaining_paths(ty,&[]).unwrap());
    }
    #[test]
    fn host_fetch_byob_and_terminal_before_first_read() {
        use crate::embedding::{deliver_fetch,FetchEvent,FetchKind::Basic,FetchReply::*};
        let mut f=host_fetch_fixture();
        f.script("function check(x,m){if(!x)throw Error(m)};function begin(){fetch('https://read.test').then(r=>globalThis.r=r)};begin()");
        for (i,fail) in [false,true].into_iter().enumerate() {
            let id=f.store.data().fetch_probe.as_ref().unwrap().starts[i].1;
            deliver_fetch(&mut f.store,id,Head(fetch_head(Basic))).unwrap();
            deliver_fetch(&mut f.store,id,if fail {NetworkError}else{End}).unwrap();
            f.call("page_jobs",&[]);
            f.script("globalThis.text=undefined;r.text().then(t=>text=t,e=>text=e.name);__fsDrain()");
            f.script(if fail{"check(text==='TypeError','early failure');begin()"}else{"check(text==='','early EOF');begin()"});
        }
        let id=f.store.data().fetch_probe.as_ref().unwrap().starts.last().unwrap().1;
        deliver_fetch(&mut f.store,id,Head(fetch_head(Basic))).unwrap();
        f.call("page_jobs",&[]);
        f.script("globalThis.reader=r.body.getReader({mode:'byob'});function read(){reader.read(new Uint8Array(3)).then(item=>text=[item.done,item.value.length,item.value[0]].join('|'))};read();__fsDrain()");
        assert_eq!(f.store.data().fetch_probe.as_ref().unwrap().events.last(),Some(&(111,id,FetchEvent::Pull(3))));
        assert!(deliver_fetch(&mut f.store,id,Chunk(b"four")).is_err());
        deliver_fetch(&mut f.store,id,Chunk(b"ab")).unwrap();f.call("page_jobs",&[]);
        f.script("check(text==='false|2|97','BYOB chunk '+text);read();__fsDrain()");
        deliver_fetch(&mut f.store,id,End).unwrap();f.call("page_jobs",&[]);
        f.script("check(text==='true|0|','BYOB end '+text)");
    }

    #[test]
    fn realm_policy_browser_jawsm_services_are_agent_wide() {
        let mut f=PolicyFixture::with_options(crate::JavascriptOptions {
            web_performance:Some(true),web_navigator:Some(true),web_events:Some(true),web_abort:Some(true),web_timers:Some(true),web_fetch:Some(true),web_headers:Some(true),web_blob:Some(true),web_form_data:Some(true),..Default::default()
        });
        f.script(POLICY_PROBES);
        let root=f.global();
        let child=f.prepared_child(222);
        f.expose("other",child);
        let previous=f.enter(child);
        f.expose("other",root);
        f.script("void navigator;void performance;void Event;void AbortController;void fetch;");
        f.call("func/fs_realm_restore",&[previous]);
        f.script("void navigator;void performance;void Event;void AbortController;void fetch;check(typeof JAWSM.setUserAgent==='function','UA setter');check(typeof JAWSM.setPerformanceClock==='function','clock setter');check(typeof JAWSM.webEventHooks==='function','event setter');check(typeof JAWSM.setAbortTimeout==='function','timer setter');check(typeof JAWSM.setFetchHandler==='function','fetch setter');JAWSM.setUserAgent('Parent'); JAWSM.setPerformanceClock({now:function(){return 123},timeOrigin:1000}); JAWSM.webEventHooks({now:function(){return 55}}); globalThis.canceledTimers=0; JAWSM.setAbortTimeout(function(){return function(){globalThis.canceledTimers++}});globalThis.parentTimer=setTimeout(function(){},1000000); JAWSM.setFetchHandler(function(){return Promise.resolve({status:201,body:new Uint8Array([65])})});");
        let previous=f.enter(child);
        f.script("check(navigator.userAgent==='Parent','shared UA');check(performance.now()===123 && performance.timeOrigin===1000,'shared clock');clearTimeout(other.parentTimer);check(other.canceledTimers===1,'shared timer cancellation');fetch('https://example.test').then(function(r){globalThis.fetchPolicyStatus=r.status});__fsDrain();check(fetchPolicyStatus===201,'shared fetch handler');JAWSM.setUserAgent('Child');JAWSM.setPerformanceClock({now:function(){return 456},timeOrigin:2000});JAWSM.setFetchHandler(function(){return Promise.resolve({status:202,body:new Uint8Array([66])})});");
        f.call("func/fs_realm_restore",&[previous]);
        f.script("check(navigator.userAgent==='Child','replace UA');check(performance.now()===456 && performance.timeOrigin===2000,'replace clock');fetch('https://example.test').then(function(r){globalThis.fetchPolicyStatus=r.status});__fsDrain();check(fetchPolicyStatus===202,'replace fetch');JAWSM.setFetchHandler(null);JAWSM.setPerformanceClock(null);JAWSM.webEventHooks(null);JAWSM.setAbortTimeout(null);");
    }

}
