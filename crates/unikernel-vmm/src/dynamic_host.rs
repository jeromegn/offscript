//! Host-side dynamic compiler backend trait (`0x0500..=0x05ff`).
//!
//! Kept in `offscript-unikernel-vmm` as a zero-compiler-dependency trait so the
//! root `offscript` crate can implement it (`src/unikernel_dynamic.rs`) without
//! introducing a Cargo dependency cycle.

use offscript_unikernel_abi::{HostCallRequest, HostCallResponse};

/// Host-side compiler backend for Ring-0 dynamic code execution (`eval`,
/// `new Function`, dynamic ES modules `import()`, `--lazy`, and Tier-0 ->
/// Native Cranelift JIT tier-up).
pub trait DynamicCompilerBackend: Send {
    /// Handle a synchronous `HOST_OP_DYNAMIC_*` (`0x0500..=0x05ff`) call.
    ///
    /// Responses whose payload exceeds `SLOT2_HOST_RESP_LEN` (`1 MiB`) are
    /// automatically chunked by [`crate::host_capabilities::HostCapabilityState`]
    /// and served via `HOST_OP_DYNAMIC_READ_CHUNK`.
    fn handle_dynamic_call(
        &mut self,
        req: &HostCallRequest,
        req_bytes: &[u8],
    ) -> (HostCallResponse, Vec<u8>);

    /// Scrub all per-VM dynamic state (mirrored canonical names, loaded module
    /// sets, `import.meta.url` maps, per-VM dynamic lazy namespaces) so
    /// `WarmVm::reset_to_template` and cross-tenant hot-swaps have zero
    /// cross-tenant leakage. Content-addressed immutable `.cwasm` caches may
    /// remain warm.
    fn reset_vm_state(&mut self);
}
