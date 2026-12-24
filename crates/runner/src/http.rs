//! The ordinary HTTP worker, transport and outbound policy. Only whole
//! precompiled modules are available in this executable, so a worker can
//! never receive a tiered application or compile a replacement.
#![allow(dead_code)]

type TieredApplication = std::convert::Infallible;

#[cfg(feature = "http-memory-diagnostics")]
#[path = "../../../src/http/memory_diagnostics.rs"]
pub mod memory_diagnostics;
#[path = "../../../src/http/outbound.rs"]
pub(crate) mod outbound;
#[path = "../../../src/http/protocol.rs"]
mod protocol;
#[path = "../../../src/http/read_window.rs"]
mod read_window;
#[path = "../../../src/http/server.rs"]
mod server;
#[path = "../../../src/http/server_tls.rs"]
pub(crate) mod server_tls;
pub use server_tls::ServerTls;
#[path = "../../../src/http/session.rs"]
mod session;
#[path = "../../../src/embedding/trim.rs"]
mod shared_trim;

pub use server::{ServerConfig, start};

mod trim {
    use super::shared_trim::store_resident;
    pub(super) use super::shared_trim::{TrimLevel, TrimReport, reclaim_gc_memory};

    // The compact host has neither a compiler cache nor a dynamic arena.
    // Reclaim dead buffers and GC pages on this worker between turns only.
    pub(super) fn trim_memory(
        store: &mut wasmtime::Store<crate::host::Host>,
        runtime: wasmtime::Instance,
        level: TrimLevel,
    ) -> anyhow::Result<TrimReport> {
        let memory = runtime
            .get_memory(&mut *store, "memory")
            .ok_or_else(|| anyhow::anyhow!("runtime memory is missing"))?;
        let resident_before_bytes = store_resident(store, runtime);
        let gc_heap_bytes = reclaim_gc_memory(store, level, 0)?;
        let deaths = store.data().weak.get().cloned();
        let linear_memory_bytes = deaths.map_or(0, |deaths| {
            deaths.discard_linear_runs(|id| {
                crate::host::javascript::discard_linear_run(store, memory, id)
            })
        });
        Ok(TrimReport {
            gc_heap_bytes,
            linear_memory_bytes,
            resident_before_bytes,
            resident_after_bytes: store_resident(store, runtime),
            ..Default::default()
        })
    }
}
