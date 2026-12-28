//! Learn block layouts while a server runs. A hot unit first runs code
//! that counts its blocks. Between requests, a tier worker compiles the same
//! Wasm again in the order the counts suggest, and the Store swaps it in.
//!
//! Bounds:
//! - A job holds a handle to a checked cache record. Fresh compiles may
//!   also retain machine blocks and the exact Wasm under a separate cap
//!   until the first layout check. Cache hits use ordinary recompilation.
//! - `LIVE` limits the units in training, not those ever trained.
//! - One layout compiles at a time in the process, whatever the worker count,
//!   and at most one result waits per Store.
//! - A released instance ends its job. The last training worker to exit
//!   releases the entire compiler cache, even on immediate server shutdown.
mod feedback;
use crate::units::tier_up_cache::NativeImage;

use super::*;
use sha2::{Digest, Sha256};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, Weak, mpsc};
use std::time::{Duration, Instant};
use wasmtime::{Engine, EngineWeak, Module, OffscriptRecording, OffscriptTrainer};

/// Wasm bytes and units that may be in training at once.
const LIMIT: usize = 24 * 1024 * 1024;
const UNITS: usize = 768;
/// Normal delay before examining a unit. Each cold examination doubles it.
const WINDOW: u64 = 2048;
/// A large server can fill the recording budget while still promoting
/// functions. Leave room for another large reservation plus smaller
/// concurrent jobs. Give each new recording at most one early check.
const DRAIN_AT: usize = 6 << 20;
const EARLY_WINDOW: u64 = WINDOW / 8;
const COLD_AGES: u8 = 3;
/// A unit is ready once one of its blocks ran this often.
const HOT: u32 = 512;
/// Turns until a refused swap is tried again, doubled each time.
const RETRY: u64 = 64;
const RETRIES: u8 = 6;
/// Engines with a training twin; the least recently used one goes first.
const ENGINES: usize = 4;
/// Consecutive cache failures after which this process stops counting.
const STORE_FAILURES: u32 = 4;

/// Only an explicit request may write to the server's stderr.
fn verbose() -> bool {
    tier_stats()
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|error| error.into_inner())
}

/// Units in training. Workers that share a module share its permit.
struct Budget {
    units: AtomicUsize,
    bytes: AtomicUsize,
}
static LIVE: Budget = Budget::new();

pub(super) struct Permit {
    budget: &'static Budget,
    bytes: usize,
    emission: Mutex<Option<Recording>>,
    counted: Option<[u8; 32]>,
}

/// Unlike the Wasm budget, these are actual retained compiler bytes. Reserve
/// before recording, then charge only the memory used. If space is scarce,
/// expire old recordings or use ordinary compilation without waiting for space.
const RECORDING_LIMIT: usize = 16 << 20;
static RECORDING_BYTES: AtomicUsize = AtomicUsize::new(0);

struct Reservation(usize);
struct Recording {
    created: Instant,
    code: OffscriptRecording,
    // Drop the recording before returning its bytes to concurrent jobs.
    _space: Reservation,
}

impl Reservation {
    fn new(wasm: usize) -> Self {
        static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if !*ENABLED.get_or_init(|| std::env::var("OFFSCRIPT_REPLAY").as_deref() != Ok("0")) {
            return Self(0);
        }
        // Let small concurrent compiles share the budget. A large unit
        // may use up to half, the rest take the ordinary compilation path.
        let want = wasm.saturating_mul(24).clamp(64 << 10, RECORDING_LIMIT / 2);
        // Below four bytes per byte of Wasm even a typical compressed
        // recording may not fit. Avoid spending CPU on a tiny remainder.
        let floor = wasm.saturating_mul(4).min(want);
        let reserve = || {
            RECORDING_BYTES.try_update(Ordering::Relaxed, Ordering::Relaxed, |used| {
                (RECORDING_LIMIT - used >= floor).then(|| (used + want).min(RECORDING_LIMIT))
            })
        };
        let before = reserve().or_else(|_| {
            // A busy pool need not reach idle. Reclaim old recordings on
            // pressure, at most once per second across the compiler workers.
            static LAST: Mutex<Option<Instant>> = Mutex::new(None);
            let mut last = locked(&LAST);
            if last.is_some_and(|t| t.elapsed() < Duration::from_secs(1)) {
                return Err(0);
            }
            *last = Some(Instant::now());
            drop(last);
            expire_recordings(Duration::from_secs(10));
            reserve()
        });
        Self(before.map_or(0, |used| want.min(RECORDING_LIMIT - used)))
    }

    fn keep(mut self, code: OffscriptRecording) -> Option<Recording> {
        let bytes = code.retained_bytes();
        let spare = self.0.checked_sub(bytes)?;
        RECORDING_BYTES.fetch_sub(spare, Ordering::Relaxed);
        self.0 = bytes;
        Some(Recording {
            _space: self,
            created: Instant::now(),
            code,
        })
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        if self.0 != 0 {
            RECORDING_BYTES.fetch_sub(self.0, Ordering::Relaxed);
        }
    }
}

impl Budget {
    const fn new() -> Self {
        Self {
            units: AtomicUsize::new(0),
            bytes: AtomicUsize::new(0),
        }
    }

    /// A refusal charges nothing.
    fn admit(&'static self, bytes: usize) -> Option<Permit> {
        let add = |total: &AtomicUsize, count: usize, limit: usize| {
            total
                .try_update(Ordering::Relaxed, Ordering::Relaxed, |now| {
                    now.checked_add(count).filter(|&n| n <= limit)
                })
                .is_ok()
        };
        if !add(&self.units, 1, UNITS) {
            return None;
        }
        if !add(&self.bytes, bytes, LIMIT) {
            self.units.fetch_sub(1, Ordering::Relaxed);
            return None;
        }
        Some(Permit {
            budget: self,
            bytes,
            emission: Mutex::new(None),
            counted: None,
        })
    }
}

/// Cache hits can still run when training is full. Only admitted hits keep
/// a record handle and participate in background layout.
pub(super) fn admit_cached(bytes: usize) -> Option<Permit> {
    LIVE.admit(bytes)
}

impl Drop for Permit {
    fn drop(&mut self) {
        self.budget.units.fetch_sub(1, Ordering::Relaxed);
        self.budget.bytes.fetch_sub(self.bytes, Ordering::Relaxed);
    }
}

/// The engines that compile counting code, by the engine that runs it.
struct Engines(Mutex<Vec<Training>>);
struct Training {
    /// Weak: a table of compilers must not keep a finished worker's engine.
    standard: EngineWeak,
    /// None if it could not be created; do not try for every unit.
    counting: Option<OffscriptTrainer>,
    used: Instant,
}
// A server may stop before the idle timer runs. Let the threads that
// actually used a trainer share ownership, never the process-wide registry.
static TRAINING: Mutex<Weak<Engines>> = Mutex::new(Weak::new());

