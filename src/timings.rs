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
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Instant;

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
}

/// Start a phase that ends when the returned guard is dropped.
pub fn phase(name: &'static str) -> Option<Phase> {
    if !enabled() {
        return None;
    }
    let mut open = OPEN.lock().unwrap_or_else(|e| e.into_inner());
    let (rss, peak) = memory();
    for outer in open.iter_mut() {
        *outer = (*outer).max(peak);
    }
    let _ = std::fs::write("/proc/self/clear_refs", "5");
    open.push(rss);
    Some(Phase {
        name,
        start: Instant::now(),
    })
}

impl Drop for Phase {
    fn drop(&mut self) {
        let elapsed = self.start.elapsed();
        let mut open = OPEN.lock().unwrap_or_else(|e| e.into_inner());
        let (rss, peak) = memory();
        let own = open.pop().unwrap_or(0).max(peak);
        let depth = open.len();
        if let Some(outer) = open.last_mut() {
            *outer = (*outer).max(own);
        }
        drop(open);
        eprintln!(
            "[timings] {:indent$}{:<w$} {:>9.1} ms  rss {:>6} MiB  peak {:>6} MiB",
            "",
            self.name,
            elapsed.as_secs_f64() * 1000.0,
            rss / 1024,
            own / 1024,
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
    let mut line = format!("[timings] gc capacity={}", store.gc_heap_capacity());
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
/// linear memory size, when the runtime has them.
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
