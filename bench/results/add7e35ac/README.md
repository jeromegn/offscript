# Offscript benchmarks · December 31, 2026

These runs used Offscript [`add7e35ac`](https://github.com/jeromegn/offscript/commit/add7e35ac52dacc8941c2411044f0d03d75fb239)
with Wasmtime `6216c883f` in user space on a Ryzen 9 7950X running Linux
7.3.8 x86-64. This development build is newer than the v0.1.1 release. All
Offscript binaries came from that commit, built with Rust 1.100.0 and the
optimized `test262` profile. The static musl CLI included the script and
HTTP runtimes. Every suite ran once on this revision, one suite at a time,
and no launch was discarded.

| Binary | SHA-256 |
| --- | --- |
| Offscript CLI | `b9eddb3be4482bf5693b20e82994b29b7bc7cf901b1cc41f46c293a84c088a18` |
| Script runner | `2e1d3f68737d73d503e20c6cf44d6501fa300e56c170d8074b4f17c5885ef028` |
| HTTP runner | `5c628bb122cfe35ef816d17de5d74d927b8573f191f981b53aac1569ee6186b6` |
| Node runner | `b61c993fdce016efcd5d529618aee35ed7a41055dda73817cdff8a34051b8ca4` |
| HTTP load generator | `f80794feb71ef66c3516f27dd2057a35f3514edab57f461d70ad76e78768213c` |
| Tenant host | `aa088e491d8663a7bf453e39521251ae05c9ecb1160ae9da1d74bbf9836b811b` |
| Node.js 26.13.0 | `0adde40d1b7dfa57c8bc83cbc319758c3ec6ebba21363bb2fa752ea6b267ad1b` |
| Bun 1.3.13 | `b940e3fea8161fc932705f7439301170b7953d9657333959e33f252e818826e1` |
| Deno 2.9.8 | `368bca08999e02c6911b8f248167b582276b1f547db5712b6e736d7eda1dbda7` |
| Hermes | `ae13b09993b46ae44d85880cc2adebf76290adb52ee0f7fad9f0dde270a2eb08` |
| Hermes compiler | `c76eba8530f4134746c853dede6bd4fc59bb61923b3855caef2a6b60b9c5d858` |
| QuickJS-NG, fixed work | `3acbfde4efdddad1cde0f5e220f7be0d37c5c120870d4ba68ff4d53357021782` |
| QuickJS 2026-06-04 | `d0a074f1726e042d6dd3eca4125d55fd20d507185bb255f91e843beb79d146f6` |
| Javy 9.1.0 | `f6f12dc42ffcaa1c19244b1a332893d636d0d56d26e02089d94dc296b22fa719` |
| Wasmtime 52.0.0 | `778d53065883e7dbba55ca6a6e81869f6d85b8725ac2a23ecff91c5f418f385b` |

The cached, startup and fixed-work tests used the same Hermes binaries.
The tool directory is named `hermes-v0.13.0`. The executable reports
`0.12.0` and HBC bytecode version 96. The table labels identify the
compilation mode. The Zoo suite uses its own pinned Hermes V1, QuickJS-NG
and V8 builds, whose hashes are in [its recording](zoo.json). The peer
binaries match those in the [December 20](../a67390f01/) and
[December 22](../2026-12-22/) runs.

## HTTP

Each server used four workers on CPUs 12–15. Three load generators on
CPUs 6–7, 8–9 and 10–11 held 43, 43 and 42 concurrent connections.
Each sample sums their rates. The reported p99 is the highest of their
three p99s. Every timed response had status 200. The harness also
verified response bodies before and after load.

### Server-side rendering

[SSR and Hono launches](ssr.json) · [application](../../ssr/app.mjs) ·
[harness](../../ssr/serve.py). Startup is the median time from starting
the process until the first verified HTML response on three fresh launches.
Precompiled Wasm excludes the separate build step and includes native
compilation at launch. Throughput uses the last two four-second windows
of each launch, following five seconds of traffic.

| Mode | First verified response | Steady requests/s | Range (requests/s) |
| --- | ---: | ---: | ---: |
| Default tiering | 81.4 ms | 75,946 | 73,556–76,512 |
| Whole program | 4,853.7 ms | 69,175 | 68,116–70,615 |
| Precompiled Wasm | 2,988.1 ms | 75,578 | 72,439–76,341 |
| Node.js 26.13 | — | 77,482 | 74,476–78,061 |
| Bun 1.3 | — | 66,345 | 64,932–68,975 |
| Deno 2.9 | — | 98,916 | 95,507–101,293 |

The first 250 ms of traffic after default startup reached a median
of 4,679 requests/s with an empty cache and 69,882 requests/s after a
restart with the same cache. The three empty-cache launches ranged from
4,518 to 5,610 requests/s and the restarts from 59,816 to 70,776.
Restarts have their own samples and are excluded from the steady rates.
The steady ranges for default tiering, precompiled Wasm and Node.js overlap.

### Hono

Each non-restart launch of the default Offscript server and its three
peers also measured plaintext and JSON after SSR. Each route ran for
three seconds of warmup and four seconds of measurement. The order of
routes alternated by launch. The table uses medians of the three launches.

| Server | Plaintext req/s | Plaintext p99 | JSON req/s | JSON p99 |
| --- | ---: | ---: | ---: | ---: |
| Offscript | 282,093 | 0.77 ms | 201,719 | 1.01 ms |
| Node.js 26.13.0 | 195,959 | 1.49 ms | 98,588 | 2.93 ms |
| Bun 1.3.13 | 271,462 | 4.20 ms | 190,569 | 5.01 ms |
| Deno 2.9.8 | 412,225 | 0.73 ms | 198,639 | 4.05 ms |

The ranges for Offscript and Bun overlap on plaintext. Those for Offscript
and Deno overlap on JSON.

### Standalone handlers

[Standalone samples](standalone.json) · [Fetch handler](../../http/app.js).
Offscript used a [standalone executable](../../build.md#standalone-runtimes),
Node used `node:http` with cluster workers, Bun used port reuse, and Deno
used parallel workers. Each route had three fresh launches and each sample
followed two seconds of warmup with five seconds of measurement. Peak RSS
sums the high-water marks of the server and its child processes.

| Server | Plaintext req/s | Plaintext p99 | Plaintext peak RSS | JSON req/s | JSON p99 | JSON peak RSS |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Offscript | 421,091 | 0.65 ms | 30.7 MiB | 281,770 | 1.58 ms | 33.9 MiB |
| Node.js 26.13.0 | 403,287 | 0.75 ms | 396.8 MiB | 307,763 | 1.01 ms | 399.8 MiB |
| Bun 1.3.13 | 413,594 | 0.97 ms | 91.8 MiB | 340,371 | 3.19 ms | 104.6 MiB |
| Deno 2.9.8 | 430,802 | 0.66 ms | 75.7 MiB | 220,403 | 1.64 ms | 363.1 MiB |

## Executable size

[File lengths](sizes.json) of the complete files from `offscript compile`,
with symbols and compressed debug sections. The [size harness](../../ssr/README.md#executable-size)
ran each executable and verified its output and symbol table.

| Program | Bytes | Size |
| --- | ---: | ---: |
| TypeScript greeting | 6,410,222 | 6.1 MiB |
| Plaintext and JSON server | 25,982,622 | 24.8 MiB |
| Hono and Preact catalog | 29,912,815 | 28.5 MiB |
| CLI with Node.js APIs | 30,214,828 | 28.8 MiB |

The HTTP runner in this build includes the Web Crypto host, which adds
5.3 MB to every server. Programs link Web Crypto when the compiler cannot
rule out that they reach `crypto`, as with the catalog.

## Tenant memory

[Raw samples](tenants.json) include the SHA-256 of each bundled script,
thread counts and Linux memory readings in KiB. We sampled the same
process at one and 100 warmed tenants, waiting 200 ms after the last
tenant verified its output at each size. Values are medians over three
processes in MiB. The [method](../../../docs/benchmarks.md#memory-for-100-sandboxes)
describes the two workloads and isolation mechanisms.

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

## TypeScript type hints

[Samples](type-hints.json) · [loop and runner](../../type-hints/). Nine
rounds in rotating order pinned to CPU 6. Each value is the median time
for 30,000 calls after 500 warmup calls.

| Case | Median | Range |
| --- | ---: | ---: |
| Type hints on | 243 ms | 241–253 ms |
| Type hints off | 292 ms | 288–295 ms |
| JavaScript | 293 ms | 289–300 ms |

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
| Richards | 5,638 | 1,284 | 2,694 | 2,881 |
| DeltaBlue | 4,675 | 1,234 | 2,754 | 2,939 |
| Crypto | 8,040 | 1,290 | 3,024 | 2,076 |
| RayTrace | 10,772 | 2,604 | 8,197 | 7,739 |
| EarleyBoyer | 14,505 | 2,906 | 9,930 | 11,389 |
| RegExp | 3,500 | 427 | 987 | 4,686 |
| Splay | 14,862 | 3,634 | 4,437 | 7,934 |
| SplayLatency | 8,906 | 10,355 | 11,858 | 6,641 |
| NavierStokes | 12,968 | 2,004 | 5,016 | 3,317 |
| PdfJS | 5,678 | 5,808 | 15,097 | 15,172 |
| Mandreel | 1,557 | 1,044 | 2,451 | 1,570 |
| MandreelLatency | 6,857 | 6,318 | 16,081 | 3,073 |
| Gameboy | 6,681 | 8,514 | 15,434 | 12,687 |
| CodeLoad | 22,902 | 22,962 | 11,056 | 71,840 |
| Box2D | 2,894 | 5,518 | 12,859 | 8,382 |
| zlib | 4,560 | 2,444 | 2,519 | 3,230 |
| Typescript | 13,141 | 15,344 | 35,636 | 35,796 |
| Relative to QuickJS-NG | 2.14× | 1.00× | 1.93× | 1.98× |

Two programs had a score on one engine whose range exceeded 10% of its
median: Gameboy on Offscript (13.1%) and zlib on V8 jitless (11.8%). We
[repeated both](zoo-repeats.json) three times on every engine, each on its
original CPU. Offscript’s Gameboy median rose 8.8% to 7,272 and its zlib
median rose 2.7% to 4,682. V8 jitless rose 1.6% on zlib. Substituting the
repeat medians would give Offscript 2.15× QuickJS-NG. The table and
landing page keep the first three samples for all scores.

### Cached Octane comparison

The [cached run](cached.json) primes the Offscript script cache before
measurement and includes Node’s JIT. The baseline is QuickJS 2026-06-04.
Hermes uses precompiled bytecode. The last row averages 13 throughput
scores. SplayLatency is listed separately and excluded from this average.
QuickJS and Hermes differ from the Zoo reference builds, so this comparison
cannot isolate the effect of caching.

| Score | Offscript | QuickJS | Hermes bytecode | Node jitless | Node JIT |
| --- | ---: | ---: | ---: | ---: | ---: |
| Richards | 5,726 | 1,459 | 2,132 | 2,684 | 67,441 |
| DeltaBlue | 4,675 | 1,351 | 1,865 | 2,688 | 142,213 |
| Crypto | 8,714 | 1,568 | 2,330 | 1,953 | 68,648 |
| RayTrace | 10,867 | 2,939 | 3,427 | 6,981 | 172,121 |
| EarleyBoyer | 17,185 | 3,552 | 6,462 | 11,023 | 126,701 |
| RegExp | 2,869 | 597 | 956 | 4,055 | 16,242 |
| Splay | 14,664 | 5,324 | 4,702 | 5,756 | 29,638 |
| SplayLatency | 9,034 | 12,270 | 12,493 | 5,581 | 21,925 |
| NavierStokes | 12,872 | 3,133 | 3,020 | 3,008 | 57,282 |
| PdfJS | 16,695 | 6,437 | 7,591 | 13,669 | 71,815 |
| Gameboy | 17,831 | 11,530 | 11,064 | 12,471 | 125,557 |
| Box2D | 7,501 | 6,070 | 9,117 | 7,576 | 151,966 |
| zlib | 4,655 | 2,900 | 2,296 | 3,102 | 154,828 |
| Typescript | 36,049 | 19,640 | 26,787 | 33,291 | 78,562 |
| Relative to QuickJS | 2.91× | 1.00× | 1.24× | 1.73× | 23.83× |

## Fixed-work suite

[Full scoreboard](fixed.json) · milliseconds per iteration · lower is better.
The script assembles one checked input per workload. Offscript uses
`compile --link runtime` followed by execution of the cached Wasm unit.
The reference engines are the Wasm-configured QuickJS-NG build,
Node 26.13.0 with `--jitless`, Hermes with precompiled bytecode
and Deno 2.9.8 with its JIT. These differ from the Zoo reference binaries.

Each workload ran interleaved on one CPU. The harness used its normal
iteration counts, five samples and a three-sample cap for expensive
compilations. It records startup, compilation, process RSS, instructions
and execution time separately. The last row shows relative throughput,
the geometric mean of QuickJS-NG time divided by engine time on the
39 common verified workloads. Rows marked † are excluded.
The empty driver measures overhead. Hermes could not compile 12 of the 52 selected workloads.
A dash means no valid timing.

| Workload | Offscript | QuickJS-NG | Node jitless | Hermes bytecode | Deno JIT |
| --- | ---: | ---: | ---: | ---: | ---: |
| app-async † | 4.1409 | 23.9950 | 5.0352 | — | 2.9813 |
| app-classes † | 6.9849 | 18.9514 | 9.0012 | — | 3.1111 |
| app-eventloop | 9.0019 | 67.8579 | 16.2519 | 24.1000 | 5.6739 |
| app-functional | 9.2141 | 43.8954 | 15.0833 | 28.7500 | 6.9898 |
| app-generators † | 41.2974 | 41.3574 | 25.1114 | — | 8.2382 |
| app-json | 29.4392 | 79.1969 | 46.8779 | 51.7500 | 42.1228 |
| app-mapset † | 15.1628 | 83.0013 | 17.9549 | — | 15.7631 |
| app-number | 27.9597 | 95.6626 | 36.2776 | 48.2222 | 9.0161 |
| app-objects | 9.1406 | 28.3461 | 11.3146 | 18.7667 | 9.4870 |
| app-proxy | 13.8768 | 50.4542 | 17.4651 | 62.6667 | 11.2331 |
| app-templating | 8.9443 | 30.8253 | 13.5233 | 26.5000 | 8.5395 |
| app-text | 21.5956 | 91.4385 | 40.1015 | 54.2500 | 15.8659 |
| app-typedarray | 28.7029 | 130.2370 | 46.8789 | 51.2500 | 6.6882 |
| app-vdom | 13.3687 | 85.3620 | 25.8334 | 48.6000 | 10.1137 |
| floor-empty † | 0.0010 | 0.0004 | 0.0035 | 0.0000 | 0.0033 |
| micro-array-callbacks | 0.6810 | 2.6247 | 0.9549 | 4.1600 | 0.6892 |
| micro-array-push | 0.3073 | 1.3950 | 0.5450 | 2.0600 | 0.1133 |
| micro-array-queue | 0.2893 | 3.7681 | 0.1070 | 12.3467 | 0.0874 |
| micro-arrays | 0.8652 | 4.8272 | 1.6255 | 4.7150 | 0.4315 |
| micro-calls † | 0.6138 | 4.6028 | 1.7307 | — | 0.0777 |
| micro-global-vars | 0.5525 | 2.4465 | 0.9689 | 1.4133 | 0.0453 |
| micro-int-math | 2.2573 | 5.0221 | 1.4046 | 2.9533 | 0.0792 |
| micro-json-parse | 1.7568 | 5.3711 | 1.7443 | 4.1500 | 1.6916 |
| micro-json-stringify | 1.8403 | 7.6093 | 1.3277 | 5.3667 | 1.1433 |
| micro-props | 1.0059 | 4.1993 | 1.6718 | 2.5200 | 0.1772 |
| micro-strings | 0.9389 | 4.6813 | 1.5351 | 2.7733 | 0.4164 |
| octane-box2d | 54.0257 | 137.1037 | 80.8707 | 66.3000 | 18.0654 |
| octane-code-load | 14.5604 | 8.1002 | 3.2734 | 14.3050 | 6.2785 |
| octane-earley-boyer | 23.7414 | 111.7122 | 32.3171 | 62.8333 | 10.4277 |
| octane-gbemu | 161.3415 | 482.2069 | 228.1004 | 253.0000 | 74.2322 |
| octane-mandreel | 575.6010 | 3,139.5731 | 981.4040 | 902.0000 | 86.5563 |
| octane-pdfjs | 49.0443 | 239.4992 | 78.8300 | 137.5000 | 37.1096 |
| octane-regexp | 27.1760 | 166.9540 | 24.1221 | 102.5000 | 7.7764 |
| octane-typescript | 593.8640 | 1,753.4523 | 879.7939 | 1,070.0000 | 559.2628 |
| octane-zlib | 6,468.8290 | 17,226.5277 | 5,276.0735 | 7,295.0000 | 330.0872 |
| tooling-acorn | 84.5115 | 391.0561 | 150.1042 | 206.7500 | 77.6780 |
| tooling-babel-parser † | 122.8807 | 470.1088 | 188.4648 | — | 97.6340 |
| tooling-csso † | 193.4410 | 609.0194 | 256.1075 | — | 168.6230 |
| tooling-esprima | 132.4580 | 535.5496 | 220.1555 | 266.3333 | 107.4122 |
| tooling-marked † | 28.0825 | 1,220.7210 | 41.9451 | — | 35.4361 |
| tooling-postcss † | 47.7439 | 167.9825 | 73.0192 | — | 43.7827 |
| tooling-prettier † | 142.9553 | 545.3048 | 223.2589 | — | 142.2699 |
| tooling-source-map | 102.1887 | 478.4705 | 171.2385 | 248.6667 | 62.2783 |
| tooling-terser † | 123.6330 | 431.9689 | 192.7035 | — | 143.0499 |
| tooling-typescript-transpile † | 39.3461 | 170.7244 | 89.8490 | — | 46.7998 |
| tooling-uglify | 308.3060 | 757.9800 | 347.3788 | 427.0000 | 317.5820 |
| zoo-crypto | 19.5445 | 206.9465 | 66.9972 | 53.6667 | 5.0107 |
| zoo-deltablue | 1.4462 | 6.3693 | 2.5234 | 3.5550 | 0.2425 |
| zoo-navier-stokes | 12.8703 | 86.2489 | 55.5881 | 56.0667 | 4.5816 |
| zoo-raytrace | 7.4695 | 34.4737 | 11.4993 | 22.9000 | 1.9511 |
| zoo-richards | 0.7247 | 3.5984 | 1.3740 | 1.7433 | 0.0893 |
| zoo-splay | 0.7791 | 2.0083 | 1.5474 | 1.6483 | 0.4393 |
| Relative to QuickJS-NG | 4.06× | 1.00× | 2.90× | 1.54× | 9.83× |

## CLI startup

[Startup samples](startup.json) · a one-line script that prints `ok`,
20 fresh processes per row pinned to CPU 0. The runtime cache is primed
for both Offscript rows. Hermes starts with precompiled bytecode.
QuickJS here is the June 2026 release.

| Program | Median wall time | Peak RSS |
| --- | ---: | ---: |
| Offscript, fresh script cache | 28.85 ms | 40.6 MiB |
| Offscript | 9.54 ms | 33.4 MiB |
| QuickJS | 2.20 ms | 3.1 MiB |
| Hermes | 2.62 ms | 3.9 MiB |
| Node.js jitless | 22.18 ms | 42.5 MiB |
| Node.js | 19.62 ms | 45.3 MiB |

## JavaScript engines in WebAssembly

[Samples from both passes](wasm-engines.json) · [runner](../../wasm-engines/).
Offscript used its bundled Wasmtime fork. Javy 9.1.0 and the StarlingMonkey
components from ComponentizeJS 0.25.1 ran precompiled on Wasmtime 52.0.0.
Node.js 24.22.3 built the components. The passes assigned CPUs in the order
`6 9 11 14`, then `9 11 14 6`. Each configuration has ten launches per
workload and 80 startup samples.

| Configuration | Throughput relative to Javy | Startup | Peak RSS |
| --- | ---: | ---: | ---: |
| Offscript precompiled | 5.69× | 4.24 ms | 48.8 MiB |
| Offscript default tiering | 4.90× | 8.87 ms | 53.5 MiB |
| StarlingMonkey with NightMonkey | 1.89× | 5.89 ms | 60.7 MiB |
| Javy | 1.00× | 4.21 ms | 23.5 MiB |
| StarlingMonkey default | 0.76× | 5.51 ms | 55.3 MiB |

Throughput is the geometric mean of per-workload speed ratios over the
13 workloads where all results matched. Javy returned a different BigInt
for `app-number`. The next table shows milliseconds per iteration.

| Workload | Offscript precompiled | Offscript tiered | Javy | StarlingMonkey | NightMonkey |
| --- | ---: | ---: | ---: | ---: | ---: |
| app-async | 3.75 | 13.48 | 39.33 | 65.01 | 52.60 |
| app-classes | 6.36 | 6.86 | 22.33 | 41.47 | 14.23 |
| app-eventloop | 8.30 | 12.55 | 92.42 | 76.44 | 11.59 |
| app-functional | 10.40 | 11.09 | 60.08 | 157.39 | 110.94 |
| app-generators | 36.08 | 40.19 | 61.42 | 204.72 | 152.53 |
| app-json | 25.95 | 26.56 | 116.92 | 90.88 | 61.44 |
| app-mapset | 14.09 | 14.14 | 135.58 | 211.54 | 168.92 |
| app-objects | 10.30 | 9.05 | 37.75 | 43.34 | 16.08 |
| app-proxy | 13.90 | 13.38 | 68.58 | 60.12 | 39.19 |
| app-templating | 8.62 | 8.95 | 53.00 | 67.14 | 27.18 |
| app-text | 20.00 | 20.54 | 145.83 | 125.08 | 35.76 |
| app-typedarray | 27.13 | 27.40 | 123.67 | 152.77 | 19.24 |
| app-vdom | 12.01 | 12.99 | 121.75 | 127.64 | 20.86 |

Across the 14 workloads shared with NightMonkey, precompiled Offscript
averaged 2.71× its throughput and default tiering 2.36×. Precompiled
Offscript was faster on 12 of them and default tiering on 11.

Each pass compiled its own executables. Their peak RSS was nearly constant
within a pass and differed between the two builds of a workload, by up to
34 MiB for `app-eventloop`. The precompiled summary is 42.5 MiB for either pass
alone and 48.8 MiB with the samples pooled.

## Reproducing the measurements

To recompute the summaries from this directory’s samples, run
`python3 bench/report.py` from the repository root. For new samples, use
the [build instructions](../../build.md) and the matching runner.

- [SSR, standalone HTTP, Hono and executable size](../../ssr/README.md)
- [Memory for 100 sandboxes](../../tenants/README.md)
- [TypeScript type hints](../../type-hints/README.md)
- [Zoo, fixed work, cached Octane and CLI startup](../../javascript.md)
- [JavaScript engines in WebAssembly](../../wasm-engines/README.md)

The Linux build used the optimized `test262` profile with
`http,embed-precompiled-runtimes`, precompiled for the baseline CPU.
HTTP and memory used a local module cache. The JavaScript recipes run
each suite sequentially. We split the
programs using `--benchmarks` and one output directory per CPU for
[Zoo](zoo.json), and positional names after `zoo` for the
[cached comparison](cached.json). Both files record CPU assignments.
They used cores 2–5 and 0, 1 and 7 respectively. Fixed work ran eight jobs
on cores 8–15. Concurrent benchmarks used separate physical cores. On this
machine, the SMT siblings of CPUs 0–15 are CPUs 16–31.
