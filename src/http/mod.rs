//! Persistent HTTP applications with guest-owned buffers and batched I/O commands.
mod allocation_profile;
mod bulk;
mod byte_storage;
mod codecs;
pub(crate) mod guest;
#[cfg(feature = "http-memory-diagnostics")]
pub mod memory_diagnostics;
pub(crate) mod outbound;
mod packet;
pub mod prepared;
pub(crate) mod tiered_modules;
mod protocol;
mod read_window;
mod session;
use crate::embedding as trim;
use prepared::TieredApplication;
pub use guest::compile as compile_http;
pub use protocol::Packet;
pub use session::{Session, SessionMetrics};

mod reference;
mod server;
pub(crate) mod server_tls;
pub use server_tls::ServerTls;
#[cfg(not(offscript_compact))]
#[doc(hidden)]
pub use server::start_node;
pub use server::{EngineKind, Server, ServerConfig, start, start_tiered};
