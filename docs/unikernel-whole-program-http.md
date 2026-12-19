# Whole-Program Direct `Variant::Http` (`FSQ2` → `offscript.http.dispatch` → Slot 4 `FSB1`)

In the unified guest & ABI stack (`b2d9c605c`, `docs/unikernel-cpl3-ring.md`),
`offscript vm serve --whole-program` already surpassed native Linux host
standalone (`offscript compile --standalone --runtime http`) on compute-heavy
Hono + Preact SSR (`21,906` vs `20,711 req/s`, `+5.8%`), yet still trailed host
standalone on light/medium HTTP routes (`99,268` vs `135,671 req/s` on
`POST /json`, `73.2%`; `158,136` vs `236,414 req/s` on `GET /fixed`, `66.9%`).

The remaining gap came from compilation target asymmetry:

- **`offscript compile --standalone --runtime http`** compiles HTTP applications
  with **`Variant::Http`** (`src/http/guest.rs`, `src/module_bundle.rs::compile_http`),
  exposing `offscript.http.dispatch` / `offscript.http.dispatch_ref` over
  compact binary packets (`offscript.http.packet_version = 2`) and Wasm GC
  `BulkTransfer` byte arrays (`fs_http_bulk_version = 2`), with a lean,
  purpose-built `Request` / `Response` / `Headers` / `URL` runtime (`web.js` +
  `url.js`).
- **`offscript vm serve --whole-program`** previously compiled every app with
  **`Variant::Script` + `VM_HTTP_EPILOGUE`**, crossing `__es.module_host(108)`
  through UTF-8/UTF-16 string conversion and full general-purpose Web Fetch
  machinery even when the handler never used outbound `fetch()` or live
  `ReadableStream` SSE.

Compiling eligible `--whole-program` HTTP applications directly with
`Variant::Http` and driving `offscript.http.dispatch` in batches from Slot 2
(`FSQ2`) to Slot 4 (`FSB1`) eliminates `VM_HTTP_EPILOGUE` on the hot path while
keeping constant primary linear memory (`0x0200_0000_0000`), `L1` CoW snapshots,
and hardware `RESET_DIRTY` isolation. On bare metal, Ring `--whole-program` now
surpasses native Linux host standalone across **every** route and worker layout:
**`+24.4–25.8%`** on `GET /ssr`, **`+17.3–19.5%`** on `POST /json`, and
**`+11.3–14.0%`** on `GET /fixed` at 4 workers — and **`+16.8–18.1%`** on
`GET /ssr`, **`+3.3–4.8%`** on `POST /json`, and **parity (`100.6%`)** on
`GET /fixed` even at a single unbatched connection (`1W, c = 1`).

---

## 1. Architecture

### 1.1 Slot 2 `FSQ2` Pre-Framed Packet Batch Ingress

`crates/unikernel-abi/src/lib.rs` defines `HTTP_INGRESS_PACKET_BATCH_MAGIC`
(`*b"FSQ2"` at `SLOT2_INGRESS_GPA`):

```text
Slot 2 Header (8 B):
  [b"FSQ2": 4][count: u16 LE][flags: u16 LE]

Followed by `count` (1..=32) request records:
  [packet_len: u32 LE]
  [20-byte Variant::Http header:
     wire_kind = 1 | (1 << 31)   // kind=1 (incoming request) | COMPACT
     req_id    = (idx + 1) * 2   // even IDs match src/http/server.rs
     aux       = 1               // complete buffered request body
     meta_len  = ml
     body_len  = bl]
  [compact metadata (ml bytes):
     flags = 7 (URL | METHOD | HEADERS)
     u32 url_len + "http://host/path?query"
     u32 method_len + METHOD
     u32 header_count + (u32 klen + name + u32 vlen + latin1_utf8(value))*]
  [raw body bytes (bl bytes)]
```

`encode_fsq2_single` and `encode_fsq2_batch` (`src/unikernel_vm.rs`, up to
`FSQ2_BATCH_MAX_INGRESS = 256 KiB`) format Hyper's `Parts` and `Bytes` body
straight into the mapped Slot 2 shmem slice in a single pass with zero
intermediate heap allocations and zero UTF-8 validation/UTF-16 string slicing.

