//! Load-phase timings and resident memory, printed to stderr when
//! `FERROSCRIPT_LOAD_TIMINGS` is set (docs/lazy-compilation.md): each mark
//! reports the time since the previous one and the process's resident memory
//! split into anonymous and file-backed pages (mapped native code is
//! file-backed, shared and reclaimable), plus the peak. `FERROSCRIPT_LOAD_CPU`
//! reports wall/user/sys time and minor faults without memory inspection.
use std::sync::Mutex;
use std::time::Instant;

static STATE: Mutex<Option<(Instant, Instant, Resources)>> = Mutex::new(None);

#[derive(Clone, Copy, Default)]
struct Resources {
    user_us: i64,
    sys_us: i64,
    faults: i64,
}

impl Resources {
    fn now() -> Self {
        #[cfg(unix)]
        {
            let mut usage = std::mem::MaybeUninit::<libc::rusage>::uninit();
            // SAFETY: getrusage initializes the complete output on success.
            if unsafe { libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()) } == 0 {
                let usage = unsafe { usage.assume_init() };
                return Self {
                    user_us: usage.ru_utime.tv_sec as i64 * 1_000_000 + usage.ru_utime.tv_usec as i64,
                    sys_us: usage.ru_stime.tv_sec as i64 * 1_000_000 + usage.ru_stime.tv_usec as i64,
                    faults: usage.ru_minflt as i64,
                };
            }
        }
        Self::default()
    }
}

/// Whether marks are printed.
pub fn enabled() -> bool {
    memory_enabled() || std::env::var_os("FERROSCRIPT_LOAD_CPU").is_some()
}

/// Whether to inspect mappings and allocator statistics as well as timing.
pub fn memory_enabled() -> bool {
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
    if !enabled() {
        return;
    }
    let mut state = STATE.lock().unwrap();
    if state.is_none() {
        let now = Instant::now();
        *state = Some((now, now, Resources::now()));
    }
}

/// Reports the phase that just ended.
pub fn mark(phase: &str) {
    if !enabled() {
        return;
    }
    start();
    let mut state = STATE.lock().unwrap();
    let (begin, last, resources) = state.as_mut().unwrap();
    let now = Instant::now();
    let current = Resources::now();
    eprintln!(
        "ferroscript-load {phase:<18} {:9.3} ms total {:9.3} ms user {:8.3} ms sys {:8.3} ms minor faults {}",
        (now - *last).as_secs_f64() * 1e3,
        (now - *begin).as_secs_f64() * 1e3,
        (current.user_us - resources.user_us) as f64 / 1e3,
        (current.sys_us - resources.sys_us) as f64 / 1e3,
        current.faults - resources.faults,
    );
    if memory_enabled() {
        let (anon, file, peak) = resident();
        eprintln!(
            "ferroscript-load {phase:<18} {:9.1} ms  total {:9.1} ms  rss anon {:7.1} MiB file {:6.1} MiB  peak {:7.1} MiB",
            (now - *last).as_secs_f64() * 1e3,
            (now - *begin).as_secs_f64() * 1e3,
            anon as f64 / 1024.0,
            file as f64 / 1024.0,
            peak as f64 / 1024.0
        );
        if let Some([allocated, active, resident, metadata, retained]) = crate::native_allocator::memory_statistics() {
            eprintln!("ferroscript-load allocator bytes: allocated={allocated} active={active} resident={resident} metadata={metadata} retained_virtual={retained}");
        }
        snapshot(phase);
    }
    // Keep the diagnostic's /proc reads and reporting out of the next phase.
    *resources = Resources::now();
    *last = Instant::now();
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
        std::fs::write(directory.join(format!("{index:03}.phase")), phase)?;
        // Untimed read-again upper bounds between phase snapshots. Referenced
        // includes writes and shared-page activity; it is not a read counter.
        if std::env::var_os("FERROSCRIPT_LOAD_CLEAR_REFS").is_some() {
            std::fs::write("/proc/self/clear_refs", "1")?;
        }
        Ok(())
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
