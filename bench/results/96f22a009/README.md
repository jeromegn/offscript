# Offscript on Linux x86-64 · December 20, 2026

The performance runs used the static musl developer build of `96f22a009`
with embedded runtimes, on a Ryzen 9 7950X. The SHA-256 of the CLI was
`d81c43bbf91add14bdfd1aa0245b1075c855087e0ea55c3afdcf716d504ef537`. The Test262 run used an optimized
GNU/Linux test build at the same revision. The measurements cover user
space. No VM or kernel module was enabled.

## JavaScript Zoo and Octane

The [raw scores](zoo.json) come from the unmodified Octane harness in
JavaScript Zoo at `a17d4e0aabe5`. We verified the source
and reference binary hashes and rotated engine order. Each sample launched
a fresh process pinned to the same CPU for a given program. Offscript
used default tiering with an empty script cache and a primed runtime.
The harness times its own work. These scores exclude process launch time.

Each cell is the median of three successful samples. Higher is better.
Fifteen programs produce 17 scores because Splay and Mandreel also measure
latency. The last row is the geometric mean of each engine’s score divided
by QuickJS-NG’s on the same 17 scores. All scores completed. We used
the Zoo March 2026 reference binaries on the same machine.

| Score | Offscript | QuickJS-NG | Hermes V1 | V8 jitless |
| --- | ---: | ---: | ---: | ---: |
| Richards | 3,421 | 1,270 | 2,619 | 2,754 |
| DeltaBlue | 3,177 | 1,224 | 2,651 | 2,886 |
| Crypto | 5,334 | 1,239 | 2,762 | 2,001 |
| RayTrace | 8,034 | 2,510 | 7,820 | 7,548 |
| EarleyBoyer | 8,883 | 2,716 | 9,493 | 10,912 |
| RegExp | 2,474 | 417 | 955 | 4,577 |
| Splay | 12,452 | 3,590 | 4,339 | 7,652 |
| SplayLatency | 8,500 | 10,265 | 11,522 | 6,400 |
| NavierStokes | 10,255 | 1,870 | 4,787 | 3,055 |
| PdfJS | 3,506 | 5,589 | 14,167 | 14,519 |
| Mandreel | 1,146 | 960 | 2,450 | 1,465 |
| MandreelLatency | 3,785 | 5,942 | 15,776 | 2,744 |
| Gameboy | 5,713 | 8,133 | 14,591 | 12,319 |
| CodeLoad | 20,348 | 21,105 | 10,452 | 68,509 |
| Box2D | 1,914 | 5,300 | 12,495 | 8,149 |
| zlib | 4,058 | 2,392 | 2,545 | 2,970 |
| Typescript | 11,112 | 14,186 | 32,644 | 34,847 |
| Relative to QuickJS-NG | 1.64× | 1.00× | 1.94× | 1.97× |

Five Offscript scores had a range greater than 10% of the median.
[Five more runs](zoo-repeats.json) on the same CPUs moved the Offscript
medians for EarleyBoyer, PdfJS, RayTrace and SplayLatency by +24.7%, +5.1%,
+0.9% and +3.6%, respectively. We also repeated zlib three times on
Offscript alone. Its median was 4,101, compared with 4,058 in the initial
run. The table keeps the original three samples for every score.

### Cached Octane comparison

The [separate cached run](cached.json) follows the previous 13-program
comparison and includes Node's JIT. The harness primes the Offscript script
cache before measurement. The baseline here is QuickJS 2026-06-04.
Hermes uses precompiled bytecode. The last row uses the same
13 throughput scores as the earlier table. SplayLatency is listed separately
and excluded from this average. QuickJS and Hermes differ from the Zoo
reference builds. This comparison cannot isolate the effect of caching.

