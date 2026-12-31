//! Bounded, lazily started workers and Store-thread safe-point installation.
use super::*;
use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    mpsc,
};

type Native = dyn Fn(&wasmtime::Engine, &[u8], bool) -> Result<wasmtime::Module> + Send + Sync;
type Completion = (TierUpTicket, Result<CompiledTierUp>);

#[derive(Clone)]
struct Destination {
    ticket: TierUpTicket,
    done: mpsc::SyncSender<Completion>,
    ready: Arc<AtomicBool>,
}

impl Destination {
    fn send(&self, result: Result<CompiledTierUp>) {
        // Admission reserves one slot in this Store's channel per ticket.
        if self.done.send((self.ticket, result)).is_ok() {
            self.ready.store(true, Ordering::Release);
        }
    }
}

/// Coalesce concurrent exact module probes, including cold misses. A follower
/// gives the owner its completion slot and drops its source and name pins.
/// Never wait inside Rayon: a native compile can need the same worker for
/// nested parallel work. Overflow simply takes the ordinary compiler path.
struct Flight {
    owner: TierUpTicket,
    engine: wasmtime::Engine,
    /// What the owner links the module to. The record name leaves it out,
    /// since stored code is not linked.
    runtime: Option<wasmtime::OffscriptWeakModule>,
    record: String,
    followers: Vec<Destination>,
}

static FLIGHTS: std::sync::Mutex<Vec<Flight>> = std::sync::Mutex::new(Vec::new());
const MAX_FLIGHTS: usize = 64;
const MAX_FOLLOWERS: usize = 64;
static FLIGHT_FOLLOWERS: AtomicU64 = AtomicU64::new(0);
static GROUP_LOADS: AtomicU64 = AtomicU64::new(0);

#[derive(PartialEq, Eq)]
enum Admission { Independent, Owner, Follower }

fn admit(
    engine: &wasmtime::Engine,
    runtime: Option<wasmtime::OffscriptWeakModule>,
    record: String,
    dest: &Destination,
) -> Admission {
    let mut flights = FLIGHTS.lock().unwrap();
    if let Some(flight) = flights.iter_mut().find(|f| {
        f.record == record
            && wasmtime::Engine::same(&f.engine, engine)
            && match (&f.runtime, &runtime) {
                (None, None) => true,
                (Some(a), Some(b)) => a.ptr_eq(b),
                _ => false,
            }
    }) {
        if flight.followers.len() == MAX_FOLLOWERS { return Admission::Independent; }
        flight.followers.push(dest.clone());
        return Admission::Follower;
    }
    if flights.len() == MAX_FLIGHTS { return Admission::Independent; }
    flights.push(Flight { owner: dest.ticket, engine: engine.clone(), runtime, record, followers: Vec::new() });
    Admission::Owner
}

fn publish(owner: TierUpTicket, result: &Result<CompiledTierUp>) {
    let flight = {
        let mut flights = FLIGHTS.lock().unwrap();
        let at = flights.iter().position(|f| f.owner == owner).unwrap();
        flights.swap_remove(at)
    };
    let delivered = if result.is_ok() { flight.followers.len() as u64 } else { 0 };
    if delivered != 0 {
        let total = FLIGHT_FOLLOWERS.fetch_add(delivered, Ordering::Relaxed) + delivered;
        if tier_stats() {
            let shared = crate::units::tier_up_cache::shared_tier_stats();
            eprintln!(
                "offscript-tier-worker-share: {}",
                serde_json::json!({
                    "kind": "flight",
                    "followers": delivered,
                    "flight_followers": total,
                    "shared_hits": shared.hits,
                    "shared_misses": shared.misses,
                    "shared_entries": shared.entries,
                    "shared_bytes": shared.bytes,
                })
            );
        }
    }
    // No module, Engine or channel is retained after publication. Like a
    // disk hit, another Store's result must pass local dependency validation.
    for dest in flight.followers {
        dest.send(match result {
            Ok(hit) => Ok(CompiledTierUp {
                // The same unit and module, so the same record. The flight's
                // name includes the learning namespace.
                #[cfg(feature = "adaptive-codegen")]
                publish: hit.publish.clone(),
                ticket: dest.ticket,
                unit: hit.unit.clone(),
                module: hit.module.clone(),
                cached: true,
                whole: None,
            }),
            Err(error) => Err(anyhow::anyhow!("{error:#}")),
        });
    }
}

/// Tests run at once and share `FLIGHTS`, so each needs its own serials.
#[cfg(test)]
fn test_destination(serial: u64) -> (Destination, mpsc::Receiver<Completion>) {
    let (done, rx) = mpsc::sync_channel(1);
    (Destination {
        ticket: TierUpTicket { store: u64::MAX, serial },
        done, ready: Arc::new(AtomicBool::new(false)),
    }, rx)
}

#[cfg(test)]
#[test]
fn workers_share_only_verified_flights_of_their_runtime() {
    let engine = crate::units::testing::engine();
    let module = || wasmtime::Module::new(engine, b"\0asm\x01\0\0\0").unwrap();
    let (runtime, other) = (module(), module());
    let destinations: Vec<_> = (11..17).map(test_destination).collect();
    let admit = |at: usize, runtime: Option<&wasmtime::Module>| {
        admit(engine, runtime.map(|m| m.offscript_weak()), "runtime-flight-test".into(), &destinations[at].0)
    };
    // Unlinked code, and code linked to each runtime, travel separately.
    let targets = [None, Some(&runtime), Some(&other)];
    for (at, target) in targets.into_iter().enumerate() {
        assert!(admit(at, target) == Admission::Owner);
    }
    for (at, target) in targets.into_iter().enumerate() {
        assert!(admit(at + 3, target) == Admission::Follower);
    }
    for owner in 0..3 {
        publish(destinations[owner].0.ticket, &Err(anyhow::anyhow!("failed {owner}")));
        let (ticket, result) = destinations[owner + 3].1.try_recv().unwrap();
        assert_eq!(ticket, destinations[owner + 3].0.ticket);
        assert_eq!(result.err().unwrap().to_string(), format!("failed {owner}"));
        for later in owner + 4..6 {
            assert!(!destinations[later].0.ready.load(Ordering::Acquire));
        }
    }
}

