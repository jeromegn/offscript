# Benchmarks

All benchmarks ran in user space on a Ryzen 9 7950X running Linux x86-64.
The [December 31, 2026 recordings](../bench/results/add7e35ac/) used Offscript
`add7e35ac`. We repeated [standalone HTTP](#standalone-http) and
[executable size](#executable-size) on [January 1, 2027](../bench/results/302ec3fc4/)
with `302ec3fc4`. Both development builds are newer than the
v0.1.1 release. Each CLI was a static musl build with embedded runtimes.

[Run the benchmarks](../bench/README.md) or recompute these tables from the
saved samples with `python3 bench/report.py`. [Earlier recordings](../bench/README.md#more-suites)
use the same format.

## User-space CatalogPage SSR

The [Hono, Zod and Preact app](../bench/ssr/app.mjs) served the same
12 products and 3,489 bytes of HTML at `GET /ssr?category=compute`.
The first three rows use the same executable. Startup includes native
compilation at launch. The precompiled row excludes the separate
`compile` command that produced the Wasm module.

| Mode | First verified response | Steady requests/s | Range (requests/s) |
| --- | ---: | ---: | ---: |
| Default tiering | 81.4 ms | 75,946 | 73,556–76,512 |
| Whole program | 4,853.7 ms | 69,175 | 68,116–70,615 |
| Precompiled Wasm | 2,988.1 ms | 75,578 | 72,439–76,341 |
| Node.js 26.13 | — | 77,482 | 74,476–78,061 |
| Bun 1.3 | — | 66,345 | 64,932–68,975 |
| Deno 2.9 | — | 98,916 | 95,507–101,293 |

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
first verified response, the default served **4,679 requests/s**
with an empty cache and **69,882 requests/s** after a restart
with the same cache. Both are medians of three launches. Empty-cache
rates varied from 4,518 to 5,610 requests/s in this short window.
[Per-launch measurements](../bench/results/add7e35ac/ssr.json) include the restarts separately.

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
| Offscript | 437,087 | 0.63 ms | 26.6 MiB | 299,788 | 0.70 ms | 30.0 MiB |
| Node.js 26.13.0 | 409,495 | 0.67 ms | 436.2 MiB | 310,600 | 0.97 ms | 422.5 MiB |
| Bun 1.3.13 | 417,682 | 0.82 ms | 91.4 MiB | 344,274 | 2.95 ms | 104.5 MiB |
| Deno 2.9.8 | 438,575 | 0.64 ms | 76.6 MiB | 222,404 | 1.75 ms | 362.6 MiB |

Offscript `302ec3fc4` compiled [the handler](../bench/http/app.js) with
`offscript compile --runtime http`.
Bun and Deno ran that handler
through their Fetch APIs. Node ran an equivalent `node:http` server with
cluster workers. We launched a fresh server per route, warmed it for
two seconds and timed five seconds. Peak RSS sums the process high-water
marks for the server and its children. The four median plaintext rates are
within 8% of each other. Of the ranges of the [three rounds](../bench/results/302ec3fc4/standalone.json),
only those of Offscript and Deno on plaintext overlap.

Offscript's workers each had a CPU of their own. A standalone executable
[assigns them](http-runtime.md#cpu-placement) when it may use exactly one CPU
per worker, as it could here. Linux scheduled the workers of the other servers on the
same four CPUs. The `add7e35ac` build also left Offscript's workers to Linux, which
sometimes ran two busy ones on the same CPU. On December 31
[it served](../bench/results/add7e35ac/README.md#standalone-handlers)
421,091 plaintext and 281,770 JSON requests/s, with a JSON p99 of 1.58 ms.

## Hono HTTP

These routes use the [same Hono app](../bench/ssr/app.mjs) and servers
as SSR. Offscript used default tiering. `GET /fixed` runs the router and
middleware before returning the same 13 bytes. `POST /json` parses a
1 KiB request, validates two fields with Zod, prices six items and returns
88 bytes. Each route ran for three seconds of warmup and four seconds of
measurement following the SSR traffic.

| Server | Plaintext req/s | Plaintext p99 | JSON req/s | JSON p99 |
| --- | ---: | ---: | ---: | ---: |
| Offscript | 282,093 | 0.77 ms | 201,719 | 1.01 ms |
| Node.js 26.13.0 | 195,959 | 1.49 ms | 98,588 | 2.93 ms |
| Bun 1.3.13 | 271,462 | 4.20 ms | 190,569 | 5.01 ms |
| Deno 2.9.8 | 412,225 | 0.73 ms | 198,639 | 4.05 ms |

Both HTTP tables show medians across three launches per server.
Each sample sums the three load generators’ rates and reports the
highest of their p99 latencies. The generator checks the status of every
response. The harness also checks response bodies before and after load.
The ranges for Offscript and Bun overlap on plaintext, and those for
Offscript and Deno overlap on JSON.
[Hono samples](../bench/results/add7e35ac/ssr.json) are stored alongside their SSR launches.

## Executable size

We measured the complete file written by `offscript compile` on Linux
x86-64, including native code, runtime and symbols. The two servers use
`--runtime http`. The command-line tool uses `--node` to read a path from
`process.argv` and print its filename with `node:path`.

| Program | Executable size |
| --- | ---: |
| TypeScript greeting | 6.1 MiB |
| Plaintext and JSON server | 19.7 MiB |
| Hono and Preact catalog | 28.5 MiB |
| CLI with Node.js APIs | 28.8 MiB |

We ran each executable and checked the scripts’ output and both servers’ responses.
The catalog may reach `crypto`, so its runtime includes Web Crypto, about 5 MiB of its size.
The plaintext and JSON server does without. In `add7e35ac` every server included it.
See [what ships in the executable](standalone-targets.md#what-goes-into-the-executable),
[exact byte counts](../bench/results/302ec3fc4/sizes.json) and
[reproduction steps](../bench/ssr/README.md#executable-size).

## JavaScript performance

Each suite uses its own QuickJS-NG reference binary. We report the
geometric mean of per-workload speed ratios across all shared results.
Higher is better. The [full tables](../bench/results/add7e35ac/) include engine versions,
individual timings and exclusions.

| Suite | Offscript | QuickJS-NG | Hermes | V8 jitless | V8 JIT |
| --- | ---: | ---: | ---: | ---: | ---: |
| Zoo / Octane (17 scores) | 2.14× | 1.00× | 1.93× | 1.98× | — |
| Fixed work (39 workloads) | 4.06× | 1.00× | 1.54× | 2.90× | 9.83× |

- [JavaScript Zoo / Octane](../bench/results/add7e35ac/zoo.json) used the stock harness
  with three fresh processes per program and engine. Offscript used default
  tiering and an empty script cache. Fifteen programs produced 17 scores,
  including latency for Splay and Mandreel.
- [Fixed work](../bench/results/add7e35ac/fixed.json) measured execution of precompiled
  runtime-linked Wasm. Offscript completed all 52 selected workloads.
  All successful output digests agreed. We excluded the empty control
  and 12 workloads that Hermes could not compile.
- [Cached Octane](../bench/results/add7e35ac/cached.json) used a populated script cache,
  different reference binaries and 13 throughput scores. Offscript scored
  2.91× QuickJS and Node with `--jitless` scored 1.73×.
- [CLI startup](../bench/results/add7e35ac/startup.json) for a one-line script took
  28.9 ms with a fresh script cache and
  9.5 ms cached. Both medians cover 20 fresh processes
  with the runtime cache primed.

## JavaScript engines in WebAssembly

We ran Offscript `add7e35ac`, Javy 9.1.0 and two StarlingMonkey configurations
from ComponentizeJS 0.25.1. Offscript used its bundled Wasmtime fork.
We precompiled the other engines’ Wasm with Wasmtime 52.0.0.

| Configuration | Throughput relative to Javy | Startup | Peak RSS |
| --- | ---: | ---: | ---: |
| Offscript precompiled | 5.69× | 4.24 ms | 48.8 MiB |
| Offscript default tiering | 4.90× | 8.87 ms | 53.5 MiB |
| StarlingMonkey with NightMonkey | 1.89× | 5.89 ms | 60.7 MiB |
| Javy | 1.00× | 4.21 ms | 23.5 MiB |
| StarlingMonkey default | 0.76× | 5.51 ms | 55.3 MiB |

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
averaged 2.71× its throughput and default tiering averaged 2.36×.
NightMonkey led both modes on numeric and typed-array work, and led
default tiering on the event loop workload.

[Reproduce the comparison](../bench/wasm-engines/) or inspect
the [samples from both passes](../bench/results/add7e35ac/wasm-engines.json).

## Memory for 100 sandboxes

The [embedding host](../bench/probes/tenant_memory.rs) and
[worker harness](../bench/tenants/) keep 100 independent copies of one
application live in a single process. Each row shows the median of three
fresh processes. Values are in MiB. Average additional cost is the
difference between the two RSS medians divided by 99.

| App | Runtime | RSS at 1 | RSS at 100 | Anonymous RSS at 100 | MiB per additional instance |
| --- | ---: | ---: | ---: | ---: | ---: |
| Event processing | Offscript | 28.7 | 229.9 | 166.5 | 2.03 |
| Event processing | Node.js 26.13.0 | 55.3 | 842.8 | 610.3 | 7.95 |
| Event processing | Bun 1.3.13 | 55.7 | 352.1 | 317.1 | 2.99 |
| Event processing | Deno 2.9.8 | 44.6 | 768.8 | 566.6 | 7.32 |
| Catalog | Offscript | 35.3 | 325.0 | 258.1 | 2.93 |
| Catalog | Node.js 26.13.0 | 71.7 | 1,698.1 | 1,454.4 | 16.43 |
| Catalog | Bun 1.3.13 | 70.6 | 641.6 | 604.9 | 5.77 |
| Catalog | Deno 2.9.8 | 52.5 | 1,248.1 | 1,016.4 | 12.08 |

In the event processing test, each instance routes 25 JSON events using a table of 64 rules and three regular expressions.
The catalog runs five page renders and five JSON requests through the
same Hono, Zod and Preact app as the HTTP tests, bundled for embedding.
Each instance verifies its responses and retains the handler.
[Samples](../bench/results/add7e35ac/tenants.json) include thread counts
and Linux `VmRSS` and `RssAnon` in KiB at both sizes.

Offscript uses one Wasmtime store per sandbox and a 2 MiB GC heap cap
per store for both workloads. It shares an engine, runtime and application
code. Compilation runs in a separate process before measurement. Node
uses worker threads, Bun and Deno use Web Workers. These workers include
their own thread stacks. The comparison measures idle resident memory
after warmup. It does not measure concurrent request capacity.
