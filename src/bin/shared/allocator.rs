//! Install the native allocator in executables, not in the embeddable library.
#[cfg(not(feature = "http-memory-diagnostics"))]
#[global_allocator]
static ALLOCATOR: ferroscript::native_allocator::NativeAllocator =
    ferroscript::native_allocator::NATIVE_ALLOCATOR;

#[cfg(feature = "http-memory-diagnostics")]
#[global_allocator]
static ALLOCATOR: ferroscript::http::memory_diagnostics::TrackingAllocator =
    ferroscript::http::memory_diagnostics::TrackingAllocator;

// jemalloc reads this before main, potentially on the first Rust allocation.
// Export a C pointer, not a Rust slice/fat pointer. Environment overrides use
// _RJEM_MALLOC_CONF because the crate keeps jemalloc's C symbols prefixed.
#[cfg(all(feature = "jemalloc", target_os = "linux"))]
mod configuration {
    #[repr(transparent)]
    struct Config(*const std::ffi::c_char);
    // SAFETY: the pointer refers to immutable static, NUL-terminated storage.
    unsafe impl Sync for Config {}

    // Keep multi-megabyte preparation buffers out of the small-allocation
    // arenas. Jemalloc's oversize arena releases these extents independently,
    // reducing both fragmentation and resident capacity after a cold script;
    // ordinary arenas retain their bounded-time warm reuse policy.
    #[used]
    #[unsafe(export_name = "_rjem_malloc_conf")]
    static CONFIG: Config =
        Config(c"background_thread:true,max_background_threads:1,dirty_decay_ms:1000,muzzy_decay_ms:1000,oversize_threshold:4194304".as_ptr());
}