#[cfg(test)]
#[test]
fn module_flights_share_only_same_engine_and_release_waiters() {
    let engine = crate::units::testing::engine();
    let other = wasmtime::Engine::default();
    let (owner, _) = test_destination(1);
    let (second, _) = test_destination(2);
    let (peer, rx) = test_destination(3);
    let record = "module-flight-test";
    assert!(admit(engine, None, record.into(), &owner) == Admission::Owner);
    assert!(admit(&other, None, record.into(), &second) == Admission::Owner);
    assert!(admit(engine, None, record.into(), &peer) == Admission::Follower);
    publish(second.ticket, &Err(anyhow::anyhow!("independent failure")));
    assert!(!peer.ready.load(Ordering::Acquire));
    let unit = Arc::new(ScriptUnit {
        cache_ownership: None, position_independent: true, wasm: vec![], data: vec![],
        names: vec![], data_start: 0, table_length: 0, names_digest: [0; 32], dependencies: vec![],
    });
    let module = wasmtime::Module::new(engine, b"\0asm\x01\0\0\0").unwrap();
    publish(owner.ticket, &Ok(CompiledTierUp {
        #[cfg(feature = "adaptive-codegen")]
        publish: None,
        ticket: owner.ticket, unit: unit.clone(), module: module.clone(), cached: false, whole: None,
    }));
    assert!(peer.ready.load(Ordering::Acquire));
    let (ticket, result) = rx.try_recv().unwrap();
    let hit = result.unwrap();
    assert_eq!(ticket, peer.ticket);
    assert_eq!(hit.ticket, peer.ticket);
    assert!(hit.cached && Arc::ptr_eq(&hit.unit, &unit) && wasmtime::Module::same(&hit.module, &module));
    drop(hit);
    assert_eq!(Arc::strong_count(&unit), 1);
    // A compiler failure also removes the flight and completes each ticket.
    assert!(admit(engine, None, record.into(), &owner) == Admission::Owner);
    assert!(admit(engine, None, record.into(), &peer) == Admission::Follower);
    publish(owner.ticket, &Err(anyhow::anyhow!("failed")));
    assert!(rx.try_recv().unwrap().1.is_err());
}

/// B's waiting batch holds a unit that A has just started, and one function
/// more. B splits it, joins A's compile, and compiles only the new function.
/// Two workers warm up on slightly different requests, so each has a function
/// or two that the other has not. The second still compiles the first one's
/// units, before and after consolidation, with the functions that it has not
/// promoted, and then runs those like any other.
#[cfg(all(test, feature = "http"))]
#[test]
fn workers_with_other_hot_functions_share_large_units() {
    use crate::units::tier_up_cache::TEST_STORE;
    type Store = wasmtime::Store<crate::host::Host>;
    if !consolidate_enabled() || !crate::dynamic::tiered_modules() || !crate::units::module_cache::enabled()
        || !crate::units::tier_up_cache::enabled() || Window::get().functions < 24
        || Window::get().bytes < 4096 { return; }
    // f0 to f23 add their number, and `sum` calls some of them.
    let source: String = (0..24).map(|n| format!("export function f{n}(x) {{ return x + {n}; }} globalThis.f{n} = f{n};\n"))
        .chain([(0..24).fold("globalThis.sum = function sum(x) { let s = 0;".to_owned(), |s, n| s + &format!(" if (x > {n}) s += f{n}(x);")) + " return s; };\n"])
        .collect();
    // The module loader outlives this function.
    let sources: &'static [_] = vec![("shared-units.mjs", &*source.leak())].leak();
    let directory = super::tests::cache_directory("node-shared-units");
    let shared = Arc::new(super::BatchPlans::default());
    let launch = || {
        let mut store = super::http::tests::modules_with_threshold(64, sources, true, 20);
        crate::dynamic::configure_node_tiering(&mut store);
        let queue = store.data_mut().embedded.dynamic.as_mut().unwrap().background.as_mut().unwrap();
        queue.plans = Some(shared.clone());
        queue.http_promotions = None;
        store
    };
    let heat = |store: &mut Store, functions: &[usize]| for n in functions {
        super::tests::turn(store, &format!("for (let i = 0; i < 40; i++) if (f{n}(i) !== i + {n}) throw new Error('f{n}');"));
    };
    // Every ticket that leaves now: its functions and whether its code was stored.
    let serve = |store: &mut Store| -> Vec<(Vec<u32>, bool)> {
        let engine = store.engine().clone();
        let mut served = Vec::new();
        for _ in 0..4 {
            for mut request in take_tier_up_requests(store).unwrap() {
                let compiled = crate::units::on_compiler_thread(|| {
                    TEST_STORE.with(|slot| *slot.borrow_mut() = Some((directory.clone(), "esm".into())));
                    request.prepare_worker_cache(&engine).expect("a record to share");
                    let result = request.compile_on_worker(&engine, None, crate::units::script_module);
                    TEST_STORE.with(|slot| *slot.borrow_mut() = None);
                    result
                }).unwrap();
                served.push((request.batches.clone(), compiled.cached));
                assert!(install_tier_up(store, compiled).unwrap());
            }
        }
        served
    };
    let consolidate = |store: &mut Store| {
        let state = store.data_mut().embedded.dynamic.as_mut().unwrap();
        let store_id = state.id;
        let queue = state.background.as_mut().unwrap();
        queue.crossings += CONSOLIDATE_CROSSINGS * 2;
        queue.enqueue_quiet_crossing_consolidations(store_id);
        queue.node_idle_turns = CONSOLIDATE_IDLE_TURNS;
    };
    let check = |store: &mut Store| {
        super::tests::turn(store, "for (let i = 0; i < 24; i++) if (globalThis['f' + i](1) !== i + 1) throw new Error('f' + i); print(sum(24));");
        assert_eq!(std::mem::take(&mut store.data_mut().stdout), format!("{}\n", (0..24).map(|n| n + 24).sum::<usize>()).as_bytes());
    };

    let mut a = launch();
    heat(&mut a, &(0..16).collect::<Vec<_>>());
    let first = serve(&mut a);
    assert_eq!((first.len(), first[0].0.len(), first[0].1), (1, 16, false));
    heat(&mut a, &[16, 17]);
    let second = serve(&mut a);
    assert_eq!((second.len(), second[0].0.len()), (1, 2));
    check(&mut a);

    // B has not promoted f2, but has f20.
    let mut b = launch();
    heat(&mut b, &(0..16).filter(|&n| n != 2).chain([20]).collect::<Vec<_>>());
    let served = serve(&mut b);
    assert_eq!(served.len(), 2);
    assert_eq!(served[0], (first[0].0.clone(), true), "A's unit, with f2");
    assert_eq!((served[1].0.len(), served[1].1), (1, false), "f20 alone");
    check(&mut b);
    heat(&mut b, &[2]);
    assert!(serve(&mut b).is_empty(), "f2 has its code");

    consolidate(&mut a);
    let whole = serve(&mut a);
    assert_eq!((whole.len(), whole[0].0.len(), whole[0].1), (1, 18, false));
    check(&mut a);
    // 16 of B's functions are in A's unit of 18, and f20 is not.
    consolidate(&mut b);
    let follows = serve(&mut b);
    assert_eq!(follows, [(whole[0].0.clone(), true)], "A's unit, with f16 and f17");
    check(&mut b);
    heat(&mut b, &[16, 17]);
    assert!(serve(&mut b).is_empty(), "they have their code");

    // One loose unit is not worth another wave. The second one that comes is
    // combined with it, without the functions that already were.
    consolidate(&mut b);
    assert!(serve(&mut b).is_empty());
    heat(&mut b, &[21]);
    assert_eq!(serve(&mut b).len(), 1);
    consolidate(&mut b);
    let delta = serve(&mut b);
    assert_eq!((delta.len(), delta[0].0.len()), (1, 2), "f20 and f21");
    check(&mut b);
    assert!(b.data().embedded.dynamic.as_ref().unwrap().background.as_ref().unwrap().pending.is_empty());
}

