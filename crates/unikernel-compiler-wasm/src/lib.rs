//! Self-hosted Offscript + Cranelift compiler for Ring-0 unikernels
//! (docs/unikernel-self-hosted-compiler.md).
//!
//! Built for `wasm32-wasip1` and precompiled once on the host into the shared
//! read-only Slot 0 `compiler.cwasm`. The Ring-0 guest
//! (`crates/unikernel-host/src/dynamic.rs`) instantiates it on its first
//! dynamic compile and sends it the exact `HOST_OP_DYNAMIC_*` requests it
//! would otherwise send to the KVM host over `HC_HOST_CALL`; the same
//! `OffscriptDynamicBackend` (`src/unikernel_dynamic.rs`) answers them here,
//! including the `x86_64-unknown-none` Cranelift `.cwasm` of every unit.
//!
//! Exports (all offsets are in this module's linear memory):
//! - `compiler_init(gc_heap_initial_bytes: i64, guest_flags: i32, eval_tier_threshold: i32) -> i32`
//! - `compiler_alloc(len: i32) -> i32`, `compiler_free(ptr: i32, len: i32)`
//! - `compiler_seed_runtime(manifest_ptr: i32, manifest_len: i32, wasm_ptr: i32, wasm_len: i32) -> i32`:
//!   the host's stored script runtime (`.manifest`, `.wasm`), so the compiler
//!   never rebuilds it; takes ownership of both `compiler_alloc` buffers.
//! - `compiler_reset_session()`: forget every per-VM session state.
//! - `compiler_set_lazy_descriptors(ptr: i32, len: i32) -> i32`
//! - `compiler_compile(req_ptr: i32, req_len: i32) -> i64`: the request is a
//!   [`REQUEST_HEADER`]-byte header (`op: u32, flags: u32, arg0: u64,
//!   arg1: u64, arg2: u64`, little-endian) followed by the request payload;
//!   the result is `ptr | len << 32` of the response payload, valid until
//!   the next call, and `compiler_status() -> i32` its `HostCallResponse::status`.

#[cfg(target_arch = "wasm32")]
mod exports;
#[cfg(target_arch = "wasm32")]
mod platform;

/// Bytes before the payload of a `compiler_compile` request.
pub const REQUEST_HEADER: usize = 32;

/// `ControlPage::flags` bits the guest forwards to `compiler_init`
/// (`offscript_unikernel_abi::{FLAG_LEGACY_GC_LAYOUT, FLAG_NO_INLINING,
/// FLAG_LEGACY_LINEAR_MEMORY}`).
pub const GUEST_FLAG_LEGACY_GC_LAYOUT: u32 = 1 << 0;
pub const GUEST_FLAG_NO_INLINING: u32 = 1 << 1;
pub const GUEST_FLAG_LEGACY_LINEAR_MEMORY: u32 = 1 << 2;
