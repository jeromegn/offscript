# Benchmarks

All benchmarks ran in user space on a Ryzen 9 7950X running Linux x86-64.
The [December 20, 2026 recordings](../bench/results/a67390f01/) used Offscript
`a67390f01`. On December 22 we used a [build with compact runners](../bench/results/2026-12-22/)
for standalone HTTP and executable size, and the v0.1.0 release for the
[Wasm engine comparison](#javascript-engines-in-webassembly). The CLIs were
static musl builds with embedded runtimes.

[Run the benchmarks](../bench/README.md) or recompute these tables from the
saved samples with `python3 bench/report.py`.

## User-space CatalogPage SSR

The [Hono, Zod and Preact app](../bench/ssr/app.mjs) served the same
12 products and 3,489 bytes of HTML at `GET /ssr?category=compute`.
The first three rows use the same executable. Startup includes native
compilation at launch. The precompiled row excludes the separate
`compile` command that produced the Wasm module.

| Mode | First verified response | Steady requests/s | Range (requests/s) |
| --- | ---: | ---: | ---: |
| Default tiering | 85.7 ms | 50,398 | 50,139–50,920 |
| Whole program | 4,767.1 ms | 54,638 | 53,404–55,107 |
| Precompiled Wasm | 3,220.4 ms | 63,507 | 62,122–63,932 |
| Node.js 26.13 | — | 75,981 | 75,637–76,365 |
| Bun 1.3 | — | 67,777 | 67,158–68,416 |
| Deno 2.9 | — | 98,245 | 95,180–100,698 |

Each mode ran three times with four workers on CPUs 12–15. Three load
generators on CPUs 6–11 held 128 connections in total. For the table, each Offscript
launch used an empty private cache. The OS file cache stayed intact.
First response is the median from launch through the first verified SSR
response. Steady throughput is the median of six four-second samples,
two per launch after five seconds of traffic. The range covers those
six samples. We checked the SSR response before load and six fixtures
afterward. The peer servers use Node cluster, Bun workers with port
reuse and Deno parallel workers. We report only their steady throughput.

Default tiering starts eligible functions in the interpreter and compiles
hot code as requests arrive. In the first 250 ms of traffic after the
first verified response, the default served **4,428 requests/s**
with an empty cache and **47,135 requests/s** after a restart
with the same cache. Both are medians of three launches. Empty-cache
rates varied from 4,156 to 7,530 requests/s in this short window.
[Per-launch measurements](../bench/results/a67390f01/ssr.json) include the restarts separately.

Install the dependencies in [bench/ssr](../bench/ssr/) with your package
manager. From that directory, try one server at a time.

```sh
offscript serve app.mjs --workers 4
offscript serve app.mjs --workers 4 --link whole

offscript compile --runtime http --wasm app.mjs -o catalog.wasm
offscript serve catalog.wasm --workers 4
```

## Standalone HTTP

Each server ran four workers with 128 concurrent connections over loopback
HTTP/1.1, on the same cores as the SSR test. `GET /fixed` returned
13 bytes of plaintext. `POST /json` parsed 1,024 bytes, incremented a count
and serialized the name and total. We checked the exact response bytes
before and after each timed run.

| Server | Plaintext req/s | Plaintext p99 | Plaintext peak RSS | JSON req/s | JSON p99 | JSON peak RSS |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Offscript | 415,440 | 0.59 ms | 27.5 MiB | 248,367 | 0.79 ms | 27.8 MiB |
| Node.js 26.13.0 | 410,658 | 0.69 ms | 454.5 MiB | 309,946 | 1.00 ms | 450.3 MiB |
| Bun 1.3.13 | 412,395 | 0.88 ms | 104.2 MiB | 341,346 | 2.85 ms | 118.0 MiB |
| Deno 2.9.8 | 435,832 | 0.64 ms | 88.1 MiB | 217,307 | 1.86 ms | 370.9 MiB |

Offscript compiled [the handler](../examples/http/app.js) to a 19.4 MiB
executable with `compile --runtime http`. The CLI selected the compact runner.
Bun and Deno ran that handler
through their Fetch APIs. Node ran an equivalent `node:http` server with
cluster workers. We launched a fresh server per route, warmed it for
two seconds and timed five seconds. Peak RSS sums the process high-water
marks for the server and its children. The plaintext ranges for Offscript,
Node.js and Bun overlap across the [three rounds](../bench/results/2026-12-22/standalone.json).

## Hono HTTP

These routes use the [same Hono app](../bench/ssr/app.mjs) and servers
as SSR. Offscript used default tiering. `GET /fixed` runs the router and
middleware before returning the same 13 bytes. `POST /json` parses a
1 KiB request, validates two fields with Zod, prices six items and returns
88 bytes. Each route ran for three seconds of warmup and four seconds of
measurement following the SSR traffic.

| Server | Plaintext req/s | Plaintext p99 | JSON req/s | JSON p99 |
| --- | ---: | ---: | ---: | ---: |
| Offscript | 234,349 | 0.86 ms | 142,600 | 1.52 ms |
| Node.js 26.13.0 | 190,772 | 1.50 ms | 97,008 | 2.85 ms |
| Bun 1.3.13 | 275,787 | 3.79 ms | 189,261 | 4.97 ms |
| Deno 2.9.8 | 406,928 | 0.65 ms | 201,856 | 4.03 ms |

Both HTTP tables show medians across three launches per server.
Each sample sums the three load generators’ rates and reports the
highest of their p99 latencies. The generator checks the status of every
response. The harness also checks response bodies before and after load.
[Hono samples](../bench/results/a67390f01/ssr.json) are stored alongside their SSR launches.

## Executable size

We compiled each program twice with the same Linux x86-64 CLI. The default
build selected a compact runner, which loads the native code directly.
Adding `--full-runner` includes a compiler that can recompile the bundled
Wasm at startup. Both builds kept their symbol tables.

| Program | Default (compact) | Full runner | Reduction |
| --- | ---: | ---: | ---: |
| TypeScript greeting | 6.6 MiB | 140.5 MiB | 95% |
| Plaintext and JSON server | 19.4 MiB | 141.6 MiB | 86% |
| Hono and Preact catalog | 23.8 MiB | 146.1 MiB | 84% |

Each value measures the complete executable on disk. We checked the
greeting and both servers’ responses under each runner. The compiler
chooses the full runner for programs requiring Node.js compatibility or
imported Wasm libraries. See [runner selection](standalone-targets.md#choose-a-runner),
[exact byte counts](../bench/results/2026-12-22/sizes.json) and
[reproduction steps](../bench/ssr/README.md#executable-size).

## JavaScript performance

Each suite uses its own QuickJS-NG reference binary. We report the
geometric mean of per-workload speed ratios across all shared results.
Higher is better. The [full tables](../bench/results/a67390f01/) include engine versions,
individual timings and exclusions.

| Suite | Offscript | QuickJS-NG | Hermes | V8 jitless | V8 JIT |
| --- | ---: | ---: | ---: | ---: | ---: |
| Zoo / Octane (17 scores) | 1.68× | 1.00× | 1.93× | 1.96× | — |
| Fixed work (39 workloads) | 3.27× | 1.00× | 1.54× | 2.90× | 9.77× |

- [JavaScript Zoo / Octane](../bench/results/a67390f01/zoo.json) used the stock harness
  with three fresh processes per program and engine. Offscript used default
  tiering and an empty script cache. Fifteen programs produced 17 scores,
  including latency for Splay and Mandreel.
- [Fixed work](../bench/results/a67390f01/fixed.json) measured execution of precompiled
  runtime-linked Wasm. Offscript completed all 52 selected workloads.
  All successful output digests agreed. We excluded the empty control
  and 12 workloads that Hermes could not compile.
- [Cached Octane](../bench/results/a67390f01/cached.json) used a populated script cache,
  different reference binaries and 13 throughput scores. Offscript scored
  2.25× QuickJS and Node with `--jitless` scored 1.74×.
- [CLI startup](../bench/results/a67390f01/startup.json) for a one-line script took
  36.3 ms with a fresh script cache and
  9.8 ms cached. Both medians cover 20 fresh processes
  with the runtime cache primed.

## JavaScript engines in WebAssembly

We ran Offscript v0.1.0, Javy 9.1.0 and two StarlingMonkey configurations
from ComponentizeJS 0.25.1. Offscript used its bundled Wasmtime fork.
We precompiled the other engines’ Wasm with Wasmtime 52.0.0.

| Configuration | Throughput relative to Javy | Startup | Peak RSS |
| --- | ---: | ---: | ---: |
| Offscript precompiled | 4.48× | 4.84 ms | 47.1 MiB |
| Offscript default tiering | 3.90× | 7.48 ms | 43.7 MiB |
| StarlingMonkey with NightMonkey | 1.91× | 5.80 ms | 65.0 MiB |
| Javy | 1.00× | 4.45 ms | 23.4 MiB |
| StarlingMonkey default | 0.76× | 5.48 ms | 57.7 MiB |

NightMonkey and `offscript compile` both compile JavaScript before launch.
The tiered row uses `offscript run` with a reusable cache. We timed six
iterations after four warmups in each of ten processes per workload.
Throughput is the geometric mean of per-workload speed ratios.
The separate startup test measures 80 fresh processes per configuration
printing a line and exiting with warm file caches.

Throughput and peak RSS cover the 13 workloads where all results matched.
We excluded `app-number` because Javy returned a different BigInt.
For example, `BigInt.asUintN(64, -1n)` returned `-1n` in Javy 9.1.0.
Across all 14 workloads shared with NightMonkey, precompiled Offscript
averaged 2.14× its throughput and default tiering averaged 1.88×.
NightMonkey led both modes on numeric and typed-array work.

[Reproduce the comparison](../bench/wasm-engines/) or inspect
the [samples from both passes](../bench/wasm-engines/v0.1.0.json).

## Memory for 100 sandboxes

The [embedding host](../examples/tenant_memory.rs) and
[worker harness](../bench/tenants/) keep 100 independent copies of one
application live in a single process. Each row shows the median of three
fresh processes. Values are in MiB. Average additional cost is the
difference between the two RSS medians divided by 99.

| App | Runtime | RSS at 1 | RSS at 100 | Anonymous RSS at 100 | MiB per additional instance |
| --- | ---: | ---: | ---: | ---: | ---: |
| Event processing | Offscript | 27.3 | 220.3 | 163.8 | 1.95 |
| Event processing | Node.js 26.13.0 | 57.1 | 848.4 | 610.5 | 7.99 |
| Event processing | Bun 1.3.13 | 53.3 | 349.4 | 317.0 | 2.99 |
| Event processing | Deno 2.9.8 | 46.2 | 772.5 | 566.4 | 7.34 |
| Catalog | Offscript | 34.2 | 312.5 | 251.7 | 2.81 |
| Catalog | Node.js 26.13.0 | 74.0 | 1,705.4 | 1,456.0 | 16.48 |
| Catalog | Bun 1.3.13 | 67.6 | 635.7 | 601.5 | 5.74 |
| Catalog | Deno 2.9.8 | 53.7 | 1,242.1 | 1,008.8 | 12.00 |

In the event processing test, each instance routes 25 JSON events using a table of 64 rules and three regular expressions.
The catalog runs five page renders and five JSON requests through the
same Hono, Zod and Preact app as the HTTP tests, bundled for embedding.
Each instance verifies its responses and retains the handler.
[Samples](../bench/results/a67390f01/tenants.json) include thread counts
and Linux `VmRSS` and `RssAnon` in KiB at both sizes.

Offscript uses one Wasmtime store per sandbox and a 2 MiB GC heap cap
per store for both workloads. It shares an engine, runtime and application
code. Compilation runs in a separate process before measurement. Node
uses worker threads, Bun and Deno use Web Workers. These workers include
their own thread stacks. The comparison measures idle resident memory
after warmup. It does not measure concurrent request capacity.