#[cfg(all(test, feature = "http"))]
#[test]
fn live_stores_split_a_waiting_batch_and_share_the_claimed_unit() {
    use crate::units::tier_up_cache::TEST_STORE;
    type Store = wasmtime::Store<crate::host::Host>;
    if !crate::dynamic::tiered_modules() || !crate::units::module_cache::enabled()
        || !crate::units::tier_up_cache::enabled() || Window::get().functions < 4
        || Window::get().bytes < 512 { return; }
    // Flights are process-wide: no other test uses this source.
    const SOURCES: &[(&str, &str)] = &[("live-claim.mjs", "
        export function seed(n) { return n + 1; }
        export function left(n) { return n + 2; }
        export function right(n) { return n + 3; }
        export function fresh(n) { return n + 4; }
        globalThis.seed = seed; globalThis.left = left;
        globalThis.right = right; globalThis.fresh = fresh;
    ")];
    let directory = super::tests::cache_directory("node-live-claim");
    fn queue(store: &Store) -> &Queue {
        store.data().embedded.dynamic.as_ref().unwrap().background.as_ref().unwrap()
    }
    fn on_worker<R: Send>(directory: &std::path::Path, work: impl FnOnce() -> Result<R> + Send) -> R {
        crate::units::on_compiler_thread(|| {
            TEST_STORE.with(|slot| *slot.borrow_mut() = Some((directory.into(), "esm".into())));
            let result = work();
            TEST_STORE.with(|slot| *slot.borrow_mut() = None);
            result
        }).unwrap()
    }
    // The steps of a worker's job in `dispatch_to`, one at a time.
    let prepare = |request: &mut TierUpRequest, engine: &wasmtime::Engine| on_worker(&directory, || {
        let record = request.prepare_worker_cache(engine).expect("a record to share");
        assert!(request.load_group(engine, &record).is_none(), "nothing is stored yet");
        Ok(record)
    });
    let compile = |request: &TierUpRequest, engine: &wasmtime::Engine| on_worker(&directory, ||
        request.compile_on_worker(engine, None, crate::units::script_module));
    let shared = Arc::new(super::BatchPlans::default());
    let launch = |stored: bool| {
        let mut store = super::http::tests::modules(64, SOURCES, true);
        crate::dynamic::configure_node_tiering(&mut store);
        store.data_mut().embedded.dynamic.as_mut().unwrap().background.as_mut().unwrap().plans = Some(shared.clone());
        // Retain the fixture's dispatch barrier, without speculative HTTP expansion.
        store.data_mut().embedded.dynamic.as_mut().unwrap().background.as_mut().unwrap().http_promotions = None;
        super::tests::turn(&mut store, "seed(1); seed(2);");
        let mut seed = take_tier_up_requests(&mut store).unwrap().pop().unwrap();
        let engine = store.engine().clone();
        prepare(&mut seed, &engine);
        let seed = compile(&seed, &engine);
        assert_eq!(seed.cached, stored);
        assert!(install_tier_up(&mut store, seed).unwrap());
        store
    };
    let mut a = launch(false);
    let mut b = launch(true);
    let engine = a.engine().clone();
    assert!(wasmtime::Engine::same(&engine, b.engine()));

    // B's batch opens, and B applies the plan, before A claims anything in it.
    super::tests::turn(&mut b, "left(1); left(2); right(1); right(2); fresh(1); fresh(2);");
    b.data_mut().embedded.dynamic.as_mut().unwrap().background.as_mut().unwrap().apply_late_plans();
    assert_eq!(queue(&b).pending.len(), 1);
    let (base, ticket) = (queue(&b).pending[0].base, queue(&b).pending[0].ticket);
    let waiting = queue(&b).pending[0].batches.clone();
    assert_eq!(waiting.len(), 3);
    let live = |store: &Store| match queue(store).groups[&base].get().unwrap() {
        super::GroupSource::Live(plan) => plan.clone(),
        _ => panic!("expected a shared plan"),
    };
    assert!(Arc::ptr_eq(&live(&a), &live(&b)), "one plan for both Stores");

    // A's worker claims the pair and owns its compile, which has not finished.
    super::tests::turn(&mut a, "left(1); left(2); right(1); right(2);");
    let mut requests = take_tier_up_requests(&mut a).unwrap();
    assert_eq!(requests.len(), 1);
    let mut owner = requests.pop().unwrap();
    assert_eq!(owner.batches, waiting[..2]);
    let version = live(&a).version();
    let record = prepare(&mut owner, &engine);
    assert_eq!(live(&b).version(), version + 1);
    let plan = live(&b).current();
    let claimed = plan.find(waiting[0]).unwrap();
    assert!(claimed.live() && queue(&b).can_fill(base, &plan, claimed), "B can still collect the pair");
    let destination = |ticket| {
        let (done, results) = mpsc::sync_channel(1);
        (Destination { ticket, done, ready: Arc::new(AtomicBool::new(false)) }, results)
    };
    assert!(admit(&engine, None, record.clone(), &destination(owner.ticket()).0) == Admission::Owner);

    // B dispatches now. Every waiting function leaves once, on one of two tickets.
    let mut requests = take_tier_up_requests(&mut b).unwrap();
    assert_eq!(requests.len(), 2);
    let mut fresh = requests.pop().unwrap();
    let mut pair = requests.pop().unwrap();
    assert_eq!((&pair.batches[..], &fresh.batches[..]), waiting.split_at(2));
    assert_eq!(pair.ticket(), ticket);
    assert_ne!(fresh.ticket(), ticket);
    assert_eq!(queue(&b).pending.len(), 2);
    assert!(queue(&b).pending.iter().all(|p| p.dispatched));
    assert!(!queue(&b).can_fill(base, &plan, claimed), "do not wait for members that already left");

    assert!(prepare(&mut pair, &engine) == record, "the same unit");
    let (peer, results) = destination(pair.ticket());
    assert!(admit(&engine, None, record.clone(), &peer) == Admission::Follower);
    drop(pair);
    // The new function does not wait for A.
    assert!(prepare(&mut fresh, &engine) != record);
    let compiled = compile(&fresh, &engine);
    assert!(!compiled.cached && install_tier_up(&mut b, compiled).unwrap());
    drop(fresh);
    assert!(results.try_recv().is_err(), "A is still compiling");

    let compiled = compile(&owner, &engine);
    assert!(!compiled.cached);
    let module = compiled.module.clone();
    let result = Ok(compiled);
    publish(owner.ticket(), &result);
    drop(owner);
    assert!(install_tier_up(&mut a, result.unwrap()).unwrap());
    let (received, result) = results.try_recv().unwrap();
    let shared = result.unwrap();
    assert_eq!((received, shared.ticket()), (ticket, ticket));
    assert!(shared.cached && wasmtime::Module::same(&shared.module, &module), "one compile serves both");
    assert!(install_tier_up(&mut b, shared).unwrap());
    assert!(results.try_recv().is_err(), "delivered once");

    super::tests::turn(&mut a, "print([seed, left, right].map(f => f(1)).join());");
    super::tests::turn(&mut b, "print([seed, left, right, fresh].map(f => f(1)).join());");
    assert_eq!(a.data().stdout, b"2,3,4\n");
    assert_eq!(b.data().stdout, b"2,3,4,5\n");
    assert!(queue(&a).pending.is_empty() && queue(&b).pending.is_empty(), "no ticket is left");
    assert!(FLIGHTS.lock().unwrap().iter().all(|flight| flight.record != record));
    // Only the Stores keep their plan.
    let plan = Arc::downgrade(&live(&a));
    drop(a);
    assert!(plan.upgrade().is_some());
    drop(b);
    assert!(plan.upgrade().is_none());
    let _ = std::fs::remove_dir_all(directory);
}

/// When Worker 0 finishes compiling and publishing an uncounted tier-up unit
/// before Worker 1 dispatches the same record (so Worker 1 misses `FLIGHTS`),
/// Worker 1 still reuses Worker 0's exact mapped `wasmtime::Module` via
/// `tier_up_cache`'s process-wide `SharedTierModules` without re-mapping.
#[cfg(all(test, feature = "http", unix))]
#[test]
fn sequential_worker_loads_share_cached_native_module() {
    use crate::units::tier_up_cache::TEST_STORE;
    if !crate::dynamic::tiered_modules()
        || !crate::units::module_cache::enabled()
        || !crate::units::tier_up_cache::enabled()
    {
        return;
    }
    const SOURCES: &[(&str, &str)] = &[(
        "seq-share.mjs",
        "export function compute(x) { return (x * 3) + 1; } globalThis.compute = compute;",
    )];
    let directory = super::tests::cache_directory("node-seq-share");
    let on_worker = |work: Box<dyn FnOnce() -> Result<CompiledTierUp> + Send>| {
        crate::units::on_compiler_thread(|| {
            TEST_STORE.with(|slot| *slot.borrow_mut() = Some((directory.clone(), "esm".into())));
            let result = work();
            TEST_STORE.with(|slot| *slot.borrow_mut() = None);
            result
        })
        .unwrap()
    };
    let launch = || {
        let mut store = super::http::tests::modules(64, SOURCES, true);
        crate::dynamic::configure_node_tiering(&mut store);
        store
            .data_mut()
            .embedded
            .dynamic
            .as_mut()
            .unwrap()
            .background
            .as_mut()
            .unwrap()
            .http_promotions = None;
        super::tests::turn(&mut store, "compute(1); compute(2);");
        let mut req = take_tier_up_requests(&mut store).unwrap().pop().unwrap();
        // Force non-counted publication (same steady-state path as learned-layout / ordinary tier-up).
        #[cfg(feature = "adaptive-codegen")]
        {
            req.learn = false;
        }
        (store, req)
    };
    let (mut a, mut req_a) = launch();
    let (mut b, mut req_b) = launch();
    let engine = a.engine().clone();
    assert!(wasmtime::Engine::same(&engine, b.engine()));

    let hits_before = crate::units::tier_up_cache::shared_tier_stats().hits;
    let engine_a = engine.clone();
    let compiled_a = on_worker(Box::new(move || {
        let _ = req_a.prepare_worker_cache(&engine_a);
        req_a.compile_on_worker(&engine_a, None, crate::units::script_module)
    }));
    assert!(!compiled_a.cached);
    let mod_a = compiled_a.module.clone();
    assert!(mod_a.offscript_block_counters().is_none());
    assert!(install_tier_up(&mut a, compiled_a).unwrap());

    // Worker B arrives after Worker A's flight has already finished.
    let engine_b = engine.clone();
    let compiled_b = on_worker(Box::new(move || {
        let _ = req_b.prepare_worker_cache(&engine_b);
        req_b.compile_on_worker(&engine_b, None, crate::units::script_module)
    }));
    assert!(compiled_b.cached);
    assert!(
        wasmtime::Module::same(&compiled_b.module, &mod_a),
        "sequential worker must reuse Worker A's exact mapped wasmtime::Module"
    );
    assert!(crate::units::tier_up_cache::shared_tier_stats().hits > hits_before);
    assert!(install_tier_up(&mut b, compiled_b).unwrap());

    super::tests::turn(&mut a, "print(compute(10));");
    super::tests::turn(&mut b, "print(compute(10));");
    assert_eq!(a.data().stdout, b"31\n");
    assert_eq!(b.data().stdout, b"31\n");
    let _ = crate::units::tier_up_cache::trim(&engine);
    let _ = std::fs::remove_dir_all(directory);
}

pub(super) struct Workers {
    engine: wasmtime::Engine,
    native: Arc<Native>,
    threads: usize,
    deterministic: bool,
    pool: Option<Pool>,
    pub(super) reclaim: Option<fn() -> bool>,
    #[cfg(feature = "http")]
    pub(super) http_heat: Option<(u64, Box<[u32]>)>,
    // Linking may partially modify the live realm before a trap. Unlike
    // compilation failures, installation errors require discarding it.
    install_failed: bool,
}

/// Idle tier-up threads each retain a runtime view, name tables and a used
/// stack. End them after a quiet period; the next hot batch starts new ones.
const POOL_IDLE: std::time::Duration = std::time::Duration::from_secs(10);

/// How often to look after the units that have arrived meanwhile.
const TEND: std::time::Duration = std::time::Duration::from_secs(2);

/// The worker threads. Completions live in `Pool`, so expiry loses none.
struct Compiler {
    threads: usize,
    idle: std::time::Duration,
    #[cfg(target_os = "linux")]
    cpus: Vec<usize>,
    /// Called now and then while units arrive and once after the last ones, on
    /// the thread that watches for idleness.
    tend: Box<dyn Fn() + Send + Sync>,
    state: std::sync::Mutex<CompilerState>,
}

struct CompilerState {
    /// Dropping the sender ends the thread that watches for idleness.
    running: Option<(rayon::ThreadPool, mpsc::Sender<()>)>,
    leases: usize,
    used: std::time::Instant,
}

/// Keeps the threads alive: held while dispatching and by each queued job.
/// Weak, so that a running job does not extend the pool's own lifetime.
struct Lease(std::sync::Weak<Compiler>);

impl Drop for Lease {
    fn drop(&mut self) {
        let Some(compiler) = self.0.upgrade() else { return };
        let mut state = compiler.state();
        state.leases -= 1;
        state.used = std::time::Instant::now();
    }
}

impl Compiler {
    fn new(
        threads: usize,
        idle: std::time::Duration,
        tend: impl Fn() + Send + Sync + 'static,
    ) -> Result<Arc<Self>> {
        Ok(Arc::new(Self {
            threads,
            idle,
            tend: Box::new(tend),
            #[cfg(target_os = "linux")]
            cpus: worker_cpus()?,
            state: std::sync::Mutex::new(CompilerState {
                running: None, leases: 0, used: std::time::Instant::now(),
            }),
        }))
    }

    fn state(&self) -> std::sync::MutexGuard<'_, CompilerState> {
        self.state.lock().unwrap_or_else(|error| error.into_inner())
    }

    /// Lease running threads, or `None` if they have expired.
    fn running(self: &Arc<Self>) -> Option<Lease> {
        let mut state = self.state();
        state.running.as_ref()?;
        state.leases += 1;
        Some(Lease(Arc::downgrade(self)))
    }

    /// Lease the threads, starting them if necessary.
    fn start(self: &Arc<Self>) -> Result<Lease> {
        let mut state = self.state();
        if state.running.is_none() {
            // The threads inherit this mask, and a guest may be pinned.
            state.running = Some(crate::affinity::unpinned(|| self.launch())?);
        }
        state.leases += 1;
        Ok(Lease(Arc::downgrade(self)))
    }

    fn spawn(self: &Arc<Self>, _held: &Lease, job: impl FnOnce() + Send + 'static) {
        let mut state = self.state();
        state.leases += 1;
        let lease = Lease(Arc::downgrade(self));
        let (threads, _) = state.running.as_ref().expect("leased compiler threads");
        threads.spawn(move || {
            let _lease = lease;
            job();
        });
    }

    fn launch(self: &Arc<Self>) -> Result<(rayon::ThreadPool, mpsc::Sender<()>)> {
        #[cfg(target_os = "linux")]
        let cpus = self.cpus.clone();
        // Native Wasmtime compilation uses the current Rayon registry. Keep
        // frontend and native jobs in this one bounded pool, rather than using
        // the process-global pool (which can inherit the guest's affinity).
        let threads = rayon::ThreadPoolBuilder::new()
            .num_threads(self.threads)
            .thread_name(|index| format!("offscript-tier-{index}"))
            .stack_size(16 * 1024 * 1024)
            .start_handler(move |index| {
                #[cfg(target_os = "linux")]
                if let Some(&cpu) = cpus.get(index % cpus.len().max(1)) {
                    // Only this worker changes affinity; the guest retains it.
                    unsafe {
                        let mut set: libc::cpu_set_t = std::mem::zeroed();
                        libc::CPU_SET(cpu, &mut set);
                        if libc::sched_setaffinity(0, std::mem::size_of_val(&set), &set) != 0
                            && crate::lazy::stats()
                        {
                            eprintln!(
                                "offscript-tier-up: worker affinity: {}",
                                std::io::Error::last_os_error()
                            );
                        }
                    }
                }
                crate::target::enter_compiler_thread();
            })
            .build()?;
        let (alive, ended) = mpsc::channel();
        let compiler = Arc::downgrade(self);
        let idle = self.idle;
        // A few wakes while threads exist, and none after. If this thread
        // cannot start, the workers simply stay.
        let _ = std::thread::Builder::new()
            .name("offscript-tier-idle".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                let interval = TEND.min(idle);
                let mut tended = None;
                while ended.recv_timeout(interval) == Err(mpsc::RecvTimeoutError::Timeout) {
                    let Some(compiler) = compiler.upgrade() else { return };
                    let mut state = compiler.state();
                    let used = state.used;
                    let quiet = used.elapsed();
                    if tended != Some(used) {
                        // The guest may still have to load the last units.
                        if state.leases == 0 && quiet >= interval { tended = Some(used); }
                        drop(state);
                        (compiler.tend)();
                        continue;
                    }
                    if state.leases == 0 && quiet >= idle {
                        let expired = state.running.take();
                        drop(state);
                        drop(expired);
                        #[cfg(all(target_os = "linux", not(offscript_compact)))]
                        crate::runtime_cache::watch::release();
                        #[cfg(feature = "adaptive-codegen")]
                        super::learn::expire(idle);
                        if tier_stats() {
                            let shared = crate::units::tier_up_cache::shared_tier_stats();
                            let followers = FLIGHT_FOLLOWERS.load(Ordering::Relaxed);
                            let groups = GROUP_LOADS.load(Ordering::Relaxed);
                            let post = crate::units::module_cache::post_startup_stats();
                            if shared.hits + shared.misses + followers + groups + post.hits + post.misses != 0 {
                                eprintln!(
                                    "offscript-tier-worker-share: {}",
                                    serde_json::json!({
                                        "kind": "idle_summary",
                                        "flight_followers": followers,
                                        "group_loads": groups,
                                        "shared_hits": shared.hits,
                                        "shared_misses": shared.misses,
                                        "shared_entries": shared.entries,
                                        "shared_bytes": shared.bytes,
                                        "post_startup_hits": post.hits,
                                        "post_startup_misses": post.misses,
                                        "post_startup_entries": post.entries,
                                        "post_startup_bytes": post.bytes,
                                    })
                                );
                            }
                        }
                        return;
                    }
                }
            });
        Ok((threads, alive))
    }
}

