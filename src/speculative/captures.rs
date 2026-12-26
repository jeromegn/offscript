//! Live reads of captured bindings in optimized Tier 0 bodies.
//!
//! A binding is a pair of entries in the environment that declares it, and
//! every closure over it reads that pair. The value is therefore loaded from
//! the environment on each activation and never kept in the unit. Within an
//! activation's region nothing can assign or initialize it (`Step::Reuse`).
//!
//! Every miss leaves before the read, for the interpreter's read of the same
//! instruction: it throws for an uninitialized binding, follows and fills an
//! import's cached slot, and finds a binding that is not where the site said.
use super::{Frame, Plan, State, Step};
use tarnik_ast::{WasmType as T, WatFunction, WatInstruction as W, WatModule};

/// The binding at a slot, or the uninitialized marker if the slot does not
/// hold an initialized binding of that name.
const READ: &str = "fs_spec_binding";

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
/// `$spec_deopt`. `pc` is the offset of the read from its record.
#[allow(clippy::too_many_arguments)]
pub(super) fn read(
    f: &mut WatFunction,
    state: &mut State,
    frame: &Frame,
    pc: u32,
    hops: u16,
    slot: u16,
    named: bool,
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
    if named {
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
    let imports = ["$ModuleImport", "$BindingMetadata"]
        .into_iter()
        .all(|name| module.get_type_by_name(name).is_some());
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
