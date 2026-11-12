//! Native allocation backend used by the Ferroscript executables.
//! The library leaves global allocator selection to its embedding application.

/// Configure glibc for phase reuse during source-cold preparation. This favors
/// the reusable heap for medium buffers, leaves trimming and top padding alone,
/// and lets buffers above 4 MiB use mmap. It does not select a global allocator.
/// Returns false on other platforms, if the host configures thresholds or malloc
/// tunables through the environment, or if glibc rejects the setting. Prefixed
/// jemalloc is unaffected.
///
/// This changes a process-wide policy and disables glibc's adaptive mmap
/// threshold. Hosts should measure their own allocation patterns before use.
///
/// # Safety
///
/// Call during single-threaded process startup, before spawning any threads.
/// glibc documents mallopt as MT-Unsafe; serializing Ferroscript initializers
/// cannot protect unrelated host allocations or allocator-policy changes.
pub unsafe fn configure_system_allocator_for_preparation() -> bool {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        // Preserve explicit glibc environment policies. Programmatic policies
        // remain the host's responsibility; this function is strictly opt-in.
        if std::env::var_os("MALLOC_MMAP_THRESHOLD_").is_some()
            || std::env::var_os("MALLOC_TRIM_THRESHOLD_").is_some()
            || std::env::var_os("GLIBC_TUNABLES").is_some_and(|value| {
                value.as_encoded_bytes().split(|&byte| byte == b':').any(|setting| {
                    setting.starts_with(b"glibc.malloc.")
                })
            })
        {
            return false;
        }
        unsafe extern "C" {
            fn mallopt(parameter: std::ffi::c_int, value: std::ffi::c_int) -> std::ffi::c_int;
        }
        // SAFETY: the caller guarantees single-threaded startup. -3 is glibc's
        // M_MMAP_THRESHOLD and 4 MiB is a valid positive threshold.
        unsafe { mallopt(-3, 4 << 20) != 0 }
    }
    #[cfg(not(all(target_os = "linux", target_env = "gnu")))]
    { false }
}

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

/// Return unused glibc heap pages at a preparation or idle boundary.
/// This does not change allocator tuning or free live allocations. It also
/// works for embedders using Rust's system allocator when the library was built
/// with the `jemalloc` feature: allocator selection belongs to the executable.
/// Jemalloc-owned pages are unaffected; use its explicit purge or background decay.
/// Returns false on other platforms or when glibc has no pages to release.
pub fn release_system_unused_memory() -> bool {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        unsafe extern "C" {
            fn malloc_trim(pad: usize) -> std::ffi::c_int;
        }
        // SAFETY: glibc synchronizes its arenas internally. Only wholly unused
        // pages are discarded, including pages in other threads' arenas.
        unsafe { malloc_trim(0) != 0 }
    }
    #[cfg(not(all(target_os = "linux", target_env = "gnu")))]
    { false }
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

/// Start or stop jemalloc's background thread, which purges dirty pages as
/// they decay so an idle process returns memory without allocating. A short
/// command avoids its overhead; long-lived commands (`serve`, `repl`) opt in.
/// Returns true on success, false if unsupported or rejected by the allocator.
pub fn set_background_thread(enabled: bool) -> bool {
    #[cfg(all(feature = "jemalloc", target_os = "linux"))]
    {
        let mut value = enabled;
        // SAFETY: `background_thread` takes a bool written from valid storage
        // of exactly that size; it has no output.
        unsafe {
            tikv_jemalloc_sys::mallctl(
                c"background_thread".as_ptr(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                (&mut value as *mut bool).cast(),
                std::mem::size_of::<bool>(),
            ) == 0
        }
    }
    #[cfg(not(all(feature = "jemalloc", target_os = "linux")))]
    { let _ = enabled; false }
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

/// Opt-in process-wide allocator purge accounting. The engine's Store trim
/// never calls this: allocator ownership belongs to the embedding executable.
#[derive(Clone, Debug, serde::Serialize)]
pub struct AllocatorPurgeReport {
    pub supported: bool,
    /// jemalloc control success; glibc reports whether it returned any memory.
    pub purge_result: bool,
    /// jemalloc resident statistics, excluding Wasmtime direct mappings.
    /// None when jemalloc statistics are unavailable, and with the system
    /// allocator, whose per-process ownership is unknown.
    pub resident_before_bytes: Option<usize>,
    pub resident_after_bytes: Option<usize>,
    pub resident_released_bytes: Option<usize>,
}

/// Only for hosts using NATIVE_ALLOCATOR from this build. Purge after the
/// engine trim, so freed caches can be returned too. Includes the oversize
/// arena; other threads' thread caches are not forcibly drained.
pub fn purge_unused_memory() -> AllocatorPurgeReport {
    let before = memory_statistics().map(|s| s[2]);
    let supported = cfg!(all(feature = "jemalloc", target_os = "linux")) || GLIBC_TRIM_SUPPORTED;
    let purge_result = if cfg!(all(feature = "jemalloc", target_os = "linux")) {
        release_all_unused_memory()
    } else { release_system_unused_memory() };
    let after = memory_statistics().map(|s| s[2]);
    AllocatorPurgeReport { supported, purge_result, resident_before_bytes: before,
        resident_after_bytes: after, resident_released_bytes: before.zip(after).map(|(a,b)| a.saturating_sub(b)) }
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

#[cfg(all(test, feature = "jemalloc", target_os = "linux"))]
mod tests {
    #[test]
    fn background_thread_can_be_enabled_after_startup() {
        fn enabled() -> bool {
            let mut value = false;
            let mut size = std::mem::size_of_val(&value);
            // SAFETY: background_thread reads a bool into correctly sized storage.
            let result = unsafe {
                tikv_jemalloc_sys::mallctl(
                    c"background_thread".as_ptr(),
                    (&mut value as *mut bool).cast(),
                    &mut size,
                    std::ptr::null_mut(),
                    0,
                )
            };
            assert_eq!(result, 0);
            assert_eq!(size, std::mem::size_of::<bool>());
            value
        }
        let original = enabled();
        assert!(super::set_background_thread(false));
        assert!(!enabled());
        assert!(super::set_background_thread(true));
        assert!(enabled());
        assert!(super::set_background_thread(original));
    }
}
