#![no_std]

pub mod ring;
pub use ring::*;

/// Magic value stored in [`ControlPage::magic`] (`"OFFSUNI1"`).
pub const CONTROL_MAGIC: u64 = 0x4f46_4653_554e_4931;

/// Magic value stored in [`OutputPage::magic`] (`"OFFSOUT1"`).
pub const OUTPUT_MAGIC: u64 = 0x4f46_4653_4f55_5431;

pub const PAGE_SIZE: u64 = 4096;
pub const HUGE_PAGE_SIZE: u64 = 2 << 20;

// ---------------------------------------------------------------------------
// 4-Slot Guest Physical Address (GPA) Layout (all < 2 GiB for small code model)
// ---------------------------------------------------------------------------

/// Slot 0 (RO/RX, 2 MiB-aligned): Unikernel `.text` + `.rodata` + `.eh_frame`.
/// `0x0000_0000 .. 0x0020_0000` is left unmapped as a 2 MiB NULL-pointer guard.
pub const SLOT0_GPA: u64 = 0x0020_0000;
pub const SLOT0_MAX_LEN: u64 = 0x1fe0_0000;

/// Slot 1 (RO/RX): Precompiled `.cwasm` image executed in-place (`deserialize_raw`).
pub const SLOT1_GPA: u64 = 0x2000_0000;
pub const SLOT1_MAX_LEN: u64 = 0x1000_0000;

/// Slot 2 (Guest RO / Host RW): [`ControlPage`] at offset 0 + `fs_http_in` ingress
/// (`0x3000_1000 .. 0x3010_0000`) + host capability / async fetch response buffer
/// (`0x3010_0000 .. 0x3020_0000`).
pub const SLOT2_GPA: u64 = 0x3000_0000;
pub const SLOT2_INGRESS_GPA: u64 = SLOT2_GPA + PAGE_SIZE;
pub const SLOT2_INGRESS_MAX_LEN: u64 = 0x10_0000 - PAGE_SIZE;
pub const SLOT2_HOST_RESP_GPA: u64 = SLOT2_GPA + 0x10_0000;
pub const SLOT2_HOST_RESP_LEN: u64 = 0x10_0000;

/// Slot 4 (Guest RW / Host RW, NX, `MAP_SHARED | MAP_ANONYMOUS`):
/// Shared response egress slab (`0x3020_0000 .. 0x3040_0000`, 2 MiB virtual
/// window matching `PD0[385]` and `offscript_ring.ko`'s `SZ_2M` THP slot check).
/// Demand-paged at 4 KiB so idle VMs that never touch Slot 4 pay 0 bytes of RSS
/// or `Private_Dirty`.
pub const SLOT4_EGRESS_GPA: u64 = 0x3020_0000;
pub const SLOT4_EGRESS_LEN: u64 = HUGE_PAGE_SIZE;

/// Slot 3 (Guest RW / NX): Output page, page tables, stack, `.data`/`.bss`, and heaps.
pub const SLOT3_GPA: u64 = 0x4000_0000;
pub const OUTPUT_PAGE_GPA: u64 = SLOT3_GPA;
pub const PML4_GPA: u64 = SLOT3_GPA + 0x1000;
pub const PDPT_GPA: u64 = SLOT3_GPA + 0x2000;
pub const PD0_GPA: u64 = SLOT3_GPA + 0x3000;
pub const PD1_GPA: u64 = SLOT3_GPA + 0x4000;
pub const PT_SLOT3_LOW_GPA: u64 = SLOT3_GPA + 0x5000;
pub const GDT_GPA: u64 = SLOT3_GPA + 0x6000;
pub const TLS_GPA: u64 = SLOT3_GPA + 0x7000;
/// Pool of eight 4 KiB page tables (`0x4000_8000 .. 0x4001_0000`) covering the
/// first 16 MiB of Slot 1 (`0x2000_0000 .. 0x2100_0000`) for 4 KiB `W^X` splits.
pub const PT_SLOT1_POOL_GPA: u64 = SLOT3_GPA + 0x8000;
pub const PT_SLOT1_COUNT: u64 = 8;

/// Unmapped 4 KiB guard page below the Ring-0 + Wasm execution stack.
pub const STACK_GUARD_GPA: u64 = SLOT3_GPA + 0x1_0000;
pub const STACK_BASE_GPA: u64 = SLOT3_GPA + 0x1_1000;
pub const STACK_TOP_GPA: u64 = SLOT3_GPA + 0x20_0000;

/// Start of the unikernel's writable `.data` / `.bss` segment in Slot 3.
pub const KERNEL_RW_GPA: u64 = SLOT3_GPA + 0x20_0000;

// GDT segment selectors.
pub const GDT_KERNEL_CS: u16 = 0x08;
pub const GDT_KERNEL_DS: u16 = 0x10;

// ---------------------------------------------------------------------------
// Synchronous `OUT dx, eax` Hypercall Opcodes (`kvm_run.io`, 0 extra ioctls)
// ---------------------------------------------------------------------------

