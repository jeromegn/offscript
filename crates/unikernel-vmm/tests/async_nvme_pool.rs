//! Track ST-2 end-to-end: non-blocking async NVMe storage (`StoragePoll::Pending`)
//! and the multi-tenant `AsyncVmScheduler`, with unmodified guests.
//!
//! Tenants are pooled `WarmVm`s running a WASI request-loop app
//! (`offscript.http.dispatch`) that does synchronous raw `/dev/nvme0n1`
//! `fd_read` / `fd_write` / `fd_sync` through the Ring-0 NVMe driver. Storage
//! is a `SimulatedTieredObjectBlockStore`: a bounded L1 block cache in front
//! of a shared "object store" whose GETs/PUTs are `tokio::time::sleep`s.
//!
//! 1. 32 tenants on 2 vCPU worker threads: cold 25 ms reads + 20 ms async
//!    `fsync` commits overlap (vs. the same workload on 2 blocking threads).
//! 2. Head-of-line immunity: 4 hot tenants keep a low p50 while 16 tenants
//!    are parked on 60 ms cold reads on the same 2 workers.
//! 3. A 64 KiB PRP-list read mixing hot and cold blocks lands byte-exact,
//!    a template reset scrubs the DMA'd pages, and a remote `TimedOut` reaches
//!    the guest as `EIO` without wedging the pool.
//! 4. `HC_YIELD_ASYNC` + cold storage in one turn, `AsyncWarmVm`, and
//!    bounded admission.

use kvm_ioctls::Kvm;
use offscript_unikernel_abi::*;
use offscript_unikernel_vmm::async_storage::{
    AsyncPoolConfig, AsyncTurnReport, AsyncVmScheduler, AsyncWarmVm, SubmitError, TenantId,
    TurnInput,
};
use offscript_unikernel_vmm::nvme_backend::{NvmeBlockBackend, ReadCompletion, StoragePoll};
use offscript_unikernel_vmm::nvme_emu::{NvmeDisk, NvmeEmulator};
use offscript_unikernel_vmm::snapshot::{MaterializedSlot1, MaterializedSnapshot, Slot1Target, WarmVm};
use offscript_unikernel_vmm::{RunRequest, UnikernelImage, precompile_for_unikernel};
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

const BLOCK: usize = 4096;

/// Timing assertions must not overlap with each other.
static SERIAL: Mutex<()> = Mutex::new(());

fn serial() -> MutexGuard<'static, ()> {
    SERIAL.lock().unwrap_or_else(|e| e.into_inner())
}

fn kernel_elf() -> Vec<u8> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    std::fs::read(root.join("target/x86_64-unknown-none/test262/offscript-unikernel"))
        .expect("reading built offscript-unikernel ELF (build crates/unikernel first)")
}

// ---------------------------------------------------------------------------
// SimulatedTieredObjectBlockStore
// ---------------------------------------------------------------------------

type Block = Arc<[u8; BLOCK]>;