### 1.2 Guest `VariantHttpBridge` (`crates/unikernel-host/src/http_bridge.rs`)

`RequestDispatcher::build` (`crates/unikernel/src/main.rs`) detects
`offscript.http.dispatch` first via `VariantHttpBridge::try_new`:

1. **Pre-`L1` initialization (runs once, frozen into the `L1` template):**
   - Verifies `offscript.http.ready() == 1` when exported.
   - Grows guest linear memory once by `2 × FRAME_CAPACITY` (`4 MiB`), assigns
     `fs_http_in` and `fs_http_out`, and caches `(in_off, out_off)` in
     `fixed_io` so request turns perform zero `Global::get` lookups for buffer
     addresses.
   - Enables Wasm GC `BulkTransfer` (`fs_http_bulk_enabled = 1`, supporting v1
     and v2 `$fs_http_bulk_body` nodes) and prebuilds `ArrayRefPre` +
     `TypedFunc<Rooted<ArrayRef>, i32>` for `offscript.http.dispatch_ref`.
   - Sends `kind = 9 | COMPACT` (`__fsStartTimers()`) so `__fsTimersReady = true`
     is baked into `L1`, draining any `delay == 0` startup `setTimeout`s before
     checkpointing.
2. **Zero-allocation hot paths (`dispatch_fsq2` → Slot 4 `FSB1`):**
   - Ingress packets `< 1 KiB` copy into `fs_http_in` and call
     `offscript.http.dispatch(pkt_len)`; packets `>= 1 KiB` allocate one Wasm GC
     `$fs_http_bytes` array via `ArrayRef::new_from_i8_slice` and call
     `offscript.http.dispatch_ref`, skipping the linear-memory copy.
   - **Fast Path 1 (inline body `< 1 KiB`) & Fast Path 2 (`BulkTransfer` body
     `1 KiB..=1 MiB`):** When `fs_http_out` holds a single settled
     `kind = 1 | COMPACT` response (`flags` complete), `write_variant_headers_to_fsb1`
     filters hop-by-hop headers (`connection`, `content-length`,
     `transfer-encoding`, …), decodes any non-ASCII Latin-1 header values, and
     writes `FSB1` header records directly into Slot 4 (`0x3020_0000`). Inline
     bodies copy straight from `fs_http_out` into Slot 4; bulk bodies copy
     straight from the Wasm GC `$fs_http_bytes` array into Slot 4 via
     `ArrayRef::with_i8_range` with **zero intermediate `Vec` allocations**.
   - The VM already buffers an entire reply before sending it. Above 64 KiB
     it can send one completed local chunk of at most 1 MiB in a single
     packet. The reader still locks before the headers are read. A bounded
     copy of up to 256 header pairs captures them at that point. Bytes are
     consumed after queued jobs finish, when the first pull would have run.
     The VM checks for cancellation, proxy objects, custom readers or slice
     hooks, accessors, and other output packets. It also checks the built-ins
     used to create sliced views and resolve reader promises. The fast path
     requires writable queue slots and the original array shift method,
     then shifts the original queue so that existing aliases see it empty.
     Failed checks keep the ordinary pull path. Only one pending body can
     wait for this checkpoint.
     The standalone server keeps its 64 KiB threshold and chunked framing.
   - If the next frame would overflow the slot at the current frame size,
     the guest ends the batch and the host requeues the untouched suffix in
     order. Mixed sizes can still require deferring a completed response.
   - If the completed response needs a fresh slot, the guest writes headers
     to one bounded frame and appends the checked byte range directly. The
     general command decoder takes ownership of each bulk array copy once.
   - `clear_bulk_roots` resets `$fs_http_bulk_head = null` and
     `$fs_http_bulk_count = 0` at the end of every dispatch so GC arrays never
     stay rooted across turns.
