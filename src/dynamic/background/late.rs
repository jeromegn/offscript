//! Bind direct calls to functions that are promoted after their caller.
//!
//! A unit calls a function of another unit through a private i32 cell,
//! `$fs_external_code_<id>`. The call site compares the live callee's code
//! index with the cell, then calls through the cell. Linking the unit fills
//! it, or leaves -1, which no Function's code matches, when the target has
//! no published entry. Without this module only targets that are already
//! installed get such a site, so a caller promoted first keeps the shared
//! call helper for good.
//!
//! With `OFFSCRIPT_LATE_CALLS=1`, a linked module's request also names the
//! observed targets that are not installed yet. After a later installation
//! publishes one, the Store runs the caller's link function again, which
//! fills the cells that are still -1. Nothing is compiled a second time.
//!
//! - A cell changes at most once, from -1 to an index. A guard that passed
//!   therefore sees the same index when it calls, even if an installation
//!   ran in between.
//! - Cells are globals of one instance. Workers that share a module, its
//!   cache record or its learned layout each bind their own.
//! - Cells and this table hold no GC reference. A namespace's entries go
//!   before its instances can be released (`retire_namespaces`).
//! - These sites do not depend on which targets were installed first, so
//!   they add nothing to the name of the unit's cache record. (A speculative
//!   region may still inline an installed callee.) Every `OFFSCRIPT_`
//!   setting is already part of that name (`script_compiler_policy`).
use super::*;
use tarnik_ast::WatInstruction as W;

/// Late targets of one request. A batch rarely has more than a few dozen.
pub(super) const TARGETS_PER_UNIT: usize = 256;
/// Bounds for one Store. Units beyond them keep the ordinary call path.
const UNITS: usize = 1024;
const TARGETS: usize = 8192;
/// Remaining Tier-0 call budget given to an active waiting direct-call target
/// (`late` or `xm`) in `node_demand` server mode so `1x/request` callees of
/// already-promoted hot callers promote and bind during normal warmup.
const NODE_WAITING_REMAINING: u32 = 24;
const MAX_ACCELERATED_PER_INSTALL: usize = 12;
const MAX_ACCELERATED_PER_STORE: usize = 48;
const MIN_ACCELERATED_CALL_COUNT: u32 = 16;

pub(crate) fn enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    // A chain's callees are often promoted after their caller.
    *ENABLED.get_or_init(|| std::env::var("OFFSCRIPT_LATE_CALLS").as_deref() != Ok("0") || crate::spec_inline::chain::enabled())
}

/// Whether `id` still runs in tier 0. An installed function has threshold 0
/// (or no header at all if it was still deferred when it was installed), and
/// a cancelled function has threshold `u32::MAX`.
pub(super) fn waiting(data: &[u8], directory: usize, base: u32, id: u32) -> bool {
    let Some(index) = base.checked_add(id) else { return false };
    read_u32(data, directory + index as usize * 4).is_ok_and(|record| record != 0
        && read_u32(data, record as usize + 12).is_ok_and(|threshold| threshold != 0 && threshold != u32::MAX))
}

/// The ordinary call targets seen by `ids` (sorted) that are in neither this
/// batch nor an installed one, sorted. Includes arrow functions, whose direct
/// call sites pass the closure's lexical receiver (`Function.$this`).
pub(super) fn targets(
    data: &[u8], directory: usize, base: u32, program: &crate::lazy::Program,
    ids: &[u32], calls: &crate::call_feedback::Snapshot,
) -> Vec<u32> {
    let mut seen = std::collections::BTreeSet::new();
    for site in calls.values().flatten() {
        let target = site.target;
        // Tagged built-ins, cross-module slots, and Wasm targets are not local function ids.
        if !site.construct && target < 0x8000_0000 && ids.binary_search(&target).is_err()
            && waiting(data, directory, base, target)
            && program.function(target as usize).is_some_and(|f| matches!(
                f.candidate.kind,
                jawsm::lazy::LazyKind::Arrow
                    | jawsm::lazy::LazyKind::Declaration
                    | jawsm::lazy::LazyKind::Expression
                    | jawsm::lazy::LazyKind::Method
            ))
        {
            seen.insert(target);
            if seen.len() == TARGETS_PER_UNIT { break; }
        }
    }
    seen.into_iter().collect()
}

/// The part of a unit's link function that runs when it is already linked:
/// repeat the lookup of every external call target whose cell is still -1.
/// `None` without the option or without such a cell, which leaves the unit's
/// Wasm as it was.
pub(crate) fn rebind_late_calls(initializers: &[W]) -> Option<String> {
    if enabled() { rebind(initializers) } else { None }
}

fn rebind(initializers: &[W]) -> Option<String> {
    use std::fmt::Write;
    let mut out = String::new();
    for (at, pair) in initializers.windows(2).enumerate() {
        let [W::Call(lookup), W::GlobalSet(cell)] = pair else { continue };
        if lookup.as_str() != "$fs_lazy_scalar_code" || !cell.starts_with("$fs_external_code_") { continue; }
        // A relocatable unit adds its namespace to the id.
        let len = match &initializers[..at] {
            [.., W::I32Const(_), W::GlobalGet(base), W::I32Add] if base == "$fs_unit_lazy_base" => 3,
            [.., W::I32Const(_)] => 1,
            _ => continue,
        };
        write!(out, " global.get {cell} i32.const 0 i32.lt_s if").unwrap();
        for op in &initializers[at - len..at + 2] { write!(out, " {op}").unwrap(); }
        out.push_str(" end");
    }
    (!out.is_empty()).then_some(out)
}

struct Caller {
    instance: wasmtime::Instance,
    /// Targets not installed yet, relative to the namespace.
    waiting: Vec<u32>,
}

struct XmCaller {
    caller_base: u32,
    instance: wasmtime::Instance,
    /// Cross-module targets not installed yet: `(slot, local_id)` in `target_base`.
    waiting: Vec<(i32, u32)>,
}

/// The installed units with unbound cells, by target namespace.
#[derive(Default)]
pub(super) struct Callers {
    by_base: std::collections::HashMap<u32, Vec<Caller>>,
    xm_by_base: std::collections::HashMap<u32, Vec<XmCaller>>,
    /// Active cross-module callers with already-bound `(slot, local_id)` cells
    /// targeting `target_base`, rebound in place when `target_base` consolidates
    /// so `$fs_external_code_xm_*` matches remapped `$Function.$code` closures
    /// without pinning superseded Tier-1 / Wave-1 instances.
    xm_bound_by_base: std::collections::HashMap<u32, Vec<XmCaller>>,
    units: usize,
    targets: usize,
    xm_bound_units: usize,
    xm_bound_targets: usize,
    /// Totals for `OFFSCRIPT_TIER_STATS`.
    installed: usize,
    bound: usize,
    xm_immediate_bound: usize,
    xm_late_installed: usize,
    xm_late_bound: usize,
    accelerated: usize,
    dropped: usize,
}

impl Callers {
    pub(super) fn retire(&mut self, dead: &std::collections::HashSet<u32>) {
        let (units, targets) = (&mut self.units, &mut self.targets);
        self.by_base.retain(|base, callers| {
            let keep = !dead.contains(base);
            if !keep {
                *units -= callers.len();
                *targets -= callers.iter().map(|c| c.waiting.len()).sum::<usize>();
            }
            keep
        });
        self.xm_by_base.retain(|target_base, callers| {
            if dead.contains(target_base) {
                *units -= callers.len();
                *targets -= callers.iter().map(|c| c.waiting.len()).sum::<usize>();
                return false;
            }
            callers.retain(|caller| {
                let keep = !dead.contains(&caller.caller_base);
                if !keep {
                    *units -= 1;
                    *targets -= caller.waiting.len();
                }
                keep
            });
            !callers.is_empty()
        });
        let (b_units, b_targets) = (&mut self.xm_bound_units, &mut self.xm_bound_targets);
        self.xm_bound_by_base.retain(|target_base, callers| {
            if dead.contains(target_base) {
                *b_units -= callers.len();
                *b_targets -= callers.iter().map(|c| c.waiting.len()).sum::<usize>();
                return false;
            }
            callers.retain(|caller| {
                let keep = !dead.contains(&caller.caller_base);
                if !keep {
                    *b_units -= 1;
                    *b_targets -= caller.waiting.len();
                }
                keep
            });
            !callers.is_empty()
        });
    }

