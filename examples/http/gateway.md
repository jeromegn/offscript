# Async gateway and standard APIs

`gateway.js` uses ordinary JavaScript: `URL`, `URLSearchParams`, `Map`, `Set`,
`async`/`await`, `Promise.all`, `fetch`, timers and composed abort signals. There
are no Offscript-specific fast paths in the application. The embedding supplies
`GATEWAY_UPSTREAM`, a trusted HTTP(S) base URL. Two upstream JSON responses are
merged by item ID; insertion order is retained and the second source replaces
items with duplicate IDs. Tags are deduplicated in source order.

The handler retries an upstream 503 once, after a cancellable two-millisecond
backoff. A deadline covers fetching and consuming both responses. A `finally`
block clears the deadline timer and aborts the local controller, removing signal
composition subscriptions and cancelling unfinished requests. Successful replies
therefore leave no waiting timeout behind. `AbortSignal.timeout()` is also
available, but its timer has no public cancellation API; an explicit controller
and `clearTimeout()` suit a busy server that wants prompt resource cleanup.

The demo accepts `/aggregate?q=...&delay=5`, with `retry=1`, `fail=1`, and
`timeout=short` for fault tests. The delay and fault query parameters are fixture
controls. The configured upstream is not taken from user-controlled input.
`/health` returns a small JSON response.

## Runtime support

- URL parsing, query operations, encoding, collections and timer callbacks run
  inside Wasm. Rust waits for deadlines and handles network I/O. One ordered
  timer scheduler serves each worker; callbacks remain guest references.
- URLs support HTTP, HTTPS, relative/base resolution, credentials, ports,
  IPv4/IPv6, dot segments and mutable fields. `searchParams` stays associated
  with its URL. Non-HTTP schemes and IDNA hosts (including `xn--` labels) are
  explicitly unsupported. This is a tested subset, not complete WHATWG URL or
  WebIDL conformance. Invalid constructor inputs throw; invalid field setters
  generally leave the field unchanged, following the tested URL setter rules.
- `URLSearchParams` supports strings, records and iterable pairs, repeated keys,
  `append`, `set`, `get`, `getAll`, `has`, `delete`, `sort`, `forEach`, `size` and
  live iteration. Form encoding replaces malformed UTF-8 and lone surrogates
  according to the tested web behavior.
- `setTimeout` accepts functions, a delay and callback arguments. `clearTimeout`
  is idempotent. Nested timers have the four-millisecond clamp. There is a
  4,096-pending-timer limit per worker. Timers can start at application startup
  and survive a response; shutdown cancels them. `setInterval`, string-evaluating
  timers and a general browser event loop are not provided. A callback retains
  its originating request context, but `fetch` still needs an active incoming
  request; startup/background fetch is not yet supported.
- `AbortSignal.abort`, `timeout`, `any`, `throwIfAborted`, reasons and once-only
  abort listeners are supported. Timeout delays are limited to nonnegative safe
  integer milliseconds (fractional values are floored); overflow is rejected.
  `DOMException` provides the error names and codes used by aborts and deadlines.
  This is not a full DOM/EventTarget implementation. Composite signals use
  strong subscriptions until a source aborts: long-lived applications should
  scope their controllers and terminate unused operations, as this demo does.
- `Map`/`Set` provide the core constructors, mutation, lookup, size, iteration
  and `forEach`. Hashing uses SameValueZero and stable object/symbol identities
  stored in GC metadata, without invoking user coercion. Lookup is expected
  constant time; string hashing is linear in key length. Iteration preserves
  insertion order across mutation. Ordered slots compact after deletion;
  iterators resume by sequence number without retaining deleted keys. Each
  iteration step uses a binary search over slots. ES2024 set algebra,
  `Map.groupBy`, weak collections and full reflective/subclass conformance are
  outside this addition.

The generic JavaScript compiler also installs `Map`/`Set`. URL, timers and abort
facilities are part of the HTTP runtime. Native TypeScript lowering remains a
separate compiler path.

## Allocation paths

The HTTP runtime uses Wasm string primitives for USVString conversion, ASCII
lowercasing and URL percent encoding/decoding. They scan with unboxed counters,
return unchanged strings directly, and allocate output only when needed.
`URL.searchParams` is created on first access; query serialization is cached
until a mutation and deferred until a URL string or `search` is read. Saved
search-parameter objects and iterators remain live across URL mutations.

Incoming requests and responses are constructed with their actual body and
freshly decoded header pairs. Buffered sends avoid concatenation for zero or
one chunk; emission still copies into transport-owned storage, and public body
reads retain their ownership behavior.

New Wasm artifacts export `offscript.http.packet_version = 2`. The 20-byte
packet envelope and raw body remain; the kind's high bit selects compact
metadata: a field mask, length-prefixed UTF-8 strings/header pairs, a presence
and value bit for `complete`, and an f64 timer delay validated as a nonnegative
safe integer. The 64 KiB metadata, 256-header and 2 MiB frame limits remain.
Encoding/decoding executes inside Wasm, with no JSON stringify/parse on that
path and no additional application host calls. The host reuses its input packet
buffer and selects the old JSON protocol for artifacts without the version
export. QuickJS keeps its JSON transport and receives the shared JavaScript
library improvements. Run version 2 artifacts with the updated host; compatibility
with older artifacts is preserved by the new host's legacy path.

## Validation and measurement

`tests/http_gateway.rs` checks the same program under Wasm with initial heaps of
2 MiB and 8 MiB per worker, and under QuickJS. It validates merged payloads,
parallel requests, retries, timeouts, cancellation on client disconnect,
connection reuse, resource gauges and subsequent worker usability. Separate
collection, URL and timer tests cover GC pressure, live iterator mutation,
malformed inputs, timer ordering and composed abort propagation.

Build and run the benchmark:

```sh
./scripts/cargo.sh build --release --locked -j 2 --features http-quickjs --bin offscript-http
python3 scripts/bench-http-gateway.py --deno /path/to/deno --oha /path/to/oha
```

Defaults: two workers; 32 and 128 persistent HTTP/1.1 clients; zero and 5 ms
upstream delays; initial heaps of 2 and 8 MiB; QuickJS using native JSON and
collections; three five-second trials per configuration. CPU sets default to
server 2,3, fixture 4,5 and clients 6,7; adjust for the machine. All engines use
identical application source, Rust HTTP transport, guest URL library and timer
scheduler. Deno runs the shared upstream fixture and checks the application
against native web APIs; it is not an alternative Offscript runtime backend.

Each Wasm compiler runs in a child process that exits before serving. The report
separates compiler peak RSS, emitted Wasm bytes, serving RSS/PSS and actual GC
and linear-memory capacities. It also records throughput, p50/p99 latency, CPU,
guest time, boundary traffic, startup metadata, fixture connection counts and
periodic memory samples. Full response checks run before and after load;
during load, status and byte counts are checked. These are local, small-payload,
closed-loop measurements on a shared machine, not deployment capacity estimates.

Allocation counting is intentionally separate from timed comparison:

```sh
python3 scripts/bench-http-gateway.py --diagnostic --clients 32 --delays 0 \
  --repetitions 1 --output target/http-features/gateway-allocations \
  --deno /path/to/deno --oha /path/to/oha
```

This records a 500-request diagnostic at each heap size. Its instrumented
throughput must not be compared with the normal runs.

## Measurements on 2026-10-24

The matrix completed 223,505 timed requests across 36 trials, with all payload,
status, byte-count and resource-cleanup checks passing. Median requests/second
from three five-second trials, two workers:

| Clients | Upstream delay per fetch | Wasm, 2 MiB initial | Wasm, 8 MiB initial | QuickJS |
| ---: | ---: | ---: | ---: | ---: |
| 32 | 0 ms | 1,138 | 1,137 | 1,561 |
| 32 | 5 ms | 1,038 | 1,091 | 1,572 |
| 128 | 0 ms | 1,083 | 1,072 | 1,501 |
| 128 | 5 ms | 1,067 | 1,055 | 1,469 |

For this program QuickJS has about 1.37–1.51 times the throughput. Additional
clients do not increase throughput once guest execution saturates the workers.
At 32 clients with immediate upstreams, median p99 latency is 58.4/57.4 ms for
Wasm (2/8 MiB initial), versus 36.9 ms for QuickJS. At 128 clients, the corresponding
p99 values are 253.8/261.2 ms versus 137.1 ms. These numbers include two outgoing
requests, parsing their JSON bodies, URL work, merging and response serialization.

Serving memory, excluding compilation:

| Clients / delay | Wasm 2 MiB initial, RSS | Wasm 8 MiB initial, RSS | QuickJS RSS |
| --- | ---: | ---: | ---: |
| 32 / 0 ms | 51.96 MiB | 52.25 MiB | 18.02 MiB |
| 32 / 5 ms | 36.86 MiB | 45.08 MiB | 18.48 MiB |
| 128 / 0 ms | 121.99 MiB | 122.09 MiB | 31.29 MiB |
| 128 / 5 ms | 121.92 MiB | 122.10 MiB | 31.11 MiB |

Initial heap size is not a memory limit. Both configurations grow: the two
workers' combined GC capacity reaches 32 MiB for the 32-client immediate case
and 96 MiB for the 128-client cases. The delayed 32-client trials reached either
16 or 24 MiB combined. The small-heap benefit from the earlier stateless catalog
therefore does not carry over unchanged to this concurrent gateway. Linear
memory remains 8.25 MiB combined. Capacity includes collector space and is not a
measurement of live application objects.

The application compiles to **569,744 bytes of Wasm** (556.4 KiB); Wasmtime's
serialized native module is 4,774,984 bytes (4.55 MiB). Compilation takes about
2.10 seconds and peaks around 646 MiB RSS in the separate compiler process.
The serving memory figures above exclude that process.

A separate allocation diagnostic measured about 56,590 guest allocations per
request, down from 63,505 before the unchanged-text URL fast paths: an 11%
reduction. An isolated operation probe attributes roughly 33,364 incremental
allocations to the gateway's URL construction and query manipulation, 697 to
the exercised collection operations, and 1,427 to timer/signal setup. The probe
helps locate costs; it does not partition whole-request CPU time. URL work is
still a substantial optimization opportunity. Application host calls remain zero;
the full gateway averages about seven dispatcher entries per request for the
incoming request and outgoing response/body events.

Evidence: `target/http-features/gateway/report.json`, raw per-trial `oha` JSON,
`gateway-allocations/report.json`, `initial-probe/report.json`,
`optimized-probe/report.json`, and `comparison.json`. The frozen release binary,
source snapshot and emitted `.wasm`/`.cwasm` artifacts are in the same parent
directory. The full suite passed 152 tests across 53 test binaries; URL, gateway
and header tests were repeated after the final fast-path changes, and Clippy,
formatting and feature-build checks passed.

A separate 30-second run for each engine configuration, with 128 clients and
5 ms upstream delays, completed another **107,800 timed requests**:

| Configuration | Requests/second | Ending RSS | Ending combined GC capacity |
| --- | ---: | ---: | ---: |
| Wasm, 2 MiB initial per worker | 1,088 | 124.23 MiB | 96 MiB |
| Wasm, 8 MiB initial per worker | 1,035 | 154.75 MiB | 128 MiB |
| QuickJS | 1,460 | 33.12 MiB | Not measured by the Wasm capacity metric |

The 8 MiB run grew from 96 to 128 MiB combined GC capacity around second 16;
capacity stayed at 128 MiB for the remaining 14 seconds. The 2 MiB run stayed
at 96 MiB after the initial growth. This demonstrates sensitivity to allocation
bursts and scheduling, not a universal optimum for the initial heap setting.
All timer, fetch, input, I/O-task and response gauges were zero after settling.
These short runs check resource cleanup and observed memory behavior; they do
not prove a long-term memory bound. Samples and raw load results are in
`target/http-features/gateway-soak/report.json` and its adjacent files.

## Allocation optimization rerun (2026-10-24)

All four allocation changes above were measured together against a freshly
built and frozen pre-change binary. Both applications and their benchmark
drivers were unchanged. Three rounds alternate baseline/optimized build order;
each configuration gets a fresh process, two workers, HTTP/1.1 keepalive, a
half-second warmup and five seconds of timed load. Compiler children exit before
serving. The QuickJS control uses native JSON and collections in both builds.
The 72 gateway trials completed **497,115 timed requests** with all checks passing.

Median requests/second:

| Clients | Delay | Before, 2 MiB | After, 2 MiB | Before, 8 MiB | After, 8 MiB | Current QuickJS |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 32 | 0 ms | 1,110 | 1,593 | 1,140 | 1,597 | 1,616 |
| 32 | 5 ms | 1,017 | 1,492 | 1,028 | 1,484 | 1,609 |
| 128 | 0 ms | 1,072 | 1,498 | 1,080 | 1,514 | 1,502 |
| 128 | 5 ms | 1,056 | 1,366 | 1,067 | 1,352 | 1,521 |

Wasm improves **27–47%** across these conditions. Immediate-upstream throughput
is within about 1.5% of QuickJS, while delayed-upstream cases remain 7–11%
behind. QuickJS itself improves approximately 1–3% from the shared library
changes. This is throughput parity in particular cases, not equivalent latency
or memory: at 32 clients with immediate upstreams, current p99 is 39.3/38.8 ms
for Wasm (2/8 MiB initial) versus 35.6 ms for QuickJS. At 128 clients it is
185.9/184.4 ms versus 165.0 ms.

Current serving RSS, excluding compilation:

| Clients / delay | Wasm 2 MiB initial | Wasm 8 MiB initial | QuickJS |
| --- | ---: | ---: | ---: |
| 32 / 0 ms | 52.48 MiB | 52.37 MiB | 17.80 MiB |
| 32 / 5 ms | 37.45 MiB | 37.35 MiB | 18.76 MiB |
| 128 / 0 ms | 122.56 MiB | 123.07 MiB | 31.55 MiB |
| 128 / 5 ms | 122.54 MiB | 90.72 MiB | 32.07 MiB |

Memory does not fall consistently with allocation churn. Combined GC capacity
is 32 MiB for immediate 32-client runs, 16 MiB for delayed 32-client runs, and
64–96 MiB for the 128-client five-second trials. Growth timing makes short-run
memory comparisons variable. The reports also retain PSS and periodic capacity
samples; neither GC capacity nor RSS measures live application bytes.

The gateway emits **584,875 bytes of Wasm** (571.2 KiB), up 15,143 bytes (2.7%).
Its serialized Wasmtime module is 4,923,152 bytes (4.70 MiB). Median isolated
compilation takes 2.11 seconds and peaks at 664.8 MiB RSS, versus 2.05 seconds
and 646.1 MiB before. These compiler figures are separate from serving memory.

Separate 500-request instrumented diagnostics at each heap size measured
**56,590 → 38,132 guest GC allocations/request (-32.6%)**, including
18,636 → 12,113 number allocations. Dispatcher entries remain seven per request
and application host calls remain zero. The same isolated operation probe
measured 3,963 → 1,572 allocations for an empty exchange; incremental URL work
fell from 33,364 to 22,741 (-31.8%). Collection work remained 697; timer/signal
setup fell from 1,427 to 1,032 as its transport commands became cheaper. These
counts are executed GC allocation instructions, not allocated bytes. The probes
do not partition whole-request CPU time or isolate each optimization's RPS gain.

A further 30-second run per engine, at 128 clients and 5 ms upstream delay,
completed 136,642 timed requests and produced:

| Configuration | RPS | Ending RSS | Combined GC capacity |
| --- | ---: | ---: | ---: |
| Wasm, 2 MiB initial | 1,498 | 155.91 MiB | 128 MiB |
| Wasm, 8 MiB initial | 1,512 | 155.52 MiB | 128 MiB |
| QuickJS | 1,534 | 32.76 MiB | Not measured by the Wasm metric |

The 2 MiB run grows from 96 to 128 MiB combined capacity near second 21; the
8 MiB run reaches 128 MiB around second five. Resource gauges return
to zero after settling. This is a short cleanup/growth check, not proof of a
long-term memory bound. The before/after comparison above uses the five-second
trials; these additional soak runs use only the optimized build.

Evidence is in `target/http-web-allocations/`: `baseline-gateway-r{0,1,2}`,
`optimized-gateway-r{0,1,2}`, the two `*-gateway-allocations` and `*-probe`
directories, `optimized-gateway-soak`, and `comparison.json`. Frozen binaries,
source hashes and portable Wasm/native artifacts are retained there. Reproduce
with `run-comparison.py` or the existing gateway script using the settings above.

Validation passed 69 targeted tests across HTTP, async, heap, strings/JSON,
URL, timers, CLI, modules and library tests, plus Clippy, formatting and both
default/HTTP-only feature checks. The updated CLI also served a Wasm artifact
compiled by the frozen old build, verifying legacy packet compatibility.

## Live memory and retention diagnosis (2026-10-24)

The large serving RSS is primarily retained GC capacity in these runs, with no
per-request leak detected in the measured guest live set or outstanding Rust
allocations. This conclusion comes from load/drain/collection measurements,
not from treating capacity as live memory or relying only on empty request maps.

The diagnostic ran 360,000 load requests: four gateway configurations each ran
eight waves of 10,000 requests, and an empty-handler control ran four waves.
All used 128 persistent HTTP/1.1 clients during each wave; the gateway used
5 ms upstream delays. The same server process/instances persisted across waves.
After draining requests, fetches, bodies, timers and I/O tasks, a FIFO control
message collected each worker's Wasmtime Store. The collector's active-space
allocated-byte count immediately after collection measures its live set. A
control collected only before the first wave and after the last, leaving
automatic GC in control throughout the intervening workload.

Ending measurements (totals across workers):

| Workload / workers / initial heap | Forced GC | Guest live after GC | GC capacity | Outstanding Rust bytes | Process RSS |
| --- | --- | ---: | ---: | ---: | ---: |
| Gateway / 2 / 2 MiB | Each wave | 321.1 KiB | 128 MiB | 5.869 MiB | 158.72 MiB |
| Gateway / 2 / 2 MiB | End only | 321.1 KiB | 128 MiB | 5.493 MiB | 159.53 MiB |
| Gateway / 1 / 2 MiB | Each wave | 161.5 KiB | 64 MiB | 1.643 MiB | 93.43 MiB |
| Gateway / 2 / 8 MiB | Each wave | 321.1 KiB | 128 MiB | 6.902 MiB | 159.17 MiB |
| Empty handler / 2 / 2 MiB | Each wave | 305.7 KiB | 4 MiB | 0.471 MiB | 28.27 MiB |

For the two-worker, 2 MiB, per-wave-GC run, the live set was **exactly 328,768
bytes from 20,000 through 80,000 requests**. Outstanding Rust allocations were
also exactly stable over those snapshots: **6,154,436 requested bytes in 5,012
allocations**. The final-only control ended with the identical guest live set;
its Rust bytes/allocation count stabilized over its last three waves. Other
configurations showed up to 92 KiB of additional outstanding Rust allocations
between the second and final waves; these smaller changes were not attributed
to individual allocation sites. Where measured after each wave, guest live
sets were flat from the second wave. Three further idle collections
per run preserved the live-byte results. All tracked resource/table lengths
were zero at collection boundaries.

In the primary run's final wave, GC reduced active-space allocation from
**34.17 MiB to 321.1 KiB**, while RSS stayed at **158.72 MiB** and GC capacity
stayed at **128 MiB**. This directly separates reclaiming objects for reuse from
returning heap pages to the OS. The linear-memory capacity stayed at 4.125 MiB
per instance. The 2/8 MiB options remain initial per-Store capacities, not caps.
These drained measurements do not establish the live working set while 128
requests are in flight, so they do not show that such traffic fits in 321 KiB.

The optional Rust allocator wrapper counts outstanding requested bytes and
allocation/deallocation/reallocation calls across Rust threads. It excludes
direct C allocations, mapped GC/linear/code memory, allocator metadata,
fragmentation and freed allocator caches. Values are approximate while threads
are active and include small diagnostic overhead. Thus its byte count is not
total native RSS. These finite runs cannot rule out every leak in unmeasured
allocators or other workloads, and do not attribute each native allocation to
a subsystem. They do show that continually accumulating guest objects or Rust
allocations are not needed to explain this workload's large memory footprint.

Reproduce a diagnostic run:

```sh
./scripts/cargo.sh build --release --locked -j 2 \
  --features http-quickjs,http-memory-diagnostics --bin offscript-http
python3 scripts/diagnose-http-memory.py \
  --output target/http-memory-new --oha /path/to/oha --deno /path/to/deno \
  --workers 2 --heap-mib 2 --clients 128 --cycles 8 --requests 10000
```

Use `--gc-policy final` for the control, `--workers 1` for one instance,
`--heap-mib 8` for the other starting capacity, or `--workload empty` for the
minimal handler. Allocation instrumentation and forced GC affect execution;
these are memory diagnostics, not throughput comparisons. Build without
`http-memory-diagnostics` to remove the global allocator counters.

The server flag `--memory-diagnostics` enables idle-only
`POST /__offscript/diagnostics/gc`; the route is disabled by default. It holds
all request permits through worker barriers and collection, returns 409 for
active resources, and reports per-worker pre-GC/live/capacity bytes, collection
time, input-buffer capacity and host-table lengths/capacities. The optional
allocator feature adds Rust counters; the ordinary build reports no allocator
measurement. A small read-only Wasmtime extension exposes active-space bytes;
the vendor patch and provenance record are updated.

Validation includes a deliberately retained-buffer control: keeping two 1 MiB
buffers increases measured live bytes, clearing them removes that increase,
and heap capacity stays high. It also checks repeated collections, busy-request
rejection and disabled-route behavior. Fifteen focused library/HTTP heap/gateway
tests, Clippy and default/HTTP-only checks passed. Raw per-wave samples, commands,
load checks and compiler memory are in `target/http-memory-cycles/`; `summary.json`
collects results and `diagnostic/` preserves the instrumented binary/source hashes.

### Bulk string search and split (2026-10-24)

A native CPU profile of the isolated URL workload found 52.74% of samples under
the JS `String.prototype.indexOf` implementation, including its numeric argument
normalization, and 7.87% under `split`. These are inclusive shares of this
synchronous probe, not a breakdown of complete gateway/TCP CPU time. The probe
constructs and edits the incoming and two outgoing URLs used by the gateway.

The HTTP runtime now performs string search, position normalization and
substring splitting in Wasm. Character comparisons use UTF-16 code units and
unboxed indices, with no temporary one-character strings. Splitting first counts
the bounded result, then allocates the result array and final substrings; it no
longer concatenates each character or calls public `Array.push`/`String.slice`.
Static literals are read directly without materializing a GC string. These
operations make no host calls and apply to ordinary application JS/checked TS,
including the unchanged URL library and benchmark applications.

The JS split wrapper still handles observable coercion and `Symbol.split`.
Builtin receiver handling now rejects explicit null/undefined instead of
substituting `globalThis`. A frozen native Deno 2.8.0 oracle covers 1,900 matrix
operations and additional coercion/exception/override cases, including lone
surrogates represented as UTF-16 units. The standalone non-HTTP compiler retains
the JS split fallback. QuickJS now keeps its native `indexOf`, as it already did
for `split`; comparisons therefore also give QuickJS this improvement over its
previous shared JS search wrapper.

The profiling script accepts `--url` and `--body-size` for other synchronous
handlers and uses the current compact packet format. It enables native perf
sampling only after compilation and guest initialization, and saves both self
and inclusive CPU reports. Profiling, allocation diagnostics and HTTP throughput
measurements are separate runs.

In the follow-up URL profile, inclusive search/split shares fall to 4.24%/1.96%;
50,000 profiled dispatches take 11.642 s versus 30.132 s. These instrumented
times are diagnostic, not HTTP throughput. The separately instrumented probe
records 22,741 → 7,832 incremental URL allocations per request (−65.6%, after
subtracting the empty branch). Its unchanged request/response and timer branches
also benefit from string searches. The remaining prominent URL-probe cost is
the JS slice wrapper and its numeric argument normalization, around 35% inclusive
in this profile; those overlapping caller/callee shares must not be added.

The clean rerun completed **108 timed trials and 3,541,729 validated requests**
after the parallel database benchmarks stopped. The one-minute host load ranged
from 0.21 to 3.52 (median 3.18), including our own benchmark processes. Each cell
below is the median of three five-second trials, with two persistent workers,
HTTP/1.1 keepalive, a separately pinned shared upstream, and isolated compilation
that exits before serving. Build order alternates between rounds. Timing uses
normal binaries, without allocation counters, profiling or simultaneous builds.

| Initial heap per worker | Clients | Upstream delay | Before RPS | After RPS | Gain | QuickJS RPS, native search |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 2 MiB | 32 | 0 ms | 1,728 | 2,621 | +51.6% | 2,031 |
| 8 MiB | 32 | 0 ms | 1,736 | 2,638 | +51.9% | 2,031 |
| 2 MiB | 32 | 5 ms | 1,613 | 2,522 | +56.3% | 2,040 |
| 8 MiB | 32 | 5 ms | 1,622 | 2,536 | +56.3% | 2,040 |
| 2 MiB | 128 | 0 ms | 1,565 | 2,297 | +46.7% | 1,985 |
| 8 MiB | 128 | 0 ms | 1,565 | 2,290 | +46.3% | 1,985 |
| 2 MiB | 128 | 5 ms | 1,425 | 2,126 | +49.2% | 1,971 |
| 8 MiB | 128 | 5 ms | 1,428 | 2,063 | +44.4% | 1,971 |

For the 2 MiB/32-client zero-delay case, before/after RPS ranges are
1,723–1,750 / 2,596–2,622. With 5 ms delay they are 1,609–1,615 /
2,518–2,537. This is a 24–29% throughput lead over the improved QuickJS reference
at 32 clients, narrowing to 8–16% at 128 clients with 2 MiB initial heaps.
QuickJS itself gains about 21–22% gateway throughput from retaining native
`indexOf`; its previous shared-wrapper scores are not used as the final comparator.

Latency improves too, but the throughput lead does not imply uniformly better
tail latency. At 2 MiB initial heaps:

