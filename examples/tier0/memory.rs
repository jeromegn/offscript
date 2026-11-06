//! Diagnostic only: requested Rust heap bytes, separately from mapped memory
//! and allocator-retained pages. Matches tier0_prepare's System allocator.
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
static LIVE: AtomicUsize = AtomicUsize::new(0);
static TOTAL: AtomicUsize = AtomicUsize::new(0);
static CALLS: AtomicUsize = AtomicUsize::new(0);
struct Counting;
#[global_allocator]
static ALLOCATOR: Counting = Counting;
// SAFETY: every operation delegates to System with the original pointer and
// layout. Counters record successful allocations only, and allocate nothing.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            LIVE.fetch_add(layout.size(), Relaxed);
            TOTAL.fetch_add(layout.size(), Relaxed);
            CALLS.fetch_add(1, Relaxed);
        }
        ptr
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc_zeroed(layout) };
        if !ptr.is_null() {
            LIVE.fetch_add(layout.size(), Relaxed);
            TOTAL.fetch_add(layout.size(), Relaxed);
            CALLS.fetch_add(1, Relaxed);
        }
        ptr
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size(), Relaxed);
        unsafe { System.dealloc(ptr, layout) };
    }
    unsafe fn realloc(&self, ptr: *mut u8, old: Layout, size: usize) -> *mut u8 {
        let result = unsafe { System.realloc(ptr, old, size) };
        if !result.is_null() {
            LIVE.fetch_add(size, Relaxed);
            LIVE.fetch_sub(old.size(), Relaxed);
            TOTAL.fetch_add(size, Relaxed);
            CALLS.fetch_add(1, Relaxed);
        }
        result
    }
}
pub fn sample(phase: &str) {
    let (live, total, calls) = (LIVE.load(Relaxed), TOTAL.load(Relaxed), CALLS.load(Relaxed));
    let rollup = std::fs::read_to_string("/proc/self/smaps_rollup").unwrap_or_default();
    let field = |key: &str| rollup.lines().find_map(|s| s.strip_prefix(key))
        .and_then(|s| s.split_whitespace().next()?.parse::<usize>().ok()).unwrap_or(0);
    eprintln!("memory phase={phase:?} heap_live={live} heap_total={total} allocations={calls} rss_kib={} anon_kib={} private_dirty_kib={}",
        field("Rss:"), field("Anonymous:"), field("Private_Dirty:"));
    if phase == "unit dropped" && std::env::var_os("FERROSCRIPT_MEMORY_SMAPS_DIR").is_some() {
        mappings(phase);
    }
}

pub fn mappings(phase: &str) {
    let Ok(smaps) = std::fs::read_to_string("/proc/self/smaps") else { return };
    if let Some(directory) = std::env::var_os("FERROSCRIPT_MEMORY_SMAPS_DIR") {
        static INDEX: AtomicUsize = AtomicUsize::new(0);
        let index = INDEX.fetch_add(1, Relaxed);
        let directory = std::path::PathBuf::from(directory);
        let _ = std::fs::create_dir_all(&directory);
        let _ = std::fs::write(directory.join(format!("{index:03}.smaps")), &smaps);
        let _ = std::fs::write(directory.join(format!("{index:03}.phase")), phase);
    }
    let mut current = "[anonymous]".to_string();
    let mut totals = std::collections::BTreeMap::<String, usize>::new();
    for line in smaps.lines() {
        let fields: Vec<_> = line.split_whitespace().collect();
        if fields.len() >= 5 && fields[0].contains('-') {
            current = fields.get(5).unwrap_or(&"[anonymous]").to_string();
        } else if let Some(rss) = line.strip_prefix("Rss:").and_then(|s| s.split_whitespace().next()).and_then(|s| s.parse::<usize>().ok()) {
            *totals.entry(current.clone()).or_default() += rss;
        }
    }
    let mut totals: Vec<_> = totals.into_iter().collect();
    totals.sort_by_key(|(_, rss)| std::cmp::Reverse(*rss));
    totals.truncate(8);
    eprintln!("memory_mappings phase={phase:?} rss_kib={}", serde_json::to_string(&totals).unwrap());
}
