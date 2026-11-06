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