/// Post-`$init` Zygote snapshot checkpoint (`L1`); blocks for next request.
pub const HC_READY_FOR_REQUEST: u16 = 0x0100;
/// Execution completed (`eax` = status code: 0 = ok).
pub const HC_DONE: u16 = 0x0101;
/// Guest yielded awaiting async host completion (`fetch`, timer) — cooperative `L2` suspend point.
pub const HC_YIELD_ASYNC: u16 = 0x0102;
/// Batched console flush (`eax` = byte count currently in `OutputPage::console`).
pub const HC_CONSOLE_FLUSH: u16 = 0x0103;
/// Generic base runtime (`L0`) snapshot checkpoint right after `fs_runtime_start`, before reading Slot 1.
pub const HC_SNAPSHOT_L0_READY: u16 = 0x0104;
/// Multi-turn request response ready (`eax` = response byte count in `OutputPage::console`).
pub const HC_HTTP_RESPONSE: u16 = 0x0105;
/// Synchronous host capability RPC (`eax` = Slot 3 GPA of [`HostCallRequest`];
/// host writes [`HostCallResponse`] + payload to [`SLOT2_HOST_RESP_GPA`]).
pub const HC_HOST_CALL: u16 = 0x0106;
/// Streaming HTTP response chunk (`eax` = Slot 3 GPA of [`HttpStreamChunkDesc`]);
/// delivers status/headers and/or `ReadableStream` body chunks before the final
/// turn-completing [`HC_HTTP_RESPONSE`].
pub const HC_HTTP_STREAM_CHUNK: u16 = 0x0107;
/// Unrecoverable guest panic or trap (`eax` = message length in `OutputPage::console`).
pub const HC_PANIC: u16 = 0x01ff;

// ---------------------------------------------------------------------------
// Synchronous `HC_HOST_CALL` Opcodes & Capability Flags
// ---------------------------------------------------------------------------

pub const HOST_CAP_SYNC_CALL: u32 = 1 << 0;
pub const HOST_CAP_CRYPTO: u32 = 1 << 1;
pub const HOST_CAP_COMPRESSION: u32 = 1 << 2;
pub const HOST_CAP_FETCH: u32 = 1 << 3;
pub const HOST_CAP_INTL: u32 = 1 << 4;
pub const HOST_CAP_TZ: u32 = 1 << 5;
pub const HOST_CAP_DYNAMIC: u32 = 1 << 6;
pub const HOST_CAP_WASI_FS: u32 = 1 << 7;
pub const HOST_CAP_NODE: u32 = 1 << 8;
pub const HOST_CAP_TIMERS: u32 = 1 << 9;
pub const HOST_CAP_ALL: u32 = HOST_CAP_SYNC_CALL
    | HOST_CAP_CRYPTO
    | HOST_CAP_COMPRESSION
    | HOST_CAP_FETCH
    | HOST_CAP_INTL
    | HOST_CAP_TZ
    | HOST_CAP_DYNAMIC
    | HOST_CAP_WASI_FS
    | HOST_CAP_NODE
    | HOST_CAP_TIMERS;

pub const HOST_OP_INTL_DATA_LEN: u32 = 0x0100;
pub const HOST_OP_INTL_LOCALE_OP: u32 = 0x0101;

pub const HOST_OP_TZ_GET: u32 = 0x0200;
pub const HOST_OP_TZ_OFFSET: u32 = 0x0201;
pub const HOST_OP_TZ_CANDIDATES: u32 = 0x0202;
pub const HOST_OP_TZ_TRANSITION: u32 = 0x0203;

pub const HOST_OP_COMPRESS_CREATE: u32 = 0x0300;
pub const HOST_OP_COMPRESS_STEP: u32 = 0x0301;
pub const HOST_OP_COMPRESS_DROP: u32 = 0x0302;

pub const HOST_OP_CRYPTO_RANDOM: u32 = 0x0400;
pub const HOST_OP_CRYPTO_DIGEST: u32 = 0x0401;
pub const HOST_OP_CRYPTO_HMAC_SIGN: u32 = 0x0402;
pub const HOST_OP_CRYPTO_HMAC_VERIFY: u32 = 0x0403;
pub const HOST_OP_CRYPTO_CIPHER: u32 = 0x0404;

/// Dynamic code compilation (`eval`, `new Function`, ES Modules `import()`, `--lazy`,
/// Tier-0 -> Native Cranelift JIT). Opcodes strictly in `0x0500..=0x05ff`.
pub const HOST_OP_DYNAMIC_COMPILE: u32 = 0x0500;
/// Chunked read for dynamic responses exceeding `SLOT2_HOST_RESP_LEN` (`1 MiB`).
/// `arg0 = transfer_id`, `arg1 = byte_offset`, `arg2 = max_chunk_len`.
pub const HOST_OP_DYNAMIC_READ_CHUNK: u32 = 0x0501;
/// Release a chunked transfer (`arg0 = 0, arg1 = transfer_id`) or retire a
/// dynamic lazy namespace (`arg0 = 1, arg1 = namespace_base`).
pub const HOST_OP_DYNAMIC_RELEASE: u32 = 0x0502;
/// Fetch UTF-16 script source slice for `Function.prototype.toString`.
/// `arg0 = identity_hash`, `arg1 = identity_len | (start << 32)`, `arg2 = count`.
pub const HOST_OP_DYNAMIC_SCRIPT_SOURCE: u32 = 0x0503;

// Track E opcode range: `0x0600..=0x06ff` (WASI, capability VFS, script_source, `--node-compat`).
pub const HOST_OP_WASI_GET_ARGS: u32 = 0x0600;
pub const HOST_OP_WASI_GET_ENVIRON: u32 = 0x0601;
pub const HOST_OP_WASI_STDIN_READ: u32 = 0x0602;
pub const HOST_OP_WASI_GET_PREOPENS: u32 = 0x0603;

