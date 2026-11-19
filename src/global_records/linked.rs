//! Independently linked scripts share their slow paths with the runtime.
//! Each distinct name owns one nullable GC global. It is refilled on demand,
//! shared by the unit's sites and cleared before collection. The inline
//! reader returns the value and the current slot on the Wasm stack. This
//! lets one runtime miss routine update any site without a setter per name.
use super::*;
use tarnik_ast::Name;

const HIT: &str =
    "local.get $cell ref.is_null br_if $miss local.get $cell struct.get $GlobalBindingRecord $epoch
    global.get $fs_global_read_epoch i32.ne br_if $miss";
const RECORD: &str = "local.get $cell struct.get $GlobalBindingRecord $property";

// A positive record identifies this scope and binding until the epoch
// changes. Recheck the slot, packed name and initialization at the use.
const LEXICAL: &str = "local.get $cell struct.get $GlobalBindingRecord $slot local.tee $slot
    global.get $global_scope struct.get $Scope $size i32.ge_u br_if $miss
    global.get $global_scope struct.get $Scope $entries local.tee $entries
    local.get $slot i32.const 1 i32.shl local.tee $slot array.get $EntriesArray
    (block $packed (param anyref) (result (ref i31))
      br_on_cast $packed anyref (ref i31) drop br $miss)
    i31.get_u local.tee $meta i32.const 5 i32.shr_u local.get $name i32.ne br_if $miss
    local.get $entries local.get $slot i32.const 1 i32.add local.tee $slot array.get $EntriesArray local.tee $held
    ref.test (ref i31) if local.get $held ref.cast (ref i31) i31.get_u i32.const 4 i32.eq br_if $miss end";

