//! Variable sites of module units.
//!
//! A module's top level is a generator whose environment the runtime linker
//! and namespace objects read by name (`fs_module_environment`), so the
//! binding passes leave it, and every reference to a module-scope binding,
//! name-keyed: `get_variable`, `fs_resolve_binding`,
//! `fs_get_binding_reference` and `fs_put_binding_reference` walk the
//! scope chain and hash the name at every Scope (about 290 instructions a
//! read). Module code is strict and has no `with`: nothing adds a binding
//! between a reference and the binding it resolves to, so the binding is
//! the same number of Scopes up, at the same slot, on every execution.
//! Each such call in the module's own functions takes a 4-byte cell after
//! the unit's data and the module runtime's cached entry
//! (`dynamic::module_variable_sites`), which validates the cell against
//! the slot's metadata before using it.
use anyhow::{Result, ensure};
use tarnik_ast::{WasmType as T, WatFunction, WatInstruction as W, WatModule, cursor::InstructionsCursor};

pub(crate) const CELL_BYTES: usize = 4;

/// The locals `WALK` uses.
pub(crate) fn locals() -> [(&'static str, T); 9] {
    [("$cache", T::I32), ("$hops", T::I32), ("$slot", T::I32), ("$flags", T::I32),
        ("$uninitialized", T::I32), ("$current", T::ref_null("$Scope")), ("$entries", T::ref_null("$EntriesArray")),
        ("$meta", T::Anyref), ("$value", T::Anyref)]
}

/// From `$scope` and a cell word in `$cache` (`(hops + 1) << 16 | slot`):
/// the binding's Scope in `$current`, its slot in `$slot`, its metadata
/// flags in `$flags`, its value in `$value`, and whether it is
/// uninitialized in `$uninitialized`; a branch to `$slow` when the cell
/// does not describe a binding of `$name` or its metadata is boxed (an
/// import binding's, `dynamic::install_module_runtime`, or one whose key or
/// flags do not fit an i31). The unit-local hits stay this small, so that
/// Wasmtime inlines them; the runtime's entries take `walk_boxed`.
pub(crate) const WALK: &str = "local.get $scope local.set $current
         local.get $cache i32.const 16 i32.shr_u i32.const 1 i32.sub local.set $hops
         block $found loop $up
           local.get $hops i32.eqz br_if $found
           local.get $current ref.as_non_null struct.get $Scope $parent local.tee $current ref.is_null br_if $slow
           local.get $hops i32.const 1 i32.sub local.set $hops br $up
         end end
         local.get $current global.get $global_scope ref.eq br_if $slow
         local.get $cache i32.const 65535 i32.and local.tee $slot
         local.get $current ref.as_non_null struct.get $Scope $size i32.ge_u br_if $slow
         local.get $current ref.as_non_null struct.get $Scope $entries local.tee $entries
         local.get $slot i32.const 1 i32.shl array.get $EntriesArray local.tee $meta
         ref.test (ref i31) i32.eqz br_if $slow
         local.get $meta ref.cast (ref i31) i31.get_u local.tee $flags i32.const 5 i32.shr_u local.get $name i32.ne br_if $slow
         local.get $entries ref.as_non_null local.get $slot i32.const 1 i32.shl i32.const 1 i32.add array.get $EntriesArray local.set $value
         local.get $value ref.test (ref i31)
         if local.get $value ref.cast (ref i31) i31.get_u i32.const 4 i32.eq local.set $uninitialized end";

/// `WALK` that also takes boxed metadata (an import binding's): its flags
/// in `$flags`, as an i31's low bits are.
pub(crate) fn walk_boxed() -> String {
    // Runtime cells reserve the sign bit for stable imported values.
    // Unit-local reads already forward every nonpositive cell here.
    let boxed = WALK.replacen("local.get $cache i32.const 16 i32.shr_u",
        "local.get $cache i32.const 16 i32.shr_u i32.const 32767 i32.and", 1)
        .replacen("ref.test (ref i31) i32.eqz br_if $slow
         local.get $meta ref.cast (ref i31) i31.get_u local.tee $flags i32.const 5 i32.shr_u local.get $name i32.ne br_if $slow",
        "ref.test (ref i31)
         if
           local.get $meta ref.cast (ref i31) i31.get_u local.tee $flags i32.const 5 i32.shr_u local.get $name i32.ne br_if $slow
         else
           local.get $meta ref.test (ref $BindingMetadata) i32.eqz br_if $slow
           local.get $meta ref.cast (ref $BindingMetadata) struct.get $BindingMetadata $key local.get $name i32.ne br_if $slow
           local.get $meta ref.cast (ref $BindingMetadata) struct.get $BindingMetadata $flags local.set $flags
         end", 1);
    debug_assert!(boxed.contains("$BindingMetadata"));
    boxed
}

/// `LOCAL_READ` for the one read of a body that only returns it. When
/// `fs_learn_getter` asks for the body's code, it also reports the site: a
/// fact about the code, true for every closure of it. So it can be reported
/// before the read, and the miss stays a tail call.
pub(crate) fn getter_entry(module: &mut WatModule) {
    if module.get_function(&GETTER_READ[1..]).is_some() { return; }
    let mut function = WatFunction::new(&GETTER_READ[1..]);
    function.add_param("$scope", &T::r#ref("$Scope"));
    for param in ["$name", "$cell", "$code"] { function.add_param(param, &T::I32); }
    function.add_result(T::Anyref);
    for (local, ty) in locals() { function.add_local_exact(local, ty); }
    function.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
        "global.get $fs_getter_read_code local.get $code i32.eq
         if
           local.get $name global.set $fs_getter_read_name
           local.get $cell global.set $fs_getter_read_cell
           i32.const -1 local.get $code i32.sub global.set $fs_getter_read_code
         end
         block $slow
           local.get $cell i32.load local.tee $cache i32.const 0 i32.le_s br_if $slow
           {WALK}
           local.get $uninitialized br_if $slow
           local.get $value ref.test (ref $ModuleImport) br_if $slow
           local.get $value return
         end
         local.get $scope local.get $name local.get $cell return_call $fs_module_read_at"))));
    module.add_function(function);
}

/// Compact walk for unit-local entries: avoids redundant `ref.as_non_null`
/// trap checks and the `$uninitialized` local while keeping every entry
/// direct (no `return_call_ref` indirection on live-binding helpers).
const COMPACT_WALK: &str = "local.get $cache i32.const 16 i32.shr_u i32.const 1 i32.sub local.set $hops
         block $found loop $up
           local.get $hops i32.eqz br_if $found
           local.get $current struct.get $Scope $parent br_on_null $slow local.set $current
           local.get $hops i32.const 1 i32.sub local.set $hops br $up
         end end
         local.get $current global.get $global_scope ref.eq br_if $slow
         local.get $cache i32.const 65535 i32.and local.tee $slot
         local.get $current struct.get $Scope $size i32.ge_u br_if $slow
         local.get $current struct.get $Scope $entries br_on_null $slow local.tee $entries
         local.get $slot i32.const 1 i32.shl array.get $EntriesArray
         (block $meta_i31 (param anyref) (result (ref i31))
           br_on_cast $meta_i31 anyref (ref i31) drop br $slow)
         i31.get_u local.tee $flags i32.const 5 i32.shr_u local.get $name i32.ne br_if $slow
         local.get $entries local.get $slot i32.const 1 i32.shl i32.const 1 i32.add array.get $EntriesArray local.tee $value
         (block $val_ok (param anyref) (result anyref)
           br_on_cast_fail $val_ok anyref (ref i31)
           i31.get_u i32.const 4 i32.eq br_if $slow
           ref.null any)
         drop";

fn compact_locals() -> [(&'static str, T); 7] {
    [
        ("$cache", T::I32),
        ("$hops", T::I32),
        ("$slot", T::I32),
        ("$flags", T::I32),
        ("$current", T::r#ref("$Scope")),
        ("$entries", T::r#ref("$EntriesArray")),
        ("$value", T::Anyref),
    ]
}

fn local_entries(module: &mut WatModule, used: [bool; 4]) {
    let direct_entry = |name: &str, params: &[(&str, T)], result: Option<T>, pre: &str, hit: &str, miss: &str| {
        let mut function = WatFunction::new(name);
        for (param, ty) in params { function.add_param(*param, ty); }
        if let Some(result) = result { function.add_result(result); }
        for (local, ty) in compact_locals() { function.add_local_exact(local, ty); }
        function.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
            "block $slow
               {pre}
               local.get $cell i32.load local.tee $cache i32.const 0 i32.le_s br_if $slow
               {COMPACT_WALK}
               {hit}
             end
             {miss}"))));
        function
    };
    let used = [0, 1, 2, 3].map(|i| used[i] && module.get_function(&[LOCAL_READ, LOCAL_PUT, LOCAL_RESOLVE, LOCAL_REFERENCE_GET][i][1..]).is_none());
    if used[0] {
        module.add_function(direct_entry(&LOCAL_READ[1..], &[("$scope", T::r#ref("$Scope")), ("$name", T::I32), ("$cell", T::I32)], Some(T::Anyref),
            "local.get $scope local.set $current",
            "local.get $value ref.test (ref $ModuleImport) br_if $slow local.get $value return",
            "local.get $scope local.get $name local.get $cell return_call $fs_module_read_at"));
    }
    if used[1] {
        module.add_function(direct_entry(&LOCAL_PUT[1..], &[("$reference", T::ref_null("$Scope")), ("$name", T::I32), ("$store", T::Anyref), ("$cell", T::I32)], None,
            "local.get $reference br_on_null $slow local.set $current",
            "local.get $flags i32.const 1 i32.and br_if $slow
             local.get $value ref.test (ref $ModuleImport) br_if $slow
             local.get $entries local.get $slot i32.const 1 i32.shl i32.const 1 i32.add local.get $store array.set $EntriesArray
             return",
            "local.get $reference local.get $name local.get $store local.get $cell return_call $fs_module_reference_put_at"));
    }
    if used[2] {
        module.add_function(direct_entry(&LOCAL_RESOLVE[1..], &[("$scope", T::r#ref("$Scope")), ("$name", T::I32), ("$cell", T::I32)], Some(T::ref_null("$Scope")),
            "local.get $scope local.set $current", "local.get $current return",
            "local.get $scope local.get $name local.get $cell return_call $fs_module_resolve_at"));
    }
    if used[3] {
        module.add_function(direct_entry(&LOCAL_REFERENCE_GET[1..], &[("$reference", T::ref_null("$Scope")), ("$name", T::I32), ("$cell", T::I32)], Some(T::Anyref),
            "local.get $reference br_on_null $slow local.set $current",
            "local.get $value ref.test (ref $ModuleImport) br_if $slow local.get $value return",
            "local.get $reference local.get $name local.get $cell return_call $fs_module_reference_get_at"));
    }
}

pub(crate) const LOCAL_READ: &str = "$fs_local_module_read_at";
/// `LOCAL_READ` with the running body's code index as a fourth operand
/// (`getter_entry`, `call_protocol::getter_reads`).
pub(crate) const GETTER_READ: &str = "$fs_getter_module_read_at";
pub(crate) const STABLE_READ: &str = "$fs_proven_module_read";
pub(crate) const IMPORT_READ: &str = "$fs_proven_import_read";

/// Distinct callees carry the lexical resolution through lowering. They
/// perform the normal lookup when the variable-site pass is disabled.
pub(crate) fn install_module_read(module: &mut WatModule, reader: &str) {
    if module.get_function(reader).is_none() {
        crate::ecmascript::raw(module, &reader[1..],
            &[("$scope", T::r#ref("$Scope")), ("$name", T::I32)], Some(T::Anyref), &[],
            "local.get $scope local.get $name return_call $get_variable");
    }
}

/// Shared by the binding emitter and `dynamic::unit_gc_caches`. The
/// environment owns the value. A native unit can drop its cached copy at GC.
pub(crate) const CONSTANT_PREFIX: &str = "$fs_module_constant_";
/// Only on boxed import metadata. The exporting record guarantees that
/// the binding cannot change after yielding a non-undefined value.
pub(crate) const STABLE_IMPORT: i32 = 1 << 8;

pub(crate) const VAR_PREFIX: &str = "$fs_module_var_";

/// One eager module record owns these globals. The lexical environment is
/// authoritative, including during hoisting, TDZ, and after a GC cache clear.
/// A successful read fills the disposable copy and sets its `i32` validity
/// flag so `undefined` (`ref.null any`) hits too. The frontend mirrors
/// successful writes and invalidates on init.
///
/// `namespace` tells apart the modules a whole program lowers into one
/// translator (`module_bundle::compile_whole`), whose keys (names) repeat:
/// each module's globals are its own. A unit holds one module (`None`).
pub(crate) fn private_var(translator: &mut jawsm::WasmTranslator, name: &str, namespace: Option<usize>) {
    let symbol = translator.interner.get_or_intern(name);
    let key = translator.add_identifier_symbol(symbol);
    let global = format!("{VAR_PREFIX}{}{key}", prefix(namespace));
    let hit = format!("{global}_hit");
    let helper = format!("{global}_read");
    translator.module.globals.insert(global.as_str().into(), tarnik_ast::Global {
        name: global.as_str().into(), ty: T::Anyref, mutable: true, init: vec![W::ref_null_any()],
    });
    translator.module.globals.insert(hit.as_str().into(), tarnik_ast::Global {
        name: hit.as_str().into(), ty: T::I32, mutable: true, init: vec![W::i32_const(0)],
    });
    crate::ecmascript::raw(&mut translator.module, &helper[1..],
        &[("$scope", T::ref_null("$Scope")), ("$name", T::I32)], Some(T::Anyref),
        &[("$value", T::Anyref)],
        &format!("global.get {hit}
            if (result anyref)
              global.get {global}
            else
              local.get $scope local.get $name call $fs_get_binding_reference
              local.tee $value global.set {global}
              i32.const 1 global.set {hit}
              local.get $value
            end"));
    translator.module_vars.insert(key, (helper, global));
}

/// A whole program's module `index` names its globals and entries apart
/// (`private_var`); a unit's keep the plain names.
fn prefix(namespace: Option<usize>) -> String {
    namespace.map_or_else(String::new, |index| format!("m{index}_"))
}

/// Uninitialized / TDZ immediate sentinel (matches `$EntriesArray`'s hole
/// marker; never a valid JS value, since JS `i31` immediates are `0..=2`).
pub(crate) const UNINIT_SENTINEL: i32 = 4;

/// Set once the entry module of a whole program evaluated (fulfilled):
/// every module of its static graph then ran its top level to completion,
/// and a binding that only top-level code writes (`Sites::settled`) keeps
/// its value from then on.
pub(crate) const EVALUATED: &str = "$fs_module_graph_evaluated";

/// The read entry of the binding `key` whose value is kept once a read
/// (`reader`) returns one: at once for a binding that never changes once
/// initialized, once the graph evaluated (`EVALUATED`) for one that only
/// top-level code writes.
///
/// Whole-program bundles (`namespace.is_some()`) initialize the cache global
/// to `UNINIT_SENTINEL` (`i31(4)`) so `undefined` (`ref.null any`) hits on
/// the first read instead of re-walking `$Scope`. Linked units
/// (`namespace.is_none()`) keep `ref.null any` as the miss sentinel because
/// `dynamic::unit_gc_caches` clears their cache globals to `null` at GC.
fn constant_entry(module: &mut WatModule, key: i32, namespace: Option<usize>, kind: Kept) -> String {
    let name = format!("{CONSTANT_PREFIX}{}{key}", prefix(namespace));
    if module.get_function(&name[1..]).is_some() {
        return name;
    }
    let global = format!("{name}_value");
    let use_sentinel = namespace.is_some();
    let (reader, settled) = match kind {
        Kept::Local => (if use_sentinel { LOCAL_READ } else { "$fs_module_read_at" }, false),
        Kept::Settled => (if use_sentinel { LOCAL_READ } else { "$fs_module_read_at" }, true),
        Kept::Import => ("$fs_module_read_at", false),
        Kept::ImportSettled => ("$fs_module_read_at", true),
    };
    let init = if use_sentinel {
        vec![W::i32_const(UNINIT_SENTINEL), W::RefI31]
    } else {
        vec![W::ref_null_any()]
    };
    module.globals.insert(global.as_str().into(), tarnik_ast::Global {
        name: global.as_str().into(), ty: T::Anyref, mutable: true, init,
    });
    let mut function = WatFunction::new(&name[1..]);
    function.add_param("$scope", &T::r#ref("$Scope"));
    function.add_param("$name", &T::I32);
    function.add_param("$cell", &T::I32);
    function.add_result(T::Anyref);
    function.add_local_exact("$value", T::Anyref);
    let keep = if !use_sentinel && matches!(kind, Kept::Import | Kept::ImportSettled) {
        // Only the exporting record can vouch for an import. The cell's
        // high bit carries that proof, except -1 (global lookup).
        format!("local.set $value local.get $cell i32.load i32.const -1 i32.lt_s
            if local.get $value global.set {global} end")
    } else if settled {
        format!("local.set $value global.get {EVALUATED} if local.get $value global.set {global} end")
    } else {
        format!("local.tee $value global.set {global}")
    };
    let body = if use_sentinel {
        format!(
            "block $hit (result anyref)
               global.get {global}
               br_on_cast_fail $hit anyref (ref i31)
               i31.get_u i32.const {UNINIT_SENTINEL} i32.ne
               if global.get {global} br $hit end
               local.get $scope local.get $name local.get $cell call {reader} {keep}
               local.get $value
             end"
        )
    } else {
        format!(
            "global.get {global} local.tee $value ref.is_null i32.eqz
             if local.get $value return end
             local.get $scope local.get $name local.get $cell call {reader} {keep}
             local.get $value"
        )
    };
    function.add_instruction(W::Identifier(crate::allocator::flat_body(&body)));
    module.add_function(function);
    name
}
const LOCAL_PUT: &str = "$fs_local_module_reference_put_at";
const LOCAL_RESOLVE: &str = "$fs_local_module_resolve_at";
const LOCAL_REFERENCE_GET: &str = "$fs_local_module_reference_get_at";

/// The cached entry of a name-keyed operation. A compound assignment's
/// resolution and read take unit-local entries in tiered batches only
/// (`compound`): in an eager unit they would change which of a function's
/// callees Wasmtime inlines, and so the frames an import write's TypeError
/// shows (tests/cli.rs, revtiermod-stack-tiers), and the eager unit keeps
/// a module's mutable top-level bindings in globals anyway (`private_var`).
fn cached(name: &str, compound: bool) -> Option<&'static str> {
    Some(match name {
        "$get_variable" => LOCAL_READ,
        // Never LOCAL_READ or a constant entry: their misses throw for a
        // name without a binding.
        "$get_variable_for_typeof" => "$fs_module_typeof_at",
        STABLE_READ => STABLE_READ,
        IMPORT_READ => IMPORT_READ,
        "$fs_resolve_binding" if compound => LOCAL_RESOLVE,
        "$fs_resolve_binding" => "$fs_module_resolve_at",
        "$fs_get_binding_reference" if compound => LOCAL_REFERENCE_GET,
        "$fs_get_binding_reference" => "$fs_module_reference_get_at",
        "$fs_put_binding_reference" => LOCAL_PUT,
        _ => return None,
    })
}

/// Whether `place` would give an operation of `list` a cell. The async
/// lowering passes on only the blocks that need site cells.
pub(crate) fn has_sites(list: &[W]) -> bool {
    list.iter().any(|instruction| {
        let mut found = matches!(instruction, W::Call(name) if cached(name, false).is_some());
        crate::late_cleanup::for_each_list(instruction, |nested| found = found || has_sites(nested));
        found
    })
}

/// The top-level names of one module whose reads its sites treat apart,
/// by key.
#[derive(Default)]
pub(crate) struct Sites<'a> {
    /// The module's globals and entries (`prefix`).
    pub namespace: Option<usize>,
    /// Bindings whose value never changes once initialized
    /// (`WasmTranslator::module_constants`).
    pub constants: Option<&'a std::collections::BTreeSet<i32>>,
    /// Import bindings: their reads follow the import (`fs_module_read_at`).
    pub imports: Option<&'a std::collections::BTreeSet<i32>>,
    /// Bindings that only top-level code writes, of a module that the
    /// graph's evaluation runs (`EVALUATED`).
    pub settled: Option<&'a std::collections::BTreeSet<i32>>,
    /// Import bindings of a binding that never changes once initialized.
    pub import_constants: Option<&'a std::collections::BTreeSet<i32>>,
    /// Import bindings of a `settled` binding of another module.
    pub import_settled: Option<&'a std::collections::BTreeSet<i32>>,
}

/// Give the name-keyed variable operations of `functions` their cells,
/// from `start` (4-aligned) on. Reads of `constants` (keys of bindings
/// whose value never changes once initialized, `WasmTranslator::
/// module_constants`) keep the value in a global of the unit once a read
/// returns it: the unit's instance belongs to one module record. Reads of
/// `imports` (import bindings' keys) call the runtime's entry, which
/// follows the import through its cached slot (`fs_scope_read`): an import
/// binding's boxed metadata never hits the unit-local entry, which stays
/// small enough for Wasmtime to inline. A tiered batch (`compound`) also
/// resolves and reads through unit-local entries (`cached`). Returns the
/// end of the cells.
pub(crate) fn place(module: &mut WatModule, functions: &[String], start: usize,
    constants: &std::collections::BTreeSet<i32>, imports: &std::collections::BTreeSet<i32>, compound: bool) -> Result<usize> {
    place_names(module, functions, start, &Sites { constants: Some(constants), imports: Some(imports), ..Default::default() }, compound)
}

/// `place` for the names of `sites`. A whole program places each of its
/// modules in turn, each with its own `namespace`.
pub(crate) fn place_names(module: &mut WatModule, functions: &[String], start: usize, sites: &Sites<'_>, compound: bool) -> Result<usize> {
    ensure!(start % 4 == 0, "module variable sites must be aligned");
    if module.get_function("fs_module_read_at").is_none() {
        return Ok(start);
    }
    let relocatable = module.unit_data_base.is_some();
    let mut next = start;
    let mut used = [false; 4];
    let mut read = std::collections::BTreeMap::new();
    let mut cursor = module.cursor();
    for name in functions {
        if cursor.set_current_function(name).is_err() {
            continue;
        }
        rewrite(&mut cursor, &mut next, relocatable, &mut used, sites, &mut read, compound)?;
    }
    drop(cursor);
    if sites.namespace.is_some() {
        used[0] |= read.values().any(|&kind| kind == Kept::Local || kind == Kept::Settled);
    }
    local_entries(module, used);
    for (key, kind) in read {
        constant_entry(module, key, sites.namespace, kind);
    }
    if relocatable {
        for address in (start..next).step_by(CELL_BYTES) {
            let _ = module.data_address(i32::try_from(address)?);
        }
    }
    ensure!(next <= i32::MAX as usize, "module variable sites exceed address space");
    Ok(next)
}

/// How a read keeps the value of its binding (`constant_entry`).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kept { Local, Settled, Import, ImportSettled }

impl Sites<'_> {
    fn kept(&self, key: i32) -> Option<Kept> {
        let has = |set: Option<&std::collections::BTreeSet<i32>>| set.is_some_and(|set| set.contains(&key));
        if has(self.constants) { Some(Kept::Local) }
        else if has(self.settled) { Some(Kept::Settled) }
        else if has(self.import_constants) { Some(Kept::Import) }
        else if has(self.import_settled) { Some(Kept::ImportSettled) }
        else { None }
    }
}

fn rewrite(cursor: &mut InstructionsCursor<'_>, next: &mut usize, relocatable: bool, used: &mut [bool; 4],
    sites: &Sites<'_>, read: &mut std::collections::BTreeMap<i32, Kept>, compound: bool) -> Result<()> {
    while let Some((target, block)) = cursor.next_with(|instruction| {
        let target = match instruction { W::Call(name) => cached(name, compound), _ => None };
        (target, instruction.is_block_type())
    }) {
        if let Some(target) = target {
            let exact = match target {
                STABLE_READ => Some(Kept::Local),
                IMPORT_READ => Some(Kept::Import),
                _ => None,
            };
            let mut target = if exact.is_some() { LOCAL_READ } else { target }.to_owned();
            if target == LOCAL_READ {
                let position = cursor.current_position();
                let key = cursor.current_instructions_list().borrow().get(position.wrapping_sub(1)).and_then(W::i32_identity);
                if let Some(key) = key && let Some(kind) = exact.or_else(|| sites.kept(key)) {
                    read.insert(key, kind);
                    target = format!("{CONSTANT_PREFIX}{}{key}", prefix(sites.namespace));
                } else if key.is_some_and(|key| sites.imports.is_some_and(|imports| imports.contains(&key))) {
                    target = "$fs_module_read_at".to_owned();
                }
            }
            used[0] |= target == LOCAL_READ;
            used[1] |= target == LOCAL_PUT;
            used[2] |= target == LOCAL_RESOLVE;
            used[3] |= target == LOCAL_REFERENCE_GET;
            let address = if relocatable { W::global_get(format!("$fs_unit_data_{next}")) } else { W::I32Const(i32::try_from(*next)?) };
            cursor.replace_current(vec![address, W::call(target)]);
            *next += CELL_BYTES;
        }
        if block {
            let mut arms = cursor.enter_block().unwrap();
            while arms.next(cursor) {
                rewrite(cursor, next, relocatable, used, sites, read, compound)?;
            }
            cursor.exit_block();
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::embedding::{ModuleAnswer, ModuleEntry};
    use crate::units::testing;
    use std::collections::HashMap;

    const BASE: &str = "https://example.test/w5/";

    /// The store and runtime after `entry` evaluated, its graph answered from
    /// `sources` (by URL under `BASE`); eager without a threshold, else tiered
    /// with one-function batches.
    fn load(sources: &HashMap<String, String>, entry: &str, threshold: Option<u32>) -> (wasmtime::Store<crate::host::Host>, wasmtime::Instance) {
        let options = crate::JavascriptOptions::default();
        let unit = testing::units(crate::units::Variant::Script, options, &[""]).remove(0);
        let (mut store, runtime, result) = testing::start(options, &unit, true);
        assert_eq!(result.unwrap(), 0);
        let sources = sources.clone();
        let host = store.data_mut();
        host.module_cache = Some(false);
        host.module_lazy = threshold.map(|threshold| std::sync::Arc::new(crate::lazy::LazyOptions {
            tier_threshold: Some(threshold), batch_bytes: 1, ..Default::default()
        }));
        host.module_loader = Some(Box::new(move |_, referrer: &str, specifier: &str, _| {
            let base = if referrer.is_empty() { BASE } else { &referrer[..referrer.rfind('/').unwrap() + 1] };
            let url = format!("{base}{}", specifier.trim_start_matches("./"));
            match sources.get(&url) {
                Some(source) => ModuleAnswer::Ready { key: url.clone(), url, source: source.clone() },
                None => ModuleAnswer::Failed(format!("Failed to fetch {url}")),
            }
        }));
        let result = crate::embedding::import_module(&mut store, runtime, entry).unwrap();
        assert_eq!(result, ModuleEntry::Evaluated, "{entry}, threshold {threshold:?}: {}", String::from_utf8_lossy(&store.data().stdout));
        (store, runtime)
    }

    /// `entry`'s output.
    fn run(sources: &HashMap<String, String>, entry: &str, threshold: Option<u32>) -> String {
        let (store, _) = load(sources, entry, threshold);
        String::from_utf8_lossy(&store.data().stdout).into_owned()
    }

    fn sources(files: &[(&str, &str)]) -> HashMap<String, String> {
        files.iter().map(|(name, source)| (format!("{BASE}{name}"), (*source).to_owned())).collect()
    }

    /// Run the module fixtures eagerly, interpreted, and promoted at once
    /// or after a call. Node 24 supplied the w5 fixtures' expected output.
    #[test]
    fn module_sites_match_node_in_every_tier() {
        let graph = sources(&[
            ("main.js", include_str!("../tests/js/w5-module-sites-graph/main.js")),
            ("lib.js", include_str!("../tests/js/w5-module-sites-graph/lib.js")),
            ("mid.js", include_str!("../tests/js/w5-module-sites-graph/mid.js")),
            ("cycle-a.js", include_str!("../tests/js/w5-module-sites-graph/cycle-a.js")),
            ("cycle-b.js", include_str!("../tests/js/w5-module-sites-graph/cycle-b.js")),
            ("twin-a.js", include_str!("../tests/js/w5-module-sites-graph/twin-a.js")),
            ("twin-b.js", include_str!("../tests/js/w5-module-sites-graph/twin-b.js")),
        ]);
        // Whole-program compiles have no direct eval: that case is a module only.
        let single = sources(&[
            ("bindings.js", include_str!("../tests/js/w5-module-sites-bindings.js")),
            ("updates.js", include_str!("../tests/js/module-number-updates.js")),
            ("strings.js", include_str!("../tests/js/linked-empty-strings.js")),
            ("eval.js", include_str!("../tests/js/w5-module-sites-graph/eval.js")),
            ("getters.js", include_str!("../tests/js/module-binding-getters.js")),
            ("nested.js", include_str!("../tests/js/module-getter-publication.js")),
            ("async.js", include_str!("../tests/js/w5-module-sites-graph/async.js")),
        ]);
        let getters = sources(&[
            ("main.js", include_str!("../tests/js/module-binding-getters-graph/main.js")),
            ("lib.js", include_str!("../tests/js/module-binding-getters-graph/lib.js")),
        ]);
        for threshold in [None, Some(u32::MAX), Some(1), Some(2)] {
            assert_eq!(run(&graph, "./main.js", threshold), include_str!("../tests/js/w5-module-sites-graph/main.stdout"), "graph, threshold {threshold:?}");
            assert_eq!(run(&single, "./bindings.js", threshold), include_str!("../tests/js/w5-module-sites-bindings.stdout"), "bindings, threshold {threshold:?}");
            assert_eq!(run(&single, "./updates.js", threshold), include_str!("../tests/js/module-number-updates.stdout"), "updates, threshold {threshold:?}");
            assert_eq!(run(&single, "./strings.js", threshold), include_str!("../tests/js/linked-empty-strings.stdout"), "strings, threshold {threshold:?}");
            assert_eq!(run(&single, "./getters.js", threshold), include_str!("../tests/js/module-binding-getters.stdout"), "getters, threshold {threshold:?}");
            assert_eq!(run(&single, "./nested.js", threshold), include_str!("../tests/js/module-getter-publication.stdout"), "nested getters, threshold {threshold:?}");
            assert_eq!(run(&single, "./async.js", threshold), include_str!("../tests/js/w5-module-sites-graph/async.stdout"), "async blocks, threshold {threshold:?}");
            assert_eq!(run(&getters, "./main.js", threshold), include_str!("../tests/js/module-binding-getters-graph/main.stdout"), "getter graph, threshold {threshold:?}");
            assert_eq!(run(&single, "./eval.js", threshold), include_str!("../tests/js/w5-module-sites-graph/eval.stdout"), "eval, threshold {threshold:?}");
        }
    }

    /// An async block without a property operation was left out of the site
    /// pass, so each of its module reads walked the scope chain by name.
    #[test]
    fn variable_reads_alone_need_cells() {
        use tarnik_ast::WatInstruction as W;
        let read = || vec![W::local_get("$scope"), W::i32_const(88), W::call("$get_variable")];
        assert_eq!(crate::lookups::count_sites(&read()), 0);
        assert!(super::has_sites(&read()));
        assert!(super::has_sites(&[W::i32_const(1), W::r#if(vec![], Some(read()))]));
        assert!(super::has_sites(&[W::call(super::IMPORT_READ)]));
        assert!(!super::has_sites(&[W::i32_const(1), W::call("$fs_async_await")]));
    }

    /// The fixtures above also pass when nothing is learned. Here the host
    /// reads a bundler's export getters one at a time and looks at the marks
    /// in their `Function.builtin`.
    #[test]
    fn promoted_export_getters_learn_their_binding() {
        use wasmtime::{AnyRef, AsContextMut as _, Instance, Rooted, Store, Val};
        type Value = Rooted<AnyRef>;
        fn get(store: &mut Store<crate::host::Host>, runtime: Instance, object: Value, name: &str) -> Option<Value> {
            let name = crate::embedding::guest_string(&mut store.as_context_mut(), runtime, name).unwrap();
            let mut value = [Val::AnyRef(None)];
            runtime.get_func(&mut *store, "func/get_property_value_str").unwrap()
                .call(&mut *store, &[Val::AnyRef(Some(object)), Val::AnyRef(Some(name))], &mut value).unwrap();
            value[0].unwrap_anyref().copied()
        }
        // `step` writes both bindings, so that their reads need sites (a
        // never-written binding is kept in a global instead).
        let sources = sources(&[("main.js", "
            const namespace = {};
            const __export = (target, all) => {
              for (const name in all) Object.defineProperty(target, name, { get: all[name], enumerable: true });
            };
            __export(namespace, { first: () => first, second: () => second });
            let first = {}, second = {};
            const getter = (name) => Object.getOwnPropertyDescriptor(namespace, name).get;
            globalThis.probe = {
              namespace, now: null, first: getter('first'), second: getter('second'),
              get step() { first = {}; second = {}; this.now = { first, second }; },
            };
        ")]);
        let (mut store, runtime) = load(&sources, "./main.js", Some(1));
        let global = *runtime.get_global(&mut store, "global/global_this").unwrap().get(&mut store).unwrap_anyref().unwrap();
        let probe = get(&mut store, runtime, global, "probe").unwrap();
        let namespace = get(&mut store, runtime, probe, "namespace").unwrap();
        let mut places = Vec::new();
        for name in ["first", "second"] {
            let getter = get(&mut store, runtime, probe, name).unwrap();
            // Field 6 is `builtin`: bit 5 is set for every source function,
            // bit 7 alone marks a named binding, bit 6 a known place.
            let marks = |store: &mut Store<crate::host::Host>| {
                let closure = getter.as_struct(&*store).unwrap().unwrap();
                closure.field(&mut *store, 6).unwrap().unwrap_i32() & (crate::call_protocol::BINDING_BUILTIN | 32)
            };
            // Each read must see the value just written.
            let read = |store: &mut Store<crate::host::Host>| {
                get(store, runtime, probe, "step");
                let now = get(store, runtime, probe, "now").unwrap();
                let expected = get(store, runtime, now, name).unwrap();
                let actual = get(store, runtime, namespace, name).unwrap();
                assert!(Rooted::ref_eq(&*store, &actual, &expected).unwrap(), "{name} is live");
            };
            assert_eq!(marks(&mut store), 32, "{name} starts interpreted");
            for _ in 0..4 {
                if marks(&mut store) != 32 { break; }
                read(&mut store);
            }
            assert_eq!(marks(&mut store), 128 | 32, "{name}: promotion marks a binding without a place");
            read(&mut store);
            let place = marks(&mut store);
            assert_ne!(place & 64, 0, "{name}: the next read learns the place ({place:#x})");
            read(&mut store);
            assert_eq!(marks(&mut store), place, "{name} keeps its place");
            places.push(place);
        }
        assert_ne!(places[0], places[1], "each getter has its own place");
    }
}