pub const HOST_OP_WASI_OPEN: u32 = 0x0610;
pub const HOST_OP_WASI_CLOSE: u32 = 0x0611;
pub const HOST_OP_WASI_READ: u32 = 0x0612;
pub const HOST_OP_WASI_PREAD: u32 = 0x0613;
pub const HOST_OP_WASI_WRITE: u32 = 0x0614;
pub const HOST_OP_WASI_PWRITE: u32 = 0x0615;
pub const HOST_OP_WASI_SEEK: u32 = 0x0616;
pub const HOST_OP_WASI_TELL: u32 = 0x0617;
pub const HOST_OP_WASI_FD_FILESTAT_GET: u32 = 0x0618;
pub const HOST_OP_WASI_FD_FILESTAT_SET_SIZE: u32 = 0x0619;
pub const HOST_OP_WASI_FD_FILESTAT_SET_TIMES: u32 = 0x061a;
pub const HOST_OP_WASI_PATH_FILESTAT_GET: u32 = 0x061b;
pub const HOST_OP_WASI_PATH_FILESTAT_SET_TIMES: u32 = 0x061c;
pub const HOST_OP_WASI_PATH_CREATE_DIR: u32 = 0x061d;
pub const HOST_OP_WASI_PATH_REMOVE_DIR: u32 = 0x061e;
pub const HOST_OP_WASI_PATH_UNLINK: u32 = 0x061f;
pub const HOST_OP_WASI_PATH_RENAME: u32 = 0x0620;
pub const HOST_OP_WASI_PATH_READLINK: u32 = 0x0621;
pub const HOST_OP_WASI_PATH_SYMLINK: u32 = 0x0622;
pub const HOST_OP_WASI_FD_READDIR: u32 = 0x0623;
pub const HOST_OP_WASI_FD_SYNC: u32 = 0x0624;
pub const HOST_OP_WASI_FD_ALLOCATE: u32 = 0x0625;
pub const HOST_OP_WASI_FD_FDSTAT_SET_FLAGS: u32 = 0x0626;

pub const HOST_OP_SCRIPT_SOURCE: u32 = 0x0630;

pub const HOST_OP_NODE_GET_CWD: u32 = 0x0640;
pub const HOST_OP_NODE_ZLIB_ONESHOT: u32 = 0x0641;
pub const HOST_OP_NODE_ZLIB_CREATE: u32 = 0x0642;
pub const HOST_OP_NODE_ZLIB_PUSH: u32 = 0x0643;
pub const HOST_OP_NODE_ZLIB_CLOSE: u32 = 0x0644;

pub const HOST_OP_NODE_CRYPTO_CALL: u32 = 0x0650;
pub const HOST_OP_NODE_CRYPTO_DROP: u32 = 0x0651;

pub const HOST_OP_NODE_FS_CALL: u32 = 0x0660;

/// Track DW-1 async timer negotiation over [`HC_HOST_CALL`]:
/// wait up to `arg0` ns for a guest timer (`arg1` bit 0 = guest may park at [`HC_YIELD_ASYNC`]).
pub const HOST_OP_TIMER_WAIT: u32 = 0x0700;
/// [`HOST_OP_TIMER_WAIT`] status: host slept inline (`out0` = elapsed ns).
pub const TIMER_WAIT_STATUS_SLEPT: i32 = 0;
/// [`HOST_OP_TIMER_WAIT`] status: guest should park at [`HC_YIELD_ASYNC`] with a timer-only batch.
pub const TIMER_WAIT_STATUS_YIELD: i32 = 1;
/// [`AsyncBatchYieldDesc::flags`] bit: timer-only wait; sleep `sleep_ns` and deliver no fetch responses.
pub const AYLD_FLAG_TIMER_ONLY: u32 = 1 << 0;
/// [`AsyncBatchRespHeader::flags`] bit: more completed fetch responses remain queued on the host.
pub const ARSP_FLAG_MORE: u32 = 1 << 0;
/// [`AsyncBatchRespHeader::flags`] bit: host holds no outstanding or queued fetches for this guest.
pub const ARSP_FLAG_IDLE: u32 = 1 << 1;

/// Magic for Slot 0 indexed IANA `TZif` pack (`"FSTZ"`, version 1).
pub const TZ_PACK_MAGIC: [u8; 4] = *b"FSTZ";
pub const TZ_PACK_VERSION: u32 = 1;

/// Magic for [`AsyncFetchYieldDesc`] in Slot 3 (`"FTCH"`).
pub const ASYNC_FETCH_REQ_MAGIC: u32 = 0x4654_4348;
/// Magic for [`AsyncFetchRespHeader`] in Slot 2 (`"FRSP"`).
pub const ASYNC_FETCH_RESP_MAGIC: u32 = 0x4652_5350;

/// Magic for batched [`AsyncBatchYieldDesc`] in Slot 3 (`"AYLD"`), carrying
/// `0..=N` concurrent outbound `fetch()` requests plus an optional monotonic
/// timer wakeup deadline (`sleep_ns`) in a single [`HC_YIELD_ASYNC`] exit.
pub const ASYNC_BATCH_REQ_MAGIC: u32 = 0x4159_4c44;
/// Magic for batched [`AsyncBatchRespHeader`] in Slot 2 (`"ARSP"`).
pub const ASYNC_BATCH_RESP_MAGIC: u32 = 0x4152_5350;

/// Magic for [`HttpStreamChunkDesc`] in Slot 3 (`"HSTM"`).
pub const HTTP_STREAM_MAGIC: u32 = 0x4853_544d;
/// [`HttpStreamChunkDesc::flags`] bit: `status` and `headers_gpa..+headers_len` are valid.
pub const HTTP_STREAM_FLAG_HEAD: u32 = 1 << 0;
/// [`HttpStreamChunkDesc::flags`] bit: `body_gpa..+body_len` carries a body chunk.
pub const HTTP_STREAM_FLAG_BODY: u32 = 1 << 1;
/// [`HttpStreamChunkDesc::flags`] bit: end-of-stream (`ReadableStream` closed).
pub const HTTP_STREAM_FLAG_EOF: u32 = 1 << 2;
/// [`HttpStreamChunkDesc::flags`] bit: stream aborted after headers were committed.
pub const HTTP_STREAM_FLAG_ERROR: u32 = 1 << 3;