| Clients | Delay | Before p99 | After p99 | QuickJS p99 |
| ---: | ---: | ---: | ---: | ---: |
| 32 | 0 ms | 35.09 ms | 22.41 ms | 25.98 ms |
| 32 | 5 ms | 31.90 ms | 16.05 ms | 19.94 ms |
| 128 | 0 ms | 174.34 ms | 118.59 ms | 95.04 ms |
| 128 | 5 ms | 176.61 ms | 115.97 ms | 118.98 ms |

Server CPU per request at 32 clients falls from 1,126 to 749 µs without delay
and from 1,196 to 774 µs with delay. Separate 500-request allocation diagnostics
at both heap sizes report about **38,132 → 23,453 GC allocations/request (−38.5%)**
and **12,113 → 3,655 boxed numbers (−69.8%)**. Application host imports remain
zero. These diagnostic runs are excluded from the throughput figures.

The unchanged catalog also improves: at 2 MiB, products rise from 11,055 to
14,485 RPS (+31.0%) and stats from 22,014 to 27,100 (+23.1%). At 8 MiB the gains
are 32.8% and 19.6%, respectively. The gateway Wasm grows from 584,875 to 586,805
bytes (+1,930 bytes); serialized machine code grows from 4,923,152 to 4,948,856.

The normal builds, source snapshots and profiles remain under
`target/http-string-search/`. Its interrupted, database-contended timing results
are retained separately and excluded here. The completed rerun, all ranges,
per-request metrics and compiler memory are in `target/http-string-search-quiet/`;
`comparison.json` combines the results, and `provenance.json` records input and
binary hashes. Forty-six targeted tests passed before the rerun, including
string, URL/WPT, HTTP, async, gateway and timer tests; Clippy and default/HTTP-only
checks also passed. The application and runtime stayed unchanged during timing.

For another run, use fresh output directories with the saved runner or the
underlying `bench-http-gateway.py`/`bench-http-heaps.py` drivers. The completed
sequence was:

```sh
python3 target/http-string-search-quiet/run-comparison.py
python3 target/http-string-search-quiet/memory-control.py
python3 target/http-string-search-quiet/summarize.py
```

The memory control compared **20,000 requests per build**, two workers,
128 persistent clients, zero upstream delay and 2 MiB initial heaps. GC was
forced only before and after the load, with further idle checks. Both builds
reached 96 MiB total GC capacity after 10,000 requests and 128 MiB after 20,000.

| After 20,000 requests | Before | After |
| --- | ---: | ---: |
| Process RSS | 155.55 MiB | 155.82 MiB |
| Total GC capacity | 128 MiB | 128 MiB |
| Live guest bytes after collection | 328,768 | 331,232 |

The extra 2,464 live bytes are already present at startup, and repeated idle
collections preserve both live sets. This equal-work comparison shows no
material memory regression in the measured workload. Short fixed-time runs can
end at different growth points, especially when throughput changes. At 32 clients
the ordinary timing runs' median RSS also stays effectively unchanged, around
53 MiB without delay and 39 MiB with delay.

The diagnostic driver supports explicit `--allow-untracked-rust` for RSS/guest-live
measurements with ordinary builds; absent Rust allocator counters are reported
as untracked. Its default still requires the instrumented build. These controls
do not measure outstanding Rust allocations. They are memory diagnostics,
separate from the timed comparisons, and do not establish a memory bound for
other workloads or a hard cap from the initial heap setting.

### Bulk URL parsing, numeric builtins and broader binding optimization (2026-10-24)

Three changes build on the string-search work above:

- `Math.min`/`Math.max` now scan their arguments with an unboxed Wasm loop,
  preserving coercion order, NaN and signed zero. HTTP `String.prototype.slice`
  also normalizes and coerces its arguments inside Wasm before copying UTF-16
  units. QuickJS keeps its native slice implementation without our wrapper.
- URL host validation, IPv4 parsing/formatting, port digits, authority boundaries
  and userinfo scans use bulk Wasm helpers. Domains avoid temporary label arrays
  and per-character JS number/string objects. IPv6 retains the existing JS path;
  IDNA remains explicitly unsupported.
- The generic JS binding pass now handles functions that observe `arguments`.
  In ordinary functions with lexical or exception scopes it can cache mutable,
  unshadowed function/outer cells while retaining the original scopes. Unknown
  scope operations and async/generator suspension keep the previous path. Caches
  fall back to the original lookup before initialization; closures retain shared
  cells, and lexical/catch shadows retain their original lookup.

These changes require no application edits or TypeScript annotations, and the
new builtins and URL primitives introduce no Rust host calls. The compiler work
preserves existing block-scope limitations rather than claiming to fix them.

Validation passes 107 distinct tests, including the HTTP lifecycle suites,
binding/closure/error regressions, 76 Math extrema cases, 873 slice cases and
193 additional URL cases generated with Deno 2.8.0, plus the existing selected
WPT URL fixtures. Formatting, project Clippy, default/HTTP checks and the
`http-quickjs` release build pass. The full stock Navier test remains explicitly
ignored in this HTTP-focused validation.

Separate allocation probes subtract an empty response handler from each operation:

| Probe | Before allocations | After allocations | Reduction |
| --- | ---: | ---: | ---: |
| URL construction/query mutation | 7,832 | 2,080 | 73.4% |
| Map/Set construction and traversal | 756 | 623 | 17.6% |
| Timer/abort composition and cleanup | 961 | 776 | 19.3% |

The URL probe's numeric boxes fall from 1,684 to 399. The collection/timer probes
keep the same numeric-box counts, so their reductions also demonstrate benefits
outside numeric URL parsing. These are allocation-instrumented diagnostics,
not throughput measurements. All three probes add zero application host calls.

A separate CPU profile of direct guest URL dispatch changes `__fsURLHost`'s
inclusive share from 29.5% to 3.7%, `declare_arguments` from 7.8% to 1.1%, and
`get_variable` self time from 15.1% to 7.8%. Percentages have different total
execution costs and must not be read as absolute speedups. The profile bypasses
TCP and is separate from the end-to-end benchmark.

The timed comparison uses frozen ordinary release binaries, isolated compiler
processes, two workers, persistent HTTP/1.1 connections and three five-second
trials per configuration. Build order alternates between rounds; compilation,
tests and profiling do not overlap the timed loads. Host load is recorded in
`host-load.jsonl`. All 108 trials and 4,311,302 timed requests passed status,
response-byte, fixture and cleanup checks. Medians:

| Clients | Delay | Initial heap/worker | Before RPS | After RPS | Gain | p99 ms before → after | QuickJS RPS |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 32 | 0 ms | 2 MiB | 2,637 | 3,728 | +41.3% | 21.95 → 15.23 | 2,047 |
| 32 | 0 ms | 8 MiB | 2,608 | 3,693 | +41.6% | 23.08 → 15.06 | 2,047 |
| 32 | 5 ms | 2 MiB | 2,539 | 3,283 | +29.3% | 15.71 → 12.72 | 2,071 |
| 32 | 5 ms | 8 MiB | 2,523 | 3,283 | +30.1% | 16.21 → 13.06 | 2,071 |
| 128 | 0 ms | 2 MiB | 2,317 | 3,267 | +41.0% | 119.51 → 82.60 | 1,991 |
| 128 | 0 ms | 8 MiB | 2,325 | 3,311 | +42.4% | 118.02 → 78.74 | 1,991 |
| 128 | 5 ms | 2 MiB | 2,088 | 3,252 | +55.7% | 122.02 → 76.89 | 1,969 |
| 128 | 5 ms | 8 MiB | 2,100 | 3,213 | +53.0% | 116.97 → 78.96 | 1,969 |

QuickJS uses native slice, JSON, search and split. Its reference improves only
0.3–1.6% here. At 2 MiB initial heaps, the optimized gateway is 1.59–1.82× its
throughput across these workloads. These are this application's results, not a
claim that arbitrary JS programs beat QuickJS.

Separate 500-request diagnostic runs reduce full gateway allocations from
23,453 to 15,220 per request (35.1%), including numeric boxes from 3,655 to
2,312 (36.7%). The protocol work remains seven dispatches, two fetches and four
body pulls per request, with zero application host calls: these improvements
remove work inside the guest without changing the transport protocol.

Runtime memory is measured after the isolated compiler has exited. At 32
clients, timed RSS stays near 54 MiB without upstream delay and 39 MiB with
5 ms delay at 2 MiB initial heaps. QuickJS is around 19 MiB. At 128 clients,
the optimized build's fixed-duration RSS rises; it also completes more work.
To separate those effects, each equal-work control runs 20,000 requests on one
process, with 128 clients, two workers and 2 MiB initial heaps, collecting only
before and after the load and then checking idle stability:

| Upstream delay | Before RSS | After RSS | Before total GC capacity | After total GC capacity |
| --- | ---: | ---: | ---: | ---: |
| 0 ms | 158.29 MiB | 156.88 MiB | 128 MiB | 128 MiB |
| 5 ms | 126.60 MiB | 158.98 MiB | 96 MiB | 128 MiB |

Repeating the delayed pair in reverse order gives 126.94 →
159.87 MiB RSS, again 96 → 128 MiB capacity. This is a reproducible
memory regression in that configuration, not merely more requests in a fixed
time window. The extra retained GC capacity accounts for approximately the RSS
difference. The precise change in collection/growth timing is not isolated.

The optimized live guest set is 335,040 bytes (327.2 KiB) after either load and
stays unchanged across three idle collections. Its startup set is 324,256
bytes, 3,808 bytes above the baseline; the zero-delay settled difference is
also exactly 3,808 bytes. Thus the large RSS difference is retained capacity,
not a comparably larger settled guest object graph. These ordinary builds do
not track outstanding Rust allocator bytes; the diagnostic explicitly records
that limitation. No heap-growth policy changes are included in this pass.

The fixed-source gateway artifact grows from 586,711 to 591,081 Wasm bytes
(+0.74%); serialized Wasmtime code grows from 4,948,856 to 4,960,056 bytes
(+0.23%). Timing runs use an injected upstream address, which adds a few bytes.
Their optimized isolated compiler peaks around 673 MiB RSS and takes roughly
0.63 s frontend + 1.47 s machine-code compilation. Those figures are separate
from server RSS and throughput.

All data is in `target/http-bulk-runtime/`: `comparison.json`, `provenance.json`,
`validation.json`, frozen source/binaries, per-trial reports, allocation probes,
CPU profiles and the original/repeated memory controls. Driver scripts there
record exact commands; use fresh output directories when repeating controls.


## Continuation, URL and GC growth pass

The full asynchronous gateway is now profiled over TCP with
`scripts/profile-http-gateway.py`. Compilation and warmup happen before perf
sampling; the upstream process is separate. The baseline profile attributes
6.89% of self samples to copying-GC forwarding and 3.94% to field scanning.
Promise execution and microtask draining are substantial inclusive stacks,
but those include application work and cannot be added together or interpreted
as scheduler overhead alone. URL construction is 7.75% inclusive; the old
isolated URL probe overstated its share of the complete workload.

The implementation changes are:

- Literal method calls use the existing guarded own-data property lookup.
  Accessors, prototype lookup and cache misses retain the generic path. This
  is not a new prototype-chain cache; receiver and mutation tests cover it.
- URL paths use native Wasm segment spans; simple absolute paths that need no
  normalization or encoding can reuse the input string. Query parsing and serialization use
  unboxed scanning and output assembly. Required result strings/pairs remain;
  encoded query components can still need temporary strings. QuickJS runs the
  JavaScript fallbacks against the same frozen Deno oracle.
- Promise jobs use flat queue entries and a reusable reaction function, removing
  per-job arrays and reaction closures. Consumed slots are cleared before the
  callback runs. FIFO order, thenable adoption, errors and request ownership are
  preserved; public Promise behavior is not bypassed.
- Async temporaries confined to one continuation remain Wasm locals. Saved
  operand references are cleared on resumption, and completed frames release
  references after successful settlement. This is conservative frame cleanup,
  not full liveness analysis of JavaScript lexical environments.
- Automatic GC growth rechecks the live set after a collection already required
  before growth. Manual growth and resource limits retain their behavior. The
  regression test keeps a large live object, collects, releases it, then churns
  small objects without unnecessarily doubling the heap.

The baseline trace demonstrated the stale estimate: each worker grew from
32 to 64 MiB even though the required collection reduced its live set from
roughly 8 MiB to 6 MiB. `OFFSCRIPT_HTTP_GC_TRACE=1` records collections and
growth decisions. Request/fetch counts are global snapshots at dispatch entry,
not exact per-worker counts at the collection instant. Tracing is disabled in
all throughput trials. The vendored Wasmtime patch and provenance include the
new heuristic and diagnostics.

### Broader workload comparison

`examples/http/workloads.js` adds two ordinary JavaScript routes:

- `POST /json`: parse a 3,792-byte JSON order with 64 line items, calculate totals,
  and return a validated 1,526-byte JSON response.
- `POST /proxy`: stream a 1 MiB binary upload through `fetch` and stream the
  response back. The separate Deno fixture buffers the upload and returns
  64 KiB chunks; the measured proxy forwards both directions without aggregating
  the complete body.

Build with `./scripts/cargo.sh build --release --locked --features http-quickjs
--bin offscript-http`, then run `python3 scripts/bench-http-workloads.py
--output target/my-workloads --oha PATH --deno PATH`. The
harness uses two server workers, 32/128 clients, HTTP/1.1 keepalive, isolated
compilation, full-byte checks before/after load and status/byte-count checks
during load. QuickJS uses the same transport/application and native JSON.
Compiler peak RSS is separate from serving RSS. Upstream and load-generator
memory are excluded from server figures. Allocation-counted runs are separate
from timing. As with the gateway, this is a closed-loop benchmark on a shared
development machine.

Raw results, frozen binaries/source, GC events, profiles, validation and the
serial comparison driver are in `target/http-runtime-dispatch/`.

### Measured results

Three alternating-order rounds, two workers, 2 MiB **initial** heaps per worker,
HTTP/1.1 keepalive. Values are median requests/second; each timed sample is
five seconds after warmup. The 8 MiB variants are also in the raw reports.

| Workload | Clients | Before | After | Change | QuickJS after |
| --- | ---: | ---: | ---: | ---: | ---: |
| Gateway, 0 ms upstream | 32 | 3,688 | 3,844 | +4.2% | 2,044 |
| Gateway, 5 ms upstream | 32 | 3,307 | 3,287 | -0.6% | 2,053 |
| Gateway, 0 ms upstream | 128 | 3,289 | 3,389 | +3.1% | 1,978 |
| Gateway, 5 ms upstream | 128 | 3,232 | 3,104 | -4.0% | 1,990 |
| JSON POST | 32 | 1,195 | 1,210 | +1.3% | 904 |
| JSON POST | 128 | 1,183 | 1,208 | +2.2% | 896 |
| 1 MiB proxy | 32 | 329 | 328 | -0.3% | 848 |
| 1 MiB proxy | 128 | 304 | 298 | -2.0% | 726 |

Catalog throughput is effectively unchanged: products −0.5%, stats −0.3% at
2 MiB initial heaps. These changes are incremental, not a universal speedup.

The 128-client zero-delay gateway has a wide updated range (3,001–3,472 RPS)
and varying grown heap capacity. To separate runtime changes from collection
frequency, a second three-round comparison starts both builds at 64 MiB per
worker. Both retain 128 MiB total GC capacity:

| Upstream delay | Before RPS | After RPS | Change | Before / after RSS |
| --- | ---: | ---: | ---: | ---: |
| 0 ms | 3,271 | 3,475 | +6.3% | 157.94 / 157.73 MiB |
| 5 ms | 3,298 | 3,428 | +3.9% | 159.82 / 159.29 MiB |

The code changes help at equal capacity. With smaller heaps, more frequent
collection can offset those gains. The existing heap setting still expresses
that memory/throughput tradeoff; the default was not raised.

Separate 20,000-request, 128-client controls force GC before and after the
load, then check three idle collections. They use ordinary builds with the
compiler exited and no tracing or allocation counting:

| Upstream delay | Before RSS | After RSS | Before / after GC capacity |
| --- | ---: | ---: | ---: |
| 0 ms | 157.91 MiB | 125.33 MiB | 128 / 96 MiB |
| 5 ms | 159.92 MiB | 95.24 MiB | 128 / 64 MiB |

The updated settled live sets are about 328–330 KiB across both workers and
stay stable during idle collections. Active request/fetch/timer/response
bookkeeping drains. These builds do not track outstanding Rust allocator
bytes. The lower capacity is the combined result of the changes; the actual
workload does not isolate each candidate’s contribution.

Runtime RSS from the main timed trials, after the isolated compiler exits:

| Workload | Clients | Before Wasm | After Wasm | QuickJS after |
| --- | ---: | ---: | ---: | ---: |
| Gateway, 0 ms upstream | 32 | 46.02 MiB | 38.37 MiB | 18.44 MiB |
| JSON POST | 32 | 22.66 MiB | 22.45 MiB | 14.79 MiB |
| JSON POST | 128 | 26.45 MiB | 27.18 MiB | 19.25 MiB |
| 1 MiB proxy | 32 | 99.59 MiB | 99.32 MiB | 70.46 MiB |
| 1 MiB proxy | 128 | 319.87 MiB | 286.52 MiB | 219.67 MiB |

Separate allocation-counted gateway runs fall from about 15,220 to 14,662
allocations/request (−3.7%). Numeric boxes rise slightly, 2,312 → 2,341;
additional flat-queue index arithmetic offsets some savings. Protocol work
remains seven dispatches, two fetches and four body pulls, with zero explicit
application host calls. JSON/proxy total allocation counts barely change.

The 1 MiB proxy profile attributes 34.01% of self samples to `fs_packet_emit`
and 31.08% to `fs_http_dispatch`, which contain inlined bytewise transfers
between linear memory and GC byte arrays. This is function-level attribution,
not a measured per-loop percentage. The guest copies roughly 4 MiB per
proxied request. Bulk byte movement is the next profiling-supported target;
further URL or promise tuning is unlikely to close this workload’s gap alone.

The gateway artifact is 593,720 Wasm bytes versus 591,175 (+0.43%); serialized
Wasmtime code is 4,960,088 versus 4,960,056 bytes. Isolated compiler peak RSS
remains around 674 MiB, with approximately 0.65 s frontend and 1.5 s machine
code compilation, excluded from serving RSS and throughput.

Validation: 180 timed trials, 5,215,857 successful requests;
68 distinct targeted tests, including the 279-case Deno URL oracle and
existing WPT fixtures. Full-byte proxy checks run before/after load; the timed
load checks status and response-byte counts. `comparison.json`,
`validation.json`, `growth-analysis.json`, `profiles.json`, frozen hashes and
all raw reports are under `target/http-runtime-dispatch/`.

## Bulk HTTP byte transfer (2026-10-25)

Large HTTP packets now use Wasmtime 50's existing GC-array bulk APIs at the
dispatch boundary. Input packets of at least 4 KiB are allocated directly as
packed Wasm byte arrays with `ArrayRef::new_from_i8_slice`. This removes their
linear-memory staging copy and the generated byte-by-byte input loop. Smaller
packets retain the existing path.

For outgoing bodies of at least 4 KiB, the guest takes an exact-length snapshot
with Wasm `array.copy` when the command is emitted. The linear packet carries
a four-byte index in place of the body; after dispatch returns, Rust extracts
the snapshot with `ArrayRef::copy_to_i8_slice`. An application may mutate or
retain the original buffer after emitting it without changing already-emitted
bytes. This is bulk copying, not zero-copy: the snapshot and the host copy both
remain. It trades additional temporary GC arrays for removing the slow
byte-by-byte output loop.

The module advertises bulk protocol version 1 and starts with the feature
disabled. The host enables it when the required exports and compact packet
version 2 are available. The ordinary linear-memory dispatch export remains
usable, including by older hosts; new hosts also accept older modules. The
2 MiB aggregate output limit still counts full logical body lengths, even
when the physical packet contains only descriptors. Bounds, descriptor order,
body lengths and command counts are checked.

Each dispatch uses a Wasmtime `RootScope`, and the host clears the guest's
temporary output list on success and failure. Application-retained arrays
remain ordinary GC-owned values. No new application imports or per-chunk
host transitions were added. HTTP application logic, stream handling,
backpressure and byte snapshotting still execute inside Wasm.

The regression fixture compares bulk and linear modes using the same module:
empty/short buffers, the 4 KiB cutoff, unaligned slices, mutation after emit,
retention across GC, traps and recovery, repeated load/collection cycles,
and the unchanged logical output budget. Separate decoder tests cover invalid
flags, truncated descriptors and oversized declared bodies. Instrumented
allocation totals include host-created input arrays; normal runs keep
allocation instrumentation disabled.

`guest_nanoseconds` measures only the Wasm call and excludes the new host-side
allocation/copy work. End-to-end throughput and whole-server CPU are the useful
before/after comparisons. `guest_copy_bytes` includes outgoing snapshot copies;
`bulk_copy_bytes` records copies through the host GC-array APIs. Neither is a
complete measure of all memory traffic or allocator zeroing.

### Throughput and serving memory

Three alternating-order rounds use two workers, 2 MiB initial GC heaps per
worker, HTTP/1.1 keepalive, and five-second measured loads after warmup. The
compiler exits before serving. All trials run serially; allocation counting,
memory collection and profiling run separately. Medians for the unchanged
1 MiB streaming proxy are:

| Clients | Before RPS | Bulk RPS | Speedup | QuickJS RPS | Before / bulk server CPU per request |
| --- | ---: | ---: | ---: | ---: | ---: |
| 32 | 325 | 723 | 2.22× | 855 | 5.94 / 2.48 ms |
| 128 | 300 | 621 | 2.07× | 739 | 6.31 / 2.98 ms |

Bulk-mode ranges are 720–734 RPS and 620–622 RPS respectively. Offscript
reaches 84–85% of QuickJS throughput on this workload. QuickJS's corresponding
before/after controls are 840 → 855 RPS at 32 clients and 739 → 739 at 128.

| Clients | Before Wasm RSS | Bulk Wasm RSS | QuickJS RSS | Before / bulk combined GC capacity |
| --- | ---: | ---: | ---: | ---: |
| 32 | 93.23 MiB | 96.52 MiB | 68.15 MiB | 8 / 8 MiB |
| 128 | 318.21 MiB | 309.84 MiB | 251.12 MiB | 32 / 32 MiB |

RSS includes Rust networking buffers, Wasmtime, code and touched linear-memory
pages as well as the GC heap. Equal-duration runs perform different amounts of
work, so the fixed-request controls below provide a separate retention check.

### Retention and CPU profiles

Each proxy memory control makes 2,000 requests in two equal batches, then
drains resources and collects before taking three further idle GC snapshots.
Both builds retain exactly the same measured guest live bytes: 317.625 KiB
across both workers at 32 clients and 322.875 KiB at 128 clients. These values
are unchanged by all three idle collections. Request, input, fetch, I/O task,
timer and response counters drain to zero.

| Clients | Before settled RSS | Bulk settled RSS | Before / bulk GC capacity |
| --- | ---: | ---: | ---: |
| 32 | 94.79 MiB | 94.70 MiB | 8 / 8 MiB |
| 128 | 337.21 MiB | 322.58 MiB | 32 / 32 MiB |

These ordinary builds do not track outstanding Rust allocator bytes. The
controls test bounded retention over this workload, rather than proving the
absence of every possible leak. A separate 20,000-request gateway control
also drains successfully; bulk mode's final live set is 328.4 KiB and stable
through idle collections.

Fresh whole-server TCP profiles at 128 clients put `fs_packet_emit` and
`fs_http_dispatch` at **36.05% + 32.14% self samples before**, versus
**0.28% + 0.11% after**; the new `fs_http_dispatch_ref` contributes 0.06%.
The old per-byte transport hotspot is removed. Remaining leaders include
libc `memmove` (20.55%), GC forwarding (10.15%), variable declaration (7.77%),
GC field scanning (7.05%), and libc `memset` (5.74%). These are function-level
sample shares, not isolated copy-loop timings. A larger remaining share can
reflect the reduced overall runtime, additional snapshot allocation, or both.

Separate instrumented proxy runs count approximately 4 MiB → 2 MiB of
explicit guest copies per request, plus roughly 4 MiB through the new host
bulk APIs. Total GC allocation counts are 23,893 → 24,143 per request; network
chunking also varies slightly (79.5 → 80.1 dispatches/request), so that
difference does not isolate snapshot allocations. JSON POST allocation counts
remain exactly 63,279/request. Explicit application host calls remain zero.

### Small-packet controls and limits

The main small-packet controls use the same two-worker, 2 MiB initial-heap
configuration. They do not activate bulk transfers:

| Workload | Clients | Before RPS | After RPS | Change |
| --- | ---: | ---: | ---: | ---: |
| Catalog products | 32 | 19,243 | 19,040 | −1.1% |
| Catalog statistics | 32 | 30,685 | 30,788 | +0.3% |
| JSON POST | 32 | 1,215 | 1,224 | +0.7% |
| JSON POST | 128 | 1,209 | 1,207 | −0.2% |
| Gateway, 0 ms upstream | 32 | 3,824 | 3,790 | −0.9% |
| Gateway, 5 ms upstream | 32 | 3,347 | 3,329 | −0.6% |
| Gateway, 0 ms upstream | 128 | 3,379 | 3,075 | −9.0% |
| Gateway, 5 ms upstream | 128 | 3,091 | 3,080 | −0.4% |

The 128-client zero-delay gateway needs qualification. Its runs grow to 64 or
96 MiB total GC capacity, with different collection frequency and growth
timing. An additional three-round control starts both workers at 64 MiB,
keeping every run at 128 MiB total capacity. Its median is **3,426 → 3,371
RPS (−1.6%)**, with server CPU **548 → 557 µs/request**. The measured ranges
are 3,415–3,465 and 3,354–3,387 RPS. The equal-capacity result indicates a small
remaining cost; it does not erase the −9% result in the smaller-heap setting.
This is an optimization for large byte transfers, not a claim that every HTTP
application becomes faster.

Generated Wasm increases by **895 bytes**: the proxy fixture is
565,419 → 566,314 bytes; the gateway is 593,720 → 594,615. Serialized gateway
machine code is 4,960,088 → 4,968,968 bytes. Compilation still happens in a
separate process, and its memory is excluded from the serving RSS above.

