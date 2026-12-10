# Benchmarks

Same-window, identical-input comparisons of Offscript against Node.js 26, QuickJS, Hermes, and Node.js `--jitless`. Complete numbers sit under each chart; see [`bench/README.md`](../bench/README.md) and [`bench/RESULTS.md`](../bench/RESULTS.md) for the 49-workload scoreboard, and [`web-platform.md`](web-platform.md), [`node-compat.md`](node-compat.md), and [`security.md`](security.md) for runtime details.

## Headlines

| | Offscript | Compared with |
| --- | --- | --- |
| HTTP server RSS, 1 worker idle → peak | **35 → 39 MiB** | Node.js 26: 78 → 102 MiB |
| HTTP server RSS, 4 workers idle → peak | **41 → 50 MiB** | Node.js 26 `node:cluster`: 320 → 415 MiB |
| HTTP req/s, 1 core, `GET /fixed` / `POST /json` | 70k / 37k | Node.js 26: **124k / 88k** |
| `--node-compat` middleware + ALS + HMAC + gzip | **7.1k req/s, p99 7.4 ms, 78 MiB** | Node.js 26 (same code): 5.8k req/s, p99 15.1 ms, 151 MiB |
| Zoo/Octane geomean (13 benchmarks), × QuickJS | **2.07×** | Node `--jitless` 1.73×, Hermes 1.20×, Node (V8 JIT) 23.8× |
| 16 workloads with a QuickJS baseline, speedup over QuickJS (geomean) | **2.77×** | Hermes 1.16× (14 supported), Node `--jitless` 2.31×, Node (V8 JIT) 8.54× |

## Setup

| | |
| --- | --- |
| Host | AMD Ryzen 9 7950X (16C/32T), Linux 7.3.0; shared host (load 2.3–14.7 on 2026-12-10) — compare runtimes within a table only. |
| Pinning | Servers/engines on CPU 2 (`taskset -c 2`), or CPUs 2–5 for 4-worker servers; HTTP load on CPUs 6–7 (6–11 for 4 workers). Agent builds avoid CPUs 2, 3, 18, 19 (`scripts/agent-cargo.sh`). |
| Offscript | `target/test262/offscript` (`test262` profile: opt-level 2, no LTO — understates release-LTO in `bench/RESULTS.md`), `--features http`, warm `OFFSCRIPT_CACHE_DIR`. HTTP taken at `9f129696c`. |
| Node.js | v26.13.0 (V8 14.6.202.34): `node` (Sparkplug/Maglev/TurboFan) and `node --jitless` (Ignition only). |
| QuickJS / Hermes | QuickJS `2026-06-04` (`-O2`, `qjs --script`); Hermes v0.13.0 (`hermesc -O -emit-binary` AOT, then `hermes x.hbc`). |

**Method:** identical input bytes per engine (SHA-256 verified Octane/Zoo prelude, `scripts/bench.py assemble`, shared HTTP JS) with verified outputs; interleaved repetitions, medians of 3 (Zoo, HTTP), 5 (workloads), or 20 (start-up); peak RSS from `wait4` (`bench/rsswrap.c`) or summed `VmHWM`.

## 1. HTTP server & `--node-compat` vs Node.js

![HTTP throughput, latency and memory of Offscript vs Node.js 26](charts/http-vs-node.svg)

- **Memory:** 1 worker uses **35 → 39 MiB** vs Node's 78 → 102 MiB (2.3–2.6× less); 4 threaded workers in one process use **41 → 50 MiB** vs Node `node:cluster` at **320 → 415 MiB** (~8× less).
- **Throughput & latency:** Node serves 1.5–2.4× more req/s with lower p50/p99; Offscript has lower max latency in 11 of 12 cells.
- **`--node-compat`:** On middleware + `AsyncLocalStorage` + HMAC + gzip, Offscript is **1.23× faster** with half the p99 (**7.4 vs 15.1 ms**) and half the RSS (**78 vs 151 MiB**); over a 5,000-request soak, Node's JIT reaches 1.73× throughput while Offscript keeps lower p99/max and grows only **+6 vs +53 MiB**.