/// Binary HTTP request ingress prefix byte at [`SLOT2_INGRESS_GPA`]:
/// `b'B'` + `u32 head_len_le` + `METHOD\tURL\nname\tvalue\n...` (`head_len` bytes)
/// + raw binary body bytes (`ingress_len - 5 - head_len`).
pub const HTTP_INGRESS_PREFIX_BINARY: u8 = b'B';
/// Binary HTTP response egress prefix byte:
/// `b'B'` + `u32 head_len_le` + `STATUS\nname\tvalue\n...` (`head_len` bytes)
/// + raw binary body bytes.
pub const HTTP_EGRESS_PREFIX_BINARY: u8 = b'B';

/// [`HC_HTTP_RESPONSE`] `eax` / [`SpscMailbox::resp_len`] flag: response bytes
/// live at [`SLOT4_EGRESS_GPA`] `0..len` instead of `OutputPage::console`.
pub const HTTP_RESP_FLAG_SLOT4: u32 = 1 << 31;
/// [`HC_HTTP_RESPONSE`] `eax` / [`SpscMailbox::resp_len`] flag (valid with
/// [`HTTP_RESP_FLAG_SLOT4`]): payload in Slot 4 is framed as [`HTTP_EGRESS_BIN_MAGIC`]
/// (`FSB1`) binary response records rather than classic text/`B` egress.
pub const HTTP_RESP_FLAG_BINARY_FRAME: u32 = 1 << 30;
/// Byte-length mask for [`HC_HTTP_RESPONSE`] `eax` and [`SpscMailbox::resp_len`].
pub const HTTP_RESP_LEN_MASK: u32 = 0x3fff_ffff;

/// Zero-rope binary HTTP request batch/single ingress magic at [`SLOT2_INGRESS_GPA`]:
/// Header (8 bytes): `[magic: 4][count: u16 LE][flags: u16 LE]`.
/// Followed by `count` records, each:
/// `[req_flags: u8][method_code: u8][url_len: u16 LE][text_len: u32 LE][bin_body_len: u32 LE]`
/// `[text_payload: text_len bytes][bin_body: bin_body_len bytes]`.
pub const HTTP_INGRESS_BIN_MAGIC: [u8; 4] = *b"\0FSQ";
/// [`HTTP_INGRESS_BIN_MAGIC`] record `req_flags` bit: host verified verbatim method & canonical URL.
pub const HTTP_REQ_FLAG_LAZY: u8 = 1 << 0;
/// [`HTTP_INGRESS_BIN_MAGIC`] record `req_flags` bit: request has a binary body (`bin_body` present).
pub const HTTP_REQ_FLAG_BINARY_BODY: u8 = 1 << 1;
/// [`HTTP_INGRESS_BIN_MAGIC`] record `req_flags` bit: `text_payload` contains headers after `URL\n`.
pub const HTTP_REQ_FLAG_HAS_HEADERS: u8 = 1 << 2;
/// [`HTTP_INGRESS_BIN_MAGIC`] record `req_flags` bit: `text_payload` contains a text body after `\n\n`.
pub const HTTP_REQ_FLAG_HAS_TEXT_BODY: u8 = 1 << 3;
/// [`HTTP_INGRESS_BIN_MAGIC`] record `req_flags` bit: host verified `text_payload` is pure ASCII.
pub const HTTP_REQ_FLAG_TEXT_ASCII: u8 = 1 << 4;

/// Standard HTTP method codes in [`HTTP_INGRESS_BIN_MAGIC`] records (`0` = custom method in `text_payload`).
pub const HTTP_METHOD_CUSTOM: u8 = 0;
pub const HTTP_METHOD_GET: u8 = 1;
pub const HTTP_METHOD_POST: u8 = 2;
pub const HTTP_METHOD_PUT: u8 = 3;
pub const HTTP_METHOD_DELETE: u8 = 4;
pub const HTTP_METHOD_HEAD: u8 = 5;
pub const HTTP_METHOD_OPTIONS: u8 = 6;
pub const HTTP_METHOD_PATCH: u8 = 7;

/// Direct `Variant::Http` (`offscript.http.dispatch`) pre-framed compact packet
/// batch/single ingress magic at [`SLOT2_INGRESS_GPA`]:
/// Header (8 bytes): `[b"FSQ2": 4][count: u16 LE][flags: u16 LE]`.
/// Followed by `count` (`1..=32`) records, each:
/// `[packet_len: u32 LE][compact Variant::Http kind=1 request packet: packet_len bytes]`.
/// Replies are emitted directly into [`SLOT4_EGRESS_GPA`] as [`HTTP_EGRESS_BIN_MAGIC`] (`FSB1`).
pub const HTTP_INGRESS_PACKET_BATCH_MAGIC: [u8; 4] = *b"FSQ2";

/// Zero-rope binary HTTP response batch/single egress magic at [`SLOT4_EGRESS_GPA`]:
/// Header (8 bytes): `[magic: 4][count: u16 LE][flags: u8][reserved: u8]`.
/// Followed by `count` frames, each:
/// `[status: u16 LE][header_count: u16 LE][body_byte_len: u32 LE]`
/// `[header_count * (name_len: u16 LE, val_len: u16 LE, name_bytes, val_bytes)]`
/// `[body_bytes: body_byte_len bytes]`.
pub const HTTP_EGRESS_BIN_MAGIC: [u8; 4] = *b"FSB1";
/// [`HTTP_EGRESS_BIN_MAGIC`] header `flags` bit: the next request in the batch
/// (`index == count`) was left in flight (pending promise, byte body, or Slot 4
/// overflow) and must be resumed via a follow-up `C` turn.
pub const HTTP_EGRESS_FLAG_IN_FLIGHT: u8 = 1 << 0;