Validation passes **56 distinct targeted tests**, including the existing HTTP,
async, gateway, heap, JSON/string, timer and URL checks, plus the bulk transport
and compact packet tests. The **132 timed trials complete 3,048,332 successful
requests**. Full binary payload comparisons run before and after loads; timed
loads validate status and byte counts. Rust formatting also passes.

Raw data, frozen source/binary hashes, memory controls, profiles and driver
scripts are in `target/http-bulk-copy/`. `comparison.json`, `profiles.json`,
`validation.json` and `provenance.json` summarize the evidence. The equal-capacity
controls are recorded separately from the main small-heap trials.

To repeat the updated proxy/JSON comparison and retention check, use fresh
output directories and put `oha` and `deno` on PATH (or pass their paths):

```sh
./scripts/cargo.sh build --release --locked -j 2 --features http-quickjs --bin offscript-http
python3 scripts/bench-http-workloads.py \
  --server target/release/offscript-http \
  --output target/http-bulk-copy-rerun --heaps 2 \
  --clients 32 128 --repetitions 3 --seconds 5
python3 scripts/diagnose-http-memory.py \
  --server target/release/offscript-http \
  --output target/http-bulk-copy-memory-rerun --workload proxy \
  --workers 2 --heap-mib 2 --clients 128 --requests 1000 --cycles 2 \
  --gc-policy final --allow-untracked-rust
```

## Incoming copies, output initialization and scoped locals (2026-10-25)

This pass builds on the bulk transport above with three changes:

- Incoming packet bodies retain the network's immutable Rust `Bytes` buffer.
  Streaming chunks and buffered requests no longer copy that buffer to a `Vec`
  before queueing it. The bulk path encodes only the small header and metadata,
  then initializes the GC array directly from the header and body slices. The
  former body copy into a contiguous host packet is also removed. The guest
  still receives the same owned, contiguous byte array and the packet ABI is
  unchanged. The linear fallback continues to assemble a complete packet.
- Outgoing GC arrays are copied into a newly allocated Rust vector without
  first zeroing the whole destination. The guest's emission-time snapshot is
  preserved, so application mutation cannot change already-emitted bytes.
- The generic binding pass now promotes uncaptured, unshadowed function-level
  variables even when lexical or exception scopes prevent optimizing the
  entire environment. Catch bindings, lexical scope lifetimes, captured cells
  and dynamic global lookups retain their existing behavior. This requires no
  special TypeScript annotations or application changes.

The two new host helpers, `ArrayRef::new_from_i8_slices` and
`ArrayRef::to_i8_vec`, are small extensions in the maintained Wasmtime 50 fork.
They validate packed-byte types and lengths, use the existing GC retry/rooting
machinery, and copy through checked Rust slices while collection is prohibited.
They add no unsafe Rust. Their changes are recorded in
`vendor/wasmtime/offscript.patch` and its provenance file. There are no new
guest imports, guest protocol versions or per-chunk transitions.

The declaration profile identified `__fsEvent` as the main caller of
`declare_variable`. In the updated proxy module, that function's static
declaration sites fall from **29 to 3**; **26 bindings become Wasm locals**.
Remaining captured bindings keep their cells. The same optimization applies to
eligible functions in other JavaScript and checked TypeScript programs.
It also keeps uncaptured values out of an escaping closure's scope: a callback
that needs only a request ID no longer retains all the event dispatcher's
unrelated local values through that environment.

The shared Rust network-buffer change also applies to QuickJS. Its reference
still uses its own JavaScript engine, while Offscript additionally avoids
the bulk input concatenation and outgoing zero initialization. Both engines
are remeasured using the same transport implementation for each build.

### Measured results

Three alternating-order rounds use two workers, 2 MiB initial GC capacity per
worker, HTTP/1.1 keepalive and five-second measured loads after warmup. Builds,
tests and profiling do not overlap timing. The isolated compiler exits before
serving. Values below are medians; QuickJS is the updated shared-transport
control, not the previous build's result.

| Workload | Clients | Before RPS | After RPS | Change | QuickJS after |
| --- | ---: | ---: | ---: | ---: | ---: |
| 1 MiB proxy | 32 | 720 | 866 | +20.4% | 866 |
| 1 MiB proxy | 128 | 620 | 658 | +6.0% | 777 |
| Gateway, 0 ms upstream | 32 | 3,675 | 4,153 | +13.0% | 2,037 |
| Gateway, 5 ms upstream | 32 | 3,260 | 3,397 | +4.2% | 2,037 |
| Gateway, 0 ms upstream | 128 | 3,024 | 3,278 | +8.4% | 1,986 |
| Gateway, 5 ms upstream | 128 | 3,075 | 3,334 | +8.4% | 1,948 |
| Catalog products | 32 | 19,074 | 19,844 | +4.0% | 7,895 |
| Catalog statistics | 32 | 30,829 | 33,071 | +7.3% | 9,872 |
| JSON POST | 32 | 1,222 | 1,235 | +1.1% | 907 |
| JSON POST | 128 | 1,214 | 1,228 | +1.1% | 901 |

The 32-client proxy ranges are 715–723 before and 863–883 after. Offscript
matches QuickJS's median for this workload and concurrency. At 128 clients,
the ranges are 613–622 and 656–662; Offscript still trails QuickJS. The
QuickJS proxy controls themselves improve from 850 → 866 RPS at 32 clients
and 701 → 777 at 128. These are local, closed-loop HTTP measurements, not a
claim of general engine parity.

Whole-server CPU per proxy request falls from 2.489 → 2.024 ms at 32 clients
and 2.986 → 2.801 ms at 128. This includes the Rust work outside the guest
call. The three changes are measured together; these results do not isolate
each one's contribution to throughput.

### Heap capacity controls

At 128 clients, the updated proxy grows to **16 MiB total GC capacity**, versus
32 MiB before. To separate the changes from collection frequency, another
three-round comparison starts both workers at 16 MiB, retaining 32 MiB total
capacity in every run:

| Workload | Before RPS | After RPS | Change | QuickJS after | Before / after CPU per request |
| --- | ---: | ---: | ---: | ---: | ---: |
| 1 MiB proxy, 128 clients | 611 | 726 | +18.9% | 774 | 2.990 / 2.462 ms |
| JSON POST, 128 clients | 1,352 | 1,346 | −0.4% | 895 | 1.453 / 1.452 ms |

The proxy reaches about 94% of QuickJS throughput at equal capacity. Updated
samples span 676–733 RPS, versus 611–614 before, so this control has more
variation than the main small-heap runs. The smaller heap saves memory while
more frequent collection offsets part of the execution gain.

The 128-client, zero-delay gateway also has an equal-capacity control: 64 MiB
initial capacity per worker, 128 MiB total. It improves **3,412 → 3,634 RPS
(+6.5%)**, with CPU falling **551 → 519 µs/request**. Initial heap defaults
and GC growth policy were not changed in this pass.

### Allocations, memory and profiling

Separate instrumented runs report:

| Workload | Before GC allocations/request | After | Change |
| --- | ---: | ---: | ---: |
| 1 MiB proxy | 24,295 | 18,931 | −22.1% |
| Gateway | 14,662 | 13,926 | −5.0% |
| JSON POST | 63,279 | 62,853 | −0.7% |

Numeric-box counts are essentially unchanged. Proxy event counts vary slightly
with network chunking (80.6 → 80.1 dispatches/request), so the allocation
figures include that variation. Bulk API byte counts remain about 4 MiB and
guest snapshot/staging copies about 2 MiB per request: those counters never
included the now-removed Rust body staging copies or output zero initialization.
Explicit application host calls remain zero.

Serving RSS medians from the main timed proxy runs, excluding the compiler:

| Clients | Before Wasm | After Wasm | QuickJS after | Before / after GC capacity |
| --- | ---: | ---: | ---: | ---: |
| 32 | 98.89 MiB | 96.06 MiB | 60.07 MiB | 8 / 8 MiB |
| 128 | 298.62 MiB | 268.69 MiB | 256.79 MiB | 32 / 16 MiB |

Fixed-work proxy controls make 2,000 requests each, drain tracked resources,
collect, and repeat three idle collections. At 32 clients, settled RSS is
97.45 → 88.42 MiB and live guest bytes are 317.625 → 315.281 KiB. At 128,
RSS is 311.40 → 281.21 MiB and live guest bytes are 322.875 → 320.531 KiB.
All idle live-byte readings remain identical. Request, input, fetch, I/O task,
timer and response counters drain to zero. The 20,000-request gateway control
also drains and stabilizes, with a final live set of 329.0 KiB. These ordinary
builds do not measure outstanding Rust allocator bytes, and finite controls do
not prove the absence of every possible leak.

Fresh whole-server proxy profiles at 128 clients show `declare_variable`
falling **7.93% → 1.02%** of self samples, `get_variable` **3.60% → 1.84%**,
libc `memmove` **20.85% → 15.20%**, and libc `memset` **6.02% → 4.13%**.
Selected GC forwarding/scanning/collection routines rise from about 20% to
38% of self samples. These profiles use the 2 MiB initial setting, with the
different grown capacities described above. Percentages are normalized
function-level shares, not isolated timings for the removed copies.

The proxy fixture shrinks **566,314 → 560,458 Wasm bytes**; serialized machine
code is **4,481,696 → 4,448,928 bytes**. The gateway shrinks by the same 5,856
Wasm bytes. Proxy compiler peak RSS remains about 613–615 MiB, reported
separately from serving RSS, with roughly 0.6 s frontend and 1.3 s machine-code
compilation.

All **70 targeted tests** and **156 timed trials** pass; the measured trials
complete **3,229,215 requests**. Full-byte payload checks run before/after load,
while timed requests validate status and response size. New tests cover
multi-slice initialization, empty/unaligned data, type and length rejection,
independent host/guest ownership and GC; existing tests cover mutation after
emit, traps, lexical/catch shadowing, closures, hoisting, arguments and async
lifetimes. Formatting and a dry run of the Wasmtime patch against the original
50.0.0 archive pass.

Raw reports, profiles, module comparisons and frozen source/binary hashes are
in `target/http-copy-scopes/`. Start with `comparison.json`, `modules.json`,
`profiles.json`, `validation.json` and `provenance.json`. The benchmark commands
above also reproduce this pass with fresh output directories; use
`--heaps 16 --clients 128` for the proxy equal-capacity control.

## Promise allocation and GC retention (2026-10-25)

This pass reduces the shared HTTP Promise implementation's internal allocations,
adds a per-Store GC growth target, and releases unused physical GC pages after
idle. Applications and the network transport remain the same.

Promise reactions now retain the child promise directly. Creating a `.then()`
continuation no longer creates an executor and a pair of resolver closures.
Settled promises allocate no reaction list; pending promises allocate one only
when subscribed to. Static `resolve` and `reject` use the same internal promise
allocation helper. Executor-created promises still enforce single resolution,
and thenable adoption, microtask ordering, errors, request ownership, and cycle
rejection retain their existing behavior. The shared implementation improves
both the Wasm guest and the QuickJS reference.

HTTP's automatic GC growth target is **50% below 8 MiB per Store and 65%
at or above it**, measured against live object capacity including the copying
collector's reserve. It is a heuristic, not a
maximum memory setting: allocation can still cause growth when necessary. The
underlying Wasmtime Store API retains its 50% default for other embedders. Both
`offscript serve` and `offscript-http` accept:

- `--gc-target-percent N`: 1 through 99; higher values prefer collecting over
  growing. An explicit percentage applies uniformly, overriding the automatic policy.
- `--gc-idle-ms N`: collect and discard unused GC pages after an idle period;
  default 1000, with 0 disabling maintenance.

Idle maintenance requires no active HTTP requests and no recent worker events.
It runs once per quiet period, on the owning Store thread. The periodic check
has at most one queued message per worker, and stops with the server. Actual
reclamation is Linux-only and skips raw/custom allocations and GC zeal builds.
It discards only complete unused pages of anonymous mmap-backed heaps, retains
64 KiB of allocation headroom in each semi-space, and preserves all live data,
references, logical heap capacity, and virtual address reservations. Unsupported
platforms still collect but do not discard pages. Subsequent allocation can
fault pages back in without repeating logical heap growth.

The maintained Wasmtime fork exposes `Store::set_gc_heap_target_utilization`
and `Store::reclaim_gc_heap_pages`, plus `set_gc_heap_target_utilization_above`
for the capacity-dependent policy. The discard operation does not itself run a
collection; HTTP calls `gc(None)` first. `idle_gc_reclaims` and
`idle_gc_nanoseconds` report maintenance activity. `idle_gc_discard_bytes`
counts submitted address ranges cumulatively, including pages that may already
be nonresident. It is **not** a measurement of RSS saved. Capacity counters also
remain capacities; use process RSS/PSS to measure physical memory.

### Growth target sweep

Three rotated rounds use the new allocation implementation, two workers,
2 MiB initial capacity per worker, 128 clients, and three-second loads. This
compares growth policies within the new implementation, not the old binary.
The gateway uses 5 ms upstream delays.

| GC target | Gateway RPS | Gateway RSS | Total GC capacity | Gateway p99 |
| --- | ---: | ---: | ---: | ---: |
| 50% | 3,776 | 95.86 MiB | 64 MiB | 62.00 ms |
| 65% | 3,604 | 79.88 MiB | 48 MiB | 70.27 ms |
| 80% | 3,244 | 62.46 MiB | 32 MiB | 80.49 ms |

For this 128-client gateway, the 65% target saves 16.7% of process RSS at a 4.6% throughput cost relative to
50%. The 80% target saves 34.8% but costs 14.1% of throughput. These are workload
tradeoffs, not universal optima. JSON POST medians are 1,225 / 1,227 / 1,234 RPS,
and 1 MiB proxy medians are 688 / 687 / 687 RPS for the same targets; those
workloads retain 4 and 16 MiB total GC capacity respectively. Proxy process RSS
varies even with identical GC capacity, so those RSS fluctuations cannot be
attributed to the target setting alone.

The complete sweep is archived in `target/http-gc-retention/tuning-summary.json`
and its `tuning-*/report.json` files. The candidate binary/source hashes are in
`target/http-gc-retention/candidate/hashes.json`.

A broader check rejected a uniform 65% default: the 32-client proxy retained
only 4 MiB total GC capacity and ran at 718–724 RPS, versus 867 RPS in the first
baseline round. Three explicit 50% controls retained 8 MiB and reached
873 / 916 / 913 RPS. The final automatic policy therefore preserves the 50%
target for smaller heaps and applies 65% starting at 8 MiB per Store. This
capacity-based rule contains no route, application, or concurrency special
cases. Uniform targets remain available explicitly. The rejected default's
reports and binary are preserved in `target/http-gc-retention/uniform-65/`;
the small-heap controls are in `small-heap-control-50/`.

### Final before/after comparison

Three fresh, alternating build-order rounds use two workers, 2 MiB initial GC
capacity per Wasm worker, HTTP/1.1 keepalive, and five-second measured loads
after warmup. The compiler child exits before serving. QuickJS uses the same
application, transport and updated shared Promise implementation. These are
local closed-loop measurements; values below are medians.

| Workload | Clients | Before RPS | After RPS | Change | QuickJS after |
| --- | ---: | ---: | ---: | ---: | ---: |
| Gateway, 0 ms upstream | 32 | 4,161 | 4,466 | +7.3% | 2,090 |
| Gateway, 5 ms upstream | 32 | 3,376 | 3,434 | +1.7% | 2,100 |
| Gateway, 0 ms upstream | 128 | 3,311 | 3,833 | +15.8% | 2,047 |
| Gateway, 5 ms upstream | 128 | 3,316 | 3,649 | +10.0% | 2,035 |
| JSON POST | 32 | 1,223 | 1,247 | +2.0% | 905 |
| 1 MiB proxy | 32 | 859 | 904 | +5.2% | 877 |
| JSON POST | 128 | 1,228 | 1,235 | +0.5% | 898 |
| 1 MiB proxy | 128 | 657 | 712 | +8.3% | 780 |
| Catalog products | 32 | 19,946 | 20,245 | +1.5% | 8,010 |
| Catalog statistics | 32 | 32,971 | 33,615 | +2.0% | 9,973 |

At 128 clients, zero-delay gateway p99 improves **78.02 → 67.69 ms**, delayed
gateway p99 **73.19 → 69.82 ms**, and proxy p99 **236.11 → 212.38 ms**.
The delayed gateway has a noticeable capacity-dependent spread: updated runs
span **3,311–3,734 RPS** and **32–48 MiB total GC capacity**. Its median gain is
10%, but not every run is faster. The zero-delay gateway spans 3,821–3,866 RPS,
and the 128-client proxy spans 705–713 RPS, with nonoverlapping baseline ranges.
JSON POST and catalog changes are small and should not be generalized into a
large throughput claim.

Serving RSS under continuous load is not uniformly improved:

| Workload | Clients | Before Wasm RSS | After Wasm RSS | QuickJS after RSS |
| --- | ---: | ---: | ---: | ---: |
| Gateway, 0 ms | 128 | 93.33 MiB | 94.16 MiB | 31.01 MiB |
| Gateway, 5 ms | 128 | 95.79 MiB | 80.00 MiB | 30.99 MiB |
| 1 MiB proxy | 32 | 92.35 MiB | 94.14 MiB | 66.45 MiB |
| 1 MiB proxy | 128 | 283.04 MiB | 285.31 MiB | 246.54 MiB |
| JSON POST | 128 | 26.16 MiB | 26.23 MiB | 19.23 MiB |
| Catalog statistics | 32 | 22.73 MiB | 22.89 MiB | 14.29 MiB |

The delayed gateway saves about 16.5% of loaded RSS. The large proxy's loaded
RSS is roughly unchanged; GC is only 16 MiB of its footprint. Native transport,
allocator retention, code and other runtime allocations remain outside this
GC-page change. These reports do not assign all remaining RSS to a specific
allocator or component.

Separate instrumented runs report allocations per request:

| Workload | Before | After | Change |
| --- | ---: | ---: | ---: |
| Gateway | 13,926 | 12,744 | −8.5% |
| 1 MiB proxy | 19,201 | 16,216 | −15.5% |
| JSON POST | 62,853 | 62,291 | −0.9% |

Gateway dispatches remain 7/request and JSON remains 1/request. Proxy dispatches
vary from 81.34 to 80.36/request with network chunking, so its allocation delta
includes that variation. Instrumented throughput is not mixed with timing runs.

### Repeated load, idle and reuse

The separate memory driver uses the same process for three fixed-work bursts,
128 clients and two workers. Gateway bursts each contain 5,000 requests with
5 ms upstream delays; proxy bursts each contain 1,000 one-MiB uploads/downloads.
Resources drain before three seconds of idle sampling. There is no forced
diagnostic GC. Both engines reuse client connections within each burst; the
next load-generator process opens new connections. The upstream connection
pool and application state stay in the same server process.

These are **third-burst values**, not medians from the continuous-load table:

| Workload | Old Offscript after idle | New Offscript before idle | New Offscript after idle | QuickJS after idle |
| --- | ---: | ---: | ---: | ---: |
| Gateway | 95.75 MiB | 80.04 MiB | 32.62 MiB | 31.43 MiB |
| 1 MiB proxy | 289.53 MiB | 269.98 MiB | 254.55 MiB | 250.83 MiB |

Within the updated processes, the final idle period releases **47.42 MiB** of
resident gateway memory and **15.43 MiB** of proxy memory. Logical GC capacities
stay at 48 and 16 MiB. The corresponding idle RSS gaps to QuickJS are about
3.8% and 1.5%. This closes most of the *idle* memory gap; it does not establish
QuickJS-equivalent memory use during active traffic or for arbitrary workloads.

With idle reclamation disabled on the same new binary, final idle RSS remains
97.72 MiB for the gateway and 274.09 MiB for the proxy. Each disabled process's
RSS is unchanged across its idle periods. Its gateway grows to 64 MiB of GC
capacity, so the gateway control is not an isolated same-capacity throughput
comparison. The proxy remains at 16 MiB in both configurations.

Reclamation has a measurable cold-request cost. The median first proxy request
after idle takes **5.26 ms enabled versus 3.68 ms disabled**; gateway probes take
**7.75 versus 7.56 ms**. These probes include client and connection overhead,
not just GC/page-fault time. Subsequent proxy bursts reach 673 and 685 RPS with
reclamation, versus 691 and 689 disabled. Each maintenance cycle runs only once
per worker until another application event. Across three idle periods the two
workers perform six maintenance operations, totaling 12.79 ms for the gateway
and 4.48 ms for the proxy. The ordinary continuous-load runs do not deliberately
idle and are reported separately above.

All request, input, fetch, I/O task, timer and response counters drain. All
**49 distinct targeted tests** pass; the main **120 timed trials** validate
**3,052,256 requests**. The final binary and source hashes, raw output, idle
controls and audit are in `target/http-gc-retention/`: start with
`comparison.json`, `validation.json` and `provenance.json`.

Reproduce the paired timing runs with the frozen binaries and
`target/http-gc-retention/run-comparison.py` in fresh output directories.
`scripts/bench-http-idle.py` is the reusable load/idle/reuse driver. Its
`--gc-idle-ms 0` option provides the no-reclamation control; use
`--gc-target-percent 50`, `65` or `80` for uniform growth policies. The automatic
policy is the default when the target override is omitted.

## Allocation ownership and resident memory (2026-10-25)

This pass separates allocation traffic, surviving guest objects, native live
allocations, resident GC pages, generated code, and allocator retention. The
largest proxy problem was in native HTTP buffers. The gateway also retained
unnecessary function metadata. Neither finding requires different application
source or TypeScript annotations.

### Changes

- Incoming socket reads use a 64 KiB window. This stops Hyper's adaptive body
  reads from driving large connection buffers without reducing its header limit.
  Fully consumed `Bytes` values are moved out rather than retaining empty views
  of their backing allocation, on both upload and download paths.
- The outbound Reqwest client caps Hyper's HTTP/1 read buffer at 128 KiB, above
  the existing 64 KiB guest metadata budget. A small, pinned Reqwest 0.13.5 patch
  exposes Hyper's existing setting; TLS, HTTP/2 and pooling retain their existing
  implementations. Both engines receive these transport changes.
- The generic JavaScript compiler shares up to 512 immutable literal wrappers
  and 128 ASCII character values. Canonical literal offsets are preserved;
  mutable boxed String objects are never shared. Non-ASCII indexing keeps its
  original UTF-16 behavior.
- Ordinary array-length reads avoid creating temporary property descriptors.
  Reflection still receives descriptors.
- Function property maps and constructor prototypes are created on first
  property observation or mutation. Calls alone allocate neither. Construction,
  property enumeration, replacement, deletion, descriptors, symbols, bound
  calls and escaped closures retain their existing behavior. On the current GC
  layout, an untouched function avoids seven metadata objects totaling 288 bytes;
  its 48-byte Function object still exists.

The initial heap size and GC growth/reclamation policies are unchanged. This
pass does not obtain its memory savings by reducing concurrency or disabling
keepalive.

### Native allocation evidence

Heaptrack's global peak, for 1,000 proxy requests at 128 clients:

| Profile | Total malloc heap | Socket read buffers | Everything else |
| --- | ---: | ---: | ---: |
| Baseline Offscript | 232.21 MiB | 225.80 MiB | 6.40 MiB |
| Offscript after both transport changes | 63.48 MiB | 57.25 MiB | 6.23 MiB |
| Baseline QuickJS | 254.07 MiB | 243.95 MiB | 10.12 MiB |
| QuickJS after both transport changes | 68.02 MiB | 59.12 MiB | 8.89 MiB |

These are sums of allocation stacks at the **same global peak**, not sums of
independent stack peaks. Wasm GC mappings are outside these malloc totals.
Heaptrack changes scheduling and RSS; use the uninstrumented trials below for
performance and process-memory conclusions. These transport profiles preceded
the final lazy function-map change; `experiment-stages.json` identifies each
frozen build.

### Guest allocation traffic

Separate diagnostic runs execute 500 validated requests at 128 clients, with
collection before and after. Counters include Wasmtime 50 copying-GC headers and
16-byte alignment. Host-created bulk input arrays are reported separately.

| Workload | Before guest KiB/request | After | Byte reduction | Allocation-count reduction |
| --- | ---: | ---: | ---: | ---: |
| gateway | 451.2 | 340.8 | 24.5% | 26.3% |
| json | 2,156.3 | 1,303.7 | 39.5% | 43.7% |
| catalog | 239.9 | 212.3 | 11.5% | 14.2% |
| empty | 19.2 | 16.8 | 12.4% | 13.6% |
| proxy | 2,638.7 | 2,546.9 | 3.5% | 15.3% |

The proxy additionally allocates about 2 MiB/request of host-created GC input
arrays. Its approximately 2 MiB of guest output snapshots preserve mutable-buffer
ownership semantics. Chunking varies with network scheduling, so its allocation
count is less stable than the JSON and catalog counts.

The baseline JSON parser allocated about 388 KB/request in literal wrappers and
527 KB/request in single-character String objects and their arrays. After this
pass, static-to-dynamic string conversion, ordinary object/property metadata,
argument arrays and numeric boxes are the larger remaining sites. Full rankings
are in `memory-summary.json` and the per-case `sites-*` reports.

### Uninstrumented before/after comparison

Medians of three alternating-order five-second trials after warmup. Each engine
uses two workers; Offscript uses 2 MiB initial GC capacity per worker. Clients
reuse HTTP/1.1 connections. Compilation runs in a child that exits before serving
and is excluded from serving RSS. No builds, tests or profilers run during timing.
Catalog rows and the explicitly labeled proxy row use 32 clients; other rows use 128. The full matrix also
includes 32-client JSON, proxy and gateway runs.

QuickJS uses its native JSON/string implementations and the **updated transport**.
RSS is sampled immediately after load; GC capacity is not a process-memory limit.

