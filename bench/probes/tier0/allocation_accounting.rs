//! Opt-in requested-byte accounting. This includes Rust's global allocator,
//! not Wasmtime mappings or libc's retained/free arena capacity. Profiling is
//! intentionally separate from performance samples (atomics perturb allocation).
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::{Mutex, atomic::{AtomicBool, AtomicIsize, AtomicUsize, Ordering::Relaxed}};

struct Accounting;
#[global_allocator]
static ALLOCATOR: Accounting = Accounting;
static ENABLED: AtomicBool = AtomicBool::new(false);
static LIVE: AtomicIsize = AtomicIsize::new(0);
static PEAK: AtomicIsize = AtomicIsize::new(0);
static TRAFFIC: AtomicUsize = AtomicUsize::new(0);
static CALLS: AtomicUsize = AtomicUsize::new(0);
static ROWS: Mutex<Vec<(&'static str, bool, isize, isize, usize, usize)>> = Mutex::new(Vec::new());

fn add(bytes: usize) {
    TRAFFIC.fetch_add(bytes, Relaxed);
    CALLS.fetch_add(1, Relaxed);
    let live = LIVE.fetch_add(bytes as isize, Relaxed) + bytes as isize;
    PEAK.fetch_max(live, Relaxed);
}
unsafe impl GlobalAlloc for Accounting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() && ENABLED.load(Relaxed) { add(layout.size()); }
        ptr
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc_zeroed(layout) };
        if !ptr.is_null() && ENABLED.load(Relaxed) { add(layout.size()); }
        ptr
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if ENABLED.load(Relaxed) { LIVE.fetch_sub(layout.size() as isize, Relaxed); }
        unsafe { System.dealloc(ptr, layout) };
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        let result = unsafe { System.realloc(ptr, layout, size) };
        if !result.is_null() && ENABLED.load(Relaxed) {
            // Count the full requested new allocation as traffic; live capacity
            // changes by the delta. An in-place realloc need not copy bytes.
            LIVE.fetch_sub(layout.size() as isize, Relaxed);
            add(size);
        }
        result
    }
}
pub fn enable() {
    // Enable before runtime startup, never toggle while allocations are live.
    // Startup-owned allocations can predate main, so live bytes are relative
    // to this boundary rather than a complete process heap census.
    if std::env::var_os("PROBE_ALLOCATIONS").is_some() {
        ROWS.lock().unwrap().reserve(512);
        ENABLED.store(true, Relaxed);
    }
}
pub fn checkpoint(name: &'static str, start: bool) {
    if !ENABLED.load(Relaxed) { return; }
    let live = LIVE.load(Relaxed);
    let peak = PEAK.swap(live, Relaxed);
    let traffic = TRAFFIC.load(Relaxed);
    let calls = CALLS.load(Relaxed);
    ROWS.lock().unwrap().push((name, start, live, peak, traffic, calls));
}
pub fn report() -> serde_json::Value {
    if !ENABLED.load(Relaxed) { return serde_json::Value::Null; }
    let rows = std::mem::take(&mut *ROWS.lock().unwrap());
    serde_json::json!(rows.into_iter().map(|(name, start, live, peak, traffic, calls)|
        serde_json::json!({"name":name,"start":start,"live":live,
            "peak_since_previous":peak,"allocated":traffic,"calls":calls})).collect::<Vec<_>>())
}
