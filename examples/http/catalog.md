# Catalog HTTP benchmark

`catalog.js` ports `examples/wasi_http_component/app.ts` from the adjacent
Perry checkout. It keeps the six products, class, three filtering passes,
price sort, lookup, map/reduce aggregation, JSON responses, routes, and error
statuses. Every request computes its response; only the product data persists.
The handler is synchronous, as in the original catalog.

The application runs unchanged on Ferroscript's Wasm and embedded QuickJS
engines. The initial port required no compiler or HTTP runtime changes; later
general runtime improvements are recorded in the README. The current HTTP
compiler uses the generic JavaScript backend; this is not a
measurement of native TypeScript lowering.

## Compatibility adaptations

Application-local helpers replace APIs missing from Ferroscript:

- Query parameters use an array of pairs instead of `Map`, preserving the first
  duplicate value and handling names such as `__proto__` safely.
- Distinct category counting uses an array instead of `Set`.
- Percent decoding validates UTF-8, rejects malformed sequences, and converts
  `+` to a space. The route check uses decimal character tests instead of RegExp.
- Case conversion covers ASCII and Latin-1 capitals, sufficient for these
  products. It is not a complete Unicode `toLowerCase` implementation.
- URL handling extracts the path and query from the HTTP host's absolute URL.
  It does not implement WHATWG URL normalization, dot-segment resolution, or
  general relative URL parsing. The benchmark uses ordinary normalized paths.
- Native HTTP `Response` objects replace the original adapter's small response
  class. Content type, the `Allow` header, response text, and trailing newlines
  are preserved. The original health service name is retained for comparison.

These helpers run on both engines. The original TypeScript source is used only
as a correctness oracle under Deno; it is not a timed competitor.

## Running the comparison

Build the HTTP server with the optional QuickJS reference enabled, then run:

```sh
./scripts/cargo.sh build --release --locked -j 2 --features http-quickjs --bin ferroscript-http
python3 scripts/bench-http-catalog.py \
  --fresh-case --isolate-compilation \
  --oha /path/to/oha --deno /path/to/deno \
  --oracle ../../PerryTS/perry/examples/wasi_http_component/app.ts \
  --output target/http-catalog-new-run
```

The optional oracle argument checks the original catalog's complete response
bodies against all 34 fixtures and against both engines. The fixtures also run
without a Perry checkout. `--validate-only` skips load generation. Validation
checks statuses, JSON values, headers, newlines, actual reuse of one TCP socket,
and connection closure. It runs before and after load for every server process.

Defaults are three repetitions of three seconds per case, after 350 ms warmup;
one and 32 clients; one and two independent application workers; and persistent
connections versus a fresh connection per request. Only one load test runs at
a time. Server and client processes use separate CPU sets (`--server-cpus 2,3`
and `--client-cpus 6,7`), with two CPUs available to each. Engine/worker and case
orders rotate. Use `--fresh-case` for comparisons between conditions: without it,
one server handles all conditions in a repetition, so accumulated request
history can affect later measurements. This is a closed-loop HTTP/1.1 test,
not an open-loop latency SLA.

To expose changes during a server's lifetime with 32 clients and two workers:

```sh
python3 scripts/bench-http-catalog-soak.py --oha /path/to/oha \
  --isolate-compilation \
  --output target/http-catalog-new-soak
```

This uses the products route, holds connections open for a continuous 30-second
load, and records completed-request rates in five-second windows. Two fresh
runs per engine rotate their order; there is no timed warmup. All response
fixtures run before and after each load. The other benchmark checks the
original TypeScript oracle; the soak uses those same fixed fixtures.

The two timed routes are filtered products and inventory statistics. Oha checks
status success and the harness checks aggregate body bytes throughout load;
complete content checks run before and after load. The report preserves raw
oha output, repetitions, medians/ranges, latency percentiles, server CPU cost,
runtime counters, source/binary hashes, and process RSS/PSS. With
`--isolate-compilation`, each Wasm server starts a compiler child, loads the
child's serialized module from a private pipe, and waits for the compiler to
exit before serving. The compiler's peak RSS and elapsed time are reported in
startup metadata separately from the serving process's RSS, peak RSS, PSS,
private dirty pages, and anonymous memory. Serving memory includes the Rust
host, compiled code, and all guest workers. It is not just the guest heap.
Without that flag, the serving process also retains compilation memory.
Isolation does not eliminate compilation cost or its transient memory peak.

The equivalent server commands are:

```sh
target/release/ferroscript-http --isolate-compilation --workers 2 examples/http/catalog.js
target/release/ferroscript-http --engine quickjs --workers 2 examples/http/catalog.js
target/release/ferroscript-http --engine quickjs --quickjs-native-json --workers 2 examples/http/catalog.js
```

