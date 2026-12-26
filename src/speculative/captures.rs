//! Live reads of captured bindings in optimized Tier 0 bodies.
//!
//! A binding is a pair of entries in the environment that declares it, and
//! every closure over it reads that pair. The value is therefore loaded from
//! the environment on each activation and never kept in the unit. Within an
//! activation's region nothing can assign or initialize it (`Step::Reuse`).
//!
//! A failed checked read exits before the operation. The ordinary path
//! throws for an uninitialized binding, follows and fills an import's cached
//! slot, or finds a binding that moved.
//!
//! # Proven positions
//!
//! With `speculation::fast_captures`, a named read in an extended plan can
//! skip repeated name checks on one environment. It remembers the position.
//! Assignments, the TDZ and an exporter's changes remain visible.
//!
//! The position of a binding found in an environment is final:
//!
//! - Environments other than a global one only append bindings, and nothing
//!   gives an entry another name. The exception is a binding that sloppy eval
//!   code declared, which `delete` removes, moving later entries down. No
//!   position after one is proven. Those before it are not affected, because
//!   a binding is only ever added at the end.
//! - Global environments also delete, and every one has no parent. None is
//!   proven, whichever realm it belongs to.
//! - Linking gives an import its `$ModuleImport` before any code of the module
//!   runs, and the exporter's environment is a module's: strict code, or a
//!   Wasm instance's fixed exports, so nothing there is deletable.
//!
//! A proof is an environment in a global of the unit, which one pointer
//! comparison checks. The unit belongs to one store, so workers share none.
//! The collector clears the unit's group together. Minor collections may
//! skip groups with only old references. Up to two environments per site and
//! one prefix per unit can thus remain reachable until a major collection.
use super::{Frame, Plan, State, Step};
use crate::dynamic::VARIABLE_DELETABLE as DELETABLE;
use std::collections::BTreeSet;
use tarnik_ast::{Global, WasmType as T, WatFunction, WatInstruction as W, WatModule};

/// The binding at a slot, or the uninitialized marker if the slot does not
/// hold an initialized binding of that name.
const READ: &str = "fs_spec_binding";

/// The environment that owns the binding at a slot and will keep it there, or
/// null. `LOCATED` then has the index of its value.
const LOCATE: &str = "fs_spec_locate";
const LOCATED: &str = "$fs_spec_located";

/// `dynamic::unit_gc_caches` registers globals with this prefix to be set to
/// null by a collection. They must be mutable, nullable references.
const PROOF: &str = jawsm::CLASS_SELF_PREFIX;

/// Try eight fills, including after a collection. Then probe again only
/// after 1,024 checked reads. Hits never touch the counter.
const INITIAL_FILLS: i32 = 8;
const RETRY_AFTER: i32 = 1024;
/// Leave unusually deep prefixes to the constant-time checked read.
const MAX_PREFIX: u16 = 1024;

pub(super) fn named(plan: &Plan) -> bool {
    plan.steps
        .iter()
        .any(|(_, op)| matches!(op, Step::Captured { named: true, .. }))
        || plan
            .inline
            .iter()
            .map(|callee| &callee.1)
            .chain(plan.extension.iter().flatten().map(|(_, callee)| callee))
            .any(named)
}

/// Leaves the binding in `target` and an empty stack, or branches to
/// `$spec_deopt`. `pc` is the offset of the read from its record. `proven`
/// lets a named read keep its position; it needs `declare` after emission.
#[allow(clippy::too_many_arguments)]
pub(super) fn read(
    f: &mut WatFunction,
    state: &mut State,
    frame: &Frame,
    pc: u32,
    hops: u16,
    slot: u16,
    named: bool,
    proven: bool,
    target: &str,
) -> Vec<W> {
    // A parent found by an earlier read stays valid for the whole region.
    let mut walk = String::new();
    let mut scope = frame.scope.clone();
    for depth in 1..=hops {
        let parent = format!("$spec_parent{depth}_{}", &frame.scope[1..]);
        if state.first(&parent) {
            f.add_local_exact(parent.clone(), T::ref_null("$Scope"));
            walk += &format!(
                "local.get {scope} struct.get $Scope $parent br_on_null $spec_deopt
                 local.set {parent} "
            );
        }
        scope = parent;
    }
    let mut code = Vec::new();
    if named && proven && slot <= MAX_PREFIX {
        if !walk.is_empty() {
            code.push(raw(&walk));
        }
        position(f, state.unit, &mut code, frame, pc, &scope, slot, target);
        code.push(W::local_get(target));
    } else if named {
        code.push(raw(&format!(
            "{walk} local.get {scope} ref.as_non_null i32.const {slot}
             local.get {} i32.load offset={}",
            frame.record,
            pc + 1
        )));
        code.push(W::call(format!("${READ}")));
    } else {
        // Placement fixed this layout, as for the interpreter's `ReadSlot`.
        code.push(raw(&format!(
            "{walk} local.get {scope} struct.get $Scope $entries
             i32.const {} array.get $EntriesArray",
            u32::from(slot) * 2 + 1
        )));
    }
    // null, true and false are other i31 values; the marker is 4.
    code.push(raw(&format!(
        "local.tee {target} ref.test (ref i31)
         if
           local.get {target} ref.cast (ref i31) i31.get_u i32.const 4 i32.eq br_if $spec_deopt
         end"
    )));
    code
}