**Real TCP HTTP/1.1** (medians of 3 runs): `offscript compile --standalone --runtime http` (`examples/http/app.js`) vs Node 26 `node:http` / `node:cluster` on identical routes. `http-bench` runs 5 s after 2 s warmup with exact response verification; 1 worker on CPU 2 (client CPUs 6–7), 4 workers on CPUs 2–5 (3 clients on CPUs 6–11); idle RSS is post-warmup and peak RSS is summed `VmHWM`.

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

**`--node-compat`** (medians of 3 interleaved runs on CPU 2, warm cache): byte-identical `node:*` module (`node:http`, `crypto`, `zlib`, `stream`, `async_hooks`, `perf_hooks`), 5,000 reqs (500 warmup; none on Soak) at c=50 with verified responses/signatures and `AsyncLocalStorage` isolation, peak RSS via `wait4`. Offscript dispatches via `Server#handleFetch`; Node runs in-process `http.createServer` (skips header serialization, favors Node) plus loopback TCP `fetch` for reference.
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

- **Start-up:** cached `run` takes **8.5 ms / 37 MiB** (23.9 MiB release-LTO) and `compile --standalone` takes **7.5 ms / 24.7 MiB**, vs Node (19–22 ms / 42–45 MiB) and QuickJS/Hermes (2–3 ms / 3–4 MiB).
- **Private vs shared:** only **5.1 MiB** is `Private_Dirty` (GC heap, allocator, stacks); ~28 MiB is clean file-backed code (binary 19.6 MiB, `.cwasm` 8.3 MiB), shared across processes and reclaimable.
- **Under load:** compute workloads stay within 2–6 MiB of the floor; under allocation pressure Offscript uses 6–54% less RSS than Node on every row and narrows to 1.1–3.3× QuickJS.

<details><summary>Full data table: start-up, smaps floor, peak RSS under load, first-run compile cost</summary>

`(typeof console === "object" ? console.log : print)("ok")`, median of 20 processes (`wait4` wall); `compile --standalone`: median of 13 minimal runs.

| Engine | Wall (ms) | CPU (ms) | Peak RSS (MiB) | Instructions (M) |
| --- | ---: | ---: | ---: | ---: |
| Offscript, empty cache (runtime built once) | 2,400 (8,300–10,000 on one core) | 8,300–11,100 | 316 | n/m |
| Offscript, first run (runtime cached) | 50.6 | 33.0 | 58.7 | 226.5 |
| **Offscript, cached** | **8.5** | 6.9 | **37.1** | 28.8 |
| **Offscript `compile --standalone` (cached / cacheless `memfd`)** | **7.5** / 26 | n/m | **24.7** / 25.4 | n/m |
| QuickJS | 2.2 | 0.8 | 3.1 | 1.6 |
| Hermes (`.hbc` precompiled, 1 ms `hermesc`) | 2.5 | 1.3 | 3.9 | 2.8 |
| Node `--jitless` | 21.6 | 19.5 | 42.4 | 117.7 |
| Node (V8 JIT) | 19.0 | 16.3 | 45.0 | 93.8 |

Empty-cache builds are one-time (`scripts/build-release.sh` embeds precompiled runtimes for ~0.1 s cold start). `compile --standalone` takes 1.0 s (+2.19 MB compressed `.cwasm`, +0.36 MB `.wasm` fallback) and maps cached native code or falls back to a sealed `memfd` (26 ms, 25.4 MiB).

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

AOT compilation is Offscript's main cost: first runs add ~0.3–7 s and up to ~1 GiB (30–120× `hermesc` here; 11× on the release-LTO scoreboard). The cache pays this once per program/build, `--lazy` roughly halves large first runs (`bench/RESULTS.md`), and `compile --standalone` moves it to build time.

</details>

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
- `OFFSCRIPT_CACHE_DIR` must be an absolute path (a relative path silently disables the cache). Full 49-workload scoreboard: `scripts/bench.py run` ([`bench/README.md`](../bench/README.md)).
