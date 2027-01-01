# Serving HTTP

Start with [your first HTTP handler](https://offscript.run/docs/serve/).
This guide covers startup, workers and request failures.

## Choose an entry point

`offscript serve` accepts a Fetch handler or a Node HTTP server.
For a [production Node build](node-compat.md#framework-production-builds),
run the framework's usual output directly, for example
`offscript serve .output/server/index.mjs --workers 2` for Nuxt. Each
worker registers one HTTP listener during startup. Offscript owns the
socket and sets the worker's address from `--listen`.

Automatic Node detection gives the app read-only project files and a limited
environment. Use `--node` if the startup call is hidden or the app needs
host file and environment access. Use `--fetch` to require a Fetch handler.
All modes allow outbound requests. Only serve [trusted code](security.md).

## Serve over HTTPS

```sh
offscript serve server.ts --listen 127.0.0.1:8443 --tls-cert chain.pem --tls-key key.pem
```

Both options are required for HTTPS. Supply a PEM certificate chain with
the leaf first and a matching unencrypted PEM key. The CLI reads them once
at startup and shares the TLS configuration across workers. Restart to
rotate certificates. Standalone HTTP executables accept the same options.
The listener speaks HTTP/1.1 and does not request client certificates.

See [Node streaming and WebSocket upgrades](node-compat.md#streaming-and-upgrades)
for Node servers. The startup and streaming sections below describe Fetch handlers.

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
or another async function. Use `for await...of` inside an async
function to consume a stream or an async generator. HTTP modules reject
top-level `await` and top-level `for await...of`.

The [Nuxt example](../examples/nuxt/) builds a Fetch handler with its
client assets included. For apps built with a Node server entry point,
see [Node HTTP compatibility](node-compat.md#serve-an-existing-node-http-app).

For npm packages, HTTP builds select matching `exports` conditions in the
package's declared order. The active conditions include `worker`, `browser`
and `production`. Offscript resolves direct reads of `process.env.NODE_ENV`
in package code to `"production"`. Your own handler gets no global `process`.

Each worker links and evaluates its own module records in JavaScript order.
Two URLs with identical source can share code and still have different
`import.meta.url` values, bindings and closures. Initialization runs once per
module record. The worker compares call counts after initialization and
after the first successful request dispatch to identify active modules.
It groups the functions these requests called, then adds eligible siblings
when a complete set fits. This lets the compiler optimize calls within a
module. Small classic scripts can promote together.

A worker can join a matching in-flight compilation in the same engine.
On restart, background workers look up selected batches in the private
cache. Reuse requires matching source, capture layout, function IDs,
compiler settings and call feedback. Before installation, each worker
validates the cached names against its own store. A mismatch triggers
recompilation. Only code and link metadata are shared. Every new worker
initializes its own application state and observes its own traffic.

By default, tiered Fetch and Node servers also count which paths requests
take through compiled modules. With sustained traffic and a writable
private cache, a compiler worker can recompile hot modules to group
frequently executed instructions together. The server installs the new
code between turns without resetting application state. This extra pass
uses CPU and memory during warmup. Set `OFFSCRIPT_ADAPTIVE=0` to skip it
while keeping background promotion. See [adaptive tiering](adaptive-codegen.md).

Compiler workers produce native code in the background. The serving worker
links completed batches into the live store at host callbacks or between
guest calls. Future calls use the new entries. Captured variables, pending responses and existing
objects stay in the same heap. No app initialization is replayed. A failed
speculative compile leaves the original function available. If linking
itself fails after changing a worker's store, that worker rejects further
requests. Restart the server to replace it.

- `offscript serve app.mjs --link runtime` requires the shared runtime.
- `offscript serve app.mjs --link bundle` compiles a Node server's bounded static
  ESM and literal `import()` graph into one linked Wasm super-unit against the
  shared precompiled Node runtime, preserving real `file://` `import.meta.url`
  values and seamless runtime fallback (with background Tier-0 to Tier-2
  promotion) for `createRequire` CommonJS subgraphs and computed `import()`.
- `offscript serve app.mjs --link whole` compiles one module up front, allowing
  direct calls and inlining across modules that live promotion cannot provide.
- For `--link bundle` or `--link whole` Node servers, set
  `OFFSCRIPT_SERVER_TRAIN_PATHS="/,/api/greet?name=Robin"` (with optional
  `OFFSCRIPT_SERVER_TRAIN_ROUNDS`, default `32`, and
  `OFFSCRIPT_SERVER_TRAIN_HEADERS`) to run one short in-memory HTTP block-layout
  PGO pass before starting workers and cache the trained `.cwasm` in the private
  runtime cache for fast restarts.
- `offscript serve app.wasm` and standalone executables still use their
  compiled application. The Rust `http::start` API retains its existing
  behavior. Use `http::prepared::TieredApplication::from_path` and
  `http::start_tiered` to opt into the CLI's source path from Rust.

To inspect a run locally, set `OFFSCRIPT_TIER_STATS=1` and send requests.
The `offscript-tier-http` line reports initial selection. Check
`offscript-tier-up-install` for completed promotions and `offscript-tier-layout`
for later layout changes. Tracing affects timings, so leave it off when
benchmarking.

## Request bodies and streams

Use `await request.formData()` for multipart uploads and URL-encoded forms.
Uploaded files expose `File` and `Blob` methods. Like `json()`, these helpers
consume the body. For large inputs, process the stream as it arrives.

```js
export default {
  async fetch(request) {
    let size = 0
    for await (const chunk of request.body) size += chunk.byteLength
    return Response.json({ size })
  }
}
```

Direct reads deliver Offscript `ByteBuffer` chunks. Use `pipeThrough()`,
`pipeTo()` or `tee()` for Web Streams of `Uint8Array`. `TextEncoder.encode()`
also returns a `Uint8Array`. Use `bytes[i]` in place of the old `bytes.get(i)`.
Pass `request.signal` to a pipe to abort it when the client disconnects.

## Workers

Each worker runs its own copy of the application with a private heap.
The server assigns connections to workers in round-robin order. Requests
on the same connection stay on the same worker. A long synchronous handler
can delay every connection on that worker.

`--max-requests` limits in-flight requests across all workers.
See [worker settings](https://offscript.run/docs/workers/) and
[server metrics](https://offscript.run/docs/metrics/).

### Node worker memory

During startup, workers can reuse compiled modules while each worker runs
its own initialization. For multiple workers the process can keep up to
1,024 modules instead of 256 under the same 64 MiB budget for module data,
Wasm and deferred bodies. The startup references are released when startup
finishes, including on error. Compiled machine code, live instances and
worker heaps use additional memory. Without a usable disk cache, a worker
restarted after a timeout may need to recompile its modules.

Large Node apps can retain a substantial module graph in every worker.
With automatic heap sizing, a worker starts with less spare capacity and
allows more growth if full garbage collections repeatedly occur close
together. Each worker makes this decision independently. An explicit GC
utilization target takes precedence.

### CPU placement

On Linux, workers that do not fit on the CPUs of one last-level cache are
spread over the caches in proportion to the allowed CPUs of each, and stay on
theirs. Schedulers otherwise tend to gather the threads of one process around
one cache: with `taskset -c 6-9` on a CPU whose cores 0-7 and 8-15 have a cache
each, four busy workers can share CPUs 6 and 7 for seconds while 8 and 9 idle.
Compiler and I/O threads can still use every allowed CPU. Nothing is placed if
one cache has a CPU for every worker. `OFFSCRIPT_HTTP_AFFINITY=0` turns this
off, for example if other busy processes share some of the CPUs. If you change
the CPUs of a worker thread yourself, for example with `taskset -p`, Offscript
leaves them as you set them.

`OFFSCRIPT_HTTP_AFFINITY=1` instead pins each worker to one CPU of its own.
The number of allowed CPUs must equal `--workers`, so choose them explicitly.

```sh
OFFSCRIPT_HTTP_AFFINITY=1 taskset -c 0-3 offscript serve app.mjs --workers 4
```

Startup fails if the counts differ. Compiler and I/O threads can still use
every allowed CPU. Leave this off when other busy processes share those CPUs,
because a pinned worker cannot move away from them.

A standalone executable does this by itself if a container or `taskset` allows
exactly one CPU per worker, out of more CPUs on the host. Two busy workers could
otherwise share a CPU for milliseconds while another idled, and the connections
of both waited. It has no compiler threads that need those CPUs. Set the variable
to 0 to leave the choice to the scheduler.

### Request failures

For Node servers, a pending asynchronous request that exceeds `--timeout-ms`
receives a 504 if the headers are still pending. Once a stream starts, an
idle timeout closes the stream and the unfinished response emits `close`.
An upgraded socket can stay idle. Stalled writes still time out.
A synchronous interruption
can skip JavaScript cleanup. Offscript discards the affected worker's
heap, closes its connections and initializes a fresh worker on the same
listener. Other requests on that worker can fail. No request is replayed.
The other workers keep their state.

For Fetch handlers, if a Wasm trap interrupts dispatch before a response begins, the client
gets a plain `500 Internal Server Error`. Each worker logs at most one
dispatch failure per second to stderr. Set `OFFSCRIPT_WASM_BACKTRACE=1` to
include engine details in those logs. Application exceptions and explicit
`Response` objects follow the handler's usual error and response paths.
