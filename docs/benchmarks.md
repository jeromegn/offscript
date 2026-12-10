# Benchmarks

Same-window, identical-input comparisons of Offscript against QuickJS, Hermes,
Node.js without its JIT, and Node.js with V8's full JIT. The recorded
49-workload scoreboard and its methodology are in
[`bench/README.md`](../bench/README.md) and
[`bench/RESULTS.md`](../bench/RESULTS.md).

## Headlines

| Comparison (Offscript, cached) | vs QuickJS | vs Hermes | vs Node `--jitless` | vs Node (V8 JIT) |
| --- | ---: | ---: | ---: | ---: |
| Zoo/Octane score, 13 benchmarks, geomean (higher = faster) | **2.07×** | **1.73×** | **1.20×** | 0.087× |
| 17 workloads, time per iteration, geomean (lower = faster) | **0.36×** | **0.49×** | **0.86×** | 3.02× |
| 17 workloads, instructions per iteration, geomean | 0.42× | 0.53× | 0.95× | 4.46× |
| 17 workloads, peak RSS, geomean | 6.24× | 4.45× | **0.83×** | **0.70×** |
| `console.log("ok")` wall (Offscript 8.5 ms) | 2.2 ms | 2.5 ms | 21.6 ms | 19.0 ms |
| `console.log("ok")` peak RSS (Offscript 37 MiB) | 3.1 MiB | 3.9 MiB | 42 MiB | 45 MiB |

- Offscript beats every interpreter, including V8's Ignition, on the Zoo score
  geomean and on most fixed-iteration workloads. V8 with Maglev and TurboFan
  remains 3–11× faster.
- Offscript beats V8's JIT on two workloads: `app-json` (0.90×) and
  `tooling-marked` (0.87×).
- Native TypeScript (`offscript run x.ts`) runs numeric, record and
  fluid-solver kernels 20–100× faster than QuickJS, with zero number boxes and
  zero GC allocations once scalar replacement applies. V8's JIT is still 1.2–3.4× faster on these
  kernels.
- Memory: a 37 MiB floor at this build (23.9 MiB for the release-LTO build),
  against 3–4 MiB for QuickJS and Hermes. Offscript's peak is below Node's on
  all 17 fixed-iteration workloads, but not on Octane zlib or Gameboy.

## Setup

| | |
| --- | --- |
| Host | AMD Ryzen 9 7950X (16C/32T), Linux 7.3.0; shared host, load average 2.3–14.7 during the run (2026-12-10) |
| Pinning | every measured process on CPU 2 (`taskset -c 2`). Agent builds avoid CPUs 2, 3, 18 and 19 (`scripts/agent-cargo.sh`). Multi-threaded engines (V8's concurrent compiler, Offscript's tier-up) share that one core. |
| Offscript | `b8db0482c`, `target/test262/offscript`: the `test262` profile (opt-level 2, no LTO), **not** the release-LTO build of `bench/RESULTS.md`, so it understates release performance. `--features http`; `OFFSCRIPT_CACHE_DIR` primed. |
| QuickJS | Fabrice Bellard's upstream `2026-06-04`, built with its own `Makefile` (`-O2`), run as `qjs --script` |
| Hermes | v0.13.0 release CLI (the binary reports `0.12.0`, HBC v96). `hermesc -O -emit-binary` ahead of time, then `hermes x.hbc`. |
| Node.js | v26.13.0 (V8 14.6.202.34). `node --jitless` (Ignition only, no runtime codegen) and plain `node` (Sparkplug, Maglev, TurboFan). Both evaluate the file as a global classic script through `bench/lib/node-launch.js`. |

Method:

- **Identical bytes.** Every engine runs the same file:
  - Zoo: javascript-zoo's `harness/prelude-print.js` plus the unmodified
    Octane source, with SHA-256 checked.
  - Workloads: `scripts/bench.py`'s `assemble`, i.e. the scoreboard's inputs.
  - TypeScript: the example plus one untyped driver.
- **Correctness.** Every workload's digest and every TS checksum agrees across
  engines.
- **Interleaving.** Engines are interleaved per repetition, with a rotating
  start. Values are medians: 3 reps for Zoo, 5 for workloads and TS, 20 for
  start-up.
