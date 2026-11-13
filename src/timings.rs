//! Compile phase report, enabled by `FERROSCRIPT_TIMINGS=1`.
//!
//! Each phase prints its wall time, the resident set size at its end and the
//! peak resident set size reached during it to stderr, indented by nesting.
//! Peaks come from Linux's `VmHWM`, which a phase resets when it starts (by
//! writing 5 to `/proc/self/clear_refs`) after folding the peak so far into
//! the phases still open. Elsewhere, and when the file cannot be written, the
//! peak is the process's peak so far. When the variable is unset, a phase
//! costs one relaxed atomic load.
use std::sync::Mutex;
use std::cell::RefCell;

/// Bounded per-compilation telemetry for embedding hosts; no environment or I/O.
#[derive(Clone, Debug)]
pub struct Measurement {
    pub name: &'static str,
    pub duration_ms: f64,
    pub depth: usize,
}
#[derive(Default)]
struct Trace { rows: Vec<Measurement>, depth: usize }
thread_local! { static TRACE: RefCell<Option<Trace>> = const { RefCell::new(None) }; }

pub fn capture<T>(work: impl FnOnce() -> T) -> (T, Vec<Measurement>) {
    struct Reset;
    impl Drop for Reset { fn drop(&mut self) { TRACE.with(|s| { s.borrow_mut().take(); }); } }
    TRACE.with(|s| { assert!(s.borrow().is_none(), "nested compiler capture"); *s.borrow_mut() = Some(Trace::default()); });
    let reset = Reset;
    let result = work();
    let rows = TRACE.with(|s| s.borrow_mut().take().unwrap().rows);
    drop(reset);
    (result, rows)
}

pub fn record(name: &'static str, start: Instant) {
    TRACE.with(|s| if let Some(trace) = s.borrow_mut().as_mut() && trace.rows.len() < 256 {
        trace.rows.push(Measurement { name, duration_ms: start.elapsed().as_secs_f64() * 1000., depth: trace.depth });
    });
}
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Instant;