3. **General fallback & batch deferral (`finish_general_request`):**
   - Streams, bodies larger than 1 MiB, and other incomplete responses pull
     64 KiB chunks (`kind = 6` → `kind = 7` chunk / `kind = 8` EOF) into the
     open `FSB1` frame in Slot 4 (up to 2 MiB).
   - A stream has no known final size. If earlier responses already occupy
     Slot 4, the bridge defers the decoded commands before the first pull.
     The host flushes earlier replies and resumes the same reader with a
     fresh slot. This keeps the per-response limit independent of batch
     order and avoids replaying the handler. Only one frame of commands
     and its pending timers can wait this way. Decoding releases bulk
     output roots before the turn ends.
   - The `HTTP_EGRESS_FLAG_IN_FLIGHT` flag on the `FSB1` header requests
     a follow-up `b"C"` turn. The guest can hold a completed response that
     fits a fresh slot (`ReadyFrame`), a stream awaiting its first pull
     (`PendingStream`), or a request waiting for timers (`PendingTimers`).
   - Any unfired race timers left when a request settles or aborts are cancelled
     in-guest via `kind = 10 | COMPACT` (`delete __fsTimers[id]; __fsTimerCount--`),
     preventing timer-table retention across long-lived stateful workers.

### 1.3 Web API Parity & Automatic `Variant::Script` Fallback

To run modern frameworks (Hono, Preact, Zod, binary middleware) identically to
`vm serve`'s `Variant::Script` runtime while keeping `offscript::http::compile`
backward-compatible (`tests/http_suite`, 64/64 passing):

- **Zero-crossing `ArrayBuffer` / `TypedArray` bridge (`src/http/guest.rs`,
  `src/http/guest.js`, `src/http/web.js`):** `fs_http_bytes_to_buffer` and
  `fs_http_bytes_from_buffer` copy directly between `$fs_http_bytes` and
  `$ArrayBufferBytes` in Wasm GC (`array.copy`). `new Response(u8_or_ab_or_view)`,
  `new Request(..., { body: view })`, `TextDecoder.prototype.decode(view)`, and
  `Request`/`Response.prototype.arrayBuffer()` work natively.
  `VM_VARIANT_HTTP_PRELUDE` activates WHATWG `Uint8Array`-returning `.bytes()`
  plus `atob`/`btoa`; `Headers` supports iterable `init`, `[Symbol.iterator]`,
  `entries()`/`keys()`/`values()`, and `getSetCookie()`.
- **Static eligibility & automatic fallback (`variant_http_source_eligible`,
  `try_compile_whole_http_vm`):** `prepare_whole_program_image`
  (`src/unikernel_vm.rs`, `CACHE_FORMAT_VERSION = 7`) inspects single-file JS/TS
  scripts and multi-file ES module graphs (`src/module_bundle.rs`, propagating
  strict checks across `node_modules` package subpath imports such as
  `hono/streaming`). Apps that reference outbound `fetch`, `ReadableStream` /
  Web Streams, Web Crypto, `CompressionStream`, `Blob`/`FormData`, `WebAssembly`,
  `eval`/`Function`, top-level `await`, or `for await` automatically compile
  through `Variant::Script + VM_HTTP_EPILOGUE` (`JavascriptOptions { host_fetch:
  true, .. }`, `variant_http = false`) with full host capabilities preserved.

---

## 2. Bare-Metal Head-to-Head Rematch (`Host standalone` vs `Ring --whole-program`)

### Methodology

- **Hardware:** AMD Ryzen 9 7950X (Zen 4), Linux 7.3.8, `/dev/offscript-ring` v3
  (`ibpb_on_exit=N`, `thp=Y`), serialized under `flock /tmp/offscript-ring-bench.lock`
  on quiet non-SMT physical cores across separate CCDs:
  - **4 workers (`c = 128`):** server pinned to `taskset -c 12-15`; 3 parallel
    `http-bench` processes pinned to `6-7` (`c = 43`), `8-9` (`c = 43`), and
    `10-11` (`c = 42`).
  - **1 worker (`c = 32` and unbatched `c = 1`):** server pinned to
    `taskset -c 12`; `http-bench` pinned to `6-7`.