| Workload | Before Offscript RPS | After Offscript RPS | QuickJS RPS | Before Offscript RSS | After Offscript RSS | QuickJS RSS |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Gateway, no upstream delay | 3,766 | 4,060 | 2,026 | 91.96 MiB | 61.31 MiB | 30.69 MiB |
| Gateway, 5 ms upstream delay | 3,678 | 4,048 | 2,037 | 79.56 MiB | 63.30 MiB | 30.41 MiB |
| 1 MiB proxy, 128 clients | 703 | 695 | 715 | 274.36 MiB | 116.89 MiB | 85.71 MiB |
| 1 MiB proxy, 32 clients | 904 | 815 | 749 | 95.44 MiB | 46.11 MiB | 30.99 MiB |
| JSON POST | 1,236 | 1,379 | 905 | 26.21 MiB | 26.07 MiB | 18.69 MiB |
| Catalog products | 19,996 | 21,464 | 7,946 | 22.70 MiB | 22.39 MiB | 13.90 MiB |
| Catalog statistics | 33,788 | 35,234 | 9,985 | 22.75 MiB | 22.42 MiB | 13.79 MiB |

The buffer reduction has a measurable throughput cost for the proxy. At 32
clients it costs Offscript 9.8% and QuickJS 14.3%; at 128 clients the costs are
1.2% and 8.8%, respectively. This is a memory/throughput tradeoff shared by the
transport. JSON improves 11.6–11.9%, catalog 4.3–7.3%, and gateway 0.7–10.1%.

For the 0 ms delayed, 128-client gateway, baseline GC capacity spans 48–64 MiB across rounds; the updated build stays at 32 MiB. Its RPS ranges are 3,756–3,811 before and 3,746–4,108 after. GC growth decisions explain some run-to-run variation; the medians are not precise predictions for arbitrary sustained traffic.

For the 5 ms delayed, 128-client gateway, baseline GC capacity spans 32–64 MiB across rounds; the updated build stays at 32 MiB. Its RPS ranges are 3,065–3,705 before and 3,948–4,087 after. GC growth decisions explain some run-to-run variation; the medians are not precise predictions for arbitrary sustained traffic.


### Where the remaining memory goes

Independent diagnostic-allocator runs with 5,000 requests sample Linux `smaps`
and present pages in each GC/linear-memory mapping. These samples are for
attribution, not throughput comparison. Mapping scans and RSS are sequential,
so their totals can differ slightly.

| Workload | Final Offscript peak sampled RSS | Resident GC | Generated code + adjacent read-only pages | Other anonymous | File-backed | QuickJS peak sampled RSS |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| gateway | 55.23 MiB | 24.00 MiB | 4.71 MiB | 12.84 MiB | 13.57 MiB | 30.64 MiB |
| proxy | 116.20 MiB | 16.00 MiB | 4.25 MiB | 82.23 MiB | 13.60 MiB | 94.75 MiB |
| json | 27.58 MiB | 4.00 MiB | 4.25 MiB | 5.36 MiB | 13.86 MiB | 18.95 MiB |
| catalog | 26.71 MiB | 4.00 MiB | 4.25 MiB | 4.85 MiB | 13.50 MiB | 16.65 MiB |
| empty | 27.00 MiB | 4.00 MiB | 4.11 MiB | 5.28 MiB | 13.50 MiB | 16.45 MiB |

Each Wasm row also has about 0.11 MiB of resident linear-memory pages. The code
column includes anonymous executable mappings and contiguous read-only image
pages; kernel executable mappings are excluded. For the empty handler, that is
3.07 MiB of executable code plus 1.05 MiB of adjacent read-only data. Other
anonymous pages include native live allocations, allocator caches/fragmentation,
stacks and runtime metadata; they are **not all live Rust allocations**. The
diagnostic Rust allocator excludes direct C allocations and mappings. Heaptrack
supplies the complementary native-allocation view.

The final drained guest live sets range from about 144 to 160 KiB across both
Stores, versus 313–335 KiB before. QuickJS reports about 592–635 KiB after GC,
including its bytecode and other runtime tables. These are not interchangeable
engine-footprint totals: Wasmtime-generated code is outside the GC heap.

A per-Store census during gateway traffic found property maps, property records
and entry arrays dominating the surviving objects. The pre-lazy-prototype sample
peaked at 5.73 MiB live in one Store; the final sample peaked at 3.60 MiB. These
are observed maxima from different GC schedules, not matched snapshots or a
simultaneous total across workers. Every census includes active-request/fetch
counts and canonical type aliases for inspection.

QuickJS-equivalent memory is **not established for every workload**. The small
handlers still pay roughly 4 MiB of touched GC capacity plus 4 MiB of generated
code and adjacent read-only image pages. Allocation traffic can fall while that
RSS floor stays unchanged. The gateway still has a large live graph of properties, variables and continuations;
the proxy still needs bounded buffers and ownership-preserving payload copies.
The next data-supported targets are smaller property/closure representations,
fewer static-to-dynamic string conversions and numeric boxes, and reducing the
generated-code/initial-heap floor without undoing throughput gains.

### Validation and reproduction

The final source passed **106 targeted tests**. The timed comparison completed **120 trials** and **3,144,009 validated requests**. Resource counters drained; source/binary hashes and the unchanged user `app.js` were checked. These finite runs do not prove absence of all possible leaks. The HTTP-only feature build and formatting checks also passed.


Build the diagnostic binary separately from the timed binary:

```sh
./scripts/cargo.sh build --release --locked -j 2 \
  --features http-memory-diagnostics,http-quickjs --bin offscript-http
python3 scripts/profile-http-memory.py --workload gateway --clients 128 \
  --requests 500 --allocation-sites --output target/my-gateway-sites \
  --oha /path/to/oha --deno /path/to/deno
python3 scripts/profile-http-memory.py --workload proxy --clients 128 \
  --requests 5000 --engine quickjs --output target/my-quickjs-memory \
  --oha /path/to/oha --deno /path/to/deno
```

Omit `--allocation-sites` for resident-page attribution without guest counters.
For live type censuses, set both `OFFSCRIPT_HTTP_GC_TRACE=1` and
`OFFSCRIPT_HTTP_GC_CENSUS=1` and use `--allocation-sites` to export type names.
Never use these instrumented runs for performance claims. The shared profiler
validates full response bytes before load, status/byte counts during load, and
drained resource gauges before forced collection. The idle-only diagnostic GC
endpoint now also reports QuickJS's own memory statistics.

All raw reports, native peak stacks, complete census logs, source snapshots and
hashes are in `target/http-memory-attribution/`. Start with `comparison.json`,
`memory-summary.json`, `validation.json`, `provenance.json` and
`experiment-stages.json`. The archived `run-measurement.py` reruns the three
timing rounds; `profile-cases.py`, `native-profile.py` and `summarize-memory.py`
reproduce the independent attribution experiments. Use fresh output directories.
The Reqwest and Wasmtime forks include checked patch/provenance files.


### Allocation reduction checkpoint (2026-10-25)

The active target remains QuickJS memory parity across the HTTP matrix without
losing the performance of the previous shipping build. This checkpoint does
**not** meet that target. Evidence and frozen sources are in
`target/http-memory-parity/`; `checkpoint.json` records provenance, limitations,
and the remaining work.

The runtime now stores captured binding names directly in their cells and
binding arrays directly in scopes. Arrays and native promises defer their own
property maps until needed; inherited reads and identity hashing retain their
semantics. Computed integers 0–255 share a bounded immutable Number table, while
negative zero, fractions, nonfinite and out-of-range values retain their values.
Indexed ASCII characters use shared dynamic string primitives, avoiding a
second conversion allocation. Boxed JS objects retain distinct identity.

Linux isolated compilation now writes to a sealed memfd, which Wasmtime maps
directly. Seals prevent writes and resizing for the module lifetime. This avoids
the parent's serialized-module buffer; it did not materially reduce the small
handler RSS floor in screening. Memfd backing pages are still real memory and
must not be treated as free merely because they are file mappings.

Diagnostic counters now also record callers of shared allocation helpers.
For fixed batches of 1,000 requests, guest allocation traffic compared with the
previous shipping implementation was:

| Workload | Before bytes/request | After bytes/request | Bytes change | Object count change |
|---|---:|---:|---:|---:|
| gateway | 348,929 | 253,601 | -27.3% | -30.8% |
| json | 1,335,024 | 998,332 | -25.2% | -29.2% |
| catalog | 217,360 | 160,460 | -26.2% | -33.0% |
| empty | 17,184 | 13,708 | -20.2% | -22.1% |
| proxy | 2,608,023 | 2,496,805 | -4.3% | -25.0% |

These are allocation traffic counters, not retained heap or RSS. The production
build was screened separately with two workers, reused HTTP connections, isolated
compilation, 2 MiB initial heaps and native QuickJS JSON. The following are one
three-second trial per configuration, so they do not establish the repeated-run
performance acceptance criterion:

| Workload | Clients | Offscript RPS | QuickJS RPS | Offscript RSS MiB | QuickJS RSS MiB |
|---|---:|---:|---:|---:|---:|
| products | 32 | 21,561 | 7,996 | 23.38 | 13.96 |
| stats | 32 | 36,014 | 10,006 | 23.36 | 14.88 |
| json | 32 | 1,373 | 911 | 23.39 | 14.66 |
| proxy | 32 | 806 | 726 | 40.50 | 30.00 |
| json | 128 | 1,370 | 899 | 25.22 | 18.26 |
| proxy | 128 | 693 | 708 | 104.27 | 88.19 |
| gateway 0 ms | 32 | 4,759 | 2,076 | 29.54 | 18.14 |
| gateway 5 ms | 32 | 3,531 | 2,093 | 30.50 | 18.59 |
| gateway 0 ms | 128 | 4,308 | 1,925 | 60.54 | 30.37 |
| gateway 5 ms | 128 | 4,321 | 2,043 | 64.07 | 29.05 |

The 1 MiB heap still reduced JSON throughput by about 6%; keep the 2 MiB
benchmark setting. A low RSS outlier in the 1 MiB/32-client JSON sample is not
parity evidence. All 30 screening trials validated responses, totaling 554,208
requests. The final targeted test set passed 77 tests, including the additional
lazy-map case; corrected development failures remain in the archive. The earlier
sealed-file unit test also passed. Runtime sources match the frozen production
binary, SHA256 `7f4b978feb410833e7a35912577f12122fb425eed06ffac83bc42345736b69ee`.
The fixed-work allocation profiles used the same runtime code in an HTTP-only
build; Rust live-allocation counters were unavailable in that build, so a printed
zero in those historical profile logs is not a memory measurement.

The caller counters expose 215 full `arguments` objects per gateway request and
497 per JSON request. Ordinary `arguments.length` and indexed reads in standard
library methods pay for an Object, PropertyMap and descriptors. Compact or lazy
arguments storage is a source-general target; it must preserve identity,
prototype getters, mutations, escaping arguments and backing-buffer ownership.
The proxy still allocates about 2 MiB/request just for outgoing snapshots.
A copy-on-write ByteBuffer owner could retain immutable snapshots and copy only
on later mutation, while keeping all view aliases consistent. Detailed audit
notes for these next steps are saved in `next-arguments.txt` and
`next-copy-on-write.txt`. Neither change is implemented at this checkpoint.

Property descriptors/maps and the fixed generated-code/native-host footprint
remain separate targets. Smaller transient allocation totals alone have not
removed those costs. The parity goal remains active.


### Compact arguments and shared byte snapshots (2026-10-25)

This checkpoint improves throughput and streaming memory, but **does not meet
QuickJS memory parity**. The original goal baseline remains binary SHA256
`c3e0a20e6a3bcb95562e29af55ca35d9826d2ca9fe1a8f7a562b97ae0140fcd9`.
The tested HTTP candidate is `f7d2f45ba6239d104a40235311db2745935367b0348ebf7723cf9cfb1087a226`;
its source and the updated general CLI are frozen in
`target/http-memory-parity/cow/`.

Arguments objects now keep a private reference-array snapshot and read ordinary
indices/length directly. Reflection, mutation, inherited fallback and identity
hashing use a lazily materialized property map on the same object. Saved arguments
remain independent of native call-buffer reuse. This is a general JS runtime
change; it requires no application annotations. Existing unmapped arguments
semantics remain; this does not add missing strict `callee` or iterator features.

ByteBuffer views now share a writable owner. Bulk output retains the backing
array and byte range; a later write detaches that owner once, preserving every
JS view alias and the previously emitted contents. A view smaller than half its
backing array copies instead, bounding retention amplification. Raw internal
arrays also copy. The host checks bounded ranges and produces owned vectors;
no borrowed moving-GC pointer escapes the Store, and no application imports were
added. Bulk ABI version 2 adds offset/length; version 1 and linear fallback still
work, with the same logical packet limits and trap/root cleanup.

Fixed batches of 1,000 requests isolated the allocation effects. Compact arguments
reduced guest bytes/request by 9–19% for JSON, gateway, catalog and empty handlers,
and 3.6% for the proxy. The following snapshot change reduced proxy guest traffic
from **2,407,751 to 309,379 bytes/request (87.2%)**. Host-created input arrays still
accounted for about 2,097,353 bytes/request. Including those inputs, the reduction
is about 46.6%, not 87%. Smaller workloads add only 64–256 bytes/request for owners.
There were no detach copies in the pass-through proxy profile. These profiles are
allocation evidence, not timing measurements. Their earlier binary has identical
runtime source to the timed build; only test code differs, verified in
`cow-profile-runtime-equivalence.json`.

The timing comparison used three alternating-order rounds, five seconds after
warmup, fresh processes, two workers, 2 MiB initial heaps per Store, HTTP/1.1
keepalive, separate CPU masks, and the same QuickJS program with native JSON.
Compilation ran in a child that exited before serving. No builds, tests or
profilers overlapped the timed samples. All **90 trials / 2,883,560 requests**
validated successfully. Values below are medians; RSS is the highest sampled
`smaps_rollup` resident total during each trial, in MiB.

| Workload | Clients | Baseline RPS | New RPS | QuickJS RPS | Baseline RSS | New RSS | QuickJS RSS |
|---|---:|---:|---:|---:|---:|---:|---:|
| products | 32 | 21,459 | 24,057 | 8,024 | 22.39 | 22.46 | 14.33 |
| stats | 32 | 35,155 | 38,615 | 9,981 | 22.63 | 22.25 | 14.44 |
| json | 32 | 1,389 | 1,441 | 911 | 22.65 | 22.68 | 15.49 |
| json | 128 | 1,369 | 1,420 | 898 | 26.16 | 25.92 | 19.48 |
| proxy | 32 | 818 | 992 | 735 | 45.23 | 42.66 | 34.93 |
| proxy | 128 | 689 | 755 | 711 | 113.74 | 102.52 | 94.39 |
| gateway 0 ms | 32 | 4,576 | 5,140 | 2,080 | 30.54 | 30.45 | 18.24 |
| gateway 5 ms | 32 | 3,470 | 3,630 | 2,095 | 30.92 | 30.87 | 19.39 |
| gateway 0 ms | 128 | 4,074 | 4,710 | 2,043 | 61.38 | 60.99 | 30.75 |
| gateway 5 ms | 128 | 4,029 | 4,620 | 2,041 | 64.06 | 57.09 | 30.89 |

Median throughput improved 3.7–21.3% and median p99 latency improved in every case.
Small-handler RSS is largely unchanged. The 128-client delayed gateway's new RSS
ranged from 56.93 to 63.21 MiB, so its median saving is not a fixed guarantee.
The new 128-client proxy ranged from 101.50 to 102.70 MiB. Full latency, CPU and
RSS ranges are in `cow-comparison.json`; `compare-cow.py` and
`summarize-cow-comparison.py` reproduce the experiment with fresh output paths.

Memory accounting now uses `smaps_rollup` for both engines, retaining the faster
but approximate VmRSS/VmHWM counters alongside it. The POST/proxy driver now also
samples while load is active. Brief spikes between samples may still be missed;
this is not an exact instantaneous high-water mark.

A separate profiler mode (`--defer-initial-gc`) records residency before the first
GC/census call. It captures page-presence bits, then identifies guest ranges after
collection while checking stable VMA bounds. It includes file-backed initial
linear pages and counts memfd backing as real memory. In a 1,000-request,
128-client catalog sample, Offscript's 23.45 MiB consisted of 4.00 MiB GC pages,
0.11 MiB linear pages, 3.43 MiB compiled module/metadata, 9.38 MiB native binary
mappings, 4.12 MiB other anonymous/heap/stack pages, and 2.41 MiB libraries.
QuickJS totaled 15.77 MiB: 8.25 MiB native binary mappings, 5.16 MiB anonymous/heap/
stack pages and 2.36 MiB libraries. The corresponding proxy sample used 8 MiB of
GC pages, and its other anonymous memory was lower than QuickJS's (72.96 vs
76.76 MiB). These are separate residency attribution runs during build work,
not the timed medians or parity proof; see `cow-pilot-residency-breakdown.json`.

All 54 targeted runtime/HTTP tests passed, including ownership/copy bounds,
aliasing, retained views across GC, async cancellation, old ABI compatibility,
logical packet limits, streaming and keepalive. Earlier compact-arguments semantic
checks also passed. The Wasmtime patch/provenance reconstruction and formatting
checks passed. The checked-in runtime changes preserve normal JS application code.

Remaining targets include the serving process's unnecessary compiler initialization,
the compiled module's fixed footprint, and the active gateway object/closure graph.
Allocation reductions alone have not removed those costs. The parity goal remains
active; the old baseline must remain the performance reference.

### Serving engine and suspended-request attribution (2026-10-25)

The isolated serving process now uses `Config::enable_compiler(false)` after
applying compiler-related configuration. The compiler child and paths that accept
raw Wasm still use a compiler. A unit test verifies serialized GC code execution,
collection, rejection of raw compilation in the serving engine, and epoch deadlines.

The frozen `precompiled-engine/` HTTP binary is
`457490117fe0a1f14f4e8ba2478c6e0b1204d0aa3b8b47bbdebb5ab25b038be7`.
Production-residency profiles (1,000 requests, before diagnostic collection)
reduced catalog RSS from 23.65 to 22.53 MiB and empty-handler RSS from 22.40 to
21.46 MiB. Most of the difference is fewer touched native-executable pages;
compiled-module and GC-page totals remain unchanged. Other anonymous memory
actually rose in those samples. These profiles ran during build work and are
attribution evidence, not timing results or proof of a deterministic RSS saving.

Three alternating-order, eight-second controls followed the initial screening.
All 27 trials / 401,627 requests validated, with no build/profiler overlap.
Two workers, 128 clients, 2 MiB initial heaps, and the same programs/transport were
used. Median sampled RSS is in MiB; the comparison here is against the preceding
COW checkpoint, not the original performance baseline.

| Workload | COW RPS | Compiler-off RPS | QuickJS RPS | COW RSS | Compiler-off RSS | QuickJS RSS |
|---|---:|---:|---:|---:|---:|---:|
| JSON | 1,405 | 1,412 | 895 | 26.23 | 25.24 | 18.73 |
| 1 MiB proxy | 688 | 709 | 684 | 101.31 | 98.50 | 91.53 |
| gateway, 5 ms | 4,550 | 4,441 | 1,895 | 63.53 | 62.61 | 32.71 |

The gateway median fell 2.4%; its COW range was 4,302–4,579 RPS and compiler-off
range 4,395–4,508. This is a modest footprint change, not evidence of a universal
speedup or completed parity. Full timings and CPU/latency ranges are in
`target/http-memory-parity/engine-control-comparison.json`.

An ignored unit diagnostic also holds the unchanged gateway at dispatch
boundaries, with two identical workers and identical packets for each engine.
Both upstream fetches stay pending, GC measures the rooted guest graph, then
fixture responses are supplied and every final JSON response is checked. It
does not relax the live server's idle-only diagnostic admission rules. Sockets,
native queues, code mappings and actual timer delivery are outside this test.

At 128 requests, the original pending-only census found 2,878,944 additional
live guest bytes in Offscript (22,492 per request), versus 2,238,506 in QuickJS
(17,488 per request), after subtracting each initialized baseline. Offscript's
increment comprised about 158 property descriptors, 70 variable cells, 34
functions and 37 property maps per request. Property descriptors/maps/their
entry arrays alone used about 8,886 bytes per request. Completing the batch
left only 6,272 additional bytes in Offscript and 8,666 in QuickJS. This is evidence
of expensive active state, not a process-memory comparison or a leak proof.
QuickJS's baseline includes bytecode; Offscript's compiled code is outside its GC
heap. See `pending-gateway-census-summary.json` for all concurrency levels.

A separate natural-GC trace recorded 87 collections. Its largest observed
single-Store live heap contained 57,920 objects in 2,276,608 bytes: the 16-byte
headers alone occupy at least 926,720 bytes (40.7%), before array-length fields
or alignment padding. Property descriptors, backing arrays, maps and ordinary
object wrappers together account for 952,176 bytes (41.8%). This is one Store
at one collection, not a simultaneous two-worker maximum; trace request/fetch
gauges are server totals. The trace perturbs scheduling and supplies no timing
evidence. Raw types and counts are in
`engine-gateway-natural-census/census-summary.json`.

These results support reducing object count and descriptor/closure overhead.
Retained GC capacity amplifies the cost, but is not its only source. Generated
code and the native runtime also create a fixed footprint that allocation-rate
improvements alone cannot remove. The memory-parity goal remains active.

### String lengths and unread argument snapshots (2026-10-25)

Two further general compiler changes reduce allocations without changing the
application. With string optimization enabled, dynamic string primitives cache
their immutable boxed length. The extra nullable reference fits in the existing
32-byte allocation; it has the string's lifetime rather than a global cache.
Wasm validation enforces immutable data/length fields. A counted execution test
checks that 1,000 reads of length 300 allocate one Number, versus 1,000 without
the optimization, and another 1,000 reads after GC allocate zero.

The binding optimizer's lexical/catch fallback now omits an unread `arguments`
binding. It previously retained a snapshot even though its existing analysis
already proved the binding unused. Observed/assigned arguments, suspended
functions and unfamiliar scope exposure keep their existing path. Regression
tests exercise escaping closures, catch shadowing, mutation, independent nested
arguments and collection with small heaps. This removes both transient wrappers
and references to functions/packets retained through otherwise-unused snapshots.

Fixed-work profiles separate the two changes. Length caching alone removes
39,296 bytes per JSON request: Number allocation falls from 114,716 to 75,420
bytes/request. Other workloads change little. The subsequent binding change
removes 89 calls to `declare_arguments` per JSON request, 85 per gateway request,
20 per catalog request, five per empty request, and about 306 per proxy request.
These caller counts exclude ordinary optimized functions that already construct
an observed arguments object directly.

| Workload | COW guest bytes/request | Combined guest bytes/request | Reduction |
|---|---:|---:|---:|
| JSON | 906,556 | 858,716 | 5.3% |
| gateway | 205,761 | 197,603 | 4.0% |
| catalog | 139,292 | 137,372 | 1.4% |
| empty | 11,676 | 11,196 | 4.1% |
| 1 MiB proxy | 309,379 | 280,163 | 9.4% |

The proxy still creates about 2,097,000 bytes/request of guest input arrays from
the host, excluded from the guest-site column above. Including those inputs,
its overall allocation reduction is only about 1.2%. Chunk boundaries differ
slightly between runs. These are 1,000-request instrumented profiles during
build work, not timing or RSS comparisons. See `string-length-allocation-comparison.json`
and `fallback-allocation-comparison.json`.

The expanded staged census first holds both gateway fetches pending, then
delivers every left response before the right responses. At 128 requests,
unused-arguments elimination reduces pending live bytes from 3,038,848 to
2,897,344 across two Stores, including the initialized baseline. Subtracting
that baseline gives exactly 1,104 bytes saved per request: seven argument
wrappers, seven backing arrays, seven variable cells, six functions and the
144-byte incoming packet allocation. Two additional startup snapshots also
disappear. Halfway through `Promise.all`, live bytes fall from 2,606,912 to
2,502,272. QuickJS's corresponding total live figures are 2,860,972 pending and
2,454,684 halfway, but include bytecode in its initialized baseline. These are
guest graph measurements, not total engine footprints. All responses validate
and both engines return close to their initialized live state after completion.

The frozen HTTP build is
`ba96e221c4ae255e6ff11b7cd8e554a08b5c1576813498097d5811eb4520151b`;
the unified CLI is
`bce70b4655e04176f3c31a958b0f4f3c586e5ba5880418bb403f4d65c4460309`.
Both are in `target/http-memory-parity/fallback-arguments/` with source hashes.
All 24 unit tests and 35 integration tests pass, plus the ignored staged census,
native/JS CLI smoke checks, and formatting. The integration tests are the
unchanged test modules combined into one Rust harness linked against Cargo's
release library; `memory-integration-results.json` records commands and hashes.
The separate initial per-file linking attempt was stopped and supplies no
validation result. Root `app.js` remains unchanged.

The final comparison completed **90 trials / 2,787,655 validated requests** in
three alternating-order rounds, five seconds after warmup, fresh processes, two
workers, 2 MiB initial heaps, the same keepalive/CPU masks, and native QuickJS JSON.
No builds, tests or profilers overlapped timing. Compilation ran in a child that
exited before serving. These are medians of sampled peak `smaps_rollup` RSS in MiB.
The baseline is the original frozen `c3e0a20…` build: results include all changes
since that starting point, including the earlier argument storage and byte snapshots.
They do not isolate the runtime effect of the last two compiler changes.

| Workload | Clients | Baseline RPS | Current RPS | QuickJS RPS | Baseline RSS | Current RSS | QuickJS RSS |
|---|---:|---:|---:|---:|---:|---:|---:|
| products | 32 | 20,581 | 23,094 | 7,624 | 22.36 | 22.01 | 15.17 |
| stats | 32 | 34,113 | 38,021 | 9,758 | 22.43 | 21.94 | 15.20 |
| json | 32 | 1,363 | 1,403 | 887 | 22.41 | 22.25 | 16.27 |
| json | 128 | 1,345 | 1,410 | 880 | 26.41 | 26.09 | 20.06 |
| proxy | 32 | 795 | 994 | 706 | 45.62 | 42.12 | 35.19 |
| proxy | 128 | 648 | 730 | 663 | 114.49 | 106.49 | 92.05 |
| gateway 0 ms | 32 | 4,353 | 5,041 | 2,037 | 29.93 | 29.69 | 19.34 |
| gateway 5 ms | 32 | 2,982 | 3,243 | 2,042 | 31.00 | 30.66 | 20.29 |
| gateway 0 ms | 128 | 3,950 | 4,606 | 1,940 | 61.60 | 61.39 | 31.07 |
| gateway 5 ms | 128 | 3,926 | 4,495 | 1,950 | 63.48 | 54.77 | 33.98 |

