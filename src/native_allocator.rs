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