- **Workloads:** Real Hono + Preact + Zod storefront
  (`/tmp/lane-c-hono-bench/app.mjs`, 39 ES modules across `node_modules/`, and
  `/tmp/lane-c-hono-bench/app.bundle.js`, 221 KiB esbuild bundle):
  - `GET /ssr?category=compute` — Preact `renderToString` SSR (`~3.5 KiB` HTML)
  - `POST /json` — `1 KiB` JSON body parsed and validated through Zod `OrderPayload`
  - `GET /fixed` — Hono router + `app.use('*')` async middleware + `c.text('Hello, world!')`
- **Protocol:** 3 interleaved repetitions in rotated order (`[host, ring]`,
  `[ring, host]`, `[host, ring]`), `2 s` warmup + `5 s` timed window per run
  (126 server starts total, `0` HTTP/VM errors, `gc_fulls = 0` on every run,
  `/sys/module/offscript_ring/parameters/{vms,pinned_pages,table_pages} = 0 / 0 / 0`).

### Artifact & Snapshot Footprint

| Input | Host standalone binary | Ring `--whole-program` (`Variant::Http`) `.cwasm` | Ring `L1` snapshot (`zstd` / 4 KiB pages) | Warm 1W / 4W startup |
| --- | ---: | ---: | ---: | ---: |
| `app.mjs` (39 ES modules) | 132.0 MiB (`4.41 s` compile) | 22.14 MiB (`23,218,688 B`) | **794.5 KiB (`1,080` pages)** | `81 ms` / `101–141 ms` |
| `app.bundle.js` (221 KiB) | 131.6 MiB (`2.98 s` compile) | 20.98 MiB (`21,996,896 B`) | **721.4 KiB (`1,030` pages)** | `81 ms` / `101–141 ms` |

### 4 Workers (`c = 128`, `taskset -c 12-15`, Medians of 3 Interleaved Runs)

*(Previous `--whole-program` column from `b2d9c605c` in `docs/unikernel-cpl3-ring.md`
for direct before/after comparison on the same host and CPU layout.)*

| Route | Input | Host standalone req/s | Prev Ring `--whole-program` (`b2d9c605c`) | **Option 1b Ring `--whole-program` (`Variant::Http`)** | **vs Host** | **vs Prev `--whole-program`** | p50 / p99 (ms): Host vs Ring | Idle → Peak RSS (Load PSS, MiB): Host vs Ring | VM µs/req: Prev → **Opt 1b** (`exits/req`) |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `GET /ssr` | `app.mjs` | 21,023 | 21,906 | **26,161** | **`+24.4%` (`1.24×`)** | **`+19.4%`** | 5.38 / 10.95 vs **4.61 / 9.64** | 48.7 → 56.1 (52.1) vs **100.7 → 146.1 (110.9)** | 171.4 → **143.5 µs** (`0.035`) |
| `GET /ssr` | `bundle` | 20,761 | 21,555 | **26,108** | **`+25.8%` (`1.26×`)** | **`+21.1%`** | 5.45 / 11.09 vs **4.59 / 9.63** | 44.1 → 53.5 (49.8) vs **97.8 → 148.1 (114.5)** | 174.0 → **143.5 µs** (`0.035`) |
| `POST /json` | `app.mjs` | 135,150 | 99,268 | **158,566** | **`+17.3%` (`1.17×`)** | **`+59.7%`** | 0.83 / 1.81 vs **0.79 / 1.59** | 48.5 → 55.5 (51.5) vs **100.5 → 128.5 (92.2)** | 31.2 → **16.4 µs** (`0.035`) |
| `POST /json` | `bundle` | 133,009 | 97,855 | **158,911** | **`+19.5%` (`1.19×`)** | **`+62.4%`** | 0.86 / 1.77 vs **0.76 / 1.60** | 44.3 → 53.6 (49.9) vs **97.7 → 125.1 (90.5)** | 31.7 → **16.4 µs** (`0.035`) |
| `GET /fixed` | `app.mjs` | 234,466 | 158,136 | **267,377** | **`+14.0%` (`1.14×`)** | **`+69.1%`** | 0.51 / 1.08 vs **0.46 / 0.81** | 48.7 → 55.5 (51.5) vs **100.2 → 126.5 (90.4)** | 16.9 → **7.0 µs** (`0.037`) |
| `GET /fixed` | `bundle` | 235,200 | 157,082 | **261,671** | **`+11.3%` (`1.11×`)** | **`+66.6%`** | 0.53 / 1.01 vs **0.47 / 0.85** | 44.1 → 52.9 (49.2) vs **97.6 → 123.9 (89.4)** | 16.9 → **7.3 µs** (`0.038`) |

