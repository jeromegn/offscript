//! Load-phase timings and resident memory, printed to stderr when
//! `FERROSCRIPT_LOAD_TIMINGS` is set (docs/lazy-compilation.md): each mark
//! reports the time since the previous one and the process's resident memory
//! split into anonymous and file-backed pages (mapped native code is
//! file-backed, shared and reclaimable), plus the peak.
use std::sync::Mutex;
use std::time::Instant;

static STATE: Mutex<Option<(Instant, Instant)>> = Mutex::new(None);

/// Whether marks are printed.
pub fn enabled() -> bool {
    std::env::var_os("FERROSCRIPT_LOAD_TIMINGS").is_some()
}

/// `(RssAnon, RssFile, VmHWM)` in KiB, from `/proc/self/status`.
pub fn resident() -> (u64, u64, u64) {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let field = |name: &str| {
        status
            .lines()
            .find_map(|line| line.strip_prefix(name))
            .and_then(|rest| rest.trim().trim_end_matches("kB").trim().parse().ok())
            .unwrap_or(0)
    };
    (field("RssAnon:"), field("RssFile:"), field("VmHWM:"))
}

/// Starts the clock if it has not started.
pub fn start() {
    let mut state = STATE.lock().unwrap();
    if state.is_none() {
        let now = Instant::now();
        *state = Some((now, now));
    }
}

/// Reports the phase that just ended.
pub fn mark(phase: &str) {
    if !enabled() {
        return;
    }
    start();
    let mut state = STATE.lock().unwrap();
    let (begin, last) = state.as_mut().unwrap();
    let now = Instant::now();
    let (anon, file, peak) = resident();
    eprintln!(
        "ferroscript-load {phase:<18} {:9.1} ms  total {:9.1} ms  rss anon {:7.1} MiB file {:6.1} MiB  peak {:7.1} MiB",
        (now - *last).as_secs_f64() * 1e3,
        (now - *begin).as_secs_f64() * 1e3,
        anon as f64 / 1024.0,
        file as f64 / 1024.0,
        peak as f64 / 1024.0
    );
    *last = now;
}

/// Reports a measured quantity.
pub fn note(text: &str) {
    if enabled() {
        eprintln!("ferroscript-load {text}");
    }
}

/// Resident bytes of the mapping that contains `address` (0 when unknown).
pub fn mapping_resident(address: usize) -> u64 {
    crate::timings::resident_bytes(address).unwrap_or(0)
}
