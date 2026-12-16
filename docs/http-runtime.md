# HTTP runtime dispatch

How `offscript serve`, `offscript compile --runtime http` executables and
`offscript-http` move a request through the host and the guest. The code is in
`src/http/{server,session,protocol}.rs` and the guest side in `src/http/web.js`.

## Workers

Each worker is an OS thread with an 8 MiB stack. It runs its own
`current_thread` Tokio runtime and `LocalSet`, and it owns its guest instance.

The caller's runtime runs:

- the acceptor, which hands accepted sockets to workers round robin, one
  connection at a time;
- the epoch ticker, which drives guest deadlines;
- the guest-timer task.

Each connection is served by hyper on the worker that received it. No request
crosses threads.

Per-worker state lives in a cache-line-aligned `Shard`: counters, request
tables, memory metrics, timers and a lazily built outbound HTTP client. Global
state is limited to admission (`in_flight`, a compare-and-swap counter bounded
by `--max-requests`) and the stop flag. `/__offscript/metrics` and the memory
report sum the shards and keep the same JSON keys.

## In-place fast path

A request whose body is already complete (no body, or a known length of at most
one chunk) becomes a `Job` on its worker's queue. One local task dispatches the
whole batch back to back. This keeps guest code hot in the instruction cache and
branch predictors; interleaving dispatches with hyper and syscalls measurably
lowered guest IPC.

- **Framing.** The request is framed directly from `hyper` parts. Latin-1 text
  uses an ASCII fast path, and no JSON value is built. The bytes are identical to
  the general framing (`direct_request_framing_matches_json_metadata_framing`).
- **Response.** If the guest answers with exactly one complete response packet
  (status, at most 256 valid headers, inline or single bulk body), it is decoded
  straight into a `HeaderMap` and sent without registering request state.
  Anything else (streams, fetches, timers, errors, delayed or partial responses)
  falls back to the general command state machine. The fast decoder rejects
  everything the general one would treat differently
  (`complete_response_fast_decoding_agrees_with_general_decoding`).
- **Streaming bodies.** These always use the general path.

`Session` skips work that a dispatch does not need:

- The Wasm call hook that counts host calls is installed only when metrics or
  memory diagnostics are enabled.
- The bulk-transfer globals are reset only when the guest left bulk bodies
  behind.

## Guest side (`web.js`)

- `Request#headers` and `Request#signal` are prototype accessors. Incoming
  requests build them on first access. A cancelled request whose signal was
  never read records the cancellation, and the signal is created already
  aborted.
- A handler that synchronously returns a `Response` (not a thenable) is sent
  after the microtasks queued during the handler have drained. Promise results
  use the original path.
- `bytes()`, `text()` and `json()` on a fully buffered, undisturbed body read
  the queued chunks directly. A single runtime-owned chunk is returned without a
  copy. Subclass or own-property overrides of these methods use the general
  reader.
- `Headers#set` and `Headers#delete` compact pairs in place.
  `new Response(string)` appends `content-type` directly when no headers were
  given.

## Tradeoffs

- **Pinned connections.** Connections stay on one worker. A long synchronous
  handler, a guest GC pause or the kernel preempting that worker thread delays
  every connection on that worker. Before, any idle worker picked up the next
  request. Under CPU contention on the server cores this shows up in p99.
- **Prototype accessors.** `Object.keys(request)` no longer lists `headers` and
  `signal`.