    pub(super) fn release(&mut self, gone: &[wasmtime::Instance]) {
        if gone.is_empty() { return; }
        let (units, targets) = (&mut self.units, &mut self.targets);
        self.by_base.retain(|_, callers| {
            callers.retain(|caller| {
                let keep = !gone.contains(&caller.instance);
                if !keep {
                    *units -= 1;
                    *targets -= caller.waiting.len();
                }
                keep
            });
            !callers.is_empty()
        });
        self.xm_by_base.retain(|_, callers| {
            callers.retain(|caller| {
                let keep = !gone.contains(&caller.instance);
                if !keep {
                    *units -= 1;
                    *targets -= caller.waiting.len();
                }
                keep
            });
            !callers.is_empty()
        });
        let (b_units, b_targets) = (&mut self.xm_bound_units, &mut self.xm_bound_targets);
        self.xm_bound_by_base.retain(|_, callers| {
            callers.retain(|caller| {
                let keep = !gone.contains(&caller.instance);
                if !keep {
                    *b_units -= 1;
                    *b_targets -= caller.waiting.len();
                }
                keep
            });
            !callers.is_empty()
        });
    }

    fn add(&mut self, base: u32, instance: wasmtime::Instance, waiting: Vec<u32>) {
        if waiting.is_empty() { return; }
        if self.units == UNITS || waiting.len() > TARGETS - self.targets {
            self.dropped += 1;
            return;
        }
        self.units += 1;
        self.targets += waiting.len();
        self.by_base.entry(base).or_default().push(Caller { instance, waiting });
    }

    fn add_xm(&mut self, target_base: u32, caller_base: u32, instance: wasmtime::Instance, waiting: Vec<(i32, u32)>) {
        if waiting.is_empty() { return; }
        if self.units == UNITS || waiting.len() > TARGETS - self.targets {
            self.dropped += 1;
            return;
        }
        self.units += 1;
        self.targets += waiting.len();
        self.xm_by_base.entry(target_base).or_default().push(XmCaller { caller_base, instance, waiting });
    }

    fn add_xm_bound(&mut self, target_base: u32, caller_base: u32, instance: wasmtime::Instance, bound: Vec<(i32, u32)>) {
        if bound.is_empty() { return; }
        let list = self.xm_bound_by_base.entry(target_base).or_default();
        if let Some(existing) = list.iter_mut().find(|c| c.instance == instance) {
            for item in bound {
                if !existing.waiting.contains(&item) && self.xm_bound_targets < TARGETS {
                    existing.waiting.push(item);
                    self.xm_bound_targets += 1;
                }
            }
            return;
        }
        if self.xm_bound_units >= UNITS || bound.len() > TARGETS.saturating_sub(self.xm_bound_targets) {
            return;
        }
        self.xm_bound_units += 1;
        self.xm_bound_targets += bound.len();
        list.push(XmCaller { caller_base, instance, waiting: bound });
    }

    /// Stop waiting for targets that are installed now. Returns the units to
    /// link again and, for diagnostics only, the published targets.
    fn take_installed(&mut self, data: &[u8], directory: usize, base: u32) -> (Vec<wasmtime::Instance>, Vec<u32>) {
        let (mut instances, mut found) = (Vec::new(), Vec::new());
        let Some(callers) = self.by_base.get_mut(&base) else { return (instances, found) };
        callers.retain_mut(|caller| {
            let before = caller.waiting.len();
            caller.waiting.retain(|&id| {
                let wait = waiting(data, directory, base, id);
                if !wait && tier_stats() { found.push(id); }
                wait
            });
            if caller.waiting.len() != before { instances.push(caller.instance); }
            self.targets -= before - caller.waiting.len();
            let keep = !caller.waiting.is_empty();
            if !keep { self.units -= 1; }
            keep
        });
        if callers.is_empty() { self.by_base.remove(&base); }
        (instances, found)
    }

    /// Stop waiting for cross-module targets in `base` that are installed now.
    /// Returns `(caller_base, caller_instance, ready_(slot, local_id)s)` to bind via `offscript.xm.bind`.
    fn take_xm_installed(&mut self, data: &[u8], directory: usize, base: u32) -> Vec<(u32, wasmtime::Instance, Vec<(i32, u32)>)> {
        let mut ready = Vec::new();
        let Some(callers) = self.xm_by_base.get_mut(&base) else { return ready };
        callers.retain_mut(|caller| {
            let before = caller.waiting.len();
            let mut done = Vec::new();
            caller.waiting.retain(|&(slot, local_id)| {
                let wait = waiting(data, directory, base, local_id);
                if !wait { done.push((slot, local_id)); }
                wait
            });
            if !done.is_empty() { ready.push((caller.caller_base, caller.instance, done)); }
            self.targets -= before - caller.waiting.len();
            let keep = !caller.waiting.is_empty();
            if !keep { self.units -= 1; }
            keep
        });
        if callers.is_empty() { self.xm_by_base.remove(&base); }
        ready
    }

    #[cfg(test)]
    fn counts(&self) -> (usize, usize) { (self.units, self.targets) }

    #[cfg(test)]
    pub(super) fn wave8_stats(&self) -> (usize, usize, usize) {
        (self.accelerated, self.xm_late_bound, self.targets)
    }
}

/// In `node_demand` server mode, clamp the remaining Tier-0 countdown of active
/// non-deferred waiting targets called by a newly installed native unit to
/// `NODE_WAITING_REMAINING` (`24`), opening their feedback window in place so
/// `1x/request` server route/component callees promote rapidly with full feedback.
#[allow(clippy::too_many_arguments)]
fn accelerate_waiting_targets(
    data: &mut [u8],
    directory: usize,
    node_demand: bool,
    function_tables: bool,
    lazy_scripts: &[crate::dynamic::lazy_script::Linked],
    pending: &[Pending],
    target_base: u32,
    local_ids: &[u32],
    budget: &mut usize,
) -> usize {
    if !node_demand || *budget == 0 || local_ids.is_empty() {
        return 0;
    }
    let Ok(ns_idx) = lazy_scripts.binary_search_by_key(&target_base, |s| s.base) else {
        return 0;
    };
    let program = &lazy_scripts[ns_idx].program;
    if !program.tiered {
        return 0;
    }
    let mut clamped = 0usize;
    for &local_id in local_ids {
        if *budget == 0 {
            break;
        }
        let Some(index) = target_base.checked_add(local_id) else { continue };
        let Ok(record) = read_u32(data, directory + index as usize * 4) else { continue };
        if record == 0 {
            continue;
        }
        if !read_u32(data, record as usize + 8).is_ok_and(|c| c >= MIN_ACCELERATED_CALL_COUNT) {
            continue;
        }
        let Some((start, end)) = program.function_span(local_id as usize) else { continue };
        if super::node_heat_floor(end.saturating_sub(start) as usize) > 0 {
            continue;
        }
        if let Some(batch) = program.function_batch(local_id as usize)
            && pending.iter().any(|p| p.base == target_base && p.batches.contains(&batch))
        {
            continue;
        }
        if crate::tier0::read_feedback::accelerate_waiting_record(
            data,
            record as usize,
            NODE_WAITING_REMAINING,
            function_tables,
        ) {
            *budget -= 1;
            clamped += 1;
        }
    }
    clamped
}