/// Guest-allocated request descriptor in Slot 3 passed via `eax` to [`HC_HOST_CALL`].
#[repr(C)]
#[derive(Copy, Clone, Default)]
pub struct HostCallRequest {
    pub op: u32,
    pub flags: u32,
    pub arg0: u64,
    pub arg1: u64,
    pub arg2: u64,
    pub req_gpa: u64,
    pub req_len: u32,
    pub _pad: u32,
}

const _: () = assert!(core::mem::size_of::<HostCallRequest>() == 48);

/// Host-populated response header written to [`SLOT2_HOST_RESP_GPA`] on [`HC_HOST_CALL`],
/// immediately followed by `resp_len` response payload bytes.
#[repr(C)]
#[derive(Copy, Clone, Default)]
pub struct HostCallResponse {
    pub status: i32,
    pub resp_len: u32,
    pub out0: u64,
    pub out1: u64,
    pub out2: u64,
}

const _: () = assert!(core::mem::size_of::<HostCallResponse>() == 32);

/// Guest-allocated descriptor in Slot 3 passed via `eax` to [`HC_YIELD_ASYNC`]
/// when yielding for an outbound `fetch()` request.
#[repr(C)]
#[derive(Copy, Clone, Default)]
pub struct AsyncFetchYieldDesc {
    pub magic: u32,
    pub flags: u32,
    pub fetch_id: u64,
    pub payload_gpa: u64,
    pub payload_len: u32,
    pub _pad: u32,
}

const _: () = assert!(core::mem::size_of::<AsyncFetchYieldDesc>() == 32);

/// Host-populated response header written to [`SLOT2_HOST_RESP_GPA`] before resuming
/// a guest suspended at [`HC_YIELD_ASYNC`] for an outbound `fetch()`.
///
/// Immediately followed by `head_meta_len` bytes (Offscript `FetchHead::metadata()` wire format)
/// and then `body_len` bytes (when `has_body != 0`).
#[repr(C)]
#[derive(Copy, Clone, Default)]
pub struct AsyncFetchRespHeader {
    pub magic: u32,
    /// `0` = NetworkError, `1` = Complete (buffered).
    pub mode: u32,
    pub fetch_id: u64,
    pub head_meta_len: u32,
    pub body_len: u32,
    pub has_body: u32,
    pub _pad: u32,
}

const _: () = assert!(core::mem::size_of::<AsyncFetchRespHeader>() == 32);

/// Guest-allocated descriptor in Slot 3 passed via `eax` to [`HC_YIELD_ASYNC`]
/// when yielding for `0..=N` concurrent outbound `fetch()` requests and/or a
/// pending guest timer (`sleep_ns > 0`).
///
/// `fetches_gpa` points to an array of `fetch_count` [`AsyncFetchYieldDesc`]
/// entries in Slot 3 (`0` when `fetch_count == 0`).
#[repr(C)]
#[derive(Copy, Clone, Default)]
pub struct AsyncBatchYieldDesc {
    pub magic: u32,
    pub flags: u32,
    pub fetch_count: u32,
    pub _pad: u32,
    /// Maximum host sleep duration in nanoseconds until the earliest guest
    /// timer fires (`0` = no timer pending; `u64::MAX` = wait indefinitely for fetches).
    pub sleep_ns: u64,
    pub fetches_gpa: u64,
}

const _: () = assert!(core::mem::size_of::<AsyncBatchYieldDesc>() == 32);

/// Host-populated batch response header written to [`SLOT2_HOST_RESP_GPA`]
/// before resuming a guest suspended with [`AsyncBatchYieldDesc`].
///
/// Immediately followed by `resp_count` back-to-back `[AsyncFetchRespHeader +
/// head_meta_bytes + body_bytes]` records (each 8-byte aligned or unpadded
/// packed sequentially). `elapsed_ns` reports how long the host waited so the
/// guest can advance/verify monotonic timer progress across `L2` hibernation.
#[repr(C)]
#[derive(Copy, Clone, Default)]
pub struct AsyncBatchRespHeader {
    pub magic: u32,
    pub resp_count: u32,
    pub flags: u32,
    pub _pad: u32,
    pub elapsed_ns: u64,
}

const _: () = assert!(core::mem::size_of::<AsyncBatchRespHeader>() == 24);

/// Guest-allocated descriptor in Slot 3 passed via `eax` to [`HC_HTTP_STREAM_CHUNK`]
/// for zero-copy streaming HTTP response headers and `ReadableStream` body chunks.
#[repr(C)]
#[derive(Copy, Clone, Default)]
pub struct HttpStreamChunkDesc {
    pub magic: u32,
    pub flags: u32,
    pub status: u32,
    pub headers_len: u32,
    pub headers_gpa: u64,
    pub body_gpa: u64,
    pub body_len: u32,
    pub _pad: u32,
}

const _: () = assert!(core::mem::size_of::<HttpStreamChunkDesc>() == 40);

// ---------------------------------------------------------------------------
// ControlPage Flags
// ---------------------------------------------------------------------------