struct Pool {
    compiler: Arc<Compiler>,
    done: mpsc::SyncSender<Completion>,
    results: mpsc::Receiver<Completion>,
    ready: Arc<AtomicBool>,
    outstanding: usize,
}

/// Enable managed mid-turn tier-up after `enable_dynamic`. No worker, channel
/// or compiler is created until the first hot interpreted request. `threads`
/// is 1..=32. The batch limit also bounds source/name pins and completed jobs.
/// `native` must compile for the supplied Engine and full optimization tier.
/// Deterministic mode waits for outstanding jobs at the next host safe point;
/// use one worker for a reproducible installation order in tests.
pub fn enable_background_tier_up_workers<T: crate::embedding::Host>(
    store: &mut wasmtime::Store<T>,
    limit: usize,
    threads: usize,
    deterministic: bool,
    native: impl Fn(&wasmtime::Engine, &[u8], bool) -> Result<wasmtime::Module> + Send + Sync + 'static,
) -> Result<()> {
    ensure!(
        (1..=32).contains(&threads),
        "tier-up threads must be 1..=32"
    );
    enable_background_tier_up(store, limit)?;
    let state = store.data().offscript().dynamic.as_ref().unwrap();
    if !state.options.optimize_function_tables {
        // Unindexed slots contain realm-owning Function objects. Keep their
        // existing synchronous path instead of sharing roots across realms.
        let runtime = state.runtime;
        set_global_i32(store, runtime, RuntimeGlobal::Tier0Background, 0)?;
    }
    let threads = if deterministic { 1 } else { threads.min(limit) };
    let engine = store.engine().clone();
    store.data_mut().offscript_mut().dynamic.as_mut().unwrap().background.as_mut().unwrap().deterministic = deterministic;
    store
        .data_mut()
        .offscript_mut()
        .dynamic
        .as_mut()
        .unwrap()
        .background
        .as_mut()
        .unwrap()
        .workers = Some(Box::new(Workers {
        engine,
        native: Arc::new(native),
        threads,
        deterministic,
        pool: None,
        reclaim: None,
        #[cfg(feature = "http")]
        http_heat: None,
        install_failed: false,
    }));
    Ok(())
}

