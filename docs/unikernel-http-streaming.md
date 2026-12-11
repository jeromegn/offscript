# Unikernel HTTP: binary bodies, live streaming, multi-tick async handlers

Track DW-2 extends the `offscript vm` request loop
([`docs/unikernel-http-bridge.md`](unikernel-http-bridge.md)) beyond settled
UTF-8 text responses:

- **Binary bodies both ways.** Request bodies keep their exact bytes, and a
  `Response` over a `Uint8Array`, `ArrayBuffer` or `Blob` returns them without
  truncation or UTF-8 mangling.
- **Live streaming.** A `ReadableStream` body, such as Server-Sent Events,
  sends its head as soon as the handler returns and each chunk as it is
  produced. Guest memory stays bounded however long the body is.
- **Multi-tick async handlers.** `serve(async req => ...)` may await outbound
  `fetch()`, timers and other jobs across any number of event-loop turns. A
  promise that can never settle produces a clear `500` instead of hanging.

The settled-text fast path is unchanged: one `module_host(100)` call, one
bulk string copy and one `HC_HTTP_RESPONSE` exit, or 0 exits on the SPSC ring.

## Wire formats

### Ingress

| Prefix | Layout | Used for |
| --- | --- | --- |
| `L` / `E` | `METHOD\tURL\nname\tvalue\n...\n` + UTF-8 body | text bodies (unchanged) |
| `B` | `b'B'` + `u32` `head_len` (LE) + `METHOD\tURL\nname\tvalue\n...\n` + raw body | any body that is not ASCII |

`vm serve` picks `B` whenever the request body is not ASCII. The guest bridge
builds the body as an `ArrayBuffer` with one `i8`-array copy and no per-byte
loop. It stashes it with op 102, then dispatches the head string with op 100.
Ingress is limited to the Slot 2 window (`SLOT2_INGRESS_MAX_LEN`,
1 MiB − 4 KiB). `vm serve` and `WarmVm::serve_request*` now enforce this same
limit; before, they accepted larger bodies that the guest could not hold.

### Egress

The `__es.module_host` protocol between the bridge and the epilogue:

| op | argument | result |
| --- | --- | --- |
| 102 | `ArrayBuffer` | stashes the body of the next `B` request |
| 100 | request string | egress text; `\0P` (pending); or `\0B` + head (a byte body follows) |
| 101 | — | polls a pending handler; same results as op 100 |
| 103 | — | next body chunk: `Uint8Array`, `\0P`, `\0E` (end) or `\0X` + error |
| 104 | — | abandons the in-flight request |

The epilogue decides between text and bytes from the response's
`content-type`:

- **Text:** `application/json`, `+json` and JavaScript types, and any type
  whose `charset` is UTF-8. These take the existing one-call `res.text()`
  path.
- **Bytes:** everything else, including missing types, octet streams,
  `text/event-stream` and NDJSON. These are read through
  `res.body.getReader()`.

The guest kernel then delivers bytes in one of two ways:

- **Inline:** a byte body of at most `CONSOLE_BUF_CAP` (3,968 B), including
  its head, goes out on the classic path as one `B`-framed console egress:
  `b'B'` + `u32 head_len` + `STATUS\nheaders` + raw body. That is still 1
  exit.
- **Chunked:** anything larger, or any body that has to wait, is staged in
  guest RAM and flushed as `HC_HTTP_STREAM_CHUNK` hypercalls. Each hypercall
  passes the GPA of an `HttpStreamChunkDesc` (`HEAD`/`BODY`/`EOF`/`ERROR`
  flags). The head and body pointers are identity-mapped Slot 3 heap
  addresses, so the host reads them in place.

Staging holds at most `HTTP_STREAM_STAGE_MAX` (128 KiB). When a read is
pending, the stage is flushed before the bridge waits, so each event leaves
as soon as it exists. Large *text* responses (> 3,968 B) on the classic path
also leave as one zero-copy `HEAD|BODY|EOF` chunk instead of many 4 KiB
console flushes.

### Host API

`WarmVm::serve_request_streaming(ingress, fetch, on_event)` reports a turn
as a series of `HttpStreamEvent`s:

- `Buffered(text)` for text egress;
- `Head { status, headers }`, then `Body(bytes)` per chunk, then `Eof` or
  `Error`.

`fetch` is an optional callback that serves the guest's outbound `fetch()`
yields (`HC_YIELD_ASYNC`) during the turn. `WarmVm::serve_request` wraps
this and folds the events back into the classic egress string. It converts
lossily once at the end, so a multibyte character split across console
flushes is no longer mangled. `StreamTurnReport` reports:

