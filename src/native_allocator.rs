//! Native allocation backend used by the Ferroscript executables.
//! The library leaves global allocator selection to its embedding application.

#[cfg(all(feature = "jemalloc", target_os = "linux"))]
pub use tikv_jemallocator::Jemalloc as NativeAllocator;
#[cfg(all(feature = "jemalloc", target_os = "linux"))]
pub const NATIVE_ALLOCATOR: NativeAllocator = tikv_jemallocator::Jemalloc;

#[cfg(not(all(feature = "jemalloc", target_os = "linux")))]
pub use std::alloc::System as NativeAllocator;
#[cfg(not(all(feature = "jemalloc", target_os = "linux")))]
pub const NATIVE_ALLOCATOR: NativeAllocator = std::alloc::System;

/// The glibc-only diagnostic cannot release Rust allocations owned by jemalloc.
pub const GLIBC_TRIM_SUPPORTED: bool = cfg!(all(
    target_os = "linux",
    target_env = "gnu",
    not(feature = "jemalloc")
));

/// Approximate process-wide jemalloc accounting, for opt-in load diagnostics.
/// This excludes Wasmtime's direct mappings and does not identify owners of
/// live allocations. Refreshing the epoch is deliberately off the hot path.
pub(crate) fn memory_statistics() -> Option<[usize; 5]> {
    #[cfg(all(feature = "jemalloc", target_os = "linux"))]
    {
        use std::ffi::c_void;
        let mut epoch = 1u64;
        let mut epoch_size = std::mem::size_of_val(&epoch);
        // SAFETY: every mallctl argument points to storage of the documented
        // control's type, and the constant names are NUL-terminated.
        unsafe {
            if tikv_jemalloc_sys::mallctl(c"epoch".as_ptr(),
                (&mut epoch as *mut u64).cast::<c_void>(), &mut epoch_size,
                (&mut 1u64 as *mut u64).cast::<c_void>(), epoch_size) != 0 {
                return None;
            }
            let mut values = [0usize; 5];
            for (value, name) in values.iter_mut().zip([
                c"stats.allocated", c"stats.active", c"stats.resident",
                c"stats.metadata", c"stats.retained",
            ]) {
                let mut size = std::mem::size_of::<usize>();
                if tikv_jemalloc_sys::mallctl(name.as_ptr(),
                    (value as *mut usize).cast::<c_void>(), &mut size,
                    std::ptr::null_mut(), 0) != 0 { return None; }
            }
            Some(values)
        }
    }
    #[cfg(not(all(feature = "jemalloc", target_os = "linux")))]
    { None }
}

/// Release unused pages held by this thread's native allocation arena.
/// Live buffers and other threads' caches remain owned by their callers.
/// Returns false when this backend does not support an explicit release.
pub fn release_unused_memory() -> bool {
    #[cfg(all(feature = "jemalloc", target_os = "linux"))]
    {
        use std::ffi::{c_uint, c_void};
        let mut arena: c_uint = 0;
        let mut size = std::mem::size_of_val(&arena);
        // SAFETY: mallctl receives correctly sized writable storage for its
        // unsigned arena index. The other controls have no input or output.
        unsafe {
            if tikv_jemalloc_sys::mallctl(c"thread.arena".as_ptr(),
                (&mut arena as *mut c_uint).cast::<c_void>(), &mut size,
                std::ptr::null_mut(), 0) != 0 { return false; }
            let name = format!("arena.{arena}.purge\0");
            tikv_jemalloc_sys::mallctl(name.as_ptr().cast(), std::ptr::null_mut(),
                std::ptr::null_mut(), std::ptr::null_mut(), 0) == 0
        }
    }
    #[cfg(not(all(feature = "jemalloc", target_os = "linux")))]
    { false }
}

/// Release unused pages from every jemalloc arena, including the shared
/// oversize arena. Use at an explicit process-wide preparation/idle boundary;
/// other threads' live buffers and caches remain owned by their callers.
pub fn release_all_unused_memory() -> bool {
    #[cfg(all(feature = "jemalloc", target_os = "linux"))]
    {
        // MALLCTL_ARENAS_ALL is 4096 in jemalloc's public header. The Rust
        // sys crate does not export that macro. Unlike thread.arena, this
        // sentinel includes the dedicated arena for oversized allocations.
        // SAFETY: purge has no input or output storage and never frees live
        // allocations, including those held by another compiler thread.
        unsafe {
            tikv_jemalloc_sys::mallctl(c"arena.4096.purge".as_ptr(),
                std::ptr::null_mut(), std::ptr::null_mut(),
                std::ptr::null_mut(), 0) == 0
        }
    }
    #[cfg(not(all(feature = "jemalloc", target_os = "linux")))]
    { false }
}
