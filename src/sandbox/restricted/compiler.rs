//! One prelinked frontend, a fresh store per compile. The only WASI streams
//! are the two input slices and separate bytecode and diagnostic buffers.

use super::{CompileLimits, LimitError, error};
use anyhow::{Context, Result};
use rand::{
    RngCore, SeedableRng,
    rngs::{OsRng, StdRng},
};
use std::sync::Arc;
#[cfg(test)]
use wasmtime::Engine;
use wasmtime::{Caller, InstancePre, Linker, Module, ResourceLimiter, Store};

pub(in crate::sandbox) struct Compiler {
    pre: InstancePre<Io>,
}

impl Compiler {
    pub(in crate::sandbox) fn new(module: Module) -> Result<Self> {
        let mut linker = Linker::new(module.engine());
        link(&mut linker).map_err(error)?;
        let pre = linker.instantiate_pre(&module).map_err(error)?;
        Ok(Self { pre })
    }

    pub(in crate::sandbox) fn module(&self) -> &Module {
        self.pre.module()
    }

    pub(in crate::sandbox) fn prepare(
        &self,
        names: &Arc<[u8]>,
        source: Vec<u8>,
        limits: &CompileLimits,
        ticks: u64,
    ) -> Result<Vec<u8>> {
        let io = Io {
            names: names.clone(),
            source,
            cursor: 0,
            bytecode: Vec::new(),
            diagnostics: Vec::new(),
            bytecode_limit: limits.bytecode_bytes,
            diagnostic_limit: limits.diagnostic_bytes,
            memory_limit: limits.memory_bytes,
            remaining: limits.host_bytes,
            // Rust's hash maps need a seed. No syscall during random_get.
            rng: StdRng::from_rng(OsRng).context("seeding compiler")?,
        };
        let mut store = Store::new(self.pre.module().engine(), io);
        store.limiter(|io| io);
        store.set_fuel(limits.fuel).map_err(error)?;
        store.set_epoch_deadline(ticks);
        let instance = self.pre.instantiate(&mut store).map_err(error)?;
        let status = instance
            .get_typed_func::<(), i32>(&mut store, "offscript_check")
            .map_err(error)?
            .call(&mut store, ())
            .map_err(error)?;
        let io = store.into_data();
        if status != 0 {
            let message =
                String::from_utf8(io.diagnostics).context("invalid compiler diagnostic")?;
            anyhow::bail!("compiler failed ({status}): {}", message.trim());
        }
        Ok(io.bytecode)
    }
}

struct Io {
    names: Arc<[u8]>,
    source: Vec<u8>,
    cursor: usize,
    bytecode: Vec<u8>,
    diagnostics: Vec<u8>,
    bytecode_limit: usize,
    diagnostic_limit: usize,
    memory_limit: usize,
    remaining: usize,
    rng: StdRng,
}

impl ResourceLimiter for Io {
    fn memory_growing(
        &mut self,
        _: usize,
        desired: usize,
        maximum: Option<usize>,
    ) -> wasmtime::Result<bool> {
        if desired > self.memory_limit || maximum.is_some_and(|max| desired > max) {
            return Err(LimitError::CompilerMemory.into());
        }
        Ok(true)
    }

    fn memory_grow_failed(&mut self, _: wasmtime::Error) -> wasmtime::Result<()> {
        Err(LimitError::CompilerMemory.into())
    }

    fn table_growing(
        &mut self,
        _: usize,
        desired: usize,
        maximum: Option<usize>,
    ) -> wasmtime::Result<bool> {
        if desired > 65_536 || maximum.is_some_and(|max| desired > max) {
            return Err(LimitError::Table.into());
        }
        Ok(true)
    }

    fn instances(&self) -> usize {
        1
    }
    fn memories(&self) -> usize {
        1
    }
    fn tables(&self) -> usize {
        1
    }
}

impl Io {
    fn charge(&mut self, n: usize) -> wasmtime::Result<()> {
        self.remaining = self.remaining.checked_sub(n).ok_or(LimitError::HostWork)?;
        Ok(())
    }

    // Short reads at the boundary avoid joining the immutable name table
    // and the source. Release the host's source as soon as stdin is drained.
    fn read(&mut self, dst: &mut [u8]) -> wasmtime::Result<usize> {
        let input = if self.cursor < self.names.len() {
            &self.names[self.cursor..]
        } else {
            &self.source[self.cursor - self.names.len()..]
        };
        let n = dst.len().min(input.len());
        self.remaining = self.remaining.checked_sub(n).ok_or(LimitError::HostWork)?;
        dst[..n].copy_from_slice(&input[..n]);
        self.cursor += n;
        if self.cursor == self.names.len() + self.source.len() {
            self.source = Vec::new();
            self.cursor = self.names.len();
        }
        Ok(n)
    }

