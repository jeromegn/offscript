//! Persistent HTTP applications with guest-owned buffers and batched I/O commands.
mod allocation_profile;
mod bulk;
mod byte_storage;
mod codecs;
mod guest;
#[cfg(feature = "http-memory-diagnostics")]
pub mod memory_diagnostics;
mod packet;
#[cfg(all(test, feature = "http-quickjs"))]
mod pending_memory_profile;
pub mod prepared;
mod protocol;
mod read_window;
mod session;
mod url_collections;
mod url_host;
mod url_primitives;
pub use guest::compile as compile_http;
pub use protocol::Packet;
pub use session::{Session, SessionMetrics};

mod reference;
mod server;
pub use server::{EngineKind, Server, ServerConfig, start};