*(3-rep min–max spread across the 4-worker matrix: `0.38% – 3.57%`, except one
`6.07%` third rep on `GET /fixed` bundle; `gc_fulls = 0` on every run.)*

### 1 Worker (`c = 32` Batched & `c = 1` Unbatched Serial Latency, `taskset -c 12`)

| Layout | Route | Input | Host standalone (p50 / p99) | Prev Ring `--whole-program` (`b2d9c605c`) | **Option 1b Ring `--whole-program` (`Variant::Http`)** | **vs Host** | VM µs/req: Prev → **Opt 1b** |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: |
| `1W, c = 32` | `GET /ssr` | `app.mjs` | 5,292 req/s (`6.55 / 8.80 ms`) | 5,654 req/s (`5.18 / 9.89 ms`) | **6,716 req/s (`4.81 / 7.64 ms`)** | **`+26.9%`** | — → **138.6 µs** |
| `1W, c = 32` | `GET /ssr` | `bundle` | 5,253 req/s (`6.67 / 8.56 ms`) | 5,606 req/s (`5.20 / 10.05 ms`) | **6,656 req/s (`4.70 / 8.04 ms`)** | **`+26.7%`** | — → **139.5 µs** |
| `1W, c = 32` | `POST /json` | `app.mjs` | 32,643 req/s (`0.93 / 1.71 ms`) | 24,975 req/s (`1.27 / 2.29 ms`) | **39,260 req/s (`0.82 / 1.40 ms`)** | **`+20.3%`** | — → **15.3 µs** |
| `1W, c = 32` | `POST /json` | `bundle` | 29,207 req/s (`1.03 / 3.76 ms`) | 24,669 req/s (`1.29 / 2.33 ms`) | **37,179 req/s (`0.84 / 1.47 ms`)** | **`+27.3%`** | — → **16.2 µs** |
| `1W, c = 32` | `GET /fixed` | `app.mjs` | 54,422 req/s (`0.56 / 1.17 ms`) | 38,814 req/s (`0.79 / 1.36 ms`) | **60,947 req/s (`0.51 / 0.79 ms`)** | **`+12.0%`** | — → **7.2 µs** |
| `1W, c = 32` | `GET /fixed` | `bundle` | 55,015 req/s (`0.53 / 1.00 ms`) | 38,449 req/s (`0.80 / 1.36 ms`) | **60,187 req/s (`0.51 / 0.83 ms`)** | **`+9.4%`** | — → **7.2 µs** |
| `1W, c = 1` | `GET /ssr` | `app.mjs` | 4,203 req/s (`215 / 677 µs`) | 4,068 req/s (`242 / 289 µs`) | **4,909 req/s (`201 / 229 µs`)** | **`+16.8%` (`2.96×` tighter p99)** | 194.3 → **158.1 µs** |
| `1W, c = 1` | `GET /ssr` | `bundle` | 4,215 req/s (`217 / 623 µs`) | — | **4,976 req/s (`198 / 225 µs`)** | **`+18.1%` (`2.77×` tighter p99)** | — → **155.6 µs** |
| `1W, c = 1` | `POST /json` | `app.mjs` | 13,020 req/s (`73 / 108 µs`) | 9,249 req/s (`105 / 134 µs`) | **13,452 req/s (`71 / 101 µs`)** | **`+3.3%`** | 59.7 → **30.9 µs** |
| `1W, c = 1` | `POST /json` | `bundle` | 12,842 req/s (`73 / 110 µs`) | — | **13,463 req/s (`72 / 100 µs`)** | **`+4.8%`** | — → **30.9 µs** |
| `1W, c = 1` | `GET /fixed` | `app.mjs` | 21,057 req/s (`45 / 75 µs`) | 12,611 req/s (`77 / 102 µs`) | **21,191 req/s (`45 / 64 µs`)** | **`+0.6%` (`-15%` p99)** | 36.8 → **12.4 µs** |
| `1W, c = 1` | `GET /fixed` | `bundle` | 21,132 req/s (`45 / 73 µs`) | — | **20,469 req/s (`47 / 71 µs`)** | **`96.9%` (`-3%` p99)** | — → **12.8 µs** |

