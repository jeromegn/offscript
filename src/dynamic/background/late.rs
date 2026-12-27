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

pub(super) fn enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    // A chain's callees are often promoted after their caller.
    *ENABLED.get_or_init(|| std::env::var("OFFSCRIPT_LATE_CALLS").as_deref() == Ok("1") || crate::spec_inline::chain::enabled())
}

/// Whether `id` still runs in tier 0. An installed function has threshold 0,
/// or no header at all if it was still deferred when it was installed.
pub(super) fn waiting(data: &[u8], directory: usize, base: u32, id: u32) -> bool {
    let Some(index) = base.checked_add(id) else { return false };
    read_u32(data, directory + index as usize * 4).is_ok_and(|record| record != 0
        && read_u32(data, record as usize + 12).is_ok_and(|threshold| threshold != 0))
}

/// The ordinary call targets seen by `ids` (sorted) that are in neither this
/// batch nor an installed one, sorted. An arrow's body must be in the unit to
/// show that it ignores its receiver, so it qualifies only as a possible clone.
pub(super) fn targets(
    data: &[u8], directory: usize, base: u32, program: &crate::lazy::Program,
    ids: &[u32], calls: &crate::call_feedback::Snapshot,
) -> Vec<u32> {
    let mut seen = std::collections::BTreeSet::new();
    for site in calls.values().flatten() {
        let target = site.target;
        // Tagged built-ins and Wasm targets are not function ids.
        if !site.construct && target < 0x8000_0000 && ids.binary_search(&target).is_err()
            && waiting(data, directory, base, target)
            && program.function(target as usize)
                .is_some_and(|f| f.candidate.kind != jawsm::lazy::LazyKind::Arrow || crate::spec_inline::chain::enabled())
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

/// The installed units with unbound cells, by namespace.
#[derive(Default)]
pub(super) struct Callers {
    by_base: std::collections::HashMap<u32, Vec<Caller>>,
    units: usize,
    targets: usize,
    /// Totals for `OFFSCRIPT_TIER_STATS`.
    installed: usize,
    bound: usize,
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

    #[cfg(test)]
    fn counts(&self) -> (usize, usize) { (self.units, self.targets) }
}

/// After an installation in namespace `base` published its functions: bind
/// earlier callers to them, then follow `unit` for the `targets` it still
/// lacks. Its own link already bound those installed since its dispatch.
pub(super) fn installed<T: crate::embedding::Host>(
    store: &mut wasmtime::StoreContextMut<'_, T>, runtime: wasmtime::Instance, memory: wasmtime::Memory,
    directory: usize, base: u32, unit: Option<wasmtime::Instance>, mut targets: Vec<u32>,
) -> Result<()> {
    let (data, host) = memory.data_and_store_mut(&mut *store);
    let callers = &mut host.offscript_mut().dynamic.as_mut().unwrap().background.as_mut().unwrap().late;
    let (instances, found) = callers.take_installed(data, directory, base);
    if let Some(unit) = unit {
        targets.retain(|&id| waiting(data, directory, base, id));
        callers.add(base, unit, targets);
    }
    if instances.is_empty() { return Ok(()); }
    for instance in &instances {
        // The unit is linked, so this only repeats lookups. It runs no
        // JavaScript. As for any link error, the caller discards the realm.
        instance.get_typed_func::<(), ()>(&mut *store, "offscript.dynamic.link")
            .and_then(|link| link.call(&mut *store, ()))
            .map_err(|e| anyhow::anyhow!("bind late calls: {e:#}"))?;
    }
    if tier_stats() {
        // A published body without a plain scalar entry leaves -1.
        let bound = match runtime.get_cached_typed_func::<i32, i32>(&mut *store, export_key!("func/fs_lazy_scalar_code")) {
            Ok(peek) => found.iter().filter(|&&id| peek.call(&mut *store, (base + id) as i32).is_ok_and(|code| code >= 0)).count(),
            Err(_) => 0,
        };
        let callers = &mut store.data_mut().offscript_mut().dynamic.as_mut().unwrap().background.as_mut().unwrap().late;
        callers.installed += found.len();
        callers.bound += bound;
        eprintln!("offscript-late-calls: {}", serde_json::json!({
            "base": base, "units": instances.len(), "installed": found.len(), "bound": bound,
            "total_installed": callers.installed, "total_bound": callers.bound,
            "waiting_units": callers.units, "waiting_targets": callers.targets, "dropped_units": callers.dropped,
        }));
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
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &format!("dynamic::background::late::tests::{test}"), "--ignored", "--nocapture"])
            .env_remove("OFFSCRIPT_LATE_CALLS").env_remove("OFFSCRIPT_CROSS_CALL").env_remove("OFFSCRIPT_CHAIN_OPT")
            .env(option, "1").env("OFFSCRIPT_DIRECT_CALL_STATS", "1")
            .env_remove("OFFSCRIPT_DIRECT_CALLS").env_remove("OFFSCRIPT_TIER_THRESHOLD")
            .output().unwrap();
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
}