    fn write(&mut self, fd: u32, src: &[u8]) -> wasmtime::Result<()> {
        self.charge(src.len())?;
        let (out, limit, cause) = if fd == 1 {
            (
                &mut self.bytecode,
                self.bytecode_limit,
                LimitError::Bytecode,
            )
        } else {
            (
                &mut self.diagnostics,
                self.diagnostic_limit,
                LimitError::Diagnostics,
            )
        };
        let len = out
            .len()
            .checked_add(src.len())
            .filter(|n| *n <= limit)
            .ok_or(cause)?;
        if len > out.capacity() {
            // Bound retained capacity even for many small, fragmented writes.
            let next = len.max(out.capacity().saturating_mul(2)).min(limit);
            out.try_reserve_exact(next - out.len())
                .map_err(|_| LimitError::CompilerMemory)?;
        }
        out.extend_from_slice(src);
        Ok(())
    }
}

fn view<'a>(caller: &'a mut Caller<'_, Io>) -> wasmtime::Result<(&'a mut [u8], &'a mut Io)> {
    let memory = caller
        .get_cached_export(export_key!("memory"))
        .and_then(|e| e.into_memory())
        .ok_or_else(|| wasmtime::format_err!("missing compiler memory"))?;
    Ok(memory.data_and_store_mut(caller))
}

fn buffer(data: &mut [u8], offset: u32, len: usize) -> wasmtime::Result<&mut [u8]> {
    data.get_mut(offset as usize..)
        .and_then(|s| s.get_mut(..len))
        .ok_or_else(|| wasmtime::format_err!("invalid compiler memory range"))
}

const BAD_FD: i32 = 8;
const NO_ENTRY: i32 = 44;
// Bound the work between Wasm fuel and epoch checks. WASI permits short I/O.
const MAX_TRANSFER: usize = 64 << 10;

fn transfer<const WRITE: bool>(
    mut caller: Caller<'_, Io>,
    fd: u32,
    vectors: u32,
    count: u32,
    result: u32,
) -> wasmtime::Result<i32> {
    if (WRITE && !matches!(fd, 1 | 2)) || (!WRITE && fd != 0) {
        return Ok(BAD_FD);
    }
    wasmtime::ensure!(count <= 1024, "too many compiler I/O vectors");
    let (data, io) = view(&mut caller)?;
    io.charge(4 + count as usize * 8)?;
    buffer(data, result, 4)?;
    let mut total = 0;
    for i in 0..count {
        let at = vectors
            .checked_add(i * 8)
            .ok_or_else(|| wasmtime::format_err!("invalid compiler I/O vector"))?;
        let vector = buffer(data, at, 8)?;
        let ptr = u32::from_le_bytes(vector[..4].try_into()?);
        let len = u32::from_le_bytes(vector[4..].try_into()?) as usize;
        let bytes = &mut buffer(data, ptr, len)?[..len.min(MAX_TRANSFER - total)];
        let n = if WRITE {
            io.write(fd, bytes)?;
            bytes.len()
        } else {
            io.read(bytes)?
        };
        total += n;
        if n < len || total == MAX_TRANSFER {
            break;
        }
    }
    buffer(data, result, 4)?.copy_from_slice(&(total as u32).to_le_bytes());
    Ok(0)
}