| Score | Offscript | QuickJS | Hermes 0.13 | Node jitless | Node JIT |
| --- | ---: | ---: | ---: | ---: | ---: |
| Richards | 3,431 | 1,394 | 2,045 | 2,701 | 67,639 |
| DeltaBlue | 2,658 | 1,254 | 1,834 | 2,612 | 144,666 |
| Crypto | 5,817 | 1,487 | 2,199 | 1,768 | 65,731 |
| RayTrace | 7,708 | 2,829 | 3,327 | 6,700 | 166,128 |
| EarleyBoyer | 12,191 | 3,485 | 6,173 | 10,475 | 117,152 |
| RegExp | 2,605 | 531 | 915 | 3,856 | 14,910 |
| Splay | 12,784 | 5,175 | 4,850 | 5,770 | 9,328 |
| SplayLatency | 9,015 | 10,620 | 13,337 | 6,081 | 6,849 |
| NavierStokes | 10,098 | 2,999 | 2,811 | 3,029 | 62,773 |
| PdfJS | 5,715 | 6,345 | 7,452 | 13,198 | 69,792 |
| Gameboy | 8,919 | 11,064 | 9,901 | 11,767 | 105,049 |
| Box2D | 6,263 | 6,081 | 8,738 | 7,392 | 147,229 |
| zlib | 4,058 | 2,851 | 2,235 | 3,002 | 154,203 |
| Typescript | 15,972 | 18,907 | 25,702 | 31,876 | 73,831 |
| Relative to QuickJS | 1.98× | 1.00× | 1.24× | 1.74× | 21.96× |

## Fixed-work suite

[Full scoreboard](fixed.json) · milliseconds per iteration · lower is better.
The script assembles one checked input per workload. Offscript uses
`compile --link runtime` followed by execution of the cached Wasm unit.
The reference engines are the Wasm-configured QuickJS-NG build,
Node 26.13.0 with `--jitless`, Hermes 0.13.0 with precompiled bytecode
and Deno 2.9.8 with its JIT. These differ from the Zoo reference binaries.

Each workload ran interleaved on one CPU. The harness used its normal
iteration counts, five samples and a three-sample cap for expensive
compilations. It records startup, compilation, process RSS, instructions
and execution time separately. The last row shows relative throughput,
the geometric mean of QuickJS-NG time divided by engine time on the
39 common verified workloads. Rows marked † are excluded.
The empty driver measures overhead. The two YouTube workloads require
page captures that were unavailable. Hermes 0.13 could not compile 12 of the 52 available workloads.
A dash means no valid timing.