`--compile-only target/catalog` writes `.wasm` and `.cwasm` artifacts and prints
compiler metrics without starting a server. Rust embedders can pass an already
prepared `wasmtime::Module` in `ServerConfig.prepared_module`. The CLI's isolated
loader accepts only output produced by its own compiler child; it does not
deserialize arbitrary native-code artifact files.

To compare initial Wasmtime GC heaps with the same catalog:

```sh
python3 scripts/bench-http-heaps.py --oha /path/to/oha --quickjs \
  --heaps 8 1 4 2 --seconds 10 --repetitions 3 \
  --output target/http-heap-new-run
```

This uses two workers, 32 persistent clients, both routes, fresh processes,
rotated conditions, and isolated compilation. `--oracle` and `--deno` enable
the same original-TypeScript validation. Memory and actual heap capacities
are sampled every two seconds. The optional QuickJS control enables native
JSON and slice. `--routes products --seconds 30` selects a longer products run.

For individual servers, `--gc-heap-mib 2` sets an initial 2 MiB GC heap **per
Wasm worker**. The default remains 8 MiB. This is a starting capacity, not a
limit: Wasmtime may grow it as the workload requires. It also works with
`--isolate-compilation` and `--compile-only`. Embedders can set
`ServerConfig.gc_heap_initial_bytes`, or configure a prepared module's engine
with `prepared::engine_with_gc_heap` / `compile_application_with_gc_heap`.
Prepared modules retain their engine's setting and reject a simultaneous
server override.

The metrics endpoint reports `worker_memory`, total `gc_heap_capacity_bytes`,
and total `linear_memory_bytes`, updated after each guest dispatch. These are
capacities, not live bytes or resident pages; QuickJS/native workers report
zero for these Wasm-specific fields. Compare them with process RSS/PSS rather
than adding them to RSS. Linear-memory capacity includes the HTTP packet
staging buffers and is independent of this GC setting.

QuickJS uses the same Rust HTTP transport and shared JavaScript HTTP/text
libraries as Ferroscript. Its default JSON path uses the shared JS implementation;
Ferroscript now accelerates string parsing and quoting with Wasm primitives.
Use `--quickjs-native-json` on either benchmark script to measure the control
with QuickJS's built-in JSON implementation, for packet metadata and application
JSON alike. Reports record this setting, and the application remains unchanged.
Keep that control separate from historical results using the shared JSON path.
The slice wrapper also uses each engine's bulk substring operation: a Wasm
array copy in Ferroscript and the captured built-in slice in QuickJS. Ferroscript
validates and normalizes headers in Wasm; QuickJS runs the shared JS header
loops. Already normalized header values and full-length slices can reuse their
input strings. These changes preserve the application and validation rules.
The results cover a small stateless catalog, not database or outbound-I/O
workloads. See the repository README for recorded measurements.

## Profiling

Build `--features http-quickjs --bin profile` and compile the catalog with the
HTTP server's `--compile-only` option. Then run:

```sh
python3 scripts/profile-http-catalog.py target/catalog.wasm \
  --wasm-tools /path/to/wasm-tools --output target/catalog-profile
```

This profiles repeated guest dispatches with changing request IDs. Native
`perf` counters start after compilation and startup; only userspace cycles and
call chains are collected. The profile CLI also captures epoch stack samples,
which have function-entry/loop safe-point bias. Profiling excludes TCP and its
timings are not throughput results. Raw profiles and symbol maps are saved.


## HTTP allocation optimization rerun (2026-10-24)

