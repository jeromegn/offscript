use super::error;
use crate::{embedding, units};
use anyhow::Result;
use wasmtime::{Caller, Engine, Linker, ResourceLimiter, Trap};

pub(super) struct Host {
    state: embedding::State,
    pub(super) memory_limit: usize,
    denied_growth: usize,
    charged: usize,
    console: usize,
    eval: bool,
    pub(super) output: Vec<u8>,
}
impl Host {
    pub(super) fn new(heap: usize, console: usize, eval: bool) -> Self {
        Self {
            state: Default::default(),
            // Wasmtime applies this per-memory limit to GC growth too.
            memory_limit: heap.max(64 << 20),
            denied_growth: 0,
            eval,
            console,
            charged: 0,
            output: Vec::new(),
        }
    }

    pub(super) fn begin_turn(&mut self) {
        self.charged = 0;
        self.denied_growth = 0;
        self.output.clear();
    }

    #[cold]
    pub(super) fn guest_error(&self, cause: wasmtime::Error) -> anyhow::Error {
        // A Rust allocation failure in a guest can surface as unreachable.
        // The denial is evidence from this turn, not proof of the cause.
        if self.denied_growth != 0
            && matches!(
                cause.downcast_ref::<Trap>(),
                Some(Trap::UnreachableCodeReached)
            )
        {
            return anyhow::anyhow!(
                "sandbox denied memory growth to {} bytes this turn (limit {} bytes per memory): {cause:#}",
                self.denied_growth,
                self.memory_limit,
            );
        }
        error(cause)
    }
}

impl ResourceLimiter for Host {
    fn memory_growing(
        &mut self,
        _current: usize,
        desired: usize,
        maximum: Option<usize>,
    ) -> wasmtime::Result<bool> {
        if desired > self.memory_limit {
            // Return -1 to the guest. ArrayBuffers can fall back to GC storage.
            self.denied_growth = desired;
            return Ok(false);
        }
        Ok(maximum.is_none_or(|max| desired <= max))
    }

    fn table_growing(
        &mut self,
        _current: usize,
        desired: usize,
        maximum: Option<usize>,
    ) -> wasmtime::Result<bool> {
        Ok(desired <= 100_000 && maximum.is_none_or(|max| desired <= max))
    }

    fn memories(&self) -> usize {
        // The runtime reserves five slots at startup.
        8
    }
}
impl embedding::Host for Host {
    fn offscript(&self) -> &embedding::State {
        &self.state
    }
    fn offscript_mut(&mut self) -> &mut embedding::State {
        &mut self.state
    }
    fn runtime_charge(&mut self, bytes: usize) -> wasmtime::Result<()> {
        self.charged = self.charged.saturating_add(bytes);
        wasmtime::ensure!(self.charged <= 64 << 20, "host charge budget exceeded");
        Ok(())
    }
    fn allow_dynamic(&self, _: embedding::RealmId, kind: units::DynamicKind) -> bool {
        use units::DynamicKind::*;
        self.eval
            && matches!(
                kind,
                Function | Generator | AsyncFunction | AsyncGenerator | Eval | DirectEval
            )
    }
    fn allow_web_assembly(&self, _: embedding::RealmId) -> bool {
        false
    }
    fn allow_local_fetch(&self, _: embedding::RealmId, _: &str) -> bool {
        false
    }
    fn dynamic_disk_cache(&self) -> bool {
        false
    }
    fn module_cache(&self) -> bool {
        false
    }
    fn share_tier_up_history(&self) -> bool {
        false
    }
}

pub(super) fn linker(engine: &Engine) -> Result<Linker<Host>> {
    let mut linker = Linker::new(engine);
    embedding::link_page(&mut linker).map_err(error)?;
    // Cap console output per turn. Allocate only if the plugin writes.
    linker
        .func_wrap(
            "wasi_snapshot_preview1",
            "fd_write",
            |mut caller: Caller<'_, Host>,
             fd: i32,
             iovs: u32,
             count: u32,
             written: u32|
             -> wasmtime::Result<i32> {
                wasmtime::ensure!(matches!(fd, 1 | 2) && count <= 1024, "invalid write");
                let memory = caller
                    .get_cached_export(export_key!("memory"))
                    .and_then(|e| e.into_memory())
                    .ok_or_else(|| wasmtime::format_err!("missing memory"))?;
                let (data, host) = memory.data_and_store_mut(&mut caller);
                let start = iovs as usize;
                let vectors = data
                    .get(start..start + 8 * count as usize)
                    .ok_or_else(|| wasmtime::format_err!("invalid iovecs"))?;
                let mut total = 0u32;
                for entry in vectors.chunks_exact(8) {
                    let ptr = u32::from_le_bytes(entry[..4].try_into().unwrap()) as usize;
                    let n = u32::from_le_bytes(entry[4..].try_into().unwrap());
                    let bytes = data
                        .get(ptr..ptr + n as usize)
                        .ok_or_else(|| wasmtime::format_err!("invalid console write"))?;
                    let keep = bytes.len().min(host.console - host.output.len());
                    host.output.extend_from_slice(&bytes[..keep]);
                    total = total
                        .checked_add(n)
                        .ok_or_else(|| wasmtime::format_err!("write overflow"))?;
                }
                memory.write(&mut caller, written as usize, &total.to_le_bytes())?;
                Ok(0)
            },
        )
        .map_err(error)?;
    linker
        .func_wrap(
            "wasi_snapshot_preview1",
            "proc_exit",
            |code: i32| -> wasmtime::Result<()> { wasmtime::bail!("proc_exit {code}") },
        )
        .map_err(error)?;
    linker
        .func_wrap(
            "wasi:io/poll@0.2.1",
            "poll",
            |_: i32, count: i32, _: i32| -> wasmtime::Result<()> {
                wasmtime::ensure!(count == 0, "poll unsupported");
                Ok(())
            },
        )
        .map_err(error)?;
    linker
        .func_wrap(
            "wasi:clocks/monotonic-clock@0.2.1",
            "subscribe-duration",
            |_: i64| -> wasmtime::Result<i32> { wasmtime::bail!("timers unsupported") },
        )
        .map_err(error)?;
    Ok(linker)
}