thread_local! {
    static WORKER_ENGINES: Arc<Engines> = Engines::shared(&TRAINING);
}

impl Engines {
    fn shared(registry: &Mutex<Weak<Self>>) -> Arc<Self> {
        let mut slot = locked(registry);
        slot.upgrade().unwrap_or_else(|| {
            let engines = Arc::new(Self(Mutex::new(Vec::new())));
            *slot = Arc::downgrade(&engines);
            engines
        })
    }

    fn counting(&self, standard: &Engine) -> Option<OffscriptTrainer> {
        let mut table = locked(&self.0);
        table.retain(|entry| entry.standard.upgrade().is_some());
        if let Some(entry) = table.iter_mut().find(|entry| {
            entry
                .standard
                .upgrade()
                .is_some_and(|engine| Engine::same(&engine, standard))
        }) {
            entry.used = Instant::now();
            return entry.counting.clone();
        }
        if table.len() == ENGINES {
            let oldest = (0..table.len()).min_by_key(|&at| table[at].used).unwrap();
            table.swap_remove(oldest);
        }
        let counting = OffscriptTrainer::new(standard)
            .map_err(|error| {
                if verbose() {
                    eprintln!("train engine {error:#}")
                }
            })
            .ok();
        table.push(Training {
            standard: standard.weak(),
            counting: counting.clone(),
            used: Instant::now(),
        });
        counting
    }

    fn expire(&self, idle: Duration) {
        let expired: Vec<_> = {
            let mut table = locked(&self.0);
            let (old, kept) = std::mem::take(&mut *table)
                .into_iter()
                .partition(|entry| entry.used.elapsed() >= idle);
            *table = kept;
            old
        };
        drop(expired);
    }
}

/// A compiler pool ended after `idle` without work. Its last use of a
/// training engine is at least as old, so no other timer is necessary.
pub(super) fn expire(idle: Duration) {
    let active = locked(&TRAINING).upgrade();
    if let Some(engines) = active {
        engines.expire(idle);
    }
    expire_recordings(idle);
}

fn expire_recordings(idle: Duration) {
    if RECORDING_BYTES.load(Ordering::Relaxed) == 0 {
        return;
    }
    let jobs: Vec<_> = {
        let mut profiles = locked(&PROFILES);
        profiles.retain(|(_, profile)| profile.strong_count() != 0);
        profiles
            .iter()
            .filter_map(|(_, weak)| weak.upgrade())
            .collect()
    };
    // Avoid dropping modules or large records while holding the registry lock.
    for job in jobs {
        let mut slot = locked(&job.permit.emission);
        if slot.as_ref().is_some_and(|r| r.created.elapsed() >= idle) {
            slot.take();
        }
    }
}

static STORE_FAILED: AtomicU32 = AtomicU32::new(0);

/// Whether counted code reached the cache, without which it cannot be trained.
pub(super) fn stored(ok: bool) {
    if ok {
        STORE_FAILED.store(0, Ordering::Relaxed);
    } else {
        STORE_FAILED.fetch_add(1, Ordering::Relaxed);
    }
}

/// The unit's counting code, or None to compile it normally.
pub(super) fn instrument<'a>(engine: &'a Engine, wasm: &[u8]) -> Option<(NativeImage<'a>, Permit)> {
    // On other targets there are no counts, hence no layout: compile once.
    if !engine.offscript_supports_block_counters()
        || wasm.len() < 512
        || wasm.len() > 2 * 1024 * 1024
        || STORE_FAILED.load(Ordering::Relaxed) >= STORE_FAILURES
    {
        return None;
    }
    let mut permit = LIVE.admit(wasm.len())?;
    let trainer = WORKER_ENGINES.with(|engines| engines.counting(engine))?;
    let space = Reservation::new(wasm.len());
    let (image, emission) = NativeImage::counted(engine, &trainer, wasm, space.0)
        .map_err(|error| {
            if verbose() {
                eprintln!("train compile {error:#}")
            }
        })
        .ok()?;
    permit.counted = Some(image.hash());
    if verbose() {
        eprintln!(
            "layout record wasm={} bytes={} limit={}",
            wasm.len(),
            emission.as_ref().map_or(0, |e| e.retained_bytes()),
            space.0
        );
    }
    if let Some(code) = emission {
        *permit.emission.get_mut().unwrap() = space.keep(code);
    }
    Some((image, permit))
}

/// The training permit bounds the number of live entries. Weak handles let
/// the last job release its code and permit without locking on a Store thread.
/// A flight registers once, however many Stores install its module.
static PROFILES: Mutex<Vec<([u8; 32], Weak<Publish>)>> = Mutex::new(Vec::new());

/// Names the cache record of a unit in training. Flight followers share it.
pub(super) struct Publish {
    key: crate::units::tier_up_cache::LayoutKey,
    entry: crate::units::tier_up_cache::Entry,
    full: bool,
    param_digest: [u8; 32],
    /// A record name does not cover the Wasm, and another worker can replace
    /// the record. Only this exact Wasm may replace the running code.
    wasm: [u8; 32],
    before: Module,
    permit: Permit,
}

impl Publish {
    /// Run on a compiler worker after reserving a slot for this unit.
    pub(super) fn register(
        cache: &crate::units::tier_up_cache::Identity,
        entry: crate::units::tier_up_cache::Entry,
        full: bool,
        param_digest: [u8; 32],
        wasm: &[u8],
        before: &Module,
        permit: Permit,
    ) -> Arc<Self> {
        let publish = Arc::new(Self {
            key: cache.layout_key(),
            entry,
            full,
            param_digest,
            wasm: Sha256::digest(wasm).into(),
            before: before.clone(),
            permit,
        });
        let mut profiles = locked(&PROFILES);
        if profiles.len() == UNITS {
            profiles.retain(|(_, profile)| profile.strong_count() != 0);
        }
        if profiles.len() < UNITS {
            profiles.push((publish.wasm, Arc::downgrade(&publish)));
        }
        publish
    }

    /// Each tiered server creates its own Engine. Within that server the
    /// same Wasm can have several cache records, and the same record can
    /// change contents. Match the actual code, never just the record name.
    fn peers(&self) -> Vec<Arc<Publish>> {
        let mut candidates: Vec<_> = locked(&PROFILES)
            .iter()
            .filter(|(wasm, weak)| *wasm == self.wasm && !std::ptr::eq(weak.as_ptr(), self))
            .filter_map(|(_, weak)| weak.upgrade())
            .collect();
        // Drop upgraded references outside the lock. The last one may
        // unmap a module if its Store finished during the lookup.
        // Keep the publishing handle as well as the counters. The worker
        // that asks for a new layout first may have loaded the counted code
        // from disk while another worker still has the original recording.
        let mut keep = 0;
        for index in 0..candidates.len() {
            let module = &candidates[index].before;
            if Engine::same(self.before.engine(), module.engine())
                && !Module::same(&self.before, module)
                && !candidates[..keep]
                    .iter()
                    .any(|p| Module::same(&p.before, module))
            {
                candidates.swap(index, keep);
                keep += 1;
            }
        }
        candidates.truncate(keep);
        candidates
    }
}