pub(crate) fn enable_from_env<T: crate::embedding::Host>(
    store: &mut wasmtime::Store<T>,
    reclaim: Option<fn() -> bool>,
) -> Result<()> {
    if store
        .data()
        .offscript()
        .dynamic
        .as_ref()
        .is_some_and(|s| s.background.is_some())
    {
        if let Some(reclaim) = reclaim {
            if let Some(workers) = store.data_mut().offscript_mut().dynamic.as_mut()
                .and_then(|s| s.background.as_mut()).and_then(|q| q.workers.as_mut()) {
                workers.reclaim = Some(reclaim);
            }
        }
        return Ok(());
    }
    let deterministic = std::env::var("OFFSCRIPT_TIER_DETERMINISTIC").as_deref() == Ok("1");
    let threads = if deterministic {
        1
    } else {
        std::env::var("OFFSCRIPT_TIER_THREADS")
            .ok()
            .and_then(|n| n.parse::<usize>().ok())
            .filter(|&n| n != 0)
            .unwrap_or_else(|| crate::parallel::compiler_threads().min(2))
            .min(32)
    };
    enable_background_tier_up_workers(
        store,
        64,
        threads,
        deterministic,
        crate::units::script_module,
    )?;
    store.data_mut().offscript_mut().dynamic.as_mut().unwrap()
        .background.as_mut().unwrap().workers.as_mut().unwrap().reclaim = reclaim;
    Ok(())
}

