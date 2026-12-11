//! Placing a cached script's data into the runtime's linear memory straight
//! from its cache file.
//!
//! With the switch on, the whole pages of the range are mapped from the file
//! copy-on-write (`wasmtime::Memory::offscript_map_file_private`). The
//! pages come from the page cache, and a page is copied only when the guest
//! writes it. On the warm page (docs/startup-faults.md) linking writes none of
//! the 1,141 pages and the guest writes 23.5% of them. The last partial page
//! is read in. Everything else (switch off, a platform or memory that cannot
//! map, an unaligned destination or file offset, small data) reads the bytes
//! straight into linear memory: no host buffer either way.
//!
//! Trust model: the private cache directory is 0700, its files 0600, and
//! entries are published by rename, never written in place. A mapped page not
//! yet written shows the file's current contents, so an embedder whose cache
//! is shared or less trusted must keep the switch off (or verify the file out
//! of band). A truncated file does not crash the process: the pages beyond
//! its end read as zeros and `intact` reports the damage.

use anyhow::{Context, Result};
use std::sync::atomic::{AtomicU8, Ordering};

/// Below this the mapping's system calls cost more than the copy.
const MIN_MAPPED: usize = 64 << 10;

/// Unset (0), off (1) or on (2): the default before `OFFSCRIPT_MAP_PLACED_DATA`.
static DEFAULT: AtomicU8 = AtomicU8::new(0);

/// The CLI turns mapping on for its own runs; embedders opt in here too.
pub fn set_default(on: bool) {
    DEFAULT.store(if on { 2 } else { 1 }, Ordering::Relaxed);
}

/// `OFFSCRIPT_MAP_PLACED_DATA=0|1` overrides the default, which is off.
fn enabled() -> bool {
    static ENV: std::sync::OnceLock<Option<bool>> = std::sync::OnceLock::new();
    let env = *ENV.get_or_init(|| std::env::var("OFFSCRIPT_MAP_PLACED_DATA").ok().map(|value| value != "0"));
    env.unwrap_or(DEFAULT.load(Ordering::Relaxed) == 2)
}

/// How `place` put the bytes in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placement {
    /// `mapped` bytes mapped copy-on-write, the rest (under a page) read.
    Mapped { mapped: usize },
    /// Read in, and why it was not mapped.
    Read { reason: &'static str },
}

/// Puts `len` bytes of `file`, from `file_offset`, at `destination` in
/// `memory`, whose accessible size must already cover them (grow first).
/// Mapped when the switch is on and `destination` and `file_offset` are
/// page-aligned; read in otherwise. Either way the bytes are then in linear
/// memory and can be validated and relocated there before the guest runs;
/// call `intact` after validating them.
///
/// # Safety
///
/// `file` must not be modified in place while the store lives (cache entries
/// are replaced by rename; truncation is survived, see `intact`).
#[cfg(unix)]
pub unsafe fn place(
    mut store: impl wasmtime::AsContextMut, memory: wasmtime::Memory, destination: usize,
    file: &std::fs::File, file_offset: u64, len: usize,
) -> Result<Placement> {
    let end = destination.checked_add(len).context("placed data overflows memory")?;
    anyhow::ensure!(end <= memory.data_size(&store), "placed data outside linear memory");
    let page = rustix::param::page_size();
    let mut reason = None;
    if !enabled() {
        reason = Some("switch off");
    } else if len < MIN_MAPPED {
        reason = Some("small");
    } else if destination % page != 0 || file_offset % page as u64 != 0 {
        reason = Some("unaligned");
    }
    let mut mapped = 0;
    if reason.is_none() {
        let whole = len / page * page;
        // SAFETY: forwarded to the caller.
        match unsafe { memory.offscript_map_file_private(&mut store, destination, file, file_offset, whole) } {
            Ok(Ok(())) => mapped = whole,
            Ok(Err(why)) => reason = Some(why),
            Err(error) => return Err(anyhow::anyhow!("{error:#}")),
        }
    }
    let rest = &mut memory.data_mut(&mut store)[destination + mapped..end];
    read_exact_at(file, rest, file_offset + mapped as u64)?;
    let placement = match reason {
        None => Placement::Mapped { mapped },
        Some(reason) => Placement::Read { reason },
    };
    if crate::timings::enabled() {
        match placement {
            Placement::Mapped { mapped } => eprintln!("[timings] placed data: mapped {mapped} bytes, read {}", len - mapped),
            Placement::Read { reason } => eprintln!("[timings] placed data: read {len} bytes ({reason})"),
        }
    }
    Ok(placement)
}

