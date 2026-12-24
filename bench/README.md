# Reproduce the Offscript benchmarks

The [site charts](https://offscript.run/#benchmarks) use the
[December 20, 2026 samples](results/a67390f01/) and the December 22
[standalone benchmarks](results/2026-12-22/), [Wasm engine comparison](wasm-engines/)
and [TypeScript test](type-hints/). To check the numbers
without installing any runtimes, run this from the repository root with
Python 3.11 or newer.

```sh
python3 bench/report.py
```

[The report](report.py) computes medians and speed ratios from the samples.
Pass it a runner’s JSON or JSONL file to summarize a new run. Keep new
results under `target/` so the reference data stays intact.
Run `python3 bench/test_report.py` to compare the chart values with the
recorded samples and check how the report handles invalid results.

## Run a benchmark

| Instructions | Measurement | Published samples |
| --- | --- | --- |
| [Server-side rendering](ssr/README.md#server-side-rendering) | First response, first 250 ms and sustained throughput | [SSR](results/a67390f01/ssr.json) |
| [Standalone HTTP](ssr/README.md#standalone-http) | Plaintext and JSON throughput, p99 and peak RSS | [Standalone](results/2026-12-22/standalone.json) |
| [Executable size](ssr/README.md#executable-size) | Complete TypeScript, Node.js API, HTTP and SSR executables | [File lengths](results/2026-12-22/sizes.json) |
| [Hono HTTP](ssr/README.md#hono-http) | The same routes with routing, middleware and validation | [Hono in SSR launches](results/a67390f01/ssr.json) |
| [Zoo / Octane](javascript.md#zoo-and-octane) | 15 programs, 17 scores, empty script cache | [Zoo](results/a67390f01/zoo.json) |
| [Fixed work](javascript.md#fixed-work) | 52 workloads, 39 shared results across five engines | [Scoreboard](results/a67390f01/fixed.json) |
| [Wasm engines](wasm-engines/) | JavaScript execution, process startup and peak RSS against Javy and StarlingMonkey | [CLI v0.1.0](wasm-engines/v0.1.0.json) |
| [Sandbox memory](tenants/README.md) | Event processing and catalog RSS at 1 and 100 instances | [Memory](results/a67390f01/tenants.json) |
| [Cached Octane](javascript.md#cached-octane) | 13 throughput scores with a populated cache | [Cached](results/a67390f01/cached.json) |
| [CLI startup](javascript.md#cli-startup) | Fresh processes with cold and warm script caches | [Startup](results/a67390f01/startup.json) |
| [TypeScript type hints](type-hints/) | Time in a numeric loop after warmup | [CLI v0.1.0](type-hints/v0.1.0.json) |

## Setup

Run the recipes in Bash from the repository root. For a local comparison
with an installed CLI, start here. Each guide lists its extra tools.

```sh
mkdir -p target
export CLI="$(command -v offscript)"
"$CLI" --version
unset OFFSCRIPT_TEST262_CACHE_DIR RAYON_NUM_THREADS OFFSCRIPT_JS_THREADS
```

To match the published builds, follow the [Linux build recipe](build.md).
We used static musl CLIs with embedded runtimes on a Ryzen 9 7950X.
The [standalone tests](results/2026-12-22/) use the [packaged runtime files](build.md#standalone-runtimes).
The December 20 suites use Offscript `a67390f01`.
The HTTP and memory comparisons used Node.js 26.13.0,
Bun 1.3.13 and Deno 2.9.8 on `PATH`. The JavaScript suites pin their own
engines. See [versions and hashes](results/a67390f01/README.md).

Use an idle host. Check physical cores with `lscpu -e=CPU,CORE,SOCKET`
and the allowed CPUs with `taskset -pc $$`. Run one suite at a time.
Record the revision, binary versions, CPU assignments and cache conditions
with your results. Hardware, host load and build settings affect timings.

## More suites

- [Next.js and Nuxt](frameworks/) compare the same production server on Offscript and Node.js. Measure HTML and JSON throughput, fixed-rate latency and resident memory separately.
- [Development benchmarks](development.md) cover microbenchmarks, Web APIs, profiling, VM and kernel tests, and external fixtures.
- [Fixed-work reference](fixed-work.md) describes the [workload manifests](workloads/), [source checksums](sources.md) and how to add a case. List individual cases with `python3 scripts/bench.py list`.
- [Results and methodology](../docs/benchmarks.md) covers the published tables. [Earlier recordings](results/) include the [previous run](results/96f22a009/).