Median throughput improved 2.9–25.0%, and median p99 improved in all ten cases.
Small-handler RSS barely changed. The 128-client zero-delay gateway ranged from
53.34 to 62.06 MiB; total GC capacity at those RSS samples was 24 or 32 MiB. The
delayed gateway ranged from 54.20 to 54.91 MiB with 24 MiB total GC capacity. The
128-client proxy ranged from 102.00 to 106.73 MiB with 8 or 12 MiB GC capacity.
Those capacities are not measured resident GC pages or live bytes; native buffers
and mappings also contribute to RSS. This demonstrates why a small allocation
saving can produce an uneven process-memory change. The raw ranges, CPU, latency
and capacities are in `fallback-comparison.json` and `fallback-peak-capacities.json`.

Remaining allocation sites include internal `JSArgs` buffers (61,216 bytes per
gateway request and 189,408 per JSON request), string payloads and conversions,
and property/closure metadata. Generic `array_set_length` allocates and copies
an exact-size backing array even when called repeatedly by push/pop operations.
Any capacity-reuse optimization must clear truncated references, preserve logical
length and argument snapshots, and bound retained spare capacity.

Dynamic strings currently store each UTF-16 unit in an `i32` array. The pinned
QuickJS source (`rquickjs-sys 0.14.0`, `quickjs.c`, `JSString` and
`js_alloc_string_rt`) instead uses 8-bit or 16-bit character storage. Offscript thus
uses 2–4 times the payload space for these dynamic characters, excluding headers.
Packed string storage is another general target; BigInt digits share `I32Array`
today and must retain their full precision if string arrays are packed.

Length caching retains one non-pooled Number with each sufficiently long-lived
string whose length is read; the field itself adds no allocated bytes. This is
a bounded per-string tradeoff, not a guarantee of lower live memory for every
possible workload. No global cache was added.

**QuickJS process-memory parity is not achieved.** The strongest next targets
are compact property/closure storage, fewer internal call buffers, bounded array
capacity reuse, and compact dynamic strings. Fixed generated-code and initial
GC-space costs remain relevant for small handlers. The goal stays active.


### Compact ordinary property storage (2026-10-25)

The next change targets the live property graph measured above. Ordinary named
properties share immutable, module-local layouts and store private values in a
GC array, instead of allocating one `Property` descriptor per field. The
original object and property-map identities stay intact. Accessors, symbols,
deletion of existing properties, descriptor operations, unknown dynamic names,
and large objects use the descriptor representation. Materialization happens in
the same map. Copying compact objects shares the layout and copies their values;
it does not materialize or alias the source's mutable storage.

`JavascriptOptions::optimize_properties` enables this for ordinary JavaScript by
default. The layout cache admits at most 512 transitions per Wasm instance, each
with at most 16 fields. It does not evict or grow without bound; further layouts
fall back. The persistent REPL disables it because cells use separate compiled
modules. This is independent of TypeScript annotations and of GC policy.

There is a cost: the initial implementation expands `PropertyMap` from 48 to 64
allocated bytes, and retains bounded layout metadata. The figures below include
those costs, rather than counting only eliminated descriptors. In an A/B test of
1,000 three-field objects using the new map layout in both modes, incremental
live bytes after GC fell from 228,032 to 132,224. This synthetic comparison is
against optimization disabled, not the original 48-byte map implementation.

The staged gateway diagnostic used the unchanged application, two workers, and
identical packets for both engines. These are additional live bytes after
subtracting each engine's initialized baseline, not RSS or retained capacity:

| Clients / stage | Previous Offscript | Compact Offscript | QuickJS |
|---|---:|---:|---:|
| 32 / both fetches pending | 678,560 | 536,336 | 565,154 |
| 32 / one upstream complete | 581,472 | 461,200 | 464,002 |
| 128 / both fetches pending | 2,737,632 | 2,136,320 | 2,238,506 |
| 128 / one upstream complete | 2,342,560 | 1,823,104 | 1,832,218 |

At 128 pending requests, the total property-descriptor count fell from 20,862 to
1,054, and descriptor bytes from 667,584 to 33,728. Map bytes rose from 234,528 to
312,704, while descriptor-entry arrays fell from 270,752 to 8,544 bytes. Private
value arrays share a canonical Wasm type with argument/general arrays, so the
census cannot attribute that combined type solely to property values. The total
live-graph comparison does include them.

The initialized Offscript graph rose from 159,712 to 177,984 bytes. After the 128
requests drained, it was 203,040 bytes, versus 165,984 previously; layout warming
adds retained metadata. This bounded startup cost can outweigh savings for very
small graphs. QuickJS's baseline includes bytecode whereas Offscript's GC graph
excludes compiled machine code, so neither the total graph nor the incremental
comparison establishes process-memory parity.

Artifacts: `target/http-memory-parity/compact-v2-pending-comparison.json`,
`pending-gateway-compact-v2.json`, and `compact-live-graph.log`. The final
presence-check revision reproduces these live-graph totals.


The first compact candidate increased JSON allocation traffic by 2.5%:
`Object.defineProperty` materialized its descriptor input merely to test whether
`get`, `set`, `writable` or `value` existed. The final revision uses a presence
lookup that neither creates descriptors nor invokes getters. It also writes
eligible ordinary data descriptors directly into compact storage, avoiding a
temporary internal descriptor. Coercion/accessor fallbacks preserve their
existing order; defining an own data property bypasses an inherited setter.
Deleting an absent compact key leaves the representation compact.

Fixed-work profiles (1,000 requests, 128 clients, two workers) give these guest
allocation totals. These include headers/alignment and are allocation traffic,
not live bytes or RSS:

| Workload | Previous bytes/request | Compact bytes/request | Reduction |
|---|---:|---:|---:|
| json | 858,716 | 816,288 | 4.9% |
| gateway | 197,603 | 182,892 | 7.4% |
| catalog | 137,372 | 135,678 | 1.2% |
| empty | 11,196 | 9,678 | 13.6% |
| proxy | 280,163 | 262,307 | 6.4% |

The proxy additionally allocates about 2.10 MB/request of host-created GC input
buffers. Counting those, its total reduction is under 1%; the guest-only
percentage must not be presented as a whole-workload saving.

The final HTTP binary is frozen in `compact-properties-v2/`, SHA256
`0d1075429019cdd4ec5814baa2a9d15f7a800a799f166dc8ea5a84d965cc6e2c`.
The CLI SHA256 is
`314b0a1a1769d4fd2b16e8c1c850fe2bac78acb83efde3250008faa9f06750c2`.
All 27 unit and 61 selected existing integration tests passed, plus the explicit
staged census, CLI JS/native checks and formatting check. The integration tests
cover descriptors, prototype walks, identity/churn, receivers, lazy metadata,
strings, collections, native records, HTTP async/bytes/URLs and persistent REPL
cells. Tests also exercise disabled optimizations, bounded cache exhaustion,
forced GC and the representation's net live-graph size.

Three rotated-order rounds compared the original frozen performance baseline,
the immediately preceding `fallback-arguments` build, the compact build, and
QuickJS. All 120 trials / 4,131,640 timed requests validated. Each trial used a
fresh process, two workers, HTTP/1.1 keepalive and five seconds after warmup.
Compilation was isolated in a child that exited before serving; builds, tests
and profilers did not overlap timed runs. RSS below is the median of each run's
highest smaps_rollup sample, in MiB. “Previous” means the immediately preceding
build, not the original performance baseline.

| Workload / clients | Previous RPS | Compact RPS | QuickJS RPS | Previous RSS | Compact RSS | QuickJS RSS |
|---|---:|---:|---:|---:|---:|---:|
| gateway / 32 / 0 ms | 5,260 | 5,125 | 2,096 | 29.21 | 29.01 | 18.04 |
| gateway / 32 / 5 ms | 3,629 | 3,539 | 2,107 | 29.86 | 29.69 | 19.18 |
| gateway / 128 / 0 ms | 4,795 | 4,571 | 2,043 | 58.46 | 44.50 | 30.27 |
| gateway / 128 / 5 ms | 4,648 | 4,567 | 2,043 | 55.13 | 47.05 | 31.68 |
| json / 32 | 1,447 | 1,411 | 905 | 21.05 | 20.96 | 14.88 |
| json / 128 | 1,434 | 1,402 | 905 | 25.33 | 25.09 | 19.52 |
| products / 32 | 23,961 | 23,007 | 7,978 | 20.89 | 21.04 | 14.01 |
| proxy / 32 | 968 | 1,025 | 741 | 40.48 | 41.51 | 34.37 |
| proxy / 128 | 754 | 764 | 710 | 101.16 | 101.84 | 94.19 |
| stats / 32 | 39,161 | 38,075 | 9,919 | 21.11 | 21.00 | 13.80 |

At 128 gateway clients, every compact trial peaked at 16 MiB total GC capacity,
versus 24–32 MiB previously. The GC policy was unchanged. Capacity is not RSS;
this is the measured capacity step accompanying the smaller live graph. Smaller
workloads gained little RSS, and proxy RSS rose slightly relative to the preceding
build. All median throughputs exceed the original baseline by 1.3–27.2%, but most
are 1.7–4.7% below the preceding build. The five-second JSON p99 samples are noisy
and are not evidence that the no-regression criterion has been met.

Separate production-residency profiles ran 1,000 requests at 128 clients with
idle GC disabled, capturing page presence after draining and before any explicit
GC/census. No build/test/timing benchmark overlapped these profiles. Their
categories explain retained pages under that protocol, not peak steady-state
memory in the table above:

| Workload | Offscript resident GC | Offscript compiled mappings | Offscript other anonymous | QuickJS other anonymous |
|---|---:|---:|---:|---:|
| catalog | 4.00 | 3.54 | 4.29 | 5.15 |
| json | 4.00 | 3.91 | 5.20 | 6.91 |
| gateway | 16.00 | 4.36 | 11.54 | 18.52 |
| proxy | 8.00 | 3.79 | 73.60 | 78.61 |

All figures in this table are MiB. Compiled mappings include code and associated
metadata. QuickJS's anonymous category includes its JS heap; this is not a
host-only Rust-allocation comparison. Native executable/library mappings and
linear pages are also counted in the full report. The small fixed-work catalog
RSS gap was 7.22 MiB, including 4 MiB of GC pages and 3.54 MiB of compiled mappings.
Allocation traffic alone cannot eliminate that floor.

Paired ten-second CPU profiles of `/api/stats` locate further work. Named-property
reads increased from 8.15% to 9.91% inclusive sampled cycles. Assignment-inclusive
samples fell from 7.06% to 6.09%, so the data do not support blaming every compact
operation equally. Inlining moves attribution between emitted functions; these
percentages cannot be added together as independent costs. Property enumeration
accounts for about 8% of leaf cycles in both versions. Its `offset_to_string`
helper still scans the complete string table and constructs a String/backing
array for each known property name. Separately, JSON performs 1,387 static-string
conversions allocating 88,912 bytes/request, mostly minimum-sized arrays.

The memory-parity goal remains active. The next measured opportunities are direct
known-name lookup/reuse, the compact named-read path, tiny literal conversions,
and generic array growth. The current representation also makes fallback maps
16 bytes larger; eliminating that overhead would help less compact-friendly
programs. Further allocation reductions must still be evaluated against resident
GC capacity and compiled-code footprint.

Full artifacts: `compact-v2-comparison.json`, `compact-v2-peak-capacities.json`,
`compact-v2-allocation-comparison.json`, `compact-v2-residency-breakdown.json`,
`compact-v2-cpu-profile.json`, and `compact-v2-integration-results.json` under
`target/http-memory-parity/`. The superseded first candidate and interrupted
screening are retained separately in `compact-v1-screening.json`.


Three additional rotated-order, fifteen-second JSON/32-client controls completed
9 trials / 191,660 validated requests. Original / preceding / compact median RPS
was 1,393 / 1,440 / 1,412; median p99 was 29.33 / 32.00 / 26.98 ms. P99 ranges
overlap (25.97–33.03 / 25.00–41.96 / 25.23–29.00 ms), so the short-run tail
regression did not reproduce consistently. The roughly 2% throughput cost versus
the preceding build did persist. These controls used the unchanged workload
harness except for selecting only its JSON case; no profiler/build/test overlapped.
See `compact-v2-json-controls.json`. The full matrix and controls together contain
129 timed trials / 4,323,300 validated requests. This remains progress, not parity.


### Compiled name lookup and primitive reuse (2026-10-25)

The follow-up removes two measured recurring costs in ordinary JavaScript.
Reverse property-name lookup now binary-searches the existing offset table;
the compiler sorts it stably so duplicate offsets retain the previous first-match
behavior. A lazy, direct-mapped cache reuses at most 128 names of at most 64 UTF-16
units per instance. Collisions replace the previous root, long names bypass it,
and dynamic names retain their interner path. Returned key arrays and boxed
String objects remain independent. The cache has a worst-case live bound below
46 KiB per instance, including possible boxed lengths; the staged gateway
actually retained about 3 KiB more across both workers after draining.

Literal conversion also reuses the existing ASCII primitive pool and one shared
empty string. Non-ASCII and longer literals preserve their conversion path.
Persistent REPL cells retain their disabled-optimization path. The GC policy,
heap settings, worker count and application programs are unchanged.

The paired `/api/stats` CPU profiles attributed 9.15% of sampled cycles to
`fs_compact_property_names` before and 0.22% afterward. The saved PerfMaps resolve
all sampled Wasm leaf addresses. These are CPU profiles, not timing benchmarks;
inlined work is attributed to its emitted enclosing function.

Fixed-work allocation profiles used 1,000 requests, 128 clients and two workers.
All figures below are guest allocation traffic, including headers/alignment,
not resident or surviving memory:

| Workload | Previous bytes/request | Current bytes/request | Reduction |
|---|---:|---:|---:|
| json | 816,288 | 718,257 | 12.01% |
| gateway | 182,892 | 179,924 | 1.62% |
| catalog | 135,678 | 132,000 | 2.71% |
| empty | 9,678 | 9,678 | 0.00% |
| proxy | 262,307 | 261,401 | 0.35% |

The proxy additionally allocates roughly 2.10 MB/request of host-created GC input
buffers: its total reduction is below 0.1%. JSON literal conversion falls from
88,912 to 272 bytes/request (1,387 to 2 allocating conversions); reverse name
lookup falls from 132 fresh strings/request to about two. Overall JSON saves
about 3,030 GC objects/request. These are measured allocation sites, not inferred
from the lower throughput cost.

The full comparison ran 120 fresh-process trials, three rotated-order rounds,
five seconds after warmup, validating 4,193,813 complete responses. All engines
used two workers and HTTP/1.1 connection reuse. Offscript kept 2 MiB initial heaps
per Store and isolated compilation; compiler children exited before serving
measurements. No builds, tests or profilers overlapped the timed matrix. RSS is
the median of each trial's highest sampled `smaps_rollup` value, including the
compiled memfd. The previous build is `compact-properties-v2`; the original
frozen baseline remains a separate third Offscript control.

| Case | Previous RPS | Current RPS | QuickJS RPS | Previous RSS MiB | Current RSS MiB | QuickJS RSS MiB |
|---|---:|---:|---:|---:|---:|---:|
| gateway, 32 clients, 0 ms | 5,119 | 5,208 | 2,081 | 28.99 | 29.28 | 18.62 |
| gateway, 32 clients, 5 ms | 3,539 | 3,634 | 2,104 | 27.61 | 27.99 | 19.30 |
| gateway, 128 clients, 0 ms | 4,550 | 4,672 | 2,029 | 44.04 | 45.02 | 31.83 |
| gateway, 128 clients, 5 ms | 4,556 | 4,698 | 2,029 | 46.90 | 47.23 | 32.82 |
| json, 32 clients | 1,411 | 1,516 | 912 | 20.96 | 21.39 | 15.34 |
| json, 128 clients | 1,403 | 1,505 | 900 | 25.21 | 25.52 | 18.87 |
| products, 32 clients | 23,123 | 25,202 | 7,996 | 20.91 | 21.25 | 14.18 |
| proxy, 32 clients | 978 | 978 | 746 | 41.07 | 41.45 | 34.86 |
| proxy, 128 clients | 755 | 773 | 712 | 100.10 | 101.28 | 95.90 |
| stats, 32 clients | 38,082 | 41,147 | 9,961 | 21.01 | 21.28 | 14.16 |

Allocation traffic and CPU improved; process-memory parity did not. Every
current RSS median is higher than the predecessor by about 0.3–1.2 MiB. The
small bounded cache does not by itself explain those MiB-scale differences.
All median throughput and p99 values beat the original frozen baseline, while
the 128-client proxy p99 is higher than the immediate predecessor in the short
matrix; a longer control is reported below.

Separate pagemap/smaps attribution after 1,000 requests (128 clients, idle GC
disabled, before the first diagnostic collection) still finds 4 MiB of resident
GC pages for catalog/JSON, 16 MiB for gateway and 8 MiB for proxy across both
Stores. Compiled executable pages occupy 2.8–3.6 MiB plus 0.7–0.8 MiB of read-only
image data. File-backed initial linear pages are counted as linear memory,
not counted again as code. These fixed-work snapshots are not peak-load RSS.
QuickJS's anonymous pages include its guest heap, so that category cannot be
interpreted as host-only memory.

The staged gateway census leaves the incremental pending graph unchanged.
At 128 clients, Variable cells (274,560 B), scope entry arrays (130,432 B), Scope
objects (78,848 B) and Function objects (208,224 B) occupy 692,064 B together,
about 30% of the 2,314,432 B live graph. Compact capture/environment storage is
therefore a concrete live-memory target. The binding pass holds shared cell
references, so any replacement must preserve closure aliasing and const/global
semantics. For traffic, JSON still allocates 189,408 B of JSArgs and 195,283 B of
I32Array backing storage per request. Array.push/length resizing and intermediate
JSON strings remain recurring owners. Generic array capacity reuse requires an
audit of logical lengths, holes, aliases and truncated-root retention.

Validation: 30 unit tests, 64 existing integration tests (including large lookup
tables), the ignored staged census, CLI JS/native smoke checks and formatting
passed. The source audit verifies 181 source/test files against the frozen build;
only `src/backend.rs`, `src/lookups.rs`, `src/constant_strings.rs` and
`tests/lookups.rs` changed from the predecessor. Root `app.js` was untouched.

HTTP binary SHA256:
`088a17adefb16516602cecceb4fbe7d7e374a1b67519172238476685ef738564`.
Artifacts under `target/http-memory-parity/`: `stable-names/hashes.json`,
`names-comparison.json`, `names-allocation-comparison.json`,
`names-pending-comparison.json`, `names-cpu-profile.json`,
`names-residency-breakdown.json`, `names-image-page-permissions.json`,
`names-source-audit.json`, and `next-allocation-owners.txt`.
The memory-parity goal remains active.

The longer 128-client proxy control ran nine fresh-process trials (three rotated
rounds, 15 seconds each), validating 100,193 additional responses:

| Build | Median RPS | Median p99 ms | Median sampled peak RSS MiB |
|---|---:|---:|---:|
| Original | 678 | 235.59 | 117.87 |
| Previous | 771 | 203.90 | 100.08 |
| Current | 769 | 220.18 | 102.82 |

This reproduces a proxy tail regression against the immediate predecessor:
p99 rises about 8%, with essentially unchanged throughput and about 2.7 MiB
higher median sampled peak RSS. It still beats the original baseline. Keep this
as an unresolved follow-up; the change is not a universal performance win.
The user explicitly accepts retaining repeatable throughput/latency gains with
modest memory growth, so the overall catalog/JSON/gateway improvement is kept.
Higher throughput can increase transient memory pressure, but this experiment
does not establish that as the cause of the memory differences.

Total timed validation: 129 trials and 4,294,006 complete responses. Longer
controls: `names-proxy-controls.json`. Subsequent compile-only inspection ran
after all timing runs and confirms the allocation-owner identities in the
actual generated Wasm: `value-13` is Array.push, `value-29` is JSON.parse's
recursive value parser, and `function-13` is the String.indexOf wrapper calling
`__fsStringIndexOf`. That wrapper alone allocates 18,656 B of argument arrays per
JSON request; avoiding the extra wrapper call/repacking is a concrete general
library target. Evidence: `names-allocation-owner-identities.json` and the
extracted `names-owner-*.wat` bodies. The compiled JSON image's ELF sections
include 3.31 MiB of text and about 433 KiB of GC stack maps; section sizes are
file sizes, distinct from the resident-page figures above.


### Compact binding storage (2026-10-25)
Captured and dynamic bindings now use packed metadata/value pairs in the owning
Scope instead of a separate Variable GC object per binding. Common metadata fits
in an immediate i31 value (26-bit key, 5-bit flags); other keys/flags preserve all
bits in an immutable GC fallback. Compiler-known fallback metadata is shared per
module. Empty scopes share a zero-length array; insertion grows private storage
and copies both slots together. Closures cache their owning scope and slot, so
backing-array growth preserves shared mutations. Fallback caches validate names
before using a slot. Deletion clears both abandoned references; const errors,
REPL redeclarations and initialization behavior retain their existing paths.

The earlier pointer-to-metadata-record prototype is superseded. Its partial
benchmark is preserved as `scopes-v1-screening.json`, not included in these
results. The final inline representation avoids a metadata-table allocation and
extra metadata-record load. Applications, two-worker configuration, 2 MiB initial
heaps and GC policy are the existing benchmark configurations.

At the controlled 128-request suspension point (both fetches held pending),
8,580 Variable objects previously occupied 274,560 bytes. Packing them removes
those objects, while larger entry arrays consume 38,656 more bytes: net live
savings are **235,904 bytes, or 10.2%**. The staged graph measurements are:

| Stage, two workers | Previous Offscript bytes | Current Offscript bytes | QuickJS bytes |
|---|---:|---:|---:|
| Before requests | 178,112 | 165,440 | 622,466 |
| 128 requests pending | 2,314,432 | 2,078,528 | 2,860,972 |
| One upstream response per request completed | 2,001,216 | 1,822,656 | 2,454,684 |
| All requests drained | 206,272 | 193,472 | 631,132 |

These are explicitly collected guest heaps at matching dispatcher boundaries,
without sockets or timer events. QuickJS reports `memory_used_size`; Wasm counts
surviving GC allocations with headers/alignment. They are not process RSS.
Incremental pending data falls 2,136,320 → 1,913,088 bytes; QuickJS adds 2,238,506.
Thus this specific live graph is already smaller than QuickJS, while loaded
process memory is still larger.

Fixed-work allocation profiles (1,000 requests, 128 clients) show:

| Workload | Previous guest bytes/request | Current guest bytes/request |
|---|---:|---:|
| json | 718,257 | 709,569 |
| gateway | 179,924 | 169,839 |
| catalog | 132,000 | 130,912 |
| empty | 9,678 | 9,294 |
| proxy | 261,401 | 235,872 |

Proxy host-created GC input buffers add about 2.10 MB/request separately; the
roughly 25.5 KB reduction in guest-side traffic is about 1% of its combined GC
traffic. Chunk boundaries can change the proxy's event/allocation counts.
Instrumentation was excluded from timing runs.

The full matrix completed 120 fresh-process trials, three rotated-order rounds,
five seconds after warmup, validating 4,274,325 requests. All engines used two
workers and HTTP/1.1 keepalive. Compiler children exited before serving RSS was
sampled. No builds, tests or profilers overlapped the timed comparisons. RSS is
the median of each trial's highest sampled `smaps_rollup` value, including the
compiled memfd. Previous means `stable-names`; the original `c3e0…` baseline was
also rerun and remains frozen.

| Case | Previous RPS | Current RPS | QuickJS RPS | Previous RSS MiB | Current RSS MiB | QuickJS RSS MiB |
|---|---:|---:|---:|---:|---:|---:|
| gateway, 32 clients, 0 ms | 5,201 | 4,940 | 2,089 | 29.12 | 25.07 | 18.41 |
| gateway, 32 clients, 5 ms | 3,544 | 3,564 | 2,090 | 27.77 | 25.75 | 19.16 |
| gateway, 128 clients, 0 ms | 4,615 | 4,704 | 2,044 | 44.55 | 44.75 | 31.07 |
| gateway, 128 clients, 5 ms | 4,684 | 4,610 | 2,038 | 46.98 | 47.12 | 31.30 |
| json, 32 clients | 1,522 | 1,502 | 913 | 21.48 | 21.26 | 15.38 |
| json, 128 clients | 1,497 | 1,495 | 900 | 25.57 | 24.91 | 19.40 |
| products, 32 clients | 25,071 | 25,042 | 7,825 | 21.23 | 20.94 | 14.24 |
| proxy, 32 clients | 1,035 | 954 | 766 | 41.80 | 40.89 | 34.56 |
| proxy, 128 clients | 767 | 776 | 717 | 100.78 | 101.95 | 94.36 |
| stats, 32 clients | 41,370 | 40,654 | 10,027 | 21.13 | 21.19 | 14.02 |

All current short-matrix throughput and p99 medians beat the original baseline;
some differences are small. Against the immediate predecessor this is a tradeoff:
stats throughput falls 1.7%, JSON/32 falls 1.3%, gateway/128/5 falls 1.6%, and
smaller gateway heaps affect the 32-client no-delay case. The short proxy/32
throughput difference did not reproduce in the longer controls below. Every RSS
median remains above QuickJS: the memory-parity goal is still active.

Three additional rotated-order rounds per control used 15-second trials:

| Control | Build | Median RPS | Median p99 ms | Median sampled peak RSS MiB |
|---|---|---:|---:|---:|
| Proxy, 32 clients, 2 MiB | Previous | 991 | 45.15 | 42.12 |
| Proxy, 32 clients, 2 MiB | Current | 991 | 44.96 | 42.21 |
| Proxy, 128 clients, 2 MiB | Original | 685 | 222.12 | 115.24 |
| Proxy, 128 clients, 2 MiB | Previous | 771 | 206.13 | 101.85 |
| Proxy, 128 clients, 2 MiB | Current | 784 | 206.47 | 102.07 |
| Gateway, 32 clients, 0 ms, 4 MiB | Previous | 5,249 | 8.90 | 29.51 |
| Gateway, 32 clients, 0 ms, 4 MiB | Current | 5,220 | 8.92 | 29.70 |

