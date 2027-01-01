# HTTP and executable benchmarks

Run from the repository root after [setting up the CLI](../README.md#setup).
Linux supplies `taskset` and `/proc`. Use an HTTP-enabled CLI, npm and Python 3.
For `--peers`, put Node.js 26.13.0, Bun 1.3.13 and Deno 2.9.8 on `PATH`.
Omit `--peers` to measure only Offscript. Building the load generator
requires [the Rust build environment](../build.md#environment).

```sh
scripts/agent-cargo.sh build --bin http-bench
npm --prefix bench/ssr ci --ignore-scripts
```

[The runner](serve.py) pins four workers to CPUs 12–15. Three
[load generators](../../src/bin/http-bench.rs) on 6–7, 8–9 and 10–11 hold
43, 43 and 42 loopback HTTP/1.1 connections. Each window sums their rates
and takes the highest of their p99 latencies. Every timed response must
return 200. The runner checks the bodies before and after load.

Pass `--generator PATH` to use an existing load generator. On a smaller
machine, change the CPU lists, for example
`--server-cpus 0-3 --client-cpus 4 5 6`. Keep the groups separate.
Throughput can fall if the generators saturate.

## Server-side rendering

```sh
python3 bench/ssr/serve.py --cli "$CLI" --peers --routes > target/ssr.jsonl
python3 bench/report.py target/ssr.jsonl
```

[CatalogPage](app.mjs) uses Hono, Zod and Preact. Each request to
`/ssr?category=compute` renders 12 products into 3,489 bytes of HTML.
The runner rotates these servers over three rounds.

| Server | What runs |
| --- | --- |
| Default tiering | `serve app.mjs --workers 4` |
| Whole program | The same command with `--link whole`, which compiles the module graph together at startup |
| Precompiled Wasm | `compile --runtime http --wasm` once, then `serve catalog.wasm --workers 4` |
| Peers | [Node cluster](node.mjs), [Bun workers](bun.mjs) and [Deno parallel workers](deno.mjs) |

Each fresh launch has an empty private script cache. The OS page cache
stays warm. First response measures launch through the first verified
page, including native compilation at launch. The earlier Wasm build is
excluded. The runner applies five seconds of traffic, times two four-second
windows, then checks all six fixtures.

The report takes the median of three first responses and six steady
throughput samples. Default tiering also restarts using the same cache
each round. Compare the first 250 ms of traffic for empty and populated
caches separately. Restarts are excluded from steady rates.
[Recorded launches](../results/add7e35ac/ssr.json)

## Standalone HTTP

Use the [packaged build](../build.md#standalone-runtimes) and keep its
runtime files beside the CLI.

```sh
python3 bench/ssr/serve.py --cli "$CLI" --peers --standalone > target/standalone.jsonl
python3 bench/report.py target/standalone.jsonl
```

Offscript compiles [the handler](../http/app.js) to a native
executable with `compile --runtime http`. Bun and Deno use the same
handler. [Node](../../scripts/bench-http-node-compare.py) uses `node:http`.
This run needs no npm packages. With four workers on four CPUs, the
executable [gives each worker its own](../../docs/http-runtime.md#cpu-placement).
Set `OFFSCRIPT_HTTP_AFFINITY=0` to leave them to the scheduler.

`GET /fixed` returns 13 bytes. `POST /json` parses 1,024 bytes and increments
a count. Each route gets a fresh server, two seconds of warmup and five
seconds of measurement. Report the median of three launches for each
metric. Peak RSS sums Linux `VmHWM` across the server and its live children.
[Recorded samples](../results/302ec3fc4/standalone.json)

## Executable size

Use the [packaged build](../build.md#standalone-runtimes), Python 3.11+, Linux with
`readelf` from binutils and an executable temporary directory. Only the
catalog needs npm packages. No load generator or peer runtimes are required.

```sh
npm --prefix bench/ssr ci --ignore-scripts
python3 bench/ssr/sizes.py --cli "$CLI" > target/sizes.json
python3 bench/report.py target/sizes.json
```

[The script](sizes.py) builds the homepage TypeScript greeting, the
[framework-free handler](../http/app.js) and the
[Hono and Preact catalog](app.mjs). It also builds the
[command-line tool](../../docs/guides/compile.html) that reads an argument
and prints its filename with `node:path`. It runs `offscript compile`
with `--runtime http` for the servers and `--node` for the tool. It checks
the ELF symbol table, both scripts’ output and both servers’ HTTP responses.

The [recording](../results/302ec3fc4/sizes.json) stores the length of each
executable in bytes, including the runtime and the application. Divide by
1,048,576 for MiB.

## Hono HTTP

Use the [SSR command with `--routes`](#server-side-rendering) once for both
charts. The same JSONL file contains the `hono` samples. Omit `--routes`
for SSR alone.

After SSR, the default tiered server and each peer handle `GET /fixed` and
`POST /json` through Hono middleware. The JSON route validates the 1 KiB
request with Zod, prices six items and returns 88 bytes. Route order
alternates between rounds. Each route warms up for three seconds and runs
for four. The report takes the median rate and p99 across three launches.
[Recorded samples](../results/add7e35ac/ssr.json)