/// Process-wide phase observer for an isolated embedding compiler worker.
/// The host owns admission and must remove it after compilation.
pub type PhaseObserver = std::sync::Arc<dyn Fn(&'static str) + Send + Sync>;
static PHASE_OBSERVER: std::sync::RwLock<Option<PhaseObserver>> = std::sync::RwLock::new(None);
static OBSERVING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub fn set_phase_observer(observer: Option<PhaseObserver>) {
    let mut current = PHASE_OBSERVER.write().unwrap_or_else(|e|e.into_inner());
    OBSERVING.store(observer.is_some(), Ordering::Release);
    *current = observer;
}
fn observe_phase(name: &'static str) {
    if !OBSERVING.load(Ordering::Relaxed) { return; }
    let observer = PHASE_OBSERVER.read().unwrap_or_else(|e|e.into_inner()).clone();
    if let Some(observer) = observer { observer(name); }
}
// Optional isolated phase-window profiling. The completion hook pairs with
// PhaseObserver; ordinary compilation retains no per-phase profiler objects.
static PHASE_COMPLETION: std::sync::RwLock<Option<PhaseObserver>> = std::sync::RwLock::new(None);
static COMPLETING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub fn set_phase_completion_observer(observer: Option<PhaseObserver>) {
    let mut current = PHASE_COMPLETION.write().unwrap_or_else(|e| e.into_inner());
    COMPLETING.store(observer.is_some(), Ordering::Release);
    *current = observer;
}
fn complete_phase(name: &'static str) {
    if !COMPLETING.load(Ordering::Relaxed) { return; }
    let observer = PHASE_COMPLETION.read().unwrap_or_else(|e| e.into_inner()).clone();
    if let Some(observer) = observer { observer(name); }
}
static STATE: AtomicU8 = AtomicU8::new(0);

/// Whether the report is on; read once.
pub fn enabled() -> bool {
    match STATE.load(Ordering::Relaxed) {
        1 => false,
        2 => true,
        _ => {
            let on = std::env::var_os("FERROSCRIPT_TIMINGS").is_some_and(|value| value != "0");
            STATE.store(if on { 2 } else { 1 }, Ordering::Relaxed);
            on
        }
    }
}

/// Peaks (KiB) of the phases still open, innermost last.
static OPEN: Mutex<Vec<u64>> = Mutex::new(Vec::new());

fn memory() -> (u64, u64) {
    let Ok(status) = std::fs::read_to_string("/proc/self/status") else {
        return (0, 0);
    };
    let field = |name: &str| {
        status
            .lines()
            .find_map(|line| line.strip_prefix(name))
            .and_then(|rest| rest.trim().trim_end_matches("kB").trim().parse().ok())
            .unwrap_or(0)
    };
    (field("VmRSS:"), field("VmHWM:"))
}

/// An open phase; reports when dropped.
pub struct Phase {
    name: &'static str,
    start: Instant,
    reporting: bool,
    captured: bool,
    row: Option<usize>,
    cpu_start_ms: f64,
}

// Process time includes all compiler workers. As with the process RSS report,
// this is attribution for an isolated compilation, not concurrent requests.
pub(crate) fn cpu_ms() -> f64 {
    #[cfg(target_os = "linux")]
    {
        let time = rustix::time::clock_gettime(rustix::time::ClockId::ProcessCPUTime);
        time.tv_sec as f64 * 1000. + time.tv_nsec as f64 / 1_000_000.
    }
    #[cfg(not(target_os = "linux"))]
    { 0. }
}

/// Start a phase that ends when the returned guard is dropped.
pub fn phase(name: &'static str) -> Option<Phase> {
    observe_phase(name);
    let reporting = enabled();
    let (captured, row) = TRACE.with(|s| {
        let mut state = s.borrow_mut();
        let Some(trace) = state.as_mut() else { return (false, None) };
        let row = (trace.rows.len() < 256).then(|| {
            let index = trace.rows.len();
            trace.rows.push(Measurement { name, duration_ms: 0., depth: trace.depth }); index
        });
        trace.depth += 1;
        (true, row)
    });
    if !reporting && !captured && !COMPLETING.load(Ordering::Relaxed) { return None; }
    if reporting {
        let mut open = OPEN.lock().unwrap_or_else(|e| e.into_inner());
        let (rss, peak) = memory();
        for outer in open.iter_mut() { *outer = (*outer).max(peak); }
        let _ = std::fs::write("/proc/self/clear_refs", "5");
        open.push(rss);
    }
    Some(Phase { name, start: Instant::now(), reporting, captured, row, cpu_start_ms: if reporting { cpu_ms() } else { 0. } })
}

impl Drop for Phase {
    fn drop(&mut self) {
        complete_phase(self.name);
        let elapsed = self.start.elapsed();
        let cpu = if self.reporting { cpu_ms() - self.cpu_start_ms } else { 0. };
        if self.captured {
            TRACE.with(|s| if let Some(trace) = s.borrow_mut().as_mut() {
                trace.depth = trace.depth.saturating_sub(1);
                if let Some(row) = self.row { trace.rows[row].duration_ms = elapsed.as_secs_f64() * 1000.; }
            });
        }
        if !self.reporting { return; }
        let mut open = OPEN.lock().unwrap_or_else(|e| e.into_inner());
        let (rss, peak) = memory();
        let own = open.pop().unwrap_or(0).max(peak);
        let depth = open.len();
        if let Some(outer) = open.last_mut() {
            *outer = (*outer).max(own);
        }
        drop(open);
        eprintln!(
            "[timings] {:indent$}{:<w$} {:>9.1} ms  rss {:>6} MiB  peak {:>6} MiB  cpu {:>9.1} ms",
            "",
            self.name,
            elapsed.as_secs_f64() * 1000.0,
            rss / 1024,
            own / 1024,
            cpu,
            indent = depth * 2,
            w = 34usize.saturating_sub(depth * 2),
        );
    }
}

/// Run `action` as a phase.
pub fn time<T>(name: &'static str, action: impl FnOnce() -> T) -> T {
    let _phase = phase(name);
    action()
}

/// Report a size (bytes) alongside the phases.
pub fn size(name: &str, bytes: usize) {
    if enabled() {
        eprintln!("[timings] size {name}: {bytes} bytes");
    }
}

/// Report the store's collector counters (enabled with the report, before the
/// program ran) and its GC heap capacity, which never shrinks, so it is the
/// peak capacity.
pub fn gc_report<T>(store: &wasmtime::Store<T>) {
    if !enabled() {
        return;
    }
    let mut line = format!("[timings] gc capacity={} occupied_bytes={}", store.gc_heap_capacity(), store.gc_heap_allocated_bytes());
    if let Some(bytes) = resident_bytes(store.gc_heap_base_address()) {
        line.push_str(&format!(" resident_bytes={bytes}"));
    }
    for (name, value) in store.gc_heap_diagnostics() {
        line.push_str(&format!(" {name}={value}"));
    }
    eprintln!("{line}");
}

/// Report how many run-time names the program registered, their text in
/// UTF-16 units (docs/object-model.md, "Run-time names") and the runtime's
/// linear memory size, and how many shapes and shape key words it made,
/// when the runtime has them.
pub fn runtime_names_report<T>(store: &mut wasmtime::Store<T>, runtime: &wasmtime::Instance) {
    if !enabled() {
        return;
    }
    let read = |store: &mut wasmtime::Store<T>, name: &str| {
        let global = runtime.get_global(&mut *store, &format!("global/{name}"))?;
        global.get(&mut *store).i32()
    };
    if let (Some(count), Some(units)) = (read(store, "fs_runtime_name_count"), read(store, "fs_runtime_name_units")) {
        let memory = runtime.get_memory(&mut *store, "memory").map_or(0, |memory| memory.data_size(&*store));
        eprintln!("[timings] run-time names={count} units={units} linear_memory={memory}");
    }
    if crate::tier0::scope_stats::enabled() {
        let mut line = "[timings] block_scopes".to_string();
        for name in crate::tier0::scope_stats::NAMES {
            if let Some(global) = runtime.get_global(&mut *store, &format!("global/fs_scope_stat_{name}")) {
                if let Some(value) = global.get(&mut *store).i64() { line.push_str(&format!(" {name}={value}")); }
            }
        }
        eprintln!("{line}");
    }
    // The agent's shape table (docs/object-model.md, "Shape keys").
    if let (Some(shapes), Some(words)) = (read(store, "fs_property_shape_count"), read(store, "fs_property_shape_words")) {
        eprintln!("[timings] shapes={shapes} key_words={words}");
    }
}

/// Resident bytes of the mapping that contains `address` (Linux smaps). The
/// GC heap never returns pages on its own, so at exit this is its peak.
pub(crate) fn resident_bytes(address: usize) -> Option<u64> {
    let smaps = std::fs::read_to_string("/proc/self/smaps").ok()?;
    let mut inside = false;
    for line in smaps.lines() {
        if let Some((range, _)) = line.split_once(' ')
            && let Some((start, end)) = range.split_once('-')
            && let (Ok(start), Ok(end)) = (usize::from_str_radix(start, 16), usize::from_str_radix(end, 16))
        {
            inside = (start..end).contains(&address);
        } else if inside && let Some(rest) = line.strip_prefix("Rss:") {
            return rest.trim().trim_end_matches("kB").trim().parse::<u64>().ok().map(|kib| kib * 1024);
        }
    }
    None
}

#[cfg(test)]
mod embedding_tests {
    #[test]
    fn in_memory_capture_is_nested_bounded_and_does_not_escape_its_thread() {
        let (_, rows) = super::capture(|| super::time("outer", || {
            super::time("inner", || ());
            for _ in 0..300 { super::record("extra", std::time::Instant::now()); }
        }));
        assert_eq!(rows.len(), 256);
        assert_eq!(rows[0].name, "outer");
        assert_eq!(rows[0].depth, 0);
        assert_eq!(rows[1].name, "inner");
        assert_eq!(rows[1].depth, 1);
        assert!(rows[0].duration_ms >= rows[1].duration_ms);
        let (_, rows) = super::capture(|| std::thread::spawn(|| super::time("other", || ())).join().unwrap());
        assert!(rows.is_empty());
    }
}