/// Emit `HC_READY_FOR_REQUEST` after `$init` (`L1` snapshot checkpoint).
pub const FLAG_CHECKPOINT_L1: u32 = 1 << 0;
/// Boot generic `L0` runtime from Slot 0, call `fs_runtime_start`, and emit `HC_SNAPSHOT_L0_READY`
/// before reading Slot 1 (`cwasm_gpa`/`cwasm_len`).
pub const FLAG_CHECKPOINT_L0: u32 = 1 << 1;
/// After `$init` / `HC_READY_FOR_REQUEST`, serve requests in a loop from `SLOT2_INGRESS_GPA`
/// until `FLAG_SHUTDOWN` is set by the host.
pub const FLAG_REQUEST_LOOP: u32 = 1 << 2;
/// Host-set flag instructing a waiting `FLAG_REQUEST_LOOP` guest to exit cleanly with `HC_DONE(0)`.
pub const FLAG_SHUTDOWN: u32 = 1 << 3;
/// Adaptive `0-VMEXIT` shared-memory SPSC request ring (see [`SpscMailbox`]).
///
/// After publishing a response (`OutputPage::spsc.resp_seq = ControlPage::request_id`,
/// Release), a `FLAG_REQUEST_LOOP` guest spins with `pause` for up to
/// [`ControlPage::spsc_spin_us`] watching `request_id` (Slot 2, Guest-RO) instead of
/// exiting. A host producer that posts the next request inside that window is served
/// with **0 VMEXITs**; when the window expires the guest parks with one
/// `HC_HTTP_RESPONSE` exit. Cleared by the host to detach (the guest then parks).
pub const FLAG_SPSC_RING: u32 = 1 << 4;
/// Boot the guest `Engine` WITHOUT `Config::unikernel_fixed_gc_heap` (GC heap
/// and card table at bump-allocated addresses, loaded through `vmctx`), for
/// A/B measurements against the default fixed layout. The `.cwasm` must be
/// precompiled to match (`precompile_for_unikernel_with_gc_layout(.., false)`).
pub const FLAG_LEGACY_GC_LAYOUT: u32 = 1 << 5;
/// Demand-commit the lazy Wasm arena with 4 KiB stage-1 PTEs only, never
/// promoting a fault to a 2 MiB `PTE_PS` PDE (A/B measurements on the same
/// ELF). By default the guest maps a 2 MiB-aligned window of a writable,
/// non-executable VMA at or above `0x0100_0000_0000` (GC heap, linear
/// memories) with one 2 MiB stage-1 PDE when the VMA covers the whole window.
/// Latched at boot and again when an `L0` snapshot wakes.
pub const FLAG_DISABLE_STAGE1_2M: u32 = 1 << 6;
/// Boot the guest `Engine` with `Inlining::No` instead of the default
/// `Inlining::Yes` (A/B measurements on the same ELF). The `.cwasm` must be
/// precompiled to match (`precompile_for_unikernel_ab(.., inlining: false)`):
/// Wasmtime refuses a module whose inlining tunable differs from the engine's.
pub const FLAG_NO_INLINING: u32 = 1 << 7;
/// Leave the guest `Store` at Wasmtime's stock GC heap sizing (double on
/// growth, grow once the live set fills 50%) instead of Offscript's policy
/// (`configure_gc_heap`: grow to 3x the live set, at 40%), for A/B
/// measurements. Latched when the `Store` is created (cold boot or `L0`).
pub const FLAG_STOCK_GC_POLICY: u32 = 1 << 8;
/// Bare-metal execution mode (UEFI / PVH / Multiboot2 / standalone QEMU):
/// routes console output to `16550` UART `COM1` (`0x3F8`), self-calibrates
/// `tsc_khz` (CPUID/PIT), wall clock (CMOS RTC), and `rng_seed` (`RDRAND`) when
/// zero in [`ControlPage`], and halts/powers off cleanly without `unikernel-vmm`
/// `0x01xx` PIO hypercalls.
pub const FLAG_BARE_METAL: u32 = 1 << 9;
/// Probe PCIe class `01:08:02` (NVMe) in Ring 0 and expose `/dev/nvme0n1` raw
/// block access plus `/nvme` persistent FAT32 filesystem directly to WASI and
/// `node:fs` with 0 host calls.
pub const FLAG_RING0_NVME: u32 = 1 << 10;
/// Probe PCIe `virtio-net` in Ring 0 and run `#![no_std]` `smoltcp` + `rustls`
/// for outbound `fetch()` (HTTP/HTTPS + DNS) and inbound `serve()` HTTP/1.1.
pub const FLAG_RING0_NET: u32 = 1 << 11;
/// The guest runs at CPL3 under `/dev/offscript-ring` (`offscript_ring.ko`)
/// instead of Ring 0 in a KVM guest: hypercalls, `invlpg` and fault delivery
/// go through the ring `syscall`s (see [`ring`]). The host sets it on every
/// boot and restore on that backend and clears it on KVM, so one `L0`
/// snapshot wakes on either backend; the guest re-reads it on wake.
pub const FLAG_CPL3_RING: u32 = 1 << 12;
/// Boot the guest `Engine` WITHOUT `Config::unikernel_fixed_linear_memory`
/// (primary linear memory 0 at a bump-allocated address, loaded through
/// `vmctx`), for A/B measurements against the default fixed layout
/// (`0x0200_0000_0000`). The `.cwasm` must be precompiled to match.
pub const FLAG_LEGACY_LINEAR_MEMORY: u32 = 1 << 13;
/// Host has mapped [`SLOT4_EGRESS_GPA`] (`SLOT4_EGRESS_LEN` bytes, Guest RW + NX)
/// and understands [`HTTP_RESP_FLAG_SLOT4`] / [`HTTP_RESP_FLAG_BINARY_FRAME`]
/// in [`HC_HTTP_RESPONSE`] and [`SpscMailbox::resp_len`].
pub const FLAG_SLOT4_EGRESS: u32 = 1 << 14;
/// Upper bound accepted by the guest for [`ControlPage::spsc_spin_us`].
pub const SPSC_MAX_SPIN_US: u32 = 10_000;