| Workload | Offscript | QuickJS-NG | Node jitless | Hermes 0.13 | Deno JIT |
| --- | ---: | ---: | ---: | ---: | ---: |
| app-async † | 6.8240 | 24.5145 | 5.1266 | — | 3.0578 |
| app-classes † | 8.9867 | 19.3907 | 9.2537 | — | 3.1852 |
| app-eventloop | 11.5874 | 68.8530 | 16.7126 | 24.6500 | 6.0837 |
| app-functional | 13.1065 | 45.1007 | 15.4245 | 30.2500 | 6.6225 |
| app-generators † | 53.1649 | 42.5057 | 25.5206 | — | 8.4920 |
| app-json | 35.4247 | 82.4676 | 47.5561 | 52.5500 | 44.5789 |
| app-mapset † | 19.4673 | 86.3085 | 18.5786 | — | 15.4257 |
| app-number | 32.7268 | 97.4377 | 36.3620 | 49.0556 | 9.4750 |
| app-objects | 11.1935 | 29.5944 | 11.5796 | 19.3333 | 8.8627 |
| app-proxy | 22.7152 | 51.4595 | 17.7637 | 63.5000 | 11.5888 |
| app-templating | 11.3849 | 31.3607 | 13.8921 | 26.7667 | 8.4200 |
| app-text | 27.3272 | 92.7286 | 40.6416 | 55.0833 | 15.7915 |
| app-typedarray | 38.3032 | 131.3847 | 48.0562 | 52.0833 | 6.1667 |
| app-vdom | 18.4333 | 85.6658 | 26.4821 | 49.7333 | 10.5194 |
| floor-empty † | 0.0000 | 0.0004 | 0.0035 | 0.0000 | 0.0030 |
| micro-array-callbacks | 0.9120 | 2.6598 | 0.9844 | 4.2700 | 0.6968 |
| micro-array-push | 0.3702 | 1.4068 | 0.5500 | 2.0600 | 0.1180 |
| micro-array-queue | 0.3169 | 3.8418 | 0.1088 | 12.5667 | 0.0870 |
| micro-arrays | 1.3391 | 4.9226 | 1.6694 | 4.8000 | 0.4513 |
| micro-calls † | 0.8395 | 4.6912 | 1.7628 | — | 0.0693 |
| micro-global-vars | 0.6267 | 2.4921 | 1.0119 | 1.4600 | 0.0452 |
| micro-int-math | 2.4893 | 5.1241 | 1.4381 | 3.0133 | 0.0839 |
| micro-json-parse | 2.1632 | 5.7671 | 1.7901 | 4.3500 | 1.7707 |
| micro-json-stringify | 2.4995 | 7.8282 | 1.3869 | 5.5667 | 1.4344 |
| micro-props | 1.0966 | 4.4078 | 1.7668 | 2.6000 | 0.1860 |
| micro-strings | 1.2403 | 4.8653 | 1.5898 | 2.9800 | 0.4527 |
| octane-box2d | 66.6646 | 148.5183 | 86.3454 | 68.6000 | 19.6791 |
| octane-code-load | 15.6313 | 8.5384 | 3.4057 | 15.3350 | 6.6178 |
| octane-earley-boyer | 31.3572 | 118.7272 | 36.1018 | 66.2500 | 10.9530 |
| octane-gbemu | 203.9075 | 509.9273 | 233.5258 | 259.5000 | 84.3068 |
| octane-mandreel | 893.9760 | 3,178.5730 | 1,040.9692 | 925.0000 | 85.2453 |
| octane-pdfjs | 70.2859 | 253.4812 | 85.3416 | 141.6250 | 41.0739 |
| octane-regexp | 36.8284 | 178.3106 | 25.4075 | 105.8750 | 7.9139 |
| octane-typescript | 794.1570 | 1,850.6498 | 936.7698 | 1,145.0000 | 584.4035 |
| octane-zlib | 8,970.9590 | 18,033.0095 | 5,414.4378 | 7,403.0000 | 327.5775 |
| page-youtube-all † | — | — | — | — | — |
| page-youtube-base † | — | — | — | — | — |
| tooling-acorn | 113.4188 | 416.8663 | 155.2247 | 213.5000 | 78.0814 |
| tooling-babel-parser † | 151.2047 | 506.0872 | 196.9437 | — | 100.9644 |
| tooling-csso † | 266.0030 | 646.6182 | 266.2089 | — | 178.9873 |
| tooling-esprima | 168.1997 | 557.5136 | 234.1806 | 280.3333 | 118.4897 |
| tooling-marked † | 32.1350 | 1,293.1557 | 43.6112 | — | 36.0304 |
| tooling-postcss † | 65.9999 | 174.5692 | 76.9374 | — | 46.2603 |
| tooling-prettier † | 221.3197 | 560.6057 | 235.8286 | — | 141.8495 |
| tooling-source-map | 135.8093 | 503.8679 | 181.8897 | 260.0000 | 64.5653 |
| tooling-terser † | 158.5003 | 451.1404 | 197.3919 | — | 152.6137 |
| tooling-typescript-transpile † | 49.6671 | 174.6677 | 91.4380 | — | 50.2080 |
| tooling-uglify | 388.1250 | 778.4658 | 373.4672 | 421.0000 | 319.1282 |
| zoo-crypto | 26.0612 | 213.1704 | 67.9386 | 55.1667 | 5.0918 |
| zoo-deltablue | 1.9895 | 6.5536 | 2.6181 | 3.7050 | 0.2599 |
| zoo-navier-stokes | 16.7785 | 88.0007 | 55.9704 | 55.6000 | 5.0440 |
| zoo-raytrace | 9.6848 | 35.3394 | 11.5651 | 23.7000 | 2.0222 |
| zoo-richards | 0.9713 | 3.6472 | 1.3317 | 1.7500 | 0.0990 |
| zoo-splay | 0.9063 | 2.1052 | 1.6457 | 1.7150 | 0.4764 |
| Relative to QuickJS-NG | 3.25× | 1.00× | 2.90× | 1.55× | 9.77× |

A [second run](fixed-repeat.json) repeated all 39 common workloads on
their original CPUs. The Offscript to QuickJS-NG ratio moved by 0.08%.
The [compiler and instruction measurements](gate.json) cover six
precompiled Zoo programs, a minimal module and string append scaling.

## Server-side rendering