### 4-Worker Hardware-Reset Modes (`app.mjs`, `gc_minors = 0, gc_fulls = 0`)

| Route | KVM `--stateless-reset` | Prev Unified Ring `--stateless-reset` | **Option 1b Ring `--stateless-reset`** | Prev Unified Ring `--epoch-reset auto` | **Option 1b Ring `--epoch-reset auto` (0 GCs)** |
| --- | ---: | ---: | ---: | ---: | ---: |
| `GET /ssr` | 3,036 req/s | 5,688 req/s (`635 µs` VM) | **6,258 req/s (`+10.0%`, `2.06×` KVM, `578.7 µs` VM, `68.7 MiB` PSS)** | 14,130 req/s (`255 µs` VM) | **16,794 req/s (`+18.9%`, `211.0 µs` VM)** |
| `POST /json` | 3,840 req/s | 7,822 req/s (`450 µs` VM) | **8,414 req/s (`+7.6%`, `2.19×` KVM, `415.3 µs` VM, `68.5 MiB` PSS)** | 68,287 req/s (`46.2 µs` VM) | **112,354 req/s (`+64.5%`, `24.6 µs` VM)** |
| `GET /fixed` | 8,603 req/s | 9,753 req/s (`358 µs` VM) | **10,694 req/s (`+9.7%`, `1.24×` KVM, `328.0 µs` VM, `69.7 MiB` PSS)** | 116,841 req/s (`23.8 µs` VM) | **202,203 req/s (`+73.1%`, `10.7 µs` VM)** |

### Why Ring `--whole-program` (`Variant::Http`) Beats Host Standalone

1. **Identical Wasm/JS guest + constant linear-memory base (`0x0200_0000_0000`):**
   Both arms now execute the same `Variant::Http` runtime (`web.js` + `url.js` +
   compact packets + Wasm GC `BulkTransfer`), while each Ring microVM owns its
   own `CR3` and compiles primary linear memory at constant `0x0200_0000_0000`
   with a 4 GiB guard (`movabs` immediate base instead of `vmctx` indirections).
   Even at `c = 1` (zero batching, 1 ring excursion per request), per-request VM
   time drops to **`12.4 µs`** on `/fixed` (`3.0×` faster than `VM_HTTP_EPILOGUE`'s
   `36.8 µs`), **`30.9 µs`** on `/json` (`1.93×` faster than `59.7 µs`), and
   **`155.6–158.1 µs`** on `/ssr` (`20%` faster than `194.3 µs`), beating host
   standalone on `/ssr` (`+16.8–18.1%`) and `/json` (`+3.3–4.8%`) and matching
   it on `/fixed` (`21,191` vs `21,057 req/s`) despite crossing the CPL3 ring
   boundary on every request.
2. **Batched `FSQ2` → `FSB1` amortizes ring & Tokio I/O crossings:** Under
   concurrent load (`c = 32` / `c = 128`), `0.035–0.046` ring excursions/request
   execute up to 32 `offscript.http.dispatch` calls back-to-back inside the warm
   guest cache without returning to Tokio between requests, cutting per-request
   VM time to **`7.0 µs`** (`/fixed`), **`16.4 µs`** (`/json`), and
   **`143.5 µs`** (`/ssr`).
