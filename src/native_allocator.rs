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

/// Keep at most 64 MiB of this thread's dirty pages for immediate startup
/// reuse, and purge every other arena. If the reserve is larger or cannot be
/// measured, purge it too. Hosts must also release after startup or at idle.
/// The CLI routes buffers above 512 KiB to the separate oversize arena so
/// those large, short-lived buffers do not occupy the startup reserve.
pub fn release_unused_memory_for_startup() -> bool {
    #[cfg(all(feature = "jemalloc", target_os = "linux"))]
    {
        use std::ffi::{c_uint, c_void};
        let mut own: c_uint = 0;
        let mut count: c_uint = 0;
        let mut size = std::mem::size_of::<c_uint>();
        let mut mib = [0usize; 3];
        let mut mib_len = mib.len();
        // SAFETY: the control outputs have their documented sizes. The purge
        // MIB's second component is an arena index; no live allocation is freed.
        unsafe {
            if tikv_jemalloc_sys::mallctl(c"thread.arena".as_ptr(),
                (&mut own as *mut c_uint).cast::<c_void>(), &mut size,
                std::ptr::null_mut(), 0) != 0 { return false; }
            if tikv_jemalloc_sys::mallctl(c"arenas.narenas".as_ptr(),
                (&mut count as *mut c_uint).cast::<c_void>(), &mut size,
                std::ptr::null_mut(), 0) != 0 { return false; }
            if tikv_jemalloc_sys::mallctlnametomib(c"arena.0.purge".as_ptr(),
                mib.as_mut_ptr(), &mut mib_len) != 0 { return false; }
            let mut epoch = 1u64;
            let mut epoch_size = std::mem::size_of_val(&epoch);
            if tikv_jemalloc_sys::mallctl(c"epoch".as_ptr(),
                (&mut epoch as *mut u64).cast::<c_void>(), &mut epoch_size,
                (&mut 1u64 as *mut u64).cast::<c_void>(), epoch_size) != 0 {
                return release_all_unused_memory();
            }
            let mut dirty_mib = [0usize; 4];
            let mut dirty_len = dirty_mib.len();
            let mut dirty = 0usize;
            let mut dirty_size = std::mem::size_of_val(&dirty);
            if tikv_jemalloc_sys::mallctlnametomib(c"stats.arenas.0.pdirty".as_ptr(),
                dirty_mib.as_mut_ptr(), &mut dirty_len) != 0 {
                return release_all_unused_memory();
            }
            dirty_mib[2] = own as usize;
            if tikv_jemalloc_sys::mallctlbymib(dirty_mib.as_ptr(), dirty_len,
                (&mut dirty as *mut usize).cast::<c_void>(), &mut dirty_size,
                std::ptr::null_mut(), 0) != 0
                || dirty > (64 << 20) / rustix::param::page_size() {
                return release_all_unused_memory();
            }
            let mut released = false;
            for arena in 0..count {
                if arena == own { continue; }
                mib[1] = arena as usize;
                // Uninitialized arenas have no pages to release.
                released |= tikv_jemalloc_sys::mallctlbymib(mib.as_ptr(), mib_len,
                    std::ptr::null_mut(), std::ptr::null_mut(),
                    std::ptr::null_mut(), 0) == 0;
            }
            released
        }
    }
    #[cfg(not(all(feature = "jemalloc", target_os = "linux")))]
    { false }
}