- exits;
- chunk hypercalls;
- fetches served;
- body bytes;
- the guest's physical high-watermark (`guest_heap_hwm_bytes`).

In `vm serve`, hyper sends a streamed reply as a `BoxBody` that drains a
bounded channel (8 chunks). The worker thread blocks on a slow client rather
than buffering the body. Guest `fetch()` calls go through `reqwest`, with a
30 s timeout and a 1 MiB response cap.

### SPSC ring handoff

The 0-exit SPSC ring only carries text without exits. On the ring, a byte
body that completes within the turn and is valid UTF-8 (at most one 128 KiB
stage) goes out as ordinary text egress, `STATUS\nheaders\n\nbody`. These
are the same bytes the classic path's `B` frame folds to, so ring replies
match classic replies.

A turn that needs an exit hands off. Exits are needed for a chunk
hypercall, a fetch yield, or non-UTF-8 bytes; timers spin in the guest and
need no exit. The handoff works like this:

1. The guest publishes the reply `\0H` on the ring and parks until the host
   clears `FLAG_SPSC_RING`.
2. The `vm serve` worker sees the marker, detaches the ring, and finishes the
   same turn with `WarmVm::continue_request_streaming`.
3. The worker re-arms the ring.

A producer may post its next request instead of detaching, for example a
plain `WarmVm::serve_spsc` caller. In that case the guest drops the
handed-off turn: op 104 abandons it, the outcome is
`DispatchOutcome::Dropped`, and the guest serves the new request. It never
spins waiting for a detach that will not come.

`spsc.rs` is unchanged, and so is the steady state for text handlers.

## Multi-tick async handlers

When the handler's promise, a `res.text()` or a stream read is still pending
after the microtask checkpoint, the epilogue returns `\0P`. The bridge then
loops:

1. `timers::step_async_event_loop`, which pumps fetch completions and
   sockets.
2. If nothing progressed and a guest timer is armed (the shared-host timer
   table behind `setTimeout`), sleep until the earliest deadline. The sleep
   uses `sleep_until_tsc`, with no exit.
3. Poll (op 101 or op 103). The poll's drain runs due timers and microtasks.

The turn is idle when nothing can progress, or when timer sleeps would
exceed `HTTP_TIMER_WAIT_BUDGET_NS` (30 s per turn). An idle turn gets one
final poll. If it is still pending, the bridge abandons it (op 104: drops
the turn state and cancels the body reader) and answers
`500 async response stalled: ...`. Before this track, any async work beyond
one checkpoint ended in "did not settle synchronously". Guest `setTimeout`
inside a handler stalled outright, because nothing ran the runtime's timer
table between turns.

## Measurements

All measurements were taken on one KVM host using the `test262` (optimized)
profile. The source is `crates/unikernel-vmm/tests/http_binary_streaming.rs`
unless noted. Times are `kvm_run` wall time per turn and best of N.

### Fast path (no regression)

| Case | Before | After |
| --- | --- | --- |
| Classic `Response.json` turn | 22 µs, 1 exit | 22–23 µs, 1 exit |
| SPSC `Response.json` burst, 2,000 calls | 0 exits, p50 7–8 µs | 0 exits, p50 7.3–7.6 µs, p99 14–20 µs |

### Per-stage cost of small bodies

Same 16 B bodies, fresh VM:

| Turn | Cost |
| --- | --- |
| `Response.json` | 23 µs |
| `new Response(Uint8Array(16))` | 23 µs (binary egress adds nothing) |
| `E` ingress + `await req.bytes()` | 26 µs |
| `B` ingress + `await req.bytes()` | 29 µs (`ArrayBuffer` stash: +3 µs) |
| `B` echo (`new Response(await req.bytes())`) | 29 µs |

### Binary echo throughput

Bytes in and out, best `kvm_run`:

| Body | Time | Exits | Throughput each way |
| ---: | ---: | ---: | ---: |
| 4 KiB | 55 µs | 2 | 71 MiB/s |
| 128 KiB | 138–151 µs | 3 | 0.83–0.9 GiB/s |
| 1000 KiB | 455–784 µs | 9 | 1.2–2.1 GiB/s |

The 4 KiB and larger echo rows were measured after the XOR rounds had grown
the VM's heap. That is why the 16 B echo shows 50 µs there, against 29 µs
in the per-stage table above.