At 32 proxy clients, longer-run throughput and RSS are essentially unchanged;
the apparent 7.8% short-run regression does not reproduce. At 128 clients,
throughput improves 1.6%, sampled peak RSS rises 0.22 MiB and p99 is effectively
flat. This is retained under the user's stated preference for useful performance
gains with modest memory growth; these results do not establish throughput as
the cause of the RSS difference.

For the 32-client no-delay gateway, sampled capacities explain the important
configuration difference: the preceding build reaches two 4 MiB heaps, while
the current build usually remains at two 2 MiB heaps. Starting both at 4 MiB
largely removes the slowdown (5,249 → 5,220 RPS, p99 8.90 → 8.92 ms). This
supports extra collection work in smaller heaps as the main cause, rather than
a comparable loss of raw execution speed. The default stays 2 MiB; larger heaps
remain an explicit performance/memory choice. This result does not erase the
small stats/JSON differences in the main matrix.

A separate paired stats CPU profile resolves all sampled Wasm leaf addresses.
`get_variable` rises from 6.09% to 7.33% of sampled cycles; GC forwarding falls
from 1.23% to 0.84%. Shares describe these profiles, not absolute speedups.

Fixed-work page attribution (128 clients, 1,000 requests, idle GC disabled,
before the first diagnostic collection) still finds **4/4/16/8 MiB** of resident
GC pages for catalog/JSON/gateway/proxy across both workers. Compiled image pages
add 3.59/3.89/4.43/3.90 MiB. Those resident pages are distinct from live data.
Native executable residency also changes with binary layout, benefiting both
engines; it is not all attributable to the packed scope representation.
QuickJS anonymous pages include its guest heap and cannot be called host-only.
The uninstrumented gateway Wasm grows 606,903 → 609,715 bytes; its serialized
module grows 5,084,848 → 5,159,856 bytes. File size is not resident code size.

The current pending graph's largest remaining groups are combined reference
arrays (580,288 B; GC type canonicalization merges scope entries, argument and
property-value arrays), PropertyMap (312,704 B), I32Array including string
storage (295,712 B), Function (208,224 B) and Array (168,064 B). PropertyMap's
mutually exclusive storage/layout fields are a concrete follow-up: a verified
64 → 48 byte layout would save 78,176 B at this suspension point, but that
change is not implemented and its CPU cost must be measured. JSON still creates
189,408 B of argument arrays and 195,283 B of I32 arrays per request. Array.push,
array resizing, the value parser and the String.indexOf wrapper remain measured
owners. Retained GC pages and compiled code remain separate RSS targets.

Validation passed 32 unit tests, 108 existing integration tests, the explicit
staged census at 2/16/32/128 clients, CLI JS/native smoke checks and formatting.
Tests exercise metadata boundaries/fallbacks, forced GC, scope growth/deletion,
closure aliasing, exceptions, HTTP async behavior and persistent REPL state.
Total timed validation is **141 trials / 4,936,260 requests**. Root `app.js`
remains empty. Runtime/compiler changes are in `src/bindings.rs`,
`src/scope_storage.rs`, `src/backend.rs`, `src/repl.rs`, `src/lib.rs` and the
JAWSM runtime in `vendor/jawsm/src/wasm.rs`.

Frozen HTTP SHA256:
`abd35cda944addec1a401fe8458af362dffbebcd9a0aa9921df02a79a15cde10`.
Evidence under `target/http-memory-parity/`: `packed-scopes-v2/hashes.json`,
`scopes-v2-comparison.json`, `scopes-v2-proxy-controls.json`,
`scopes-v2-proxy32-controls.json`, `scopes-v2-fixed-heaps.json`,
`scopes-v2-gateway-capacities.json`, `scopes-v2-allocation-comparison.json`,
`scopes-v2-pending-comparison.json`, `scopes-v2-live-owners.json`,
`scopes-v2-residency-breakdown.json`, `scopes-v2-cpu-profile.json`,
`scopes-v2-image-sizes.json`, `scopes-v2-source-audit.json` and
`scopes-v2-checkpoint.json`.

### Smaller property maps and code-size controls (2026-10-25)

Ordinary property maps now occupy **48 rather than 64 GC bytes**. The symbol
array and its count move into the existing nullable name interner, which is
created only for unknown string names or symbol properties. Reordering the
64-bit key filter removes alignment padding. Hot string-property fields and
object identity stay directly on the map; ordinary reads gain no union casts.

This is a workload-dependent saving. The interner grows from 32 to 48 bytes,
so maps with dynamic string names have unchanged combined metadata size, while
symbol-only maps gain 32 bytes. In the 128-request suspended gateway graph,
only 22 of 4,886 maps need that extra state. Live guest data falls
**2,078,528 → 2,001,280 bytes**, saving 77,248 bytes (3.72%). The corresponding
QuickJS graph occupies 2,860,972 bytes. This staged diagnostic excludes network
transport and timers; it is not process RSS. The drained Offscript graph falls
193,472 → 191,936 bytes.

Cloning shares immutable interned-name entries while retaining private mutable
arrays and descriptors. Updating an existing symbol no longer allocates and
discards an entry wrapper. Symbol deletion clears removed references; cold
metadata remains owned by its map, with no new global retention mechanism.
Shared empty name storage avoids an allocation before the first dynamic name.

Fixed-work allocation profiles show smaller per-request savings than the live
graph: JSON falls **709,569 → 703,953 bytes**, gateway 169,839 → 167,711,
catalog 130,912 → 130,544, and an empty response 9,294 → 9,102. Proxy guest
allocation falls about 4.6 KB per request, but host-created input GC arrays add
about 2.10 MB per request; that combined reduction is only about 0.2%.

The full comparison used three rotated-order rounds, fresh processes, two
workers, 2 MiB initial heaps per worker, HTTP/1.1 keepalive and five seconds
after warmup. Compiler children exited before serving memory was sampled.
All **120 trials / 4,165,929 requests** passed response validation. RSS below
is the median highest sampled `smaps_rollup` RSS, including compiled memfd
pages. Previous is `packed-scopes-v2`; the original `c3e0…` baseline was also
rerun and remains frozen.

| Case | Previous RPS | Current RPS | QuickJS RPS | Previous RSS MiB | Current RSS MiB | QuickJS RSS MiB |
|---|---:|---:|---:|---:|---:|---:|
| gateway, 32 clients, 0 ms | 4,854 | 4,956 | 2,078 | 25.28 | 28.36 | 19.34 |
| gateway, 32 clients, 5 ms | 3,526 | 3,535 | 2,067 | 26.00 | 26.76 | 20.34 |
| gateway, 128 clients, 0 ms | 4,588 | 4,500 | 2,025 | 45.33 | 45.30 | 32.89 |
| gateway, 128 clients, 5 ms | 4,522 | 4,637 | 2,002 | 47.24 | 48.30 | 32.70 |
| json, 32 clients | 1,494 | 1,477 | 900 | 21.20 | 22.45 | 16.32 |
| json, 128 clients | 1,486 | 1,468 | 896 | 25.30 | 26.16 | 20.17 |
| products, 32 clients | 24,913 | 24,512 | 7,866 | 21.15 | 22.02 | 15.25 |
| proxy, 32 clients | 961 | 959 | 767 | 42.01 | 42.78 | 35.45 |
| proxy, 128 clients | 762 | 772 | 697 | 102.06 | 103.68 | 93.18 |
| stats, 32 clients | 40,531 | 39,882 | 9,725 | 21.11 | 22.26 | 15.18 |

Every current throughput and p99 median remains better than the original
baseline, but this change is not a uniform improvement over its immediate
predecessor. Small-handler throughput falls roughly 1–2%; delayed gateway
throughput rises 2.5% in this matrix. One 32-client gateway heap grows to 4 MiB
in two current trials, versus two 2 MiB heaps in all previous trials, accounting
for 2 MiB of that RSS increase. GC policy and configured initial capacity did
not change. The first current stats sample was 32,219 RPS; the other two were
39,882 and 39,950. The slow first result did not reproduce in longer controls.

Fixed-work page attribution still finds **4/4/16/8 MiB** of resident GC pages
for catalog/JSON/gateway/proxy. Compiled image pages add approximately
3.48/3.90/4.42/3.90 MiB. Native executable residency also differs between builds:
both engines touch about 1 MiB more native file pages in these snapshots.
That is distinct from guest allocation traffic. The small changes in generated
module size do not explain a megabyte of extra guest data.

To separate native executable layout from generated-module changes, another
18 trials used one diagnostic host executable with the two trusted frozen
compiler children. Output still uses private sealed files and the compiler
exits before serving. Three rotated rounds of 15-second measurements produced:

| Same-host control | Previous RPS | Current RPS | Previous p99 ms | Current p99 ms | Previous RSS MiB | Current RSS MiB |
|---|---:|---:|---:|---:|---:|---:|
| stats, 32 clients | 40,446 | 40,078 | 1.45 | 1.45 | 21.24 | 21.00 |
| JSON, 128 clients | 1,480 | 1,477 | 122.78 | 92.51 | 25.07 | 24.89 |
| gateway, 128 clients, 5 ms | 4,628 | 4,538 | 49.03 | 50.02 | 47.01 | 47.96 |

These controls validate **4,182,289 requests**. They support modest stats/JSON
RSS savings, not a general RSS reduction. JSON p99 ranges overlap
(previous 104–172 ms, current 91–106 ms), so the median improvement should not
be generalized. The delayed gateway's apparent throughput gain does not
reproduce: its longer median falls 1.9%, while RSS rises 0.95 MiB. This is a
known tradeoff of the retained smaller representation, not a claim that higher
throughput caused more memory. Generated ordering and machine-code layout can
vary between fresh compilations. The memory-parity goal remains unachieved.

An additional diagnostic screen tested compiler settings using that same host
binary, with no production configuration changes. Two reversed-order rounds
used ten-second trials for stats/32, JSON/128 and gateway/128/5 ms:

| Case | Inlining enabled RPS / RSS MiB | Inlining disabled RPS / RSS MiB | Serialized module MiB, enabled → disabled |
|---|---:|---:|---:|
| stats | 40,287 / 20.96 | 37,280 / 19.82 | 4.47 → 2.72 |
| JSON | 1,481 / 24.83 | 1,338 / 22.93 | 4.46 → 2.67 |
| gateway | 4,650 / 47.10 | 4,304 / 45.22 | 4.92 → 2.82 |

Inlining only intrinsics behaves similarly to disabling it. Cranelift's
`SpeedAndSize` with inlining produces essentially the same artifact sizes and
throughput as the current `Speed` setting. Disabling inlining saves 1.1–1.9 MiB
RSS here but loses 7.4–9.7% throughput, with JSON below the original baseline.
**Defaults remain unchanged.** These 24 screening trials validate 3,573,833
requests; they are not a full matrix or proof of QuickJS parity.

Validation passes **36 unit tests, 108 integration tests**, the explicit staged
census at 2/16/32/128 clients, CLI JS/native checks and formatting. New tests
verify physical layouts, forced GC, independent clone mutation, sharing of
immutable entries, zero entry allocations for repeated symbol updates, and
mixed name/symbol deletion and reinsertion. Total timed validation is
**162 trials / 11,922,051 requests**. Source changes are limited to
`vendor/jawsm/src/wasm.rs` and `src/compact_properties.rs`; root `app.js` stays
empty. Temporary macro diagnostics were restored before the successful build.

The next larger allocation target is the function-call ABI: JSON still creates
**189,408 bytes of argument arrays per request**, even though many callees never
expose `arguments`. Passing eligible arguments directly as Wasm parameters
could remove those temporary arrays without reducing heap headroom. It requires
proof that argument storage does not escape, preserving argument evaluation,
receiver semantics, closures, exceptions and the general fallback. It has not
been implemented or measured yet.

Frozen HTTP SHA256:
`d381938e8cf597a5e1cac941b7a14bc81d46393ee6de9633d7583a2c6f084030`.
Evidence under `target/http-memory-parity/`: `cold-properties/hashes.json`,
`cold-comparison.json`, `cold-same-host-controls.json`,
`cold-gateway-capacities.json`, `cold-allocation-comparison.json`,
`cold-pending-comparison.json`, `cold-residency-breakdown.json`,
`cold-cpu-profile.json`, `cold-image-sizes.json`, `cold-source-audit.json`,
`cold-integration-results.json`, `code-probe/build.json`, `code-screen.json`,
`cold-checkpoint.json` and `next-argument-abi-plan.txt`.

## Scalar call arguments and the remaining RSS gap (2026-10-25)

Ordinary JavaScript calls with up to four arguments now pass their values in
Wasm parameters when the callee cannot expose or retain the argument buffer.
The compiler proves that every use is a supported read. Aliasing, mutation,
unknown uses, raw instruction fragments and observable `arguments` retain the
general array path. Argument evaluation order, receivers, constructors,
closures, exceptions, extra arguments and missing values keep their existing
semantics. This applies to ordinary JS and checked TS-to-JS compilation; no
special application code or type annotations are required. The native TS and
REPL pipelines keep their existing calling convention.

Function objects do not grow. A parallel typed table has a fixed size determined
by the compiled program; one shared fallback handles ineligible functions.
Eligible functions have one implementation and a compatibility adapter for
calls using argument arrays. `JavascriptOptions::optimize_call_arguments`
controls the pass and requires the existing function-table optimization.

The first adapter used a direct call, which allowed Wasmtime to inline another
copy of the implementation. Replacing it with an indirect call recovered about
1 MiB of serialized code. Final catalog/JSON/gateway artifacts are approximately
5.01/5.01/5.52 million bytes, versus 4.69/4.68/5.16 million previously. The
remaining increase is a real fixed cost. PerfMap ranges for the catalog contain
3,735,998 instruction bytes versus 3,502,721 previously; these exclude metadata,
padding and page residency. Compiler settings remain unchanged.

Fixed-work allocation counters, using 1,000 requests and 128 clients, show:

| Workload | Previous guest bytes/request | Current guest bytes/request | Reduction |
|---|---:|---:|---:|
| JSON | 703,953 | 582,241 | 17.3% |
| Gateway | 167,711 | 126,174 | 24.8% |
| Catalog products | 130,544 | 103,712 | 20.6% |
| Empty response | 9,102 | 7,166 | 21.3% |
| 1 MiB proxy | 231,320 | 184,570 | 20.2% |

JSON argument buffers alone fall from **189,408 to 67,696 bytes/request**,
removing 3,803 allocations per request. The gateway removes about 1,297
allocations per request. Proxy input buffers created by the host add about
2,097,552 GC bytes/request, reducing its combined allocation saving to about
**2%**. Chunk boundaries vary slightly between runs. These are traffic counters,
not live bytes, native allocator counts or timing results.

The staged suspended-request census remains unchanged: 128 pending gateway
requests retain **2,001,280 guest bytes**, versus **2,860,972** for QuickJS in
that controlled experiment. Eliminated argument buffers were temporary, so
their removal does not reduce that live graph. Two workers still retain
4/4/16/8 MiB of resident GC pages in the fixed-work
catalog/JSON/gateway/proxy snapshots. Current compiled-image pages contribute
about 4.09/4.15/4.70/4.15 MiB, excluding linear memory. The remaining RSS also
includes native code, host allocations, allocator retention and libraries.
Guest live bytes being lower than QuickJS does not establish process-RSS parity.

The full timing matrix uses three rotated rounds, five seconds after warmup,
fresh processes, two workers in each engine, 2 MiB initial heaps per Wasm worker,
HTTP/1.1 keepalive and full response validation. Compilation exits before serving.
No builds, tests or profilers overlap the timed runs. The original frozen
baseline is included alongside the preceding and current builds and QuickJS.

| Case | Previous RPS | Current RPS | QuickJS RPS | Previous RSS MiB | Current RSS MiB | QuickJS RSS MiB |
|---|---:|---:|---:|---:|---:|---:|
| gateway, 32 clients, 0 ms | 4,897 | 5,086 | 2,084 | 25.18 | 25.84 | 18.64 |
| gateway, 32 clients, 5 ms | 3,589 | 3,612 | 2,086 | 26.02 | 26.09 | 18.98 |
| gateway, 128 clients, 0 ms | 4,711 | 4,793 | 2,011 | 45.03 | 45.24 | 31.61 |
| gateway, 128 clients, 5 ms | 4,679 | 4,763 | 2,034 | 46.69 | 47.55 | 31.14 |
| JSON, 32 clients | 1,485 | 1,497 | 909 | 21.37 | 21.49 | 14.95 |
| JSON, 128 clients | 1,471 | 1,483 | 899 | 25.13 | 25.01 | 18.98 |
| products, 32 clients | 24,682 | 25,435 | 7,990 | 21.22 | 21.61 | 13.93 |
| proxy, 32 clients | 948 | 960 | 724 | 40.45 | 41.11 | 34.30 |
| proxy, 128 clients | 763 | 782 | 714 | 101.33 | 99.96 | 92.86 |
| stats, 32 clients | 40,225 | 41,533 | 9,546 | 21.12 | 21.79 | 13.93 |

These **120 trials validate 4,257,801 requests**. Throughput medians rise
0.6–3.8% over the preceding build, with mixed RSS changes. All throughput
medians exceed the original baseline. JSON/32 p99 is 26.18 ms versus the
original 26.00 ms; ranges overlap (24.78–30.73 versus 25.02–37.00 ms), so that
small difference does not establish a latency regression. The other nine p99
medians improve over the original. Against the immediate predecessor,
gateway/128/0 p99 rises from 51.92 to 53.13 ms despite higher throughput.
One current gateway/32/0 sample grows one worker to 4 MiB; the others and all
preceding samples use two 2 MiB heaps. Gateway/128 consistently uses two
8 MiB heaps. Growth and idle-GC policies have not changed.

The practical target now allows RSS within roughly **5–10% of QuickJS** while
preserving the performance advantage. Only the 128-client proxy meets that
range in this matrix, at **7.7% extra RSS**. Other cases remain 20–56% higher.
This is an allocation and throughput improvement, not general memory parity.
Higher throughput alone is not evidence that it caused any RSS increase.

The stats CPU profile attributes about 2.5% of native leaf samples to GC-related
functions before and 2.0% after. Inlined allocation work is attributed to its
enclosing Wasm function, so those percentages do not measure all allocation
cost. The new scalar dispatch accounts for 17.2% of leaf samples; variable and
property helpers remain prominent. Residual JSON allocation traffic includes
195,283 bytes of character arrays, 75,420 bytes of numeric boxes and 67,696
bytes of argument buffers per request. Array resizing still allocates an exact
new backing array and copies existing elements, contributing 39,680 bytes per
JSON request. These are measured follow-up targets; no array-capacity policy
or string representation change is included here.

Longer controls use the same native host executable with the previous/current
trusted compiler children, which exit before serving. Three rotated rounds of
15-second trials give:

| Same-host control | Previous RPS | Current RPS | Previous p99 ms | Current p99 ms | Previous RSS MiB | Current RSS MiB |
|---|---:|---:|---:|---:|---:|---:|
| stats, 32 clients | 40,144 | 41,300 | 1.45 | 1.53 | 21.10 | 21.71 |
| JSON, 128 clients | 1,475 | 1,483 | 99.03 | 92.49 | 24.50 | 25.20 |
| gateway, 128 clients, 5 ms | 4,643 | 4,774 | 47.83 | 45.03 | 47.36 | 47.57 |

These 18 trials validate **4,214,098 requests**, bringing timed validation to
**138 trials / 8,471,899 requests**. Stats and gateway throughput gains persist
at about 2.9% and 2.8%, with 0.62 and 0.21 MiB more RSS. Stats p99 rises by
0.08 ms. JSON throughput is effectively unchanged: ranges overlap, and the
preceding build has one slow sample with 178 ms p99. Its median RSS rises
0.70 MiB. The allocation reduction is retained under the accepted throughput
and memory tradeoff, without claiming a general latency or RSS improvement.
These controls are recorded in `scalar-args-v2-same-host-controls.json`.

Validation passes **39 unit tests, 108 HTTP/runtime integration tests and 38
additional compiler/runtime tests**: 185 targeted tests, plus the explicit
suspended-request census and CLI JS/source, compiled-Wasm, native-TS and
checked-TS checks. The additional tests include numeric operations, retained
state, buffers, modules and five zoo workloads. Structural assertions now follow
the implementation behind its scalar adapter. Older numeric tests also account
for the existing boxing-cache helper; the physical-allocation test uses values
outside the small-integer cache. No runtime changes were needed for that cleanup.
Formatting and the source/binary audit pass, and root `app.js` remains empty.

Frozen HTTP SHA256:
`65812296766558b74caca2d5efa837f8e581d1eb384634d07e9c6bf3bcd3d86c`.
Evidence under `target/http-memory-parity/`: `scalar-arguments-v2/hashes.json`,
`scalar-args-v2-comparison.json`, `scalar-args-v2-allocation-comparison.json`,
`scalar-args-v2-pending-comparison.json`, `scalar-args-v2-residency-breakdown.json`,
`scalar-args-v2-capacities.json`, `scalar-args-v2-cpu-profile.json`,
`scalar-args-v2-code-map-sizes.json`, `scalar-args-v2-artifact-size-screen.json`,
`scalar-args-v2-source-audit.json`, `scalar-args-v2-integration-results.json`,
`scalar-args-v2-broad-results.json` and `scalar-args-v2-checkpoint.json`.

## Bounded array storage and practical RSS parity (2026-10-25)

Ordinary JS arrays now separate logical length from backing capacity. Appending
reserves roughly 25% extra space when needed, while small growth and shrink
operations reuse existing storage. Truncation clears removed references with
Wasm `array.fill`; shrinking below half capacity replaces the backing, and
length zero releases it entirely. Empty arrays share a zero-length backing but
retain distinct mutable wrappers. There are no request caches or pools.

Capacity rounding uses otherwise unused allocation padding on Wasmtime 50:
a 20-byte array header, four-byte references and 16-byte alignment allow
capacities congruent to three modulo four at the same allocation size. Rest
and indexed reads use logical length. Join reloads the current backing after
user conversions, preserving mutations that resize the source during joining.
Unused temporary arrays in join and the `in` operator are also removed.

The allocation model is amortized growth instead of copying on every append.
A physical counter test grows an array through 4,096 lengths with fewer than
65 backing allocations; resizing within retained capacity allocates nothing.
Forced-GC checks verify that truncated payloads become collectible even when
the backing stays allocated. Sharing empty storage saves one backing allocation
per empty array without sharing array identity.

Fixed 1,000-request / 128-client counters show the following guest allocation
traffic. These exclude native host allocations; proxy input GC buffers add
approximately 2.098 MB per request and are reported separately.

| Workload | Previous guest bytes/request | Current guest bytes/request | Reduction |
|---|---:|---:|---:|
| json | 582,241 | 543,457 | 6.7% |
| gateway | 126,174 | 120,119 | 4.8% |
| catalog | 103,712 | 96,464 | 7.0% |
| empty | 7,166 | 6,862 | 4.2% |
| proxy | 184,570 | 172,969 | 6.3% |

For JSON, allocation traffic in `array_set_length` falls from 39,680 to
7,744 bytes per request. The proxy reduction is about 0.5% when host-created
input GC buffers are included. Chunk boundaries cause small traffic differences.

At the staged 128-request gateway suspension point, live guest bytes fall from
2,001,280 to 1,960,256, versus QuickJS's 2,860,972 bytes. The Wasm baseline is
163,872 bytes and its drained live graph is 191,808 bytes. These measurements
use explicit GC at dispatcher boundaries; QuickJS includes its bytecode. They
do not establish process-RSS parity.

Quiet fixed-work residency measurements retain 4/4/16/8 MiB of GC pages for
catalog/JSON/gateway/proxy, unchanged from the preceding build. Compiled-image
pages contribute approximately 4.02/4.14/4.69/4.07 MiB, excluding linear memory.
Serialized compiled images remain about 5.00/5.00/5.51/4.99 MB respectively.
The separate stats CPU profile attributes about 1.94% of native leaf samples
to GC helpers in both versions. Scalar call dispatch remains the largest leaf
at about 17–18%; inlined allocation work is charged to its enclosing function.

The full matrix uses three rotated rounds of fresh-process, five-second runs
after warmup, with two workers in both engines, HTTP/1.1 keepalive and full
response validation. Compilation exits before serving. No builds, tests or
profilers overlap the timed runs. RSS is sampled from `smaps_rollup`, including
compiled memfd mappings. These 120 trials validate **4,315,919 requests**.

| Case | Previous RPS | Current RPS | QuickJS RPS | Previous RSS MiB | Current RSS MiB | QuickJS RSS MiB |
|---|---:|---:|---:|---:|---:|---:|
| gateway, 32 clients, 0 ms | 5,078 | 5,085 | 2,076 | 25.42 | 25.91 | 18.22 |
| gateway, 32 clients, 5 ms | 3,609 | 3,622 | 2,103 | 26.09 | 26.07 | 19.18 |
| gateway, 128 clients, 0 ms | 4,740 | 4,875 | 2,020 | 44.68 | 45.27 | 31.35 |
| gateway, 128 clients, 5 ms | 4,731 | 4,817 | 2,026 | 47.10 | 46.99 | 32.55 |
| json, 32 clients | 1,497 | 1,521 | 910 | 21.63 | 21.69 | 15.14 |
| json, 128 clients | 1,482 | 1,504 | 899 | 25.28 | 25.61 | 19.33 |
| products, 32 clients | 25,524 | 25,696 | 7,876 | 21.86 | 21.84 | 14.05 |
| proxy, 32 clients | 999 | 1,003 | 755 | 41.41 | 41.63 | 34.44 |
| proxy, 128 clients | 774 | 789 | 705 | 99.99 | 101.21 | 92.16 |
| stats, 32 clients | 41,584 | 41,845 | 9,925 | 21.75 | 21.78 | 14.06 |

Throughput medians rise 0.1–2.9% over the preceding build and 4.2–22.8% over
the original frozen baseline. All p99 medians improve over the original.
Against the preceding build, JSON/128 p99 rises from 90.85 to 93.22 ms and
stats from 1.40 to 1.46 ms. One short current JSON/128 trial reaches 172.35 ms,
motivating longer controls. RSS changes are mixed: most are fractions of a
MiB, while proxy/128 increases about 1.22 MiB. Higher throughput alone does
not establish the cause of these memory changes.

