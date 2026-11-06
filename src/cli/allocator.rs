//! Native allocation policy for the standalone CLI. Other executables keep
//! the shared allocator defaults; the embeddable library selects no allocator.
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

    // Cache small allocations on each thread, but return medium buffers to
    // their arena when freed. Preparation and Wasmtime loading otherwise keep
    // buffers above 4 KiB in idle thread caches through a small script's peak.
    // Live compiler scratch still follows its separate bounded warm policy.
    //
    // Keep multi-megabyte preparation buffers out of the small-allocation
    // arenas. Jemalloc's oversize arena releases these extents independently,
    // reducing both fragmentation and resident capacity after a cold script;
    // ordinary arenas retain one second of dirty-page reuse. Keep jemalloc's
    // default immediate muzzy-page decay, rather than a second delay after
    // dirty pages have already decayed.
    #[used]
    #[unsafe(export_name = "_rjem_malloc_conf")]
    static CONFIG: Config = Config(
        c"background_thread:true,dirty_decay_ms:1000,tcache_max:4096,oversize_threshold:4194304"
            .as_ptr(),
    );
}

/// The ELF loader consumes dynamic relocation records before entering main.
/// Discard only their complete file-backed pages; introspection can fault the
/// unchanged records back in, and lazy PLT relocations are a separate section.
/// This avoids retaining the loader's large input alongside the live runtime.
pub fn release_loader_metadata() {
    #[cfg(ferroscript_cli_startup_layout)]
    {
        unsafe extern "C" {
            static __ferroscript_rela_start: u8;
            static __ferroscript_rela_end: u8;
        }
        let page = rustix::param::page_size();
        let start = (&raw const __ferroscript_rela_start) as usize;
        let end = (&raw const __ferroscript_rela_end) as usize;
        let start = start.next_multiple_of(page);
        let end = end / page * page;
        if start < end {
            // SAFETY: the linker defines these bounds over the main image's
            // immutable .rela.dyn. Discarding read-only file pages preserves
            // their content and every virtual address, including loader refs.
            let _ = unsafe {
                rustix::mm::madvise(
                    start as *mut _,
                    end - start,
                    rustix::mm::Advice::LinuxDontNeed,
                )
            };
        }
    }
}
