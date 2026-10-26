use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};
use wasmtime::{Config, Engine, Inlining, Module};

// Count live Rust allocation requests, not process RSS. This excludes the
// allocator's retained free pages and Wasmtime's mmap-backed code/guest heaps.
struct CountLive;
static LIVE: AtomicUsize = AtomicUsize::new(0);

#[global_allocator]
static ALLOCATOR: CountLive = CountLive;

unsafe impl GlobalAlloc for CountLive {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            LIVE.fetch_add(layout.size(), Ordering::Relaxed);
        }
        ptr
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc_zeroed(layout) };
        if !ptr.is_null() {
            LIVE.fetch_add(layout.size(), Ordering::Relaxed);
        }
        ptr
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) };
        LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        let result = unsafe { System.realloc(ptr, layout, size) };
        if !result.is_null() {
            if size >= layout.size() {
                LIVE.fetch_add(size - layout.size(), Ordering::Relaxed);
            } else {
                LIVE.fetch_sub(layout.size() - size, Ordering::Relaxed);
            }
        }
        result
    }
}

fn retained(inlining: Inlining, functions: usize) -> usize {
    let mut source = String::from("(module\n");
    for i in 0..functions {
        // Export every function so none can disappear as unused. There are no
        // calls to inline: both settings generate the same scalar workload.
        source.push_str(&format!(
            "(func (export \"f{i}\") (param i32) (result i32) local.get 0\n"
        ));
        for step in 0..16 {
            source.push_str(&format!(
                "i32.const {} i32.xor i32.const 3 i32.mul\n",
                i + step
            ));
        }
        source.push_str(")\n");
    }
    source.push(')');
    let before = LIVE.load(Ordering::Relaxed);
    let mut config = Config::new();
    config.compiler_inlining(inlining);
    let engine = Engine::new(&config).unwrap();
    let module = Module::new(&engine, &source).unwrap();
    let bytes = LIVE.load(Ordering::Relaxed).saturating_sub(before);
    // Keep the Engine and compiled Module live through the measurement.
    std::hint::black_box((&engine, &module));
    bytes
}

#[test]
fn inlining_scratch_cache_does_not_scale_with_every_function() {
    // Warm process-wide compiler initialization before taking differences.
    retained(Inlining::No, 1);
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get());
    let small = (workers * 2).max(64);
    let large = small * 8;
    // Subtract the same-sized non-inlining module to account for necessary
    // module metadata, which legitimately scales with function count.
    let small_no = retained(Inlining::No, small);
    let small_yes = retained(Inlining::Yes, small);
    let large_no = retained(Inlining::No, large);
    let large_yes = retained(Inlining::Yes, large);
    let extra_small = small_yes.saturating_sub(small_no);
    let extra_large = large_yes.saturating_sub(large_no);
    eprintln!(
        "workers={workers}, functions={small}/{large}, extra live bytes={extra_small}/{extra_large}"
    );
    assert!(
        extra_large <= extra_small * 3 + 1024 * 1024,
        "inlining retains scratch proportional to module size: {extra_small} -> {extra_large} bytes"
    );
}