/// Off Unix (the `wasm32` self-hosted compiler) data is always read.
///
/// # Safety
///
/// As for the Unix `place`.
#[cfg(not(unix))]
pub unsafe fn place(
    mut store: impl wasmtime::AsContextMut, memory: wasmtime::Memory, destination: usize,
    file: &std::fs::File, file_offset: u64, len: usize,
) -> Result<Placement> {
    use std::io::{Read, Seek, SeekFrom};
    let end = destination.checked_add(len).context("placed data overflows memory")?;
    anyhow::ensure!(end <= memory.data_size(&store), "placed data outside linear memory");
    let mut file = file;
    file.seek(SeekFrom::Start(file_offset))?;
    file.read_exact(&mut memory.data_mut(&mut store)[destination..end]).context("reading placed data")?;
    Ok(Placement::Read { reason: "no file mappings" })
}

/// Fails when a page of data `place` mapped into `memory` lost its file
/// page (the cache file was truncated) and reads as zeros. Call it after
/// validating the placed bytes, before the guest runs, and after the script
/// ran: a failure means the script's data was wrong, so the script fails and
/// the store must not run more of it.
pub fn intact(store: impl wasmtime::AsContextMut, memory: wasmtime::Memory) -> Result<()> {
    anyhow::ensure!(!memory.offscript_file_map_damaged(store), "the script's cache file was truncated while mapped");
    Ok(())
}

/// `intact` for the runtime instance's memory, if it exports one.
pub fn runtime_intact(mut store: impl wasmtime::AsContextMut, runtime: &wasmtime::Instance) -> Result<()> {
    match runtime.get_memory(&mut store, "memory") {
        Some(memory) => intact(store, memory),
        None => Ok(()),
    }
}