/// [`ControlPage::gc_opt_flags`]: run a full compacting GC before the `L1`
/// `HC_READY_FOR_REQUEST` checkpoint so `$init` garbage is reclaimed and every
/// restored/reset VM starts with an empty nursery.
pub const GC_OPT_COMPACT_BEFORE_L1: u32 = 1 << 0;
/// [`ControlPage::gc_opt_flags`]: read-touch one byte per 2 MiB window of the
/// GC heap (and per 4 KiB page of its card table) before `L1` capture so guest
/// page tables are frozen in `L1` without dirtying the zero data pages.
pub const GC_OPT_PRECOMMIT_L1_NURSERY: u32 = 1 << 1;
/// [`ControlPage::gc_opt_flags`]: at the end of a request/batch turn (when the
/// Wasm stack is empty), run a minor GC whenever nursery usage crosses half its
/// capacity and old-space headroom allows, preventing mid-request promotion.
pub const GC_OPT_TURN_BOUNDARY_MINOR: u32 = 1 << 2;

/// Magic for packed bare-metal boot payload (`"OFFSBM01"`), carrying Slot 0
/// shared blobs (`runtime.cwasm`, engines, `intl`/`tz` data, optional
/// `compiler.cwasm`) and the tenant Slot 1 `unit.cwasm` as a single initrd or
/// UEFI ESP file.
pub const BARE_METAL_PACK_MAGIC: [u8; 8] = *b"OFFSBM01";
pub const BARE_METAL_PACK_VERSION: u32 = 1;

// ---------------------------------------------------------------------------
// Entry Call Kinds
// ---------------------------------------------------------------------------

/// Call `() -> ()` export (e.g. script `run` / `_start`).
pub const CALL_UNIT_TO_UNIT: u32 = 0;
/// Call `() -> f64` export and store IEEE-754 bits in [`OutputPage::result_bits`].
pub const CALL_UNIT_TO_F64: u32 = 1;
/// Call `(f64, f64) -> f64` export with `args_f64[0..2]`.
pub const CALL_F64_PAIR_TO_F64: u32 = 2;
/// Call `() -> i32` export and store sign-extended bits in [`OutputPage::result_bits`].
pub const CALL_UNIT_TO_I32: u32 = 3;
/// Call Offscript's `"wasi:cli/run@0.2.1#run"` (`() -> i32`) export (plus optional
/// `"offscript.setup"` / named follow-up export).
pub const CALL_OFFSCRIPT_RUN: u32 = 4;
/// Skip Wasm entirely and run the guest's lazy-memory self-test through the
/// `wasmtime_mmap_*` / `wasmtime_mprotect` C ABI: 2 MiB stage-1 commits, PDE
/// splits on partial `mprotect` / `mmap_remap`, 2 MiB frame recycling, and
/// page-table reclaim. [`OutputPage::result_bits`] is 0 on success, otherwise
/// the failing step number (details on the console).
pub const CALL_VM_SELFTEST: u32 = 5;

pub const STATUS_RUNNING: u32 = 0;
pub const STATUS_OK: u32 = 1;
pub const STATUS_ERR: u32 = 2;
pub const STATUS_PANIC: u32 = 3;

/// Host-populated, Guest-Read-Only control page at [`SLOT2_GPA`].
#[repr(C, align(4096))]
pub struct ControlPage {
    pub magic: u64,
    pub cwasm_gpa: u64,
    pub cwasm_len: u64,
    pub slot3_gpa: u64,
    pub slot3_len: u64,
    /// First free 4 KiB-aligned GPA in Slot 3 above `.bss`.
    pub heap_start_gpa: u64,
    /// Initial Wasmtime GC heap size in bytes (e.g. `512 << 10` or `2 << 20`).
    pub gc_heap_initial_bytes: u64,
    pub tsc_khz: u64,
    pub wall_clock_ns: u64,
    /// 256 bits from the host OS generator, rewritten on every boot,
    /// restore and reset: the guest CSPRNG's only seed (all zero = none;
    /// the guest then seeds from `RDRAND`).
    pub rng_seed: [u64; 4],
    pub args_f64: [f64; 4],
    pub call_kind: u32,
    pub export_name_len: u32,
    pub export_name: [u8; 64],
    /// Loop count inside the guest before exiting (for zero-exit throughput & GC stress checks).
    pub repeat_calls: u32,
    pub flags: u32,
    /// Optional shared `runtime.cwasm` in Slot 0 for `--link runtime` split mode.
    pub runtime_cwasm_gpa: u64,
    pub runtime_cwasm_len: u64,
    /// Optional shared precompiled lazy engines in Slot 0 (`[0]=regex, [1]=normalizer, [2]=temporal`).
    pub engine_cwasm_gpa: [u64; 3],
    pub engine_cwasm_len: [u64; 3],
    /// Monotonic counter bumped by host on every snapshot restore/fork to trigger lazy RNG & clock refresh.
    pub resume_generation: u64,
    /// Byte length of the active zero-copy request payload at [`SLOT2_INGRESS_GPA`].
    pub ingress_len: u32,
    /// Host-assigned request sequence ID for multi-turn serving.
    pub request_id: u32,
    /// Optional shared precompiled `intl.cwasm` lazy engine in Slot 0 (engine index 3).
    pub intl_cwasm_gpa: u64,
    pub intl_cwasm_len: u64,
    /// Optional shared read-only `FSI1` ICU4X Intl payload blob in Slot 0.
    pub intl_data_gpa: u64,
    pub intl_data_len: u64,
    /// Optional shared read-only `FSTZ1` indexed IANA TZif pack in Slot 0.
    pub tz_data_gpa: u64,
    pub tz_data_len: u64,
    /// Bitmask of host-enabled capabilities (`HOST_CAP_*`).
    pub host_cap_flags: u32,
    pub _cap_pad: u32,
    /// Maximum guest spin window (µs) after each response while [`FLAG_SPSC_RING`] is set.
    pub spsc_spin_us: u32,
    pub _spsc_pad: u32,
    /// Optional shared read-only `FSIC` locale index in Slot 0 (canonical
    /// tag bits + ICU4X fallback chains for the `FSI1` blob's locales).
    pub intl_canonical_gpa: u64,
    pub intl_canonical_len: u64,
    /// Optional shared read-only `compiler.cwasm` (`wasm32-wasip1` self-hosted
    /// Offscript + Cranelift compiler) in Slot 0 for 0-host-call `eval`,
    /// `new Function`, dynamic `import()`, and Tier-0 -> Cranelift tier-up.
    pub compiler_cwasm_gpa: u64,
    pub compiler_cwasm_len: u64,
    /// Optional Ring-0 `smoltcp` IPv4 configuration (big-endian / network byte
    /// order `u32`, e.g. `0x0a00_020f` = `10.0.2.15`; `0` = auto/DHCP).
    pub net_ipv4_be: u32,
    pub net_gateway_ipv4_be: u32,
    pub net_dns_ipv4_be: u32,
    pub net_prefix_len: u8,
    /// `1` = run DHCPv4 client when `net_ipv4_be == 0`.
    pub net_use_dhcp: u8,
    /// Inbound TCP port for `FLAG_REQUEST_LOOP` + `FLAG_RING0_NET` HTTP server (default `8080` when `0`).
    pub net_listen_port: u16,
    /// Optional explicit physical BAR0 GPA override for Ring-0 NVMe (`0` = PCI scan).
    pub nvme_bar0_gpa: u64,
    /// Optional explicit physical MMIO BAR GPA override for modern `virtio-net 1.0` (`0` = PCI scan).
    pub virtio_net_mmio_gpa: u64,
    /// On the CPL3 ring, optional `[ring_inval_gva, +ring_inval_pages * 4 KiB)`
    /// Slot 1 permission-narrowing range to flush via `RING_SYSCALL_INVLPG` on
    /// `resume_generation` change (keeps Slot 0 2 MiB leaves warm across
    /// cross-tenant hot-swaps whose `.cwasm` `.text` page counts differ).
    pub ring_inval_gva: u64,
    pub ring_inval_pages: u32,
    pub _ring_inval_pad: u32,
    /// Optional target GC heap capacity (bytes) to grow to before the `L1`
    /// checkpoint (or on first resume of a smaller snapshot). `0` = default.
    pub gc_heap_target_bytes: u64,
    /// Optional generational nursery byte ceiling (`0` = Wasmtime default;
    /// `u32::MAX` = full free span above old space for epoch-bump serving).
    pub gc_nursery_bytes: u32,
    /// Bitmask of `GC_OPT_*` tuning flags.
    pub gc_opt_flags: u32,
    pub _reserved: [u8; 4096 - 456],
}