The URL/body/header/packet changes described in [gateway.md](gateway.md#allocation-paths)
were measured against a freshly rebuilt, frozen pre-change binary. The catalog
application was unchanged; its custom query parser does not exercise the new
WHATWG URL primitives. Its gains therefore demonstrate the benefit of the
common HTTP changes separately from standard URL workloads.

Median RPS over three five-second trials, two workers and 32 persistent HTTP/1.1
clients. Each trial starts a new process; compiler children exit before serving.
Build order alternates between rounds. Both builds also run the QuickJS control
with native JSON enabled.

| Route | Initial heap per worker | Before | After | Change | Current QuickJS |
| --- | ---: | ---: | ---: | ---: | ---: |
| Products | 2 MiB | 8,126 | 10,541 | +29.7% | 7,226 |
| Products | 8 MiB | 8,849 | 11,726 | +32.5% | 7,226 |
| Statistics | 2 MiB | 13,287 | 21,644 | +62.9% | 9,201 |
| Statistics | 8 MiB | 14,298 | 23,195 | +62.2% | 9,201 |

Current serving RSS is approximately 22.0 MiB at the 2 MiB setting and 34.1 MiB
at 8 MiB, versus 13.8 MiB for QuickJS. Those figures are essentially unchanged
from the baseline; reducing allocation churn does not necessarily shrink heap
capacity. Current PSS is approximately 19.8/31.9 MiB for Wasm and 11.7 MiB for
QuickJS. The 2 MiB products/statistics p99 medians improve from 6.45/3.98 ms to
5.64/2.52 ms. QuickJS throughput changes only +1.5%/+1.3% in this rerun.

The original TypeScript application runs under Deno as the correctness oracle.
All 34 fixtures run before and after each load, with status and aggregate body
bytes checked throughout. Results are local closed-loop measurements on a
shared development machine, not deployment capacity predictions.

Raw reports, pinned commands, source/binary hashes and the comparison script
are under `target/http-web-allocations/`: `baseline-catalog-r{0,1,2}`,
`optimized-catalog-r{0,1,2}`, `run-comparison.py`, and `comparison.json`.
The existing `scripts/bench-http-heaps.py` reproduces each round with
`--heaps 2 8 --quickjs --seconds 5 --repetitions 1 --workers 2 --clients 32`.

Separate allocation diagnostics (200 sequential requests per route, one worker,
8 MiB initial heap, identical Python client headers for both builds) measured
8,584 → 6,193 guest GC allocations for products (-27.9%) and 5,329 → 2,938 for
statistics (-44.9%). These are instruction counts, not allocated bytes; the
instrumented timings are not part of the RPS comparison. Application host calls
remain zero. See `baseline-catalog-allocations/report.json` and
`optimized-catalog-allocations/report.json` in the same evidence directory.

### Bulk string search and split rerun (2026-10-24)

The unchanged catalog benefits from the HTTP runtime's Wasm string-search and
split helpers. After pausing competing database benchmarks, three five-second
trials per configuration used two workers, 32 persistent HTTP/1.1 clients,
isolated compilation and alternating before/after build order. Median RPS:

| Initial heap per worker | Route | Before | After | Gain | QuickJS, native search |
| --- | --- | ---: | ---: | ---: | ---: |
| 2 MiB | Products | 11,055 | 14,485 | +31.0% | 7,887 |
| 2 MiB | Stats | 22,014 | 27,100 | +23.1% | 9,887 |
| 8 MiB | Products | 11,827 | 15,702 | +32.8% | 7,887 |
| 8 MiB | Stats | 23,899 | 28,571 | +19.6% | 9,887 |

At 2 MiB, products/statistics p99 latencies improve from 4.22/2.32 ms to
3.34/2.04 ms. Median RSS stays around 22–23 MiB at 2 MiB initial heaps and
34–35 MiB at 8 MiB. QuickJS keeps its native `indexOf` and `split`, improving
its products/statistics throughput by 6.8%/4.9% relative to the previous wrapper.

All fixtures, status/body-byte checks and resource cleanup checks passed.
These catalog trials are part of the 108-trial, 3,541,729-request clean HTTP
matrix in `target/http-string-search-quiet/`. Its `comparison.json` records all
medians and ranges, and `provenance.json` records the inputs and binaries.
Earlier database-contended measurements are retained separately and excluded.
[The gateway report](gateway.md#bulk-string-search-and-split-2026-10-24)
describes the implementation, broader concurrency results, allocation diagnostics
and equal-request memory control. The allocation counts in the preceding section
belong to that earlier optimization; no new catalog allocation count is claimed
for this rerun.


### Bulk URL/builtin and binding rerun (2026-10-24)

The unchanged application benefits from native slice normalization, bulk URL
host/port parsing and broader generic JS binding optimization. Medians of three
five-second trials, two workers and 32 persistent HTTP/1.1 clients:

| Initial heap/worker | Route | Before RPS | After RPS | Gain | QuickJS RPS |
| --- | --- | ---: | ---: | ---: | ---: |
| 2 MiB | Products | 14,550 | 19,307 | +32.7% | 7,921 |
| 2 MiB | Stats | 27,191 | 31,072 | +14.3% | 9,932 |
| 8 MiB | Products | 15,778 | 20,492 | +29.9% | 7,921 |
| 8 MiB | Stats | 28,720 | 32,960 | +14.8% | 9,932 |

At 2 MiB, products/statistics p99 is 2.92/1.88 ms, versus QuickJS's 6.78/5.01 ms.
Runtime RSS is about 22.4 MiB with 2 MiB initial heaps and 34.3 MiB with 8 MiB;
QuickJS is about 13.7 MiB. Compilation memory is measured in a separate process.
QuickJS also uses its native slice, with reference throughput increasing about
0.6–0.7% from the previous wrapper.

These trials belong to the 108-trial, 4,311,302-request matrix in
`target/http-bulk-runtime/`. All fixtures and response/resource checks passed.
[The gateway report](gateway.md#bulk-url-parsing-numeric-builtins-and-broader-binding-optimization-2026-10-24)
contains the implementation, allocation/profiling evidence and memory controls,
including a retained-capacity regression in its delayed 128-client workload.