fn link(linker: &mut Linker<Io>) -> wasmtime::Result<()> {
    const WASI: &str = "wasi_snapshot_preview1";
    linker.func_wrap(WASI, "fd_read", transfer::<false>)?;
    linker.func_wrap(WASI, "fd_write", transfer::<true>)?;
    linker.func_wrap(
        WASI,
        "random_get",
        |mut caller: Caller<'_, Io>, ptr: u32, len: u32| -> wasmtime::Result<i32> {
            let (data, io) = view(&mut caller)?;
            wasmtime::ensure!(
                len as usize <= MAX_TRANSFER,
                "compiler random request too large"
            );
            io.charge(len as usize)?;
            io.rng.fill_bytes(buffer(data, ptr, len as usize)?);
            Ok(0)
        },
    )?;
    linker.func_wrap(
        WASI,
        "environ_sizes_get",
        |mut caller: Caller<'_, Io>, count: u32, size: u32| -> wasmtime::Result<i32> {
            let (data, io) = view(&mut caller)?;
            io.charge(8)?;
            buffer(data, count, 4)?.fill(0);
            buffer(data, size, 4)?.fill(0);
            Ok(0)
        },
    )?;
    linker.func_wrap(WASI, "environ_get", |_: i32, _: i32| 0)?;
    linker.func_wrap(
        WASI,
        "clock_time_get",
        |mut caller: Caller<'_, Io>, _: i32, _: i64, ptr: u32| -> wasmtime::Result<i32> {
            let (data, io) = view(&mut caller)?;
            io.charge(8)?;
            buffer(data, ptr, 8)?.fill(0);
            Ok(0)
        },
    )?;
    linker.func_wrap(WASI, "sched_yield", || 0)?;
    linker.func_wrap(WASI, "proc_exit", |code: i32| -> wasmtime::Result<()> {
        wasmtime::bail!("compiler exited ({code})")
    })?;
    linker.func_wrap(WASI, "fd_close", |_: i32| BAD_FD)?;
    linker.func_wrap(WASI, "fd_fdstat_get", |_: i32, _: i32| BAD_FD)?;
    linker.func_wrap(WASI, "fd_filestat_get", |_: i32, _: i32| BAD_FD)?;
    linker.func_wrap(WASI, "fd_prestat_get", |_: i32, _: i32| BAD_FD)?;
    linker.func_wrap(WASI, "fd_prestat_dir_name", |_: i32, _: i32, _: i32| BAD_FD)?;
    linker.func_wrap(
        WASI,
        "path_open",
        |_: i32, _: i32, _: i32, _: i32, _: i32, _: i64, _: i64, _: i32, _: i32| NO_ENTRY,
    )?;
    linker.func_wrap(
        WASI,
        "path_rename",
        |_: i32, _: i32, _: i32, _: i32, _: i32, _: i32| NO_ENTRY,
    )?;
    linker.func_wrap(WASI, "path_unlink_file", |_: i32, _: i32, _: i32| NO_ENTRY)?;
    Ok(())
}

#[test]
fn compiler_io_rejects_invalid_guest_ranges() -> Result<()> {
    let engine = Engine::new(wasmtime::Config::new().consume_fuel(true)).map_err(error)?;
    // Read the fd_write arguments and its single iovec from stdin. A valid
    // vector echoes all five words. Each call must get a fresh store.
    let module = Module::new(
        &engine,
        r#"(module
        (import "wasi_snapshot_preview1" "fd_read"
            (func $read (param i32 i32 i32 i32) (result i32)))
        (import "wasi_snapshot_preview1" "fd_write"
            (func $write (param i32 i32 i32 i32) (result i32)))
        (memory (export "memory") 1)
        (func (export "offscript_check") (result i32)
            (i32.store (i32.const 52) (i32.const 20))
            (drop (call $read (i32.const 0) (i32.const 48) (i32.const 1) (i32.const 32)))
            (call $write (i32.const 1) (i32.load (i32.const 0))
                (i32.load (i32.const 4)) (i32.load (i32.const 8)))))"#,
    )
    .map_err(error)?;
    let compiler = Compiler::new(module)?;
    let run = |words: [u32; 5]| {
        let bytes = words.into_iter().flat_map(u32::to_le_bytes).collect();
        compiler.prepare(&Arc::from([]), bytes, &CompileLimits::default(), 1)
    };
    for invalid in [
        [u32::MAX, 1, 32, 0, 20],
        [12, u32::MAX, 32, 0, 20],
        [12, 1, 65_535, 0, 20],
        [12, 1, 32, u32::MAX, 20],
        [12, 1, 32, 0, u32::MAX],
    ] {
        assert!(run(invalid).is_err(), "{invalid:?}");
    }
    let valid = [12, 1, 32, 0, 20];
    assert_eq!(run(valid)?, valid.map(u32::to_le_bytes).concat());
    Ok(())
}

#[test]
fn compiler_deadline_interrupts_without_waiting_for_fuel_exhaustion() -> Result<()> {
    let engine = Engine::new(
        wasmtime::Config::new()
            .consume_fuel(true)
            .epoch_interruption(true),
    )
    .map_err(error)?;
    let module = Module::new(
        &engine,
        r#"(module
        (func (export "offscript_check") (result i32)
            (loop $busy (br $busy))
            (i32.const 0)))"#,
    )
    .map_err(error)?;
    let compiler = Compiler::new(module)?;
    let clock = crate::sandbox::Clock::new(&engine)?;
    let _turn = clock.enter();
    let result = compiler.prepare(&Arc::from([]), Vec::new(), &CompileLimits::default(), 2);
    let failure = result.unwrap_err();
    assert_eq!(
        failure.downcast_ref::<LimitError>(),
        Some(&LimitError::Timeout),
        "{failure:#}"
    );
    Ok(())
}