const _: () = assert!(core::mem::size_of::<ControlPage>() == 4096);

pub const CONSOLE_BUF_CAP: usize = 4096 - 128;

/// Cache-line-aligned guest->host half of the `0-VMEXIT` SPSC request ring,
/// embedded in the Guest-RW [`OutputPage`] (Slot 3). The host->guest half is
/// `ControlPage::{request_id, ingress_len}` + `SLOT2_INGRESS_GPA` in Slot 2,
/// which stays `KVM_MEM_READONLY` to the guest, so a malicious guest can
/// never corrupt host-owned ring state.
#[repr(C, align(64))]
#[derive(Copy, Clone, Default)]
pub struct SpscMailbox {
    /// `ControlPage::request_id` of the last request whose complete response
    /// is in `OutputPage::console` (Release-stored after the bytes).
    pub resp_seq: u32,
    /// Byte length of that response in `OutputPage::console`.
    pub resp_len: u32,
    /// Requests picked up inside the spin window (served with 0 VMEXITs).
    pub spin_hits: u32,
    /// Spin windows that expired and parked with `HC_HTTP_RESPONSE`.
    pub parks: u32,
    /// Zero-exit guest GC telemetry published after every turn.
    pub gc_nursery_used: u32,
    pub gc_nursery_capacity: u32,
    pub gc_old_used: u32,
    pub gc_capacity: u32,
    pub gc_minor_collections: u32,
    pub gc_full_collections: u32,
    pub _pad: [u32; 6],
}

const _: () = assert!(core::mem::size_of::<SpscMailbox>() == 64);

/// Guest-writable status, result, telemetry, and batched console buffer at [`OUTPUT_PAGE_GPA`].
#[repr(C, align(4096))]
pub struct OutputPage {
    pub magic: u64,
    pub status: u32,
    pub console_len: u32,
    /// Return value bits (`f64::to_bits()` or `i32 as i64 as u64`).
    pub result_bits: u64,
    /// Peak monotonic physical high-watermark offset allocated above `heap_start_gpa`.
    pub heap_hwm_bytes: u64,
    /// Guest `RDTSC` delta measured around `Engine::new` + `deserialize_raw`.
    pub deserialize_cycles: u64,
    /// Guest `RDTSC` delta measured around `Instance::new` / `Linker::instantiate`.
    pub instantiate_cycles: u64,
    /// Guest `RDTSC` delta measured around the exported Wasm call(s).
    pub call_cycles: u64,
    /// Number of Ring-0 hardware exceptions forwarded to Wasmtime's trap handler.
    pub trap_count: u32,
    /// Number of 4 KiB pages lazily demand-committed via `#PF`.
    pub demand_commits: u32,
    pub console: [u8; CONSOLE_BUF_CAP],
    /// Guest->host `0-VMEXIT` SPSC mailbox (last cache line of the page).
    pub spsc: SpscMailbox,
}

const _: () = assert!(core::mem::size_of::<OutputPage>() == 4096);
const _: () = assert!(core::mem::offset_of!(OutputPage, spsc) == 4096 - 64);