/// After an installation in namespace `base` published its functions: bind
/// earlier callers (both same-module and cross-module) to them, then follow
/// `unit` for the same-module `targets` it still lacks.
pub(super) fn installed<T: crate::embedding::Host>(
    store: &mut wasmtime::StoreContextMut<'_, T>, runtime: wasmtime::Instance, memory: wasmtime::Memory,
    directory: usize, base: u32, unit: Option<wasmtime::Instance>, mut targets: Vec<u32>,
) -> Result<()> {
    let (data, host) = memory.data_and_store_mut(&mut *store);
    let state = host.offscript_mut().dynamic.as_mut().unwrap();
    let function_tables = state.options.optimize_function_tables;
    let (instances, found, xm_ready) = {
        let callers = &mut state.background.as_mut().unwrap().late;
        let (instances, found) = callers.take_installed(data, directory, base);
        let xm_ready = callers.take_xm_installed(data, directory, base);
        if let Some(unit) = unit {
            targets.retain(|&id| waiting(data, directory, base, id));
            callers.add(base, unit, targets.clone());
        } else {
            targets.clear();
        }
        (instances, found, xm_ready)
    };
    if !targets.is_empty() {
        let already = state.background.as_ref().unwrap().late.accelerated;
        let mut budget = MAX_ACCELERATED_PER_INSTALL.min(MAX_ACCELERATED_PER_STORE.saturating_sub(already));
        let clamped = {
            let queue = state.background.as_ref().unwrap();
            accelerate_waiting_targets(
                data,
                directory,
                queue.node_demand,
                function_tables,
                &state.lazy_scripts,
                &queue.pending,
                base,
                &targets,
                &mut budget,
            )
        };
        if clamped != 0 {
            state.background.as_mut().unwrap().late.accelerated += clamped;
        }
    }
    if instances.is_empty() && xm_ready.is_empty() { return Ok(()); }
    for instance in &instances {
        // The unit is linked, so this only repeats lookups. It runs no
        // JavaScript. As for any link error, the caller discards the realm.
        instance.get_typed_func::<(), ()>(&mut *store, "offscript.dynamic.link")
            .and_then(|link| link.call(&mut *store, ()))
            .map_err(|e| anyhow::anyhow!("bind late calls: {e:#}"))?;
    }
    let mut xm_found = 0usize;
    let mut xm_bound = 0usize;
    let mut newly_bound: Vec<(u32, wasmtime::Instance, Vec<(i32, u32)>)> = Vec::new();
    for (caller_base, instance, slots) in &xm_ready {
        let bind = instance.get_typed_func::<(i32, i32), i32>(&mut *store, "offscript.xm.bind")
            .map_err(|e| anyhow::anyhow!("bind late cross-module calls: {e:#}"))?;
        let mut ok_slots = Vec::new();
        for &(slot, local_id) in slots {
            xm_found += 1;
            let code = bind.call(&mut *store, (slot, (base + local_id) as i32))
                .map_err(|e| anyhow::anyhow!("bind late cross-module slot {slot}: {e:#}"))?;
            if code >= 0 {
                xm_bound += 1;
                ok_slots.push((slot, local_id));
            }
        }
        if !ok_slots.is_empty() {
            newly_bound.push((*caller_base, *instance, ok_slots));
        }
    }
    {
        let callers = &mut store.data_mut().offscript_mut().dynamic.as_mut().unwrap().background.as_mut().unwrap().late;
        callers.installed += found.len();
        callers.xm_late_installed += xm_found;
        callers.xm_late_bound += xm_bound;
        for (caller_base, instance, ok_slots) in newly_bound {
            callers.add_xm_bound(base, caller_base, instance, ok_slots);
        }
    }
    if tier_stats() {
        // A published body without a plain scalar entry leaves -1.
        let bound = match runtime.get_cached_typed_func::<i32, i32>(&mut *store, export_key!("func/fs_lazy_scalar_code")) {
            Ok(peek) => found.iter().filter(|&&id| peek.call(&mut *store, (base + id) as i32).is_ok_and(|code| code >= 0)).count(),
            Err(_) => 0,
        };
        let callers = &mut store.data_mut().offscript_mut().dynamic.as_mut().unwrap().background.as_mut().unwrap().late;
        callers.bound += bound;
        eprintln!("offscript-late-calls: {}", serde_json::json!({
            "base": base, "units": instances.len(), "installed": found.len(), "bound": bound,
            "xm_units": xm_ready.len(), "xm_installed": xm_found, "xm_bound": xm_bound,
            "total_installed": callers.installed, "total_bound": callers.bound,
            "total_xm_late_bound": callers.xm_late_bound, "accelerated": callers.accelerated,
            "waiting_units": callers.units, "waiting_targets": callers.targets, "dropped_units": callers.dropped,
        }));
    }
    Ok(())
}

/// Bind a newly linked unit's self-describing cross-module link table
/// (`offscript.xm.{count,meta,bind}`). Already-installed callees bind
/// immediately; callees still in Tier 0 are registered for late rebinding
/// when `late::enabled()` is true.
pub(super) fn bind_cross_module<T: crate::embedding::Host>(
    store: &mut wasmtime::StoreContextMut<'_, T>, memory: wasmtime::Memory,
    directory: usize, caller_base: u32, unit: wasmtime::Instance,
) -> Result<()> {
    let Ok(count_fn) = unit.get_typed_func::<(), i32>(&mut *store, "offscript.xm.count") else {
        return Ok(());
    };
    let count = count_fn.call(&mut *store, ()).map_err(|e| anyhow::anyhow!("xm count: {e:#}"))?;
    if count <= 0 { return Ok(()); }
    let meta_fn = unit.get_typed_func::<i32, (i64, i32, i32)>(&mut *store, "offscript.xm.meta")
        .map_err(|e| anyhow::anyhow!("xm meta: {e:#}"))?;
    let bind_fn = unit.get_typed_func::<(i32, i32), i32>(&mut *store, "offscript.xm.bind")
        .map_err(|e| anyhow::anyhow!("xm bind: {e:#}"))?;
    let mut entries = Vec::with_capacity(count as usize);
    for slot in 0..count {
        let (id0, id1, packed) = meta_fn.call(&mut *store, slot)
            .map_err(|e| anyhow::anyhow!("xm meta({slot}): {e:#}"))?;
        if packed < 0 { continue; }
        let local_id = (packed as u32) & 0x3fff_ffff;
        entries.push((slot, (id0 as u64, id1 as u32), local_id));
    }
    let mut immediate: Vec<(u32, i32, u32, i32)> = Vec::new();
    let mut deferred: std::collections::BTreeMap<u32, Vec<(i32, u32)>> = std::collections::BTreeMap::new();
    {
        let (data, host) = memory.data_and_store_mut(&mut *store);
        let state = host.offscript_mut().dynamic.as_mut().unwrap();
        let lazy_scripts = &state.lazy_scripts;
        // Build an identity -> index map only when both tables are non-trivial.
        let index_map: Option<std::collections::HashMap<(u64, u32), usize>> = (entries.len() > 4 && lazy_scripts.len() > 32).then(|| {
            let mut map = std::collections::HashMap::with_capacity(lazy_scripts.len());
            for (i, ns) in lazy_scripts.iter().enumerate() {
                if ns.dynamic_key.is_some() || !ns.program.tiered { continue; }
                for script in &ns.program.scripts {
                    map.entry(script.identity).or_insert(i);
                }
            }
            map
        });
        let find_base = |identity: (u64, u32), local_id: u32| -> Option<u32> {
            let matches = |ns: &crate::dynamic::lazy_script::Linked| -> bool {
                ns.dynamic_key.is_none()
                    && ns.program.tiered
                    && ns.program.function(local_id as usize).is_some_and(|f| {
                        ns.program.scripts.get(f.candidate.script as usize)
                            .is_some_and(|sc| sc.identity == identity)
                    })
            };
            if let Some(map) = &index_map {
                let &idx = map.get(&identity)?;
                let ns = &lazy_scripts[idx];
                if matches(ns) { return Some(ns.base); }
            }
            lazy_scripts.iter().find(|ns| matches(ns)).map(|ns| ns.base)
        };
        for &(slot, identity, local_id) in &entries {
            let Some(other_base) = find_base(identity, local_id) else { continue };
            let Some(global_id) = other_base.checked_add(local_id).and_then(|id| i32::try_from(id).ok()) else { continue };
            if waiting(data, directory, other_base, local_id) {
                if enabled() {
                    deferred.entry(other_base).or_default().push((slot, local_id));
                }
            } else {
                immediate.push((other_base, slot, local_id, global_id));
            }
        }
        if !deferred.is_empty() {
            {
                let callers = &mut state.background.as_mut().unwrap().late;
                for (other_base, slots) in &deferred {
                    callers.add_xm(*other_base, caller_base, unit, slots.clone());
                }
            }
            let function_tables = state.options.optimize_function_tables;
            let already = state.background.as_ref().unwrap().late.accelerated;
            let mut budget = MAX_ACCELERATED_PER_INSTALL.min(MAX_ACCELERATED_PER_STORE.saturating_sub(already));
            let mut total_clamped = 0usize;
            {
                let queue = state.background.as_ref().unwrap();
                for (&other_base, slots) in &deferred {
                    if budget == 0 {
                        break;
                    }
                    let mut ids: Vec<u32> = slots.iter().map(|&(_, id)| id).collect();
                    ids.sort_unstable();
                    ids.dedup();
                    total_clamped += accelerate_waiting_targets(
                        data,
                        directory,
                        queue.node_demand,
                        function_tables,
                        &state.lazy_scripts,
                        &queue.pending,
                        other_base,
                        &ids,
                        &mut budget,
                    );
                }
            }
            if total_clamped != 0 {
                state.background.as_mut().unwrap().late.accelerated += total_clamped;
            }
        }
    }
    let mut bound_now = 0usize;
    let mut bound_by_base: std::collections::BTreeMap<u32, Vec<(i32, u32)>> = std::collections::BTreeMap::new();
    for &(other_base, slot, local_id, global_id) in &immediate {
        let code = bind_fn.call(&mut *store, (slot, global_id))
            .map_err(|e| anyhow::anyhow!("xm bind({slot}, {global_id}): {e:#}"))?;
        if code >= 0 {
            bound_now += 1;
            bound_by_base.entry(other_base).or_default().push((slot, local_id));
        }
    }
    if !bound_by_base.is_empty() {
        if let Some(bg) = store.data_mut().offscript_mut().dynamic.as_mut().unwrap().background.as_mut() {
            for (other_base, slots) in bound_by_base {
                bg.late.add_xm_bound(other_base, caller_base, unit, slots);
            }
        }
    }
    if tier_stats() {
        let deferred_count: usize = deferred.values().map(Vec::len).sum();
        let callers = &mut store.data_mut().offscript_mut().dynamic.as_mut().unwrap().background.as_mut().unwrap().late;
        callers.xm_immediate_bound += bound_now;
        eprintln!("offscript-xm-calls: {}", serde_json::json!({
            "base": caller_base, "slots": entries.len(), "immediate": immediate.len(),
            "bound": bound_now, "deferred": deferred_count,
            "total_xm_immediate_bound": callers.xm_immediate_bound, "accelerated": callers.accelerated,
            "waiting_units": callers.units, "waiting_targets": callers.targets,
        }));
    }
    Ok(())
}