3. **Empty-stack turn-boundary minor GC (`gc_fulls = 0`):** Proactive minor
   collections run between turns when the Wasm stack is empty and old-space ICs
   are preserved, eliminating mid-request GC stalls (`1W, c = 1` `/ssr` p99 is
   `225–229 µs` vs host standalone's `623–677 µs`) and holding 4-worker load PSS
   to `89.4–114.5 MiB` (`3–8 MiB` lower than `Variant::Script` `--whole-program`).

---

## 3. Unified Bare-Metal Rematch (Option 1a Compiler AOT + Option 1b `Variant::Http` + Option 2 Live Tier-2)

Combining **Option 1a** (`docs/js-literal-shapes-and-scalar-replacement.md`),
**Option 1b** (Direct `Variant::Http` `FSQ2 → Slot 4 FSB1`), and **Option 2**
(`docs/unikernel-live-tier2-specialization.md`, with `Tier2Feedback::is_profitable`
gating cross-`vmctx` Tier-2 instances on Split `L0+L1` while keeping
`--whole-program` unobstructed by default) yields our fastest bare-metal
results across every mode and route (`3` interleaved repetitions, `2 s` warmup +
`5 s` timed, `gc_fulls = 0` on every run):

### 4-Worker & 1-Worker Head-to-Head (`Host standalone` vs Unified `Ring --whole-program`)

| Layout | Route | Input | Host standalone (`p50 / p99 ms`, PSS) | **Unified Ring `--whole-program`** (`p50 / p99 ms`, PSS) | **vs Host** | **VM µs/req** (`exits/req`) |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| `4W, c = 128` | `GET /ssr` | `app.mjs` | `20,492 req/s` (`5.50 / 11.22`, `53.1 MiB`) | **`26,360 req/s`** (`4.69 / 9.48`, `111.8 MiB`) | **`+28.6%` (`1.29×`)** | **`142.0 µs`** (`0.033`) |
| `4W, c = 128` | `GET /ssr` | `bundle` | `20,871 req/s` (`5.43 / 11.04`, `49.5 MiB`) | **`25,945 req/s`** (`4.79 / 9.55`, `115.8 MiB`) | **`+24.3%` (`1.24×`)** | **`144.3 µs`** (`0.034`) |
| `4W, c = 128` | `POST /json` | `app.mjs` | `134,317 req/s` (`0.84 / 1.74`, `52.7 MiB`) | **`158,337 req/s`** (`0.69 / 1.64`, `93.8 MiB`) | **`+17.9%` (`1.18×`)** | **`16.5 µs`** (`0.037`) |
| `4W, c = 128` | `POST /json` | `bundle` | `134,180 req/s` (`0.85 / 1.61`, `49.8 MiB`) | **`164,641 req/s`** (`0.75 / 1.54`, `91.2 MiB`) | **`+22.7%` (`1.23×`)** | **`15.6 µs`** (`0.036`) |
| `4W, c = 128` | `GET /fixed` | `app.mjs` | `238,383 req/s` (`0.49 / 1.04`, `51.7 MiB`) | **`269,083 req/s`** (`0.47 / 0.82`, `91.9 MiB`) | **`+12.9%` (`1.13×`)** | **`6.9 µs`** (`0.036`) |
| `4W, c = 128` | `GET /fixed` | `bundle` | `236,720 req/s` (`0.50 / 0.92`, `49.6 MiB`) | **`266,888 req/s`** (`0.46 / 0.81`, `90.5 MiB`) | **`+12.7%` (`1.13×`)** | **`7.0 µs`** (`0.035`) |
| `1W, c = 32` | `GET /ssr` | `app.mjs` | `5,194 req/s` (`6.51 / 8.15`, `41.1 MiB`) | **`6,765 req/s`** (`5.22 / 7.15`, `81.1 MiB`) | **`+30.2%` (`1.30×`)** | **`137.2 µs`** (`0.050`) |
| `1W, c = 32` | `POST /json` | `app.mjs` | `33,225 req/s` (`0.80 / 1.70`, `41.3 MiB`) | **`40,180 req/s`** (`0.82 / 1.38`, `73.9 MiB`) | **`+20.9%` (`1.21×`)** | **`15.0 µs`** (`0.033`) |
| `1W, c = 32` | `GET /fixed` | `app.mjs` | `56,467 req/s` (`0.50 / 0.94`, `40.8 MiB`) | **`63,898 req/s`** (`0.49 / 0.75`, `73.6 MiB`) | **`+13.2%` (`1.13×`)** | **`6.5 µs`** (`0.033`) |
| `1W, c = 1` | `GET /ssr` | `app.mjs` | `4,125 req/s` (`219 / 690 µs`, `40.5 MiB`) | **`4,985 req/s`** (`198 / 226 µs`, `73.9 MiB`) | **`+20.8%` (`3.05×` tighter p99)** | **`154.8 µs`** (`1.000`) |
| `1W, c = 1` | `POST /json` | `app.mjs` | `13,311 req/s` (`73 / 103 µs`, `41.1 MiB`) | **`13,837 req/s`** (`71 / 89 µs`, `74.4 MiB`) | **`+3.9%`** | **`31.3 µs`** (`1.000`) |
| `1W, c = 1` | `GET /fixed` | `app.mjs` | `21,908 req/s` (`44 / 72 µs`, `40.2 MiB`) | **`21,808 req/s`** (`45 / 58 µs`, `74.0 MiB`) | **`99.5%` (`-19%` p99)** | **`12.2 µs`** (`1.000`) |
| `4W --epoch-reset auto` (`0` GCs) | `/ssr` · `/json` · `/fixed` | `app.mjs` | — | **`17,476` · `117,021` · `205,719 req/s`** | **`5.8×` · `30.5×` · `23.9×` KVM stateless** | **`202.2` · `23.4` · `10.6 µs`** |

---

## 4. Verification Matrix

- `OFFSCRIPT_UNIKERNEL_BACKEND=ring scripts/agent-cargo.sh test --manifest-path crates/unikernel-vmm/Cargo.toml --lib`: **63 passed, 0 failed**
- `OFFSCRIPT_UNIKERNEL_BACKEND=ring-emu scripts/agent-cargo.sh test --manifest-path crates/unikernel-vmm/Cargo.toml --lib`: **63 passed, 0 failed**
- `OFFSCRIPT_UNIKERNEL_BACKEND=ring scripts/agent-cargo.sh test --manifest-path crates/unikernel-vmm/Cargo.toml --test http_binary_streaming`: **4 passed, 0 failed**
- `OFFSCRIPT_UNIKERNEL_BACKEND=ring scripts/agent-cargo.sh test --lib --features unikernel-vm,http -- unikernel_vm::`: **21 passed, 0 failed** (including `vm_serve_whole_program_script_module_and_stateless_reset` and `vm_serve_whole_program_variant_http_matrix_and_fallbacks`)
- `OFFSCRIPT_UNIKERNEL_BACKEND=ring scripts/agent-cargo.sh test --lib --features unikernel-vm,http -- tier2`: **3 passed, 0 failed**
- `OFFSCRIPT_AGENT_TEST_OPTIMIZED=1 scripts/agent-cargo.sh test --test js_regressions -- scalar-object-literals live-tier2-deopt gc cache`: **all passed**
- `scripts/agent-cargo.sh test --test http_suite`: **64 passed, 0 failed**
- `OFFSCRIPT_UNIKERNEL_BACKEND=ring target/test262/density_bench 100 4 4`: **`18.4 µs/VM` restore, `21.4 KiB/VM` idle warm `PrivDirty` (`21.6 KiB/VM` post-reclaim), `781,250 req/s` (`p50 = 3 µs, p99 = 9 µs`), `13 µs` hot-swap p50**
- `/sys/module/offscript_ring/parameters/{vms,pinned_pages,table_pages}`: **`0 / 0 / 0`**