impl Workers {
    /// Use only the existing pool. The per-queue budget includes retired
    /// namespaces, and abandoned lookups pin neither the program nor a Store.
    pub(super) fn prefetch_groups(
        &self, plans: Option<&Arc<super::BatchPlans>>, variant: crate::units::Variant, options: crate::JavascriptOptions,
        program: &Arc<crate::lazy::Program>, base: u32, names_end: u32,
    ) -> Option<super::ModuleGroups> {
        let pool = self.pool.as_ref()?;
        let lease = pool.compiler.running()?;
        let groups = super::GroupSlot::new(plans);
        let slot = Arc::downgrade(&groups);
        let program = Arc::downgrade(program);
        let engine = self.engine.clone();
        pool.compiler.spawn(&lease, move || {
            let (Some(slot), Some(program)) = (slot.upgrade(), program.upgrade()) else { return };
            slot.value.get_or_init(|| {
                crate::units::tier_up_cache::Identity::new(&engine, variant, options, &program, base, Some(names_end))
                    .map(|mut cache| {
                        // Only linked Node modules prefetch: the namespace that
                        // their requests use (`TierUpRequest::learn`).
                        if cfg!(feature = "adaptive-codegen") && engine.offscript_supports_block_counters() {
                            cache.bind_learning();
                        }
                        cache.live_groups(program.batches(), slot.shared.as_deref())
                    })
                    .unwrap_or_default()
            });
        });
        Some(groups)
    }

    #[cfg(test)]
    pub(super) fn started(&self) -> bool { self.pool.is_some() }

    fn start(&mut self) -> Result<Lease> {
        if let Some(pool) = &self.pool { return pool.compiler.start(); }
        let engine = self.engine.clone();
        let compiler = Compiler::new(self.threads, POOL_IDLE, move || {
            super::back_units_with_huge_pages(&engine);
        })?;
        let lease = compiler.start()?;
        let (done, results) = mpsc::sync_channel(self.threads);
        let ready = Arc::new(AtomicBool::new(false));
        self.pool = Some(Pool { compiler, done, results, ready, outstanding: 0 });
        Ok(lease)
    }
}