struct Job {
    instance: wasmtime::Instance,
    publish: Arc<Publish>,
    age: u8,
    refused: u8,
    examined: bool,
}

struct Running {
    /// Preserve the ordinary sampling window and retry count if the
    /// optional early check did not produce a layout.
    original_due: Option<u64>,
    /// Stays here, so that a panicking worker cannot lose it.
    job: Job,
    result: Mutex<mpsc::Receiver<Finish>>,
}

enum Finish {
    /// `kept`: the record has this code too, so a retry need not compile.
    Ready {
        module: Module,
        kept: bool,
    },
    Cold,
    /// Another worker is compiling a layout.
    Busy,
    /// The record is gone or has other Wasm, or the compile failed.
    Lost,
}

#[derive(Default)]
pub(super) struct Observe {
    turns: u64,
    next_scan: u64,
    /// Sorted by the turn at which to examine each unit.
    collecting: VecDeque<(u64, Job)>,
    running: Option<Running>,
    installed: usize,
    refused: usize,
    cold: usize,
    lost: usize,
    released: usize,
}

/// Follow a unit just linked, if its code counts.
pub(super) fn track<T: crate::embedding::Host>(
    store: &mut impl wasmtime::AsContextMut<Data = T>,
    compiled: &CompiledTierUp,
) {
    let Some(publish) = &compiled.publish else {
        return;
    };
    let mut store = store.as_context_mut();
    let state = store.data().offscript().dynamic.as_ref().unwrap();
    let Some(&(instance, _, _)) = state.script_instances.last() else {
        return;
    };
    if !Module::same(instance.module(&store), &compiled.module) {
        return;
    }
    let queue = store
        .data_mut()
        .offscript_mut()
        .dynamic
        .as_mut()
        .unwrap()
        .background
        .as_mut()
        .unwrap();
    queue.observe.get_or_insert_with(Default::default).defer(
        Job {
            instance,
            publish: publish.clone(),
            age: 0,
            refused: 0,
            examined: false,
        },
        WINDOW,
    );
}

impl Observe {
    fn defer(&mut self, job: Job, turns: u64) {
        let due = self.turns + turns;
        let at = self.collecting.partition_point(|(turn, _)| *turn <= due);
        self.collecting.insert(at, (due, job));
    }

    /// With a promotion backlog, replay only a recorded unit. Never block
    /// the request thread on a recorder or scan a cold queue every turn.
    fn early_job(&mut self, reserved: usize) -> Option<usize> {
        if reserved < DRAIN_AT || self.turns < self.next_scan {
            return None;
        }
        let latest = self.turns + (WINDOW - EARLY_WINDOW);
        let index = self
            .collecting
            .iter()
            .take_while(|(due, _)| *due <= latest)
            .position(|(_, job)| {
                !job.examined
                    && job
                        .publish
                        .permit
                        .emission
                        .try_lock()
                        .is_ok_and(|r| r.is_some())
            });
        if index.is_none() {
            self.next_scan = self.turns + RETRY;
        }
        index
    }

    /// Drop the jobs of released instances: they pin code and its program.
    pub(super) fn release(&mut self, gone: &[wasmtime::Instance]) {
        let before = self.collecting.len();
        self.collecting
            .retain(|(_, job)| !gone.contains(&job.instance));
        self.released += before - self.collecting.len();
        if self
            .running
            .as_ref()
            .is_some_and(|running| gone.contains(&running.job.instance))
        {
            self.running = None;
            self.released += 1;
        }
    }

    /// Take the worker's result, if there is one: code to install, or a job to
    /// examine later or to give up.
    fn collect(&mut self) -> Option<(Job, Module, bool)> {
        let finish = match self.running.as_mut()?.result.get_mut().unwrap().try_recv() {
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => Finish::Lost,
            Ok(finish) => finish,
        };
        let running = self.running.take().unwrap();
        let mut job = running.job;
        if let Some(due) = running.original_due {
            if matches!(finish, Finish::Cold | Finish::Busy) {
                self.defer(job, due.saturating_sub(self.turns).max(RETRY));
                return None;
            }
        }
        match finish {
            Finish::Ready { module, kept } => return Some((job, module, kept)),
            Finish::Cold if job.age < COLD_AGES => {
                job.age += 1;
                let turns = WINDOW << job.age;
                self.defer(job, turns);
            }
            // The stored code still counts: the next launch goes on.
            Finish::Cold => self.cold += 1,
            Finish::Busy => self.defer(job, RETRY),
            Finish::Lost => self.lost += 1,
        }
        None
    }

    /// The Store could not let the old code go. A suspended frame ends, but a
    /// borrowed trampoline may stay, so give up after a while. The new code is
    /// dropped meanwhile; the next try maps its record.
    fn refuse(&mut self, mut job: Job, kept: bool) {
        if kept && job.refused < RETRIES {
            let turns = RETRY << job.refused;
            job.refused += 1;
            self.defer(job, turns);
        } else {
            self.refused += 1;
        }
    }
}

/// The process's one layout compile. Every Store has its own compiler threads,
/// so without this each worker would add its own.
struct Slot;
static COMPILING: AtomicBool = AtomicBool::new(false);

impl Slot {
    /// Never wait: Rayon may start another job on this thread in the meantime.
    fn enter() -> Option<Self> {
        COMPILING
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .ok()
            .map(|_| Slot)
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        COMPILING.store(false, Ordering::Release);
    }
}