[Per-launch samples](ssr.json) · 12 products, 3,489 bytes, four workers,
128 concurrent clients. See the [full protocol](../../../docs/benchmarks.md#user-space-catalogpage-ssr).
Only the Offscript modes were timed from launch to first response.

| Mode | First verified response | Steady requests/s | Range (requests/s) |
| --- | ---: | ---: | ---: |
| Default tiering | 81.9 ms | 50,950 | 50,829–51,143 |
| Whole program | 4,822.5 ms | 54,840 | 54,490–55,141 |
| Precompiled Wasm | 3,223.9 ms | 64,272 | 62,799–64,513 |
| Node.js 26.13 | — | 76,928 | 76,381–77,189 |
| Bun 1.3 | — | 68,254 | 67,199–70,124 |
| Deno 2.9 | — | 98,604 | 97,561–99,817 |

## CLI startup

[Startup samples](startup.json) · a one-line script that prints `ok`,
20 fresh processes per row pinned to CPU 2. The runtime cache is primed
for both Offscript rows. Hermes starts with precompiled bytecode.
QuickJS here is the June 2026 release.

| Program | Median wall time | Peak RSS |
| --- | ---: | ---: |
| Offscript, fresh script cache | 31.89 ms | 39.4 MiB |
| Offscript | 9.13 ms | 32.6 MiB |
| QuickJS | 2.19 ms | 2.9 MiB |
| Hermes | 2.52 ms | 4.4 MiB |
| Node.js jitless | 21.63 ms | 44.2 MiB |
| Node.js | 19.16 ms | 46.9 MiB |

## HTTP and Node APIs

[Loopback TCP](tcp.json) · standalone Offscript HTTP executable and
Node.js 26.13.0 with a two-second warmup followed by five seconds per
client count. The table gives medians from three launches. Process-tree
peak RSS sums high-water marks. With four workers, the p99 is the largest
of three load generators’ p99s.

| Route | Workers | Clients | Offscript req/s | p99 ms | MiB | Node req/s | p99 ms | MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `/fixed` | 1 | 32 | 117,338 | 0.38 | 43.8 | 128,952 | 0.46 | 89.0 |
| `/fixed` | 1 | 128 | 115,648 | 1.74 | 45.8 | 125,558 | 1.64 | 97.8 |
| `/headers` | 1 | 32 | 109,711 | 0.41 | 43.9 | 122,413 | 0.49 | 87.5 |
| `/headers` | 1 | 128 | 107,804 | 1.98 | 46.0 | 120,901 | 1.84 | 97.8 |
| `/json` | 1 | 32 | 70,926 | 0.60 | 44.2 | 90,345 | 0.65 | 91.2 |
| `/json` | 1 | 128 | 70,615 | 2.34 | 46.3 | 87,959 | 3.22 | 101.9 |
| `/fixed` | 4 | 32 | 365,818 | 0.16 | 51.7 | 349,659 | 0.24 | 408.9 |
| `/fixed` | 4 | 128 | 383,357 | 0.62 | 53.4 | 366,377 | 1.38 | 412.8 |
| `/headers` | 4 | 32 | 346,958 | 0.17 | 51.8 | 345,469 | 0.21 | 409.8 |
| `/headers` | 4 | 128 | 350,825 | 0.71 | 53.6 | 374,126 | 0.90 | 412.8 |
| `/json` | 4 | 32 | 223,391 | 0.22 | 52.1 | 294,606 | 0.29 | 417.8 |
| `/json` | 4 | 128 | 234,245 | 0.81 | 53.9 | 300,285 | 1.02 | 423.6 |

[Node API workloads](nodecompat.json) · three runs per cell on CPU 2.
Offscript uses `--node` and `handleFetch`. Node executes the same module
through an in-process adapter and separately through loopback TCP.

| Route | Requests | Runtime | Req/s | p99 ms | Peak MiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| api | 5000 | offscript | 21,094 | 15.46 | 137.4 |
| api | 5000 | node-inproc | 49,976 | 5.43 | 114.2 |
| api | 5000 | node-tcp | 9,335 | 16.62 | 191.1 |
| mw | 5000 | offscript | 9,450 | 5.59 | 75.3 |
| mw | 5000 | node-inproc | 6,206 | 13.76 | 152.3 |
| mw | 5000 | node-tcp | 3,126 | 30.91 | 194.1 |
| soak | 500 | offscript | 2,308 | 26.90 | 89.6 |
| soak | 500 | node-inproc | 2,050 | 38.04 | 120.4 |
| soak | 500 | node-tcp | 1,107 | 103.79 | 146.1 |
| soak | 5000 | offscript | 2,346 | 24.67 | 94.9 |
| soak | 5000 | node-inproc | 3,670 | 35.18 | 175.7 |
| soak | 5000 | node-tcp | 2,083 | 59.74 | 210.7 |

## Test results

The [per-scope totals and standard misses](test262.json) cover every
variant at the pinned revision. All 99 standard misses reproduced when
rerun individually. Both comment timeouts became runtime failures.
Of 15 Wasm traps, 11 involved `await using` in modules or async generators
and four involved array lengths. The full run is preserved as measured.

| Test suite | Passed | Ignored |
| --- | ---: | ---: |
| Rust library and CLI binary | 1,012 | 61 |
| CLI, modules and pipeline | 94 | 1 |
| Engine | 600 | 6 |
| HTTP | 64 | 0 |
| Benchmark and native allocator | 6 | 0 |
| JavaScript regressions across two compiler modes | 2,192 | 0 |
| Packaged musl CLI running the same fixtures in its default mode | 1,096 | 0 |

The project suites above had no failures. The archive also passed
installation, upgrade and standalone app checks on Alpine 3.23 and
Ubuntu 22.04. The Test262 counts are separate from these project suites.

This small module reproduced the Test262 cast failure in the packaged CLI under
default tiering, `--link runtime` and `--link whole`. The cleanup ran
before the failure.

```js
// Save as dispose.mjs and run offscript dispose.mjs
await using handle = { [Symbol.asyncDispose]() { console.log("disposed"); } };
console.log("before disposal");
```

## Reproducing the measurements

Run these commands from the repository root. The measurement scripts use
Linux CPU affinity, GNU time and `perf stat`. Point `CLI` at the unpacked
static x86-64 Offscript executable. The test binary is built independently.
Use the benchmark scripts in this checkout with the binary under test.

```sh
scripts/agent-cargo.sh build --bin offscript --bin http-bench
scripts/agent-cargo.sh test --lib --bin offscript
OFFSCRIPT_JS_VARIANTS=default,unoptimized scripts/agent-cargo.sh test --test js_regressions
scripts/agent-cargo.sh test --test cli --test modules --test pipeline
scripts/agent-cargo.sh test --test engine_suite
scripts/agent-cargo.sh test --test http_suite
scripts/agent-cargo.sh test --test benchmark --test native_allocator
OFFSCRIPT_AGENT_TEST_OPTIMIZED=1 OFFSCRIPT_AGENT_TEST_JOBS=14 \
  scripts/agent-test262.sh --scopes core annexB proposals intl402 staging harness
python3 scripts/zoo-compare.py tools
python3 scripts/zoo-compare.py run --cli "$CLI" --cpu 2 --repetitions 3 --timeout 600 \
  --engines offscript-default-cold quickjs-ng hermes-v1 v8-jitless --output target/octane
python3 scripts/perf-gate.py --offscript "$CLI" --cpus 6 --record target/gate.json
python3 scripts/bench-engine-compare.py --offscript "$CLI" --cpu 7 --reps 3 zoo
python3 scripts/bench.py fetch
python3 scripts/bench.py run --offscript "$CLI" --engines offscript,qjs,v8-jitless,hermes,v8 \
  --references none --jobs 8 --cpus 8,9,10,11,12,13,14,15 --output target/fixed.json
python3 scripts/bench.py report target/fixed.json
python3 scripts/bench-engine-compare.py --offscript "$CLI" --cpu 2 --reps 5 startup
python3 bench/ssr/serve.py --cli "$CLI" --peers > target/ssr.jsonl
python3 scripts/bench-http-node-compare.py --offscript "$CLI" tcp
python3 scripts/bench-http-node-compare.py --offscript "$CLI" nodecompat
```

- Install the exact packages in [bench/ssr/package.json](../../ssr/package.json)
  before running SSR. With `--peers`, Node, Deno and Bun must be on `PATH`.
  The supplied CPU assignments assume cores 0–15 are separate physical
  cores. Run timing experiments separately from builds and tests.
- The [fixed-work setup](../../README.md) describes the reference binaries.
  The startup script also uses QuickJS 2026-06-04 under `target/tools/quickjs`.
  Two YouTube captures require additional local files. Their input hashes
  are in the [source inventory](../../sources.md).
- For the recorded run, Zoo ran alongside the fixed-work suite on separate
  physical cores. Split Zoo using `--benchmarks` and a separate output
  directory for each CPU. The exact groups are in [zoo.json](zoo.json).
  The single-CPU command above runs the same inputs sequentially.
  The compiler measurements ran separately on CPU 6.
  The cached comparison split its program list over CPUs 0, 1 and 7.
  Supply the program names after `zoo` to select each subset. The
  cached harness expects the pinned checkout in `target/tools/javascript-zoo`.
