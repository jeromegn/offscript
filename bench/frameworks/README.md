# Next.js and Nuxt on Offscript and Node.js

Serve the same production output with each runtime. Both fixtures have a dynamic
HTML page at `/` and a JSON handler at `/api/greet`. They return a greeting or a
name from the query string. These small apps measure the framework and runtime
cost of a request. They do no database or upstream work.

## Build once

Use Linux, Python 3.11+, `taskset`, Node.js with npm, and an Offscript CLI with
HTTP and Node compatibility. The [load generator](../../src/bin/http-bench.rs)
uses the [repository build environment](../build.md#environment).
Run from the repository root.

```sh
scripts/agent-cargo.sh build --features http --bin offscript --bin http-bench

export CI=1 NEXT_TELEMETRY_DISABLED=1 NUXT_TELEMETRY_DISABLED=1
(cd bench/frameworks/next && npm ci --ignore-scripts && ./node_modules/.bin/next build --webpack)
(cd bench/frameworks/nuxt && npm ci --ignore-scripts && ./node_modules/.bin/nuxt build)
```

The fixtures were built with Node.js 24.22.3 and npm 11.19.1. Next.js 16.5.3
uses Webpack and produces `.next/standalone/server.js`. Nuxt 4.7.1 produces
`.output/server/index.mjs` with the Nitro Node server preset. Keep both output
directories unchanged between runs. Generated build IDs and timestamps can vary.

## Measure

Pick disjoint sets of allowed CPU IDs for the server and client. Prefer separate
physical cores on the same CPU cache domain. Stop other work on those cores and
their SMT siblings. The paced driver uses a CPU even at low request rates.

```sh
python3 bench/frameworks/run.py --server-cpus 2,3 --client-cpus 0,1 \
  --offscript target/test262/offscript --node node > results.jsonl
python3 bench/frameworks/report.py results.jsonl
```

Add `--smoke` for a one-second check of each phase. Select a single framework
with `--app next` or `--app nuxt` and a single runtime with `--runtime offscript`
or `--runtime node`. Repeat the runtime options in reverse order to check for
drift. The runner starts one process at a time, uses one Offscript worker, and
creates a fresh cache directory for each process. If using a separate precompiled
runtime directory, set `OFFSCRIPT_PRECOMPILED_DIR` to its absolute path.
Use `--generator` for a different path to `http-bench`.

## Read the results

Each JSON line contains one complete run, including runtime version, executable
and entry hashes, CPU assignments, individual windows and a per-route summary.
A changed name must appear in the response before measurement and after each
window. Request failures invalidate the run.

| Framework | Warm-up HTML / JSON | Paced requests/s HTML / JSON | Paced window |
|---|---:|---:|---:|
| Next.js | 65 s / 20 s | 200 / 750 | 7 s |
| Nuxt | 16 s / 9 s | 900 / 4,500 | 5 s |

After warm-up the runner alternates HTML and JSON, first for three paced
windows per route, then for three five-second saturation windows per route.
Both use 16 HTTP/1.1 keep-alive connections. `--windows` changes the number of
repetitions. Compare the medians under `summary`.

The report accepts one or more JSONL files with one run per runtime for each
framework. It checks entry hashes, CPU placement and load schedules before
comparing. Both percentages use Node.js as the denominator. Higher throughput
and lower latency are better.

- `saturated_rps` measures throughput with all connections busy.
- `paced_p99_ms` measures the 99th percentile from the scheduled request time
  to the complete response at the same offered load. The [paced client](pace.py)
  counts queueing and late sends, checks every response, and records the wait
  before sending separately from wire time.
- `paced_rss_mib` measures process resident memory from Linux `VmRSS` immediately
  after each paced window. It includes file-backed code. Peak compilation memory
  and startup latency are outside this measurement.

## Profile calls per request

On Linux with hardware branch recording, choose the user-space event for
retired near returns from `perf list`. This example uses AMD Zen 4. Sampling
a different kind of event gives the wrong scale.

```sh
python3 bench/frameworks/run.py --app nuxt --server-cpus 2,3 --client-cpus 0,1 \
  --offscript target/test262/offscript --profile-calls ex_ret_near_ret:u > calls.jsonl
jq '.windows[] | select(.phase == "profile") |
    {route, returns_per_request, top: (.calls_per_request | to_entries[:15])}' calls.jsonl
```

After the usual warm-up, this mode records the Offscript worker for one
five-second saturated window per route. It replaces timing runs. Use a
separate invocation without profiling to compare throughput and latency.

`perf` samples every 20,011 returns. The runner scales the distribution of
recent call targets by the estimated returns per completed request. Calls
through a tail jump are absent. Small counts are noisy. `[unmapped]` includes
native code outside the Wasm symbol map. These estimates include the load
generator’s setup and metrics probes. Use them to find repeated work and
check CPU samples before assuming a frequent function is expensive.
