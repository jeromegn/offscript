//! Ring-0 `node:net` & `node:tls` socket bindings (`offscript:node::{tcp_start, tcp_ctl}`).

use alloc::string::String;
use wasmtime::{AnyRef, Caller, Linker, Result, Rooted};

use crate::UnikernelHostState;

/// Per-store `node:net` / `node:tls` socket state.
#[derive(Default)]
pub struct NodeNetState {
    _next_id: u64,
}

impl NodeNetState {
    pub fn invalidate_for_resume(&mut self) {}
}

/// Link `offscript:node::{tcp_start, tcp_ctl}` imports when requested by a module.
pub fn link_node_tcp(
    linker: &mut Linker<UnikernelHostState>,
    wanted: &mut impl FnMut(&str, &str) -> bool,
) -> Result<()> {
    const N: &str = "offscript:node";
    if wanted(N, "tcp_start") {
        linker.func_wrap(
            N,
            "tcp_start",
            |mut caller: Caller<'_, UnikernelHostState>,
             _meta: Option<Rooted<AnyRef>>,
             _off: i32,
             _len: i32,
             _cb: Option<Rooted<AnyRef>>|
             -> f64 {
                caller
                    .data_mut()
                    .node
                    .set_last_error(String::from("ECONNREFUSED\nconnect ECONNREFUSED"));
                0.0
            },
        )?;
    }
    if wanted(N, "tcp_ctl") {
        linker.func_wrap(
            N,
            "tcp_ctl",
            |_op: i32,
             _id: f64,
             _data: Option<Rooted<AnyRef>>,
             _off: i32,
             _len: i32|
             -> i32 { 0 },
        )?;
    }
    Ok(())
}