#[cfg(test)]
#[test]
fn idle_tier_threads_expire_and_restart() {
    use std::time::{Duration, Instant};
    let (tend, tended) = mpsc::channel();
    let compiler =
        Compiler::new(1, Duration::from_millis(20), move || tend.send(()).unwrap()).unwrap();
    assert!(compiler.running().is_none());
    for _ in 0..2 {
        let lease = compiler.start().unwrap();
        // A lease outlasts the idle period, and so does a running job.
        std::thread::sleep(Duration::from_millis(80));
        let (done, finished) = mpsc::channel();
        compiler.spawn(&lease, move || {
            std::thread::sleep(Duration::from_millis(80));
            done.send(()).unwrap();
        });
        drop(lease);
        finished.recv_timeout(Duration::from_secs(10)).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while compiler.state().running.is_some() {
            assert!(Instant::now() < deadline, "idle tier-up threads did not expire");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(compiler.running().is_none());
        assert_ne!(tended.try_iter().count(), 0);
    }
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn tier_threads_of_a_pinned_guest_keep_every_allowed_cpu() {
    if std::env::var_os("OFFSCRIPT_TIER_CPUS").is_some() { return; }
    use crate::affinity::tests::{allowed, on_pinned_thread};
    on_pinned_thread(|before| {
        let own = allowed();
        let compiler = Compiler::new(1, std::time::Duration::from_secs(10), || {}).unwrap();
        let lease = compiler.start().unwrap();
        let (done, mask) = mpsc::channel();
        compiler.spawn(&lease, move || done.send(allowed()).unwrap());
        assert_eq!(mask.recv().unwrap(), before);
        assert_eq!(allowed(), own);
    });
}

#[cfg(target_os = "linux")]
fn worker_cpus() -> Result<Vec<usize>> {
    let Some(value) = std::env::var_os("OFFSCRIPT_TIER_CPUS") else {
        return Ok(Vec::new());
    };
    let mut cpus = Vec::new();
    for item in value.to_string_lossy().split(',') {
        let (first, last) = item.split_once('-').unwrap_or((item, item));
        let first: usize = first.parse().context("OFFSCRIPT_TIER_CPUS CPU list")?;
        let last: usize = last.parse().context("OFFSCRIPT_TIER_CPUS CPU list")?;
        ensure!(
            first <= last && last < libc::CPU_SETSIZE as usize,
            "OFFSCRIPT_TIER_CPUS CPU range"
        );
        cpus.extend(first..=last);
    }
    Ok(cpus)
}

fn take_workers<T: crate::embedding::Host>(
    store: &mut impl wasmtime::AsContextMut<Data = T>,
) -> Option<Box<Workers>> {
    store
        .as_context_mut()
        .data_mut()
        .offscript_mut()
        .dynamic
        .as_mut()?
        .background
        .as_mut()?
        .workers
        .take()
}

fn put_workers<T: crate::embedding::Host>(
    store: &mut impl wasmtime::AsContextMut<Data = T>,
    workers: Box<Workers>,
) {
    store
        .as_context_mut()
        .data_mut()
        .offscript_mut()
        .dynamic
        .as_mut()
        .unwrap()
        .background
        .as_mut()
        .unwrap()
        .workers = Some(workers);
}

pub(super) fn dispatch<T: crate::embedding::Host>(
    store: &mut impl wasmtime::AsContextMut<Data = T>,
) -> Result<()> {
    let Some(mut workers) = take_workers(store) else {
        return Ok(());
    };
    let result = dispatch_to(store, &mut workers, false);
    put_workers(store, workers);
    result
}

fn dispatch_to<T: crate::embedding::Host>(
    store: &mut impl wasmtime::AsContextMut<Data = T>,
    workers: &mut Workers,
    finish: bool,
) -> Result<()> {
    // While sampling the first HTTP request, leave demand work open so
    // the boundary can group active siblings with the functions already hot.
    // Explicit drains must always be able to make progress.
    #[cfg(feature = "http")]
    if !finish && workers.http_heat.is_some() {
        return Ok(());
    }
    if workers
        .pool
        .as_ref()
        .is_some_and(|pool| pool.outstanding >= workers.threads)
    {
        return Ok(());
    }
    // Do not snapshot canonical names or start threads when there is no work.
    if !store
        .as_context()
        .data()
        .offscript()
        .dynamic
        .as_ref()
        .unwrap()
        .background
        .as_ref()
        .unwrap()
        .pending
        .iter()
        .any(super::dispatchable(store.as_context().data().offscript().dynamic.as_ref().unwrap().background.as_ref().unwrap(), finish))
    {
        return Ok(());
    }
    let restarting = workers.pool.is_some();
    let lease = match workers.start() {
        Ok(lease) => lease,
        // Interpreted code keeps working; a later crossing tries again.
        Err(_) if restarting => return Ok(()),
        Err(error) => return Err(error),
    };
    let pool = workers.pool.as_mut().unwrap();
    // Snapshot only available slots; leave other namespaces coalescible.
    for mut request in take_requests(store, workers.threads - pool.outstanding, finish)? {
        let dest = Destination { ticket: request.ticket(), done: pool.done.clone(), ready: pool.ready.clone() };
        let engine = workers.engine.clone();
        let native = workers.native.clone();
        // The CLI's preparation reserve belongs to another thread. Release
        // it once the first native view has reused what it needs, just as the
        // synchronous path does. Embedders choose their own allocator policy.
        let reclaim = workers.reclaim.take();
        pool.outstanding += 1;
        // At most `threads` jobs can be queued/running/completed. Rayon's own
        // queue cannot accumulate requests beyond this admission bound.
        pool.compiler.spawn(&lease, move || {
            let mut admission = Admission::Independent;
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                if let Some(record) = request.prepare_worker_cache(&engine) {
                    // Its facts were checked for this Store alone: it joins no
                    // flight, and no other Store receives it.
                    if let Some(hit) = request.load_group(&engine, &record) {
                        let groups = GROUP_LOADS.fetch_add(1, Ordering::Relaxed) + 1;
                        if tier_stats() {
                            let shared = crate::units::tier_up_cache::shared_tier_stats();
                            eprintln!(
                                "offscript-tier-worker-share: {}",
                                serde_json::json!({
                                    "kind": "group",
                                    "group_loads": groups,
                                    "shared_hits": shared.hits,
                                    "shared_misses": shared.misses,
                                    "shared_entries": shared.entries,
                                    "shared_bytes": shared.bytes,
                                })
                            );
                        }
                        return Some(Ok(hit));
                    }
                    let runtime = request.cache.as_ref()
                        .and_then(|cache| cache.link_runtime.as_ref())
                        .map(|runtime| runtime.offscript_weak());
                    admission = admit(&engine, runtime, record, &dest);
                    if admission == Admission::Follower { return None; }
                }
                Some(request.compile_on_worker(&engine, reclaim, |engine, wasm, full| native(engine, wasm, full)))
            }))
            .unwrap_or_else(|_| Some(Err(anyhow::anyhow!("tier-up worker panicked"))));
            drop(request);
            let Some(result) = result else { return };
            if admission == Admission::Owner { publish(dest.ticket, &result); }
            dest.send(result);
        });
    }
    Ok(())
}

/// At the end of a program: wait up to `bound` for compiles already running
/// on the workers, so that each one finishes and is stored in the tier-up
/// cache (the worker stores a batch before reporting it), then discard the
/// results without installing them or starting more. A compile that starts
/// late in a short run otherwise never finishes before the process exits,
/// is never stored, and starts again, and is lost again, in every run.
/// Returns how many finished.
///
/// A discarded batch leaves the queue, so it releases its program and its
/// share of the batch limit; its functions stay at their polling threshold and
/// may request again (loading the stored batch) if the Store keeps running.
/// A failed compile is cancelled, as when polling. Compiles still running at
/// the deadline stay outstanding and install at a later poll as usual.
pub fn settle_tier_up_compiles<T: crate::embedding::Host>(
    store: &mut impl wasmtime::AsContextMut<Data = T>,
    bound: std::time::Duration,
) -> usize {
    let Some(mut workers) = take_workers(store) else { return 0 };
    let deadline = std::time::Instant::now() + bound;
    let mut settled = 0;
    if let Some(pool) = &mut workers.pool {
        while pool.outstanding != 0 {
            let Some(left) = deadline.checked_duration_since(std::time::Instant::now()) else { break };
            match pool.results.recv_timeout(left) {
                Ok((ticket, result)) => {
                    pool.outstanding -= 1;
                    settled += 1;
                    if result.is_ok() { release_tier_up(store, ticket); } else { cancel_tier_up(store, ticket); }
                }
                Err(_) => break,
            }
        }
    }
    put_workers(store, workers);
    settled
}