The 128 KiB random-byte round trip with a per-byte JavaScript XOR transform
takes about 17.5 ms. That time is the JavaScript loop; the bridge costs
about 0.15 ms of it. The result is byte-exact, covering all 256 values and
invalid UTF-8 throughout.

### Streaming

A `ReadableStream` that generates bytes, with bounded guest memory:

| Body | Enqueue size | Time | Rate | Chunk exits | Guest HWM after turn |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 1 MiB | 64 KiB | 1.3 ms | 0.77 GiB/s | 9 | 4,812 KiB |
| 8 MiB | 64 KiB | 4.3 ms | 1.8 GiB/s | 65 | 4,828 KiB |
| 32 MiB | 64 KiB | 14.2–15.4 ms | 2.0–2.2 GiB/s | 257 | 4,828 KiB (flat) |
| 8 MiB | 512 KiB | 8.9–11 ms | 0.7–0.9 GiB/s | 65 | 13,036 KiB (see below) |

The largest chunk the host ever receives is 128 KiB, the stage size. Before
this change, a byte or stream body could not leave the guest at all: it was
truncated at 3,968 B of console, or failed as "did not settle".

### Liveness

- **SSE with an `await fetch()` per event:** the host sees the head before
  the first upstream fetch, and event *n* before the guest fetches event
  *n + 1*.
- **Timer-paced SSE**, 20 ms `setTimeout` between events: host timestamps
  are 0 (head), 0, 20, 40 and 60 ms.
- **`vm serve` over hyper and reqwest:** the head and the first event reach
  the client a full 40 ms timer period before the last one, under SPSC,
  classic and stateless-reset workers.

### Multi-tick async handlers

| Handler | Cost |
| --- | --- |
| Two sequential `await fetch()` to a loopback upstream | 0.44–0.58 ms warm (1.2–1.3 ms first), 3 exits |
| `await setTimeout(25)`, then `await setTimeout(5)` | 30.3 ms wall, 1 exit |
| Promise that never settles | `500 async response stalled` in about 0.2 ms; the VM keeps serving |

### Fixed costs

- **Guest kernel code:** the RX `LOAD` segment grows from `0x2d9d88` to
  `0x2dae38`, which is +4,272 B (+0.14%).
- **`L1` template:** the `$init` warm-up of the byte path (an `ArrayBuffer`
  request body, a `Uint8Array` response and its reader) adds 7 shared pages.
  `serve-json-url` goes from 448 to 455 pages, so the first binary or stream
  request after a restore does not pay first-use initialization.
- **`vm_http_bridge_and_spsc_ring_benchmark`:** within noise of the numbers
  in [`unikernel-http-bridge.md`](unikernel-http-bridge.md).
  - SPSC p50 is 2 / 5 / 7 / 7 µs (raw / method / url / async), against
    2 / 6 / 8 / 9 µs recorded.
  - Classic with a per-turn dirty log is 57 / 61 / 63 µs, against
    58 / 63–66 / 64–67 µs recorded.
- **`examples/loop.ts`:** dirties 532 KiB of Slot 3, within the 600 KiB
  budget.

## Remaining costs and follow-ups

- **Large `Uint8Array`s retain linear memory.** A touched `Uint8Array` of at
  least 256 KiB lives in the runtime's linear memory and is not reclaimed
  within a turn. A handler that only allocates 64 × 512 KiB arrays and never
  streams them grows the guest HWM from 5.5 to 46.6 MiB. Streams that
  enqueue such chunks inherit that growth (13 MiB HWM for 8 MiB in 512 KiB
  chunks). The bridge itself stays flat, as the 64 KiB rows show. Fixing
  this belongs to the runtime's large-buffer allocator, not the HTTP path.
- **Timer sleeps spin.** They use `sleep_until_tsc`, so a handler that
  awaits a long timer occupies its vCPU, and its pinned `vm serve` worker,
  for that long. A halting sleep with a host-side wakeup would free the core.
- **`vm serve` lacks host fetch.** It compiles handlers against the plain
  `script` runtime, which has no `host_fetch`. Outbound `fetch()` there still
  has no handler, even though the bridge and worker plumbing (yield, then
  `reqwest`, then stage) are wired. The integration tests use a
  `host_fetch` runtime.
- **Content-type heuristic.** A text body under a non-UTF-8 or unknown
  `content-type` goes through the byte path. It arrives byte-exact, but
  costs a reader turn rather than the one-call text path.