- **Instrumentation.** `perf stat -e instructions:u,cycles:u`. Peak RSS is the
  engine process alone, from `wait4` (`bench/rsswrap.c`).
- **Offscript cache states.** *Cached* = the unit's native code is already in
  the cache (a repeat run). *First run* = the runtime is cached, the script is
  not: our compile plus Wasmtime's compile plus the run.

## A. JavaScript Zoo / Octane (higher is better)

Octane scores from the unmodified harness, each the median of 3 fresh processes.

| Benchmark | Offscript | QuickJS | Hermes | Node `--jitless` | Node (V8 JIT) |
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

Bold marks the best non-JIT engine.

Peak RSS (MiB, lower is better):

| | Richards | NavierStokes | Splay | EarleyBoyer | PdfJS | Gameboy | zlib | Typescript |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Offscript | 42 | 42 | 294 | 55 | 63 | 92 | 244 | 164 |
| QuickJS | 4 | 5 | 144 | 17 | 22 | 23 | 134 | 137 |
| Hermes | 5 | 16 | 122 | 17 | 19 | 15 | 22 | 59 |
| Node `--jitless` | 45 | 50 | 365 | 109 | 143 | 88 | 48 | 283 |
| Node (V8 JIT) | 57 | 60 | 370 | 125 | 232 | 153 | 68 | 304 |

- Losses: RegExp (0.52× Node `--jitless`; V8's Irregexp), DeltaBlue (0.81×),
  Gameboy (0.91×), and Box2D (0.89× Hermes).
- `SplayLatency` is the lowest of the interpreters: GC pauses under a large,
  retained tree.
- These are not zoo.js.org's published numbers, which use other hardware and
  `d8` shells. Only the ratios within this table are meaningful.

## B. Identical application and tooling workloads

Mean milliseconds per iteration (total ÷ N, steady state, lower is better). The
same assembled `.js` file runs on every engine.

| Workload | Offscript | QuickJS | Hermes | Node `--jitless` | Node (V8 JIT) |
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

Bold marks the best non-JIT engine. ¹ `hermesc` rejects private fields
(`#x`) or async generators. ² Upstream `qjs` has no `queueMicrotask` global;
QuickJS-NG does.

| Offscript ÷ engine, geomean | QuickJS (16) | Hermes (14) | Node `--jitless` (17) | Node (V8 JIT) (17) |
| --- | ---: | ---: | ---: | ---: |
| time per iteration | 0.36× (faster on 15) | 0.49× (14) | 0.86× (13) | 3.02× (2) |
| instructions per iteration | 0.42× | 0.53× | 0.95× | 4.46× |
| peak RSS | 6.24× | 4.45× | 0.83× | 0.70× |

Where Offscript leads:

- Numeric kernels: `zoo-navier-stokes` and `zoo-crypto` are 2.3–3.2× faster
  than Node `--jitless`.
- Parsers and tooling: `acorn`, `esprima` and `marked`. `marked` is 47× faster
  than QuickJS, whose backtracking RegExp engine dominates.
- Array callbacks, the virtual DOM, and JSON-heavy application code.
  `app-json` beats V8's JIT.

Where it trails:

- **Backtracking RegExp.** `octane-regexp` is 2.0× Node `--jitless`; V8's
  Irregexp bytecode is faster than our engine even without its native-code
  tier.
- **`JSON.stringify`.** `micro-json-stringify` is 1.8×.
- **Promise-heavy code.** `app-async` is 1.5×.
- **Integer division and conversion.** `micro-int-math` executes half of
  QuickJS's instructions but runs at a lower IPC (1.3× QuickJS's time).
- **Dictionary-mode, polymorphic property access.** This is the top family in
  the recorded profiles (`app-objects`, `app-mapset` and `tooling-source-map` in
  `bench/RESULTS.md`).

### The recorded 49-workload scoreboard (`bench/RESULTS.md`)