pub(super) fn run(
    module: &mut WatModule,
    selection: Option<&Selection>,
) -> Stats {
    let mut sites = Sites {
        selection,
        slots: BTreeMap::new(),
        loop_store: false,
        loop_cells: BTreeMap::new(),
        uses: Uses::default(),
        stats: Stats::default(),
    };
    for function in module.functions_mut() {
        let mut references = BTreeSet::new();
        // Initializers execute once. Repeated operations in a top-level loop
        // still receive exactly the same code as a loop in a function.
        if selection.is_none() && function.name == "init" && !has_loop(&function.body.borrow()) {
            continue;
        }
        global_references(&function.body.borrow(), &mut references);
        let mut uses: BTreeMap<_, _> = references.iter().map(|name| (name.as_str(), 0u8)).collect();
        if !uses.is_empty() {
            count_reference_reads(&function.body.borrow(), &mut uses);
        }
        sites.rewrite(&mut function.body.borrow_mut(), &uses, false);
    }
    let cell = T::ref_null("$GlobalBindingRecord");
    for name in sites.slots.values() {
        module.globals.insert(
            name.to_string(),
            Global {
                name: name.to_string(),
                ty: cell.clone(),
                mutable: true,
                init: vec![W::ref_null(T::r#ref("$GlobalBindingRecord"))],
            },
        );
    }
    let params = [("$name", T::I32), ("$cell", cell.clone())];
    let scope = T::ref_null("$Scope");
    let lexical_locals = [("$slot", T::I32), ("$meta", T::I32), ("$held", T::Anyref),
        ("$entries", T::ref_null("$EntriesArray"))];
    if sites.uses.read || sites.uses.reference_read {
        crate::ecmascript::raw(
            module,
            "fs_unit_binding_read",
            &params,
            Some(T::Anyref),
            &lexical_locals,
            &format!(
                "block $miss {HIT}
                   block $object (result (ref $Property))
                     {RECORD} br_on_non_null $object
                     {LEXICAL} local.get $held local.get $cell return
                   end struct.get $Property $value local.get $cell return end
                local.get $name local.get $cell return_call $fs_binding_miss"
            ),
        );
        module
            .get_function_mut("fs_unit_binding_read")
            .unwrap()
            .add_result(cell.clone());
    }
    if sites.uses.resolve {
        crate::ecmascript::raw(
            module,
            "fs_unit_binding_resolve",
            &params,
            Some(scope.clone()),
            &[],
            &format!(
                "block $miss {HIT} global.get $global_scope return end local.get $name return_call $fs_global_resolve_binding"
            ),
        );
    }
    if sites.uses.reference_read {
        crate::ecmascript::raw(module, "fs_unit_binding_get", &[("$scope", scope.clone()), ("$name", T::I32), ("$cell", cell.clone())], Some(T::Anyref), &[],
            "local.get $scope global.get $global_scope ref.eq if local.get $name local.get $cell return_call $fs_unit_binding_read end
             local.get $scope local.get $name call $fs_get_binding_reference local.get $cell");
        module
            .get_function_mut("fs_unit_binding_get")
            .unwrap()
            .add_result(cell.clone());
    }
    // Loop helpers own the name's existing disposable root. Only a refill
    // publishes it. A data hit neither returns nor writes a GC global.
    for (root, uses) in &sites.loop_cells {
        if uses.read {
            let mut locals = lexical_locals.to_vec();
            locals.push(("$cell", cell.clone()));
            crate::ecmascript::raw(module, &format!("fs_loop_read_{}", &root[1..]),
                &[("$name", T::I32)], Some(T::Anyref), &locals,
                &format!("global.get {root} local.set $cell
                   block $miss {HIT}
                     block $object (result (ref $Property)) {RECORD} br_on_non_null $object
                       {LEXICAL} local.get $held return
                     end struct.get $Property $value return end
                   local.get $name local.get $cell call $fs_binding_miss global.set {root}"));
        }
        if uses.write {
            // The saved environment and the active epoch are tested after
            // the RHS, which may have deleted or redefined this very binding.
            crate::ecmascript::raw(module, &format!("fs_loop_put_{}", &root[1..]),
                &[("$scope", scope.clone()), ("$name", T::I32), ("$value", T::Anyref)],
                None, &[("$cell", cell.clone()), ("$record", T::r#ref("$Property"))],
                &format!("global.get {root} local.set $cell
                   block $miss local.get $scope global.get $global_scope ref.eq i32.eqz br_if $miss
                   {HIT} {RECORD} br_on_null $miss local.tee $record struct.get $Property $flags
                   i32.const 25 i32.and i32.const 1 i32.ne br_if $miss
                   local.get $record local.get $value struct.set $Property $value return end
                   local.get $scope local.get $name local.get $value local.get $cell call $fs_binding_put global.set {root}"));
        }
    }
    if sites.loop_store {
        let mut locals = lexical_locals.to_vec();
        locals.push(("$record", T::ref_null("$Property")));
        crate::ecmascript::raw(module, "fs_unit_binding_store", &[("$name", T::I32), ("$value", T::Anyref), ("$cell", cell.clone())], Some(cell), &locals,
            &format!("block $miss {HIT} (block $object (result (ref $Property)) {RECORD} br_on_non_null $object
                  {LEXICAL} local.get $meta i32.const 21 i32.and br_if $miss
                  local.get $entries local.get $slot local.get $value array.set $EntriesArray local.get $cell return) local.tee $record struct.get $Property $flags i32.const 25 i32.and i32.const 1 i32.ne br_if $miss
                local.get $record local.get $value struct.set $Property $value local.get $cell return end
                local.get $name local.get $value local.get $cell return_call $fs_binding_store"));
    }
    sites.stats.names = sites.slots.len();
    sites.stats
}

fn has_loop(list: &[W]) -> bool {
    list.iter().any(|ins| {
        let mut found = matches!(ins, W::Loop { .. });
        if !found {
            crate::late_cleanup::for_each_list(ins, |nested| found |= has_loop(nested));
        }
        found
    })
}

// A saved environment may be discarded only if this store is its sole use.
fn count_reference_reads(list: &[W], uses: &mut BTreeMap<&str, u8>) {
    for ins in list {
        if let W::LocalGet(local) = ins
            && let Some(count) = uses.get_mut(local.as_str())
        {
            *count = count.saturating_add(1);
        }
        crate::late_cleanup::for_each_list(ins, |nested| count_reference_reads(nested, uses));
    }
}

// Keep the generic reader for deferred batches and for large sets of names.
// Promoted read/write loops amortize the extra code needed to avoid publishing
// a disposable GC root on a hit. Eight names bound this code per unit.
const LOOP_BINDING_NAMES: usize = 8;

struct Sites<'a> {
    selection: Option<&'a Selection>,
    slots: BTreeMap<i32, Name>,
    loop_store: bool,
    loop_cells: BTreeMap<Name, Uses>,
    uses: Uses,
    stats: Stats,
}

impl Sites<'_> {
    fn slot(&mut self, name: i32) -> Name {
        let next = self.slots.len();
        self.slots.entry(name).or_insert_with(|| format!("$gB{next}").into()).clone()
    }

    fn selected(&self, key: &W, read: bool) -> Option<i32> {
        let name = binding_name(key)?;
        (name > 0
            && self.selection.is_none_or(|s| {
                if read {
                    s.reads.contains(&name)
                } else {
                    s.writes.contains(&name)
                }
            }))
        .then_some(name)
    }

    fn rewrite(
        &mut self,
        list: &mut InstructionsList,
        references: &BTreeMap<&str, u8>,
        in_loop: bool,
    ) {
        let mut out = Vec::with_capacity(list.len());
        let original = std::mem::take(list);
        let mut remaining = original.into_iter();
        while let Some(ins) = remaining.next() {
            // Reading these Wasm locals cannot call or throw. A reentrant
            // resolution cannot modify a suspended frame's Wasm registers.
            if let [
                W::Call(resolve),
                W::LocalSet(reference),
                W::LocalGet(src),
                W::LocalSet(value),
                W::LocalGet(saved),
                key,
                W::LocalGet(rhs),
                W::Call(put),
                ..,
            ] = remaining.as_slice()
                && resolve == RESOLVE
                && put == REFERENCE_PUT
                && reference == saved
                && value == rhs
                && &ins == key
                && references.get(reference.as_str()) == Some(&1)
                && let Some(name) = self.selected(key, false)
            {
                let cache = self.slot(name);
                out.extend([
                    W::local_get(src),
                    W::local_set(value),
                    ins,
                    W::local_get(rhs),
                    W::global_get(&cache),
                    W::call(if in_loop {
                        "$fs_unit_binding_store"
                    } else {
                        "$fs_binding_store"
                    }),
                    W::global_set(&cache),
                ]);
                self.loop_store |= in_loop;
                remaining.nth(7);
                self.stats.assignments += 2;
                continue;
            }
            let mut replacement = None;
            if let W::Call(f) = &ins {
                if (f == READ || (in_loop && f == RESOLVE))
                    && let Some(name) = out.last().and_then(|k| self.selected(k, f == READ))
                {
                    if f == READ {
                        self.stats.sites += 1;
                        replacement = Some((name, "$fs_unit_binding_read"));
                    } else {
                        self.uses.resolve = true;
                        self.stats.assignments += 1;
                        replacement = Some((name, "$fs_unit_binding_resolve"));
                    }
                } else if f == REFERENCE_GET
                    && let [.., W::LocalGet(r), key] = out.as_slice()
                    && references.contains_key(r.as_str())
                    && let Some(name) = self.selected(key, false)
                {
                    self.uses.reference_read = true;
                    self.stats.assignments += 1;
                    replacement = Some((name, "$fs_unit_binding_get"));
                } else if f == REFERENCE_PUT && !references.is_empty() {
                    for at in
                        (out.len().saturating_sub(4).max(1)..out.len().saturating_sub(1)).rev()
                    {
                        if let Some(name) = self.selected(&out[at], false)
                            && matches!(&out[at-1], W::LocalGet(r) if references.contains_key(r.as_str()))
                            && out[at + 1..]
                                .iter()
                                .all(|i| matches!(i, W::LocalGet(_) | W::Call(_)))
                        {
                            self.stats.assignments += 1;
                            replacement = Some((name, "$fs_binding_put"));
                            break;
                        }
                    }
                }
            }
            if let Some((name, callee)) = replacement {
                let cache = self.slot(name);
                let specialize = in_loop
                    && self.selection.is_none_or(|s| !s.reads.is_empty() && !s.writes.is_empty())
                    && (self.loop_cells.len() < LOOP_BINDING_NAMES || self.loop_cells.contains_key(&cache));
                if specialize && callee == "$fs_unit_binding_read" {
                    self.loop_cells.entry(cache.clone()).or_default().read = true;
                    out.push(W::call(format!("$fs_loop_read_{}", &cache[1..])));
                } else if specialize && callee == "$fs_binding_put" {
                    self.loop_cells.entry(cache.clone()).or_default().write = true;
                    out.push(W::call(format!("$fs_loop_put_{}", &cache[1..])));
                } else {
                    self.uses.read |= callee == "$fs_unit_binding_read";
                    out.extend([W::global_get(&cache), W::call(callee)]);
                    if callee != "$fs_unit_binding_resolve" {
                        out.push(W::global_set(&cache));
                    }
                }
            } else {
                crate::late_cleanup::for_each_list(&ins, |nested| {
                    self.rewrite(nested, references, in_loop || matches!(ins, W::Loop { .. }))
                });
                out.push(ins);
            }
        }
        *list = out;
    }
}
