//! Track ST-1 end-to-end: the sector-masked NVMe write overlay, its
//! two-threshold spill policy, and NVMe controller + disk state inside
//! portable `L1`/`L2` snapshot layers, against a reference versioned block
//! store whose snapshot token is a `[u8; 8]` LSN.
//!
//! 1. Write churn on `/nvme` and `/dev/nvme0n1`: `0` commits before `fsync`,
//!    one commit of sorted, coalesced runs on it, overlay-served re-reads.
//! 2. `max_unflushed_bytes = 256 KiB` / `max_snapshot_overlay_bytes = 32 KiB`:
//!    bounded spills while streaming 1 MiB, small overlays inline in `L2`,
//!    large ones committed at capture.
//! 3. `L2` hibernation with unflushed writes, VM destroyed, layer shipped as
//!    bytes, two CoW clones resumed at the layer's token without re-probing
//!    the controller; clone writes stay isolated.
//! 4. `reset_to_template` rolls guest RAM and disk back to an `L1` taken
//!    after `/nvme` setup; a fresh VM restored from the portable `L1` agrees.
//! 5. Writes to a file that stays open, without `fsync`, reach the disk by
//!    the `HC_READY_FOR_REQUEST` checkpoint, the end of a request turn and
//!    guest exit (the FS cache writes back there, not after every write).

use kvm_ioctls::Kvm;
use offscript_unikernel_abi::*;
use offscript_unikernel_vmm::nvme_emu::{
    NvmeBlockBackend, NvmeDisk, NvmeOverlayConfig, StorageRestoreMode,
};
use offscript_unikernel_vmm::snapshot::{
    MaterializedSnapshot, PreemptHandle, SnapshotLayer, SuspendOutcome, WarmVm, sha256_bytes,
};
use offscript_unikernel_vmm::{RunRequest, UnikernelImage, precompile_for_unikernel};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

// ---------------------------------------------------------------------------
// Reference versioned block store (`type SnapshotToken = [u8; 8]`)

const BLOCK: u64 = 4096;
type Blocks = HashMap<u64, Arc<[u8; BLOCK as usize]>>;

#[derive(Clone, Debug)]
enum Event {
    Read { branch: u32, off: u64, len: usize },
    Commit { branch: u32, lsn: u64, runs: Vec<(u64, usize)> },
    Rewind { branch: u32, lsn: u64 },
}

struct ServiceState {
    /// Every committed version, by globally unique LSN (`0` = blank disk).
    versions: HashMap<u64, Arc<Blocks>>,
    next_lsn: u64,
    next_branch: u32,
    events: Vec<Event>,
    /// Reads of these offsets on `branch` kick the running vCPU (`L2` suspend).
    kick_branch: u32,
    kick_offsets: Vec<u64>,
    kick: Option<PreemptHandle>,
}

/// Durable storage service shared by every branch: survives the VMs and
/// emulators that hold [`VersionedBlockStore`] handles.
struct StoreService {
    size: u64,
    state: Mutex<ServiceState>,
}

impl StoreService {
    fn new(size: u64) -> Arc<Self> {
        let mut versions = HashMap::new();
        versions.insert(0, Arc::new(Blocks::new()));
        Arc::new(Self {
            size,
            state: Mutex::new(ServiceState {
                versions,
                next_lsn: 1,
                next_branch: 0,
                events: Vec::new(),
                kick_branch: u32::MAX,
                kick_offsets: Vec::new(),
                kick: None,
            }),
        })
    }

    /// Open a handle at `token` (`[u8; 8]` LSN). Both modes get an isolated
    /// branch: commits create new LSNs on top of `token` and never touch it.
    fn open(self: &Arc<Self>, token: &[u8], _mode: StorageRestoreMode) -> VersionedBlockStore {
        let lsn = u64::from_le_bytes(token.try_into().expect("8-byte LSN token"));
        let mut st = self.state.lock().unwrap();
        let head = st.versions.get(&lsn).expect("unknown LSN").clone();
        let branch = st.next_branch;
        st.next_branch += 1;
        VersionedBlockStore { svc: self.clone(), branch, lsn, head }
    }

    fn create(self: &Arc<Self>) -> VersionedBlockStore {
        self.open(&0u64.to_le_bytes(), StorageRestoreMode::ResumeExclusive)
    }

    fn arm_kick(&self, branch: u32, offsets: &[u64]) {
        let mut st = self.state.lock().unwrap();
        st.kick_branch = branch;
        st.kick_offsets = offsets.to_vec();
    }

    fn set_kick_handle(&self, handle: PreemptHandle) {
        self.state.lock().unwrap().kick = Some(handle);
    }

    fn events(&self) -> Vec<Event> {
        self.state.lock().unwrap().events.clone()
    }

    fn commits(&self, branch: u32) -> Vec<(u64, Vec<(u64, usize)>)> {
        self.events()
            .into_iter()
            .filter_map(|e| match e {
                Event::Commit { branch: b, lsn, runs } if b == branch => Some((lsn, runs)),
                _ => None,
            })
            .collect()
    }

    /// Bytes of version `lsn`.
    fn read_version(&self, lsn: u64, off: u64, len: usize) -> Vec<u8> {
        let blocks = self.state.lock().unwrap().versions[&lsn].clone();
        let mut out = vec![0u8; len];
        read_blocks(&blocks, off, &mut out);
        out
    }
}

fn read_blocks(blocks: &Blocks, off: u64, buf: &mut [u8]) {
    let mut pos = off;
    let mut done = 0;
    while done < buf.len() {
        let in_block = (pos % BLOCK) as usize;
        let n = (BLOCK as usize - in_block).min(buf.len() - done);
        match blocks.get(&(pos / BLOCK)) {
            Some(b) => buf[done..done + n].copy_from_slice(&b[in_block..in_block + n]),
            None => buf[done..done + n].fill(0),
        }
        done += n;
        pos += n as u64;
    }
}

/// One branch of the store: an O(1) CoW snapshot (`Arc<Blocks>`) per LSN.
struct VersionedBlockStore {
    svc: Arc<StoreService>,
    branch: u32,
    lsn: u64,
    head: Arc<Blocks>,
}

impl NvmeBlockBackend for VersionedBlockStore {
    type SnapshotToken = [u8; 8];

    fn size(&self) -> u64 {
        self.svc.size
    }

    fn read_at(&self, off: u64, buf: &mut [u8]) -> std::io::Result<()> {
        read_blocks(&self.head, off, buf);
        let kick = {
            let mut st = self.svc.state.lock().unwrap();
            st.events.push(Event::Read { branch: self.branch, off, len: buf.len() });
            let end = off + buf.len() as u64;
            let hit = if st.kick_branch == self.branch {
                st.kick_offsets.iter().position(|&m| (off..end).contains(&m))
            } else {
                None
            };
            match hit {
                Some(i) => {
                    st.kick_offsets.remove(i);
                    st.kick.clone()
                }
                None => None,
            }
        };
        // On the vCPU thread: the next `KVM_RUN` returns `EINTR` right after
        // this read completes, so the suspend point is deterministic.
        if let Some(k) = kick {
            k.kick();
        }
        Ok(())
    }

    fn commit_batch(&mut self, runs: &[(u64, &[u8])]) -> std::io::Result<()> {
        for w in runs.windows(2) {
            assert!(w[0].0 + w[0].1.len() as u64 <= w[1].0, "commit runs must be sorted and non-overlapping");
        }
        let mut blocks = (*self.head).clone();
        for &(off, data) in runs {
            assert!(off + data.len() as u64 <= self.svc.size, "commit beyond the namespace");
            let mut pos = off;
            let mut src = data;
            while !src.is_empty() {
                let idx = pos / BLOCK;
                let in_block = (pos % BLOCK) as usize;
                let n = (BLOCK as usize - in_block).min(src.len());
                let mut block = blocks.get(&idx).map_or([0u8; BLOCK as usize], |b| **b);
                block[in_block..in_block + n].copy_from_slice(&src[..n]);
                blocks.insert(idx, Arc::new(block));
                pos += n as u64;
                src = &src[n..];
            }
        }
        let head = Arc::new(blocks);
        let mut st = self.svc.state.lock().unwrap();
        let lsn = st.next_lsn;
        st.next_lsn += 1;
        st.versions.insert(lsn, head.clone());
        st.events.push(Event::Commit {
            branch: self.branch,
            lsn,
            runs: runs.iter().map(|(o, d)| (*o, d.len())).collect(),
        });
        self.lsn = lsn;
        self.head = head;
        Ok(())
    }

    fn durable_token(&self) -> [u8; 8] {
        self.lsn.to_le_bytes()
    }