/// The globals of one read. `target` names a value of the region, which one
/// instruction sets, and the unit has one region for each function.
struct Site {
    /// The environment the name was resolved in.
    scope: String,
    /// The environment holding the value (the exporter for an import).
    owner: String,
    index: String,
    attempts: String,
}

impl Site {
    fn new(unit: u32, target: &str) -> Self {
        let name = format!("{unit}_{}", target.trim_start_matches("$spec_"));
        Self {
            scope: format!("{PROOF}spec_{name}_scope"),
            owner: format!("{PROOF}spec_{name}_owner"),
            index: format!("$spec_index_{name}"),
            attempts: format!("$spec_attempts_{name}"),
        }
    }
}

/// Both kinds of hit use one identity check and a live load. Nothing
/// allocates between the comparison and load, so a collection cannot clear
/// the owner after a match. The collector always clears the pair together.
#[allow(clippy::too_many_arguments)]
fn position(
    f: &mut WatFunction,
    unit: u32,
    out: &mut Vec<W>,
    frame: &Frame,
    pc: u32,
    scope: &str,
    slot: u16,
    target: &str,
) {
    const FOUND: &str = "$spec_owner";
    f.add_local_exact(FOUND, T::ref_null("$Scope"));
    let site = Site::new(unit, target);
    let binding = || {
        [
            W::local_get(scope),
            W::RefAsNonNull,
            W::i32_const(slot.into()),
            W::local_get(frame.record.clone()),
            raw(&format!("i32.load offset={}", pc + 1)),
        ]
    };

    use crate::guard_stats;
    let mut find = Vec::with_capacity(if guard_stats::enabled() { 40 } else { 28 });
    if guard_stats::enabled() {
        find.extend(guard_stats::count("capture_read"));
    }
    find.extend([
        W::local_get(scope),
        W::global_get(site.scope.clone()),
        W::RefEq,
        W::br_if("$spec_load"),
    ]);
    if guard_stats::enabled() {
        find.extend(guard_stats::count("capture_miss"));
    }
    find.extend([
        W::global_get(site.attempts.clone()),
        W::i32_const(INITIAL_FILLS),
        W::I32GeU,
        W::r#if(
            vec![
                W::global_get(site.attempts.clone()),
                W::i32_const(INITIAL_FILLS + RETRY_AFTER - 1),
                W::I32GeU,
                W::r#if(
                    vec![
                        W::i32_const(INITIAL_FILLS - 1),
                        W::global_set(site.attempts.clone()),
                    ],
                    Some(vec![
                        W::global_get(site.attempts.clone()),
                        W::i32_const(1),
                        W::I32Add,
                        W::global_set(site.attempts.clone()),
                    ]),
                ),
                W::br("$spec_checked"),
            ],
            None,
        ),
    ]);
    find.extend(binding());
    find.extend([
        W::call(format!("${LOCATE}")),
        W::local_tee(FOUND),
        raw("ref.is_null"),
        W::r#if(
            vec![
                W::i32_const(INITIAL_FILLS),
                W::global_set(site.attempts.clone()),
                W::br("$spec_checked"),
            ],
            None,
        ),
        W::global_get(site.attempts.clone()),
        W::i32_const(1),
        W::I32Add,
        W::global_set(site.attempts),
        W::local_get(FOUND),
        W::global_set(site.owner.clone()),
        W::global_get(LOCATED),
        W::global_set(site.index.clone()),
        W::local_get(scope),
        W::global_set(site.scope),
    ]);
    if guard_stats::enabled() {
        find.extend(guard_stats::count("capture_fill"));
    }
    find.push(W::br("$spec_load"));
    let mut checked = vec![W::block("$spec_checked", Default::default(), find)];
    checked.extend(binding());
    checked.extend([
        W::call(format!("${READ}")),
        W::local_set(target),
        W::br("$spec_read"),
    ]);
    let load = vec![
        W::block("$spec_load", Default::default(), checked),
        W::global_get(site.owner),
        W::struct_get("$Scope", "$entries"),
        W::global_get(site.index),
        W::array_get("$EntriesArray"),
        W::local_set(target),
    ];
    out.push(W::block("$spec_read", Default::default(), load));
}

