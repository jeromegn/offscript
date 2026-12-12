//! `#![no_std]` Ring-0 kernels for the Offscript unikernel host bridge
//! (`crates/unikernel-host`): the guest CSPRNG ([`csprng`]), hardware Web Crypto primitives
//! ([`hw_crypto`]) and `deflate`/`gzip` stream codecs ([`deflate`]).
//!
//! Kept apart from the bridge so the kernels build at full optimization while
//! the bridge's Wasmtime glue is size-optimized to keep the guest ELF inside
//! one 2 MiB hugepage (`crates/unikernel/Cargo.toml`).

#![no_std]

extern crate alloc;

pub mod csprng;
pub mod deflate;
pub mod hw_crypto;
#[cfg(feature = "password")]
pub mod password;

#[cfg(test)]
mod tests;
