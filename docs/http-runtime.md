# HTTP runtime dispatch

How `offscript serve`, `offscript compile --runtime http` executables and
`offscript-http` move a request through the host and the guest. The code is in
`src/http/{server,session,protocol}.rs` and the guest side in `src/http/web.js`.

## Startup and promotion

Run source directly with `offscript serve app.mjs`. The CLI prepares a shared
HTTP runtime and a small entry module. Release builds embed native copies
of both, compiled with epoch interruption enabled for request deadlines.
If no matching runtime artifact is available, Offscript can compile it
locally. Install your application's dependencies separately with your
package manager. See the [quickstart](../README.md#serve-http).

Classic scripts and eligible ES modules can start in the Tier 0 interpreter.
For module applications the loader resolves a closed graph, then prepares
bytecode and a description of each module's imports and exports. A fixed
entry in the shared runtime runs that bytecode. Small static graphs can
prepare independent units in parallel. Dynamic imports remain on demand.
Modules that need features such as writes to imported bindings keep the
native entry path. Typed JSON and text import graphs use the whole-program
path. TypeScript is checked first. Put `await` inside the request handler
or another async function. HTTP modules reject top-level `await`,
`for await...of` and async generators.

Each worker links and evaluates its own module records in JavaScript order.
Two URLs with identical source can share code and still have different
`import.meta.url` values, bindings and closures. Initialization runs once per
module record. The worker compares call counts after initialization and
after the first successful request dispatch to identify active modules.
It groups the functions these requests called, then adds eligible siblings
when a complete set fits. This lets the compiler optimize calls within a
module. Small classic scripts can promote together.

The worker samples at most 4,096 counters (16 KiB) across 256 modules and
releases the snapshot after the first successful dispatch. It can open up
to eight extra compilation jobs alongside functions that have already
reached their normal heat threshold. The worker can expand up to eight
modules with sibling functions, including those reached on later routes.
All speculative selections share a budget of 64 functions and 32 KiB of
source spans. Ordinary demand compilation continues after the budget runs
out, so the first request can be a health check.

A worker can join a matching in-flight compilation in the same engine.
On restart, background workers look up selected batches in the private
cache. Reuse requires matching source, capture layout, function IDs,
compiler settings and call feedback. Before installation, each worker
validates the cached names against its own store. A mismatch triggers
recompilation. Only code and link metadata are shared. Every new worker
initializes its own application state and observes its own traffic.

Compiler workers produce native code in the background. The serving worker
links completed batches into the live store at host callbacks or between
guest calls. Future calls use the new entries. Captured variables, pending responses and existing
objects stay in the same heap. No app initialization is replayed. A failed
speculative compile leaves the original function available. If linking
itself fails after changing a worker's store, that worker rejects further
requests. Restart the server to replace it.

- `offscript serve app.mjs --link runtime` requires the shared runtime.
- `offscript serve app.mjs --link whole` compiles one module up front, allowing
  direct calls and inlining across modules that live promotion cannot provide.
- `offscript serve app.wasm` and standalone executables still use their
  compiled application. The Rust `http::start` API retains its existing
  behavior. Use `http::prepared::TieredApplication::from_path` and
  `http::start_tiered` to opt into the CLI's source path from Rust.

To inspect a run locally, set `OFFSCRIPT_TIER_STATS=1` and send requests.
The `offscript-tier-http` line reports initial selection. Check
`offscript-tier-up-install` for completed installations. Tracing affects
timings, so leave it off when benchmarking.

## Workers

Each worker is an OS thread with a 16 MiB stack. It runs its own
`current_thread` Tokio runtime and `LocalSet`, and it owns its guest instance.

The acceptor distributes connections to workers in round-robin order.
The calling runtime also drives guest deadlines via the epoch ticker
and schedules guest timers.

Each connection is served by hyper on the worker that received it. No request
crosses threads.

Per-worker state lives in a cache-line-aligned `Shard`: counters, request
tables, memory metrics, timers and a lazily built outbound HTTP client. Global
state is limited to admission (`in_flight`, a compare-and-swap counter bounded
by `--max-requests`) and the stop flag. `/__offscript/metrics` and the memory
report sum the shards and keep the same JSON keys.

### Request failures

If a Wasm trap interrupts dispatch before a response begins, the client
gets a plain `500 Internal Server Error`. Each worker logs at most one
dispatch failure per second to stderr. Set `OFFSCRIPT_WASM_BACKTRACE=1` to
include engine details in those logs. Application exceptions and explicit
`Response` objects follow the handler's usual error and response paths.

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