/// The globals that a region's proven reads use, for `declare`.
pub(super) fn sites(code: &[W], out: &mut BTreeSet<String>) {
    for op in code {
        if let W::GlobalGet(name) = op {
            let name = name.as_str();
            if ["$spec_index_", "$spec_attempts_"]
                .iter()
                .any(|prefix| name.starts_with(prefix))
                || name
                    .strip_prefix(PROOF)
                    .is_some_and(|rest| rest.starts_with("spec_"))
            {
                out.insert(name.to_owned());
            }
        }
        crate::instruction_facts::children(op, |list| sites(&list.borrow(), out));
    }
}

/// Declares `sites` and the helper that proves their positions.
pub(super) fn declare(module: &mut WatModule, sites: BTreeSet<String>) {
    if sites.is_empty() {
        return;
    }
    crate::guard_stats::install(module, &["capture_read", "capture_miss", "capture_fill"]);
    for name in sites {
        global(module, name);
    }
    locate(module);
}

/// A mutable cell of the unit: a cleared proof, or zero.
fn global(module: &mut WatModule, name: String) {
    let (ty, init) = if name.starts_with(PROOF) {
        let ty = T::ref_null("$Scope");
        (ty.clone(), W::ref_null(ty))
    } else {
        (T::I32, W::i32_const(0))
    };
    module.globals.insert(
        name.as_str().into(),
        Global {
            name,
            ty,
            mutable: true,
            init: vec![init],
        },
    );
}

/// Whether two types that only runtimes with modules have are there.
fn imports(module: &WatModule) -> bool {
    ["$ModuleImport", "$BindingMetadata"]
        .into_iter()
        .all(|name| module.get_type_by_name(name).is_some())
}