That scoreboard is the release-LTO build of trunk `868ae6ff`, which is older
than this run. It compares against QuickJS-NG (Bowser's build), not upstream
QuickJS.

| Offscript ÷ reference, geomean | QuickJS-NG | V8 `--jitless` | Hermes (37) |
| --- | ---: | ---: | ---: |
| instructions, 49 workloads | 1.01× (fewer on 22) | 2.62× | 1.35× |
| cycles, 12 workloads re-measured in one quiet window | 0.84× | 2.77× | 1.75× |
| peak RSS | 5.11× | 0.75× | 4.04× |

- **YouTube watch page, cached visit:** **81 ms**, **0.49 G** instructions,
  0.23 G cycles, 131 MiB. QuickJS-NG takes 276–300 ms, 1.95 G instructions and
  37 MiB. The first visit takes 20.7 s and 942 MiB.
- The live subset above suggests HEAD has moved ahead of `868ae6ff` against
  Node `--jitless` (instructions 0.95× here, against 2.62× there). It covers
  17 workloads, not 49; only a scoreboard rerun at HEAD settles it.
- Ranked remaining losses in the scoreboard: property-access hash lookups and
  prototype walks (23% of real code's cycles), then the RegExp engine, the GC,
  and number boxing.

## C. TypeScript: native Wasm GC vs `--mode js` vs other engines

Identical logic in every column:
- **Native:** `offscript run x.ts`.
- **`--mode js`:** the same `.ts` file, checked by TypeScript 7.
- **The other columns:** the tsrs-emitted JavaScript (from
  `offscript compare`).

Every column runs the same untyped driver (K calls, then a checksum). Cost per
call is (run with K = N − run with K = 0) / N, so start-up and compilation
cancel.

| ms per call (lower is better) | Native TS | `--mode js` | Offscript on emitted JS | QuickJS | Node `--jitless` | Node (V8 JIT) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `loop.ts` `numeric(20000)` | **0.0174** | 0.314 | 0.256 | 0.884 | 0.817 | 0.0051 |
| `loop.ts` `workload(20000)` (temp record per iteration) | **0.0174** | 0.443 | 0.360 | 1.773 | 0.935 | 0.0057 |
| `retained.ts` `workload(10000)` (10,000 retained records) | **0.0717** | 0.709 | 0.700 | 2.193 | 1.157 | 0.0605 |
| `navier-stokes.ts` frame (128×128) | **3.13**³ | fails⁴ | 29.1⁵ | 65.4⁵ | 53.3⁵ | 2.01⁵ |

| Instructions per call (M) | Native TS | `--mode js` | Offscript on emitted JS | QuickJS | Node `--jitless` | Node (V8 JIT) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `numeric(20000)` | 0.300 | 7.96 | 5.56 | 19.6 | 17.5 | 0.173 |
| `workload(20000)` | 0.300 | 11.3 | 8.91 | 41.5 | 23.0 | 0.187 |
| `retained` `workload(10000)` | 1.55 | 18.2 | 18.1 | 42.7 | 26.7 | 1.11 |
| `navier-stokes` frame | n/a | n/a | 790 | 1,195 | 1,369 | 31.2 |

Allocations per call, counted by Wasmtime (`offscript compare --bench`, at 1,000
iterations):

| | Generic (legacy) JS path | Native records | Native + scalar replacement |
| --- | ---: | ---: | ---: |
| `loop.ts` `workload`: number boxes / GC allocations | 10,003 / 28,012 | 0 / 1,000 | **0 / 0** |
| `loop.ts` `numeric` | 10,003 / 22,012 | 0 / 0 | 0 / 0 |
| `retained.ts` `workload` | 12,005 / 39,056 | 0 / 1,009 | 0 / 1,009 (retained, so not removable) |
| `navier-stokes.ts` `step` (`target/test262/navier`) | n/a | 0 / 0 | 0 / 0 |

- Native TS is 10–25× faster than `--mode js` and 20–100× faster than
  QuickJS. Scalar replacement makes the record loop cost the same as the pure
  numeric loop (0.300 M instructions).
- `--mode js` is 2.8–4.0× faster than QuickJS and 1.6–2.6× faster than Node
  `--jitless`. It costs 1.0–1.25× as much as running the emitted JS directly
  (no type hints), and peaks about 11 MiB higher; neither was profiled.
- V8's JIT stays ahead of native TS: 3.0–3.4× on the loops, 1.6× on
  navier-stokes (with different protocols), and 1.2× on retained records.

Footnotes:

3. At HEAD, `offscript run examples/navier-stokes.ts` fails (`bounds proof in
   addFields: buffer has no proven allocation length`). The native figure comes
   from the stateful harness `target/test262/navier` (`compile_stateful`: setup
   / step / inspect). It is a warm in-process median of 9×25 frames after 200
   warm-ups, and is bit-exact against the original Zoo kernel. The same harness
   measures QuickJS at 64.4 ms per frame on the emitted port and 45.9 ms on the
   original Zoo source.
4. TypeScript 7 rejects it under `--mode js`: `Object is possibly 'undefined'`
   on indexed typed-array reads.
5. Process-level, 200 frames. `offscript compare` rejects this file, so its JS
   is `node:module` `stripTypeScriptTypes` output (the example uses only
   erasable types).

## D. Memory and start-up

### Start-up and memory floor

`(typeof console === "object" ? console.log : print)("ok")`. Values are the
median of 20 processes, with wall time from a blocking `wait4`.

| Engine | Wall (ms) | CPU (ms) | Peak RSS (MiB) | Instructions (M) |
| --- | ---: | ---: | ---: | ---: |
| Offscript, empty cache (runtime built once) | 2,400 (8,300–10,000 on one core) | 8,300–11,100 | 316 | n/m |
| Offscript, first run (runtime cached) | 50.6 | 33.0 | 58.7 | 226.5 |
| **Offscript, cached** | **8.5** | 6.9 | **37.1** | 28.8 |
| QuickJS | 2.2 | 0.8 | 3.1 | 1.6 |
| Hermes (`.hbc` precompiled, 1 ms `hermesc`) | 2.5 | 1.3 | 3.9 | 2.8 |
| Node `--jitless` | 21.6 | 19.5 | 42.4 | 117.7 |
| Node (V8 JIT) | 19.0 | 16.3 | 45.0 | 93.8 |

The empty-cache row is a one-time cost of this agent build. Release builds
from `scripts/build-release.sh` embed precompiled runtimes (about 0.1 s cold
start).

Where the floor goes. These are `/proc/PID/smaps` figures for a cached,
spinning script on this build: 38.7 MiB RSS. The release-LTO floor is 23.9 MiB
(`bench/RESULTS.md`), mostly because its binary text is smaller.

| Component | Resident | Notes |
| --- | ---: | --- |
| Shared Wasm GC runtime, native code (`runtime-v24-script-*.cwasm`) | 10.8 MiB | 16 MiB file, mapped from the cache and paged in on demand |
| `offscript` binary text | 10.4 MiB | 48 MiB mapped: Wasmtime, Cranelift, Oxc, the host |
| `offscript` binary read-only data | 8.8 MiB | 38 MiB mapped |
| Anonymous memory: GC heap pages, allocator, stacks | 6.4 MiB | 25 GiB **virtual** for Wasm memory and GC reservations plus guards |
| Shared libraries | 2.2 MiB | |

- The GC heap is a reservation that is touched on demand. `run` starts it at
  16 MiB capacity; an empty script occupies 0.5 MiB of it, and 0.5 MiB is
  resident (`OFFSCRIPT_TIMINGS=1`).
- `repl` starts at 4 MiB, and `serve` at 2 MiB per worker, since each HTTP
  session has its own heap (`src/cli/mod.rs`).

### Peak RSS under load (MiB, lower is better)

| Workload type | Workload | Offscript | QuickJS | Hermes | Node `--jitless` | Node (V8 JIT) |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| compute | `zoo-richards` | 39.5 | 3.5 | 4.7 | 44.1 | 55.4 |
| compute | `zoo-navier-stokes` | 42.7 | 5.7 | 14.6 | 48.8 | 59.4 |
| allocation / GC | `zoo-splay` | 294 | 144 | 118 | 362 | 314 |
| allocation / GC | `tooling-acorn` | 125 | 115 | 38 | 169 | 199 |
| allocation / GC | `app-json` | 86.5 | 26.6 | 21.8 | 162 | 188 |

- On compute workloads Offscript sits at its floor plus 2–6 MiB.
- Under allocation pressure the gap to QuickJS narrows to 1.1–3.3×. Offscript
  stays 6–54% below Node on every workload in this table.

### Server and `--node-compat` soak (from [`node-compat.md`](node-compat.md))

| Load | Warm wall | Peak RSS |
| --- | ---: | ---: |
| 500 requests (10 batches × 50 concurrent) | 250 ms | **76.9 MiB** |
| 5,000 requests (100 batches × 50 concurrent) | 2.55 s (~0.51 ms/request) | **77.5 MiB** (+0.6 MiB for 4,500 more requests) |

Each request runs:
- AES-256-GCM, HMAC-SHA256;
- a gzip/gunzip `pipeline`;
- `http.Server#handleFetch`;
- `AsyncLocalStorage` checks;
- `performance` marks.

Batch latency stays flat (21.6–28.6 ms) with no handle or
`AsyncLocalStorage` leaks.

### Compilation cost: first run vs cached

Whole-process figures for the fixed-iteration scripts (the first run includes
our compile, Wasmtime's compile and the full run):

| Script | Size | First run: wall / peak | Cached run: wall / peak | QuickJS / Node (V8 JIT) wall | `hermesc` CPU |
| --- | ---: | ---: | ---: | ---: | ---: |
| `zoo-richards` (300 iterations) | 35 KB | 0.60 s / 69 MiB | 0.33 s / 40 MiB | 0.73 s / 0.07 s | 4.5 ms |
| `tooling-marked` (2 iterations) | 151 KB | 1.24 s / 94 MiB | 0.10 s / 50 MiB | 3.24 s / 0.13 s | unsupported |
| `octane-regexp` (8 iterations) | 143 KB | 1.25 s / 94 MiB | 0.44 s / 49 MiB | 1.42 s / 0.13 s | 19 ms |
| `tooling-acorn` (4 iterations) | 537 KB | 2.87 s / 159 MiB | 0.67 s / 125 MiB | 1.69 s / 0.41 s | 78 ms |
| `tooling-esprima` (3 iterations) | 574 KB | 3.60 s / 176 MiB | 0.66 s / 141 MiB | 1.38 s / 0.42 s | 91 ms |
| Octane Typescript (Zoo harness) | 2.0 MB `.hbc` | 10.4 s / 335 MiB | 3.5 s / 164 MiB | 6.6 s / 1.7 s | 208 ms |
| Octane EarleyBoyer (Zoo harness) | | 9.3 s / **969 MiB** | 4.1 s / 55 MiB | 6.2 s / 4.1 s | 43 ms |

- Ahead-of-time compilation is Offscript's main cost. A first run costs
  roughly 0.3–7 s and up to ~1 GiB more than a cached run.
- Hermes' AoT compiler is 30–120× cheaper than that first-run delta here. The
  release-LTO scoreboard puts the compiler plus Wasmtime at 11× `hermesc`'s CPU
  time (geomean).
- The unit cache pays the compile once per program and build. `--lazy` cuts
  large first runs roughly in half, e.g. YouTube `base.js` drops from 26.8 s
  and 817 MiB to 12.4 s and 378 MiB (`bench/RESULTS.md`, "Eager and lazy").

## Reproducing

```sh
./scripts/agent-cargo.sh build --features http --bin offscript   # or a release build, passed via --offscript
./scripts/agent-cargo.sh build --bin navier                       # native navier-stokes frame harness
BENCH_WORK=$PWD/target/bench-live/work scripts/bench.py fetch tooling-acorn tooling-esprima tooling-marked octane-regexp

scripts/bench-engine-compare.py --reps 5 startup
scripts/bench-engine-compare.py --reps 5 workloads        # default 17-workload cross-section; or name workloads
scripts/bench-engine-compare.py --reps 5 ts
scripts/bench-engine-compare.py --reps 3 zoo              # all 13 Octane benchmarks; or name them
scripts/bench-engine-compare.py report target/bench-live/{startup,workloads,ts,zoo}.json
OFFSCRIPT_QJS=$PWD/target/tools/quickjs/quickjs-2026-06-04/qjs taskset -c 2 target/test262/navier target/bench-live/navier
```

- Results and caches go to `target/bench-live/` (`--out`).
- Engines come from `target/tools/` (`scripts/bench.py tools`, plus QuickJS
  `2026-06-04` built from its release tarball).
- `OFFSCRIPT_CACHE_DIR` must be an absolute path: a relative one silently
  disables the cache, and every run then recompiles the runtime.
- The 49-workload scoreboard: `scripts/bench.py run` (see
  [`bench/README.md`](../bench/README.md)).