/// Run on a compiler worker. An early check may not start a full
/// compilation when its recording has expired or a peer took it.
fn compile_layout(publish: &Publish, replay_only: bool) -> Finish {
    let before = &publish.before;
    let Some(_slot) = Slot::enter() else {
        return Finish::Busy;
    };
    let Some(cache) = publish.key.open() else {
        return Finish::Lost;
    };
    let Some((unit, image)) = cache
        .stored(&publish.entry.ids, publish.full, publish.param_digest)
        .filter(|(unit, _)| Sha256::digest(&unit.wasm).as_slice() == publish.wasm.as_slice())
    else {
        return Finish::Lost;
    };
    // Another worker or process may have laid out exactly this Wasm.
    if let Some(module) = image.uncounted(before.engine(), publish.permit.counted, cache.link_runtime.as_ref()) {
        // Even a delayed or refused installation will reuse this layout.
        // Release any recording now, before backing off for another attempt.
        let unused = locked(&publish.permit.emission).take();
        drop(unused);
        return Finish::Ready { module, kept: true };
    }
    // Take a fresh snapshot on every check. Never accumulate a second
    // copy of counts already observed by an earlier cold check.
    let peers = publish.peers();
    let pooled = feedback::pooled(before, peers.iter().map(|p| &p.before));
    let feedback = if let Some(snapshot) = pooled {
        if !snapshot.hot {
            return Finish::Cold;
        }
        Some(snapshot.functions)
    } else {
        let hot = before.offscript_block_counters().is_some_and(|counters| {
            counters
                .functions()
                .any(|function| function.counts().any(|count| count >= HOT))
        });
        if !hot {
            return Finish::Cold;
        }
        None
    };
    // Mixed traffic can leave a fresh unit cold during its first window.
    // Keep its bounded recording for the retries, until idle expiry or
    // until the last job releases it. Avoid locking two permits at once.
    let recording = locked(&publish.permit.emission).take();
    let recording =
        recording.or_else(|| peers.iter().find_map(|p| locked(&p.permit.emission).take()));
    drop(peers);
    if replay_only && recording.is_none() {
        return Finish::Busy;
    }
    let start = verbose().then(Instant::now);
    let compiled = NativeImage::learned(
        &unit.wasm,
        before,
        recording.as_ref().map(|recording| &recording.code),
        feedback,
    );
    if let Some(start) = start {
        let (hits, misses) = recording
            .as_ref()
            .map_or((0, 0), |recording| recording.code.replay_counts());
        eprintln!(
            "layout compile wasm={} replay={hits} misses={misses} us={}",
            unit.wasm.len(),
            start.elapsed().as_micros()
        );
    }
    drop(recording);
    match compiled.and_then(|image| {
        cache.store_layout(&publish.entry, publish.full, publish.param_digest, &unit, image)
    }) {
        Ok((module, kept)) => Finish::Ready { module, kept },
        Err(error) => {
            if verbose() {
                eprintln!("relayout error {error:#}");
            }
            Finish::Lost
        }
    }
}

/// Whether the units installed so far reach the runtime directly.
fn report_links(engine: &Engine) {
    if verbose() && engine.offscript_links_imports() {
        eprintln!("unit links {:?}", engine.offscript_import_link_stats());
    }
}