fn splitmix(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

/// Content of a never-written object (deterministic per tenant and block).
fn base_block(tenant: u32, block: u64) -> [u8; BLOCK] {
    let mut b = [0u8; BLOCK];
    for (w, chunk) in b.chunks_exact_mut(8).enumerate() {
        let v = splitmix((u64::from(tenant) << 40) ^ (block << 9) ^ w as u64);
        chunk.copy_from_slice(&v.to_le_bytes());
    }
    b
}

/// The shared remote "bucket" (S3 / NVMe-oF target) for every tenant.
#[derive(Default)]
struct ObjectStore {
    objects: Mutex<HashMap<(u32, u64), Block>>,
    gets: AtomicU64,
    puts: AtomicU64,
}

impl ObjectStore {
    fn get(&self, tenant: u32, block: u64) -> Block {
        self.gets.fetch_add(1, Ordering::Relaxed);
        self.objects
            .lock()
            .unwrap()
            .get(&(tenant, block))
            .cloned()
            .unwrap_or_else(|| Arc::new(base_block(tenant, block)))
    }

    fn bytes(&self, tenant: u32, off: u64, len: usize) -> Vec<u8> {
        let mut out = vec![0u8; len];
        for (i, chunk) in out.chunks_mut(BLOCK).enumerate() {
            let b = self.objects.lock().unwrap().get(&(tenant, off / BLOCK as u64 + i as u64)).cloned();
            let b = b.unwrap_or_else(|| Arc::new(base_block(tenant, off / BLOCK as u64 + i as u64)));
            chunk.copy_from_slice(&b[..chunk.len()]);
        }
        out
    }
}

/// Bounded FIFO block cache (the "L1 RAM" tier).
struct L1Cache {
    blocks: HashMap<u64, Block>,
    order: VecDeque<u64>,
    cap: usize,
}

impl L1Cache {
    fn insert(&mut self, block: u64, data: Block) {
        if self.blocks.insert(block, data).is_none() {
            self.order.push_back(block);
            while self.blocks.len() > self.cap {
                let Some(old) = self.order.pop_front() else { break };
                self.blocks.remove(&old);
            }
        }
    }
}

struct StoreState {
    tenant: u32,
    remote: Arc<ObjectStore>,
    cache: Mutex<L1Cache>,
    lsn: AtomicU64,
    read_latency: Duration,
    commit_latency: Duration,
    /// Next N cold reads fail with `TimedOut` after the simulated latency.
    fail_cold_reads: AtomicU32,
    hot_reads: AtomicU64,
    cold_reads: AtomicU64,
    cold_blocks: AtomicU64,
    commits: AtomicU64,
}

impl StoreState {
    /// Atomically publish a batch (read-modify-write of whole objects) and
    /// write it through the L1 cache.
    fn publish(&self, runs: &[(u64, Vec<u8>)]) {
        let mut objects = self.remote.objects.lock().unwrap();
        let mut cache = self.cache.lock().unwrap();
        for (off, data) in runs {
            let mut pos = 0usize;
            while pos < data.len() {
                let abs = off + pos as u64;
                let blk = abs / BLOCK as u64;
                let inner = (abs % BLOCK as u64) as usize;
                let n = (BLOCK - inner).min(data.len() - pos);
                let mut b: [u8; BLOCK] = match objects.get(&(self.tenant, blk)) {
                    Some(b) => **b,
                    None => base_block(self.tenant, blk),
                };
                b[inner..inner + n].copy_from_slice(&data[pos..pos + n]);
                let b = Arc::new(b);
                objects.insert((self.tenant, blk), b.clone());
                cache.insert(blk, b);
                pos += n;
            }
        }
        self.remote.puts.fetch_add(runs.len() as u64, Ordering::Relaxed);
        self.commits.fetch_add(1, Ordering::Relaxed);
        self.lsn.fetch_add(1, Ordering::Release);
    }
}

/// `NvmeBlockBackend` over a bounded L1 cache + shared async object store.
struct SimulatedTieredObjectBlockStore {
    state: Arc<StoreState>,
}

impl SimulatedTieredObjectBlockStore {
    fn new(
        tenant: u32,
        remote: &Arc<ObjectStore>,
        cache_blocks: usize,
        read_latency: Duration,
        commit_latency: Duration,
    ) -> (Self, Arc<StoreState>) {
        let state = Arc::new(StoreState {
            tenant,
            remote: remote.clone(),
            cache: Mutex::new(L1Cache {
                blocks: HashMap::new(),
                order: VecDeque::new(),
                cap: cache_blocks,
            }),
            lsn: AtomicU64::new(0),
            read_latency,
            commit_latency,
            fail_cold_reads: AtomicU32::new(0),
            hot_reads: AtomicU64::new(0),
            cold_reads: AtomicU64::new(0),
            cold_blocks: AtomicU64::new(0),
            commits: AtomicU64::new(0),
        });
        (Self { state: state.clone() }, state)
    }
}

fn prewarm(state: &StoreState, off: u64, len: u64, filter: impl Fn(u64) -> bool) {
    let mut cache = state.cache.lock().unwrap();
    for blk in off / BLOCK as u64..(off + len).div_ceil(BLOCK as u64) {
        if filter(blk) {
            cache.insert(blk, state.remote.get(state.tenant, blk));
        }
    }
}

impl NvmeBlockBackend for SimulatedTieredObjectBlockStore {
    type SnapshotToken = [u8; 8];

    fn size(&self) -> u64 {
        256 << 20
    }

    fn read_at(&self, off: u64, buf: &mut [u8]) -> std::io::Result<()> {
        // Synchronous fallback (not used by the async scheduler): blocking GET.
        std::thread::sleep(self.state.read_latency);
        buf.copy_from_slice(&self.state.remote.bytes(self.state.tenant, off, buf.len()));
        Ok(())
    }

    fn poll_read_at(&self, off: u64, buf: &mut [u8]) -> StoragePoll<ReadCompletion> {
        let s = &self.state;
        // (buf offset, block, offset in block, len); allocated only on a miss.
        let mut missing: Vec<(usize, u64, usize, usize)> = Vec::new();
        {
            let cache = s.cache.lock().unwrap();
            let mut pos = 0usize;
            while pos < buf.len() {
                let abs = off + pos as u64;
                let blk = abs / BLOCK as u64;
                let inner = (abs % BLOCK as u64) as usize;
                let n = (BLOCK - inner).min(buf.len() - pos);
                match cache.blocks.get(&blk) {
                    Some(b) => buf[pos..pos + n].copy_from_slice(&b[inner..inner + n]),
                    None => missing.push((pos, blk, inner, n)),
                }
                pos += n;
            }
        }
        if missing.is_empty() {
            s.hot_reads.fetch_add(1, Ordering::Relaxed);
            return StoragePoll::Ready(Ok(ReadCompletion::FilledInPlace));
        }
        s.cold_reads.fetch_add(1, Ordering::Relaxed);
        s.cold_blocks.fetch_add(missing.len() as u64, Ordering::Relaxed);
        let fail = s
            .fail_cold_reads
            .try_update(Ordering::AcqRel, Ordering::Acquire, |n| n.checked_sub(1))
            .is_ok();
        // Hot blocks were already copied into `buf`; carry them along.
        let mut bytes = buf.to_vec();
        let s = s.clone();
        StoragePoll::Pending(Box::pin(async move {
            tokio::time::sleep(s.read_latency).await;
            if fail {
                return Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "simulated remote GET timeout"));
            }
            for (pos, blk, inner, n) in missing {
                let b = s.remote.get(s.tenant, blk);
                bytes[pos..pos + n].copy_from_slice(&b[inner..inner + n]);
                s.cache.lock().unwrap().insert(blk, b);
            }
            Ok(ReadCompletion::Bytes(bytes))
        }))
    }

    fn commit_batch(&mut self, runs: &[(u64, &[u8])]) -> std::io::Result<()> {
        std::thread::sleep(self.state.commit_latency);
        let owned: Vec<(u64, Vec<u8>)> = runs.iter().map(|(o, d)| (*o, d.to_vec())).collect();
        self.state.publish(&owned);
        Ok(())
    }

    fn poll_commit_batch(&mut self, runs: &[(u64, &[u8])]) -> StoragePoll<()> {
        if runs.is_empty() {
            return StoragePoll::Ready(Ok(()));
        }
        let owned: Vec<(u64, Vec<u8>)> = runs.iter().map(|(o, d)| (*o, d.to_vec())).collect();
        let s = self.state.clone();
        StoragePoll::Pending(Box::pin(async move {
            tokio::time::sleep(s.commit_latency).await;
            s.publish(&owned);
            Ok(())
        }))
    }

    fn durable_token(&self) -> [u8; 8] {
        self.state.lsn.load(Ordering::Acquire).to_le_bytes()
    }

    fn rewind_to_token(&mut self, token: &[u8]) -> std::io::Result<()> {
        if token == self.durable_token() {
            Ok(())
        } else {
            Err(std::io::ErrorKind::Unsupported.into())
        }
    }
}