The practical RSS target is within roughly 5–10% of QuickJS across the matrix.
Only proxy/128 has a median within 10%, at **9.8% extra RSS**. Its paired-round
excess ranges from **7.3% to 14.3%**, so it is not consistently inside the band.
Other cases remain **20.9–55.4% higher**. Reduced allocation traffic and a smaller
live guest graph have not achieved broad process-RSS parity.

Longer controls keep the native host executable identical and use the frozen
previous/current compiler children only during startup. Three rotated rounds
of 15-second trials give:

| Same-host control | Previous RPS | Current RPS | Previous p99 ms | Current p99 ms | Previous RSS MiB | Current RSS MiB |
|---|---:|---:|---:|---:|---:|---:|
| stats, 32 clients | 41,520 | 41,890 | 1.44 | 1.56 | 21.68 | 21.76 |
| JSON, 128 clients | 1,485 | 1,505 | 94.63 | 108.99 | 24.87 | 25.04 |
| gateway, 128 clients, 5 ms | 4,737 | 4,792 | 47.82 | 45.13 | 47.51 | 47.11 |

Throughput rises about 0.9%/1.3%/1.2% for stats/JSON/gateway. RSS changes are
+0.08/+0.17/−0.40 MiB respectively. Gateway p99 improves by 2.69 ms, but stats
rises by 0.12 ms and JSON by 14.36 ms. JSON current p99 ranges from 92.24 to
152.00 ms, versus 91.46–102.00 ms previously; this is not a general latency win.

That latency uncertainty prompted three further 15-second JSON/128 pairs
against the original baseline, again using the same native host. Original/current
medians are 1,374/1,512 RPS, 99.00/89.00 ms p99 and 24.48/25.20 MiB RSS.
The current p99 range is 88.31–98.01 ms; the original ranges from 98.01 to
150.13 ms. These repeats do not establish an original-baseline latency
regression, and they show that the long latency tail can also affect the
original. The measured 10.1% throughput gain costs 0.72 MiB RSS in this control.

The change is retained under the accepted performance/memory tradeoff. Across
all controls and the full matrix, **144 timed trials validate 8,768,399 requests**.
The practical memory-parity goal remains active. A possible next experiment
is to distinguish initialization-resident compiled pages from pages needed
during serving; no compiled-page discard is implemented or claimed here.

Validation passes 43 unit tests and 146 existing integration tests: 189 targeted
tests, plus the explicit suspended-request census, a Deno semantic oracle,
CLI source/compiled-Wasm/native-TS/checked-TS checks and formatting. Tests cover
aliases, holes, clones, rest, apply, mutators, reentrant join, forced-GC release
and measured allocation counts. The source audit checks all six changed paths
and 553 frozen files. Root `app.js` remains empty. No host transport, worker
count, heap-growth or idle-GC policies change.

Frozen HTTP SHA256:
`251d9e029973981d1ef4281e9af4511b583bbb6b8317d7034a0977d4d7b4514e`.
Evidence under `target/http-memory-parity/`: `array-capacity/hashes.json`,
`array-capacity-comparison.json`, `array-capacity-allocation-comparison.json`,
`array-capacity-pending-comparison.json`, `array-capacity-residency-breakdown.json`,
`array-capacity-cpu-profile.json`, `array-capacity-code-map-sizes.json`,
`array-capacity-artifact-sizes.json`, `array-capacity-source-audit.json`,
`array-capacity-same-host-controls.json`, `array-capacity-original-json-control.json`,
`array-capacity-integration-results.json`, `array-capacity-cli-validation.json`
and `array-capacity-checkpoint.json`.

## Compiled-file backing and smaller-heap controls (2026-10-26)

A diagnostic tested discarding the immutable compiled image's resident mappings
once after worker initialization. It restricts `MADV_DONTNEED` to the inward
page-aligned `Module::image_range` loaded from our sealed compiler-output file;
it rejects anonymous images and excludes mutable linear mappings. Checks with
two independent instances preserve mutable linear memory and GC state through
32 discard/call/GC cycles, including cold functions and trap unwinding.
The serving runtime is unchanged by this experiment.

After 1,000 requests at 128 clients, the image has roughly 0.5–0.7 MiB fewer
process-present pages. However, the complete **4.8–5.3 MiB memory-backed file
remains resident**. Discarding its process mappings lowers RSS without releasing
that backing. This is rejected as a production memory optimization: it has not
demonstrated a real RAM saving. The paired fixed-work profiles use the same
native diagnostic executable and frozen compiler, with compilation excluded;
they are residency evidence, not throughput benchmarks.

`scripts/profile-http-memory.py` now accounts for compiled-file backing with
`mincore`, then reads file-backed process PTEs through `pagemap` to subtract pages
already represented in RSS. It deduplicates clean aliases by file identity and
page offset. Private dirty linear-memory copies are distinct physical pages and
remain in RSS. The observer never reads the mapped file contents. Tests verify
untouched backing, written-but-unmapped pages, two clean aliases and independent
copy-on-write mutations. Run them with:

```sh
python3 scripts/test-http-memory-profile.py
```

New fixed-work profiles of the production array-capacity build give:

| Workload | Serving RSS MiB | Compiled backing outside RSS MiB | RSS plus that backing MiB |
|---|---:|---:|---:|
| catalog | 23.25 | 0.72 | 23.97 |
| json | 24.46 | 0.60 | 25.06 |
| gateway | 43.54 | 0.52 | 44.07 |
| proxy | 95.65 | 0.66 | 96.31 |

These are successive snapshots, not an atomic system-wide RAM or PSS census.
Only the compiled file's resident backing outside RSS is added; adding the
whole file would double-count its mapped pages. The QuickJS control has no
compiled memfd backing and its adjusted value equals RSS. Earlier RSS tables
remain valid RSS measurements, but they did not inventory these extra backing
pages. The diagnostic now fails if expected sealed backing goes unaccounted for.

A separate heap screen repeats 1 MiB versus 2 MiB initial heaps after the recent
allocation reductions. Three rotated rounds use fresh processes, five seconds
after warmup, two workers, keepalive, full response validation and isolated
compilation. No builds, tests or profilers overlap these timed runs.

| Case | 1 MiB RPS | 2 MiB RPS | 1 MiB RSS MiB | 2 MiB RSS MiB | QuickJS RSS MiB |
|---|---:|---:|---:|---:|---:|
| gateway, 32 clients, 5 ms | 3,628 | 3,581 | 26.17 | 26.19 | 19.14 |
| gateway, 128 clients, 5 ms | 4,849 | 4,911 | 47.45 | 47.41 | 32.73 |
| json, 128 clients | 1,462 | 1,502 | 23.23 | 25.46 | 19.39 |
| products, 32 clients | 24,773 | 25,775 | 19.93 | 21.89 | 13.96 |
| stats, 32 clients | 41,024 | 41,663 | 19.71 | 21.77 | 14.06 |

The **45 trials validate 2,640,742 requests**. Smaller heaps save about
2.0–2.2 MiB for catalog and JSON, with 1.5–3.9% lower throughput. Their p99
changes are small and mixed. Gateway grows to the same capacities under either
setting: 4 MiB total at 32 clients and 16 MiB at 128. Gateway/32 throughput is
1.3% higher in the smaller-initial-heap samples, while gateway/128 is 1.3% lower;
there is no sustained capacity saving. **The default remains 2 MiB.** This screen
covers five representative cases, not the full acceptance matrix, and does not
establish practical memory parity without a performance tradeoff.

The catalog compiled artifact contains about 3.75 MB of machine code, 0.49 MB of
GC stack maps, 0.16 MB each of address maps and trap metadata, and 0.12 MB of
unwind data. It contains no entirely zero 4 KiB pages to reclaim through sparse
file storage. Reducing the actual generated code and necessary metadata is a
more relevant follow-up than removing their mappings. Wasmtime's local source
also exposes a default inlining sum-size budget of 2,000; the following section
records its diagnostic sweep. Disabling all inlining was already measured separately
and loses performance, so it remains rejected as a default.

Validation includes the image-discard safety diagnostic, five backing-counter
stages, Python syntax checks, eight image residency profiles, five end-to-end
accounting profiles and the 45 timed heap trials. Production Rust/Wasm sources,
binaries and GC policies remain unchanged; root `app.js` stays empty. Changes
are limited to the profiler, its regression test and documentation. The frozen
array-capacity runtime remains the production baseline for the next experiment.

Evidence under `target/http-memory-parity/`: `image-residency-comparison.json`,
`image-probe/self-test.json`, `image-cache-counter-tests-final.json`,
`compiled-cache-accounting-comparison.json`, `array-small-heaps-comparison.json`,
`image-probe/catalog-section-sizes.json`, `image-residency-source-audit.json`
and `image-residency-checkpoint.json`.

## Inlining budget and cold error controls (2026-10-26)

A diagnostic varies Wasmtime's cumulative inlining budget, keeping inlining
otherwise enabled. For fixed catalog source, reducing the budget from 2,000 to
1,000/500/250 reduces the serialized compiled module from 5,001,752 bytes to
3,629,352 / 2,976,552 / 2,706,200 bytes. This is an actual reduction in compiled
backing, unlike the earlier experiment that only removed process mappings.

The matching/mismatching serialized-module checks pass for all four budgets,
including GC state and trap handling. An internal compiler setting propagates
this budget only when the engine initializes its compiler. Therefore **all
variants in this diagnostic initialize the compiler in the serving process**,
while actual application compilation remains isolated in a child that exits
before serving. The comparison measures the budget tradeoff; these absolute
RSS values are not production-runtime RSS. No compatibility check is bypassed.

Three rotated five-second rounds, with two workers, 2 MiB initial heaps and
unchanged GC policy, validate **2,802,130 requests across 36 trials**. Builds,
tests and profiling do not overlap timed runs. At budget 1,000 versus 2,000:

| Case | Default RPS | Budget 1,000 RPS | Default RSS MiB | Budget 1,000 RSS MiB |
|---|---:|---:|---:|---:|
| stats, 32 clients | 41,919 | 40,682 | 21.98 | 20.88 |
| json, 128 clients | 1,505 | 1,448 | 25.10 | 24.37 |
| gateway, 128 clients, 5 ms | 4,798 | 4,728 | 47.70 | 46.71 |

The lower budget saves 0.73–1.10 MiB but costs 1.5–3.8% throughput. Budget 250
saves 1.72–2.57 MiB and costs 7.2–8.2%. Budget 500 falls between those choices,
with 1.02–2.29 MiB savings and 1.2–4.1% lower throughput. These controls do not
support a default change without a performance tradeoff. The production budget
remains 2,000; no Wasmtime configuration or serialization change is shipped.

A narrower diagnostic replaces calls to the internal `create_error` helper
with a fixed, private, one-slot typed function table to prevent its inlining.
Arguments, the helper body, exception propagation and returned JS objects are
unchanged; the table adds no per-request JS allocations. An initially considered
reference-error helper has no callers and is left alone. Fixed-source compiled
modules actually grow by about 1%: catalog 5,001,760 → 5,050,928 bytes, JSON
4,997,088 → 5,050,352, gateway 5,512,696 → 5,570,064. Selective outlining has
not delivered its expected code-size saving.

Behavior checks pass for TypeError/RangeError identity, prototype replacement,
nested finally/catch, and retained error objects after allocation churn, in both
the direct and outlined variants. The first embedded diagnostic tried replacing
a builtin constructor binding and assigning negative array length; the unchanged
runtime does not implement those semantics correctly. Its failure is retained
as evidence, not counted as a passing test. The revised external check uses
working error paths and prototype mutation; those compatibility gaps remain.

Three rotated five-second screening rounds validate **1,437,890 requests in
18 trials**, with default inlining, compiler-disabled serving engines, two
workers, 2 MiB initial heaps and the same GC policy in both variants:

| Case | Direct RPS | Outlined RPS | Direct p99 ms | Outlined p99 ms | Direct RSS MiB | Outlined RSS MiB |
|---|---:|---:|---:|---:|---:|---:|
| stats, 32 clients | 41,612 | 41,557 | 1.56 | 1.40 | 21.21 | 21.10 |
| json, 128 clients | 1,503 | 1,493 | 95.99 | 90.01 | 24.63 | 24.42 |
| gateway, 128 clients, 5 ms | 4,752 | 4,745 | 46.00 | 45.92 | 46.71 | 46.23 |

The apparent JSON latency improvement does **not** repeat in longer controls.
Three rotated 15-second pairs validate another **136,089 requests**: direct
versus outlined medians are 1,509 / 1,499 RPS, 90.01 / 93.27 ms p99 and
24.60 / 24.61 MiB RSS. Lowering cumulative inlining loses throughput; selectively
outlining this error helper gives no established throughput or latency benefit
and no repeatable JSON RSS saving. Neither becomes a production default.

Four separate fixed-work profiles (1,000 requests, 128 clients, two workers,
initial GC diagnostics deferred) account for compiled-file backing outside RSS:

| Case | Direct RSS + extra backing MiB | Outlined RSS + extra backing MiB | GC resident MiB, both |
|---|---:|---:|---:|
| catalog | 23.39 | 22.76 | 4.00 |
| json | 24.12 | 24.57 | 4.00 |

These are individual profiles, not repeated timing/RSS medians. The outlined
compiled backing grows by 0.04–0.05 MiB; the overall resident-memory changes are
mixed. Neither variant reduces resident GC capacity. The profile does not
turn a small process-mapping difference into a claimed general RAM saving.

Production Rust/Wasm code, CLI/HTTP binaries and GC policy remain unchanged.
The last full production/QuickJS matrix still has 21–55% extra RSS for most
cases, with only proxy/128 near the 10% target in its median. These diagnostic
screens do not establish broad practical parity. The next representation
question is whether immediate numeric primitives can reduce both boxing and
GC roots; that is a larger, unimplemented experiment requiring a complete
value/tag/ABI audit and actual residency evidence, not an assumed saving.

Evidence under `target/http-memory-parity/`: `inline-budget-probe/self-test.json`,
`inline-budget-artifacts/report.json`, `inline-budget-screen.json`,
`cold-error-probe/behavior-results.json`, `cold-error-artifacts/report.json`,
`cold-error-screen.json`, `cold-error-json-long.json`, `cold-error-residency.json`,
`inlining-source-audit.json` and `inlining-checkpoint.json`.

## Fractional heap controls and async lifetime audit (2026-10-26)

A fractional-heap diagnostic tests 1.5 and 1.75 MiB against the current
2 MiB initial heap per worker. An initial 27-trial screen validates 2,167,421
requests. Smaller heaps save around 1 MiB for catalog/JSON, but gateway can
grow an extra time because its 6/7 MiB intermediate capacity remains below
the 8 MiB threshold for 65% target utilization. A second 27-trial screen
validates 2,155,655 requests with that threshold reduced to 6 MiB; it avoids
that particular growth cliff. Both diagnostics check exact initial capacities
and error/prototype/finally behavior. Production source keeps its 8 MiB threshold.

The full follow-up uses 1.5 MiB with 65% utilization above 6 MiB, against
current and original frozen Offscript builds and QuickJS. Three rotated rounds,
fresh processes, two workers, keepalive, five-second measurements after warmup,
compiler-child isolation and full response validation cover all ten cases.
No builds, tests or profilers overlap the 120 timed trials, which validate
4,313,485 requests. Medians (RSS from smaps_rollup during load):

| Case | Current RPS | 1.5 MiB RPS | Current RSS MiB | 1.5 MiB RSS MiB | QuickJS RSS MiB |
|---|---:|---:|---:|---:|---:|
| gateway, 32 clients, 0 ms | 5,144 | 5,229 | 25.68 | 27.01 | 18.46 |
| gateway, 32 clients, 5 ms | 3,645 | 3,625 | 26.12 | 27.36 | 19.22 |
| gateway, 128 clients, 0 ms | 4,813 | 4,648 | 45.05 | 38.66 | 31.29 |
| gateway, 128 clients, 5 ms | 4,839 | 4,627 | 48.29 | 41.83 | 31.94 |
| json, 32 clients | 1,525 | 1,510 | 21.62 | 20.20 | 15.09 |
| json, 128 clients | 1,510 | 1,491 | 25.42 | 23.51 | 19.14 |
| products, 32 clients | 25,700 | 25,523 | 21.96 | 20.11 | 13.97 |
| proxy, 32 clients | 976 | 961 | 42.18 | 39.89 | 34.57 |
| proxy, 128 clients | 781 | 749 | 100.60 | 99.27 | 92.34 |
| stats, 32 clients | 42,119 | 41,679 | 21.80 | 20.17 | 13.96 |

The smaller heap reduces busy gateway RSS by 6.4–6.5 MiB, but loses 3.4–4.4%
throughput against the current runtime. Proxy/128 loses 4.0%; JSON loses about
1%. Gateway/32 actually consumes about 1.3 MiB more, because its total retained
GC capacity becomes 6 MiB rather than 4 MiB. These tradeoffs do not justify
changing the default. Every candidate remains faster than the original frozen
baseline, but that does not erase its regression against the current runtime.
The fractional runner is a separately linked diagnostic executable, so these
cross-binary differences are not attributable solely to heap policy. The earlier
within-runner sweeps isolate the heap sizes more directly; none establishes
the full memory target without a performance tradeoff.

The current production build is within the user's 10% tolerance only for
proxy/128 (8.9% median overhead). Other cases remain 22–57% above QuickJS.
The smaller-heap candidate is within 10% only for proxy/128 too (7.5%); other
cases remain 15–46% above. This is not broad practical memory parity. These are
process RSS measurements; earlier separate backing-aware profiles still apply,
and no compiled-file unmapping is involved in this experiment.

A separate representation audit finds only 22,976 bytes of Number/StackF64
objects in the 1,960,256-byte suspended 128-request gateway guest graph (1.17%).
Immediate numbers could still reduce allocation traffic and CPU time, but that
live-graph bound does not support treating number boxing as the main source of
the gateway residency gap. A conservative reachability check identifies only
54 unreachable functions in the catalog module, with about 124 KiB of estimated
standalone machine code. Neither audit justifies a broad representation rewrite
or a claim of multi-MiB savings by itself.

The next measured candidate promotes eligible native-async bindings and clears
frame references before await when no reachable continuation or exception
handler can read them. Captured closure cells retain their existing shared
ownership. Validation and performance results are recorded separately below;
the heap experiment does not include this source change.

Evidence under `target/http-memory-parity/`: `fractional-heap-screen.json`,
`fractional-threshold-screen.json`, `fractional-threshold-comparison.json`,
`fractional-threshold-decision.json`, `fractional-heap-probe/behavior-results.json`,
`fractional-threshold-probe/behavior-results.json`, `numeric-representation-audit.json`
and `reachability-probe/catalog-native-cost.json`.

## Native async bindings and suspension lifetimes (2026-10-26)

Native HTTP async functions now participate in the existing binding promotion
pass. Eligible uncaptured bindings use Wasm locals, which the continuation
lowerer already knows how to spill into per-invocation GC frames. Captured
variables retain shared lexical cells; legacy async/generator lowering keeps
its existing fallback. Before an await, frame references are cleared when no
reachable continuation can read them. The reachability analysis includes loop
backedges, rejection continuations and synchronous exception handlers. It
conservatively ignores intervening writes, so it can retain extra references
rather than incorrectly releasing a value. Saved operands and settlement
callbacks keep their previous ownership rules. Ordinary JavaScript needs no
source changes, and there are no new runtime caches or host crossings.

A regression test holds a large generated string across a pending promise:
a dead local releases over 400 KiB compared with controls that read the string
later or capture it in a closure. Existing escaped-closure, receiver, arguments,
loop, exception/finally, cancellation, streaming and parallel activation tests
continue to pass. The targeted suites total **191 passing tests** (44 unit and
147 integration), plus the staged gateway diagnostic, CLI run/compile/TypeScript
checks and formatting validation.

For 128 suspended gateway requests over two workers, explicit-GC guest live
bytes fall **1,960,256 → 1,728,832 (11.8%)** while both upstreams are pending,
and **1,724,800 → 1,390,976 (19.4%)** after half the upstream responses arrive.
The corresponding QuickJS figures are 2,860,972 and 2,454,684 bytes. These are
live guest graphs, not RSS; QuickJS also includes its bytecode in that census.
Offscript's before/after-completion live bytes remain exactly unchanged, so this
reduces pending lifetimes rather than hiding an increased post-request root set.

Four fixed-work allocation profiles (1,000 requests, 128 clients) show smaller
allocation changes than the live-graph reduction: JSON 543,457 → 540,977 guest
bytes/request (−0.46%); gateway 120,119 → 119,236 (−0.74%); catalog unchanged
at 96,464. Proxy is essentially unchanged: about +0.02% including its incoming
body buffers. Most of this candidate's memory benefit comes from shorter
lifetimes, rather than fewer bytes allocated in total.

Three alternating fresh-process rounds cover the full matrix with both Offscript
builds and QuickJS: **90 timed trials, 3,175,483 validated requests**. Each uses
two workers, keepalive, 2 MiB initial heaps, unchanged GC utilization/idle policy,
five seconds after warmup, isolated compilation and smaps_rollup RSS. Builds,
tests and profiling do not overlap timed runs. Medians:

| Case | Previous RPS | Async RPS | Previous p99 ms | Async p99 ms | Previous RSS MiB | Async RSS MiB | QuickJS RSS MiB |
|---|---:|---:|---:|---:|---:|---:|---:|
| gateway, 32 clients, 0 ms | 5,097 | 5,291 | 9.00 | 8.74 | 25.43 | 25.72 | 18.32 |
| gateway, 32 clients, 5 ms | 3,619 | 3,649 | 11.69 | 11.35 | 26.06 | 26.17 | 19.20 |
| gateway, 128 clients, 0 ms | 4,898 | 4,980 | 49.96 | 48.94 | 43.21 | 44.43 | 30.18 |
| gateway, 128 clients, 5 ms | 4,834 | 4,940 | 45.69 | 44.91 | 47.90 | 47.12 | 31.00 |
| json, 32 clients | 1,522 | 1,540 | 25.00 | 24.18 | 21.82 | 21.41 | 15.13 |
| json, 128 clients | 1,506 | 1,521 | 89.51 | 91.00 | 25.13 | 24.93 | 18.85 |
| products, 32 clients | 25,663 | 25,759 | 2.10 | 2.09 | 21.82 | 21.57 | 13.99 |
| proxy, 32 clients | 967 | 990 | 46.78 | 47.31 | 42.24 | 41.54 | 35.06 |
| proxy, 128 clients | 787 | 786 | 215.03 | 204.72 | 99.92 | 99.79 | 94.09 |
| stats, 32 clients | 41,617 | 42,035 | 1.54 | 1.42 | 21.84 | 21.41 | 14.10 |

Gateway gains 0.8–3.8% throughput and improves median p99 in all four cases,
with RSS changes from −0.79 to +1.23 MiB. Proxy/32 gains 2.5% throughput and
saves 0.70 MiB, with 0.52 ms higher p99. Proxy/128 throughput is effectively
unchanged (−0.1%), with 4.8% lower p99 and 0.13 MiB less RSS. The catalog changes
are small; this does not establish a separate optimization for synchronous code.

Six additional alternating 15-second JSON/128 trials validate 136,322 requests.
Previous versus async medians are 1,506 / 1,528 RPS, 100.00 / 97.00 ms p99 and
25.68 / 25.52 MiB RSS. One async sample is substantially slower (1,444 RPS,
177.53 ms p99), while the other two reach 1,528–1,531 RPS and 87.48–97.00 ms.
It remains in the results; no external cause is established. The medians favor
the change, but the data does not justify a universal tail-latency guarantee.

**Keep the async change**, consistent with the user's acceptance of modest RSS
increases for useful throughput/latency improvements. Do not change heap defaults.
The full matrix still reaches the practical 10% QuickJS memory tolerance only
for proxy/128, at 6.1% extra RSS. Other cases remain **18.5–54.2% higher**.
The reduction in live pending objects has not, by itself, achieved broad RSS
parity. The following separate residency profiles account for retained GC pages
and compiled backing without using their timings as performance evidence.

Evidence under `target/http-memory-parity/`: `async-binding-comparison.json`,
`async-binding-json-long.json`, `async-binding-allocation-comparison.json`,
`async-binding-pending-comparison.json`, `async-binding-integration-results.json`,
`async-binding-unit-results.log`, `async-binding-cli-validation.json`,
`async-binding-source-audit.json` and the frozen `async-binding/hashes.json`.

Four separate profiles defer the initial GC diagnostic and preserve the page
residency snapshot before their final census. After 1,000 requests at 128 clients:

| Case | Build | RSS + extra compiled backing MiB | Resident GC MiB | Compiled backing MiB |
|---|---|---:|---:|---:|
| gateway | array-capacity | 44.34 | 16 | 5.25 |
| gateway | async-binding | 39.54 | 12 | 5.14 |
| json | array-capacity | 25.35 | 4 | 4.77 |
| json | async-binding | 25.17 | 4 | 4.73 |

The short gateway profile has one worker at 4 MiB and one at 8 MiB in the async
build, versus both at 8 MiB previously. This is real resident-memory reduction
at that point, not merely removed process mappings. However, **every sustained
128-client gateway trial still reaches 16 MiB total GC capacity in both builds**.
Catalog/JSON and gateway/32 retain 4 MiB; proxy/128 retains 8 MiB; all of these
capacities are also unchanged. The shorter profile must not be substituted for
the sustained-load RSS matrix. The 0.12 MiB reduction in gateway compiled
backing and 0.03 MiB in JSON are real but too small to close the remaining gap.
See `async-binding-residency.json` and `async-binding-checkpoint.json`.


## Native async capabilities and bounded name reuse (2026-10-26)

Post-GC heap snapshots at the gateway growth threshold account for every live
object and reference reachable from the captured roots. Three snapshots contain
1,062,816–1,161,136 live bytes and 1,048–1,158 Promise-shaped objects per worker,
plus hundreds of resolver/rejector closures. The diagnostic records exact GC
reference layouts, validates every edge and computes dominators; nested retained
subtrees must not be added together. Instrumented snapshots are not RSS or timing
measurements. The temporary Wasmtime snapshot patch was restored before building
any production candidate.

