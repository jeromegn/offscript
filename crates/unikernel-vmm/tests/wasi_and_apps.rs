//! KVM integration tests for Track E:
//! 1. Standalone `wasm32-wasip1` binary exercising args, env, 0-VMEXIT clocks &
//!    random, 0-VMEXIT `/tmp` tmpfs, sandboxed host `--dir` preopens, path
//!    traversal (`../`) + symlink escape rejection (`ENOTCAPABLE`), and clean
//!    `proc_exit(0)` / `proc_exit(42)`.
//! 2. Zero-`VMEXIT` `/tmp` tmpfs + `clock_time_get` + `random_get` proof.
//! 3. Cross-tenant VFS & WASI state isolation across `WarmVm::reset_to_template`
//!    and `WarmVm::hot_swap_fixed` (0 leaked host FDs, 0 leaked `/tmp` files,
//!    0 leaked `argv`/`env`).

use offscript_unikernel_vmm::ring_backend;
use offscript_unikernel_abi::{CALL_UNIT_TO_UNIT, HOST_CAP_ALL, STATUS_ERR, STATUS_OK};
use offscript_unikernel_vmm::snapshot::{
    MaterializedSlot1, MaterializedSnapshot, Slot1Target, WarmVm,
};
use offscript_unikernel_vmm::wasi_host::WasiConfig;
use offscript_unikernel_vmm::{
    RunRequest, UnikernelImage, precompile_for_unikernel, run_cwasm_once,
};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

fn unique_temp_dir(tag: &str) -> PathBuf {
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "offscript_wasi_test_{tag}_{}_{seq}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create temp test dir");
    dir
}

fn locate_unikernel_elf() -> PathBuf {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let workspace_root = manifest_dir
        .parent()
        .and_then(|p| p.parent())
        .expect("workspace root");
    for profile in ["test262", "release"] {
        let cand = workspace_root
            .join("target/x86_64-unknown-none")
            .join(profile)
            .join("offscript-unikernel");
        if cand.is_file() {
            return cand;
        }
    }
    panic!("offscript-unikernel ELF not built; run build for x86_64-unknown-none first");
}

fn load_kernel() -> UnikernelImage {
    let elf_bytes = fs::read(locate_unikernel_elf()).expect("read unikernel ELF");
    UnikernelImage::load_elf(&elf_bytes).expect("load unikernel ELF")
}

