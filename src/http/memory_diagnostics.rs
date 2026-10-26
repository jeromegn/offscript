//! Optional diagnostic wrapper around the selected native Rust allocator.
//! Counts outstanding Rust-requested bytes, excluding direct C allocations,
//! mmap regions, allocator bookkeeping/fragmentation and freed allocator caches.
use crate::native_allocator::NATIVE_ALLOCATOR;
use std::{
    alloc::{GlobalAlloc, Layout},
    sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
};

pub struct TrackingAllocator;
static ACTIVE: AtomicBool = AtomicBool::new(false);
static LIVE: AtomicU64 = AtomicU64::new(0);
static PEAK: AtomicU64 = AtomicU64::new(0);
static ALLOCS: AtomicU64 = AtomicU64::new(0);
static FREES: AtomicU64 = AtomicU64::new(0);
static REALLOCS: AtomicU64 = AtomicU64::new(0);

fn added(bytes: usize) {
    ACTIVE.store(true, Relaxed);
    let current = LIVE.fetch_add(bytes as u64, Relaxed) + bytes as u64;
    PEAK.fetch_max(current, Relaxed);
}

// SAFETY: every allocation operation is forwarded to the same backend. Counter
// updates allocate no memory; failed allocations leave outstanding bytes intact.
unsafe impl GlobalAlloc for TrackingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let pointer = unsafe { NATIVE_ALLOCATOR.alloc(layout) };
        if !pointer.is_null() {
            added(layout.size());
            ALLOCS.fetch_add(1, Relaxed);
        }
        pointer
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let pointer = unsafe { NATIVE_ALLOCATOR.alloc_zeroed(layout) };
        if !pointer.is_null() {
            added(layout.size());
            ALLOCS.fetch_add(1, Relaxed);
        }
        pointer
    }
    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        unsafe { NATIVE_ALLOCATOR.dealloc(pointer, layout) };
        LIVE.fetch_sub(layout.size() as u64, Relaxed);
        FREES.fetch_add(1, Relaxed);
    }
    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        let pointer = unsafe { NATIVE_ALLOCATOR.realloc(pointer, layout, size) };
        if !pointer.is_null() {
            if size >= layout.size() {
                added(size - layout.size());
            } else {
                LIVE.fetch_sub((layout.size() - size) as u64, Relaxed);
            }
            REALLOCS.fetch_add(1, Relaxed);
        }
        pointer
    }
}

pub(crate) fn snapshot() -> serde_json::Value {
    // Individual atomics are approximate while other threads allocate. The
    // driver samples after draining traffic, not during throughput comparison.
    let active = ACTIVE.load(Relaxed);
    let live = LIVE.load(Relaxed);
    let peak = PEAK.load(Relaxed);
    let allocations = ALLOCS.load(Relaxed);
    let deallocations = FREES.load(Relaxed);
    let reallocations = REALLOCS.load(Relaxed);
    serde_json::json!({"tracking_active": active, "live_requested_bytes": live,
        "peak_requested_bytes": peak, "allocations": allocations,
        "deallocations": deallocations, "reallocations": reallocations})
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn accounting_tracks_retention_across_growth_shrink_and_free() {
        let before = LIVE.load(Relaxed);
        let a = TrackingAllocator;
        unsafe {
            let layout = Layout::from_size_align(32, 8).unwrap();
            let p = a.alloc_zeroed(layout);
            assert!(!p.is_null());
            assert_eq!(*p, 0);
            *p = 42;
            assert_eq!(LIVE.load(Relaxed), before + 32);
            let p = a.realloc(p, layout, 128);
            assert!(!p.is_null());
            assert_eq!(*p, 42);
            assert_eq!(LIVE.load(Relaxed), before + 128);
            let p = a.realloc(p, Layout::from_size_align(128, 8).unwrap(), 16);
            assert!(!p.is_null());
            assert_eq!(*p, 42);
            assert_eq!(LIVE.load(Relaxed), before + 16);
            a.dealloc(p, Layout::from_size_align(16, 8).unwrap());
        }
        assert_eq!(LIVE.load(Relaxed), before);
    }
}
