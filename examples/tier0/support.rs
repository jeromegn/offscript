use anyhow::Result;
use ferroscript::embedding;
use wasmtime::{Caller, Engine, Linker};

#[derive(Default)]
pub struct Host {
    pub state: embedding::State,
    pub output: Vec<u8>,
    pub disk_cache: bool,
}
impl embedding::Host for Host {
    fn ferroscript(&self) -> &embedding::State {
        &self.state
    }
    fn ferroscript_mut(&mut self) -> &mut embedding::State {
        &mut self.state
    }
    fn runtime_charge(&mut self, _: usize) -> wasmtime::Result<()> {
        Ok(())
    }
    fn dynamic_disk_cache(&self) -> bool {
        self.disk_cache
    }
}
pub fn error(e: wasmtime::Error) -> anyhow::Error {
    anyhow::anyhow!("{e:#}")
}
pub fn linker(engine: &Engine) -> Result<Linker<Host>> {
    let mut linker = Linker::new(engine);
    embedding::link_page(&mut linker).map_err(error)?;
    linker
        .func_wrap(
            "wasi_snapshot_preview1",
            "fd_write",
            |mut caller: Caller<'_, Host>,
             _: i32,
             iovs: i32,
             n: i32,
             written: i32|
             -> wasmtime::Result<i32> {
                let memory = caller
                    .get_export("memory")
                    .and_then(|e| e.into_memory())
                    .ok_or_else(|| wasmtime::format_err!("memory"))?;
                let (data, host) = memory.data_and_store_mut(&mut caller);
                let original_len = host.output.len();
                for index in 0..n as usize {
                    let at = iovs as usize + index * 8;
                    let start = u32::from_le_bytes(data[at..at + 4].try_into().unwrap()) as usize;
                    let len = u32::from_le_bytes(data[at + 4..at + 8].try_into().unwrap()) as usize;
                    host.output.extend_from_slice(&data[start..start + len]);
                }
                let len = host.output.len() - original_len;
                memory.write(
                    &mut caller,
                    written as usize,
                    &(len as u32).to_le_bytes(),
                )?;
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
            |_: i32, n: i32, _: i32| -> wasmtime::Result<()> {
                wasmtime::ensure!(n == 0, "poll");
                Ok(())
            },
        )
        .map_err(error)?;
    linker
        .func_wrap(
            "wasi:clocks/monotonic-clock@0.2.1",
            "subscribe-duration",
            |_: i64| -> wasmtime::Result<i32> {
                wasmtime::bail!("timers unsupported in this probe")
            },
        )
        .map_err(error)?;
    Ok(linker)
}