#[cfg(unix)]
fn read_exact_at(file: &std::fs::File, mut buffer: &mut [u8], mut offset: u64) -> Result<()> {
    while !buffer.is_empty() {
        match rustix::io::pread(file, &mut *buffer, offset) {
            Ok(0) => anyhow::bail!("cache file shorter than its placed data"),
            Ok(count) => {
                buffer = &mut buffer[count..];
                offset += count as u64;
            }
            Err(rustix::io::Errno::INTR) => {}
            Err(error) => return Err(error).context("reading placed data"),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (wasmtime::Store<()>, wasmtime::Memory, wasmtime::TypedFunc<i32, i32>) {
        let engine = wasmtime::Engine::default();
        let module = wasmtime::Module::new(&engine, r#"(module (memory (export "memory") 1)
            (func (export "load") (param i32) (result i32) local.get 0 i32.load))"#).unwrap();
        let mut store = wasmtime::Store::new(&engine, ());
        let instance = wasmtime::Instance::new(&mut store, &module, &[]).unwrap();
        let memory = instance.get_memory(&mut store, "memory").unwrap();
        let load = instance.get_typed_func::<i32, i32>(&mut store, "load").unwrap();
        (store, memory, load)
    }

    fn file(name: &str, header: usize, data: &[u8]) -> (std::path::PathBuf, std::fs::File) {
        let path = std::env::current_dir().unwrap().join("target")
            .join(format!("placed-data-{name}-{}", std::process::id()));
        let mut bytes = vec![0xee; header];
        bytes.extend_from_slice(data);
        std::fs::write(&path, &bytes).unwrap();
        (path.clone(), std::fs::File::open(&path).unwrap())
    }

    /// Mapped and read placements give the same bytes; the guest's writes
    /// stay private; the tail page and an unaligned destination are read.
    #[test]
    fn placed_data_maps_or_reads_the_same_bytes() {
        set_default(true);
        let data: Vec<u8> = (0..300_000u32).map(|i| (i * 7 % 253) as u8).collect();
        let (path, file) = file("same", 4096, &data);
        let (mut store, memory, load) = fixture();
        memory.grow(&mut store, 16).unwrap();
        let placement = unsafe { place(&mut store, memory, 65536, &file, 4096, data.len()) }.unwrap();
        if cfg!(target_os = "linux") && std::env::var_os("OFFSCRIPT_MAP_PLACED_DATA").is_none() {
            assert_eq!(placement, Placement::Mapped { mapped: data.len() / 4096 * 4096 });
        }
        assert_eq!(&memory.data(&store)[65536..65536 + data.len()], &data[..]);
        assert_eq!(load.call(&mut store, 65536 + 8).unwrap(), i32::from_le_bytes(data[8..12].try_into().unwrap()));
        memory.data_mut(&mut store)[65536 + 5000] ^= 0xff;
        assert_eq!(std::fs::read(&path).unwrap()[4096 + 5000], data[5000]);
        // Growth after mapping keeps the mapped bytes.
        memory.grow(&mut store, 4).unwrap();
        assert_eq!(memory.data(&store)[65536 + 100_000], data[100_000]);
        let unaligned = unsafe { place(&mut store, memory, 65536 * 12 + 8, &file, 4096, data.len() / 2) }.unwrap();
        assert_eq!(unaligned, Placement::Read { reason: if enabled() { "unaligned" } else { "switch off" } });
        assert_eq!(&memory.data(&store)[65536 * 12 + 8..][..data.len() / 2], &data[..data.len() / 2]);
        intact(&mut store, memory).unwrap();
        drop(store);
        std::fs::remove_file(path).unwrap();
    }

    /// Handler order: an embedder handler installed before Wasmtime's still
    /// gets every SIGBUS that is not a mapped range's (here, a file mapping
    /// of its own), and a mapped range's fault never reaches it. Run in a
    /// child process, since the expected outcome is the embedder's handler
    /// ending the process.
    #[test]
    #[cfg(target_os = "linux")]
    fn placed_data_sigbus_chains_to_an_earlier_handler() {
        const NAME: &str = "placed_data::tests::placed_data_sigbus_chains_to_an_earlier_handler";
        if std::env::var_os("OFFSCRIPT_SIGBUS_CHILD").is_some() {
            sigbus_child();
        }
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", NAME, "--nocapture", "--test-threads=1"])
            .env("OFFSCRIPT_SIGBUS_CHILD", "1").env_remove("OFFSCRIPT_MAP_PLACED_DATA")
            .output().unwrap();
        assert_eq!(output.status.code(), Some(42), "{}", String::from_utf8_lossy(&output.stderr));
        assert!(String::from_utf8_lossy(&output.stdout).contains("mapped range survived"));
    }

    #[cfg(target_os = "linux")]
    fn sigbus_child() -> ! {
        extern "C" fn embedder(_: libc::c_int, _: *mut libc::siginfo_t, _: *mut libc::c_void) {
            // SAFETY: async-signal-safe.
            unsafe { libc::_exit(42) }
        }
        // SAFETY: installs a SA_SIGINFO handler before any Wasmtime engine.
        unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = embedder as usize;
            action.sa_flags = libc::SA_SIGINFO;
            libc::sigemptyset(&mut action.sa_mask);
            assert_eq!(libc::sigaction(libc::SIGBUS, &action, std::ptr::null_mut()), 0);
        }
        set_default(true);
        let data = vec![0x33_u8; 128 << 10];
        let (path, file) = file("chain", 4096, &data);
        let (mut store, memory, load) = fixture();
        memory.grow(&mut store, 4).unwrap();
        let placement = unsafe { place(&mut store, memory, 65536, &file, 4096, data.len()) }.unwrap();
        assert!(matches!(placement, Placement::Mapped { .. }));
        std::fs::OpenOptions::new().write(true).open(&path).unwrap().set_len(4096).unwrap();
        assert_eq!(load.call(&mut store, 65536 + 64 * 1024).unwrap(), 0);
        assert!(intact(&mut store, memory).is_err());
        println!("mapped range survived");
        std::fs::remove_file(&path).unwrap();
        // A file mapping Wasmtime knows nothing about: its SIGBUS is the
        // embedder's.
        // SAFETY: maps the (now one-page) file for two pages and reads the
        // second, which lies beyond its end.
        unsafe {
            let fd = std::os::fd::AsRawFd::as_raw_fd(&file);
            let other = libc::mmap(std::ptr::null_mut(), 8192, libc::PROT_READ, libc::MAP_PRIVATE, fd, 0);
            assert_ne!(other, libc::MAP_FAILED);
            let _ = std::ptr::read_volatile(other.cast::<u8>().add(4096));
        }
        // SAFETY: async-signal-safe exit with a distinct status.
        unsafe { libc::_exit(1) }
    }

    /// A cache file truncated while mapped: the host and the guest read
    /// zeros instead of crashing, and `intact` fails.
    #[test]
    fn placed_data_survives_a_truncated_file() {
        set_default(true);
        let data = vec![0x5a_u8; 256 << 10];
        let (path, file) = file("truncated", 4096, &data);
        let (mut store, memory, load) = fixture();
        memory.grow(&mut store, 8).unwrap();
        let placement = unsafe { place(&mut store, memory, 65536, &file, 4096, data.len()) }.unwrap();
        if !matches!(placement, Placement::Mapped { .. }) {
            // Nothing is mapped off Linux or with the switch turned off.
            assert!(!cfg!(target_os = "linux") || std::env::var_os("OFFSCRIPT_MAP_PLACED_DATA").is_some());
            return;
        }
        // Touch one page so both the faulted and the untouched case occur.
        assert_eq!(memory.data(&store)[65536], 0x5a);
        std::fs::OpenOptions::new().write(true).open(&path).unwrap().set_len(4096 + 8192).unwrap();
        let before = wasmtime::offscript_file_map_faults();
        // The host reads a page beyond the new end.
        assert_eq!(memory.data(&store)[65536 + 100_000], 0);
        // So does the guest.
        assert_eq!(load.call(&mut store, 65536 + 200_000).unwrap(), 0);
        assert!(wasmtime::offscript_file_map_faults() >= before + 2);
        assert!(intact(&mut store, memory).is_err());
        // The pages within the file still hold its data.
        assert_eq!(memory.data(&store)[65536 + 4096], 0x5a);
        drop(store);
        std::fs::remove_file(path).unwrap();
    }
}