/// Between requests: install a finished layout, then start the next one due.
pub(super) fn tick<T: crate::embedding::Host>(store: &mut wasmtime::Store<T>) {
    let Some(learning) = store
        .data_mut()
        .offscript_mut()
        .dynamic
        .as_mut()
        .and_then(|state| state.background.as_mut())
        .and_then(|queue| queue.observe.as_mut())
    else {
        return;
    };
    learning.turns += 1;
    if let Some((job, mut module, kept)) = learning.collect() {
        let known = store
            .data()
            .offscript()
            .dynamic
            .as_ref()
            .unwrap()
            .script_instances
            .iter()
            .any(|(instance, _, _)| *instance == job.instance)
            && Module::same(job.instance.module(&*store), &job.publish.before);
        if known {
            crate::guard_stats::report(store, job.instance);
        }
        // SAFETY: `compile` checked that this is the instance's exact Wasm,
        // compiled for the engine of its module.
        let mut replaced =
            known.then(|| unsafe { replace_unit_code(&mut *store, job.instance, &module) });
        // On a link mismatch (e.g. a different runtime instance in this Store),
        // retry once with the exact same verified image loaded without direct
        // import links so the instance still leaves counting code behind.
        if let Some(Err(_)) = &replaced
            && store.engine().offscript_links_imports()
            && let Some(cache) = job.publish.key.open()
            && let Some((unit, image)) = cache
                .stored(&job.publish.entry.ids, job.publish.full, job.publish.param_digest)
                .filter(|(unit, _)| Sha256::digest(&unit.wasm).as_slice() == job.publish.wasm.as_slice())
            && let Some(unlinked) = image.uncounted(store.engine(), job.publish.permit.counted, None)
        {
            // SAFETY: same checked Wasm image, reloaded without direct import links.
            replaced = Some(unsafe { replace_unit_code(&mut *store, job.instance, &unlinked) });
            if matches!(replaced, Some(Ok(true))) {
                module = unlinked;
            }
        }
        let learning = store
            .data_mut()
            .offscript_mut()
            .dynamic
            .as_mut()
            .unwrap()
            .background
            .as_mut()
            .unwrap()
            .observe
            .as_mut()
            .unwrap();
        match replaced {
            None => learning.released += 1,
            Some(Ok(true)) => {
                learning.installed += 1;
                if verbose() {
                    eprintln!(
                        "offscript-tier-layout: {}",
                        serde_json::json!({
                            "turn": learning.turns,
                            "before": job.publish.before.text().len(),
                            "after": module.text().len(),
                            "functions": job.publish.entry.ids.len(),
                        })
                    );
                    report_links(store.engine());
                }
            }
            Some(Ok(false)) => learning.refuse(job, kept),
            Some(Err(error)) => {
                learning.lost += 1;
                if verbose() {
                    eprintln!("replacement failed {error:#}");
                }
            }
        }
    }
    let queue = store
        .data_mut()
        .offscript_mut()
        .dynamic
        .as_mut()
        .unwrap()
        .background
        .as_mut()
        .unwrap();
    let learning = queue.observe.as_mut().unwrap();
    if learning.running.is_some() {
        return;
    }
    let Some(&(due, _)) = learning.collecting.front() else {
        if verbose() {
            eprintln!(
                "layout installed {} refused {} cold {} lost {} released {} after {} turns",
                learning.installed,
                learning.refused,
                learning.cold,
                learning.lost,
                learning.released,
                learning.turns
            );
        }
        queue.observe = None;
        report_links(store.engine());
        return;
    };
    if learning.turns % 4096 == 0 && tier_stats() {
        eprintln!(
            "layout progress {} turns {} units queued {} installed {} cold {} pending",
            learning.turns,
            learning.collecting.len(),
            learning.installed,
            learning.cold,
            queue.pending.len()
        );
    }
    let Some(workers) = &mut queue.workers else {
        return;
    };
    if COMPILING.load(Ordering::Relaxed) {
        return;
    }
    let early = learning.turns < due || !queue.pending.is_empty() || workers.promoting();
    let index = if early {
        let Some(index) = learning.early_job(RECORDING_BYTES.load(Ordering::Relaxed)) else {
            return;
        };
        index
    } else {
        0
    };
    workers.layout_job(|| {
        let (due, mut job) = learning.collecting.remove(index).unwrap();
        job.examined = true;
        let publish = job.publish.clone();
        let (done, result) = mpsc::sync_channel(1);
        learning.running = Some(Running {
            original_due: early.then_some(due),
            job,
            result: Mutex::new(result),
        });
        move || match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            compile_layout(&publish, early)
        })) {
            // One result, one slot: never blocks, whether or not traffic resumes.
            Ok(finish) => {
                let _ = done.send(finish);
            }
            Err(_) => {
                if verbose() {
                    eprintln!("layout compile failed");
                }
            }
        }
    });
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::runtime_cache::FileStore;
    use crate::units::tier_up_cache::{Entry, Identity};

    fn compile(publish: &Publish) -> Finish {
        compile_layout(publish, false)
    }

    fn budget() -> &'static Budget {
        Box::leak(Box::new(Budget::new()))
    }
    fn live(budget: &Budget) -> (usize, usize) {
        (
            budget.units.load(Ordering::Relaxed),
            budget.bytes.load(Ordering::Relaxed),
        )
    }

    fn engine() -> Engine {
        let mut config = crate::runtime_config();
        config
            .offscript_accept_block_counters(true)
            .compiler_inlining(wasmtime::Inlining::Yes);
        Engine::new(&config).unwrap()
    }

    #[test]
    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    fn replay_lays_out_the_same_module_as_recompiling() {
        use wasmtime::{CodeBuilder, Inlining, Instance, Store};
        let mut config = crate::runtime_config();
        config
            .offscript_accept_block_counters(true)
            .compiler_inlining(Inlining::Yes);
        let engine = Engine::new(&config).unwrap();
        let trainer = OffscriptTrainer::new(&engine).unwrap();
        let wasm = wat::parse_str(
            r#"(module
          (global $numerator (mut i32) (i32.const 0))
          (func $init i32.const 33 global.set $numerator)
          (start $init)
          (func $divide (param i32) (result i32)
             global.get $numerator local.get 0 i32.div_s)
          (func (export "run") (param i32) (result i32)
            (block $out (block $middle (block $first
              local.get 0 br_table $first $middle $out $first $middle $out)
              i32.const 4 return)
              local.get 0 call $divide return)
            i32.const 75 local.get 0 i32.add))"#,
        )
        .unwrap();
        let (native, record) = trainer.precompile(&wasm, 64 << 10).unwrap();
        let record = record.unwrap();
        assert!(record.retained_bytes() <= 64 << 10);
        assert!(trainer.precompile(&wasm, 1).unwrap().1.is_none());
        // SAFETY: these bytes were just compiled by the engine's trainer.
        let measured = unsafe { Module::deserialize(&engine, &native) }.unwrap();
        assert!(record.compile_layout(&wasm[1..], &measured, None).is_err());
        let other = Module::new(&Engine::new(&config).unwrap(), &wasm).unwrap();
        assert!(record.compile_layout(&wasm, &other, Some(vec![])).is_err());

        let mut store = Store::new(&engine, ());
        let instance = Instance::new(&mut store, &measured, &[]).unwrap();
        let run = instance
            .get_typed_func::<i32, i32>(&mut store, "run")
            .unwrap();
        for _ in 0..512 {
            assert_eq!(run.call(&mut store, 4).unwrap(), 8);
        }
        let fast = record.compile_layout(&wasm, &measured, None).unwrap();
        // Three user functions plus the generated module initializer.
        assert_eq!(record.replay_counts(), (4, 0));
        let full = CodeBuilder::new(&engine)
            .wasm_binary(&wasm, None)
            .unwrap()
            .offscript_block_layout(&measured)
            .unwrap()
            .compile_module()
            .unwrap();
        assert!(fast.serialize().unwrap() == full.serialize().unwrap());
        assert!(fast.offscript_block_counters().is_none());
        let instance = Instance::new(&mut store, &fast, &[]).unwrap();
        let run = instance
            .get_typed_func::<i32, i32>(&mut store, "run")
            .unwrap();
        for (input, expected) in [(0, 4), (1, 33), (2, 77), (3, 4), (4, 8), (5, 80)] {
            assert_eq!(run.call(&mut store, input).unwrap(), expected);
        }
    }

    #[test]
    fn permits_bound_live_units_and_a_refusal_charges_nothing() {
        let bytes = budget();
        let held = bytes.admit(LIMIT - 10).unwrap();
        assert!(bytes.admit(11).is_none());
        assert!(bytes.admit(usize::MAX).is_none());
        assert_eq!(live(bytes), (1, LIMIT - 10));
        let small = bytes.admit(10).unwrap();
        assert!(bytes.admit(5).is_none());
        assert_eq!(live(bytes), (2, LIMIT));
        drop(small);
        let cached = bytes.admit(5).unwrap();
        drop((held, cached));
        assert_eq!(live(bytes), (0, 0));

        let units = budget();
        let held: Vec<_> = (0..UNITS).map(|_| units.admit(1).unwrap()).collect();
        assert!(units.admit(1).is_none());
        drop(held);
        // More units than the limit can be trained, one after another.
        for _ in 0..2 * UNITS {
            drop(units.admit(LIMIT).unwrap());
        }
        assert_eq!(live(units), (0, 0));
    }

    #[test]
    fn last_training_worker_releases_compilers_without_idle_expiry() {
        let registry = Mutex::new(Weak::new());
        let standard = engine();
        let worker = Engines::shared(&registry);
        let trainer = worker.counting(&standard).unwrap().engine().weak();
        let peer = Engines::shared(&registry);
        drop(worker);
        assert!(Engine::same(
            &trainer.upgrade().unwrap(),
            peer.counting(&standard).unwrap().engine(),
        ));
        drop(peer);
        assert!(trainer.upgrade().is_none());
        assert!(locked(&registry).upgrade().is_none());
        assert!(Engines::shared(&registry).counting(&standard).is_some());
    }

    #[test]
    fn each_engine_gets_its_own_training_engine_until_idle() {
        let table = Engines(Mutex::new(Vec::new()));
        let len = || locked(&table.0).len();
        let (one, two) = (engine(), engine());
        let first = table.counting(&one).unwrap();
        assert!(Engine::same(
            first.engine(),
            table.counting(&one).unwrap().engine()
        ));
        assert!(!Engine::same(
            first.engine(),
            table.counting(&two).unwrap().engine()
        ));
        assert_eq!(len(), 2);
        drop(two);
        table.counting(&one).unwrap();
        assert_eq!(len(), 1, "the table does not keep an engine alive");
        table.expire(Duration::from_secs(3600));
        assert_eq!(len(), 1);
        table.expire(Duration::ZERO);
        assert_eq!(len(), 0);
        let many: Vec<_> = (0..ENGINES + 2).map(|_| engine()).collect();
        for engine in &many {
            table.counting(engine).unwrap();
        }
        assert_eq!(len(), ENGINES);
    }

    /// Tests that enter the process's one compile slot take turns.
    static SLOT: Mutex<()> = Mutex::new(());

    /// Counted units in a cache of their own.
    struct Fixture {
        dir: std::path::PathBuf,
        program: Arc<crate::lazy::Program>,
        engine: Engine,
        counting: Engine,
        cache: Arc<Identity>,
        budget: &'static Budget,
    }

    impl Fixture {
        fn new(name: &str) -> Self {
            let engine = engine();
            let counting = Engines(Mutex::new(Vec::new()))
                .counting(&engine)
                .unwrap()
                .engine()
                .clone();
            let options = Default::default();
            let snapshot = crate::dynamic::LazyScriptSnapshot::independent(
                Variant::Script,
                options,
                "function learnProbe() { return 1; }".to_owned(),
                0,
                crate::lazy::LazyOptions {
                    tier_threshold: Some(u32::MAX),
                    ..Default::default()
                },
            );
            let program = crate::dynamic::compile_lazy_script_snapshot(&snapshot)
                .unwrap()
                .program
                .clone();
            let dir =
                std::env::temp_dir().join(format!("offscript-learn-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            let cache = Arc::new(Self::identity(&dir, &engine, &program));
            Self {
                dir,
                program,
                engine,
                counting,
                cache,
                budget: budget(),
            }
        }

        fn identity(
            dir: &std::path::Path,
            engine: &Engine,
            program: &crate::lazy::Program,
        ) -> Identity {
            let mut cache = Identity::with_files(
                FileStore::for_test(dir).unwrap(),
                "-test",
                engine,
                Variant::Script,
                Default::default(),
                program,
                0,
                None,
            )
            .unwrap();
            cache.bind_learning();
            cache
        }

        fn entry(&self) -> Entry {
            Entry {
                param_tags: Box::default(),
                heat: 1,
                ids: vec![0],
                batches: vec![0],
                param_digest: [0; 32],
            }
        }

        fn unit(&self, result: u32) -> Arc<ScriptUnit> {
            let wasm = wat::parse_str(format!(
                "(module (func (export \"run\") (param i32) (result i32)
                local.get 0 if (result i32) i32.const {result} else i32.const 2 end))"
            ))
            .unwrap();
            Arc::new(ScriptUnit {
                cache_ownership: None,
                position_independent: true,
                wasm,
                data: vec![],
                names: vec![],
                data_start: 0,
                table_length: 0,
                names_digest: [0; 32],
                dependencies: vec![],
            })
        }

        fn counted(&self, result: u32) -> (Arc<ScriptUnit>, Module) {
            let unit = self.unit(result);
            let native = self.counting.precompile_module(&unit.wasm).unwrap();
            let module = unsafe { Module::deserialize(&self.engine, native) }.unwrap();
            (unit, module)
        }

        /// Store a counted unit that returns `result`, as its first compile does.
        fn store(&self, result: u32) -> (Module, Arc<Publish>) {
            let unit = self.unit(result);
            let trainer = OffscriptTrainer::new(&self.engine).unwrap();
            let (image, _) = NativeImage::counted(&self.engine, &trainer, &unit.wasm, 0).unwrap();
            let mut permit = self.budget.admit(unit.wasm.len()).unwrap();
            permit.counted = Some(image.hash());
            let mapped = self
                .cache
                .store_counted(&self.entry(), true, [0; 32], &unit, image, false)
                .unwrap();
            let publish = Publish::register(
                &self.cache,
                self.entry(),
                true,
                [0; 32],
                &unit.wasm,
                &mapped,
                permit,
            );
            (mapped, publish)
        }

        fn publish(&self, wasm: &[u8], before: &Module) -> Arc<Publish> {
            Publish::register(
                &self.cache,
                self.entry(),
                true,
                [0; 32],
                wasm,
                before,
                self.budget.admit(wasm.len()).unwrap(),
            )
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn run(store: &mut wasmtime::Store<()>, instance: wasmtime::Instance, times: u32) {
        let run = instance
            .get_typed_func::<i32, i32>(&mut *store, "run")
            .unwrap();
        for _ in 0..times {
            run.call(&mut *store, 1).unwrap();
        }
    }

    #[test]
    fn separate_loads_cross_the_threshold_together_and_reuse_the_result() {
        use crate::units::tier_up_cache::TEST_STORE;
        let _slot = locked(&SLOT);
        let fixture = Fixture::new("pool");
        let (before, first) = fixture.store(1);
        TEST_STORE.with(|dir| *dir.borrow_mut() = Some((fixture.dir.clone(), "-test".into())));
        let (unit, peer) = fixture
            .cache
            .load(&fixture.engine, &fixture.entry(), true, [0; 32])
            .unwrap();
        let second = fixture.publish(&unit.wasm, &peer);
        assert!(!Module::same(&before, &peer));
        let mut a = wasmtime::Store::new(&fixture.engine, ());
        let mut b = wasmtime::Store::new(&fixture.engine, ());
        let one = wasmtime::Instance::new(&mut a, &before, &[]).unwrap();
        let two = wasmtime::Instance::new(&mut b, &peer, &[]).unwrap();
        run(&mut a, one, HOT / 2);
        run(&mut b, two, HOT / 2 - 1);
        // Flight followers and duplicate handles must not inflate the sum.
        let follower = first.clone();
        let duplicate = fixture.publish(&unit.wasm, &peer);
        assert_eq!(follower.peers().len(), 1);
        assert_eq!(duplicate.peers().len(), 1);
        assert!(matches!(compile(&first), Finish::Cold));
        // Give the other load an emission, as on a fresh promotion. Even
        // if this worker won the race, it should not recompile from scratch.
        #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
        {
            let trainer = OffscriptTrainer::new(&fixture.engine).unwrap();
            let (_, recording) = trainer.precompile(&unit.wasm, 1 << 20).unwrap();
            // Keep this fixture independent of other tests' recording budgets.
            *locked(&second.permit.emission) = Some(Recording {
                _space: Reservation(0),
                created: Instant::now(),
                code: recording.unwrap(),
            });
            let mut obs = Observe::default();
            for publish in [&first, &second] {
                obs.defer(
                    Job {
                        instance: two,
                        publish: publish.clone(),
                        age: 0,
                        refused: 0,
                        examined: false,
                    },
                    WINDOW,
                );
            }
            assert_eq!(obs.early_job(DRAIN_AT), None);
            obs.turns = EARLY_WINDOW;
            assert_eq!(obs.early_job(DRAIN_AT - 1), None);
            assert_eq!(obs.early_job(DRAIN_AT), Some(1));
            let guard = locked(&second.permit.emission);
            assert_eq!(obs.early_job(DRAIN_AT), None);
            drop(guard);
            assert_eq!(obs.early_job(DRAIN_AT), None);
            obs.turns += RETRY;
            assert_eq!(obs.early_job(DRAIN_AT), Some(1));
        }
        assert!(matches!(compile(&second), Finish::Cold));
        #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
        assert!(locked(&second.permit.emission).is_some());
        run(&mut b, two, 1);
        let Finish::Ready { module, kept: true } = compile(&first) else {
            panic!("the two loads together have a hot block");
        };
        assert!(module.offscript_block_counters().is_none());
        assert!(locked(&second.permit.emission).is_none());
        drop((first, follower, duplicate));
        assert_eq!(live(fixture.budget).0, 1);
        assert!(second.peers().is_empty());
        // A worker with its own recording can find an already trained file.
        #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
        {
            let trainer = OffscriptTrainer::new(&fixture.engine).unwrap();
            let (_, recording) = trainer.precompile(&unit.wasm, 1 << 20).unwrap();
            *locked(&second.permit.emission) = Some(Recording {
                _space: Reservation(0),
                created: Instant::now(),
                code: recording.unwrap(),
            });
        }
        let Finish::Ready {
            module: reused,
            kept: true,
        } = compile(&second)
        else {
            panic!("the second worker should find the finished layout");
        };
        assert_eq!(module.text(), reused.text());
        assert!(locked(&second.permit.emission).is_none());
        TEST_STORE.with(|dir| *dir.borrow_mut() = None);
    }

    #[test]
    fn only_live_loads_of_the_same_wasm_in_one_engine_contribute() {
        let fixture = Fixture::new("same-engine");
        let other = Fixture::new("other-engine");
        let (unit, module) = fixture.counted(1);
        let first = fixture.publish(&unit.wasm, &module);
        let (different, changed) = fixture.counted(3);
        let _different_wasm = fixture.publish(&different.wasm, &changed);
        let (_, another_engine) = other.counted(1);
        let _different_engine = other.publish(&unit.wasm, &another_engine);
        assert!(first.peers().is_empty());
        let (_, peer) = fixture.counted(1);
        let second = fixture.publish(&unit.wasm, &peer);
        assert_eq!(first.peers().len(), 1);
        assert!(Module::same(&first.peers()[0].before, &peer));
        drop(second);
        assert!(first.peers().is_empty());
        assert_eq!(live(fixture.budget).0, 2);
    }

    #[test]
    fn workers_share_one_layout_and_only_of_their_exact_wasm() {
        use crate::units::tier_up_cache::TEST_STORE;
        let _slot = locked(&SLOT);
        let fixture = Fixture::new("share");
        let (before, publish) = fixture.store(1);
        assert_eq!(Arc::strong_count(&fixture.cache), 1);
        TEST_STORE.with(|dir| *dir.borrow_mut() = None);
        assert!(matches!(compile(&publish), Finish::Lost));
        TEST_STORE.with(|dir| *dir.borrow_mut() = Some((fixture.dir.clone(), "-test".into())));
        // A second worker mapped the same record; its own counters stay zero.
        let (unit, peer) = fixture
            .cache
            .load(&fixture.engine, &fixture.entry(), true, [0; 32])
            .unwrap();
        assert!(!Module::same(&before, &peer));
        assert!(matches!(compile(&publish), Finish::Cold));
        let mut store = wasmtime::Store::new(&fixture.engine, ());
        let instance = wasmtime::Instance::new(&mut store, &before, &[]).unwrap();
        run(&mut store, instance, HOT);

        let slot = Slot::enter().unwrap();
        assert!(matches!(compile(&publish), Finish::Busy));
        drop(slot);
        // A recording could have expired while this job waited for a worker.
        assert!(matches!(compile_layout(&publish, true), Finish::Busy));
        let Finish::Ready { module, kept: true } = compile(&publish) else {
            panic!("hot unit")
        };
        assert!(module.offscript_block_counters().is_none());
        let Finish::Ready {
            module: shared,
            kept: true,
        } = compile(&fixture.publish(&unit.wasm, &peer))
        else {
            panic!("finished record")
        };
        assert_eq!(shared.text(), module.text());

        // The same record name with other Wasm, and then no record.
        fixture.store(3);
        assert!(matches!(compile(&publish), Finish::Lost));
        let _ = std::fs::remove_dir_all(&fixture.dir);
        assert!(matches!(compile(&publish), Finish::Lost));
        assert!(Slot::enter().is_some(), "every path leaves the slot");
        TEST_STORE.with(|dir| *dir.borrow_mut() = None);
    }

    /// A launch with only half of a pair hot loads, trains and lays out the
    /// pair's own record. Its name and facts outlive every write.
    #[test]
    fn a_whole_unit_trains_under_its_own_record() {
        use crate::call_feedback::Site;
        let _slot = locked(&SLOT);
        let fixture = Fixture::new("whole");
        use crate::units::tier_up_cache::TEST_STORE;
        TEST_STORE.with(|dir| *dir.borrow_mut() = Some((fixture.dir.clone(), "-test".into())));
        let request = |ids: &[u32]| {
            let site = |id: u32| Site {
                offset: 4,
                target: 10 + id,
                construct: false,
            };
            crate::lazy::LazyRequest {
                call_feedback: ids.iter().map(|&id| (id, vec![site(id)])).collect(),
                param_feedback: Default::default(),
                compiled_call_targets: Default::default(),
                compiled_construct_targets: Default::default(),
                id_base: 0,
                program: fixture.program.clone(),
                batch: 0,
                names: Default::default(),
                names_key: (0, 0),
                late_names: Default::default(),
                data_start: 0,
                table_length: 0,
            }
        };
        let bound = |ids: &[u32]| {
            let mut cache = Fixture::identity(&fixture.dir, &fixture.engine, &fixture.program);
            cache.bind_module_batch(&request(ids), &Default::default(), &Default::default(), ids.len() > 1);
            cache
        };
        let pair = Entry {
            ids: vec![0, 1],
            batches: vec![0, 1],
            ..fixture.entry()
        };
        let (unit, module) = fixture.counted(1);
        let compiled = bound(&[0, 1]);
        compiled
            .store(&pair, true, [0; 32], &unit, &module, true)
            .unwrap();
        let name = compiled.record_name(&pair.ids, true, [0; 32]);

        let files = FileStore::for_test(&fixture.dir).unwrap();
        let stored = |suffix: &str| -> Vec<String> {
            std::fs::read_dir(fixture.dir.join("runtimes"))
                .unwrap()
                .map(|file| file.unwrap().file_name().into_string().unwrap())
                .filter(|file| file.ends_with(suffix))
                .collect()
        };
        assert_eq!(stored(".tier"), [name.clone()]);
        let half = bound(&[0]);
        let exact = half.record_name(&[0], true, [0; 32]);
        let load = || {
            half.load_group(&fixture.engine, &exact, &pair.batches, &pair.ids, |facts| {
                facts.serves(&request(&[0]), &[0], &[])
            })
        };

        // A different native image with an intact link record is a miss.
        let bytes = files.read(&name, 1 << 30).unwrap();
        let mut damaged = fixture.counted(3).1.serialize().unwrap();
        assert_eq!(damaged.len(), module.serialize().unwrap().len());
        damaged.extend_from_slice(&bytes[damaged.len()..]);
        files.write(&name, &damaged).unwrap();
        assert!(load().is_none(), "unproven code is a miss");
        files.write(&name, &bytes).unwrap();

        let (loaded, before, cache) = load().unwrap();
        assert!(loaded.wasm == unit.wasm && before.offscript_block_counters().is_some());
        assert_eq!(cache.profile(), compiled.profile(), "the pair's facts");
        assert_ne!(cache.profile(), half.profile());
        let publish = Publish::register(
            &cache,
            pair.clone(),
            true,
            [0; 32],
            &loaded.wasm,
            &before,
            fixture.budget.admit(loaded.wasm.len()).unwrap(),
        );
        assert!(matches!(compile(&publish), Finish::Cold));
        let mut store = wasmtime::Store::new(&fixture.engine, ());
        let instance = wasmtime::Instance::new(&mut store, &before, &[]).unwrap();
        run(&mut store, instance, HOT);
        let Finish::Ready { module, kept: true } = compile(&publish) else {
            panic!("hot unit")
        };
        assert!(module.offscript_block_counters().is_none());

        // The layout replaced that one record, and is still found in part.
        assert_eq!(stored(".tier"), [name]);
        assert!(stored(".cwasm").is_empty());
        let (loaded, laid_out, cache) = load().unwrap();
        assert!(loaded.wasm == unit.wasm && laid_out.offscript_block_counters().is_none());
        assert_eq!(cache.profile(), compiled.profile());
        TEST_STORE.with(|dir| *dir.borrow_mut() = None);
    }

    #[test]
    fn layout_survives_failed_cache_publication() {
        let fixture = Fixture::new("unwritable");
        let (unit, before) = fixture.counted(1);
        let mut store = wasmtime::Store::new(&fixture.engine, ());
        let instance = wasmtime::Instance::new(&mut store, &before, &[]).unwrap();
        run(&mut store, instance, HOT);
        let image = NativeImage::learned(&unit.wasm, &before, None, None).unwrap();
        let name = fixture.cache.record_name(&[0], true, [0; 32]);
        // A directory at the destination makes the rename fail, even as root.
        std::fs::create_dir(fixture.dir.join("runtimes").join(name)).unwrap();
        let (module, kept) = fixture.cache.store_layout(
            &fixture.entry(), true, [0; 32], &unit, image,
        ).unwrap();
        assert!(!kept);
        assert!(module.offscript_block_counters().is_none());
        let instance = wasmtime::Instance::new(&mut store, &module, &[]).unwrap();
        run(&mut store, instance, 2);
    }

    #[test]
    fn jobs_age_retry_and_end_with_their_instance() {
        let fixture = Fixture::new("jobs");
        let (before, publish) = fixture.store(1);
        drop(publish);
        assert_eq!(live(fixture.budget), (0, 0));
        let mut store = wasmtime::Store::new(&fixture.engine, ());
        let mut job = || Job {
            instance: wasmtime::Instance::new(&mut store, &before, &[]).unwrap(),
            publish: fixture.publish(b"unit", &before),
            age: 0,
            refused: 0,
            examined: false,
        };
        let start = |learning: &mut Observe, finish: Option<Finish>| {
            let (_, job) = learning.collecting.pop_front().unwrap();
            let (done, result) = mpsc::sync_channel(1);
            if let Some(finish) = finish {
                done.send(finish).unwrap();
            }
            learning.running = Some(Running {
                original_due: None,
                job,
                result: Mutex::new(result),
            });
            done
        };
        let mut learning = Observe::default();
        learning.defer(job(), WINDOW);
        start(&mut learning, Some(Finish::Cold));
        let running = learning.running.as_mut().unwrap();
        running.job.examined = true;
        running.original_due = Some(WINDOW);
        learning.turns = EARLY_WINDOW;
        assert!(learning.collect().is_none());
        assert_eq!(learning.collecting[0].0, WINDOW);
        assert_eq!(learning.collecting[0].1.age, 0);
        learning.turns = 0;
        for age in 1..=COLD_AGES {
            start(&mut learning, Some(Finish::Cold));
            assert!(learning.collect().is_none());
            assert_eq!(learning.collecting[0].0, WINDOW << age);
        }
        // Waiting for another worker does not age a unit.
        start(&mut learning, Some(Finish::Busy));
        assert!(learning.collect().is_none());
        assert_eq!(
            (learning.collecting[0].0, learning.collecting[0].1.age),
            (RETRY, COLD_AGES)
        );
        start(&mut learning, Some(Finish::Cold));
        assert!(learning.collect().is_none());
        assert_eq!(
            (
                learning.collecting.len(),
                learning.cold,
                live(fixture.budget).0
            ),
            (0, 1, 0)
        );

        // A refused swap retries from the record, a bounded number of times.
        learning.defer(job(), WINDOW);
        for tries in 0..=RETRIES {
            start(
                &mut learning,
                Some(Finish::Ready {
                    module: before.clone(),
                    kept: true,
                }),
            );
            let (job, _, kept) = learning.collect().unwrap();
            learning.refuse(job, kept);
            assert_eq!(learning.collecting.len(), usize::from(tries < RETRIES));
        }
        assert_eq!((learning.refused, live(fixture.budget).0), (1, 0));
        // Without a record a retry would compile again.
        learning.refuse(job(), false);
        assert_eq!((learning.refused, learning.collecting.len()), (2, 0));

        // A worker that panicked, and instances released while queued or running.
        learning.defer(job(), WINDOW);
        drop(start(&mut learning, None));
        assert!(learning.collect().is_none());
        assert_eq!((learning.lost, learning.running.is_none()), (1, true));
        for turns in 1..=3 {
            learning.defer(job(), turns);
        }
        let done = start(&mut learning, None);
        assert!(learning.collect().is_none() && learning.running.is_some());
        let gone = [
            learning.running.as_ref().unwrap().job.instance,
            learning.collecting[0].1.instance,
        ];
        learning.release(&gone);
        assert!(learning.running.is_none() && done.send(Finish::Cold).is_err());
        assert_eq!(
            (
                learning.released,
                learning.collecting.len(),
                live(fixture.budget).0
            ),
            (2, 1, 1)
        );
    }
}