/// Finds what `READ` finds, and nothing whose position could change (see
/// above) or that is not initialized. A missing answer uses `READ`. This
/// changes only the unit's own cells and allocates nothing.
fn locate(module: &mut WatModule) {
    if module.get_function(LOCATE).is_some() {
        return;
    }
    // Entries before `count` of the environment `prefix` are not deletable.
    // That stays true, so the sites of one environment scan it only once.
    let (prefix, count) = (
        format!("{PROOF}spec_prefix"),
        "$fs_spec_prefix_count".to_owned(),
    );
    for name in [&prefix, &count, &LOCATED.to_owned()] {
        global(module, name.clone());
    }
    let imports = imports(module);
    let deletable = if imports {
        format!(
            "local.get $meta ref.test (ref $BindingMetadata) i32.eqz br_if $miss
             local.get $meta ref.cast (ref $BindingMetadata) struct.get $BindingMetadata $flags
             i32.const {DELETABLE} i32.and br_if $miss"
        )
    } else {
        "br $miss".into()
    };
    let live = "local.get $value ref.test (ref i31)
         if
           local.get $value ref.cast (ref i31) i31.get_u i32.const 4 i32.eq br_if $miss
         end";
    let import = if imports {
        format!(
            "local.get $meta ref.test (ref $BindingMetadata) i32.eqz br_if $miss
             local.get $meta ref.cast (ref $BindingMetadata) struct.get $BindingMetadata $key
             local.get $name i32.ne br_if $miss
             local.get $entries local.get $slot i32.const 1 i32.shl i32.const 1 i32.add
             array.get $EntriesArray local.tee $value ref.test (ref $ModuleImport) i32.eqz br_if $miss
             local.get $value ref.cast (ref $ModuleImport) local.tee $import
             struct.get $ModuleImport $scope local.tee $owner
             global.get $global_scope ref.eq br_if $miss
             local.get $import struct.get $ModuleImport $slot local.tee $slot
             i32.const 0 i32.lt_s br_if $miss
             local.get $owner struct.get $Scope $size local.get $slot i32.le_s br_if $miss
             local.get $owner struct.get $Scope $entries local.tee $entries
             local.get $slot i32.const 1 i32.shl array.get $EntriesArray local.tee $meta
             ref.test (ref i31) i32.eqz br_if $miss
             local.get $meta ref.cast (ref i31) i31.get_u i32.const 5 i32.shr_u
             local.get $import struct.get $ModuleImport $key i32.ne br_if $miss
             local.get $entries local.get $slot i32.const 1 i32.shl i32.const 1 i32.add
             array.get $EntriesArray local.tee $value ref.test (ref $ModuleImport) br_if $miss
             {live}
             local.get $slot i32.const 1 i32.shl i32.const 1 i32.add global.set {LOCATED}
             local.get $owner return"
        )
    } else {
        String::new()
    };
    let mut locals = vec![
        ("$entries", T::ref_null("$EntriesArray")),
        ("$meta", T::Anyref),
        ("$value", T::Anyref),
        ("$i", T::I32),
    ];
    if imports {
        locals.extend([
            ("$import", T::ref_null("$ModuleImport")),
            ("$owner", T::ref_null("$Scope")),
        ]);
    }
    // A negative size marks an object environment, which has no slots.
    crate::ecmascript::raw(
        module,
        LOCATE,
        &[
            ("$scope", T::r#ref("$Scope")),
            ("$slot", T::I32),
            ("$name", T::I32),
        ],
        Some(T::ref_null("$Scope")),
        &locals,
        &format!(
            "block $miss
           local.get $scope global.get $global_scope ref.eq br_if $miss
           local.get $scope struct.get $Scope $parent ref.is_null br_if $miss
           local.get $scope struct.get $Scope $size local.get $slot i32.le_s br_if $miss
           local.get $scope struct.get $Scope $entries local.tee $entries
           local.get $slot i32.const 1 i32.shl array.get $EntriesArray local.tee $meta
           ref.test (ref i31)
           if
             local.get $meta ref.cast (ref i31) i31.get_u i32.const 5 i32.shr_u
             local.get $name i32.ne br_if $miss
             local.get $entries local.get $slot i32.const 1 i32.shl i32.const 1 i32.add
             array.get $EntriesArray local.set $value
             {live}
             local.get $scope global.get {prefix} ref.eq
             if global.get {count} local.set $i end
             block $clean
               loop $next
                 local.get $i local.get $slot i32.ge_u br_if $clean
                 local.get $entries local.get $i i32.const 1 i32.shl array.get $EntriesArray
                 local.tee $meta ref.test (ref i31) i32.eqz
                 if {deletable} end
                 local.get $i i32.const 1 i32.add local.set $i
                 br $next
               end
             end
             local.get $scope global.set {prefix}
             local.get $i global.set {count}
             local.get $slot i32.const 1 i32.shl i32.const 1 i32.add global.set {LOCATED}
             local.get $scope return
           end
           {import}
         end
         ref.null $Scope"
        ),
    );
}

/// Add the unit's own copy of the check for sites whose position is only a
/// prediction. It has no effects: unlike `fs_scope_read` it neither throws,
/// calls a Wasm export's getter nor fills an import's cached slot.
pub(super) fn install(module: &mut WatModule) {
    if module.get_function(READ).is_some() {
        return;
    }
    // An import binding has boxed metadata and holds the exporter's
    // environment. As in `fs_scope_read`, its cached slot must still name
    // the exported binding, whose own marker is then returned.
    let imports = imports(module);
    let import = if imports {
        "local.get $meta ref.test (ref $BindingMetadata) i32.eqz br_if $miss
         local.get $meta ref.cast (ref $BindingMetadata) struct.get $BindingMetadata $key
         local.get $name i32.ne br_if $miss
         local.get $entries local.get $slot i32.const 1 i32.shl i32.const 1 i32.add
         array.get $EntriesArray local.tee $value ref.test (ref $ModuleImport) i32.eqz br_if $miss
         local.get $value ref.cast (ref $ModuleImport) local.tee $import
         struct.get $ModuleImport $scope local.set $scope
         local.get $import struct.get $ModuleImport $slot local.tee $slot
         local.get $scope struct.get $Scope $size i32.ge_u br_if $miss
         local.get $scope struct.get $Scope $entries local.tee $entries
         local.get $slot i32.const 1 i32.shl array.get $EntriesArray local.tee $meta
         ref.test (ref i31) i32.eqz br_if $miss
         local.get $meta ref.cast (ref i31) i31.get_u i32.const 5 i32.shr_u
         local.get $import struct.get $ModuleImport $key i32.ne br_if $miss
         local.get $entries local.get $slot i32.const 1 i32.shl i32.const 1 i32.add
         array.get $EntriesArray local.tee $value ref.test (ref $ModuleImport) br_if $miss
         local.get $value return"
    } else {
        ""
    };
    let mut locals = vec![
        ("$entries", T::ref_null("$EntriesArray")),
        ("$meta", T::Anyref),
        ("$value", T::Anyref),
    ];
    if imports {
        locals.push(("$import", T::ref_null("$ModuleImport")));
    }
    crate::ecmascript::raw(
        module,
        READ,
        &[
            ("$scope", T::r#ref("$Scope")),
            ("$slot", T::I32),
            ("$name", T::I32),
        ],
        Some(T::Anyref),
        &locals,
        &format!(
            "block $miss
           local.get $scope global.get $global_scope ref.eq br_if $miss
           local.get $slot local.get $scope struct.get $Scope $size i32.ge_u br_if $miss
           local.get $scope struct.get $Scope $entries local.tee $entries
           local.get $slot i32.const 1 i32.shl array.get $EntriesArray local.tee $meta
           ref.test (ref i31)
           if
             local.get $meta ref.cast (ref i31) i31.get_u i32.const 5 i32.shr_u
             local.get $name i32.ne br_if $miss
             local.get $entries local.get $slot i32.const 1 i32.shl i32.const 1 i32.add
             array.get $EntriesArray return
           end
           {import}
         end
         i32.const 4 ref.i31"
        ),
    );
}

fn raw(body: &str) -> W {
    W::Identifier(crate::allocator::flat_body(body))
}

#[cfg(test)]
mod tests {
    use super::super::Value;
    use super::*;

    fn text(hops: u16, proven: bool) -> (String, BTreeSet<String>) {
        let mut f = WatFunction::new("region");
        let frame = Frame {
            record: "$spec_record".into(),
            scope: "$parentScope".into(),
            base: 0,
            this: Value::Undefined,
            depth: 0,
        };
        let mut state = State {
            unit: 7,
            ..State::default()
        };
        let mut code = Vec::new();
        // Two bindings of one environment, as two callees are.
        for (n, slot) in [(0, 2), (3, 5)] {
            let target = format!("$spec_v{n}");
            code.extend(read(
                &mut f, &mut state, &frame, 36, hops, slot, true, proven, &target,
            ));
        }
        let mut globals = BTreeSet::new();
        sites(&code, &mut globals);
        f.set_body(code);
        (f.to_string(), globals)
    }

    #[test]
    fn a_proven_read_has_cells_of_its_own_and_keeps_the_checked_one() {
        let (code, globals) = text(0, true);
        assert_eq!(globals.len(), 8, "{globals:?}");
        assert_eq!(code.matches("call $fs_spec_locate").count(), 2, "{code}");
        // Both cooldown and an unprovable position use the original check.
        assert_eq!(code.matches("call $fs_spec_binding").count(), 2, "{code}");
        let first = code.find("call $").unwrap();
        assert!(code.find("ref.eq").unwrap() < first, "{code}");
        // A collection must clear every reference among the cells.
        for name in &globals {
            let word = name.starts_with("$spec_index_") || name.starts_with("$spec_attempts_");
            assert!(word || name.starts_with(jawsm::CLASS_SELF_PREFIX), "{name}");
        }
    }

    #[test]
    fn the_walk_is_shared_and_an_ordinary_read_has_no_cells() {
        let (code, _) = text(2, true);
        assert_eq!(code.matches("$Scope $parent").count(), 2, "{code}");
        let (code, globals) = text(2, false);
        assert!(globals.is_empty() && !code.contains("fs_spec_locate"));
        assert_eq!(code.matches("call $fs_spec_binding").count(), 2, "{code}");
    }
}