    fn rewind_to_token(&mut self, token: &[u8]) -> std::io::Result<()> {
        let lsn = u64::from_le_bytes(token.try_into().map_err(std::io::Error::other)?);
        let mut st = self.svc.state.lock().unwrap();
        let head = st.versions.get(&lsn).ok_or_else(|| std::io::Error::other("unknown LSN"))?.clone();
        st.events.push(Event::Rewind { branch: self.branch, lsn });
        self.lsn = lsn;
        self.head = head;
        Ok(())
    }
}

/// Runs are sorted and strictly separated (adjacent extents were coalesced).
fn assert_coalesced(runs: &[(u64, usize)]) {
    for w in runs.windows(2) {
        assert!(w[0].0 + (w[0].1 as u64) < w[1].0, "runs not coalesced: {runs:?}");
    }
}

fn position(events: &[Event], pred: impl Fn(&Event) -> bool) -> usize {
    events.iter().position(pred).expect("event not found")
}

/// A backend read on `branch` covering byte `at` (the guest's marker reads).
fn marker(branch: u32, at: u64) -> impl Fn(&Event) -> bool {
    move |e| matches!(e, Event::Read { branch: b, off, len } if *b == branch && (*off..*off + *len as u64).contains(&at))
}

// ---------------------------------------------------------------------------
// Fixture: WASI "rt" runtime in Slot 0, `L0` captured once

const DISK_SIZE: u64 = 64 << 20;