The retained change gives each compiled native async frame its result Promise
and a scalar once-only completion flag. It removes the constructor's two resolver
closures and their captured bindings. The flag is set before adopting a returned
value, and completed frame references are cleared. Queued adoption jobs and
escaped lexical closures retain their own references. Ordinary application code,
request ownership, Promise identity, exception handling and microtask ordering
keep their existing behavior.

The decoded static-name cache now uses two entries per bucket, with the same
128-name limit, 64-UTF-16-unit admission limit and two existing GC arrays. A hit
in the second entry promotes it within the pair. The regression test alternates
two colliding names without allocating after warmup, including across collections;
the existing content, unknown-offset and retained-memory bound tests still pass.
This addresses layout-sensitive name reconstruction: one rejected candidate
added about 1 KiB/request of decoded-name allocation on the products route.
Focused stats profiles had identical allocation counts in all three earlier
builds, so those name allocations do **not** explain the stats throughput loss.

Two internal-observer experiments were rejected. Omitting unused child Promises
reduced the pending graph further, but the first implementation lost about 4%
stats throughput; separating the observer runner still lost about 5% and slowed
gateway cases. Public `then()`, `Promise.all()` and their reaction runner are
restored to the previous implementation. Reserving a fifth reaction slot was
also unnecessary for Offscript: its four-element arrays already reserve seven slots.

All **194 targeted checks pass** (45 unit, 149 integration), plus the staged
pending census, CLI run/compile/compiled-module/native-TS/checked-TS checks and
formatting. The original frozen baseline and empty root `app.js` are unchanged.

For 128 suspended gateway requests over two workers, explicit-GC live bytes fall
**1,728,832 → 1,655,200 (4.26%)** with both upstreams pending and
**1,390,976 → 1,341,920 (3.53%)** after half the upstream responses arrive.
Startup and completed live bytes each rise by only 96 bytes across both workers;
incremental post-request retention remains exactly unchanged. QuickJS pending
live bytes are 2,862,296 in the final candidate, including its bytecode. These
figures describe live guest graphs, not process RSS or retained semispace capacity.

Four fixed-work allocation profiles use 1,000 requests and 128 clients. JSON guest
allocation falls 540,977 → 540,657 bytes/request (0.059%); gateway falls
119,236 → 118,756 (0.40%); products remains 96,464. Proxy traffic is essentially
unchanged once its roughly 2 MiB/request of incoming GC byte buffers is included;
small chunk-count differences are not attributed to the optimization. The final
JSON profile avoids about 160 bytes/request of repeated static-name decoding.
The larger live-graph reduction primarily comes from shorter retained structures.

Three rotated fresh-process rounds cover the full matrix with both Offscript builds
and the corresponding QuickJS builds: **120 trials, 3,623,474 validated requests**.
Each uses two workers, keepalive, 2 MiB initial heaps per worker, unchanged GC
utilization/idle policy, five seconds after warmup, isolated compilation and
smaps_rollup RSS. Builds, tests and profilers do not overlap timed runs. Medians:

| Case | Previous RPS | Final RPS | Offscript RSS MiB | QuickJS RSS MiB | Extra RSS |
|---|---:|---:|---:|---:|---:|
| gateway, 32 clients, 0 ms | 5,239 | 5,302 | 25.57 | 18.40 | 39.0% |
| gateway, 32 clients, 5 ms | 3,627 | 3,632 | 26.05 | 19.26 | 35.3% |
| gateway, 128 clients, 0 ms | 4,978 | 5,031 | 45.21 | 31.37 | 44.1% |
| gateway, 128 clients, 5 ms | 4,977 | 4,993 | 47.62 | 31.38 | 51.7% |
| json, 32 clients | 1,544 | 1,545 | 21.74 | 15.01 | 44.8% |
| json, 128 clients | 1,528 | 1,525 | 25.64 | 18.77 | 36.6% |
| products, 32 clients | 25,723 | 25,928 | 21.87 | 13.91 | 57.2% |
| proxy, 32 clients | 983 | 1,001 | 42.35 | 33.85 | 25.1% |
| proxy, 128 clients | 784 | 788 | 102.00 | 93.05 | 9.6% |
| stats, 32 clients | 42,123 | 41,498 | 21.71 | 14.15 | 53.5% |

The sustained GC capacities are unchanged: 4 MiB total for the small/catalog,
JSON and 32-client cases, 16 MiB for gateway/128, and 8 MiB for proxy/128.
Only proxy/128 meets the 10% tolerance on median RSS, at **9.62% extra**.
The other cases remain **25.11–57.19% above QuickJS**. Practical memory parity
across the matrix remains unachieved.

Twenty-four additional alternating 15-second controls validate 4,402,275 requests:

| Case | Previous RPS | Final RPS | Previous p99 ms | Final p99 ms | Previous RSS MiB | Final RSS MiB |
|---|---:|---:|---:|---:|---:|---:|
| gateway/128/5 ms | 4,912 | 4,988 | 44.56 | 42.02 | 47.81 | 47.88 |
| json/128 | 1,530 | 1,530 | 88.99 | 95.97 | 25.38 | 25.70 |
| proxy/128 | 787 | 799 | 209.42 | 198.99 | 100.43 | 101.46 |
| stats/32 | 41,956 | 41,740 | 1.52 | 1.53 | 21.66 | 21.89 |

**Retain the narrowed change with these tradeoffs.** Longer gateway and proxy
controls gain about 1.5% throughput and reduce median p99 by about 5–6%, with
0.07 and 1.03 MiB more RSS. Stats loses 0.51% throughput and has almost unchanged
p99. JSON throughput is unchanged, but median p99 rises 88.99 → 95.97 ms;
its three final samples are 101.29, 91.14 and 95.97 ms versus 87.02, 94.00 and
88.99 ms previously. All samples are retained. This is not a universal latency
improvement, and the memory-parity goal is still active.

Separate fixed-work residency profiles count compiled-file backing outside RSS
without double-counting mapped aliases. Resident compiled backing falls about
5.14 → 5.00 MiB for gateway and 4.74 → 4.64 MiB for JSON. Nevertheless, total
RSS plus unmapped compiled backing rises 39.99 → 40.72 MiB and 24.83 → 25.45 MiB
in those single profiles; GC residency remains 12 and 4 MiB respectively. The
short gateway profile still does not represent the 16 MiB capacity under sustained
load. Smaller live graphs, less allocation traffic and smaller compiled backing
must not be presented as an established RSS saving.

The final candidate totals **144 timing trials and 8,025,749 validated requests**.
Including the two rejected candidates, this follow-up covers 384 trials and
15,224,426 requests. The next memory investigation should classify ordinary
steady-serving native code/module metadata, host allocations and GC capacity
without invoking diagnostic allocator or live-GC paths in the measured server.

Evidence under `target/http-memory-parity/`: `growth-async-comparison.json`,
`growth-graph-findings.json`, `growth-graph-probe/analysis.json`,
`async-capability-v3-comparison.json`, `async-capability-v3-long.json`,
`async-capability-v3-pending-comparison.json`,
`async-capability-v3-allocation-comparison.json`, `async-capability-v3-residency.json`,
`async-capability-stats-allocation-comparison.json`,
`async-capability-v3-source-audit.json` and `async-capability-v3-checkpoint.json`.

## Ordinary-serving memory attribution (2026-10-26)

The profiler now has `--production-residency`: external smaps/pagemap/mincore
sampling, no diagnostic endpoint, no forced collection, no Wasm allocation
counters, and the ordinary idle-collection policy. `--seconds` adds a timed load
after 0.5 seconds of warmup; these instrumented timings are not performance
benchmarks. The `stats` route is also supported. Previous diagnostic modes remain
available. The allocator tracker is a **build feature**, not something enabled
by `--memory-diagnostics` alone; this production binary was built with only
`http` and `http-quickjs`.

Two fresh-process rounds rotate engine order across eight workload/concurrency
cases: **32 profiles and 1,021,078 validated requests including warmup**. Both
engines use two workers, identical applications, persistent clients and the same
Rust transport. Offscript uses 2 MiB initial heaps per worker and an isolated compiler
that exits before serving. Responses are checked before/after, with status and
byte counts checked during load. No runtime code or binaries changed.

The table partitions the difference in process RSS immediately after draining
traffic, before ordinary idle collection. Values are medians of two profiles in
MiB. Native executable entries exclude anonymous private copies; those belong to
the anonymous column. Small shared-library/other mapping differences explain the
remaining rounding/residual. Anonymous pages include GC heaps, host allocations,
stacks and private file copies; this mode does not claim exact live-byte or
host-versus-GC attribution.

| Case | Total RSS gap | Anonymous gap | Native executable gap | Compiled Wasm mappings | Compiled backing outside RSS |
|---|---:|---:|---:|---:|---:|
| products / 32 | 7.43 | 3.14 | 0.31 | 3.94 | 0.81 |
| stats / 32 | 7.20 | 3.10 | 0.10 | 3.96 | 0.78 |
| JSON / 32 | 6.28 | 2.14 | 0.03 | 4.09 | 0.59 |
| JSON / 128 | 6.72 | 2.53 | 0.05 | 4.09 | 0.59 |
| gateway / 32, 5 ms | 6.81 | 1.86 | 0.32 | 4.58 | 0.46 |
| gateway / 128, 5 ms | 13.85 | 9.03 | 0.22 | 4.56 | 0.49 |
| proxy / 32 | 5.86 | 1.40 | 0.27 | 4.15 | 0.53 |
| proxy / 128 | 9.39 | 4.83 | 0.33 | 4.18 | 0.50 |

The last column is additional resident compiled-file backing, measured separately
and excluded from the RSS gap. Add it only once when accounting for the compiled
memfd's total cost. Compiled mappings include machine code and data/metadata;
they are not allocations in the guest GC heap.

After three seconds without application traffic, normal idle GC discards about
3.57–3.58 MiB in the small cases, 15.56 MiB in gateway/128, and 7.57 MiB in
proxy/128. The corresponding process RSS falls by essentially those amounts.
For example, gateway/128 falls from 46.89 to 31.33 MiB; QuickJS remains at
33.04 MiB. Products falls from 21.48 to 17.91 MiB versus QuickJS's 14.06 MiB.
Logical heap capacity stays available for the next burst. This demonstrates
reclaimable resident capacity; it does not establish an equivalent saving during
continuous traffic or rule out every possible retention issue.

The useful distinction is now measured in ordinary serving: most of the small
workload gap is compiled Wasm mappings plus anonymous memory, while the native
executable difference is only 0.03–0.33 MiB in these profiles. Gateway/128 adds a
large active-heap-capacity cost. Reducing allocation traffic remains useful, but
cannot remove the compiled image's resident footprint. Reaching 10% across the
matrix therefore needs materially smaller compiled/runtime representations as
well as less heap pressure. Broadly disabling inlining was already rejected for
its throughput cost; dropping mappings while retaining the same memfd backing
would not solve this problem.

The prior three-round benchmark remains the performance/memory comparison:
only proxy/128 is within 10% on median peak sampled RSS (9.62% extra), and other
cases remain 25–57% above QuickJS. These additional profiles explain the gap;
they do not constitute a new optimization or establish memory parity.

Evidence: `target/http-memory-parity/ordinary-residency-summary.json`, individual
reports and exact sampler snapshot under `ordinary-residency/`. Both legacy
diagnostic modes also complete fixed-request smoke runs after the profiler change.

## Truthiness simplification and the 10% memory target (2026-10-26)

Boolean conversion and branch conditions now share one direct i32 predicate.
The old path repeated immediate/type checks through `ToBoolean` and `is_true`;
for/while/do-while lowering also converted the same condition twice. Removing
that work preserves condition evaluation, short-circuit values and object
identity. It adds no guest allocations, caches or retained references, and
ordinary application code benefits without TypeScript annotations.

All **195 targeted checks and five CLI checks pass**. The new regression checks
20 value categories, short-circuiting, loop evaluation counts and the absence of
user coercion hooks, with binding optimization both enabled and disabled. Its
initial fixture used unsupported generic `String.slice`; the frozen baseline
failed the same fixture. Replacing that fixture with supported dynamic string
construction passes on both builds, with the runtime library unchanged between
the existing-test and corrected-regression runs. This change preserves existing
BigInt behavior; it does not extend BigInt support. The vendored macro has a
pre-existing rustfmt-check failure, so its established formatting is preserved.

The truthiness helper's native code shrinks from 1,456 to 928 bytes. Whole
serialized compiled images shrink only 0.66% for catalog and 0.76% for workloads;
gateway size is unchanged. Some gateway async continuations grow while other
functions shrink, consistent with changed inlining decisions. This is a CPU
improvement, not a material compiled-memory reduction. Compiler policy and heap
defaults remain unchanged.

The full comparison uses three rotated fresh-process rounds, five seconds after
warmup, with the same two workers, application, keepalive clients and response
validation. Compilation exits before serving; no builds or profilers overlap
timing trials. Both 1 and 2 MiB initial per-worker heaps are compared with the
previous build at 2 MiB and QuickJS. Values below are medians of peak sampled
process RSS, in MiB; resident compiled backing outside RSS is accounted for
separately in the profiles below.

| Case | QuickJS RSS | New 2 MiB RSS | Extra vs QuickJS | New 1 MiB RSS | Extra vs QuickJS |
|---|---:|---:|---:|---:|---:|
| products / 32 | 13.99 | 21.84 | 56.1% | 19.90 | 42.2% |
| stats / 32 | 13.98 | 21.73 | 55.4% | 19.66 | 40.7% |
| JSON / 32 | 14.93 | 21.64 | 44.9% | 19.55 | 30.9% |
| JSON / 128 | 19.21 | 25.67 | 33.7% | 23.51 | 22.4% |
| gateway / 32, 0 ms | 18.41 | 25.70 | 39.6% | 25.40 | 38.0% |
| gateway / 32, 5 ms | 19.23 | 25.90 | 34.7% | 26.12 | 35.8% |
| gateway / 128, 0 ms | 31.19 | 45.47 | 45.8% | 45.60 | 46.2% |
| gateway / 128, 5 ms | 31.54 | 47.23 | 49.8% | 47.79 | 51.6% |
| proxy / 32 | 34.68 | 41.40 | 19.4% | 41.85 | 20.7% |
| proxy / 128 | 92.14 | 102.86 | 11.6% | 99.84 | 8.4% |

**The 5–10% memory target is not met across the matrix.** Only proxy/128 with
the optional 1 MiB setting meets it on this median; the 2 MiB build is just
outside the tolerance even there. Proxy RSS is variable: the three 2 MiB samples
are 99.93, 102.86 and 104.29 MiB, versus QuickJS's 99.66, 92.14 and 91.62 MiB.
No claim of reliable proxy parity follows from one favorable configuration or
round. Other 2 MiB cases remain 19–56% higher. This is the same worker count,
and compiler memory is excluded. The closed-loop benchmark measures each
engine's own saturation throughput; it is not a comparison at equal fixed RPS.

Thirty-six longer controls use three rotated 15-second rounds. Each table cell
lists previous 2 MiB / new 2 MiB / new 1 MiB:

| Case | RPS | p99 ms | Peak sampled RSS MiB |
|---|---:|---:|---:|
| products / 32 | 25,862 / 27,568 / 26,531 | 2.09 / 2.03 / 2.05 | 21.73 / 22.04 / 19.79 |
| stats / 32 | 41,697 / 43,639 / 42,507 | 1.42 / 1.44 / 1.42 | 21.67 / 21.94 / 19.86 |
| JSON / 128 | 1,534 / 1,641 / 1,575 | 89.45 / 84.82 / 94.98 | 25.48 / 25.04 / 23.29 |
| proxy / 128 | 790 / 790 / 791 | 217.82 / 214.27 / 206.85 | 101.59 / 102.16 / 101.38 |

Retain the Boolean simplification: at 2 MiB, products/JSON/stats throughput
improves 6.6%, 7.0% and 4.7%. Proxy throughput is unchanged. RSS changes are
small and mixed; stats p99 rises about 0.02 ms. The smaller heap saves about
2 MiB on small workloads but gives up some of the new speed and makes JSON p99
6.2% worse than the previous build (12.0% worse than the new 2 MiB build).
Keep the unified CLI default at 2 MiB; the raw HTTP executable's 8 MiB default
also remains unchanged. Initial heap size is not a memory limit: gateway and
proxy grow to the same sustained capacities with either setting.

The screen, full matrix and longer controls total **180 timing trials and
15,793,912 validated requests**. Evidence under `target/http-memory-parity/`:
`truthiness-screen.json`, `truthiness-comparison.json`, `truthiness-heap-long.json`,
`truthiness-size.json`, `truthiness-validation-results.json`,
`truthiness-cli-validation.json` and `truthiness-source.diff`.

Six separate ordinary-serving profiles validate another 269,100 requests
including warmup. The profiler now accepts `--gc-heap-mib` (default 2) for this
comparison. It does not force GC or enable allocation counters; the normal
idle policy remains active. These are attribution samples, not additional
performance trials. Values below are immediately after traffic drains:

| Case / build | RSS MiB | RSS + outside compiled backing MiB | Anonymous RSS MiB | RSS after idle MiB |
|---|---:|---:|---:|---:|
| products / previous 2 MiB | 21.36 | 22.14 | 7.26 | 17.79 |
| products / new 2 MiB | 21.38 | 22.03 | 7.02 | 17.80 |
| products / new 1 MiB | 19.59 | 20.19 | 5.25 | 18.02 |
| JSON / previous 2 MiB | 25.53 | 26.12 | 11.07 | 21.95 |
| JSON / new 2 MiB | 25.37 | 25.91 | 11.15 | 21.79 |
| JSON / new 1 MiB | 22.88 | 23.42 | 8.50 | 21.30 |

The smaller heap reduces resident anonymous memory during traffic; the idle
catalog footprints converge after ordinary collection discards unused pages.
The new 2 MiB build's memory footprint is essentially unchanged. Resident
compiled backing outside RSS is still 0.54–0.78 MiB in these samples; merely
removing its mappings would not reclaim that memory. Anonymous residency is not
an exact live-byte or host-versus-GC split. One profile per variant is sufficient
to illustrate this distinction, not to establish a small RSS improvement.
Evidence: `truthiness-residency.json`, `truthiness-source-audit.json` and
`truthiness-checkpoint.json`. The next memory candidate must address a material
part of the compiled image or active anonymous footprint while preserving the
measured speed; this predicate simplification alone does not reach the target.

## Smaller compiled helpers with selective inlining (2026-10-26)

Wasmtime's combined caller/callee size limit allowed large helpers to be copied
into many small callers. The local compiler now keeps callees above 250 IR size
units shared, preserving the existing small-callee rule, ABI restrictions and
combined limit of 2,000. This is a general compiler heuristic, with no application
names or HTTP-specific exceptions. Heap sizes, growth policy, idle reclamation,
frontend lowering and guest allocation representations are unchanged.

An isolated diagnostic compared ceilings of 100, 250, 500, 1,000 and 2,000 across
stats, JSON and delayed gateway: **45 trials and 3,739,097 validated requests**.
The 250 ceiling was the only reduced ceiling whose median throughput matched or
exceeded the control in all three cases. Those diagnostic engines initialize a
compiler in every serving process; their absolute RSS is not the production
comparison. Five probe configurations pass matching-load, GC, trap and
configuration-mismatch checks. The temporary diagnostic source patch was restored
before applying the production change.

The production candidate passes **195 runtime checks and five CLI checks**.
The Wasmtime patch and provenance record include the compiler change. Compiled
images shrink materially:

| Application | Previous serialized MiB | New serialized MiB | Reduction |
|---|---:|---:|---:|
| catalog | 4.669 | 3.544 | 24.10% |
| workloads | 4.602 | 3.496 | 24.03% |
| gateway | 5.000 | 3.715 | 25.71% |

These are native compiled images, not raw Wasm download sizes. Frontend source is
unchanged; fresh frontend outputs have small byte-level variation, so raw Wasm
byte identity is not claimed. The compiled-size difference is much larger than
that variation. The production serving engine has compiler initialization disabled
and loads a sealed file from its exited compiler child.

The full matrix uses three rotated fresh-process rounds, five seconds after
warmup, two workers in both engines, 2 MiB initial Offscript heaps, persistent
connections and unchanged response validation. No builds, tests or profilers
overlap timing trials. **90 production trials validate 3,324,373 requests**.
RSS values are medians of peak smaps_rollup samples in MiB:

| Case | Previous RPS | New RPS | RPS change | Previous RSS | New RSS | QuickJS RSS | Extra vs QuickJS |
|---|---:|---:|---:|---:|---:|---:|---:|
| gateway / 32, 0 ms | 5,591 | 5,675 | +1.50% | 25.19 | 24.18 | 18.41 | 31.3% |
| gateway / 32, 5 ms | 3,640 | 3,636 | -0.12% | 25.84 | 24.73 | 19.36 | 27.7% |
| gateway / 128, 0 ms | 5,328 | 5,301 | -0.50% | 44.99 | 43.32 | 30.02 | 44.3% |
| gateway / 128, 5 ms | 5,275 | 5,311 | +0.68% | 47.48 | 46.51 | 31.03 | 49.9% |
| JSON / 32 | 1,654 | 1,688 | +2.07% | 21.55 | 20.57 | 14.98 | 37.3% |
| JSON / 128 | 1,626 | 1,673 | +2.89% | 25.35 | 24.26 | 18.80 | 29.0% |
| products / 32 | 27,467 | 27,746 | +1.02% | 21.95 | 20.64 | 13.86 | 48.9% |
| proxy / 32 | 1,027 | 1,000 | -2.58% | 42.63 | 40.66 | 34.20 | 18.9% |
| proxy / 128 | 799 | 806 | +0.89% | 101.22 | 99.50 | 92.00 | 8.1% |
| stats / 32 | 43,061 | 43,346 | +0.66% | 21.86 | 20.75 | 13.83 | 50.0% |

Median RSS falls by **0.97–1.97 MiB across the matrix**, but practical memory
parity is still unachieved. Only proxy/128 meets the 10% tolerance on its median;
the other cases remain **18.9–50.0% above QuickJS**. Individual samples still
vary. For example, one previous gateway/128/5 ms run retained 12 MiB of GC
capacity while most retained 16 MiB. Keep all samples rather than attributing
every RSS difference to compiled code. Saturation throughput differs between
engines; this is not an equal-fixed-RPS comparison.

The short proxy/32 slowdown and several tail-latency differences warranted
**42 alternating 15-second controls**, validating another **5,336,140 requests**.
Each cell below lists previous / new medians:

| Case | RPS | p99 ms | Peak sampled RSS MiB |
|---|---:|---:|---:|
| gateway / 128, 0 ms | 5,182 / 5,355 | 48.98 / 47.61 | 45.48 / 43.58 |
| gateway / 128, 5 ms | 5,278 / 5,293 | 39.83 / 39.97 | 48.05 / 46.75 |
| JSON / 32 | 1,647 / 1,691 | 23.56 / 24.99 | 21.68 / 20.48 |
| JSON / 128 | 1,630 / 1,689 | 87.48 / 80.00 | 25.60 / 24.76 |
| proxy / 32 | 1,023 / 1,046 | 43.84 / 43.93 | 42.95 / 41.52 |
| proxy / 128 | 788 / 805 | 199.49 / 193.73 | 102.73 / 101.44 |
| stats / 32 | 43,118 / 43,745 | 1.44 / 1.44 | 21.87 / 20.74 |

**Retain this tradeoff.** Longer median throughput rises 0.29–3.61% and RSS
falls 0.84–1.91 MiB. The short proxy throughput loss does not repeat on the longer
median, although samples vary substantially: new proxy/32 includes a 953 RPS
run as well as runs around 1,046 RPS. JSON/32 p99 increases **1.42 ms (6.04%)**;
gateway/128/5 ms and proxy/32 p99 increase about 0.14 and 0.10 ms. JSON/128,
gateway/128/0 ms and proxy/128 p99 improve; stats is essentially unchanged.
Both builds have a slow JSON/128 sample around 153–158 ms, retained in the data.
This is not a claim that every latency percentile improves. The production
comparison totals **132 timing trials and 8,660,513 validated requests**; including
the diagnostic screen, there are 177 trials and 12,399,610 requests.

Eight separate ordinary-serving profiles validate **253,504 requests including
warmup**, with no forced GC, counters or idle-policy override. One profile per
variant explains residency rather than establishing timing improvements. Values
below are immediately after traffic drains, before ordinary idle collection:

| Case / build | RSS MiB | RSS + outside compiled backing MiB | Anonymous RSS MiB |
|---|---:|---:|---:|
| products / previous | 21.39 | 22.05 | 7.16 |
| products / new | 20.08 | 20.68 | 7.16 |
| JSON / previous | 25.32 | 25.91 | 11.18 |
| JSON / new | 24.11 | 24.45 | 10.81 |
| gateway / previous | 46.41 | 46.87 | 31.20 |
| gateway / new | 45.19 | 45.59 | 31.05 |
| proxy / previous | 96.21 | 96.81 | 81.57 |
| proxy / new | 92.08 | 92.50 | 78.22 |

Resident compiled mappings shrink **0.87–1.22 MiB**, and outside resident backing
also decreases. GC capacities remain 4 MiB for catalog/JSON, 16 MiB for gateway
and 8 MiB for proxy in these profiles. This establishes an actual compiled-memory
reduction rather than a mapping-only RSS effect. The larger proxy RSS difference
also includes 3.35 MiB less anonymous memory; that extra difference is not proven
to result from the compiler heuristic. The profiler counts outside backing once,
separately from RSS, and does not claim to partition anonymous pages into exact
host and GC live bytes.

Evidence under `target/http-memory-parity/`: `callee-ceiling-screen.json`,
`callee-ceiling-screen-decision.json`, `callee-ceiling-production-size.json`,
`callee-ceiling-comparison.json`, `callee-ceiling-matrix-deltas.json`,
`callee-ceiling-long.json`, `callee-ceiling-residency.json`,
`callee-ceiling-integration-results.json`, `callee-ceiling-cli-validation.json`,
`callee-ceiling-source-audit.json` and `callee-ceiling-checkpoint.json`.
