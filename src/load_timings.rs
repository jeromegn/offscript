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
    if let Some([allocated, active, resident, metadata, retained]) = crate::native_allocator::memory_statistics() {
        eprintln!("ferroscript-load allocator bytes: allocated={allocated} active={active} resident={resident} metadata={metadata} retained_virtual={retained}");
    }
    snapshot(phase);
}

/// Opt-in Linux mapping evidence. This runs only with load timings enabled;
/// keep it out of performance measurements. Copy with a stack buffer so that
/// reading smaps does not allocate a second mapping-sized String.
#[cfg(target_os = "linux")]
fn snapshot(phase: &str) {
    use std::io::{Read, Write};
    use std::sync::atomic::{AtomicUsize, Ordering};
    static INDEX: AtomicUsize = AtomicUsize::new(0);
    let Some(directory) = std::env::var_os("FERROSCRIPT_LOAD_SMAPS_DIR") else { return };
    let result = (|| -> std::io::Result<()> {
        let directory = std::path::PathBuf::from(directory);
        std::fs::create_dir_all(&directory)?;
        let index = INDEX.fetch_add(1, Ordering::Relaxed);
        let mut input = std::fs::File::open("/proc/self/smaps")?;
        let mut output = std::fs::File::create(directory.join(format!("{index:03}.smaps")))?;
        let mut buffer = [0u8; 8192];
        loop {
            let count = input.read(&mut buffer)?;
            if count == 0 { break; }
            output.write_all(&buffer[..count])?;
        }
        std::fs::write(directory.join(format!("{index:03}.phase")), phase)
    })();
    if let Err(error) = result { eprintln!("ferroscript-load smaps: {error}"); }
}

#[cfg(not(target_os = "linux"))]
fn snapshot(_: &str) {}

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

/// Resident bytes across a memory's complete range, including separate VMAs
/// created by growth or a file-backed initial image. Smaps cannot attribute
/// a partly overlapping resident VMA; return unknown rather than count its
/// neighbors. Empty ranges have no resident pages, including on other OSes.
pub fn range_resident(address: usize, size: usize) -> Option<u64> {
    if size == 0 { return Some(0); }
    let limit = address.checked_add(size)?;
    let smaps = std::fs::read_to_string("/proc/self/smaps").ok()?;
    let (mut start, mut end, mut total) = (0, 0, 0);
    for line in smaps.lines() {
        if let Some((range, _)) = line.split_once(' ')
            && let Some((lo, hi)) = range.split_once('-')
            && let (Ok(lo), Ok(hi)) = (usize::from_str_radix(lo, 16), usize::from_str_radix(hi, 16)) {
            (start, end) = (lo, hi);
        } else if start < limit && end > address && let Some(rest) = line.strip_prefix("Rss:") {
            let bytes = rest.split_whitespace().next()?.parse::<u64>().ok()? * 1024;
            if bytes != 0 && (start < address || end > limit) { return None; }
            total += bytes;
        }
    }
    Some(total)
}