// ---------------------------------------------------------------------------
// Guest: WASI request-loop app over raw /dev/nvme0n1
// ---------------------------------------------------------------------------

/// `L0` runtime: owns linear memory and re-exports the Ring-0 WASI functions
/// (and the `HC_YIELD_ASYNC` hook) the unit imports from `"rt"`.
const RT_WAT: &str = r#"
(module
  (import "wasi_snapshot_preview1" "fd_read" (func $fd_read (param i32 i32 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_write" (func $fd_write (param i32 i32 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_seek" (func $fd_seek (param i32 i64 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_sync" (func $fd_sync (param i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_prestat_get" (func $fd_prestat_get (param i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_prestat_dir_name" (func $fd_prestat_dir_name (param i32 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "path_open" (func $path_open (param i32 i32 i32 i32 i32 i64 i64 i32 i32) (result i32)))
  (import "unikernel" "yield_async" (func $yield_async (param i32) (result i32)))
  (memory (export "memory") 8)
  (func (export "func/fs_runtime_start"))
  (export "fd_read" (func $fd_read))
  (export "fd_write" (func $fd_write))
  (export "fd_seek" (func $fd_seek))
  (export "fd_sync" (func $fd_sync))
  (export "fd_prestat_get" (func $fd_prestat_get))
  (export "fd_prestat_dir_name" (func $fd_prestat_dir_name))
  (export "path_open" (func $path_open))
  (export "yield_async" (func $yield_async))
)
"#;

/// Request handler. Ingress (48 B at `fs_http_in` = 1024): op u8 @0,
/// read off u64 @8, read len u32 @16, write off u64 @24, write len u32 @32,
/// write seed u64 @40. Ops: `R` read, `X` read + write + `fd_sync` + read
/// back, `Z` assert the read buffer is template-zero then read, `Y`
/// `HC_YIELD_ASYNC` then read. Response: `<op> <fnv64(read)>[ <fnv64(readback)>]`
/// or `E<step>:<errno>`.
const APP_WAT: &str = r#"
(module
  (import "rt" "fd_read" (func $fd_read (param i32 i32 i32 i32) (result i32)))
  (import "rt" "fd_write" (func $fd_write (param i32 i32 i32 i32) (result i32)))
  (import "rt" "fd_seek" (func $fd_seek (param i32 i64 i32 i32) (result i32)))
  (import "rt" "fd_sync" (func $fd_sync (param i32) (result i32)))
  (import "rt" "fd_prestat_get" (func $fd_prestat_get (param i32 i32) (result i32)))
  (import "rt" "fd_prestat_dir_name" (func $fd_prestat_dir_name (param i32 i32 i32) (result i32)))
  (import "rt" "path_open" (func $path_open (param i32 i32 i32 i32 i32 i64 i64 i32 i32) (result i32)))
  (import "rt" "yield_async" (func $yield_async (param i32) (result i32)))
  (import "rt" "memory" (memory 8))
  (export "memory" (memory 0))
  (global (export "fs_http_in") i32 (i32.const 1024))
  (global (export "fs_http_out") i32 (i32.const 2048))
  (global $out_len (export "fs_http_out_len") (mut i32) (i32.const 0))
  (global $dev_fd (mut i32) (i32.const -1))
  (data (i32.const 512) "nvme0n1")
  (data (i32.const 528) "0123456789abcdef")

  (func (export "_start"))

  (func $putc (param $c i32)
    (i32.store8 (i32.add (i32.const 2048) (global.get $out_len)) (local.get $c))
    (global.set $out_len (i32.add (global.get $out_len) (i32.const 1))))

  (func $hex64 (param $v i64)
    (local $i i32)
    (local.set $i (i32.const 60))
    (loop $l
      (call $putc (i32.load8_u (i32.add (i32.const 528)
        (i32.wrap_i64 (i64.and (i64.shr_u (local.get $v) (i64.extend_i32_u (local.get $i))) (i64.const 15))))))
      (local.set $i (i32.sub (local.get $i) (i32.const 4)))
      (br_if $l (i32.ge_s (local.get $i) (i32.const 0)))))

  (func $dec (param $v i32)
    (if (i32.ge_u (local.get $v) (i32.const 100))
      (then (call $putc (i32.add (i32.const 48) (i32.rem_u (i32.div_u (local.get $v) (i32.const 100)) (i32.const 10))))))
    (if (i32.ge_u (local.get $v) (i32.const 10))
      (then (call $putc (i32.add (i32.const 48) (i32.rem_u (i32.div_u (local.get $v) (i32.const 10)) (i32.const 10))))))
    (call $putc (i32.add (i32.const 48) (i32.rem_u (local.get $v) (i32.const 10)))))

  (func $err (param $step i32) (param $errno i32) (result i32)
    (global.set $out_len (i32.const 0))
    (call $putc (i32.const 69))
    (call $dec (local.get $step))
    (call $putc (i32.const 58))
    (call $dec (local.get $errno))
    (i32.const 1))

  ;; FNV-1a over little-endian u64 words.
  (func $hash (param $p i32) (param $n i32) (result i64)
    (local $h i64) (local $end i32)
    (local.set $h (i64.const 0xcbf29ce484222325))
    (local.set $end (i32.add (local.get $p) (local.get $n)))
    (block $d (loop $l
      (br_if $d (i32.ge_u (local.get $p) (local.get $end)))
      (local.set $h (i64.mul (i64.xor (local.get $h) (i64.load (local.get $p))) (i64.const 0x100000001b3)))
      (local.set $p (i32.add (local.get $p) (i32.const 8)))
      (br $l)))
    (local.get $h))

  (func $fill (param $p i32) (param $n i32) (param $seed i64)
    (local $i i64) (local $end i32)
    (local.set $end (i32.add (local.get $p) (local.get $n)))
    (block $d (loop $l
      (br_if $d (i32.ge_u (local.get $p) (local.get $end)))
      (local.set $i (i64.add (local.get $i) (i64.const 1)))
      (i64.store (local.get $p) (i64.xor (i64.mul (local.get $seed) (local.get $i)) (i64.const 0x5bd1e9955bd1e995)))
      (local.set $p (i32.add (local.get $p) (i32.const 8)))
      (br $l))))

  ;; `/dev/nvme0n1`, opened once and cached (`-1`: no /dev preopen, `-2`: open failed).
  (func $dev (result i32)
    (local $fd i32)
    (if (i32.ge_s (global.get $dev_fd) (i32.const 0)) (then (return (global.get $dev_fd))))
    (local.set $fd (i32.const 3))
    (block $found (loop $l
      (if (i32.eqz (call $fd_prestat_get (local.get $fd) (i32.const 16)))
        (then (if (i32.eq (i32.load (i32.const 20)) (i32.const 4))
          (then
            (drop (call $fd_prestat_dir_name (local.get $fd) (i32.const 32) (i32.const 4)))
            (br_if $found (i32.eq (i32.load8_u (i32.const 33)) (i32.const 100)))))))
      (local.set $fd (i32.add (local.get $fd) (i32.const 1)))
      (br_if $l (i32.lt_u (local.get $fd) (i32.const 32)))
      (return (i32.const -1))))
    (if (call $path_open (local.get $fd) (i32.const 0) (i32.const 512) (i32.const 7) (i32.const 0)
                         (i64.const -1) (i64.const -1) (i32.const 0) (i32.const 48))
      (then (return (i32.const -2))))
    (global.set $dev_fd (i32.load (i32.const 48)))
    (global.get $dev_fd))

  ;; Positioned read/write of exactly `len` bytes; returns a WASI errno (255 = short).
  (func $pio (param $fd i32) (param $off i64) (param $buf i32) (param $len i32) (param $write i32) (result i32)
    (local $e i32)
    (local.set $e (call $fd_seek (local.get $fd) (local.get $off) (i32.const 0) (i32.const 88)))
    (if (local.get $e) (then (return (local.get $e))))
    (i32.store (i32.const 64) (local.get $buf))
    (i32.store (i32.const 68) (local.get $len))
    (local.set $e
      (if (result i32) (local.get $write)
        (then (call $fd_write (local.get $fd) (i32.const 64) (i32.const 1) (i32.const 80)))
        (else (call $fd_read (local.get $fd) (i32.const 64) (i32.const 1) (i32.const 80)))))
    (if (local.get $e) (then (return (local.get $e))))
    (if (i32.ne (i32.load (i32.const 80)) (local.get $len)) (then (return (i32.const 255))))
    (i32.const 0))

  (func (export "offscript.http.dispatch") (param $n i32) (result i32)
    (local $op i32) (local $fd i32) (local $e i32) (local $rlen i32) (local $wlen i32) (local $i i32)
    (global.set $out_len (i32.const 0))
    (local.set $op (i32.load8_u (i32.const 1024)))
    (local.set $rlen (i32.load (i32.const 1040)))
    (local.set $wlen (i32.load (i32.const 1056)))
    (if (i32.eq (local.get $op) (i32.const 90)) ;; 'Z'
      (then
        (block $d (loop $l
          (br_if $d (i32.ge_u (local.get $i) (i32.const 65536)))
          (if (i64.ne (i64.load (i32.add (i32.const 65536) (local.get $i))) (i64.const 0))
            (then (return (call $err (i32.const 9) (i32.const 0)))))
          (local.set $i (i32.add (local.get $i) (i32.const 8)))
          (br $l)))))
    (if (i32.eq (local.get $op) (i32.const 89)) ;; 'Y'
      (then (drop (call $yield_async (i32.const 77)))))
    (local.set $fd (call $dev))
    (if (i32.lt_s (local.get $fd) (i32.const 0))
      (then (return (call $err (i32.const 1) (i32.sub (i32.const 0) (local.get $fd))))))
    (local.set $e (call $pio (local.get $fd) (i64.load (i32.const 1032)) (i32.const 65536) (local.get $rlen) (i32.const 0)))
    (if (local.get $e) (then (return (call $err (i32.const 2) (local.get $e)))))
    (call $putc (local.get $op))
    (call $putc (i32.const 32))
    (call $hex64 (call $hash (i32.const 65536) (local.get $rlen)))
    (if (i32.eq (local.get $op) (i32.const 88)) ;; 'X'
      (then
        (call $fill (i32.const 131072) (local.get $wlen) (i64.load (i32.const 1064)))
        (local.set $e (call $pio (local.get $fd) (i64.load (i32.const 1048)) (i32.const 131072) (local.get $wlen) (i32.const 1)))
        (if (local.get $e) (then (return (call $err (i32.const 3) (local.get $e)))))
        (local.set $e (call $fd_sync (local.get $fd)))
        (if (local.get $e) (then (return (call $err (i32.const 4) (local.get $e)))))
        (local.set $e (call $pio (local.get $fd) (i64.load (i32.const 1048)) (i32.const 196608) (local.get $wlen) (i32.const 0)))
        (if (local.get $e) (then (return (call $err (i32.const 5) (local.get $e)))))
        (call $putc (i32.const 32))
        (call $hex64 (call $hash (i32.const 196608) (local.get $wlen)))))
    (i32.const 0))
)
"#;

fn ingress(op: u8, roff: u64, rlen: u32, woff: u64, wlen: u32, seed: u64) -> Vec<u8> {
    let mut b = vec![0u8; 48];
    b[0] = op;
    b[8..16].copy_from_slice(&roff.to_le_bytes());
    b[16..20].copy_from_slice(&rlen.to_le_bytes());
    b[24..32].copy_from_slice(&woff.to_le_bytes());
    b[32..36].copy_from_slice(&wlen.to_le_bytes());
    b[40..48].copy_from_slice(&seed.to_le_bytes());
    b
}

fn fnv64(bytes: &[u8]) -> u64 {
    bytes.chunks_exact(8).fold(0xcbf2_9ce4_8422_2325u64, |h, c| {
        (h ^ u64::from_le_bytes(c.try_into().unwrap())).wrapping_mul(0x100_0000_01b3)
    })
}

fn fill_pattern(len: usize, seed: u64) -> Vec<u8> {
    (1..=(len / 8) as u64)
        .flat_map(|i| (seed.wrapping_mul(i) ^ 0x5bd1_e995_5bd1_e995).to_le_bytes())
        .collect()
}

fn expect_read(op: u8, tenant: u32, off: u64, len: usize) -> String {
    let data: Vec<u8> = (0..len.div_ceil(BLOCK))
        .flat_map(|i| base_block(tenant, off / BLOCK as u64 + i as u64))
        .take(len)
        .collect();
    format!("{} {:016x}", op as char, fnv64(&data))
}

fn expect_rw(tenant: u32, roff: u64, rlen: usize, wlen: usize, seed: u64) -> String {
    format!("{} {:016x}", expect_read(b'X', tenant, roff, rlen), fnv64(&fill_pattern(wlen, seed)))
}

// ---------------------------------------------------------------------------
// Fixture
// ---------------------------------------------------------------------------

struct Fixture {
    kvm: Kvm,
    cpuid: kvm_bindings::CpuId,
    kernel: UnikernelImage,
    l0: MaterializedSnapshot,
    app: MaterializedSlot1,
}

fn fixture() -> Fixture {
    let kvm = Kvm::new().expect("opening /dev/kvm");
    let rt = precompile_for_unikernel(RT_WAT.as_bytes(), 256 << 10).expect("precompiling rt");
    let kernel = UnikernelImage::load_elf_with_capabilities(&kernel_elf(), Some(&rt), [None, None, None, None], None, None, 0)
        .expect("packing Slot 0");
    let l0 = WarmVm::capture_l0_base(&kvm, &kernel, 8 << 20, 256 << 10).expect("L0 capture");
    let l0 = MaterializedSnapshot::from_layers(&l0, &[]).expect("L0 materialize");
    let app = precompile_for_unikernel(APP_WAT.as_bytes(), 256 << 10).expect("precompiling app");
    let app = MaterializedSlot1::from_bytes(&app).unwrap();
    let cpuid = kvm.get_supported_cpuid(kvm_bindings::KVM_MAX_CPUID_ENTRIES).unwrap();
    Fixture { kvm, cpuid, kernel, l0, app }
}

fn app_request() -> RunRequest<'static> {
    RunRequest {
        export_name: "_start",
        call_kind: CALL_UNIT_TO_UNIT,
        gc_heap_initial_bytes: 256 << 10,
        slot3_size_bytes: 8 << 20,
        ..Default::default()
    }
}

/// Instantiate the app and park the VM at `HC_READY_FOR_REQUEST`.
fn enter_request_loop(vm: &mut WarmVm) {
    vm.run_to_l1_checkpoint(&app_request(), [0; 32], true).expect("booting request loop");
}

fn tenant_vm(fix: &Fixture, store: SimulatedTieredObjectBlockStore, seed: u64) -> WarmVm {
    let mut vm = WarmVm::restore_pooled(
        &fix.kvm,
        &fix.cpuid,
        &fix.kernel,
        &fix.l0,
        &[],
        Some(Slot1Target::HotSwapWindow(&fix.app)),
        [seed, 2, 3, 4],
        1,
    )
    .expect("restoring pooled WarmVm");
    let disk = NvmeDisk::from_backend(store).expect("custom NVMe backend");
    assert!(vm.attach_nvme(NvmeEmulator::with_lba_size(disk, 4096)).is_none());
    enter_request_loop(&mut vm);
    vm
}

fn io_runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_time()
        .build()
        .unwrap()
}

fn percentile(sorted: &[u64], p: f64) -> u64 {
    sorted[((sorted.len() as f64 * p) as usize).min(sorted.len() - 1)]
}

fn text(rep: &AsyncTurnReport) -> &str {
    rep.output.text()
}

// ---------------------------------------------------------------------------
// Test 1: 32 tenants on 2 workers
// ---------------------------------------------------------------------------

#[test]
fn thirty_two_tenants_on_two_workers_overlap_cold_reads_and_async_fsync() {
    let _serial = serial();
    let fix = fixture();
    let rt = io_runtime();
    let remote = Arc::new(ObjectStore::default());
    const TENANTS: u32 = 32;
    const LEN: u32 = 16 << 10;

    let t_boot = Instant::now();
    let mut vms = Vec::new();
    let mut stores = Vec::new();
    for t in 0..TENANTS {
        let (store, state) =
            SimulatedTieredObjectBlockStore::new(t, &remote, 1024, Duration::from_millis(25), Duration::from_millis(20));
        vms.push(tenant_vm(&fix, store, u64::from(t) + 1));
        stores.push(state);
    }
    let boot_ms = t_boot.elapsed().as_millis();

    // Baseline: the same workload with blocking storage on 2 OS threads
    // (synchronous `serve_request` blocks its thread on every cold I/O).
    let t_sync = Instant::now();
    std::thread::scope(|s| {
        for (w, chunk) in vms.chunks_mut(TENANTS as usize / 2).enumerate() {
            let handle = rt.handle().clone();
            s.spawn(move || {
                let _rt = handle.enter();
                for (i, vm) in chunk.iter_mut().enumerate() {
                    let t = (w * TENANTS as usize / 2 + i) as u32;
                    let rep = vm
                        .serve_request(&ingress(b'X', 1 << 20, LEN, 2 << 20, LEN, 1000 + u64::from(t)))
                        .expect("sync baseline turn");
                    assert_eq!(rep.response, expect_rw(t, 1 << 20, LEN as usize, LEN as usize, 1000 + u64::from(t)));
                }
            });
        }
    });
    let sync_ms = t_sync.elapsed().as_secs_f64() * 1e3;

    let pool = Arc::new(
        AsyncVmScheduler::new(
            AsyncPoolConfig {
                workers: 2,
                max_in_flight: 64,
                ..Default::default()
            },
            rt.handle().clone(),
        )
        .unwrap(),
    );
    let ids: Vec<TenantId> = vms.into_iter().map(|vm| pool.add_tenant(vm)).collect();
    let remote_gets_before = remote.gets.load(Ordering::Relaxed);
    pool.reset_stats();

    let (wall, reports) = rt.block_on(async {
        let t0 = Instant::now();
        let handles: Vec<_> = ids
            .iter()
            .enumerate()
            .map(|(t, &id)| {
                let pool = pool.clone();
                let seed = 5000 + t as u64;
                tokio::spawn(async move {
                    pool.serve_request(id, ingress(b'X', 4 << 20, LEN, 6 << 20, LEN, seed)).await
                })
            })
            .collect();
        let mut reports = Vec::new();
        for h in handles {
            reports.push(h.await.unwrap().expect("async turn"));
        }
        (t0.elapsed(), reports)
    });
    let stats = pool.stats();
    let async_ms = wall.as_secs_f64() * 1e3;

    for (t, rep) in reports.iter().enumerate() {
        let t = t as u32;
        assert_eq!(text(rep), expect_rw(t, 4 << 20, LEN as usize, LEN as usize, 5000 + u64::from(t)), "tenant {t}");
        assert_eq!(rep.stats.async_read_yields, 1, "tenant {t}: one cold read");
        assert_eq!(rep.stats.async_commit_yields, 1, "tenant {t}: one async fsync commit");
        // Durable: the bucket holds the written bytes; LSN advanced once per fsync.
        assert_eq!(remote.bytes(t, 6 << 20, LEN as usize), fill_pattern(LEN as usize, 5000 + u64::from(t)));
        assert_eq!(stores[t as usize].lsn.load(Ordering::Acquire), 2);
    }
    let mut totals: Vec<u64> = reports.iter().map(|r| r.total_micros).collect();
    totals.sort_unstable();
    let vcpu_avg = reports.iter().map(|r| r.vcpu_run_micros).sum::<u64>() / u64::from(TENANTS);
    eprintln!(
        "ST-2 32 tenants / 2 workers: boot {boot_ms} ms; blocking baseline {sync_ms:.1} ms; async {async_ms:.1} ms \
         ({:.1}x); per-turn p50 {} us p99 {} us; vCPU {vcpu_avg} us/turn; storage wait {} us total; \
         read yields {} commit yields {} sync NVMe exits {} remote GETs {}; worker utilization {:.1}%",
        sync_ms / async_ms,
        percentile(&totals, 0.5),
        percentile(&totals, 0.99),
        stats.total_storage_wait_micros,
        stats.async_read_yields,
        stats.async_commit_yields,
        stats.sync_storage_exits,
        remote.gets.load(Ordering::Relaxed) - remote_gets_before,
        stats.worker_utilization * 100.0,
    );
    assert_eq!(stats.requests_completed, u64::from(TENANTS));
    assert!(stats.async_read_yields >= u64::from(TENANTS));
    assert!(stats.async_commit_yields >= u64::from(TENANTS));
    assert_eq!(stats.turns_failed, 0);
    assert!(async_ms < 220.0, "32 tenants took {async_ms:.1} ms on 2 workers (blocking: {sync_ms:.1} ms)");
    assert!(sync_ms > 3.0 * async_ms, "blocking {sync_ms:.1} ms vs async {async_ms:.1} ms");
}

// ---------------------------------------------------------------------------
// Test 2: head-of-line blocking immunity
// ---------------------------------------------------------------------------

#[test]
fn hot_tenants_keep_low_latency_while_sixteen_tenants_wait_on_cold_storage() {
    let _serial = serial();
    let fix = fixture();
    let rt = io_runtime();
    let remote = Arc::new(ObjectStore::default());
    const COLD: u32 = 16;
    const HOT: u32 = 4;
    const HOT_REQS: usize = 50;
    const HOT_OFF: u64 = 1 << 20;

    let pool = Arc::new(
        AsyncVmScheduler::new(
            AsyncPoolConfig {
                workers: 2,
                max_in_flight: 64,
                ..Default::default()
            },
            rt.handle().clone(),
        )
        .unwrap(),
    );
    let mut cold_ids = Vec::new();
    for t in 0..COLD {
        let (store, _) =
            SimulatedTieredObjectBlockStore::new(t, &remote, 4096, Duration::from_millis(60), Duration::from_millis(20));
        cold_ids.push(pool.add_tenant(tenant_vm(&fix, store, u64::from(t) + 1)));
    }
    let mut hot_ids = Vec::new();
    for t in COLD..COLD + HOT {
        let (store, state) =
            SimulatedTieredObjectBlockStore::new(t, &remote, 4096, Duration::from_millis(60), Duration::from_millis(20));
        prewarm(&state, HOT_OFF, BLOCK as u64, |_| true);
        hot_ids.push(pool.add_tenant(tenant_vm(&fix, store, u64::from(t) + 1)));
    }

    let (lat, hot_reports, cold_done, cold_in_flight_at_start) = rt.block_on(async {
        // Warm the hot tenants' guest paths (first-touch faults, fd open).
        for (i, &id) in hot_ids.iter().enumerate() {
            for _ in 0..5 {
                let rep = pool.serve_request(id, ingress(b'R', HOT_OFF, BLOCK as u32, 0, 0, 0)).await.unwrap();
                assert_eq!(text(&rep), expect_read(b'R', COLD + i as u32, HOT_OFF, BLOCK));
            }
        }
        pool.reset_stats();

        // Cold tenants loop on never-seen blocks until told to stop.
        let stop = Arc::new(AtomicBool::new(false));
        let cold: Vec<_> = cold_ids
            .iter()
            .enumerate()
            .map(|(t, &id)| {
                let pool = pool.clone();
                let stop = stop.clone();
                tokio::spawn(async move {
                    let mut n = 0u64;
                    while !stop.load(Ordering::Relaxed) {
                        let off = (8 << 20) + n * (64 << 10);
                        let rep = pool.serve_request(id, ingress(b'R', off, BLOCK as u32, 0, 0, 0)).await.unwrap();
                        assert_eq!(text(&rep), expect_read(b'R', t as u32, off, BLOCK));
                        assert_eq!(rep.stats.async_read_yields, 1);
                        n += 1;
                    }
                    n
                })
            })
            .collect();
        // Let every cold tenant park on its first 60 ms GET.
        while pool.stats().async_read_yields < u64::from(COLD) {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        let cold_in_flight_at_start = pool.in_flight();

        // 4 hot clients x 50 requests, paced so the run spans cold completions.
        let hot: Vec<_> = hot_ids
            .iter()
            .enumerate()
            .map(|(i, &id)| {
                let pool = pool.clone();
                tokio::spawn(async move {
                    let mut lat = Vec::with_capacity(HOT_REQS);
                    let mut reps = Vec::with_capacity(HOT_REQS);
                    for _ in 0..HOT_REQS {
                        let t0 = Instant::now();
                        let rep = pool.serve_request(id, ingress(b'R', HOT_OFF, BLOCK as u32, 0, 0, 0)).await.unwrap();
                        lat.push(t0.elapsed().as_micros() as u64);
                        assert_eq!(text(&rep), expect_read(b'R', COLD + i as u32, HOT_OFF, BLOCK));
                        reps.push(rep);
                        tokio::time::sleep(Duration::from_millis(2)).await;
                    }
                    (lat, reps)
                })
            })
            .collect();
        let mut lat = Vec::new();
        let mut hot_reports = Vec::new();
        for h in hot {
            let (l, r) = h.await.unwrap();
            lat.extend(l);
            hot_reports.extend(r);
        }
        stop.store(true, Ordering::Relaxed);
        let mut cold_done = 0;
        for c in cold {
            cold_done += c.await.unwrap();
        }
        (lat, hot_reports, cold_done, cold_in_flight_at_start)
    });

    let stats = pool.stats();
    let mut sorted = lat.clone();
    sorted.sort_unstable();
    let (p50, p90, p99, max) = (
        percentile(&sorted, 0.5),
        percentile(&sorted, 0.9),
        percentile(&sorted, 0.99),
        *sorted.last().unwrap(),
    );
    let hot_vcpu: Vec<u64> = {
        let mut v: Vec<u64> = hot_reports.iter().map(|r| r.vcpu_run_micros).collect();
        v.sort_unstable();
        v
    };
    eprintln!(
        "ST-2 HOL: {} hot requests while {COLD} tenants parked on 60 ms GETs ({cold_in_flight_at_start} turns in flight, \
         {cold_done} cold turns done): client p50 {p50} us p90 {p90} us p99 {p99} us max {max} us; hot vCPU p50 {} us; \
         cold read yields {} sync NVMe exits {} worker utilization {:.2}% max ready depth {}",
        lat.len(),
        percentile(&hot_vcpu, 0.5),
        stats.async_read_yields,
        stats.sync_storage_exits,
        stats.worker_utilization * 100.0,
        stats.max_ready_depth,
    );
    assert_eq!(lat.len(), HOT as usize * HOT_REQS);
    assert!(cold_in_flight_at_start >= COLD as usize);
    for rep in &hot_reports {
        assert_eq!(rep.stats.async_storage_yields, 0, "hot hit must not yield");
        assert!(rep.stats.sync_storage_exits > 0, "hot read went through the NVMe doorbell");
    }
    // Every storage yield in this window came from a (completed) cold turn.
    assert_eq!(stats.async_storage_yields, cold_done);
    assert!(p50 < 200, "hot p50 {p50} us >= 200 us");
}

// ---------------------------------------------------------------------------
// Test 3: multi-page scatter/gather, DMA reset, error propagation
// ---------------------------------------------------------------------------

#[test]
fn mixed_hot_cold_64k_prp_read_lands_exactly_and_reset_scrubs_dma_pages() {
    let _serial = serial();
    let fix = fixture();
    let rt = io_runtime();
    let remote = Arc::new(ObjectStore::default());
    const OFF: u64 = 3 << 20;
    let (store, state) =
        SimulatedTieredObjectBlockStore::new(7, &remote, 4096, Duration::from_millis(25), Duration::from_millis(20));
    // Even blocks of the 16-block range are hot, odd blocks cold.
    prewarm(&state, OFF, 64 << 10, |blk| blk % 2 == 0);
    let pool = AsyncVmScheduler::new(
        AsyncPoolConfig {
            workers: 2,
            max_in_flight: 8,
            ..Default::default()
        },
        rt.handle().clone(),
    )
    .unwrap();
    let id = pool.add_tenant(tenant_vm(&fix, store, 9));

    let rep = rt.block_on(pool.serve_request(id, ingress(b'R', OFF, 64 << 10, 0, 0, 0))).unwrap();
    assert_eq!(text(&rep), expect_read(b'R', 7, OFF, 64 << 10), "every 4 KiB page at its PRP offset");
    assert_eq!(rep.stats.async_read_yields, 1, "one NVMe Read SQE, one yield");
    assert_eq!(state.cold_reads.load(Ordering::Relaxed), 1);
    assert_eq!(state.cold_blocks.load(Ordering::Relaxed), 8, "only the 8 cold blocks were fetched");
    eprintln!(
        "ST-2 64 KiB mixed read: total {} us (storage wait {} us, vCPU {} us), exits {}",
        rep.total_micros, rep.storage_wait_micros, rep.vcpu_run_micros, rep.exits
    );

    // Reset to the template: the pages the device DMA'd must be restored
    // (the 'Z' turn checks the 64 KiB read buffer is zero before reading).
    let reset_pages = pool
        .with_idle_vm(id, |vm| {
            let n = vm.reset_to_template(&fix.l0, [11, 12, 13, 14]).expect("reset");
            enter_request_loop(vm);
            n
        })
        .expect("tenant idle");
    assert!(reset_pages >= 16, "reset restored {reset_pages} pages");
    let rep = rt.block_on(pool.serve_request(id, ingress(b'Z', OFF, 64 << 10, 0, 0, 0))).unwrap();
    assert_eq!(text(&rep), expect_read(b'Z', 7, OFF, 64 << 10));
    assert_eq!(rep.stats.async_storage_yields, 0, "all 16 blocks now hot");
    assert_eq!(state.cold_reads.load(Ordering::Relaxed), 1);
}

#[test]
fn remote_timeout_reaches_guest_as_eio_without_wedging_the_pool() {
    let _serial = serial();
    let fix = fixture();
    let rt = io_runtime();
    let remote = Arc::new(ObjectStore::default());
    let (s0, st0) = SimulatedTieredObjectBlockStore::new(0, &remote, 256, Duration::from_millis(25), Duration::from_millis(20));
    let (s1, _st1) = SimulatedTieredObjectBlockStore::new(1, &remote, 256, Duration::from_millis(25), Duration::from_millis(20));
    st0.fail_cold_reads.store(1, Ordering::Relaxed);
    let pool = Arc::new(
        AsyncVmScheduler::new(
            AsyncPoolConfig {
                workers: 2,
                max_in_flight: 8,
                ..Default::default()
            },
            rt.handle().clone(),
        )
        .unwrap(),
    );
    let a = pool.add_tenant(tenant_vm(&fix, s0, 1));
    let b = pool.add_tenant(tenant_vm(&fix, s1, 2));
    const OFF: u64 = 5 << 20;

    rt.block_on(async {
        let (ra, rb) = tokio::join!(
            pool.serve_request(a, ingress(b'R', OFF, 16 << 10, 0, 0, 0)),
            pool.serve_request(b, ingress(b'R', OFF, 16 << 10, 0, 0, 0)),
        );
        // WASI errno 29 = EIO, at step 2 (the read).
        assert_eq!(text(&ra.unwrap()), "E2:29");
        assert_eq!(text(&rb.unwrap()), expect_read(b'R', 1, OFF, 16 << 10));
        // Same tenant, same blocks: the retry succeeds, and writes + fsync still work.
        let r = pool.serve_request(a, ingress(b'R', OFF, 16 << 10, 0, 0, 0)).await.unwrap();
        assert_eq!(text(&r), expect_read(b'R', 0, OFF, 16 << 10));
        let r = pool.serve_request(a, ingress(b'X', OFF, 16 << 10, 7 << 20, 8192, 42)).await.unwrap();
        assert_eq!(text(&r), expect_rw(0, OFF, 16 << 10, 8192, 42));
    });
    let errors = pool.with_idle_vm(a, |vm| vm.nvme().unwrap().stats().errors).unwrap();
    assert_eq!(errors, 1, "one NVMe command completed with an error status");
    let stats = pool.stats();
    assert_eq!(stats.turns_failed, 0, "a storage error is a guest-visible EIO, not a VMM failure");
    assert_eq!(stats.requests_completed, 4);
    assert_eq!(st0.lsn.load(Ordering::Acquire), 1);
}

// ---------------------------------------------------------------------------
// Test 4: HC_YIELD_ASYNC + storage in one turn, AsyncWarmVm, admission bound
// ---------------------------------------------------------------------------

#[test]
fn yield_async_and_cold_storage_share_one_turn_and_admission_is_bounded() {
    let _serial = serial();
    let fix = fixture();
    let rt = io_runtime();
    let remote = Arc::new(ObjectStore::default());
    let (s0, _) = SimulatedTieredObjectBlockStore::new(0, &remote, 256, Duration::from_millis(25), Duration::from_millis(20));
    let (s1, _) = SimulatedTieredObjectBlockStore::new(1, &remote, 256, Duration::from_millis(25), Duration::from_millis(20));
    let pool = AsyncVmScheduler::new(
        AsyncPoolConfig {
            workers: 1,
            max_in_flight: 2,
            ..Default::default()
        },
        rt.handle().clone(),
    )
    .unwrap();
    let id = pool.add_tenant(tenant_vm(&fix, s0, 1));

    // A cooperative HC_YIELD_ASYNC (no fetch descriptor) resumes inline, then
    // the same turn parks on a cold read.
    let rep = rt.block_on(pool.serve_request(id, ingress(b'Y', 1 << 20, 8192, 0, 0, 0))).unwrap();
    assert_eq!(text(&rep), expect_read(b'Y', 0, 1 << 20, 8192));
    assert_eq!(rep.stats.async_fetch_yields, 1);
    assert_eq!(rep.stats.async_read_yields, 1);

    // Admission: 2 turns in flight, the third is refused without blocking.
    let r1 = pool.try_submit(id, TurnInput::Request(ingress(b'R', 2 << 20, 4096, 0, 0, 0))).unwrap();
    let r2 = pool.try_submit(id, TurnInput::Request(ingress(b'R', 3 << 20, 4096, 0, 0, 0))).unwrap();
    assert_eq!(pool.in_flight(), 2);
    assert_eq!(
        pool.try_submit(id, TurnInput::Request(ingress(b'R', 4 << 20, 4096, 0, 0, 0))).err(),
        Some(SubmitError::Full)
    );
    let (a, b) = rt.block_on(async { (r1.await.unwrap().unwrap(), r2.await.unwrap().unwrap()) });
    assert_eq!(text(&a), expect_read(b'R', 0, 2 << 20, 4096));
    assert_eq!(text(&b), expect_read(b'R', 0, 3 << 20, 4096));
    assert_eq!(pool.in_flight(), 0);

    // Layer 1: one VM driven directly from async code.
    let mut vm = AsyncWarmVm::new(tenant_vm(&fix, s1, 2));
    let rep = rt
        .block_on(vm.serve_request_async(&ingress(b'X', 1 << 20, 8192, 2 << 20, 8192, 77)))
        .unwrap();
    assert_eq!(text(&rep), expect_rw(1, 1 << 20, 8192, 8192, 77));
    assert_eq!(rep.stats.async_read_yields, 1);
    assert_eq!(rep.stats.async_commit_yields, 1);
    assert!(rep.storage_wait_micros >= 45_000, "waited {} us", rep.storage_wait_micros);
    let rep = rt.block_on(vm.serve_request_async(&ingress(b'R', 1 << 20, 8192, 0, 0, 0))).unwrap();
    assert_eq!(rep.stats.async_storage_yields, 0);
}
