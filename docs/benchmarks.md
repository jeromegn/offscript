# Benchmarks

We tested the static Linux x86-64 developer CLI from `96f22a009` on
December 20, 2026. All measurements used a Ryzen 9 7950X in user space.
The [results and commands](../bench/results/96f22a009/) include the
binary hashes, individual workloads and cases excluded from averages.

## User-space CatalogPage SSR

The [Hono, Zod and Preact app](../bench/ssr/app.mjs) served the same
12 products and 3,489 bytes of HTML at `GET /ssr?category=compute`.
The first three rows use the same executable. Startup includes native
compilation at launch. The precompiled row excludes the separate
`compile` command that produced the Wasm module.

| Mode | First verified response | Steady requests/s | Range (requests/s) |
| --- | ---: | ---: | ---: |
| Default tiering | 81.9 ms | 50,950 | 50,829–51,143 |
| Whole program | 4,822.5 ms | 54,840 | 54,490–55,141 |
| Precompiled Wasm | 3,223.9 ms | 64,272 | 62,799–64,513 |
| Node.js 26.13 | — | 76,928 | 76,381–77,189 |
| Bun 1.3 | — | 68,254 | 67,199–70,124 |
| Deno 2.9 | — | 98,604 | 97,561–99,817 |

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
hot code as requests arrive. During the first 250 ms of traffic after the
first response, the default served a median of **7,795 requests/s**.
Restarting with the populated cache gave **46,619 requests/s**
in the same window. Both use three launches. [Per-launch samples](../bench/results/96f22a009/ssr.json)
include these restarts separately.

Install the dependencies in [bench/ssr](../bench/ssr/) with your package
manager. From that directory, try one server at a time.

```sh
offscript serve app.mjs --workers 4
offscript serve app.mjs --workers 4 --link whole

offscript compile --runtime http --wasm app.mjs -o catalog.wasm
offscript serve catalog.wasm --workers 4
```

## JavaScript performance

These comparisons use the geometric mean of per-workload speed ratios.
Higher is better. Each row uses its own QuickJS-NG reference binary.
The [full tables](../bench/results/96f22a009/) identify the inputs,
engine versions, medians and missing results.

| Suite | Offscript | QuickJS-NG | Hermes | V8 jitless | V8 JIT |
| --- | ---: | ---: | ---: | ---: | ---: |
| Zoo / Octane (17 scores) | 1.64× | 1.00× | 1.94× | 1.97× | — |
| Fixed work (39 workloads) | 3.25× | 1.00× | 1.55× | 2.90× | 9.77× |

