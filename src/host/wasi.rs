//! WASI imports used by whole programs in the CLI and native-only runners.
use super::Host;
use wasmtime::{Caller, Linker, Result, bail, ensure, error::Context};

// A private WASI descriptor for the CLI's top-level catch, passed only
// to runtimes that support it. Program stdout and stderr stay streamed.
// There is no additional buffer in the normal path. The unused output
// vector of a streaming Store holds at most one bounded diagnostic.
pub(super) const UNCAUGHT_FD: i32 = 3;
const UNCAUGHT_LIMIT: usize = 16 * 1024;

pub(super) fn link(linker: &mut Linker<Host>, diagnostics: fn() -> bool) -> Result<()> {
    linker.func_wrap(
        "wasi_snapshot_preview1",
        "fd_write",
        move |mut caller: Caller<'_, Host>,
         fd: i32,
         iovs: i32,
         count: i32,
         written: i32|
         -> Result<i32> {
            caller.data_mut().import_calls += 1;
            let diagnostic = fd == UNCAUGHT_FD && caller.data().stream_output && diagnostics();
            ensure!(fd == 1 || fd == 2 || diagnostic, "unsupported file descriptor {fd}");
            ensure!(
                iovs >= 0 && count >= 0 && written >= 0,
                "invalid fd_write arguments"
            );
            let memory = caller
                .get_cached_export(export_key!("memory"))
                .and_then(|e| e.into_memory())
                .context("missing guest memory")?;
            let (data, host) = memory.data_and_store_mut(&mut caller);
            let read_u32 = |offset: usize| -> Result<usize> {
                let bytes = data
                    .get(offset..offset.checked_add(4).context("pointer overflow")?)
                    .context("out-of-bounds iovec")?;
                Ok(u32::from_le_bytes(bytes.try_into().unwrap()) as usize)
            };
            let mut bytes = Vec::new();
            let mut total = 0u32;
            for index in 0..count as usize {
                let iovec = (iovs as usize)
                    .checked_add(index.checked_mul(8).context("iovec overflow")?)
                    .context("iovec overflow")?;
                let start = read_u32(iovec)?;
                let len = read_u32(iovec + 4)?;
                let end = start.checked_add(len).context("buffer overflow")?;
                let slice = data.get(start..end).context("out-of-bounds write")?;
                total = total.checked_add(len as u32).context("fd_write size overflow")?;
                if diagnostic {
                    // Bound the copy itself, even for a single huge iovec.
                    // A long message can span several fd_write calls.
                    let remaining = UNCAUGHT_LIMIT.saturating_sub(host.stdout.len());
                    host.stdout.extend_from_slice(&slice[..len.min(remaining)]);
                    if len > remaining && host.stdout.len() == UNCAUGHT_LIMIT {
                        host.stdout.extend_from_slice(b"... [truncated]");
                    }
                } else {
                    bytes.extend_from_slice(slice);
                }
            }
            memory.write(&mut caller, written as usize, &total.to_le_bytes())?;
            if diagnostic {
                return Ok(0);
            }
            if caller.data().stream_output {
                use std::io::Write;
                if fd == 1 {
                    let mut output = std::io::stdout().lock();
                    output.write_all(&bytes)?;
                    output.flush()?;
                } else {
                    let mut output = std::io::stderr().lock();
                    output.write_all(&bytes)?;
                    output.flush()?;
                }
            } else {
                caller.data_mut().stdout.extend(bytes);
            }
            Ok(0)
        },
    )?;
    linker.func_wrap(
        "wasi_snapshot_preview1",
        "proc_exit",
        |mut caller: Caller<'_, Host>, code: i32| -> Result<()> {
            caller.data_mut().import_calls += 1;
            bail!("unexpected proc_exit({code}); the host calls the run export")
        },
    )?;
    linker.func_wrap(
        "wasi:io/poll@0.2.1",
        "poll",
        |mut caller: Caller<'_, Host>, _ptr: i32, len: i32, _out: i32| -> Result<()> {
            caller.data_mut().import_calls += 1;
            ensure!(
                len == 0,
                "asynchronous polling unsupported in the demo host"
            );
            Ok(())
        },
    )?;
    linker.func_wrap(
        "wasi:clocks/monotonic-clock@0.2.1",
        "subscribe-duration",
        |mut caller: Caller<'_, Host>, _duration: i64| -> Result<i32> {
            caller.data_mut().import_calls += 1;
            bail!("timers unsupported in the demo host")
        },
    )?;
    Ok(())
}