/// Rebind active cross-module callers' `$fs_external_code_xm_*` globals after
/// `base` installs a consolidated Tier-2 unit so every caller tracks the new
/// `$Function.$code` index without keeping superseded instances alive.
pub(super) fn rebind_xm_after_consolidation<T: crate::embedding::Host>(
    store: &mut wasmtime::StoreContextMut<'_, T>,
    base: u32,
    exclude: Option<wasmtime::Instance>,
) -> Result<()> {
    let targets: Vec<(wasmtime::Instance, Vec<(i32, u32)>)> = {
        let Some(state) = store.data().offscript().dynamic.as_ref() else { return Ok(()) };
        let Some(bg) = state.background.as_ref() else { return Ok(()) };
        let Some(list) = bg.late.xm_bound_by_base.get(&base) else { return Ok(()) };
        list.iter()
            .filter(|c| Some(c.instance) != exclude)
            .map(|c| (c.instance, c.waiting.clone()))
            .collect()
    };
    for (instance, slots) in targets {
        let Ok(bind) = instance.get_typed_func::<(i32, i32), i32>(&mut *store, "offscript.xm.bind") else {
            continue;
        };
        for (slot, local_id) in slots {
            let Some(global_id) = base.checked_add(local_id).and_then(|id| i32::try_from(id).ok()) else {
                continue;
            };
            let _ = bind.call(&mut *store, (slot, global_id));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_unbound_scalar_call_cells_are_looked_up_again() {
        let call = |lookup: &str, cell: &str| [W::call(lookup), W::global_set(cell)];
        let mut link = vec![W::i32_const(7), W::global_get("$fs_unit_lazy_base"), W::I32Add];
        link.extend(call("$fs_lazy_scalar_code", "$fs_external_code_7"));
        link.push(W::i32_const(9));
        link.extend(call("$fs_lazy_scalar_code", "$fs_external_code_9"));
        for (lookup, cell) in [("$fs_lazy_construct_scalar_code", "$fs_external_code_3"), ("$fs_lazy_scalar_code", "$spec_code_4")] {
            link.push(W::i32_const(3));
            link.extend(call(lookup, cell));
        }
        let text = rebind(&link).unwrap();
        assert_eq!(text.split_whitespace().collect::<Vec<_>>().join(" "),
            "global.get $fs_external_code_7 i32.const 0 i32.lt_s if i32.const 7 global.get $fs_unit_lazy_base i32.add \
             call $fs_lazy_scalar_code global.set $fs_external_code_7 end \
             global.get $fs_external_code_9 i32.const 0 i32.lt_s if i32.const 9 \
             call $fs_lazy_scalar_code global.set $fs_external_code_9 end");
        assert!(rebind(&link[link.len() - 6..]).is_none());
    }

    /// The options are read once per process.
    #[cfg(feature = "http")]
    #[test]
    fn late_calls_bind_once_without_recompiling() {
        run_child("late_calls_child", "OFFSCRIPT_LATE_CALLS");
    }

    #[cfg(feature = "http")]
    fn run_child(test: &str, option: &str) {
        let mut cmd = std::process::Command::new(std::env::current_exe().unwrap());
        cmd.args(["--exact", &format!("dynamic::background::late::tests::{test}"), "--ignored", "--nocapture"])
            .env_remove("OFFSCRIPT_LATE_CALLS").env_remove("OFFSCRIPT_CROSS_CALL").env_remove("OFFSCRIPT_CHAIN_OPT")
            .env("OFFSCRIPT_DIRECT_CALL_STATS", "1")
            .env_remove("OFFSCRIPT_DIRECT_CALLS").env_remove("OFFSCRIPT_TIER_THRESHOLD");
        if option == "OFFSCRIPT_CROSS_CALL" {
            // Test cross-call inline mode without late call rebinding.
            cmd.env("OFFSCRIPT_LATE_CALLS", "0");
        }
        if !option.is_empty() {
            cmd.env(option, "1");
        }
        let output = cmd.output().unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success() && stdout.contains("1 passed"),
            "stdout:\n{stdout}\nstderr:\n{}", String::from_utf8_lossy(&output.stderr));
    }

    #[cfg(feature = "http")]
    #[test]
    #[ignore = "run by late_calls_bind_once_without_recompiling"]
    fn late_calls_child() {
        use super::super::tests::turn;
        type Store = wasmtime::Store<crate::host::Host>;
        assert!(enabled() && crate::call_feedback::stats() && crate::dynamic::tiered_modules());
        const SOURCES: &[(&str, &str)] = &[("late.mjs", "
            function callee(x) { return x + 1; }
            function other(x) { return x * 10; }
            function caller(f, x, go) { return go ? f(x) : 0; }
            globalThis.callee = callee; globalThis.other = other; globalThis.caller = caller;
        ")];
        let request = |store: &mut Store| {
            let mut requests = take_tier_up_requests(store).unwrap();
            assert_eq!(requests.len(), 1);
            requests.pop().unwrap()
        };
        let install = |store: &mut Store, request: TierUpRequest| {
            let compiled = request.compile(store.engine(), crate::units::script_module).unwrap();
            assert!(install_tier_up(store, compiled).unwrap());
        };
        fn waiting(store: &Store) -> (usize, usize) {
            store.data().offscript().dynamic.as_ref().unwrap().background.as_ref().unwrap().late.counts()
        }
        let hits = |store: &mut Store| {
            let runtime = store.data().offscript().dynamic.as_ref().unwrap().runtime;
            runtime.get_global(&mut *store, "global/fs_feedback_hits").unwrap().get(&mut *store).i64().unwrap()
        };
        // One entry records the target; the next makes only the caller hot.
        let heat_caller = "caller(callee, 1, true); caller(callee, 1, false);";

        let mut store = super::super::http::tests::modules(64, SOURCES, false);
        turn(&mut store, heat_caller);
        let caller = request(&mut store);
        let late = caller.request.compiled_call_targets.clone();
        assert_eq!((caller.functions(), late.len()), (1, 1));
        assert!(!caller.ids.contains(late.first().unwrap()));
        install(&mut store, caller);
        assert_eq!(waiting(&store), (1, 1));
        let start = hits(&mut store);
        turn(&mut store, "print(caller(callee, 5, true)); print(caller(callee, 6, true));");
        assert_eq!(hits(&mut store), start, "the callee is still interpreted");

        let callee = request(&mut store);
        assert!(callee.ids.contains(late.first().unwrap()));
        install(&mut store, callee);
        assert_eq!(waiting(&store), (0, 0), "nothing left to retry");
        // An old closure takes its native code index at its first call.
        turn(&mut store, "caller(callee, 0, true);");
        store.gc(None).unwrap();
        let start = hits(&mut store);
        turn(&mut store, "print(caller(callee, 7, true)); print(caller(callee, 8, true));");
        assert_eq!(hits(&mut store), start + 2, "the caller's existing code calls it directly");
        // Another target, or none, still takes the ordinary call.
        turn(&mut store, "print(caller(other, 7, true)); print(caller(x => -x, 7, true));
            try { caller(1, 1, true); } catch (e) { print(e.constructor.name); }
            print(caller(callee, 9, true));");
        assert_eq!(hits(&mut store), start + 3);
        assert_eq!(String::from_utf8_lossy(&store.data().stdout), "6\n7\n8\n9\n70\n-7\nTypeError\n10\n");

        // The caller is compiled for the same targets when the callee was
        // installed first, and needs no second link.
        let mut store = super::super::http::tests::modules(64, SOURCES, false);
        turn(&mut store, "callee(1); callee(2);");
        let callee = request(&mut store);
        install(&mut store, callee);
        turn(&mut store, heat_caller);
        let caller = request(&mut store);
        assert_eq!(caller.request.compiled_call_targets, late);
        install(&mut store, caller);
        assert_eq!(waiting(&store), (0, 0));

        // A retired namespace leaves nothing that could reach its instances.
        let mut store = super::super::http::tests::modules(64, SOURCES, false);
        turn(&mut store, heat_caller);
        let caller = request(&mut store);
        let base = caller.request.id_base;
        install(&mut store, caller);
        assert_eq!(waiting(&store), (1, 1));
        retire_namespaces(&mut store, &[base].into());
        assert_eq!(waiting(&store), (0, 0));
    }

    #[cfg(feature = "http")]
    #[test]
    fn cross_calls_enter_the_live_callee_of_another_unit() {
        run_child("cross_calls_child", "OFFSCRIPT_CROSS_CALL");
    }

    #[cfg(feature = "http")]
    #[test]
    #[ignore = "run by cross_calls_enter_the_live_callee_of_another_unit"]
    fn cross_calls_child() {
        use super::super::tests::turn;
        type Store = wasmtime::Store<crate::host::Host>;
        assert!(crate::call_protocol::cross_call_enabled() && crate::call_feedback::stats() && crate::dynamic::tiered_modules());
        const SOURCES: &[(&str, &str)] = &[("cross.mjs", "
            function callee(x) { return x + 1; }
            function other(x) { return x * 10; }
            function caller(f, x, go) { return go ? f(x) : 0; }
            globalThis.callee = callee; globalThis.other = other; globalThis.caller = caller;
        ")];
        let request = |store: &mut Store| {
            let mut requests = take_tier_up_requests(store).unwrap();
            assert_eq!(requests.len(), 1);
            requests.pop().unwrap()
        };
        // Whether the caller's scalar body (not its adapter) makes the table call.
        let install = |store: &mut Store, request: TierUpRequest| {
            let mut enters = false;
            let compiled = request.compile(store.engine(), |engine, wasm, full| {
                let wat = wasmprinter::print_bytes(wasm)?;
                enters |= wat.split("\n  (func ").any(|body| body.lines().next().is_some_and(|name| name.contains("fs_scalar_body_caller"))
                    && body.contains("call_indirect") && !body.contains("direct_target"));
                crate::units::script_module(engine, wasm, full)
            }).unwrap();
            assert!(install_tier_up(store, compiled).unwrap());
            enters
        };
        let hits = |store: &mut Store| {
            let runtime = store.data().offscript().dynamic.as_ref().unwrap().runtime;
            runtime.get_global(&mut *store, "global/fs_feedback_hits").unwrap().get(&mut *store).i64().unwrap()
        };
        let heat_caller = "caller(callee, 1, true); caller(callee, 1, false);";
        // Another function, a lexical receiver, a built-in, a throwing callee
        // and a value that is not callable, all at the one site.
        let mixed = "print(caller(callee, 7, true)); print(caller(other, 7, true));
            print(caller(function () { return x => this.k + x; }.call({k: 100}), 7, true));
            print(caller(Math.abs, -7, true));
            try { caller(x => { throw new TypeError('t' + x); }, 7, true); } catch (e) { print(e.message); }
            try { caller(1, 1, true); } catch (e) { print(e.constructor.name); }
            print(caller(callee, 9, true));";
        let expected = "8\n70\n107\n7\nt7\nTypeError\n10\n";

        // The callee is installed: call feedback names it.
        let mut store = super::super::http::tests::modules(64, SOURCES, false);
        turn(&mut store, "callee(1); callee(2);");
        let callee = request(&mut store);
        install(&mut store, callee);
        turn(&mut store, heat_caller);
        let caller = request(&mut store);
        assert_eq!(caller.request.compiled_call_targets.len(), 1);
        assert!(install(&mut store, caller));
        store.gc(None).unwrap();
        let start = hits(&mut store);
        turn(&mut store, "caller(callee, 0, true);");
        assert_eq!(hits(&mut store), start + 1);
        turn(&mut store, mixed);
        assert!(hits(&mut store) >= start + 3, "the site still enters its first target");
        assert_eq!(String::from_utf8_lossy(&store.data().stdout), expected);

        // The caller is first: its site needs no target and no second link.
        let mut store = super::super::http::tests::modules(64, SOURCES, false);
        turn(&mut store, heat_caller);
        let caller = request(&mut store);
        assert!(caller.request.compiled_call_targets.is_empty());
        assert!(install(&mut store, caller));
        turn(&mut store, "print(caller(callee, 5, true)); print(caller(callee, 6, true));");
        let callee = request(&mut store);
        install(&mut store, callee);
        turn(&mut store, mixed);
        assert_eq!(String::from_utf8_lossy(&store.data().stdout), format!("6\n7\n{expected}"));
    }

    #[cfg(feature = "http")]
    #[test]
    fn chains_inline_across_units_and_keep_live_bindings() {
        run_child("chains_child", "OFFSCRIPT_CHAIN_OPT");
    }

    #[cfg(feature = "http")]
    #[test]
    #[ignore = "run by chains_inline_across_units_and_keep_live_bindings"]
    fn chains_child() {
        use super::super::tests::turn;
        assert!(crate::spec_inline::chain::enabled() && enabled() && crate::dynamic::tiered_modules());
        const SOURCES: &[(&str, &str)] = &[("chain.mjs", "
            let bias = 1;
            let step = leaf;
            function leaf(o) { return o.v + bias; }
            function mid(o) { return 3 + leaf(o) * 2; }
            function top(o) { return mid(o) - 1; }
            function twice(o) { return step(o) + step(o); }
            function bump(o) { o.n++; return o.n; }
            function down(o) { o.n--; return o.n; }
            function forward(f, o) { return f(o); }
            function either(f, o) { return f(o); }
            function repeat(f, o) { for (let i = 0; i < 2; i++) f(o); return o.n; }
            Object.assign(globalThis, { bump, down, forward, either, repeat, leaf, mid, top, twice, setBias(v) { bias = v; }, setStep(f) { step = f; } });
            globalThis.stackOf = () => { try { top(null); } catch (e) { return e.constructor.name + e.stack; } };
        ")];
        // Heat one caller at a time. The queue coalesces simultaneously
        // ready functions even when the configured source batch is tiny.
        let heat = [
            "leaf({v: 1}); leaf({v: 2});",
            "mid({v: 1}); mid({v: 2});",
            "top({v: 1}); top({v: 2});",
            "twice({v: 1}); twice({v: 2});",
            "bump({n: 1}); bump({n: 2});",
            "down({n: 1}); down({n: 2});",
            "forward(bump, {n: 1}); forward(bump, {n: 2});",
            "either(bump, {n: 1}); either(down, {n: 2});",
            "repeat(bump, {n: 1}); repeat(bump, {n: 2});",
        ];
        let verify = "print(top({ v: 4 }));
            setBias(10); print(top({ v: 4 }));
            setBias('x'); print(top({ v: 4 })); print(twice({ v: 4 }));
            setBias(1); print(top({ v: 4 })); print(top({ a: 1, v: 4 })); print(top({}));
            globalThis.reads = 0;
            print(top({ get v() { reads++; return 4; } })); print(reads);
            print(twice({ v: 1 }));
            setStep(o => o.v * 100); print(twice({ v: 1 }));
            setStep(1); try { twice({ v: 1 }); } catch (e) { print(e.constructor.name); }
            setStep(leaf); print(twice({ v: 1 }));
            print(stackOf() === firstStack);
            print(forward(bump, {n: 10})); print(forward(down, {n: 10}));
            print(either(bump, {n: 7})); print(either(down, {n: 7}));
            print(either(o => o.n * 3, {n: 7})); print(repeat(bump, {n: 10}));
            globalThis.reads = 0;
            try { forward(bump, { get n() { reads++; throw new Error('stop'); } }); }
            catch (e) { print(e.message); }
            print(reads);";
        let expected = "12\n30\nNaN\n4x4x\n12\n12\nNaN\n12\n1\n4\n200\nTypeError\n4\ntrue\n11\n9\n8\n6\n21\n12\nstop\n1\n";
        // At threshold two only the first call is recorded. Give the
        // two-target site time to see both functions before promotion.
        let mut store = super::super::http::tests::modules_with_threshold(64, SOURCES, false, 4);
        turn(&mut store, "globalThis.firstStack = stackOf();");
        let mut top = Vec::new();
        let mut checked = [false; 3];
        for calls in heat {
            turn(&mut store, &calls.repeat(2));
            for request in take_tier_up_requests(&mut store).unwrap() {
                assert_eq!(request.functions(), 1);
                let compiled = request.compile(store.engine(), |engine, wasm, full| {
                    let wat = wasmprinter::print_bytes(wasm)?;
                    // A write rules out speculative inlining. Ordinary scalar
                    // calls use the published entry, while a loop still calls
                    // its own copy directly. Verify both arms of a pair.
                    for body in wat.split("\n  (func ") {
                        let name = body.lines().next().unwrap_or_default();
                        let cases = [("fs_scalar_body_forward", 1), ("fs_scalar_body_either", 2), ("fs_scalar_body_repeat", 0)];
                        for (i, (caller, indirect)) in cases.into_iter().enumerate() {
                            if !name.contains(caller) { continue; }
                            if indirect == 0 {
                                assert!(body.contains("call $fs_scalar_body_bump"), "{body}");
                            } else {
                                assert_eq!(body.matches("call_indirect").count(), indirect, "{body}");
                                assert!(!body.contains("call $fs_scalar_body_bump") && !body.contains("call $fs_scalar_body_down"), "{body}");
                            }
                            checked[i] = true;
                        }
                    }
                    top.extend(wat.split("\n  (func ").filter(|body| body.lines().next()
                        .is_some_and(|name| name.contains("fs_scalar_body_top"))).map(str::to_owned));
                    crate::units::script_module(engine, wasm, full)
                }).unwrap();
                assert!(install_tier_up(&mut store, compiled).unwrap());
            }
        }
        assert_eq!(checked, [true; 3]);
        let [top] = top.as_slice() else { panic!("`top` was promoted {} times", top.len()) };
        // The addition is in `leaf`, two units away, and the product in `mid`.
        assert!(top.contains("f64.mul") && top.contains("f64.add"), "{top}");
        store.gc(None).unwrap();
        // The second round runs with every cache of the first one filled.
        for _ in 0..2 { turn(&mut store, verify); }
        assert_eq!(String::from_utf8_lossy(&store.data().stdout), expected.repeat(2));
    }

    #[cfg(feature = "http")]
    #[test]
    fn late_calls_default_on_binds_arrows_and_respects_opt_out() {
        // Default ON (OFFSCRIPT_LATE_CALLS unset)
        run_child("late_default_and_arrows_child", "");
        // Explicit opt-out OFFSCRIPT_LATE_CALLS=0
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "dynamic::background::late::tests::late_opt_out_child", "--ignored", "--nocapture"])
            .env("OFFSCRIPT_LATE_CALLS", "0")
            .env_remove("OFFSCRIPT_CHAIN_OPT")
            .output().unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success() && stdout.contains("1 passed"),
            "stdout:\n{stdout}\nstderr:\n{}", String::from_utf8_lossy(&output.stderr));
    }

    #[cfg(feature = "http")]
    #[test]
    #[ignore = "run by late_calls_default_on_binds_arrows_and_respects_opt_out"]
    fn late_opt_out_child() {
        assert!(!enabled(), "OFFSCRIPT_LATE_CALLS=0 must disable late calls");
        assert!(crate::units::optimization_tag().contains("-nlc"),
            "optimization_tag must distinguish OFFSCRIPT_LATE_CALLS=0: {}", crate::units::optimization_tag());
    }

    #[cfg(feature = "http")]
    #[test]
    #[ignore = "run by late_calls_default_on_binds_arrows_and_respects_opt_out"]
    fn late_default_and_arrows_child() {
        use super::super::tests::turn;
        type Store = wasmtime::Store<crate::host::Host>;
        assert!(enabled(), "late calls must default to ON");
        assert!(!crate::units::optimization_tag().contains("-nlc"));
        const SOURCES: &[(&str, &str)] = &[("late_arrow.mjs", "
            const hostObj = {
                bias: 100,
                makeArrow() {
                    return (x) => this.bias + x;
                },
            };
            const arrow = hostObj.makeArrow();
            function caller(f, x, go) { return go ? f(x) : 0; }
            globalThis.arrow = arrow;
            globalThis.caller = caller;
        ")];
        let request = |store: &mut Store| {
            let mut requests = take_tier_up_requests(store).unwrap();
            assert_eq!(requests.len(), 1);
            requests.pop().unwrap()
        };
        let install = |store: &mut Store, request: TierUpRequest| {
            let compiled = request.compile(store.engine(), crate::units::script_module).unwrap();
            assert!(install_tier_up(store, compiled).unwrap());
        };
        let waiting = |store: &Store| {
            store.data().offscript().dynamic.as_ref().unwrap().background.as_ref().unwrap().late.counts()
        };
        let hits = |store: &mut Store| {
            let runtime = store.data().offscript().dynamic.as_ref().unwrap().runtime;
            runtime.get_global(&mut *store, "global/fs_feedback_hits").unwrap().get(&mut *store).i64().unwrap()
        };
        let mut store = super::super::http::tests::modules(64, SOURCES, false);
        // Heat caller first while arrow is still Tier 0.
        turn(&mut store, "caller(arrow, 1, true); caller(arrow, 1, false);");
        let caller_req = request(&mut store);
        assert_eq!(caller_req.request.compiled_call_targets.len(), 1,
            "arrow target must be included in late targets");
        install(&mut store, caller_req);
        assert_eq!(waiting(&store), (1, 1));
        let before = hits(&mut store);
        turn(&mut store, "print(caller(arrow, 5, true)); print(caller(arrow, 6, true));");
        assert_eq!(hits(&mut store), before, "arrow is still interpreted");
        // Now promote arrow -> late rebinding binds the caller's arrow cell!
        let arrow_req = request(&mut store);
        install(&mut store, arrow_req);
        assert_eq!(waiting(&store), (0, 0));
        // One call initializes the existing closure's native code index.
        turn(&mut store, "caller(arrow, 0, true);");
        let before = hits(&mut store);
        turn(&mut store, "print(caller(arrow, 7, true)); print(caller(arrow, 8, true));");
        assert_eq!(hits(&mut store), before + 2, "late-bound arrow must take the direct path");
        // Calling arrow as a method on a wrong receiver still preserves lexical `this`!
        turn(&mut store, "const wrong = { bias: -999, f: arrow }; print(caller(wrong.f, 9, true));");
        assert_eq!(hits(&mut store), before + 3);
        assert_eq!(String::from_utf8_lossy(&store.data().stdout), "105\n106\n107\n108\n109\n");
    }

    #[cfg(feature = "http")]
    #[test]
    fn cross_module_direct_and_late_calls_work_across_namespaces() {
        run_child("cross_module_calls_child", "");
    }

    #[cfg(feature = "http")]
    #[test]
    #[ignore = "run by cross_module_direct_and_late_calls_work_across_namespaces"]
    fn cross_module_calls_child() {
        use super::super::tests::turn;
        type Store = wasmtime::Store<crate::host::Host>;
        assert!(enabled() && crate::call_feedback::stats() && crate::dynamic::tiered_modules());
        const SOURCES: &[(&str, &str)] = &[
            ("mod_a.mjs", "
                import { add, withDefault, oneArg, lexArrow, plainArrow, Point, ClassPoint, boom } from 'mod_b.mjs';
                import { mul, altArrow } from 'mod_c.mjs';
                function localAdd(x) { return x + 1000; }
                function callMono(a, b, go) { return go ? add(a, b) : 0; }
                function callUnder(x, go) { return go ? withDefault(x) : 0; }
                function callOver(x, go) { return go ? oneArg(x, 99, 100) : 0; }
                function callLexArrow(x, go) { return go ? lexArrow(x) : ''; }
                function callPlainArrow(x, go) { return go ? plainArrow(x) : 0; }
                function callBimorphicXmXm(f, x, go) { return go ? f(x) : 0; }
                function callBimorphicLocalXm(f, x, go) { return go ? f(x) : 0; }
                function callCtor(x, y, go) { return go ? new Point(x, y) : null; }
                function callClassCtor(x, y, go) { return go ? new ClassPoint(x, y) : null; }
                function callDynamic(f, a, b, go) { return go ? f(a, b) : 0; }
                function callBoom(x, go) { return go ? boom(x) : 0; }
                Object.assign(globalThis, {
                    add, withDefault, oneArg, mul, localAdd, lexArrow, plainArrow, altArrow, Point, ClassPoint, boom,
                    callMono, callUnder, callOver, callLexArrow, callPlainArrow,
                    callBimorphicXmXm, callBimorphicLocalXm, callCtor, callClassCtor, callDynamic, callBoom,
                });
            "),
            ("mod_b.mjs", "
                export function add(a, b) { return a + b; }
                export function withDefault(a, b = 10) { return a + b; }
                export function oneArg(a) { return a * 3; }
                const holder = {
                    tag: 'MODB',
                    bias: 50,
                    build() { return (x) => this.tag + ':' + (this.bias + x); },
                };
                export const lexArrow = holder.build();
                export const plainArrow = (x) => x * 4;
                export function Point(x, y) { this.x = x; this.y = y; }
                export class ClassPoint {
                    constructor(x, y) { this.x = x; this.y = y; }
                }
                export function boom(x) {
                    if (x < 0) throw new Error('boom:' + x);
                    return x + 1;
                }
            "),
            ("mod_c.mjs", "
                export function mul(a, b) { return a * b; }
                export const altArrow = (x) => x * 5;
            "),
        ];
        let drain_all = |store: &mut Store, saw_xm_exports: &mut bool| -> usize {
            let mut count = 0;
            for req in take_tier_up_requests(store).unwrap() {
                let has_xm = !req.xm_targets.is_empty();
                let compiled = req.compile(store.engine(), |engine, wasm, full| {
                    if has_xm {
                        let wat = wasmprinter::print_bytes(wasm)?;
                        assert!(wat.contains("\"offscript.xm.count\""), "missing offscript.xm.count");
                        assert!(wat.contains("\"offscript.xm.meta\""), "missing offscript.xm.meta");
                        assert!(wat.contains("\"offscript.xm.bind\""), "missing offscript.xm.bind");
                        assert!(wat.contains("$fs_external_code_xm_0"), "missing xm code global");
                        *saw_xm_exports = true;
                    }
                    crate::units::script_module(engine, wasm, full)
                }).unwrap();
                assert!(install_tier_up(store, compiled).unwrap());
                count += 1;
            }
            count
        };
        let waiting = |store: &Store| {
            store.data().offscript().dynamic.as_ref().unwrap().background.as_ref().unwrap().late.counts()
        };
        let hits = |store: &mut Store| {
            let runtime = store.data().offscript().dynamic.as_ref().unwrap().runtime;
            runtime.get_global(&mut *store, "global/fs_feedback_hits").unwrap().get(&mut *store).i64().unwrap()
        };
        let construct_hits = |store: &mut Store| {
            let runtime = store.data().offscript().dynamic.as_ref().unwrap().runtime;
            runtime.get_global(&mut *store, "global/fs_feedback_construct_hits").unwrap().get(&mut *store).i64().unwrap()
        };

        // Threshold 4 gives bimorphic sites room to see both targets before promotion.
        let mut store = super::super::http::tests::modules_with_threshold(64, SOURCES, false, 4);
        let mut saw_xm_exports = false;

        // 1. Heat ALL callers in mod_a FIRST while every callee in mod_b and mod_c is still Tier 0!
        turn(&mut store, "
            callMono(1, 2, true); callMono(1, 2, false); callMono(1, 2, false); callMono(1, 2, false);
            callUnder(5, true); callUnder(5, false); callUnder(5, false); callUnder(5, false);
            callOver(5, true); callOver(5, false); callOver(5, false); callOver(5, false);
            callLexArrow(5, true); callLexArrow(5, false); callLexArrow(5, false); callLexArrow(5, false);
            callPlainArrow(5, true); callPlainArrow(5, false); callPlainArrow(5, false); callPlainArrow(5, false);
            callBimorphicXmXm(plainArrow, 2, true); callBimorphicXmXm(altArrow, 2, true);
            callBimorphicXmXm(plainArrow, 2, false); callBimorphicXmXm(altArrow, 2, false);
            callBimorphicLocalXm(localAdd, 2, true); callBimorphicLocalXm(plainArrow, 2, true);
            callBimorphicLocalXm(localAdd, 2, false); callBimorphicLocalXm(plainArrow, 2, false);
            callCtor(1, 2, true); callCtor(1, 2, false); callCtor(1, 2, false); callCtor(1, 2, false);
            callClassCtor(3, 4, true); callClassCtor(3, 4, false); callClassCtor(3, 4, false); callClassCtor(3, 4, false);
            callDynamic(add, 2, 3, true); callDynamic(add, 2, 3, false); callDynamic(add, 2, 3, false); callDynamic(add, 2, 3, false);
            callBoom(1, true); callBoom(1, false); callBoom(1, false); callBoom(1, false);
        ");
        let promoted_callers = drain_all(&mut store, &mut saw_xm_exports);
        assert!(promoted_callers >= 1 && saw_xm_exports, "callers must promote with offscript.xm.* exports");
        assert!(waiting(&store).1 > 0, "mod_a callers must wait on mod_b and mod_c callees: {:?}", waiting(&store));

        // 2. Call while callees are still Tier 0: results must be exact, 0 direct hits.
        let before = hits(&mut store);
        turn(&mut store, "
            print(callMono(3, 4, true));
            print(callUnder(7, true));
            print(callOver(6, true));
            print(callLexArrow(4, true));
            print(callPlainArrow(3, true));
            print(callBimorphicXmXm(plainArrow, 3, true) + ' ' + callBimorphicXmXm(altArrow, 3, true));
            print(callBimorphicLocalXm(localAdd, 3, true) + ' ' + callBimorphicLocalXm(plainArrow, 3, true));
            const p1 = callCtor(5, 6, true); print(p1.x + ',' + p1.y);
            const p2 = callClassCtor(7, 8, true); print(p2.x + ',' + p2.y);
            print(callDynamic(add, 10, 20, true));
            print(callBoom(5, true));
        ");
        assert_eq!(hits(&mut store), before, "callees are still interpreted");

        // 3. Now heat and promote all callees in mod_b, mod_c, and localAdd in mod_a!
        turn(&mut store, "
            for (let i = 0; i < 6; i++) {
                add(1, i); withDefault(i); oneArg(i); lexArrow(i); plainArrow(i);
                mul(2, i); altArrow(i); localAdd(i);
                new Point(i, i); new ClassPoint(i, i); boom(i);
            }
        ");
        let promoted_callees = drain_all(&mut store, &mut saw_xm_exports);
        assert!(promoted_callees >= 2, "mod_b and mod_c must promote");
        assert_eq!(waiting(&store), (0, 0), "all cross-module and local late targets must bind");

        // Warm one call each so existing Tier-0 closures pick up their published native code index.
        turn(&mut store, "
            callMono(1, 1, true); callUnder(1, true); callOver(1, true);
            callLexArrow(1, true); callPlainArrow(1, true);
            callBimorphicXmXm(plainArrow, 1, true); callBimorphicXmXm(altArrow, 1, true);
            callBimorphicLocalXm(localAdd, 1, true); callBimorphicLocalXm(plainArrow, 1, true);
            callCtor(1, 1, true); callClassCtor(1, 1, true);
            callDynamic(add, 1, 1, true); callBoom(1, true);
        ");
        store.gc(None).unwrap();

        // 4. Verify EVERY cross-module call now takes the direct fast path!
        let before_hits = hits(&mut store);
        let before_ctors = construct_hits(&mut store);
        turn(&mut store, "
            print(callMono(30, 40, true));
            print(callUnder(7, true));
            print(callOver(6, true));
            print(callLexArrow(4, true));
            print(callPlainArrow(3, true));
            print(callBimorphicXmXm(plainArrow, 3, true) + ' ' + callBimorphicXmXm(altArrow, 3, true));
            print(callBimorphicLocalXm(localAdd, 3, true) + ' ' + callBimorphicLocalXm(plainArrow, 3, true));
            const q1 = callCtor(9, 10, true); print(q1.x + ',' + q1.y);
            const q2 = callClassCtor(11, 12, true); print(q2.x + ',' + q2.y);
            print(callDynamic(add, 10, 20, true));
            print(callDynamic(mul, 10, 20, true));
            try { callDynamic(42, 1, 2, true); } catch (e) { print(e.constructor.name); }
            try { callBoom(-3, true); } catch (e) {
                print(e.message + ' ' + e.stack.includes('boom') + ' ' + e.stack.includes('callBoom'));
            }
        ");
        let gained_hits = hits(&mut store) - before_hits;
        let gained_ctors = construct_hits(&mut store) - before_ctors;
        // 12 direct calls (mono, under, over, lexArrow, plainArrow, 2x xm-xm, 2x local-xm,
        // function ctor `new Point`, dynamic(add), boom); `new ClassPoint` uses an eager
        // class source descriptor and stays on the general path, and dynamic(mul)/dynamic(42) miss.
        assert_eq!(gained_hits, 12, "all 12 cross-module direct calls must hit (got {gained_hits})");
        assert_eq!(gained_ctors, 1, "cross-module function constructor must hit (got {gained_ctors})");

        let expected_before = "7\n17\n18\nMODB:54\n12\n12 15\n1003 12\n5,6\n7,8\n30\n6\n";
        let expected_after = "70\n17\n18\nMODB:54\n12\n12 15\n1003 12\n9,10\n11,12\n30\n200\nTypeError\nboom:-3 true true\n";
        assert_eq!(String::from_utf8_lossy(&store.data().stdout), format!("{expected_before}{expected_after}"));

        // 5. Verify retiring EITHER caller_base OR target_base cleans up cross-module waiters!
        for retire_caller in [true, false] {
            let mut store = super::super::http::tests::modules(64, SOURCES, false);
            turn(&mut store, "callMono(1, 2, true); callMono(1, 2, false);");
            let mut reqs = take_tier_up_requests(&mut store).unwrap();
            assert_eq!(reqs.len(), 1);
            let req = reqs.pop().unwrap();
            let caller_base = req.request.id_base;
            let compiled = req.compile(store.engine(), crate::units::script_module).unwrap();
            assert!(install_tier_up(&mut store, compiled).unwrap());
            assert_eq!(waiting(&store), (1, 1));
            let target_base = *store.data().offscript().dynamic.as_ref().unwrap()
                .background.as_ref().unwrap().late.xm_by_base.keys().next().unwrap();
            assert_ne!(caller_base, target_base);
            let dead = if retire_caller { caller_base } else { target_base };
            retire_namespaces(&mut store, &[dead].into());
            assert_eq!(waiting(&store), (0, 0), "retiring {} must clear cross-module waiters",
                if retire_caller { "caller" } else { "target" });
        }
    }

    #[cfg(all(feature = "http", feature = "adaptive-codegen"))]
    #[test]
    fn rebind_late_calls_and_xm_exports_preserve_layout_fingerprint() {
        use super::super::tests::turn;
        const SOURCES: &[(&str, &str)] = &[
            ("layout_a.mjs", "
                import { extFn } from 'layout_b.mjs';
                function localFn(x) { return x + 1; }
                function caller(x, go) { return go ? localFn(x) + extFn(x) : 0; }
                globalThis.caller = caller; globalThis.localFn = localFn; globalThis.extFn = extFn;
            "),
            ("layout_b.mjs", "
                export function extFn(x) { return x * 2; }
            "),
        ];
        let mut store = super::super::http::tests::modules(64, SOURCES, false);
        if !store.engine().offscript_supports_block_counters() { return; }
        turn(&mut store, "caller(3, true); caller(3, false);");
        let mut reqs = take_tier_up_requests(&mut store).unwrap();
        assert_eq!(reqs.len(), 1);
        let req = reqs.pop().unwrap();
        // Compile the exact same TierUpRequest twice to verify deterministic Wasm bytes
        // with both rebind_late_calls and offscript.xm.* exports.
        let mut wasm1 = Vec::new();
        let mut wasm2 = Vec::new();
        let _ = req.compile(store.engine(), |engine, wasm, full| {
            wasm1 = wasm.to_vec();
            crate::units::script_module(engine, wasm, full)
        }).unwrap();
        let compiled = req.compile(store.engine(), |engine, wasm, full| {
            wasm2 = wasm.to_vec();
            crate::units::script_module(engine, wasm, full)
        }).unwrap();
        assert_eq!(wasm1, wasm2, "rebind_late_calls and offscript.xm.* must produce identical Wasm across passes");
        // Verify counted -> learned compilation and live replace_unit_code keep bound cells intact!
        let trainer = wasmtime::OffscriptTrainer::new(store.engine()).unwrap();
        let (counted_bytes, _rec) = trainer.precompile(&wasm1, 0).unwrap();
        let counted_module = unsafe { wasmtime::Module::deserialize(store.engine(), &counted_bytes) }.unwrap();
        let counted_compiled = CompiledTierUp {
            publish: None,
            ticket: compiled.ticket,
            unit: compiled.unit.clone(),
            module: counted_module.clone(),
            cached: false,
            whole: None,
        };
        assert!(install_tier_up(&mut store, counted_compiled).unwrap());
        let instance = store.data().offscript().dynamic.as_ref().unwrap().script_instances.last().unwrap().0;
        // Promote localFn and extFn so both late cells bind on `instance`.
        turn(&mut store, "for (let i = 0; i < 4; i++) { localFn(i); extFn(i); }");
        for r in take_tier_up_requests(&mut store).unwrap() {
            let c = r.compile(store.engine(), crate::units::script_module).unwrap();
            assert!(install_tier_up(&mut store, c).unwrap());
        }
        // Run hot calls to populate block counters, then compile learned layout and hot-swap.
        turn(&mut store, "let s = 0; for (let i = 0; i < 100; i++) s += caller(i, true); print(s);");
        let mut builder = wasmtime::CodeBuilder::new(store.engine());
        builder.wasm_binary(&wasm1, None).unwrap();
        builder.offscript_block_layout(&counted_module).unwrap();
        let learned_bytes = builder.compile_module_serialized().unwrap();
        let learned_module = unsafe { wasmtime::Module::deserialize(store.engine(), &learned_bytes) }.unwrap();
        let swapped = unsafe { replace_unit_code(&mut store, instance, &learned_module) }.unwrap();
        assert!(swapped, "learned layout replacement must succeed on unit with rebind_late_calls + offscript.xm.*");
        turn(&mut store, "print(caller(10, true));");
        assert_eq!(String::from_utf8_lossy(&store.data().stdout), "14950\n31\n");
    }
}