- **[JavaScript Zoo / Octane](../bench/results/96f22a009/README.md#javascript-zoo-and-octane)** used
  the stock harness, default tiering, an empty script cache and three fresh processes
  per program and engine. Fifteen programs produce 17 scores, including latency
  for Splay and Mandreel. Offscript led seven scores. Box2D and PdfJS
  each scored about a quarter of jitless V8’s result.
- **[Cached Octane](../bench/results/96f22a009/README.md#cached-octane-comparison)**
  repeats the older 13-program comparison. Offscript scored 1.98× QuickJS
  and Node with `--jitless` scored 1.74×. This experiment uses different
  reference binaries and excludes latency from the geometric mean.
- **[Fixed work](../bench/results/96f22a009/README.md#fixed-work-suite)** measures
  execution of precompiled runtime-linked Wasm. Offscript completed 52 of 54
  workloads. Both YouTube page captures were unavailable. All available
  output digests matched. The chart excludes the empty timing control
  and 12 workloads Hermes could not compile. Repeating the same 39 workloads
  on the same cores changed the Offscript ratio by 0.08%.
- **[CLI startup](../bench/results/96f22a009/README.md#cli-startup)** for a one-line
  script took 31.9 ms with a fresh script cache and
  9.1 ms cached. Both medians cover 20 fresh processes with the runtime cache primed.

## Standalone HTTP

Four workers served 128 concurrent clients over loopback HTTP/1.1. The
table shows medians from three runs of the standalone HTTP executable
and Node 26.13.0 with cluster workers. Peak memory sums the process
high-water marks across each server’s process tree.

| Route | Offscript req/s | Node req/s | Offscript peak RSS | Node peak RSS |
| --- | ---: | ---: | ---: | ---: |
| `GET /fixed` | 383,357 | 366,377 | 53.4 MiB | 412.8 MiB |
| `GET /headers` | 350,825 | 374,126 | 53.6 MiB | 412.8 MiB |
| `POST /json` (1 KiB) | 234,245 | 300,285 | 53.9 MiB | 423.6 MiB |

The [HTTP tables](../bench/results/96f22a009/README.md#http-and-node-apis)
also cover one worker, lower concurrency and separate `--node` workloads.
The [earlier four-runtime comparison](#four-way-http) includes Bun and Deno.
It used a different Offscript build, so compare rates within each run.

## Hono HTTP

On December 19, 2026, the [same Hono app](../bench/ssr/app.mjs) ran in
four user-space servers. `GET /fixed` runs the router and middleware and
returns 13 bytes of plaintext. `POST /json` parses 1,024 bytes, validates
two fields with Zod, prices six items and returns 88 bytes. The standalone
JSON handler above only parses the body and serializes a response.

| Server | Plaintext req/s | Plaintext p99 | JSON req/s | JSON p99 |
| --- | ---: | ---: | ---: | ---: |
| Offscript `024cfa393` | 283,184 | 0.71 ms | 168,714 | 1.26 ms |
| Node.js 26.13.0 | 191,473 | 1.48 ms | 99,505 | 2.72 ms |
| Bun 1.3.13 | 280,798 | 3.92 ms | 194,729 | 4.67 ms |
| Deno 2.9.8 | 419,189 | 0.71 ms | 207,771 | 3.85 ms |

The [24 samples](../bench/results/024cfa393/hono.csv) cover these two
routes from a larger comparison. Offscript (`host` in the CSV) used
`offscript serve` with Wasmtime `80a27fa2cd`. Node used cluster workers,
Bun used port reuse and Deno used parallel workers. Each server used four
workers on CPUs 12–15 of the Ryzen 9 7950X. Three load generators on
CPUs 6–11 held 128 concurrent connections.

We restarted each server three times, rotating the order. After SSR
traffic, each route received three seconds of warmup and four seconds
of measured traffic. We checked response bodies before and after load.
Each row reports the median of the three summed client rates and the
median of the three worst-client p99s. The CSV records latency in ms and
process-tree proportional set size in MiB during load.

<a id="headlines"></a>

## Historical comparisons

The remaining measurements use earlier builds.
Compare runtimes within each table. The results below use different
binaries and protocols from the December measurements above.

Same-window, identical-input comparisons of Offscript against Node.js 26 (V8 JIT and `--jitless`), Deno 2.9, Bun 1.3, QuickJS, and Hermes. Complete numbers sit under each section; see [`bench/README.md`](../bench/README.md) and [`bench/RESULTS.md`](../bench/RESULTS.md) for the 49-workload scoreboard, and [`http-runtime.md`](http-runtime.md), [`web-platform.md`](web-platform.md), [`node-compat.md`](node-compat.md), and [`security.md`](security.md) for runtime details.

| | Offscript | Compared with |
| --- | --- | --- |
| Multi-tenant density (100 live webhook sandboxes, 1 process) | **201.5 MiB** (`+1.65 MiB/tenant`) | Bun 1.3: 385 MiB (`+3.33`), Deno 2.9: 781 MiB (`+7.44`), Node 26: 857 MiB (`+8.08`) |
| Multi-tenant density (100 live Hono + Zod + Preact apps, 1 process) | **314.4 MiB** (`+2.76 MiB/tenant`) | Bun 1.3: 698 MiB (`+6.32`), Deno 2.9: 1,231 MiB (`+11.91`), Node 26: 1,675 MiB (`+16.18`) |
| Bare HTTP/1.1, 4 workers (`GET /fixed` / 1 KB `POST /json`) | **356k / 218k req/s, 43.5 MiB** (`0.91 ms` JSON p99) | Deno 430k / 215k (352 MiB), Bun 420k / 339k (91 MiB), Node `cluster` 407k / 299k (410 MiB) |
| Hono 4.13 + Zod 3.25 `POST /json`, 4 workers (`c=128`) | **137.7k req/s, p99 1.76 ms, 54.1 MiB** | Node 26: 89.5k (p99 4.65 ms, 578 MiB), Bun 200.7k (443 MiB), Deno 236.4k (394 MiB) |
| Hono 4.13 + Preact 10 `GET /ssr` (`3.5 KB` HTML, 4 workers) | **20.9k req/s, 54.7 MiB** (`3.8k req/s` / 10 MiB) | Deno **99.4k** (357 MiB), Node 69.2k (603 MiB), Bun 66.1k (430 MiB) |
| Zoo/Octane geomean (13 benchmarks), × QuickJS | **2.07×** | Node `--jitless` 1.73×, Hermes 1.20×, Node (V8 JIT) 23.8× |
| 16 workloads with a QuickJS baseline, speedup over QuickJS (geomean) | **2.77×** | Hermes 1.16× (14 supported), Node `--jitless` 2.31×, Node (V8 JIT) 8.54× |

## Setup

| | |
| --- | --- |
| Host | AMD Ryzen 9 7950X (16C/32T), Linux 7.3.0; shared host (load 2.3–14.7 on 2026-12-10) — compare runtimes within a table only. |
| Pinning | Servers/engines on CPU 2 (`taskset -c 2`), or CPUs 2–5 for 4-worker servers; HTTP load on CPUs 6–7 (6–11 for 4 workers). Agent builds avoid CPUs 2, 3, 18, 19 (`scripts/agent-cargo.sh`). |
| Offscript | Cranelift on Offscript's extended Wasmtime 50; `target/test262/offscript` (`test262` profile: opt-level 2, no LTO — understates release-LTO in `bench/RESULTS.md`), `--features http`, warm `OFFSCRIPT_CACHE_DIR`. HTTP taken at `9f129696c`. |
| Node.js | v26.13.0 (V8 14.6.202.34): `node` (Sparkplug/Maglev/TurboFan) and `node --jitless` (Ignition only). |
| QuickJS / Hermes | QuickJS `2026-06-04` (`-O2`, `qjs --script`); Hermes v0.13.0 (`hermesc -O -emit-binary` AOT, then `hermes x.hbc`). |

**Method:** identical input bytes per engine (SHA-256 verified Octane/Zoo prelude, `scripts/bench.py assemble`, shared HTTP JS) with verified outputs; interleaved repetitions, medians of 3 (Zoo, HTTP), 5 (workloads), or 20 (start-up); peak RSS from `wait4` (`bench/rsswrap.c`) or summed `VmHWM`.

## 1. HTTP server & real web applications

**4-way TCP HTTP/1.1 & Hono + Zod + Preact (`be70598dd`, 4 workers on CPUs 12–15, 3 `http-bench` clients on CPUs 6–11, `c=128`, medians of 3 interleaved runs):**

<a id="four-way-http"></a>

### Bare HTTP/1.1 (`GET /fixed` & 1 KB `POST /json`)

| Route | Runtime | req/s | p99 (ms) | Idle → Peak RSS (MiB) |
| --- | --- | ---: | ---: | ---: |
| `GET /fixed` | Deno 2.9.8 (`--parallel`) | **429,876** | **0.66** | 64.0 → 73.5 |
| | Bun 1.3.13 (`reusePort`) | 419,928 | 0.83 | 66.8 → 78.9 |
| | Node.js 26.13 (`node:cluster`) | 407,400 | 0.69 | 315.5 → 402.1 |
| | **Offscript** (`compile --runtime http --workers 4`) | 355,556 | 0.69 | **36.5 → 42.7** |
| `POST /json` (1 KB) | Bun 1.3.13 (`reusePort`) | **339,199** | 3.02 | 68.9 → 91.4 |
| | Node.js 26.13 (`node:cluster`) | 298,881 | 1.13 | 318.0 → 410.3 |
| | **Offscript** (`compile --runtime http --workers 4`) | 217,631 | **0.91** | **37.3 → 43.5** |
| | Deno 2.9.8 (`--parallel`) | 215,359 | 2.21 | 87.2 → 351.5 |

### Real Application: Unbundled Hono 4.13 + Zod 3.25 + Preact 10 (`node_modules/`)

All 4 runtimes execute the same unbundled ES module (`app.mjs`) against unmodified `hono`, `zod`, `preact`, and `preact-render-to-string` from `node_modules/` and are verified to return byte-identical `88 B` JSON and `3,487 B` SSR HTML:

| Route | Runtime | req/s | p50 / p99 / max (ms) | Idle → Peak RSS (MiB) |
| --- | --- | ---: | ---: | ---: |
| Hono `GET /fixed` *(router + middleware)* | Deno 2.9.8 | **405,495** | **0.30 / 0.95 / 8.9** | 91.6 → 210.5 |
| | Bun 1.3.13 | 301,038 | 0.32 / 3.19 / 26.8 | 99.6 → 428.7 |
| | **Offscript** | 240,155 | 0.49 / 0.98 / 13.1 | **49.0 → 53.7** |
| | Node.js 26.13 | 190,252 | 0.62 / 1.43 / 54.8 | 360.5 → 558.9 |
| Hono + Zod `POST /json` *(1 KB `.parse()`)* | Deno 2.9.8 | **236,428** | 0.49 / 2.29 / 19.1 | 98.1 → 394.2 |
| | Bun 1.3.13 | 200,733 | **0.48** / 4.63 / 22.3 | 104.2 → 442.8 |
| | **Offscript** | 137,655 | 0.83 / **1.76** / **10.5** | **49.6 → 54.1** |
| | Node.js 26.13 | 89,545 | 1.27 / 4.65 / 86.2 | 360.1 → 578.4 |
| Hono + Preact `GET /ssr` *(`3.5 KB` HTML, 12 cards)* | Deno 2.9.8 | **99,422** | **1.25 / 4.72 / 9.6** | 112.8 → 356.7 |
| | Node.js 26.13 | 69,169 | 1.65 / 5.57 / 78.0 | 363.2 → 603.2 |
| | Bun 1.3.13 | 66,096 | 1.63 / 9.67 / 27.3 | 139.3 → 429.7 |
| | **Offscript** | 20,937 | 5.40 / 11.04 / 23.4 | **49.2 → 54.7** |

<details><summary>Earlier baseline: 1-worker & 4-worker HTTP (`9f129696c`) and `--node` `Server#handleFetch` vs Node.js 26</summary>

![HTTP throughput, latency and memory of Offscript vs Node.js 26](charts/http-vs-node.svg)

- **Memory:** 1 worker uses **35 → 39 MiB** vs Node's 78 → 102 MiB (2.3–2.6× less); 4 threaded workers in one process use **41 → 50 MiB** vs Node `node:cluster` at **320 → 415 MiB** (~8× less).
- **Throughput & latency:** Node serves 1.5–2.4× more req/s with lower p50/p99; Offscript has lower max latency in 11 of 12 cells.
- **`--node`:** On middleware + `AsyncLocalStorage` + HMAC + gzip, Offscript is **1.23× faster** with half the p99 (**7.4 vs 15.1 ms**) and half the RSS (**78 vs 151 MiB**); over a 5,000-request soak, Node's JIT reaches 1.73× throughput while Offscript keeps lower p99/max and grows only **+6 vs +53 MiB**.

**Real TCP HTTP/1.1** (medians of 3 runs): `offscript compile --runtime http` executable (`examples/http/app.js`) vs Node 26 `node:http` / `node:cluster` on identical routes. `http-bench` runs 5 s after 2 s warmup with exact response verification; 1 worker on CPU 2 (client CPUs 6–7), 4 workers on CPUs 2–5 (3 clients on CPUs 6–11); idle RSS is post-warmup and peak RSS is summed `VmHWM`.

| Route | Workers | Conns | Offscript req/s | Node req/s | Offscript p50 / p99 / max (ms) | Node p50 / p99 / max (ms) | Offscript idle → peak RSS (MiB) | Node idle → peak RSS (MiB) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `GET /fixed` | 1 | 32 | 65,621 | **128,302** | 0.47 / 0.81 / **3.7** | **0.23 / 0.47** / 5.5 | **34.6 → 36.2** | 78.0 → 84.7 |
| `GET /fixed` | 1 | 128 | 70,194 | **124,453** | 1.74 / 2.82 / **25.7** | **0.99 / 1.60** / 32.5 | **34.6 → 38.3** | 78.0 → 94.4 |
| `GET /headers` | 1 | 32 | 63,734 | **121,685** | 0.48 / 0.86 / **2.2** | **0.24 / 0.50** / 7.9 | **35.0 → 36.2** | 77.6 → 85.4 |
| `GET /headers` | 1 | 128 | 69,690 | **118,560** | 1.75 / 2.86 / **28.4** | **1.03 / 2.00** / 33.5 | **35.0 → 38.6** | 77.6 → 95.5 |
| `POST /json` (1 KB) | 1 | 32 | 35,290 | **87,839** | 0.87 / 1.58 / **4.5** | **0.32 / 0.67** / 15.6 | **35.9 → 36.6** | 79.4 → 89.6 |
| `POST /json` (1 KB) | 1 | 128 | 37,156 | **87,590** | 3.52 / 5.49 / 33.7 | **1.37 / 3.57 / 29.3** | **35.9 → 39.4** | 79.4 → 101.5 |
| `GET /fixed` | 4 | 32 | 186,892 | **289,099** | 0.17 / 0.38 / **5.4** | **0.10 / 0.29** / 9.3 | **41.4 → 45.3** | 319.6 → 396.2 |
| `GET /fixed` | 4 | 128 | 186,235 | **283,675** | 0.67 / **1.51 / 22.7** | **0.40** / 1.57 / 38.4 | **41.4 → 49.4** | 319.6 → 400.0 |
| `GET /headers` | 4 | 32 | 181,728 | **330,577** | 0.17 / 0.42 / **3.9** | **0.09 / 0.26** / 7.9 | **41.3 → 45.5** | 319.7 → 394.5 |
| `GET /headers` | 4 | 128 | 190,350 | **330,620** | 0.67 / 1.32 / **25.7** | **0.35 / 0.97** / 37.0 | **41.3 → 49.3** | 319.7 → 402.0 |
| `POST /json` (1 KB) | 4 | 32 | 91,648 | **212,754** | 0.30 / 1.10 / **5.5** | **0.13 / 0.46** / 8.1 | **41.3 → 45.3** | 321.9 → 409.4 |
| `POST /json` (1 KB) | 4 | 128 | 108,505 | **222,037** | 1.03 / 3.51 / **26.4** | **0.51 / 1.83** / 42.4 | **41.3 → 49.8** | 321.9 → 415.3 |

**`--node`** (medians of 3 interleaved runs on CPU 2, warm cache): byte-identical `node:*` module (`node:http`, `crypto`, `zlib`, `stream`, `async_hooks`, `perf_hooks`), 5,000 reqs (500 warmup; none on Soak) at c=50 with verified responses/signatures and `AsyncLocalStorage` isolation, peak RSS via `wait4`. Offscript dispatches via `Server#handleFetch`; Node runs in-process `http.createServer` (skips header serialization, favors Node) plus loopback TCP `fetch` for reference.
- **Routes:** **JSON API** (`GET /api/users/:id?fields=all`); **Middleware + gzip** (3 middlewares, ALS, HMAC-SHA256, async gzip of 4 KB JSON); **Soak** (1.9 KB `POST`, AES-256-GCM, HMAC, streaming gzip/gunzip pipeline, ALS check, `performance.mark`).

| Route (requests) | Runtime & transport | req/s | Wall | p50 / p99 / max (ms) | Peak RSS (MiB) |
| --- | --- | ---: | ---: | ---: | ---: |
| JSON API (5,000) | **Offscript**, `handleFetch` | 14,848 | 337 ms | 1.32 / 18.4 / 32.9 | 144 |
| | Node 26, in process | **45,050** | **111 ms** | **0.38 / 6.6 / 10.3** | **116** |
| | Node 26, loopback TCP | 8,142 | 614 ms | 2.75 / 19.0 / 25.1 | 186 |
| Middleware + gzip (5,000) | **Offscript**, `handleFetch` | **7,132** | **701 ms** | 5.48 / **7.4 / 8.4** | **78** |
| | Node 26, in process | 5,788 | 864 ms | **4.77** / 15.1 / 20.0 | 151 |
| | Node 26, loopback TCP | 2,426 | 2,061 ms | 16.0 / 41.3 / 41.7 | 195 |
| Soak (500) | **Offscript**, `handleFetch` | 1,648 | 303 ms | 27.1 / **39.1 / 39.8** | **93** |
| | Node 26, in process | **1,730** | **289 ms** | **24.3** / 45.8 / 48.7 | 118 |
| | Node 26, loopback TCP | 874 | 572 ms | 42.9 / 130 / 132 | 142 |
| Soak (5,000) | **Offscript**, `handleFetch` | 1,696 | 2.95 s | 28.4 / **35.1 / 38.6** | **99** (+6.3 vs 500) |
| | Node 26, in process | **2,938** | **1.70 s** | **11.1** / 45.2 / 50.3 | 171 (+52.6 vs 500) |
| | Node 26, loopback TCP | 1,704 | 2.93 s | 21.3 / 66.0 / 124 | 207 (+65.0 vs 500) |

Offscript's JSON API peak (144 vs 78 MiB on middleware) points to unprofiled GC-heap headroom under short-lived `Request`/`Response` churn.

</details>

## 2. JavaScript Zoo / Octane

![Octane scores relative to QuickJS for Offscript, Node --jitless and Hermes](charts/zoo-octane.svg)

- **Fastest non-JIT engine:** **2.07× QuickJS**, 1.73× Hermes, and 1.20× Node `--jitless` (13-benchmark geomean).
- **Trails:** non-JIT on RegExp (0.52× Node `--jitless` Irregexp), DeltaBlue (0.81×), Gameboy (0.91×), and Box2D (0.89× Hermes); Node's V8 JIT is 11.5× Offscript's geomean (Offscript is AOT, no runtime JIT).

<details><summary>Full data table: Octane scores and peak RSS</summary>

| Benchmark (median of 3, bold = best non-JIT) | Offscript | QuickJS | Hermes | Node `--jitless` | Node (V8 JIT) |
| --- | ---: | ---: | ---: | ---: | ---: |
| Richards | **3,484** | 1,419 | 1,460 | 1,684 | 68,980 |
| DeltaBlue | 2,233 | 1,276 | 1,902 | **2,748** | 130,471 |
| Crypto | **4,241** | 1,458 | 2,313 | 1,853 | 65,239 |
| RayTrace | **6,834** | 2,779 | 3,350 | 6,821 | 174,193 |
| NavierStokes | **8,860** | 3,092 | 2,893 | 3,008 | 61,586 |
| Splay | **6,927** | 3,830 | 3,602 | 5,857 | 23,298 |
| SplayLatency | 5,720 | 6,711 | **9,965** | 5,869 | 18,068 |
| EarleyBoyer | **10,849** | 3,143 | 5,625 | 10,017 | 118,375 |
| RegExp | 2,000 | 582 | 841 | **3,840** | 14,518 |
| PdfJS | **12,981** | 5,386 | 6,306 | 11,694 | 58,143 |
| Gameboy | 10,792 | 10,872 | 9,701 | **11,906** | 96,591 |
| Box2D | 7,739 | 6,036 | **8,664** | 7,155 | 147,772 |
| zlib | **3,542** | 2,961 | 2,257 | 3,122 | 151,602 |
| Typescript | **37,023** | 19,659 | 26,569 | 33,396 | 78,804 |
| **Geomean (13 scores, latency excluded)** | **6,572** | 3,170 | 3,794 | 5,490 | 75,296 |

| Peak RSS (MiB, lower = better) | Richards | NavierStokes | Splay | EarleyBoyer | PdfJS | Gameboy | zlib | Typescript |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Offscript | 42 | 42 | 294 | 55 | 63 | 92 | 244 | 164 |
| QuickJS | 4 | 5 | 144 | 17 | 22 | 23 | 134 | 137 |
| Hermes | 5 | 16 | 122 | 17 | 19 | 15 | 22 | 59 |
| Node `--jitless` | 45 | 50 | 365 | 109 | 143 | 88 | 48 | 283 |
| Node (V8 JIT) | 57 | 60 | 370 | 125 | 232 | 153 | 68 | 304 |

`SplayLatency` is excluded from the geomean (GC pauses on a large retained tree). Compare ratios within this table only.

</details>

## 3. Application & tooling workloads

![Speedup over QuickJS on 17 application and tooling workloads](charts/js-workloads.svg)

- **Geomean (17 workloads):** **0.36× QuickJS** time/iter (faster on 15/16), 0.49× Hermes (14/14), and 0.86× Node `--jitless` (13/17).
- **Leads:** numeric kernels (`zoo-navier-stokes`, `zoo-crypto`: 2.3–3.2× faster than Node `--jitless`), parsers (`acorn`, `esprima`, `marked`), array callbacks, VDOM, and JSON; beats V8 JIT on `app-json` (0.90×) and `tooling-marked` (0.87×).
- **Trails:** `octane-regexp` (2.0× Node `--jitless`), `micro-json-stringify` (1.8×), `app-async` (1.5×), `micro-int-math` (1.3× QuickJS), and dictionary-mode polymorphic property access (`bench/RESULTS.md`); V8 JIT is 3.0× faster overall.

<details><summary>Full data table: ms per iteration and geomeans</summary>

| Workload (mean ms/iter, steady state, lower = better) | Offscript | QuickJS | Hermes | Node `--jitless` | Node (V8 JIT) |
| --- | ---: | ---: | ---: | ---: | ---: |
| `zoo-richards` | **1.00** | 2.37 | 1.63 | 1.30 | 0.10 |
| `zoo-deltablue` | **1.95** | 4.93 | 3.46 | 2.46 | 0.28 |
| `zoo-crypto` | **29.6** | 81.1 | 53.7 | 69.3 | 5.0 |
| `zoo-raytrace` | **11.6** | 31.8 | 27.4 | 13.2 | 2.4 |
| `zoo-navier-stokes` | **16.1** | 48.0 | 53.0 | 51.7 | 5.1 |
| `zoo-splay` | **0.99** | 1.82 | 2.23 | 1.61 | 0.46 |
| `tooling-acorn` | **133** | 345 | 214 | 147 | 77 |
| `tooling-esprima` | **175** | 395 | 257 | 212 | 109 |
| `tooling-marked` | **33.9** | 1,607 | n/s¹ | 47.2 | 39.2 |
| `app-vdom` | **21.8** | 66.0 | 50.1 | 26.2 | 11.6 |
| `app-json` | **37.8** | 63.4 | 50.9 | 47.3 | 42.2 |
| `app-async` | 7.68 | n/s² | n/s¹ | **5.23** | 3.47 |
| `app-classes` | **9.46** | 13.9 | n/s¹ | 9.62 | 3.31 |
| `micro-json-stringify` | 2.26 | 6.13 | 5.35 | **1.27** | 1.05 |
| `micro-array-callbacks` | **0.82** | 2.72 | 4.09 | 1.37 | 0.64 |
| `micro-int-math` | 2.29 | 1.71 | 2.79 | **1.35** | 0.09 |
| `octane-regexp` | 44.2 | 156 | 95.8 | **22.3** | 7.4 |

¹ `hermesc` rejects private fields (`#x`) or async generators. ² Upstream `qjs` lacks `queueMicrotask` (QuickJS-NG has it).

| Offscript ÷ engine, geomean | QuickJS (16) | Hermes (14) | Node `--jitless` (17) | Node (V8 JIT) (17) |
| --- | ---: | ---: | ---: | ---: |
| time per iteration | 0.36× (faster on 15) | 0.49× (14) | 0.86× (13) | 3.02× (2) |
| instructions per iteration (`perf stat`) | 0.42× | 0.53× | 0.95× | 4.46× |
| peak RSS | 6.24× | 4.45× | 0.83× | 0.70× |

**49-workload scoreboard** (`bench/RESULTS.md`, release-LTO `868ae6ff`): 1.01× QuickJS-NG instructions (fewer on 22), 2.62× V8 `--jitless`, 1.35× Hermes (37 workloads); peak RSS 5.11× QuickJS-NG and 0.75× V8 `--jitless`. HEAD's 17-workload subset is 0.95× Node `--jitless` instructions; remaining losses are property-access/prototype lookups (23% of real-code cycles), RegExp, GC, and number boxing.

</details>

## 4. Memory footprint & start-up

![Start-up time, start-up peak RSS and peak RSS under load](charts/memory-startup.svg)

- **Start-up:** cached `run` takes **8.5 ms / 37 MiB** (23.9 MiB release-LTO) and an `offscript compile` executable takes **7.5 ms / 24.7 MiB**, vs Node (19–22 ms / 42–45 MiB) and QuickJS/Hermes (2–3 ms / 3–4 MiB).
- **Private vs shared:** only **5.1 MiB** is `Private_Dirty` (GC heap, allocator, stacks); ~28 MiB is clean file-backed code (binary 19.6 MiB, `.cwasm` 8.3 MiB), shared across processes and reclaimable.
- **Under load:** compute workloads stay within 2–6 MiB of the floor; under allocation pressure Offscript uses 6–54% less RSS than Node on every row and narrows to 1.1–3.3× QuickJS.

<details><summary>Full data table: start-up, smaps floor, peak RSS under load, first-run compile cost</summary>

`(typeof console === "object" ? console.log : print)("ok")`, median of 20 processes (`wait4` wall); `offscript compile` executable: median of 13 minimal runs.

| Engine | Wall (ms) | CPU (ms) | Peak RSS (MiB) | Instructions (M) |
| --- | ---: | ---: | ---: | ---: |
| Offscript, empty cache (runtime built once) | 2,400 (8,300–10,000 on one core) | 8,300–11,100 | 316 | n/m |
| Offscript, first run (runtime cached) | 50.6 | 33.0 | 58.7 | 226.5 |
| **Offscript, cached** | **8.5** | 6.9 | **37.1** | 28.8 |
| **Offscript `compile` executable (cached / cacheless `memfd`)** | **7.5** / 26 | n/m | **24.7** / 25.4 | n/m |
| QuickJS | 2.2 | 0.8 | 3.1 | 1.6 |
| Hermes (`.hbc` precompiled, 1 ms `hermesc`) | 2.5 | 1.3 | 3.9 | 2.8 |
| Node `--jitless` | 21.6 | 19.5 | 42.4 | 117.7 |
| Node (V8 JIT) | 19.0 | 16.3 | 45.0 | 93.8 |

Empty-cache builds are one-time (`scripts/build-release.sh` embeds precompiled runtimes for ~0.1 s cold start). `offscript compile` takes 1.0 s (+2.19 MB compressed `.cwasm`, +0.36 MB `.wasm` fallback) and maps cached native code or falls back to a sealed `memfd` (26 ms, 25.4 MiB).

| `/proc/PID/smaps_rollup`, cached `console.log("ok")` (~33 MiB RSS while sleeping) | Resident | Kind |
| --- | ---: | --- |
| `offscript` binary (Wasmtime, Cranelift, Oxc, the host) | 19.6 MiB | clean, file-backed (2.5 MiB private dirty) |
| Cached runtime native code (`runtime-v24-script-*.cwasm`) | 8.3 MiB | clean, file-backed, paged in on demand |
| Anonymous memory: GC heap pages, allocator, stacks | 2.5 MiB | private dirty |
| Shared libraries | 2.2 MiB | clean, file-backed |
| **Total `Private_Dirty`** | **5.1 MiB** | 25 GiB **virtual** is reserved for Wasm memory, GC, and guard pages |

GC heap capacity is touched on demand: `run` 16 MiB (0.5 MiB empty), `repl` 4 MiB, `serve` 2 MiB/worker (`src/cli/mod.rs`).

| Peak RSS under load (MiB) | Kind | Offscript | QuickJS | Hermes | Node `--jitless` | Node (V8 JIT) |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| `zoo-richards` | compute | 39.5 | 3.5 | 4.7 | 44.1 | 55.4 |
| `zoo-navier-stokes` | compute | 42.7 | 5.7 | 14.6 | 48.8 | 59.4 |
| `zoo-splay` | allocation / GC | 294 | 144 | 118 | 362 | 314 |
| `tooling-acorn` | allocation / GC | 125 | 115 | 38 | 169 | 199 |
| `app-json` | allocation / GC | 86.5 | 26.6 | 21.8 | 162 | 188 |

**First run (compile + Wasmtime + run) vs cached run:**

| Script | Size | First run: wall / peak | Cached: wall / peak | QuickJS / Node (V8 JIT) wall | `hermesc` CPU |
| --- | ---: | ---: | ---: | ---: | ---: |
| `zoo-richards` (300 iterations) | 35 KB | 0.60 s / 69 MiB | 0.33 s / 40 MiB | 0.73 s / 0.07 s | 4.5 ms |
| `tooling-marked` (2 iterations) | 151 KB | 1.24 s / 94 MiB | 0.10 s / 50 MiB | 3.24 s / 0.13 s | unsupported |
| `octane-regexp` (8 iterations) | 143 KB | 1.25 s / 94 MiB | 0.44 s / 49 MiB | 1.42 s / 0.13 s | 19 ms |
| `tooling-acorn` (4 iterations) | 537 KB | 2.87 s / 159 MiB | 0.67 s / 125 MiB | 1.69 s / 0.41 s | 78 ms |
| `tooling-esprima` (3 iterations) | 574 KB | 3.60 s / 176 MiB | 0.66 s / 141 MiB | 1.38 s / 0.42 s | 91 ms |
| Octane Typescript (Zoo harness) | 2.0 MB `.hbc` | 10.4 s / 335 MiB | 3.5 s / 164 MiB | 6.6 s / 1.7 s | 208 ms |
| Octane EarleyBoyer (Zoo harness) | | 9.3 s / **969 MiB** | 4.1 s / 55 MiB | 6.2 s / 4.1 s | 43 ms |

AOT compilation is Offscript's main cost: first runs add ~0.3–7 s and up to ~1 GiB (30–120× `hermesc` here; 11× on the release-LTO scoreboard). The cache pays this once per program/build, and `offscript compile` moves it to build time.

</details>

### Multi-tenant sandbox density (`N = 1 → 100` live isolated tenants in 1 host process)

Total process `VmRSS` (`RssAnon` in parentheses at `N = 100`, medians of 3 runs) holding `N` initialized, warm, memory-isolated tenants simultaneously inside a single OS process. Offscript instantiates `N` independent `wasmtime::Store`s sharing one `Engine` and precompiled runtime `.cwasm`; Node.js 26 uses `node:worker_threads` (1 V8 `Isolate` per tenant); Deno 2.9 uses Web `Worker`s (1 V8 `Isolate` per tenant); Bun 1.3 uses Web `Worker`s (1 `JSC::VM` per tenant).

- **Webhook & rule-engine sandbox** (64-rule `Map`, 3 `RegExp`s, 25 JSON invocations/tenant; linked Offscript unit: `27.6 KiB` `.wasm`, `112.0 KiB` `.cwasm`):

| Runtime (Isolation unit) | `N = 1` | `N = 10` | `N = 25` | `N = 50` | `N = 100` (`VmRSS` / `RssAnon`) | Marginal RAM / tenant (`1→100`) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| **Offscript** (`wasmtime::Store`, 16 MiB cap) | **38.6 MiB** | **50.4 MiB** | **75.2 MiB** | **117.2 MiB** | **201.5 MiB** (`139.8 MiB`) | **`+1.65 MiB`** (`+1.35 MiB` anon) |
| **Offscript** (`wasmtime::Store`, 2 MiB server cap) | **34.3 MiB** | **52.1 MiB** | **81.4 MiB** | **130.0 MiB** | **226.8 MiB** (`165.9 MiB`) | **`+1.94 MiB`** (`+1.62 MiB` anon) |
| Bun 1.3.13 (`JSC::VM` Worker) | 56.0 MiB | 86.1 MiB | 137.2 MiB | 216.0 MiB | 385.2 MiB (`350.2 MiB`) | `+3.33 MiB` (`2.0×` Offscript) |
| Deno 2.9.8 (`V8 Isolate` Worker) | 44.1 MiB | 110.8 MiB | 222.1 MiB | 407.8 MiB | 780.5 MiB (`575.5 MiB`) | `+7.44 MiB` (`4.5×` Offscript) |
| Node.js 26.13 (`V8 Isolate` `worker_threads`) | 57.7 MiB | 131.6 MiB | 255.1 MiB | 456.5 MiB | 857.4 MiB (`623.6 MiB`) | `+8.08 MiB` (`4.9×` Offscript) |

- **Full Hono 4.13 + Zod 3.25 + Preact 10 SSR app** (`210 KB` bundle, 10 async SSR + JSON requests/tenant; linked Offscript unit: `800 KiB` `.wasm`, `1.8 MiB` faulted `.cwasm`):

| Runtime (Isolation unit) | `N = 1` | `N = 10` | `N = 25` | `N = 50` | `N = 100` (`VmRSS` / `RssAnon`) | Marginal RAM / tenant (`1→100`) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| **Offscript** (`wasmtime::Store`, 2 MiB server cap) | **41.4 MiB** | **66.5 MiB** | **107.9 MiB** | **176.8 MiB** | **314.4 MiB** (`248.9 MiB`) | **`+2.76 MiB`** (`+2.43 MiB` anon) |
| **Offscript** (`wasmtime::Store`, 16 MiB cap) | 46.3 MiB | 73.4 MiB | 126.3 MiB | 214.7 MiB | 390.8 MiB (`326.5 MiB`) | `+3.48 MiB` (`+3.21 MiB` anon) |
| Bun 1.3.13 (`JSC::VM` Worker) | 72.2 MiB | 131.3 MiB | 237.1 MiB | 392.7 MiB | 698.1 MiB (`661.8 MiB`) | `+6.32 MiB` (`2.3×` Offscript) |
| Deno 2.9.8 (`V8 Isolate` Worker) | 51.0 MiB | 158.3 MiB | 337.2 MiB | 634.6 MiB | 1,230.5 MiB (`1,010.0 MiB`) | `+11.91 MiB` (`4.3×` Offscript) |
| Node.js 26.13 (`V8 Isolate` `worker_threads`) | 73.2 MiB | 228.5 MiB | 498.0 MiB | 893.3 MiB | 1,674.9 MiB (`1,430.4 MiB`) | `+16.18 MiB` (`5.9×` Offscript) |

## Reproducing

```sh
./scripts/agent-cargo.sh build --features http --bin offscript --bin offscript-http --bin http-bench
scripts/bench-http-node-compare.py tcp          # real TCP servers vs Node.js 26 (CPUs 2-5, load on 6,7)
scripts/bench-http-node-compare.py nodecompat   # identical node:* program on Offscript and Node.js 26
scripts/bench-http-node-compare.py report target/bench-http-live/{tcp,nodecompat}.json
BENCH_WORK=$PWD/target/bench-live/work scripts/bench.py fetch tooling-acorn tooling-esprima tooling-marked octane-regexp
scripts/bench-engine-compare.py --reps 5 startup
scripts/bench-engine-compare.py --reps 5 workloads        # default 17-workload cross-section; or name workloads
scripts/bench-engine-compare.py --reps 3 zoo              # all 13 Octane benchmarks; or name them
scripts/bench-engine-compare.py report target/bench-live/{startup,workloads,zoo}.json
scripts/render-benchmark-charts.py                        # regenerate docs/charts/*.svg from the tables
```

- Outputs/caches go to `target/bench-live/` and `target/bench-http-live/`; engines come from `target/tools/` (`scripts/bench.py tools` + QuickJS `2026-06-04`).
- `OFFSCRIPT_CACHE_DIR` must be an absolute path (a relative path silently disables the cache). Full 54-workload scoreboard: `scripts/bench.py run` ([`bench/README.md`](../bench/README.md)).