/// Pure zero-VMEXIT standalone WASI Preview 1 module:
/// - `clock_res_get` + `clock_time_get` (realtime + monotonic, 10x monotonic check)
/// - `random_get` (16 bytes, non-zero)
/// - `sched_yield`
/// - `fd_prestat_get(3)` + `fd_prestat_dir_name(3)` -> `/tmp`
/// - `path_create_directory(3, "sub")`
/// - `path_open(3, "sub/a.txt", CREAT|TRUNC)` -> `fd_write` -> `fd_seek` ->
///   `fd_tell` -> `fd_read` -> `fd_pread` -> `fd_filestat_get` -> `fd_close`
/// - `path_rename(3, "sub/a.txt", 3, "sub/b.txt")`
/// - `path_unlink_file(3, "sub/b.txt")` + `path_remove_directory(3, "sub")`
/// - `path_open(3, "../escape", ...)` -> expects `ENOTCAPABLE` (76)
/// - `proc_exit(0)`
const WASI_ZERO_VMEXIT_TMPFS_WAT: &str = r#"
(module
  (import "wasi_snapshot_preview1" "fd_write" (func $fd_write (param i32 i32 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_read" (func $fd_read (param i32 i32 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_pread" (func $fd_pread (param i32 i32 i32 i64 i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_seek" (func $fd_seek (param i32 i64 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_tell" (func $fd_tell (param i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_close" (func $fd_close (param i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_filestat_get" (func $fd_filestat_get (param i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_prestat_get" (func $fd_prestat_get (param i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_prestat_dir_name" (func $fd_prestat_dir_name (param i32 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "path_open" (func $path_open (param i32 i32 i32 i32 i32 i64 i64 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "path_create_directory" (func $path_mkdir (param i32 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "path_remove_directory" (func $path_rmdir (param i32 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "path_unlink_file" (func $path_unlink (param i32 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "path_rename" (func $path_rename (param i32 i32 i32 i32 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "clock_res_get" (func $clock_res_get (param i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "clock_time_get" (func $clock_time_get (param i32 i64 i32) (result i32)))
  (import "wasi_snapshot_preview1" "random_get" (func $random_get (param i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "sched_yield" (func $sched_yield (result i32)))
  (import "wasi_snapshot_preview1" "proc_exit" (func $proc_exit (param i32)))

  (memory (export "memory") 2)

  ;; String constants
  (data (i32.const 1024) "sub")
  (data (i32.const 1040) "sub/a.txt")
  (data (i32.const 1056) "sub/b.txt")
  (data (i32.const 1072) "hello tmpfs!")
  (data (i32.const 1104) "../escape")
  (data (i32.const 1120) "OK:")
  (data (i32.const 1136) "\n")

  (func $write_stdout (param $ptr i32) (param $len i32)
    (i32.store (i32.const 64) (local.get $ptr))
    (i32.store (i32.const 68) (local.get $len))
    (drop (call $fd_write (i32.const 1) (i32.const 64) (i32.const 1) (i32.const 72)))
  )

  (func $assert_eq (param $got i32) (param $want i32) (param $code i32)
    (if (i32.ne (local.get $got) (local.get $want))
      (then (call $proc_exit (local.get $code)))
    )
  )

  (func (export "_start")
    (local $fd i32)
    (local $i i32)
    (local $prev i64)
    (local $cur i64)

    ;; 1. Clocks: resolution + realtime + monotonic (10 iterations)
    (call $assert_eq (call $clock_res_get (i32.const 0) (i32.const 128)) (i32.const 0) (i32.const 10))
    (call $assert_eq (call $clock_res_get (i32.const 1) (i32.const 136)) (i32.const 0) (i32.const 11))
    (call $assert_eq (call $clock_time_get (i32.const 0) (i64.const 0) (i32.const 144)) (i32.const 0) (i32.const 12))
    (if (i64.le_u (i64.load (i32.const 144)) (i64.const 1000000000000000000))
      (then (call $proc_exit (i32.const 13)))
    )
    (local.set $prev (i64.const 0))
    (local.set $i (i32.const 0))
    (loop $clk
      (call $assert_eq (call $clock_time_get (i32.const 1) (i64.const 0) (i32.const 152)) (i32.const 0) (i32.const 14))
      (local.set $cur (i64.load (i32.const 152)))
      (if (i64.lt_u (local.get $cur) (local.get $prev))
        (then (call $proc_exit (i32.const 15)))
      )
      (local.set $prev (local.get $cur))
      (local.set $i (i32.add (local.get $i) (i32.const 1)))
      (br_if $clk (i32.lt_u (local.get $i) (i32.const 10)))
    )

    ;; 2. random_get (16 bytes non-zero) + sched_yield
    (call $assert_eq (call $random_get (i32.const 160) (i32.const 16)) (i32.const 0) (i32.const 16))
    (if (i64.eqz (i64.or (i64.load (i32.const 160)) (i64.load (i32.const 168))))
      (then (call $proc_exit (i32.const 17)))
    )
    (call $assert_eq (call $sched_yield) (i32.const 0) (i32.const 18))

    ;; 3. Prestat fd=3 -> "/tmp" (len 4), fd=4 -> EBADF(8)
    (call $assert_eq (call $fd_prestat_get (i32.const 3) (i32.const 200)) (i32.const 0) (i32.const 20))
    (call $assert_eq (i32.load (i32.const 204)) (i32.const 4) (i32.const 21))
    (call $assert_eq (call $fd_prestat_dir_name (i32.const 3) (i32.const 220) (i32.const 4)) (i32.const 0) (i32.const 22))
    (call $assert_eq (call $fd_prestat_get (i32.const 4) (i32.const 200)) (i32.const 8) (i32.const 23))

    ;; 4. tmpfs CRUD: mkdir "sub", create "sub/a.txt", write "hello tmpfs!", seek, tell, read, pread, stat, rename, unlink, rmdir
    (call $assert_eq (call $path_mkdir (i32.const 3) (i32.const 1024) (i32.const 3)) (i32.const 0) (i32.const 30))
    ;; oflags = CREAT(1) | TRUNC(8) = 9
    (call $assert_eq
      (call $path_open (i32.const 3) (i32.const 0) (i32.const 1040) (i32.const 9) (i32.const 9) (i64.const 0) (i64.const 0) (i32.const 0) (i32.const 240))
      (i32.const 0) (i32.const 31))
    (local.set $fd (i32.load (i32.const 240)))

    ;; write 12 bytes
    (i32.store (i32.const 256) (i32.const 1072))
    (i32.store (i32.const 260) (i32.const 12))
    (call $assert_eq (call $fd_write (local.get $fd) (i32.const 256) (i32.const 1) (i32.const 264)) (i32.const 0) (i32.const 32))
    (call $assert_eq (i32.load (i32.const 264)) (i32.const 12) (i32.const 33))

    ;; tell == 12
    (call $assert_eq (call $fd_tell (local.get $fd) (i32.const 272)) (i32.const 0) (i32.const 34))
    (if (i64.ne (i64.load (i32.const 272)) (i64.const 12)) (then (call $proc_exit (i32.const 35))))

    ;; seek back to 0
    (call $assert_eq (call $fd_seek (local.get $fd) (i64.const 0) (i32.const 0) (i32.const 280)) (i32.const 0) (i32.const 36))

    ;; read 12 bytes into 512
    (i32.store (i32.const 256) (i32.const 512))
    (i32.store (i32.const 260) (i32.const 32))
    (call $assert_eq (call $fd_read (local.get $fd) (i32.const 256) (i32.const 1) (i32.const 288)) (i32.const 0) (i32.const 37))
    (call $assert_eq (i32.load (i32.const 288)) (i32.const 12) (i32.const 38))

    ;; pread 5 bytes at offset 6 ("tmpfs") into 600
    (i32.store (i32.const 256) (i32.const 600))
    (i32.store (i32.const 260) (i32.const 5))
    (call $assert_eq (call $fd_pread (local.get $fd) (i32.const 256) (i32.const 1) (i64.const 6) (i32.const 292)) (i32.const 0) (i32.const 39))
    (call $assert_eq (i32.load (i32.const 292)) (i32.const 5) (i32.const 40))

    ;; filestat size == 12 (offset 32 inside 64-byte filestat at 320)
    (call $assert_eq (call $fd_filestat_get (local.get $fd) (i32.const 320)) (i32.const 0) (i32.const 41))
    (if (i64.ne (i64.load (i32.const 352)) (i64.const 12)) (then (call $proc_exit (i32.const 42))))

    (call $assert_eq (call $fd_close (local.get $fd)) (i32.const 0) (i32.const 43))
    (call $assert_eq (call $path_rename (i32.const 3) (i32.const 1040) (i32.const 9) (i32.const 3) (i32.const 1056) (i32.const 9)) (i32.const 0) (i32.const 44))
    (call $assert_eq (call $path_unlink (i32.const 3) (i32.const 1056) (i32.const 9)) (i32.const 0) (i32.const 45))
    (call $assert_eq (call $path_rmdir (i32.const 3) (i32.const 1024) (i32.const 3)) (i32.const 0) (i32.const 46))

    ;; 5. Escape attempt on /tmp must return ENOTCAPABLE (76)
    (call $assert_eq
      (call $path_open (i32.const 3) (i32.const 0) (i32.const 1104) (i32.const 9) (i32.const 0) (i64.const 0) (i64.const 0) (i32.const 0) (i32.const 240))
      (i32.const 76) (i32.const 47))

    ;; Print "OK:/tmp:hello tmpfs!:tmpfs\n"
    (call $write_stdout (i32.const 1120) (i32.const 3))
    (call $write_stdout (i32.const 220) (i32.const 4))
    (call $write_stdout (i32.const 1122) (i32.const 1))
    (call $write_stdout (i32.const 512) (i32.const 12))
    (call $write_stdout (i32.const 1122) (i32.const 1))
    (call $write_stdout (i32.const 600) (i32.const 5))
    (call $write_stdout (i32.const 1136) (i32.const 1))

    (call $proc_exit (i32.const 0))
  )
)
"#;

/// Full standalone WASI Preview 1 module exercising host-backed `args_*`,
/// `environ_*`, host `--dir /data` preopen (`path_open`, `fd_read`, `fd_write`,
/// `fd_seek`, `fd_filestat_get`, `fd_readdir`, `path_create_directory`,
/// `path_rename`, `path_unlink_file`, `path_remove_directory`), AND escape
/// rejection (`../secret.txt` and symlink `escape_link`).
const WASI_FULL_HOST_DIR_WAT: &str = r#"
(module
  (import "wasi_snapshot_preview1" "args_sizes_get" (func $args_sizes_get (param i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "args_get" (func $args_get (param i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "environ_sizes_get" (func $environ_sizes_get (param i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "environ_get" (func $environ_get (param i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_write" (func $fd_write (param i32 i32 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_read" (func $fd_read (param i32 i32 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_seek" (func $fd_seek (param i32 i64 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_close" (func $fd_close (param i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_filestat_get" (func $fd_filestat_get (param i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_readdir" (func $fd_readdir (param i32 i32 i32 i64 i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_prestat_get" (func $fd_prestat_get (param i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_prestat_dir_name" (func $fd_prestat_dir_name (param i32 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "path_open" (func $path_open (param i32 i32 i32 i32 i32 i64 i64 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "path_filestat_get" (func $path_filestat_get (param i32 i32 i32 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "path_create_directory" (func $path_mkdir (param i32 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "path_remove_directory" (func $path_rmdir (param i32 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "path_unlink_file" (func $path_unlink (param i32 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "path_rename" (func $path_rename (param i32 i32 i32 i32 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "proc_exit" (func $proc_exit (param i32)))

  (memory (export "memory") 2)

  (data (i32.const 1024) "seed.txt")
  (data (i32.const 1040) "out.txt")
  (data (i32.const 1056) "written from ring0!")
  (data (i32.const 1088) "nested")
  (data (i32.const 1104) "nested/tmp.txt")
  (data (i32.const 1128) "nested/ren.txt")
  (data (i32.const 1152) "../secret.txt")
  (data (i32.const 1176) "escape_link")
  (data (i32.const 1200) "|")
  (data (i32.const 1208) "\n")

  (func $write_stdout (param $ptr i32) (param $len i32)
    (i32.store (i32.const 64) (local.get $ptr))
    (i32.store (i32.const 68) (local.get $len))
    (drop (call $fd_write (i32.const 1) (i32.const 64) (i32.const 1) (i32.const 72)))
  )

  (func $cstr_len (param $p i32) (result i32)
    (local $n i32)
    (loop $l
      (if (i32.ne (i32.load8_u (i32.add (local.get $p) (local.get $n))) (i32.const 0))
        (then
          (local.set $n (i32.add (local.get $n) (i32.const 1)))
          (br $l)
        )
      )
    )
    (local.get $n)
  )

  (func $assert_eq (param $got i32) (param $want i32) (param $code i32)
    (if (i32.ne (local.get $got) (local.get $want))
      (then (call $proc_exit (local.get $code)))
    )
  )

  (func (export "_start")
    (local $argc i32)
    (local $envc i32)
    (local $i i32)
    (local $p i32)
    (local $fd i32)
    (local $err i32)

    ;; 1. args_sizes_get + args_get
    (call $assert_eq (call $args_sizes_get (i32.const 128) (i32.const 132)) (i32.const 0) (i32.const 10))
    (local.set $argc (i32.load (i32.const 128)))
    (call $assert_eq (call $args_get (i32.const 2048) (i32.const 2304)) (i32.const 0) (i32.const 11))
    (local.set $i (i32.const 0))
    (loop $pa
      (if (i32.lt_u (local.get $i) (local.get $argc))
        (then
          (local.set $p (i32.load (i32.add (i32.const 2048) (i32.mul (local.get $i) (i32.const 4)))))
          (call $write_stdout (local.get $p) (call $cstr_len (local.get $p)))
          (call $write_stdout (i32.const 1200) (i32.const 1))
          (local.set $i (i32.add (local.get $i) (i32.const 1)))
          (br $pa)
        )
      )
    )

    ;; 2. environ_sizes_get + environ_get
    (call $assert_eq (call $environ_sizes_get (i32.const 136) (i32.const 140)) (i32.const 0) (i32.const 12))
    (local.set $envc (i32.load (i32.const 136)))
    (call $assert_eq (call $environ_get (i32.const 3072) (i32.const 3328)) (i32.const 0) (i32.const 13))
    (local.set $i (i32.const 0))
    (loop $pe
      (if (i32.lt_u (local.get $i) (local.get $envc))
        (then
          (local.set $p (i32.load (i32.add (i32.const 3072) (i32.mul (local.get $i) (i32.const 4)))))
          (call $write_stdout (local.get $p) (call $cstr_len (local.get $p)))
          (call $write_stdout (i32.const 1200) (i32.const 1))
          (local.set $i (i32.add (local.get $i) (i32.const 1)))
          (br $pe)
        )
      )
    )

    ;; 3. Preopens: fd=3 -> "/data" (host --dir), fd=4 -> "/tmp" (tmpfs), fd=5 -> EBADF(8)
    (call $assert_eq (call $fd_prestat_get (i32.const 3) (i32.const 200)) (i32.const 0) (i32.const 20))
    (call $assert_eq (i32.load (i32.const 204)) (i32.const 5) (i32.const 21))
    (call $assert_eq (call $fd_prestat_dir_name (i32.const 3) (i32.const 220) (i32.const 5)) (i32.const 0) (i32.const 22))
    (call $write_stdout (i32.const 220) (i32.const 5))
    (call $write_stdout (i32.const 1200) (i32.const 1))
    (call $assert_eq (call $fd_prestat_get (i32.const 4) (i32.const 200)) (i32.const 0) (i32.const 23))
    (call $assert_eq (i32.load (i32.const 204)) (i32.const 4) (i32.const 24))
    (call $assert_eq (call $fd_prestat_get (i32.const 5) (i32.const 200)) (i32.const 8) (i32.const 25))

    ;; 4. Read host-seeded "seed.txt" from /data (fd=3)
    (call $assert_eq
      (call $path_open (i32.const 3) (i32.const 0) (i32.const 1024) (i32.const 8) (i32.const 0) (i64.const 0) (i64.const 0) (i32.const 0) (i32.const 240))
      (i32.const 0) (i32.const 30))
    (local.set $fd (i32.load (i32.const 240)))
    (i32.store (i32.const 256) (i32.const 4096))
    (i32.store (i32.const 260) (i32.const 64))
    (call $assert_eq (call $fd_read (local.get $fd) (i32.const 256) (i32.const 1) (i32.const 264)) (i32.const 0) (i32.const 31))
    (call $write_stdout (i32.const 4096) (i32.load (i32.const 264)))
    (call $write_stdout (i32.const 1200) (i32.const 1))
    (call $assert_eq (call $fd_close (local.get $fd)) (i32.const 0) (i32.const 32))

    ;; 5. Create & write "out.txt" in /data, seek, read back, filestat
    (call $assert_eq
      (call $path_open (i32.const 3) (i32.const 0) (i32.const 1040) (i32.const 7) (i32.const 9) (i64.const 0) (i64.const 0) (i32.const 0) (i32.const 240))
      (i32.const 0) (i32.const 33))
    (local.set $fd (i32.load (i32.const 240)))
    (i32.store (i32.const 256) (i32.const 1056))
    (i32.store (i32.const 260) (i32.const 19))
    (call $assert_eq (call $fd_write (local.get $fd) (i32.const 256) (i32.const 1) (i32.const 264)) (i32.const 0) (i32.const 34))
    (call $assert_eq (call $fd_seek (local.get $fd) (i64.const 0) (i32.const 0) (i32.const 272)) (i32.const 0) (i32.const 35))
    (i32.store (i32.const 256) (i32.const 4200))
    (i32.store (i32.const 260) (i32.const 64))
    (call $assert_eq (call $fd_read (local.get $fd) (i32.const 256) (i32.const 1) (i32.const 264)) (i32.const 0) (i32.const 36))
    (call $assert_eq (i32.load (i32.const 264)) (i32.const 19) (i32.const 37))
    (call $assert_eq (call $fd_filestat_get (local.get $fd) (i32.const 320)) (i32.const 0) (i32.const 38))
    (if (i64.ne (i64.load (i32.const 352)) (i64.const 19)) (then (call $proc_exit (i32.const 39))))
    (call $assert_eq (call $fd_close (local.get $fd)) (i32.const 0) (i32.const 40))

    ;; path_filestat_get on "out.txt"
    (call $assert_eq (call $path_filestat_get (i32.const 3) (i32.const 0) (i32.const 1040) (i32.const 7) (i32.const 384)) (i32.const 0) (i32.const 41))
    (if (i64.ne (i64.load (i32.const 416)) (i64.const 19)) (then (call $proc_exit (i32.const 42))))

    ;; 6. fd_readdir on /data (must succeed with non-zero bytes)
    (call $assert_eq (call $fd_readdir (i32.const 3) (i32.const 5120) (i32.const 1024) (i64.const 0) (i32.const 448)) (i32.const 0) (i32.const 43))
    (if (i32.eqz (i32.load (i32.const 448))) (then (call $proc_exit (i32.const 44))))

    ;; 7. mkdir/create/rename/unlink/rmdir on /data
    (call $assert_eq (call $path_mkdir (i32.const 3) (i32.const 1088) (i32.const 6)) (i32.const 0) (i32.const 45))
    (call $assert_eq
      (call $path_open (i32.const 3) (i32.const 0) (i32.const 1104) (i32.const 14) (i32.const 9) (i64.const 0) (i64.const 0) (i32.const 0) (i32.const 240))
      (i32.const 0) (i32.const 46))
    (call $assert_eq (call $fd_close (i32.load (i32.const 240))) (i32.const 0) (i32.const 47))
    (call $assert_eq (call $path_rename (i32.const 3) (i32.const 1104) (i32.const 14) (i32.const 3) (i32.const 1128) (i32.const 14)) (i32.const 0) (i32.const 48))
    (call $assert_eq (call $path_unlink (i32.const 3) (i32.const 1128) (i32.const 14)) (i32.const 0) (i32.const 49))
    (call $assert_eq (call $path_rmdir (i32.const 3) (i32.const 1088) (i32.const 6)) (i32.const 0) (i32.const 50))

    ;; 8. Escape rejection: "../secret.txt" -> ENOTCAPABLE (76) or EACCES (2)
    (local.set $err (call $path_open (i32.const 3) (i32.const 0) (i32.const 1152) (i32.const 13) (i32.const 0) (i64.const 0) (i64.const 0) (i32.const 0) (i32.const 240)))
    (if (i32.and (i32.ne (local.get $err) (i32.const 76)) (i32.ne (local.get $err) (i32.const 2)))
      (then (call $proc_exit (i32.const 51)))
    )

    ;; 9. Symlink escape rejection: "escape_link" -> ENOTCAPABLE (76) or EACCES (2)
    (local.set $err (call $path_open (i32.const 3) (i32.const 0) (i32.const 1176) (i32.const 11) (i32.const 0) (i64.const 0) (i64.const 0) (i32.const 0) (i32.const 240)))
    (if (i32.and (i32.ne (local.get $err) (i32.const 76)) (i32.ne (local.get $err) (i32.const 2)))
      (then (call $proc_exit (i32.const 52)))
    )

    (call $write_stdout (i32.const 4200) (i32.const 19))
    (call $write_stdout (i32.const 1208) (i32.const 1))
    (call $proc_exit (i32.const 0))
  )
)
"#;

const WASI_PROC_EXIT_42_WAT: &str = r#"
(module
  (import "wasi_snapshot_preview1" "fd_write" (func $fd_write (param i32 i32 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "proc_exit" (func $proc_exit (param i32)))
  (memory (export "memory") 1)
  (data (i32.const 64) "bye42\n")
  (func (export "_start")
    (i32.store (i32.const 0) (i32.const 64))
    (i32.store (i32.const 4) (i32.const 6))
    (drop (call $fd_write (i32.const 1) (i32.const 0) (i32.const 1) (i32.const 8)))
    (call $proc_exit (i32.const 42))
  )
)
"#;

/// Tiny shared L0 runtime exporting `func/fs_runtime_start`, shared `memory`,
/// and re-exported WASI syscalls so Tenant A and Tenant B units can share L0
/// and test `WarmVm::reset_to_template` + `WarmVm::hot_swap_fixed`.
const WASI_L0_RUNTIME_WAT: &str = r#"
(module
  (import "wasi_snapshot_preview1" "environ_sizes_get" (func $environ_sizes_get (param i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "environ_get" (func $environ_get (param i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_write" (func $fd_write (param i32 i32 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_read" (func $fd_read (param i32 i32 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_close" (func $fd_close (param i32) (result i32)))
  (import "wasi_snapshot_preview1" "path_open" (func $path_open (param i32 i32 i32 i32 i32 i64 i64 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_prestat_get" (func $fd_prestat_get (param i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "proc_exit" (func $proc_exit (param i32)))

  (memory (export "memory") 2)
  (func (export "func/fs_runtime_start"))
  (export "environ_sizes_get" (func $environ_sizes_get))
  (export "environ_get" (func $environ_get))
  (export "fd_write" (func $fd_write))
  (export "fd_read" (func $fd_read))
  (export "fd_close" (func $fd_close))
  (export "path_open" (func $path_open))
  (export "fd_prestat_get" (func $fd_prestat_get))
  (export "proc_exit" (func $proc_exit))
)
"#;

/// Tenant A unit for cross-tenant isolation test:
/// - Opens `/data/file.txt` and intentionally LEAVES IT OPEN (leaked host FD!)
/// - Creates `/tmp/secret.txt` with "tenant-a-only"
/// - Prints `/data/file.txt` + first env var
const WASI_TENANT_A_WAT: &str = r#"
(module
  (import "rt" "memory" (memory 2))
  (export "memory" (memory 0))
  (import "rt" "environ_sizes_get" (func $environ_sizes_get (param i32 i32) (result i32)))
  (import "rt" "environ_get" (func $environ_get (param i32 i32) (result i32)))
  (import "rt" "fd_write" (func $fd_write (param i32 i32 i32 i32) (result i32)))
  (import "rt" "fd_read" (func $fd_read (param i32 i32 i32 i32) (result i32)))
  (import "rt" "fd_close" (func $fd_close (param i32) (result i32)))
  (import "rt" "path_open" (func $path_open (param i32 i32 i32 i32 i32 i64 i64 i32 i32) (result i32)))
  (import "rt" "fd_prestat_get" (func $fd_prestat_get (param i32 i32) (result i32)))

  (data (i32.const 1024) "secret.txt")
  (data (i32.const 1040) "tenant-a-only")
  (data (i32.const 1064) "file.txt")
  (data (i32.const 1080) "|")

  (func $cstr_len (param $p i32) (result i32)
    (local $n i32)
    (loop $l
      (if (i32.ne (i32.load8_u (i32.add (local.get $p) (local.get $n))) (i32.const 0))
        (then (local.set $n (i32.add (local.get $n) (i32.const 1))) (br $l))
      )
    )
    (local.get $n)
  )

  (func $write_stdout (param $ptr i32) (param $len i32)
    (i32.store (i32.const 0) (local.get $ptr))
    (i32.store (i32.const 4) (local.get $len))
    (drop (call $fd_write (i32.const 1) (i32.const 0) (i32.const 1) (i32.const 8)))
  )

  (func (export "_start")
    (local $fd i32)
    (local $p i32)
    ;; Trigger preopen loading (fd=3 -> /data, fd=4 -> /tmp)
    (drop (call $fd_prestat_get (i32.const 3) (i32.const 128)))
    ;; Write /tmp/secret.txt (fd=4)
    (drop (call $path_open (i32.const 4) (i32.const 0) (i32.const 1024) (i32.const 10) (i32.const 9) (i64.const 0) (i64.const 0) (i32.const 0) (i32.const 144)))
    (local.set $fd (i32.load (i32.const 144)))
    (i32.store (i32.const 160) (i32.const 1040))
    (i32.store (i32.const 164) (i32.const 13))
    (drop (call $fd_write (local.get $fd) (i32.const 160) (i32.const 1) (i32.const 168)))
    (drop (call $fd_close (local.get $fd)))

    ;; Open /data/file.txt (fd=3) and deliberately DO NOT close it!
    (drop (call $path_open (i32.const 3) (i32.const 0) (i32.const 1064) (i32.const 8) (i32.const 0) (i64.const 0) (i64.const 0) (i32.const 0) (i32.const 144)))
    (local.set $fd (i32.load (i32.const 144)))
    (i32.store (i32.const 160) (i32.const 2048))
    (i32.store (i32.const 164) (i32.const 64))
    (drop (call $fd_read (local.get $fd) (i32.const 160) (i32.const 1) (i32.const 168)))
    (call $write_stdout (i32.const 2048) (i32.load (i32.const 168)))
    (call $write_stdout (i32.const 1080) (i32.const 1))

    ;; Print first env var
    (drop (call $environ_sizes_get (i32.const 180) (i32.const 184)))
    (drop (call $environ_get (i32.const 3000) (i32.const 3100)))
    (local.set $p (i32.load (i32.const 3000)))
    (call $write_stdout (local.get $p) (call $cstr_len (local.get $p)))
  )
)
"#;

/// Tenant B unit for cross-tenant isolation test:
/// - Verifies `/tmp/secret.txt` DOES NOT EXIST (`ENOENT = 44`)
/// - Reads `/data/file.txt` and prints it + first env var
const WASI_TENANT_B_WAT: &str = r#"
(module
  (import "rt" "memory" (memory 2))
  (export "memory" (memory 0))
  (import "rt" "environ_sizes_get" (func $environ_sizes_get (param i32 i32) (result i32)))
  (import "rt" "environ_get" (func $environ_get (param i32 i32) (result i32)))
  (import "rt" "fd_write" (func $fd_write (param i32 i32 i32 i32) (result i32)))
  (import "rt" "fd_read" (func $fd_read (param i32 i32 i32 i32) (result i32)))
  (import "rt" "fd_close" (func $fd_close (param i32) (result i32)))
  (import "rt" "path_open" (func $path_open (param i32 i32 i32 i32 i32 i64 i64 i32 i32) (result i32)))
  (import "rt" "fd_prestat_get" (func $fd_prestat_get (param i32 i32) (result i32)))
  (import "rt" "proc_exit" (func $proc_exit (param i32)))

  (data (i32.const 1024) "secret.txt")
  (data (i32.const 1064) "file.txt")
  (data (i32.const 1080) "|")
  (data (i32.const 1096) "clean:")

  (func $cstr_len (param $p i32) (result i32)
    (local $n i32)
    (loop $l
      (if (i32.ne (i32.load8_u (i32.add (local.get $p) (local.get $n))) (i32.const 0))
        (then (local.set $n (i32.add (local.get $n) (i32.const 1))) (br $l))
      )
    )
    (local.get $n)
  )

  (func $write_stdout (param $ptr i32) (param $len i32)
    (i32.store (i32.const 0) (local.get $ptr))
    (i32.store (i32.const 4) (local.get $len))
    (drop (call $fd_write (i32.const 1) (i32.const 0) (i32.const 1) (i32.const 8)))
  )

  (func (export "_start")
    (local $fd i32)
    (local $err i32)
    (local $p i32)
    (drop (call $fd_prestat_get (i32.const 3) (i32.const 128)))
    ;; Must NOT see Tenant A's /tmp/secret.txt (fd=4, expect ENOENT = 44)
    (local.set $err (call $path_open (i32.const 4) (i32.const 0) (i32.const 1024) (i32.const 10) (i32.const 0) (i64.const 0) (i64.const 0) (i32.const 0) (i32.const 144)))
    (if (i32.ne (local.get $err) (i32.const 44))
      (then (call $proc_exit (i32.const 99)))
    )
    (call $write_stdout (i32.const 1096) (i32.const 6))

    ;; Read Tenant B's /data/file.txt (fd=3)
    (drop (call $path_open (i32.const 3) (i32.const 0) (i32.const 1064) (i32.const 8) (i32.const 0) (i64.const 0) (i64.const 0) (i32.const 0) (i32.const 144)))
    (local.set $fd (i32.load (i32.const 144)))
    (i32.store (i32.const 160) (i32.const 2048))
    (i32.store (i32.const 164) (i32.const 64))
    (drop (call $fd_read (local.get $fd) (i32.const 160) (i32.const 1) (i32.const 168)))
    (call $write_stdout (i32.const 2048) (i32.load (i32.const 168)))
    (call $write_stdout (i32.const 1080) (i32.const 1))
    (drop (call $fd_close (local.get $fd)))

    (drop (call $environ_sizes_get (i32.const 180) (i32.const 184)))
    (drop (call $environ_get (i32.const 3000) (i32.const 3100)))
    (local.set $p (i32.load (i32.const 3000)))
    (call $write_stdout (local.get $p) (call $cstr_len (local.get $p)))
  )
)
"#;

#[test]
fn kvm_standalone_wasip1_zero_vmexit_tmpfs_clock_and_random() {
    let kvm = ring_backend::open_kvm().expect("open /dev/kvm");
    let kernel = load_kernel();
    let cwasm = precompile_for_unikernel(WASI_ZERO_VMEXIT_TMPFS_WAT.as_bytes(), 256 << 10)
        .expect("precompile WASI tmpfs WAT");

    let req = RunRequest {
        export_name: "_start",
        call_kind: CALL_UNIT_TO_UNIT,
        gc_heap_initial_bytes: 256 << 10,
        slot3_size_bytes: 4 << 20,
        wasi: None,
        ..Default::default()
    };
    let report = run_cwasm_once(&kvm, &kernel, &cwasm, &req).expect("run WASI tmpfs guest");
    eprintln!(
        "Zero-VMEXIT WASI Preview 1 (/tmp + RDTSC clock + xoshiro random): kvm_run={} us, dirty={} KiB, exits={}, traps={}",
        report.kvm_run_micros,
        report.dirty_slot3_pages * 4,
        report.exits,
        report.trap_count,
    );
    assert_eq!(report.status, STATUS_OK, "console={:?}", report.console);
    assert_eq!(report.result_bits, 0);
    assert_eq!(report.console, "OK:/tmp:hello tmpfs!:tmpfs\n");
    assert_eq!(
        report.exits, 1,
        "clocks, random, /tmp tmpfs, and proc_exit(0) MUST take 0 HC_HOST_CALL VMEXITs (only 1 HC_DONE exit)"
    );
}

#[test]
fn kvm_standalone_wasip1_args_env_host_dir_escape_rejection_and_proc_exit() {
    let kvm = ring_backend::open_kvm().expect("open /dev/kvm");
    let kernel = load_kernel();

    let parent = unique_temp_dir("host_dir");
    let data_dir = parent.join("data");
    fs::create_dir_all(&data_dir).unwrap();
    fs::write(parent.join("secret.txt"), "TOP_SECRET_OUTSIDE_SANDBOX").unwrap();
    fs::write(data_dir.join("seed.txt"), "seeded-from-host").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(parent.join("secret.txt"), data_dir.join("escape_link")).unwrap();

    let cwasm = precompile_for_unikernel(WASI_FULL_HOST_DIR_WAT.as_bytes(), 256 << 10)
        .expect("precompile full WASI WAT");

    let wasi_cfg = WasiConfig {
        args: vec!["demo.wasm".into(), "--flag".into(), "val".into()],
        env: vec![("FOO".into(), "bar".into()), ("ENV2".into(), "42".into())],
        preopens: vec![("/data".into(), data_dir.clone())],
        ..Default::default()
    };
    let req = RunRequest {
        export_name: "_start",
        call_kind: CALL_UNIT_TO_UNIT,
        gc_heap_initial_bytes: 256 << 10,
        slot3_size_bytes: 4 << 20,
        wasi: Some(&wasi_cfg),
        ..Default::default()
    };
    let report = run_cwasm_once(&kvm, &kernel, &cwasm, &req).expect("run full WASI guest");
    eprintln!(
        "Full WASI Preview 1 (args+env+--dir /data+escape checks): kvm_run={} us, dirty={} KiB, exits={}, console={:?}",
        report.kvm_run_micros,
        report.dirty_slot3_pages * 4,
        report.exits,
        report.console,
    );
    assert_eq!(
        report.status, STATUS_OK,
        "exit code={} console={:?}",
        report.result_i32(),
        report.console
    );
    assert_eq!(report.result_bits, 0);
    assert_eq!(
        report.console,
        "demo.wasm|--flag|val|FOO=bar|ENV2=42|/data|seeded-from-host|written from ring0!\n"
    );
    assert_eq!(
        fs::read_to_string(data_dir.join("out.txt")).unwrap(),
        "written from ring0!"
    );

    // Non-zero proc_exit(42) must complete cleanly with STATUS_ERR + result_i32 == 42 and no trap spam.
    let exit42_cwasm = precompile_for_unikernel(WASI_PROC_EXIT_42_WAT.as_bytes(), 256 << 10)
        .expect("precompile proc_exit(42) WAT");
    let req42 = RunRequest {
        export_name: "_start",
        call_kind: CALL_UNIT_TO_UNIT,
        gc_heap_initial_bytes: 256 << 10,
        slot3_size_bytes: 4 << 20,
        wasi: None,
        ..Default::default()
    };
    let rep42 = run_cwasm_once(&kvm, &kernel, &exit42_cwasm, &req42).expect("run proc_exit(42)");
    assert_eq!(rep42.status, STATUS_ERR);
    assert_eq!(rep42.result_i32(), 42);
    assert_eq!(rep42.console, "bye42\n");
    assert_eq!(rep42.exits, 1);

    let _ = fs::remove_dir_all(&parent);
}

#[test]
fn kvm_cross_tenant_vfs_isolation_across_reset_and_hotswap() {
    let kvm = ring_backend::open_kvm().expect("open /dev/kvm");
    let elf_bytes = fs::read(locate_unikernel_elf()).expect("read unikernel ELF");
    let rt_cwasm = precompile_for_unikernel(WASI_L0_RUNTIME_WAT.as_bytes(), 256 << 10)
        .expect("precompile WASI L0 runtime");
    let kernel = UnikernelImage::load_elf_with_capabilities(
        &elf_bytes,
        Some(&rt_cwasm),
        [None, None, None, None],
        None,
        None,
        HOST_CAP_ALL,
    )
    .expect("load ELF + WASI L0 runtime");

    let l0_layer = WarmVm::capture_l0_base(&kvm, &kernel, 4 << 20, 256 << 10)
        .expect("capture WASI L0 base");
    let l0_template =
        MaterializedSnapshot::from_layers(&l0_layer, &[]).expect("materialize WASI L0 template");

    let dir_a = unique_temp_dir("tenant_a");
    let dir_b = unique_temp_dir("tenant_b");
    fs::write(dir_a.join("file.txt"), "ALPHA_DATA").unwrap();
    fs::write(dir_b.join("file.txt"), "BETA_DATA").unwrap();

    let cwasm_a = precompile_for_unikernel(WASI_TENANT_A_WAT.as_bytes(), 256 << 10).unwrap();
    let cwasm_b = precompile_for_unikernel(WASI_TENANT_B_WAT.as_bytes(), 256 << 10).unwrap();
    let slot1_a = MaterializedSlot1::from_bytes(&cwasm_a).unwrap();
    let slot1_b = MaterializedSlot1::from_bytes(&cwasm_b).unwrap();

    let cpuid = ring_backend::supported_cpuid(&kvm).expect("get_supported_cpuid");
    let mut vm = WarmVm::restore_pooled(
        &kvm,
        &cpuid,
        &kernel,
        &l0_template,
        &[],
        Some(Slot1Target::HotSwapWindow(&slot1_a)),
        [1, 2, 3, 4],
        1,
    )
    .expect("restore pooled WarmVm for Tenant A");

    // 1. Run Tenant A: writes /tmp/secret.txt AND deliberately leaks an open host FD on /data/file.txt.
    let cfg_a = WasiConfig {
        env: vec![("SECRET".into(), "tenant_a".into())],
        preopens: vec![("/data".into(), dir_a.clone())],
        ..Default::default()
    };
    let req_a = RunRequest {
        export_name: "_start",
        call_kind: CALL_UNIT_TO_UNIT,
        gc_heap_initial_bytes: 256 << 10,
        slot3_size_bytes: 4 << 20,
        wasi: Some(&cfg_a),
        ..Default::default()
    };
    let rep_a = vm.run_to_completion(&req_a).expect("run Tenant A");
    assert_eq!(rep_a.status, STATUS_OK, "console={:?}", rep_a.console);
    assert_eq!(rep_a.console, "ALPHA_DATA|SECRET=tenant_a");
    assert_eq!(
        vm.wasi_open_fd_count(),
        2,
        "Tenant A has 1 preopen dir FD + 1 intentionally leaked open file FD"
    );

    // 2. Stateless reset_to_template MUST close all host FDs and clear /tmp + env!
    let reset_pages = vm
        .reset_to_template(&l0_template, [5, 6, 7, 8])
        .expect("reset_to_template");
    assert_eq!(
        vm.wasi_open_fd_count(),
        0,
        "reset_to_template must close all leaked host FDs"
    );

    // Run Tenant A again with dir_b + new env to prove reset scrubbed config/env/mounts.
    let cfg_a2 = WasiConfig {
        env: vec![("SECRET".into(), "tenant_a2".into())],
        preopens: vec![("/data".into(), dir_b.clone())],
        ..Default::default()
    };
    let req_a2 = RunRequest {
        export_name: "_start",
        call_kind: CALL_UNIT_TO_UNIT,
        gc_heap_initial_bytes: 256 << 10,
        slot3_size_bytes: 4 << 20,
        wasi: Some(&cfg_a2),
        ..Default::default()
    };
    let rep_a2 = vm.run_to_completion(&req_a2).expect("run Tenant A2");
    assert_eq!(rep_a2.status, STATUS_OK, "console={:?}", rep_a2.console);
    assert_eq!(rep_a2.console, "BETA_DATA|SECRET=tenant_a2");
    assert_eq!(vm.wasi_open_fd_count(), 2);

    // 3. Cross-tenant hot_swap_fixed to Tenant B MUST close host FDs and scrub /tmp + env!
    let same_tenant = vm
        .hot_swap_fixed(
            &Slot1Target::HotSwapWindow(&slot1_b),
            &l0_template,
            [9, 10, 11, 12],
        )
        .expect("hot_swap_fixed Tenant A -> Tenant B");
    assert!(!same_tenant);
    assert_eq!(
        vm.wasi_open_fd_count(),
        0,
        "hot_swap_fixed must close all leaked host FDs from previous tenant"
    );

    let cfg_b = WasiConfig {
        env: vec![("SECRET".into(), "tenant_b".into())],
        preopens: vec![("/data".into(), dir_b.clone())],
        ..Default::default()
    };
    let req_b = RunRequest {
        export_name: "_start",
        call_kind: CALL_UNIT_TO_UNIT,
        gc_heap_initial_bytes: 256 << 10,
        slot3_size_bytes: 4 << 20,
        wasi: Some(&cfg_b),
        ..Default::default()
    };
    let rep_b = vm.run_to_completion(&req_b).expect("run Tenant B");
    eprintln!(
        "Cross-tenant VFS isolation: reset_pages={}, Tenant B kvm_run={} us, exits={}, open_fds={}, console={:?}",
        reset_pages,
        rep_b.kvm_run_micros,
        rep_b.exits,
        vm.wasi_open_fd_count(),
        rep_b.console,
    );
    assert_eq!(
        rep_b.status, STATUS_OK,
        "Tenant B exit={} console={:?}",
        rep_b.result_i32(),
        rep_b.console
    );
    assert_eq!(rep_b.console, "clean:BETA_DATA|SECRET=tenant_b");
    assert_eq!(vm.wasi_open_fd_count(), 1, "only Tenant B's /data preopen dir remains open");
    vm.reset_to_template(&l0_template, [13, 14, 15, 16]).unwrap();
    assert_eq!(vm.wasi_open_fd_count(), 0);

    let _ = fs::remove_dir_all(&dir_a);
    let _ = fs::remove_dir_all(&dir_b);
}

// ---------------------------------------------------------------------------
// `random_get`: the guest CSPRNG across boots, restores and resets
// ---------------------------------------------------------------------------

/// An `L0` runtime whose start draws from the guest generator before the
/// snapshot is taken, re-exporting what the random tenants import.
const RANDOM_L0_RUNTIME_WAT: &str = r#"
(module
  (import "wasi_snapshot_preview1" "random_get" (func $random_get (param i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_write" (func $fd_write (param i32 i32 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "clock_time_get" (func $clock_time_get (param i32 i64 i32) (result i32)))
  (memory (export "memory") 2)
  (func (export "func/fs_runtime_start") (drop (call $random_get (i32.const 0) (i32.const 64))))
  (export "random_get" (func $random_get))
  (export "fd_write" (func $fd_write))
  (export "clock_time_get" (func $clock_time_get))
)
"#;

/// Tenant prologue and helpers: `$hex` (bytes to lowercase hex), `$print`
/// (stdout) and `$now` (monotonic ns). [`standalone`] turns a tenant into a
/// module that imports WASI directly.
const RANDOM_TENANT_HEAD: &str = r#"
(module
  (import "rt" "memory" (memory 2))
  (export "memory" (memory 0))
  (import "rt" "random_get" (func $random_get (param i32 i32) (result i32)))
  (import "rt" "fd_write" (func $fd_write (param i32 i32 i32 i32) (result i32)))
  (import "rt" "clock_time_get" (func $clock_time_get (param i32 i64 i32) (result i32)))
  (data (i32.const 4096) "0123456789abcdef")
  (func $now (result i64)
    (drop (call $clock_time_get (i32.const 1) (i64.const 1) (i32.const 4352)))
    (i64.load (i32.const 4352)))
  (func $hex (param $src i32) (param $n i32) (param $dst i32)
    (local $i i32) (local $b i32) (local $at i32)
    (block $done (loop $next
      (br_if $done (i32.ge_u (local.get $i) (local.get $n)))
      (local.set $b (i32.load8_u (i32.add (local.get $src) (local.get $i))))
      (local.set $at (i32.add (local.get $dst) (i32.shl (local.get $i) (i32.const 1))))
      (i32.store8 (local.get $at) (i32.load8_u (i32.add (i32.const 4096) (i32.shr_u (local.get $b) (i32.const 4)))))
      (i32.store8 (i32.add (local.get $at) (i32.const 1)) (i32.load8_u (i32.add (i32.const 4096) (i32.and (local.get $b) (i32.const 15)))))
      (local.set $i (i32.add (local.get $i) (i32.const 1)))
      (br $next))))
  (func $print (param $ptr i32) (param $len i32)
    (i32.store (i32.const 4400) (local.get $ptr))
    (i32.store (i32.const 4404) (local.get $len))
    (drop (call $fd_write (i32.const 1) (i32.const 4400) (i32.const 1) (i32.const 4408))))
"#;

/// Prints 32 bytes of `random_get` as hex.
fn random_tenant_wat() -> String {
    [RANDOM_TENANT_HEAD, r#"
  (func (export "_start")
    (if (call $random_get (i32.const 1024) (i32.const 32)) (then unreachable))
    (call $hex (i32.const 1024) (i32.const 32) (i32.const 2048))
    (call $print (i32.const 2048) (i32.const 64)))
)
"#]
    .concat()
}

/// `random_get` sizes and call counts for [`random_bench_tenant_wat`].
const RANDOM_BENCH: [(u32, u32); 6] =
    [(16, 400_000), (32, 400_000), (64, 400_000), (256, 100_000), (4096, 10_000), (65536, 1_000)];

/// Times each [`RANDOM_BENCH`] row and prints the nanosecond totals (u64 LE, hex).
fn random_bench_tenant_wat() -> String {
    let rows: String = RANDOM_BENCH
        .iter()
        .enumerate()
        .map(|(i, (size, n))| format!("    (call $run (i32.const {size}) (i32.const {n}) (i32.const {i}))\n"))
        .collect();
    [RANDOM_TENANT_HEAD, r#"
  (func $run (param $size i32) (param $iters i32) (param $slot i32)
    (local $i i32) (local $t0 i64)
    (local.set $t0 (call $now))
    (block $done (loop $next
      (br_if $done (i32.ge_u (local.get $i) (local.get $iters)))
      (drop (call $random_get (i32.const 65536) (local.get $size)))
      (local.set $i (i32.add (local.get $i) (i32.const 1)))
      (br $next)))
    (i64.store (i32.add (i32.const 8192) (i32.shl (local.get $slot) (i32.const 3)))
      (i64.sub (call $now) (local.get $t0))))
  (func (export "_start")
"#, &rows, r#"    (call $hex (i32.const 8192) (i32.const 48) (i32.const 9000))
    (call $print (i32.const 9000) (i32.const 96)))
)
"#]
    .concat()
}

/// A tenant that imports WASI directly and owns its memory.
fn standalone(tenant_wat: &str) -> String {
    tenant_wat
        .replace("(import \"rt\" \"memory\" (memory 2))\n  (export \"memory\" (memory 0))\n", "")
        .replace("(import \"rt\" ", "(import \"wasi_snapshot_preview1\" ")
        .replace("  (data (i32.const 4096)", "  (memory (export \"memory\") 2)\n  (data (i32.const 4096)")
}

fn random_run_request() -> RunRequest<'static> {
    RunRequest {
        export_name: "_start",
        call_kind: CALL_UNIT_TO_UNIT,
        gc_heap_initial_bytes: 256 << 10,
        slot3_size_bytes: 4 << 20,
        wasi: None,
        ..Default::default()
    }
}

/// `random_get` never repeats across two boots, a reset, or two shells
/// restored from one `L0` whose runtime already drew from the generator,
/// even at the generation that `L0` booted with (0), which used to skip the
/// guest's reseed. The control-page seed is the only input: shells (or a
/// reset) given the same seed draw the same bytes.
#[test]
fn kvm_wasi_random_get_never_repeats_across_boots_restores_and_resets() {
    let kvm = ring_backend::open_kvm().expect("open /dev/kvm");
    let elf_bytes = fs::read(locate_unikernel_elf()).expect("read unikernel ELF");
    let req = random_run_request();
    let hex = |status: u32, console: &str| -> String {
        assert_eq!(status, STATUS_OK, "console={console:?}");
        assert_eq!(console.len(), 64, "console={console:?}");
        console.to_owned()
    };

    let kernel = UnikernelImage::load_elf(&elf_bytes).expect("load unikernel ELF");
    let cwasm = precompile_for_unikernel(standalone(&random_tenant_wat()).as_bytes(), 256 << 10).unwrap();
    let boots: Vec<String> = (0..2)
        .map(|_| {
            let r = run_cwasm_once(&kvm, &kernel, &cwasm, &req).expect("boot the random module");
            hex(r.status, &r.console)
        })
        .collect();

    let rt_cwasm = precompile_for_unikernel(RANDOM_L0_RUNTIME_WAT.as_bytes(), 256 << 10).unwrap();
    let kernel = UnikernelImage::load_elf_with_capabilities(
        &elf_bytes,
        Some(&rt_cwasm),
        [None, None, None, None],
        None,
        None,
        HOST_CAP_ALL,
    )
    .expect("load ELF + random L0 runtime");
    let l0_layer = WarmVm::capture_l0_base(&kvm, &kernel, 4 << 20, 256 << 10).expect("capture L0");
    let l0_template = MaterializedSnapshot::from_layers(&l0_layer, &[]).unwrap();
    let tenant = precompile_for_unikernel(random_tenant_wat().as_bytes(), 256 << 10).unwrap();
    let slot1 = MaterializedSlot1::from_bytes(&tenant).unwrap();
    let cpuid = ring_backend::supported_cpuid(&kvm).unwrap();
    let shell = |seed: [u64; 4]| {
        let target = Some(Slot1Target::HotSwapWindow(&slot1));
        WarmVm::restore_pooled(&kvm, &cpuid, &kernel, &l0_template, &[], target, seed, 0).expect("restore shell")
    };
    let run = |vm: &mut WarmVm| {
        let r = vm.run_to_completion(&req).expect("run the random tenant");
        hex(r.status, &r.console)
    };
    let seed = |k: u64| [k, k ^ 0x5555_aaaa, k.rotate_left(17), !k];

    let mut a = shell(seed(1));
    let a1 = run(&mut a);
    a.reset_to_template(&l0_template, seed(2)).unwrap();
    let a2 = run(&mut a);
    let mut b = shell(seed(3));
    let b1 = run(&mut b);
    eprintln!("random_get: boots={boots:?} a1={a1} a2={a2} b1={b1}");
    let mut all = vec![&boots[0], &boots[1], &a1, &a2, &b1];
    all.sort_unstable();
    all.dedup();
    assert_eq!(all.len(), 5, "random_get repeated: boots={boots:?} a1={a1} a2={a2} b1={b1}");

    let (mut c, mut d) = (shell(seed(4)), shell(seed(4)));
    let c1 = run(&mut c);
    assert_eq!(run(&mut d), c1, "the same seed must give the same bytes");
    a.reset_to_template(&l0_template, seed(4)).unwrap();
    assert_eq!(run(&mut a), c1, "a reset with that seed continues the same way");
    a.reset_to_template(&l0_template, seed(5)).unwrap();
    assert_ne!(run(&mut a), c1);
}

/// `random_get` throughput inside the guest
/// (`cargo test ... -- --ignored --nocapture random_get_throughput`).
#[test]
#[ignore]
fn kvm_wasi_random_get_throughput_benchmark() {
    let kvm = ring_backend::open_kvm().expect("open /dev/kvm");
    let kernel = load_kernel();
    let cwasm = precompile_for_unikernel(standalone(&random_bench_tenant_wat()).as_bytes(), 256 << 10).unwrap();
    for round in 0..3 {
        let r = run_cwasm_once(&kvm, &kernel, &cwasm, &random_run_request()).expect("run the benchmark");
        assert_eq!(r.status, STATUS_OK, "console={:?}", r.console);
        let line: Vec<String> = RANDOM_BENCH
            .iter()
            .enumerate()
            .map(|(i, (size, n))| {
                let hex = &r.console[i * 16..i * 16 + 16];
                let bytes: Vec<u8> = (0..8).map(|j| u8::from_str_radix(&hex[j * 2..j * 2 + 2], 16).unwrap()).collect();
                let ns = u64::from_le_bytes(bytes.try_into().unwrap()) as f64;
                let per_call = ns / f64::from(*n);
                format!("{size} B: {per_call:.0} ns/call {:.0} MB/s", f64::from(*size) * f64::from(*n) / ns * 1e3)
            })
            .collect();
        eprintln!("random_get round {round}: {}", line.join(", "));
    }
}