const RT_WAT: &str = r#"
(module
  (import "wasi_snapshot_preview1" "fd_write" (func $fd_write (param i32 i32 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_read" (func $fd_read (param i32 i32 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_seek" (func $fd_seek (param i32 i64 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_sync" (func $fd_sync (param i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_close" (func $fd_close (param i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_filestat_get" (func $fd_filestat_get (param i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_prestat_get" (func $fd_prestat_get (param i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_prestat_dir_name" (func $fd_prestat_dir_name (param i32 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "path_open" (func $path_open (param i32 i32 i32 i32 i32 i64 i64 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "proc_exit" (func $proc_exit (param i32)))
  (memory (export "memory") 4)
  (func (export "func/fs_runtime_start"))
  (export "fd_write" (func $fd_write))
  (export "fd_read" (func $fd_read))
  (export "fd_seek" (func $fd_seek))
  (export "fd_sync" (func $fd_sync))
  (export "fd_close" (func $fd_close))
  (export "fd_filestat_get" (func $fd_filestat_get))
  (export "fd_prestat_get" (func $fd_prestat_get))
  (export "fd_prestat_dir_name" (func $fd_prestat_dir_name))
  (export "path_open" (func $path_open))
  (export "proc_exit" (func $proc_exit))
)
"#;

/// Imports, memory and helpers shared by every unit. Memory map: iovecs and
/// WASI out-params in `0..512`, strings at `1024..`, small buffers at
/// `4096..12288`, 64 KiB buffers at `65536`, `131072`, `196608` (`$expect`
/// reads into `196608` and compares against `229376`, so `n <= 32 KiB`).
const PRELUDE: &str = r#"
  (import "rt" "fd_write" (func $fd_write (param i32 i32 i32 i32) (result i32)))
  (import "rt" "fd_read" (func $fd_read (param i32 i32 i32 i32) (result i32)))
  (import "rt" "fd_seek" (func $fd_seek (param i32 i64 i32 i32) (result i32)))
  (import "rt" "fd_sync" (func $fd_sync (param i32) (result i32)))
  (import "rt" "fd_close" (func $fd_close (param i32) (result i32)))
  (import "rt" "fd_filestat_get" (func $fd_filestat_get (param i32 i32) (result i32)))
  (import "rt" "fd_prestat_get" (func $fd_prestat_get (param i32 i32) (result i32)))
  (import "rt" "fd_prestat_dir_name" (func $fd_prestat_dir_name (param i32 i32 i32) (result i32)))
  (import "rt" "path_open" (func $path_open (param i32 i32 i32 i32 i32 i64 i64 i32 i32) (result i32)))
  (import "rt" "proc_exit" (func $proc_exit (param i32)))
  (import "rt" "memory" (memory 4))
  (export "memory" (memory 0))

  (func $out (param $p i32) (param $n i32)
    (i32.store (i32.const 0) (local.get $p))
    (i32.store (i32.const 4) (local.get $n))
    (drop (call $fd_write (i32.const 1) (i32.const 0) (i32.const 1) (i32.const 8))))

  (func $check (param $err i32) (param $code i32)
    (if (i32.ne (local.get $err) (i32.const 0)) (then (call $proc_exit (local.get $code)))))

  ;; Preopen whose name is `len` bytes with byte `c1` at index 1 ("/nvme", "/dev").
  (func $find_preopen (param $len i32) (param $c1 i32) (result i32)
    (local $fd i32)
    (local.set $fd (i32.const 3))
    (loop $l
      (if (i32.eqz (call $fd_prestat_get (local.get $fd) (i32.const 16)))
        (then
          (if (i32.eq (i32.load (i32.const 20)) (local.get $len))
            (then
              (drop (call $fd_prestat_dir_name (local.get $fd) (i32.const 32) (local.get $len)))
              (if (i32.eq (i32.load8_u (i32.const 33)) (local.get $c1))
                (then (return (local.get $fd))))))))
      (local.set $fd (i32.add (local.get $fd) (i32.const 1)))
      (br_if $l (i32.lt_u (local.get $fd) (i32.const 32))))
    (call $proc_exit (i32.const 90))
    (i32.const -1))

  ;; oflags: 0 = existing, 9 = CREAT | TRUNC.
  (func $open (param $dir i32) (param $path i32) (param $plen i32) (param $oflags i32) (param $code i32) (result i32)
    (call $check (call $path_open (local.get $dir) (i32.const 0) (local.get $path) (local.get $plen) (local.get $oflags)
                       (i64.const -1) (i64.const -1) (i32.const 0) (i32.const 48)) (local.get $code))
    (i32.load (i32.const 48)))

  (func $try_open (param $dir i32) (param $path i32) (param $plen i32) (result i32)
    (if (result i32) (i32.eqz (call $path_open (local.get $dir) (i32.const 0) (local.get $path) (local.get $plen) (i32.const 0)
                                    (i64.const -1) (i64.const -1) (i32.const 0) (i32.const 48)))
      (then (i32.load (i32.const 48)))
      (else (i32.const -1))))

  (func $pwrite (param $fd i32) (param $off i64) (param $p i32) (param $n i32) (param $code i32)
    (call $check (call $fd_seek (local.get $fd) (local.get $off) (i32.const 0) (i32.const 88)) (local.get $code))
    (i32.store (i32.const 64) (local.get $p))
    (i32.store (i32.const 68) (local.get $n))
    (call $check (call $fd_write (local.get $fd) (i32.const 64) (i32.const 1) (i32.const 80)) (local.get $code))
    (if (i32.ne (i32.load (i32.const 80)) (local.get $n)) (then (call $proc_exit (local.get $code)))))

  (func $pread (param $fd i32) (param $off i64) (param $p i32) (param $n i32) (param $code i32) (result i32)
    (call $check (call $fd_seek (local.get $fd) (local.get $off) (i32.const 0) (i32.const 88)) (local.get $code))
    (i32.store (i32.const 64) (local.get $p))
    (i32.store (i32.const 68) (local.get $n))
    (call $check (call $fd_read (local.get $fd) (i32.const 64) (i32.const 1) (i32.const 80)) (local.get $code))
    (i32.load (i32.const 80)))

  (func $dev_size (param $fd i32) (result i64)
    (call $check (call $fd_filestat_get (local.get $fd) (i32.const 256)) (i32.const 91))
    (i64.load (i32.const 288)))

  ;; byte i = (i * 13 + seed) & 255
  (func $fill (param $p i32) (param $n i32) (param $seed i32)
    (local $i i32)
    (block $done
      (loop $l
        (br_if $done (i32.ge_u (local.get $i) (local.get $n)))
        (i32.store8 (i32.add (local.get $p) (local.get $i)) (i32.add (i32.mul (local.get $i) (i32.const 13)) (local.get $seed)))
        (local.set $i (i32.add (local.get $i) (i32.const 1)))
        (br $l))))

  (func $memset (param $p i32) (param $n i32) (param $v i32)
    (local $i i32)
    (block $done
      (loop $l
        (br_if $done (i32.ge_u (local.get $i) (local.get $n)))
        (i32.store8 (i32.add (local.get $p) (local.get $i)) (local.get $v))
        (local.set $i (i32.add (local.get $i) (i32.const 1)))
        (br $l))))

  (func $memeq (param $a i32) (param $b i32) (param $n i32) (result i32)
    (local $i i32)
    (block $done
      (loop $l
        (br_if $done (i32.ge_u (local.get $i) (local.get $n)))
        (if (i32.ne (i32.load8_u (i32.add (local.get $a) (local.get $i)))
                    (i32.load8_u (i32.add (local.get $b) (local.get $i))))
          (then (return (i32.const 0))))
        (local.set $i (i32.add (local.get $i) (i32.const 1)))
        (br $l)))
    (i32.const 1))

  (func $iszero (param $p i32) (param $n i32) (result i32)
    (local $i i32)
    (block $done
      (loop $l
        (br_if $done (i32.ge_u (local.get $i) (local.get $n)))
        (if (i32.load8_u (i32.add (local.get $p) (local.get $i))) (then (return (i32.const 0))))
        (local.set $i (i32.add (local.get $i) (i32.const 1)))
        (br $l)))
    (i32.const 1))

  ;; Read `n` bytes at `off` and compare with `$fill(seed)`; exit `code` on mismatch.
  (func $expect (param $fd i32) (param $off i64) (param $n i32) (param $seed i32) (param $code i32)
    (if (i32.ne (call $pread (local.get $fd) (local.get $off) (i32.const 196608) (local.get $n) (local.get $code)) (local.get $n))
      (then (call $proc_exit (local.get $code))))
    (call $fill (i32.const 229376) (local.get $n) (local.get $seed))
    (if (i32.eqz (call $memeq (i32.const 196608) (i32.const 229376) (local.get $n)))
      (then (call $proc_exit (local.get $code)))))
"#;

fn unit(body: &str) -> Vec<u8> {
    let wat = format!("(module {PRELUDE} {body})");
    precompile_for_unikernel(wat.as_bytes(), 256 << 10).expect("precompiling WASI unit")
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).parent().unwrap().parent().unwrap().to_path_buf()
}

struct Fixture {
    kvm: Kvm,
    kernel: UnikernelImage,
    l0_layer: SnapshotLayer,
    l0: MaterializedSnapshot,
    l0_sha256: [u8; 32],
}

fn fixture() -> &'static Fixture {
    static FIX: OnceLock<Fixture> = OnceLock::new();
    FIX.get_or_init(|| {
        let kvm = Kvm::new().unwrap();
        let elf = std::fs::read(repo_root().join("target/x86_64-unknown-none/test262/offscript-unikernel"))
            .expect("reading built offscript-unikernel ELF (build crates/unikernel first)");
        let rt = precompile_for_unikernel(RT_WAT.as_bytes(), 256 << 10).unwrap();
        let kernel = UnikernelImage::load_elf_with_capabilities(&elf, Some(&rt), [None, None, None, None], None, None, 0)
            .expect("packing Slot 0");
        let l0_layer = WarmVm::capture_l0_base(&kvm, &kernel, 8 << 20, 256 << 10).expect("L0 capture");
        let l0_sha256 = sha256_bytes(&l0_layer.to_bytes(true).unwrap());
        let l0 = MaterializedSnapshot::from_layers(&l0_layer, &[]).expect("L0 materialize");
        Fixture { kvm, kernel, l0_layer, l0, l0_sha256 }
    })
}

fn run_req() -> RunRequest<'static> {
    RunRequest {
        export_name: "_start",
        call_kind: CALL_UNIT_TO_UNIT,
        gc_heap_initial_bytes: 256 << 10,
        slot3_size_bytes: 8 << 20,
        ..Default::default()
    }
}

fn boot(fix: &Fixture, cwasm: &[u8], disk: NvmeDisk) -> WarmVm {
    let mut vm = WarmVm::restore_from_layers(&fix.kvm, &fix.kernel, &fix.l0, &[], Some(cwasm), [1, 2, 3, 4], 1)
        .expect("restoring WarmVm from L0");
    assert!(vm.attach_nvme(offscript_unikernel_vmm::nvme_emu::NvmeEmulator::new(disk)).is_none());
    vm
}

fn expect_suspended(out: SuspendOutcome) -> SnapshotLayer {
    match out {
        SuspendOutcome::Suspended { layer, cooperative, console_so_far, .. } => {
            assert!(!cooperative, "suspended by the storage-triggered kick");
            assert!(console_so_far.is_empty(), "unexpected console before suspend: {console_so_far:?}");
            layer
        }
        SuspendOutcome::Completed(rep) => {
            panic!("guest finished instead of suspending: status {} code {} {:?}", rep.status, rep.result_i32(), rep.console)
        }
    }
}

fn expect_completed(out: SuspendOutcome) -> String {
    match out {
        SuspendOutcome::Completed(rep) => {
            assert_eq!(rep.status, STATUS_OK, "exit code {} console {:?}", rep.result_i32(), rep.console);
            rep.console
        }
        SuspendOutcome::Suspended { .. } => panic!("unexpected suspend"),
    }
}

// ---------------------------------------------------------------------------
// 1. Write churn coalescing & zero-RMW overlay

const CHURN_WAT: &str = r#"
  (data (i32.const 1024) "hot.db")
  (data (i32.const 1040) "nvme0n1")
  (data (i32.const 1056) "churn-ok ")
  (data (i32.const 1072) "durable-ok\n")

  ;; Final values of the churned blocks (seeds from the last writer of each).
  (func $verify (param $fd i32) (param $raw i32) (param $r i64) (param $code i32)
    (local $k i32)
    (loop $blocks
      (call $expect (local.get $fd) (i64.extend_i32_u (i32.mul (local.get $k) (i32.const 4096))) (i32.const 4096)
                    (i32.add (i32.mul (i32.add (i32.const 36) (local.get $k)) (i32.const 3)) (i32.const 7)) (local.get $code))
      (local.set $k (i32.add (local.get $k) (i32.const 1)))
      (br_if $blocks (i32.lt_u (local.get $k) (i32.const 4))))
    (call $expect (local.get $raw) (local.get $r) (i32.const 512) (i32.const 196) (i32.add (local.get $code) (i32.const 1)))
    (call $expect (local.get $raw) (i64.add (local.get $r) (i64.const 512)) (i32.const 512) (i32.const 186) (i32.add (local.get $code) (i32.const 2)))
    (call $expect (local.get $raw) (i64.add (local.get $r) (i64.const 1024)) (i32.const 512) (i32.const 191) (i32.add (local.get $code) (i32.const 3)))
    (call $expect (local.get $raw) (i64.add (local.get $r) (i64.const 8192)) (i32.const 4096) (i32.const 275) (i32.add (local.get $code) (i32.const 4))))

  (func (export "_start")
    (local $nvme i32) (local $dev i32) (local $fd i32) (local $raw i32) (local $size i64) (local $r i64) (local $i i32)
    (local.set $nvme (call $find_preopen (i32.const 5) (i32.const 110)))
    (local.set $dev (call $find_preopen (i32.const 4) (i32.const 100)))
    ;; Setup (auto-formats /nvme): 32 KiB file, fsync.
    (local.set $fd (call $open (local.get $nvme) (i32.const 1024) (i32.const 6) (i32.const 9) (i32.const 10)))
    (call $fill (i32.const 65536) (i32.const 32768) (i32.const 1))
    (call $pwrite (local.get $fd) (i64.const 0) (i32.const 65536) (i32.const 32768) (i32.const 11))
    (call $check (call $fd_sync (local.get $fd)) (i32.const 12))
    (local.set $raw (call $open (local.get $dev) (i32.const 1040) (i32.const 7) (i32.const 0) (i32.const 13)))
    (local.set $size (call $dev_size (local.get $raw)))
    (local.set $r (i64.sub (local.get $size) (i64.const 1048576)))
    ;; Marker M1.
    (drop (call $pread (local.get $raw) (i64.sub (local.get $size) (i64.const 4096)) (i32.const 8192) (i32.const 4096) (i32.const 14)))
    ;; 40 rounds: 4 KiB file blocks, 512 B raw sectors and a 4 KiB raw block.
    (loop $churn
      (call $fill (i32.const 65536) (i32.const 4096) (i32.add (i32.mul (local.get $i) (i32.const 3)) (i32.const 7)))
      (call $pwrite (local.get $fd) (i64.extend_i32_u (i32.mul (i32.rem_u (local.get $i) (i32.const 4)) (i32.const 4096)))
                    (i32.const 65536) (i32.const 4096) (i32.const 15))
      (call $fill (i32.const 131072) (i32.const 512) (i32.add (i32.mul (local.get $i) (i32.const 5)) (i32.const 1)))
      (call $pwrite (local.get $raw) (i64.add (local.get $r) (i64.extend_i32_u (i32.mul (i32.rem_u (local.get $i) (i32.const 3)) (i32.const 512))))
                    (i32.const 131072) (i32.const 512) (i32.const 16))
      (call $fill (i32.const 135168) (i32.const 4096) (i32.add (i32.mul (local.get $i) (i32.const 7)) (i32.const 2)))
      (call $pwrite (local.get $raw) (i64.add (local.get $r) (i64.const 8192)) (i32.const 135168) (i32.const 4096) (i32.const 17))
      (local.set $i (i32.add (local.get $i) (i32.const 1)))
      (br_if $churn (i32.lt_u (local.get $i) (i32.const 40))))
    (call $verify (local.get $fd) (local.get $raw) (local.get $r) (i32.const 20))
    (call $out (i32.const 1056) (i32.const 9))
    ;; Marker M2, fsync (one NVMe Flush), marker M3, then re-read from the backend.
    (drop (call $pread (local.get $raw) (i64.sub (local.get $size) (i64.const 8192)) (i32.const 8192) (i32.const 4096) (i32.const 30)))
    (call $check (call $fd_sync (local.get $raw)) (i32.const 31))
    (drop (call $pread (local.get $raw) (i64.sub (local.get $size) (i64.const 12288)) (i32.const 8192) (i32.const 4096) (i32.const 32)))
    (call $verify (local.get $fd) (local.get $raw) (local.get $r) (i32.const 40))
    (call $out (i32.const 1072) (i32.const 11))
    (drop (call $fd_close (local.get $fd)))
    (drop (call $fd_close (local.get $raw))))
"#;

#[test]
fn kvm_write_churn_coalesces_in_overlay_until_fsync() {
    let fix = fixture();
    let svc = StoreService::new(DISK_SIZE);
    let store = svc.create();
    let branch = store.branch;
    let disk = NvmeDisk::from_backend(store).unwrap();
    let mut vm = boot(fix, &unit(CHURN_WAT), disk);
    let rep = vm.run_to_completion(&run_req()).expect("running churn guest");
    assert_eq!(rep.status, STATUS_OK, "exit code {} console {:?}", rep.result_i32(), rep.console);
    assert_eq!(rep.console, "churn-ok durable-ok\n");

    let events = svc.events();
    let r = DISK_SIZE - (1 << 20);
    let m1 = position(&events, marker(branch, DISK_SIZE - 4096));
    let m2 = position(&events, marker(branch, DISK_SIZE - 8192));
    let m3 = position(&events, marker(branch, DISK_SIZE - 12288));
    let churn = &events[m1..m2];
    let commits_in = |evs: &[Event]| evs.iter().filter(|e| matches!(e, Event::Commit { .. })).count();
    assert_eq!(commits_in(churn), 0, "no commit_batch before fsync");
    let raw_reads = churn
        .iter()
        .filter(|e| matches!(e, Event::Read { off, len, .. } if *off < r + 12288 && off + *len as u64 > r))
        .count();
    assert_eq!(raw_reads, 0, "re-reads of unflushed raw sectors never reach the backend");
    let flush: Vec<&Event> = events[m2..m3].iter().filter(|e| matches!(e, Event::Commit { .. })).collect();
    assert_eq!(flush.len(), 1, "exactly one commit_batch on fsync");
    let Event::Commit { runs, lsn, .. } = flush[0] else { unreachable!() };
    assert_coalesced(runs);
    assert!(runs.contains(&(r, 1536)), "3 hot 512 B sectors coalesce into one run: {runs:?}");
    assert!(runs.contains(&(r + 8192, 4096)), "{runs:?}");
    let flushed: usize = runs.iter().map(|r| r.1).sum();
    let emu = vm.detach_nvme().unwrap().unwrap();
    let st = emu.disk().overlay_stats();
    let s = emu.stats();
    eprintln!(
        "churn: guest wrote {} KiB in {} write cmds; fsync committed {} runs / {} B (LSN {lsn}); \
         rewritten sectors {}; overlay reads: {} full hits, {} partial, {} passthrough; peak dirty {} KiB",
        s.bytes_written >> 10, s.writes, runs.len(), flushed, st.rewritten_sectors, st.read_full_hits,
        st.read_partial, st.read_passthrough, st.peak_dirty_bytes >> 10
    );
    // Raw sectors and blocks rewrite in place in the overlay. The file's
    // blocks straddle 4 KiB (512 B clusters after the root directory's), so
    // they go through the guest's FS cache, which absorbs their churn until
    // the fsync instead of writing them back after every write.
    assert!(st.rewritten_sectors >= 37 + 39 * 8, "hot blocks rewrote in place: {st:?}");
    // The 4 raw re-reads must be overlay hits; file re-reads may instead be
    // served by the guest's own block cache without reaching the device.
    assert!(st.read_full_hits >= 4, "verify reads served by the overlay: {st:?}");
    assert!(flushed < 64 << 10, "flush carries unique dirty sectors only ({flushed} B)");
    assert_eq!(emu.disk().unflushed_bytes(), 0);
    assert_eq!(emu.disk().durable_token().as_slice(), &lsn.to_le_bytes());
    assert_eq!(s.errors, 0);
    // Committed bytes match what the guest last wrote.
    let mut want = vec![0u8; 512];
    for (i, b) in want.iter_mut().enumerate() {
        *b = (i * 13 + 196) as u8;
    }
    assert_eq!(svc.read_version(*lsn, r, 512), want);
}

// ---------------------------------------------------------------------------
// 2. Two-threshold auto-spill

const SPILL_WAT: &str = r#"
  (data (i32.const 1040) "nvme0n1")
  (data (i32.const 1072) "spill-ok\n")

  (func (export "_start")
    (local $dev i32) (local $raw i32) (local $size i64) (local $k i32)
    (local.set $dev (call $find_preopen (i32.const 4) (i32.const 100)))
    (local.set $raw (call $open (local.get $dev) (i32.const 1040) (i32.const 7) (i32.const 0) (i32.const 10)))
    (local.set $size (call $dev_size (local.get $raw)))
    ;; A: 16 KiB unflushed, then marker K1 (host captures L2 #1).
    (call $fill (i32.const 65536) (i32.const 16384) (i32.const 1))
    (call $pwrite (local.get $raw) (i64.const 0) (i32.const 65536) (i32.const 16384) (i32.const 11))
    (drop (call $pread (local.get $raw) (i64.sub (local.get $size) (i64.const 4096)) (i32.const 8192) (i32.const 4096) (i32.const 12)))
    ;; B: +96 KiB unflushed at 1 MiB, then marker K2 (L2 #2).
    (loop $b
      (call $fill (i32.const 65536) (i32.const 32768) (i32.add (i32.const 2) (local.get $k)))
      (call $pwrite (local.get $raw) (i64.add (i64.const 1048576) (i64.extend_i32_u (i32.mul (local.get $k) (i32.const 32768))))
                    (i32.const 65536) (i32.const 32768) (i32.const 13))
      (local.set $k (i32.add (local.get $k) (i32.const 1)))
      (br_if $b (i32.lt_u (local.get $k) (i32.const 3))))
    (drop (call $pread (local.get $raw) (i64.sub (local.get $size) (i64.const 8192)) (i32.const 8192) (i32.const 4096) (i32.const 14)))
    ;; C: stream 1 MiB at 4 MiB in 64 KiB writes, never fsync'd.
    (local.set $k (i32.const 0))
    (loop $c
      (call $fill (i32.const 65536) (i32.const 65536) (i32.add (i32.const 100) (local.get $k)))
      (call $pwrite (local.get $raw) (i64.add (i64.const 4194304) (i64.extend_i32_u (i32.mul (local.get $k) (i32.const 65536))))
                    (i32.const 65536) (i32.const 65536) (i32.const 15))
      (local.set $k (i32.add (local.get $k) (i32.const 1)))
      (br_if $c (i32.lt_u (local.get $k) (i32.const 16))))
    ;; Everything reads back: committed at snapshot, spilled, still staged.
    (call $expect (local.get $raw) (i64.const 0) (i32.const 16384) (i32.const 1) (i32.const 20))
    (local.set $k (i32.const 0))
    (loop $vb
      (call $expect (local.get $raw) (i64.add (i64.const 1048576) (i64.extend_i32_u (i32.mul (local.get $k) (i32.const 32768))))
                    (i32.const 32768) (i32.add (i32.const 2) (local.get $k)) (i32.const 21))
      (local.set $k (i32.add (local.get $k) (i32.const 1)))
      (br_if $vb (i32.lt_u (local.get $k) (i32.const 3))))
    (local.set $k (i32.const 0))
    (loop $vc
      ;; 16 KiB piece k of 64 KiB chunk k/4: seed 100 + k/4 + (k%4) * 16384 * 13.
      (call $expect (local.get $raw) (i64.add (i64.const 4194304) (i64.extend_i32_u (i32.mul (local.get $k) (i32.const 16384))))
                    (i32.const 16384)
                    (i32.add (i32.add (i32.const 100) (i32.shr_u (local.get $k) (i32.const 2)))
                             (i32.mul (i32.and (local.get $k) (i32.const 3)) (i32.const 212992)))
                    (i32.const 22))
      (local.set $k (i32.add (local.get $k) (i32.const 1)))
      (br_if $vc (i32.lt_u (local.get $k) (i32.const 64))))
    (call $out (i32.const 1072) (i32.const 9)))
"#;

#[test]
fn kvm_two_threshold_spill_bounds_overlay_and_snapshot_size() {
    let fix = fixture();
    let svc = StoreService::new(DISK_SIZE);
    let store = svc.create();
    let branch = store.branch;
    let config = NvmeOverlayConfig { max_unflushed_bytes: 256 << 10, max_snapshot_overlay_bytes: 32 << 10 };
    let disk = NvmeDisk::from_backend_with_config(store, config).unwrap();
    let mut vm = boot(fix, &unit(SPILL_WAT), disk);
    svc.arm_kick(branch, &[DISK_SIZE - 4096, DISK_SIZE - 8192]);

    // L2 #1: 16 KiB dirty <= 32 KiB rides inline, 0 commits.
    let arm = |h: PreemptHandle| svc.set_kick_handle(h);
    let l2a = expect_suspended(vm.run_until_suspend_or_done(Some(&run_req()), fix.l0_sha256, arm).unwrap());
    let na = l2a.nvme_snapshot().expect("L2 carries NVMe state");
    assert_eq!(na.unflushed_bytes(), 16 << 10);
    assert_eq!(na.durable_token(), &0u64.to_le_bytes());
    assert_eq!(svc.commits(branch).len(), 0, "inline tail: 0 commit_batch calls");
    let l2a_bytes = l2a.to_bytes(true).unwrap();

    // L2 #2: 112 KiB dirty > 32 KiB is committed at capture; the layer
    // carries only the token.
    let arm = |h: PreemptHandle| svc.set_kick_handle(h);
    let l2b = expect_suspended(vm.run_until_suspend_or_done(None, sha256_bytes(&l2a_bytes), arm).unwrap());
    let nb = l2b.nvme_snapshot().unwrap();
    let commits = svc.commits(branch);
    assert_eq!(commits.len(), 1);
    assert_eq!(nb.unflushed_bytes(), 0);
    assert_eq!(nb.durable_token(), &commits[0].0.to_le_bytes());
    assert_eq!(commits[0].1, vec![(0, 16 << 10), (1 << 20, 96 << 10)]);
    let l2b_bytes = l2b.to_bytes(true).unwrap();

    // Stream 1 MiB: 256 KiB spills keep the overlay bounded.
    let out = vm.run_until_suspend_or_done(None, sha256_bytes(&l2b_bytes), |_| {}).unwrap();
    assert_eq!(expect_completed(out), "spill-ok\n");
    let commits = svc.commits(branch);
    let spills: Vec<_> = commits[1..].iter().map(|c| c.1.clone()).collect();
    assert_eq!(spills.len(), 3, "{spills:?}");
    for (i, runs) in spills.iter().enumerate() {
        assert_eq!(runs, &vec![((4 << 20) + i as u64 * (256 << 10), 256 << 10)]);
    }
    let disk = vm.nvme().unwrap().disk();
    let st = disk.overlay_stats();
    eprintln!(
        "spill: L2#1 {} B zstd ({} KiB NVMe tail inline), L2#2 {} B zstd (token only); spill commits {} of 256 KiB; \
         peak resident {} KiB, final unflushed {} KiB; overlay stats {st:?}",
        l2a_bytes.len(), na.unflushed_bytes() >> 10, l2b_bytes.len(), st.spill_commits,
        st.peak_resident_bytes >> 10, disk.unflushed_bytes() >> 10
    );
    assert!(st.peak_resident_bytes <= 256 << 10, "overlay memory stayed within max_unflushed_bytes");
    assert_eq!((st.spill_commits, st.snapshot_commits), (3, 1));
    assert_eq!(disk.unflushed_bytes(), 256 << 10);
    assert_eq!(vm.nvme().unwrap().stats().errors, 0);
}

// ---------------------------------------------------------------------------
// 3. L2 hibernation -> destroy -> ship bytes -> two CoW clones

const HIBERNATE_WAT: &str = r#"
  (data (i32.const 1024) "a.txt")
  (data (i32.const 1032) "b.txt")
  (data (i32.const 1040) "nvme0n1")
  (data (i32.const 1048) "c.txt")
  (data (i32.const 1056) "id=")
  (data (i32.const 1060) " prior=clean")
  (data (i32.const 1076) " prior=DIRTY")
  (data (i32.const 1092) " A-ok")
  (data (i32.const 1100) " B-ok")
  (data (i32.const 1108) " raw-ok\n")

  (func (export "_start")
    (local $nvme i32) (local $dev i32) (local $fd i32) (local $raw i32) (local $size i64)
    (local.set $nvme (call $find_preopen (i32.const 5) (i32.const 110)))
    (local.set $dev (call $find_preopen (i32.const 4) (i32.const 100)))
    (local.set $raw (call $open (local.get $dev) (i32.const 1040) (i32.const 7) (i32.const 0) (i32.const 10)))
    (local.set $size (call $dev_size (local.get $raw)))
    ;; File A, fsync'd (the backend's LSN k).
    (local.set $fd (call $open (local.get $nvme) (i32.const 1024) (i32.const 5) (i32.const 9) (i32.const 11)))
    (call $fill (i32.const 65536) (i32.const 20000) (i32.const 11))
    (call $pwrite (local.get $fd) (i64.const 0) (i32.const 65536) (i32.const 20000) (i32.const 12))
    (call $check (call $fd_sync (local.get $fd)) (i32.const 13))
    (drop (call $fd_close (local.get $fd)))
    ;; File B and 8 KiB of raw blocks, never fsync'd.
    (local.set $fd (call $open (local.get $nvme) (i32.const 1032) (i32.const 5) (i32.const 9) (i32.const 14)))
    (call $fill (i32.const 65536) (i32.const 12288) (i32.const 22))
    (call $pwrite (local.get $fd) (i64.const 0) (i32.const 65536) (i32.const 12288) (i32.const 15))
    (drop (call $fd_close (local.get $fd)))
    (call $fill (i32.const 65536) (i32.const 8192) (i32.const 33))
    (call $pwrite (local.get $raw) (i64.sub (local.get $size) (i64.const 2097152)) (i32.const 65536) (i32.const 8192) (i32.const 16))
    ;; Marker: the host hibernates the VM during this read.
    (drop (call $pread (local.get $raw) (i64.sub (local.get $size) (i64.const 4096)) (i32.const 8192) (i32.const 4096) (i32.const 17)))
    ;; ---- resumed (in a clone): its id was seeded by the host into its branch.
    (if (i32.ne (call $pread (local.get $raw) (i64.sub (local.get $size) (i64.const 8192)) (i32.const 4096) (i32.const 512) (i32.const 18)) (i32.const 512))
      (then (call $proc_exit (i32.const 18))))
    (call $out (i32.const 1056) (i32.const 3))
    (call $out (i32.const 4096) (i32.const 7))
    (drop (call $pread (local.get $raw) (i64.sub (local.get $size) (i64.const 12288)) (i32.const 131072) (i32.const 4096) (i32.const 19)))
    (if (call $iszero (i32.const 131072) (i32.const 4096))
      (then (call $out (i32.const 1060) (i32.const 12)))
      (else (call $out (i32.const 1076) (i32.const 12))))
    (local.set $fd (call $open (local.get $nvme) (i32.const 1024) (i32.const 5) (i32.const 0) (i32.const 20)))
    (call $expect (local.get $fd) (i64.const 0) (i32.const 20000) (i32.const 11) (i32.const 21))
    (drop (call $fd_close (local.get $fd)))
    (call $out (i32.const 1092) (i32.const 5))
    (local.set $fd (call $open (local.get $nvme) (i32.const 1032) (i32.const 5) (i32.const 0) (i32.const 22)))
    (call $expect (local.get $fd) (i64.const 0) (i32.const 12288) (i32.const 22) (i32.const 23))
    (drop (call $fd_close (local.get $fd)))
    (call $out (i32.const 1100) (i32.const 5))
    (call $expect (local.get $raw) (i64.sub (local.get $size) (i64.const 2097152)) (i32.const 8192) (i32.const 33) (i32.const 24))
    ;; Branch-local writes: a raw block of the clone's digit, file C = id, fsync.
    (call $memset (i32.const 131072) (i32.const 4096) (i32.load8_u (i32.const 4102)))
    (call $pwrite (local.get $raw) (i64.sub (local.get $size) (i64.const 12288)) (i32.const 131072) (i32.const 4096) (i32.const 25))
    (local.set $fd (call $open (local.get $nvme) (i32.const 1048) (i32.const 5) (i32.const 9) (i32.const 26)))
    (call $pwrite (local.get $fd) (i64.const 0) (i32.const 4096) (i32.const 7) (i32.const 27))
    (call $check (call $fd_sync (local.get $fd)) (i32.const 28))
    (drop (call $fd_close (local.get $fd)))
    (call $out (i32.const 1108) (i32.const 8)))
"#;

#[test]
fn kvm_l2_hibernate_ship_and_resume_two_cow_clones() {
    let fix = fixture();
    let svc = StoreService::new(DISK_SIZE);
    let store = svc.create();
    let origin = store.branch;
    let cwasm = unit(HIBERNATE_WAT);
    let mut vm = boot(fix, &cwasm, NvmeDisk::from_backend(store).unwrap());
    svc.arm_kick(origin, &[DISK_SIZE - 4096]);
    let arm = |h: PreemptHandle| svc.set_kick_handle(h);
    let t = Instant::now();
    let l2 = expect_suspended(vm.run_until_suspend_or_done(Some(&run_req()), fix.l0_sha256, arm).unwrap());
    let run_us = t.elapsed().as_micros();

    // Last commit = file A's fsync (LSN k); nothing committed after the marker.
    let events = svc.events();
    let suspend_at = position(&events, marker(origin, DISK_SIZE - 4096));
    assert!(!events[suspend_at..].iter().any(|e| matches!(e, Event::Commit { .. })));
    let k = svc.commits(origin).last().expect("file A fsync").0;
    let nvme = l2.nvme_snapshot().unwrap();
    assert_eq!(nvme.durable_token(), &k.to_le_bytes());
    let tail = nvme.unflushed_bytes();
    assert!(tail >= 12288 + 8192 && tail <= 128 << 10, "B + raw blocks ride inline ({tail} B)");
    let t = Instant::now();
    let shipped = l2.to_bytes(true).unwrap();
    let encode_us = t.elapsed().as_micros();
    let l2_pages = l2.pages.len();
    // Scale to zero: the VM, its emulator and its storage handle are gone.
    drop(l2);
    drop(vm);

    let t = Instant::now();
    let decoded = SnapshotLayer::from_bytes(&shipped).unwrap();
    let decode_us = t.elapsed().as_micros();
    let token = decoded.nvme_durable_token().expect("token inside the .snap").to_vec();
    assert_eq!(token, k.to_le_bytes());
    eprintln!(
        "hibernate: run {run_us} us; L2 {l2_pages} pages + {tail} B NVMe tail -> {} B zstd \
         (encode {encode_us} us, decode {decode_us} us); token LSN {k}",
        shipped.len()
    );

    let mut clones = Vec::new();
    for id in 1..=2u8 {
        let mut branch = svc.open(&token, StorageRestoreMode::ForkCow);
        let mut tag = [0u8; 512];
        tag[..7].copy_from_slice(format!("clone-{id}").as_bytes());
        branch.commit_batch(&[(DISK_SIZE - 8192, &tag)]).unwrap();
        let branch_id = branch.branch;
        let mut vm = WarmVm::restore_from_layers(&fix.kvm, &fix.kernel, &fix.l0, &[&decoded], Some(&cwasm), [9, 9, 9, id.into()], 1)
            .expect("restoring L0 + L2");
        let t = Instant::now();
        assert!(vm.attach_restored_nvme(NvmeDisk::from_backend(branch).unwrap(), &[&decoded]).unwrap());
        let attach_us = t.elapsed().as_micros();
        assert_eq!(vm.nvme().unwrap().disk().unflushed_bytes(), tail);
        assert!(vm.nvme_template().is_none(), "an L2 is not a reset template");
        clones.push((id, branch_id, vm, attach_us));
    }
    // Clone 1 runs to completion first; clone 2 must not see its writes.
    for (id, branch_id, vm, attach_us) in &mut clones {
        let out = vm.run_until_suspend_or_done(None, sha256_bytes(&shipped), |_| {}).unwrap();
        let console = expect_completed(out);
        eprintln!("clone {id}: attach_restored_nvme {attach_us} us, console {console:?}");
        assert_eq!(console, format!("id=clone-{id} prior=clean A-ok B-ok raw-ok\n"));
        let s = vm.nvme().unwrap().stats();
        assert_eq!(s.admin_commands, 0, "resumed on the restored queues (no controller re-init)");
        assert!(s.io_commands > 0);
        assert_eq!(s.errors, 0);
        let lsn = u64::from_le_bytes(vm.nvme().unwrap().disk().durable_token().as_slice().try_into().unwrap());
        assert!(svc.commits(*branch_id).iter().any(|c| c.0 == lsn));
        assert_eq!(svc.read_version(lsn, DISK_SIZE - 12288, 4096), vec![b'0' + *id; 4096]);
    }
    // The hibernated lineage itself is untouched.
    assert_eq!(svc.read_version(k, DISK_SIZE - 12288, 4096), vec![0; 4096]);
}

// ---------------------------------------------------------------------------
// 4. reset_to_template whole-turn disk rollback

const SERVICE_WAT: &str = r#"
  (data (i32.const 1024) "seed.txt")
  (data (i32.const 1040) "pending.txt")
  (data (i32.const 1056) "turn.txt")
  (data (i32.const 1072) "nvme0n1")
  (data (i32.const 1088) "seed-v1")
  (data (i32.const 1096) "unflushed-tail")
  (data (i32.const 1112) "+turn")
  (data (i32.const 1120) "rewritten")
  (data (i32.const 1136) "seed=")
  (data (i32.const 1144) " pending=")
  (data (i32.const 1156) " pending=absent")
  (data (i32.const 1172) " turn=absent")
  (data (i32.const 1188) " turn=present")
  (data (i32.const 1204) " raw=clean")
  (data (i32.const 1216) " raw=dirty")
  (data (i32.const 1228) " after=")
  (data (i32.const 1236) "\n")

  (global (export "fs_http_in") i32 (i32.const 32768))
  (global (export "fs_http_out") i32 (i32.const 0))
  (global (export "fs_http_out_len") i32 (i32.const 0))

  ;; `$init` (before L1): seed file fsync'd, a second file left unflushed.
  (func $init
    (local $nvme i32) (local $fd i32)
    (local.set $nvme (call $find_preopen (i32.const 5) (i32.const 110)))
    (local.set $fd (call $open (local.get $nvme) (i32.const 1024) (i32.const 8) (i32.const 9) (i32.const 60)))
    (call $pwrite (local.get $fd) (i64.const 0) (i32.const 1088) (i32.const 7) (i32.const 61))
    (call $check (call $fd_sync (local.get $fd)) (i32.const 62))
    (drop (call $fd_close (local.get $fd)))
    (local.set $fd (call $open (local.get $nvme) (i32.const 1040) (i32.const 11) (i32.const 9) (i32.const 63)))
    (call $pwrite (local.get $fd) (i64.const 0) (i32.const 1096) (i32.const 14) (i32.const 64))
    (drop (call $fd_close (local.get $fd))))
  (start $init)

  (func $show (param $fd i32) (param $code i32)
    (call $out (i32.const 4096) (call $pread (local.get $fd) (i64.const 0) (i32.const 4096) (i32.const 64) (local.get $code))))

  ;; One turn: report the disk, then mutate it (2 fsync'd commits + unflushed writes).
  (func (export "offscript.http.dispatch") (param $len i32) (result i32)
    (local $nvme i32) (local $dev i32) (local $fd i32) (local $raw i32) (local $size i64)
    (local.set $nvme (call $find_preopen (i32.const 5) (i32.const 110)))
    (local.set $dev (call $find_preopen (i32.const 4) (i32.const 100)))
    (local.set $fd (call $open (local.get $nvme) (i32.const 1024) (i32.const 8) (i32.const 0) (i32.const 70)))
    (call $out (i32.const 1136) (i32.const 5))
    (call $show (local.get $fd) (i32.const 71))
    (drop (call $fd_close (local.get $fd)))
    (local.set $fd (call $try_open (local.get $nvme) (i32.const 1040) (i32.const 11)))
    (if (i32.lt_s (local.get $fd) (i32.const 0))
      (then (call $out (i32.const 1156) (i32.const 15)))
      (else
        (call $out (i32.const 1144) (i32.const 9))
        (call $show (local.get $fd) (i32.const 72))
        (drop (call $fd_close (local.get $fd)))))
    (local.set $fd (call $try_open (local.get $nvme) (i32.const 1056) (i32.const 8)))
    (if (i32.lt_s (local.get $fd) (i32.const 0))
      (then (call $out (i32.const 1172) (i32.const 12)))
      (else
        (call $out (i32.const 1188) (i32.const 13))
        (drop (call $fd_close (local.get $fd)))))
    (local.set $raw (call $open (local.get $dev) (i32.const 1072) (i32.const 7) (i32.const 0) (i32.const 73)))
    (local.set $size (call $dev_size (local.get $raw)))
    (drop (call $pread (local.get $raw) (i64.sub (local.get $size) (i64.const 4096)) (i32.const 8192) (i32.const 512) (i32.const 74)))
    (if (call $iszero (i32.const 8192) (i32.const 512))
      (then (call $out (i32.const 1204) (i32.const 10)))
      (else (call $out (i32.const 1216) (i32.const 10))))
    (local.set $fd (call $open (local.get $nvme) (i32.const 1024) (i32.const 8) (i32.const 0) (i32.const 75)))
    (call $pwrite (local.get $fd) (i64.const 7) (i32.const 1112) (i32.const 5) (i32.const 76))
    (call $check (call $fd_sync (local.get $fd)) (i32.const 77))
    (drop (call $fd_close (local.get $fd)))
    (local.set $fd (call $open (local.get $nvme) (i32.const 1056) (i32.const 8) (i32.const 9) (i32.const 78)))
    (call $pwrite (local.get $fd) (i64.const 0) (i32.const 1112) (i32.const 5) (i32.const 79))
    (call $check (call $fd_sync (local.get $fd)) (i32.const 80))
    (drop (call $fd_close (local.get $fd)))
    (local.set $fd (call $open (local.get $nvme) (i32.const 1040) (i32.const 11) (i32.const 9) (i32.const 81)))
    (call $pwrite (local.get $fd) (i64.const 0) (i32.const 1120) (i32.const 9) (i32.const 82))
    (drop (call $fd_close (local.get $fd)))
    (call $memset (i32.const 8192) (i32.const 512) (i32.const 238))
    (call $pwrite (local.get $raw) (i64.sub (local.get $size) (i64.const 4096)) (i32.const 8192) (i32.const 512) (i32.const 83))
    (drop (call $fd_close (local.get $raw)))
    (local.set $fd (call $open (local.get $nvme) (i32.const 1024) (i32.const 8) (i32.const 0) (i32.const 84)))
    (call $out (i32.const 1228) (i32.const 7))
    (call $show (local.get $fd) (i32.const 85))
    (drop (call $fd_close (local.get $fd)))
    (call $out (i32.const 1236) (i32.const 1))
    (i32.const 0))
"#;

const CLEAN_TURN: &str = "seed=seed-v1 pending=unflushed-tail turn=absent raw=clean after=seed-v1+turn\n";
const DIRTY_TURN: &str = "seed=seed-v1+turn pending=rewritten turn=present raw=dirty after=seed-v1+turn\n";

fn token_of(vm: &WarmVm) -> Vec<u8> {
    vm.nvme().unwrap().disk().durable_token().as_slice().to_vec()
}

#[test]
fn kvm_reset_to_template_rolls_back_ram_and_disk_together() {
    let fix = fixture();
    let svc = StoreService::new(DISK_SIZE);
    let cwasm = unit(SERVICE_WAT);
    let store = svc.create();
    let branch = store.branch;
    let mut vm = boot(fix, &cwasm, NvmeDisk::from_backend(store).unwrap());
    let (l1, console) = vm.run_to_l1_checkpoint(&run_req(), fix.l0_sha256, true).expect("L1 after /nvme setup");
    assert!(console.is_empty(), "{console:?}");
    let s = l1.nvme_durable_token().expect("L1 carries NVMe state").to_vec();
    let l1_tail = l1.nvme_snapshot().unwrap().unflushed_bytes();
    assert!(l1_tail > 0, "pending.txt rides inline in L1");
    assert_eq!(vm.nvme_template(), l1.nvme_snapshot(), "L1 registers the reset template");
    let template = MaterializedSnapshot::from_layers(&fix.l0_layer, &[&l1]).unwrap();
    assert_eq!(template.nvme_snapshot(), l1.nvme_snapshot());

    // Turn 1 commits twice and leaves unflushed writes.
    assert_eq!(vm.serve_request(b"t1").unwrap().response, CLEAN_TURN);
    assert_ne!(token_of(&vm), s);
    let mut resets = Vec::new();
    for turn in 2..=4u64 {
        let t = Instant::now();
        let pages = vm.reset_to_template(&template, [turn; 4]).unwrap();
        resets.push((t.elapsed().as_micros(), pages));
        assert_eq!(token_of(&vm), s, "backend rewound to the L1 token");
        assert_eq!(vm.nvme().unwrap().disk().unflushed_bytes(), l1_tail);
        assert_eq!(vm.serve_request(b"t").unwrap().response, CLEAN_TURN, "turn {turn} sees the clean L1 disk");
    }
    eprintln!("reset_to_template with NVMe rewind: (us, pages) {resets:?}");
    let rewinds = |svc: &StoreService| {
        svc.events().iter().filter(|e| matches!(e, Event::Rewind { branch: b, .. } if *b == branch)).count()
    };
    assert_eq!(rewinds(&svc), 3, "one O(1) backend rewind per reset");
    let Some(Event::Rewind { lsn, .. }) = svc.events().into_iter().rev().find(|e| matches!(e, Event::Rewind { .. })) else {
        unreachable!()
    };
    assert_eq!(lsn.to_le_bytes().as_slice(), s.as_slice());

    // Control: without the template only RAM resets; the disk keeps turn writes.
    vm.set_nvme_template(None);
    vm.reset_to_template(&template, [9; 4]).unwrap();
    assert_eq!(vm.serve_request(b"t").unwrap().response, DIRTY_TURN);
    assert_eq!(rewinds(&svc), 3);
    drop(vm);

    // The portable L1: a fresh VM on a CoW fork of the L1 token.
    let l1_bytes = l1.to_bytes(true).unwrap();
    let decoded = SnapshotLayer::from_bytes(&l1_bytes).unwrap();
    let template = MaterializedSnapshot::from_layers(&fix.l0_layer, &[&decoded]).unwrap();
    let fork = svc.open(decoded.nvme_durable_token().unwrap(), StorageRestoreMode::ForkCow);
    let mut fresh = WarmVm::restore_from_layers_with_nvme(
        &fix.kvm,
        &fix.kernel,
        &template,
        &[],
        Some(&cwasm),
        [7; 4],
        7,
        NvmeDisk::from_backend(fork).unwrap(),
    )
    .unwrap();
    assert!(fresh.nvme_template().is_some());
    assert_eq!(fresh.serve_request(b"t").unwrap().response, CLEAN_TURN);
    fresh.reset_to_template(&template, [8; 4]).unwrap();
    assert_eq!(fresh.serve_request(b"t").unwrap().response, CLEAN_TURN);
    assert_eq!(token_of(&fresh).len(), 8);
    eprintln!("portable L1: {} B zstd with {l1_tail} B NVMe tail", l1_bytes.len());
}

// ---------------------------------------------------------------------------
// Overlay cost (host only)

struct NullBackend {
    lsn: u64,
    committed: usize,
}

impl NvmeBlockBackend for NullBackend {
    type SnapshotToken = [u8; 8];
    fn size(&self) -> u64 {
        DISK_SIZE
    }
    fn read_at(&self, _: u64, buf: &mut [u8]) -> std::io::Result<()> {
        buf.fill(0);
        Ok(())
    }
    fn commit_batch(&mut self, runs: &[(u64, &[u8])]) -> std::io::Result<()> {
        self.lsn += 1;
        self.committed += runs.iter().map(|r| r.1.len()).sum::<usize>();
        Ok(())
    }
    fn durable_token(&self) -> [u8; 8] {
        self.lsn.to_le_bytes()
    }
    fn rewind_to_token(&mut self, t: &[u8]) -> std::io::Result<()> {
        self.lsn = u64::from_le_bytes(t.try_into().unwrap());
        Ok(())
    }
}

#[test]
fn overlay_host_cost_report() {
    use offscript_unikernel_vmm::nvme_overlay::NvmeWriteOverlay;
    let page = [0x5au8; 4096];
    let sector = [0xa5u8; 512];
    let mut ov = NvmeWriteOverlay::new();
    // 4 MiB of sequential 4 KiB writes, then 100k hot 512 B rewrites.
    let t = Instant::now();
    for i in 0..1024u64 {
        ov.stage(i * 4096, &page).unwrap();
    }
    let seq = t.elapsed();
    let t = Instant::now();
    for i in 0..100_000u64 {
        ov.stage((i % 64) * 512, &sector).unwrap();
    }
    let hot = t.elapsed();
    let mut buf = vec![0u8; 64 << 10];
    let t = Instant::now();
    for i in 0..64u64 {
        ov.patch_into(i * (64 << 10), &mut buf);
    }
    let reads = t.elapsed();
    let mut backend = NullBackend { lsn: 0, committed: 0 };
    let t = Instant::now();
    let runs = ov.with_commit_runs(|runs| {
        backend.commit_batch(runs).unwrap();
        runs.len()
    });
    let commit = t.elapsed();
    let t = Instant::now();
    let snap = ov.snapshot();
    let snap_t = t.elapsed();
    // Steady state: after a flush the freed pages come back from the allocator.
    let mut warm = NvmeWriteOverlay::new();
    for i in 0..1024u64 {
        warm.stage(i * 4096, &page).unwrap();
    }
    warm.clear();
    let t = Instant::now();
    for i in 0..1024u64 {
        warm.stage(i * 4096, &page).unwrap();
    }
    let warm_t = t.elapsed();
    eprintln!(
        "overlay host cost: stage new 4 KiB page {:.0} ns cold / {:.0} ns warm, hot 512 B rewrite {:.0} ns, \
         64 KiB overlay read {:.1} us, flush 4 MiB -> {runs} run(s) in {:.0} us, snapshot of {} KiB in {:.0} us; \
         resident {} KiB",
        seq.as_nanos() as f64 / 1024.0,
        warm_t.as_nanos() as f64 / 1024.0,
        hot.as_nanos() as f64 / 100_000.0,
        reads.as_nanos() as f64 / 64_000.0,
        commit.as_nanos() as f64 / 1000.0,
        snap.dirty_bytes() >> 10,
        snap_t.as_nanos() as f64 / 1000.0,
        ov.resident_bytes() >> 10,
    );
    assert_eq!(runs, 1);
    assert_eq!(backend.committed, 4 << 20);
    assert_eq!(ov.dirty_bytes(), 4 << 20);
    assert_eq!(ov.stats().rewritten_sectors, 100_000);
}

// ---------------------------------------------------------------------------
// 5. Unsynced writes to an open file reach the disk at turn boundaries

/// `$init` and each turn write to `late.txt`, kept open, never `fsync`ed.
const LATE_WRITER_WAT: &str = r#"
  (data (i32.const 1024) "late.txt")
  (data (i32.const 1040) "turn-ok\n")
  (global (export "fs_http_in") i32 (i32.const 32768))
  (global (export "fs_http_out") i32 (i32.const 0))
  (global (export "fs_http_out_len") i32 (i32.const 0))
  (global $fd (mut i32) (i32.const -1))
  (global $end (mut i32) (i32.const 5000))

  (func $init
    (global.set $fd (call $open (call $find_preopen (i32.const 5) (i32.const 110)) (i32.const 1024) (i32.const 8) (i32.const 9) (i32.const 60)))
    (call $fill (i32.const 65536) (i32.const 16384) (i32.const 3))
    (call $pwrite (global.get $fd) (i64.const 0) (i32.const 65536) (i32.const 5000) (i32.const 61)))
  (start $init)

  ;; Each turn appends 1000 B of the same pattern in ten unaligned writes.
  (func (export "offscript.http.dispatch") (param $len i32) (result i32)
    (local $i i32)
    (loop $w
      (call $pwrite (global.get $fd) (i64.extend_i32_u (global.get $end)) (i32.add (i32.const 65536) (global.get $end)) (i32.const 100) (i32.const 62))
      (global.set $end (i32.add (global.get $end) (i32.const 100)))
      (local.set $i (i32.add (local.get $i) (i32.const 1)))
      (br_if $w (i32.lt_u (local.get $i) (i32.const 10))))
    (call $out (i32.const 1040) (i32.const 8))
    (i32.const 0))
"#;

/// One-shot: appends 500 B to `late.txt` and returns without closing it.
const LATE_EXIT_WAT: &str = r#"
  (data (i32.const 1024) "late.txt")
  (func (export "_start")
    (local $fd i32)
    (local.set $fd (call $open (call $find_preopen (i32.const 5) (i32.const 110)) (i32.const 1024) (i32.const 8) (i32.const 0) (i32.const 70)))
    (call $fill (i32.const 65536) (i32.const 16384) (i32.const 3))
    (call $pwrite (local.get $fd) (i64.const 6000) (i32.const 71536) (i32.const 500) (i32.const 71)))
"#;

/// Prints `late.txt`'s size class after checking every byte.
const LATE_READER_WAT: &str = r#"
  (data (i32.const 1024) "late.txt")
  (data (i32.const 1040) "l1\n")
  (data (i32.const 1044) "turn\n")
  (data (i32.const 1052) "exit\n")
  (func (export "_start")
    (local $fd i32) (local $size i32)
    (local.set $fd (call $open (call $find_preopen (i32.const 5) (i32.const 110)) (i32.const 1024) (i32.const 8) (i32.const 0) (i32.const 80)))
    (call $check (call $fd_filestat_get (local.get $fd) (i32.const 256)) (i32.const 81))
    (local.set $size (i32.wrap_i64 (i64.load (i32.const 288))))
    (call $expect (local.get $fd) (i64.const 0) (local.get $size) (i32.const 3) (i32.const 82))
    (if (i32.eq (local.get $size) (i32.const 5000)) (then (call $out (i32.const 1040) (i32.const 3)) (return)))
    (if (i32.eq (local.get $size) (i32.const 6000)) (then (call $out (i32.const 1044) (i32.const 5)) (return)))
    (if (i32.eq (local.get $size) (i32.const 6500)) (then (call $out (i32.const 1052) (i32.const 5)) (return)))
    (call $proc_exit (i32.const 83)))
"#;

#[test]
fn kvm_unsynced_open_file_writes_reach_disk_at_checkpoint_turn_end_and_exit() {
    let fix = fixture();
    let dir = std::env::temp_dir().join(format!("offscript_nvme_late_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let img = dir.join("late.img");
    // What another VM (or the host after a process kill) sees on the file.
    let read_back = || {
        let mut reader = boot(fix, &unit(LATE_READER_WAT), NvmeDisk::open_file(&img, None).unwrap());
        let rep = reader.run_to_completion(&run_req()).expect("running reader");
        assert_eq!(rep.status, STATUS_OK, "reader exit code {} console {:?}", rep.result_i32(), rep.console);
        rep.console
    };

    let mut vm = boot(fix, &unit(LATE_WRITER_WAT), NvmeDisk::open_file(&img, Some(DISK_SIZE)).unwrap());
    let s0 = vm.nvme().unwrap().stats();
    let (_l1, console) = vm.run_to_l1_checkpoint(&run_req(), fix.l0_sha256, true).expect("L1 after $init");
    assert!(console.is_empty(), "{console:?}");
    let s1 = vm.nvme().unwrap().stats();
    assert_eq!(read_back(), "l1\n", "$init's writes are on disk at HC_READY_FOR_REQUEST");
    assert_eq!(vm.serve_request(b"t").unwrap().response, "turn-ok\n");
    let s2 = vm.nvme().unwrap().stats();
    assert_eq!(read_back(), "turn\n", "the turn's writes are on disk when it ends");
    assert_eq!(s2.flushes, s1.flushes, "no NVMe Flush without fsync");
    // Ten appends: each dirty block (data, entry, FAT copies, FSInfo) is
    // written once at the turn's end, not once per write.
    assert!(s2.writes - s1.writes <= 6, "turn issued {} NVMe writes", s2.writes - s1.writes);
    eprintln!("late writer: $init {} NVMe writes / {} flushes, turn {} writes", s1.writes - s0.writes, s1.flushes - s0.flushes, s2.writes - s1.writes);
    drop(vm);

    let mut once = boot(fix, &unit(LATE_EXIT_WAT), NvmeDisk::open_file(&img, None).unwrap());
    let rep = once.run_to_completion(&run_req()).expect("running one-shot writer");
    assert_eq!(rep.status, STATUS_OK, "exit code {} console {:?}", rep.result_i32(), rep.console);
    drop(once);
    assert_eq!(read_back(), "exit\n", "a one-shot's writes are on disk at exit");
    let _ = std::fs::remove_dir_all(&dir);
}