/// Install ready managed results at a host crossing or between guest turns.
/// The idle fast path is one atomic load; it allocates nothing and never locks
/// the completion queue. Manual background queues are unaffected.
pub fn poll_tier_up<T: crate::embedding::Host>(
    store: &mut impl wasmtime::AsContextMut<Data = T>,
) -> Result<usize> {
    poll(store, Poll::Entry)
}

/// Node listeners own no HTTP speculation state. Pick up completed demand
/// compiles at request boundaries, including when a function stops crossing
/// the guest heat threshold. Leave incomplete batches open for one more
/// request so neighboring sites can join them. Previously grouped siblings
/// may use a longer, bounded window. Never wait or open a pool
/// merely because a request finished.
#[cfg(feature = "http")]
pub(crate) fn poll_node_tier_up<T: crate::embedding::Host>(
    store: &mut wasmtime::Store<T>,
) -> Result<usize> {
    #[cfg(feature = "adaptive-codegen")]
    super::learn::tick(store);
    let Some(queue) = store.data_mut().offscript_mut().dynamic.as_mut()
        .and_then(|state| state.background.as_mut()) else { return Ok(0) };
    if !queue.node_demand { return Ok(0); }
    let Some(workers) = &queue.workers else { return Ok(0) };
    ensure!(!workers.install_failed, "tier-up installation failed on this worker");
    if queue.pending.is_empty() { return Ok(0); }
    let pool = workers.pool.as_ref();
    let ready = pool.is_some_and(|p| p.ready.load(Ordering::Acquire));
    queue.node_idle_turns = queue.node_idle_turns.saturating_add(1);
    queue.node_turns = queue.node_turns.wrapping_add(1);
    let flush = queue.node_idle_turns >= 2
        && (ready || pool.is_none_or(|p| p.outstanding < workers.threads))
        && queue.pending.iter().any(super::dispatchable(queue, false));
    if ready { return poll(store, Poll::Entry); }
    if flush { dispatch(store)?; }
    Ok(0)
}

#[cfg(feature = "http")]
pub(crate) fn http_install_failed<T: crate::embedding::Host>(store: &wasmtime::Store<T>) -> bool {
    store.data().offscript().dynamic.as_ref()
        .and_then(|state| state.background.as_ref())
        .and_then(|queue| queue.workers.as_ref())
        .is_some_and(|workers| workers.install_failed)
}

/// HTTP boundaries close open batches immediately but never wait for a worker.
/// The warm path does not touch guest memory, allocate or start a timer.
#[cfg(feature = "http")]
pub(crate) fn promote_http_program<T: crate::embedding::Host>(
    store: &mut wasmtime::Store<T>,
) -> Result<usize> {
    #[cfg(feature = "adaptive-codegen")]
    super::learn::tick(store);
    let Some(state) = store.data().offscript().dynamic.as_ref() else { return Ok(0) };
    if !state.options.optimize_function_tables { return Ok(0); }
    let Some(queue) = &state.background else { return Ok(0) };
    let Some(workers) = &queue.workers else { return Ok(0) };
    ensure!(!workers.install_failed, "tier-up installation failed on this worker");
    if !queue.http_seeded {
        super::http::enqueue_program(store)?;
    } else if queue.pending.is_empty()
        && workers.pool.as_ref().is_none_or(|pool| pool.outstanding == 0)
    {
        return Ok(0);
    }
    poll(store, Poll::Http)
}

/// Finish pending managed work at the end of a turn. Waits for worker compiles,
/// installs results, and dispatches remaining coalesced batches until drained.
pub fn finish_tier_up<T: crate::embedding::Host>(
    store: &mut impl wasmtime::AsContextMut<Data = T>,
) -> Result<usize> {
    poll(store, Poll::Finish)
}

#[derive(Clone, Copy, PartialEq)]
enum Poll {
    Entry,
    #[cfg(feature = "http")]
    Http,
    Finish,
}

fn poll<T: crate::embedding::Host>(
    store: &mut impl wasmtime::AsContextMut<Data = T>,
    mode: Poll,
) -> Result<usize> {
    let finish = mode == Poll::Finish;
    let flush = mode != Poll::Entry;
    let Some(mut workers) = take_workers(store) else {
        return Ok(0);
    };
    let result = (|| {
        let mut installed = 0;
        loop {
            if let Some(pool) = &mut workers.pool {
                let wait = finish || (mode == Poll::Entry && workers.deterministic);
                if !wait && !pool.ready.load(Ordering::Acquire) {
                    if flush { dispatch_to(store, &mut workers, true)?; }
                    break;
                }
                // Clear before draining: a concurrent producer can only leave
                // a harmless spurious true flag, never a lost notification.
                pool.ready.store(false, Ordering::Release);
                let before = installed;
                while pool.outstanding != 0 {
                    let completion = if wait {
                        pool.results.recv().ok()
                    } else {
                        pool.results.try_recv().ok()
                    };
                    let Some((ticket, result)) = completion else {
                        ensure!(!wait, "tier-up workers disconnected");
                        break;
                    };
                    pool.outstanding -= 1;
                    match result {
                        Ok(compiled) => {
                            let result = install_unsettled(store, compiled);
                            if result.is_err() { workers.install_failed = true; }
                            installed += usize::from(result?);
                        }
                        Err(error) => {
                            // One unsupported cold sibling must not permanently
                            // suppress later heat-based promotion of the rest.
                            let speculative = store.as_context().data().offscript().dynamic.as_ref()
                                .and_then(|s| s.background.as_ref())
                                .is_some_and(|q| q.pending.iter().any(|p| p.ticket == ticket && p.origin != Origin::Demand));
                            if speculative { release_tier_up(store, ticket); }
                            else { cancel_tier_up(store, ticket); }
                            if crate::lazy::stats() || tier_stats() {
                                eprintln!("offscript-tier-up: {error:#}");
                            }
                        }
                    }
                }
                if installed != before {
                    let settled = settle_installs(&mut store.as_context_mut());
                    if settled.is_err() { workers.install_failed = true; }
                    settled?;
                }
            }
            dispatch_to(store, &mut workers, flush)?;
            if !finish
                || workers
                    .pool
                    .as_ref()
                    .is_none_or(|pool| pool.outstanding == 0)
            {
                break;
            }
        }
        Ok(installed)
    })();
    put_workers(store, workers);
    result
}

#[cfg(feature = "adaptive-codegen")]
impl Workers {
    pub(super) fn promoting(&self) -> bool {
        self.pool.as_ref().is_some_and(|pool| pool.outstanding > 0)
    }

    /// The caller admits only quick replays during promotion. Take the job
    /// after acquiring a lease so a failed start never loses a measurement.
    pub(super) fn layout_job<F: FnOnce() + Send + 'static>(&mut self, take: impl FnOnce() -> F) {
        let Ok(lease) = self.start() else { return };
        self.pool.as_ref().unwrap().compiler.spawn(&lease, take());
    }
}
