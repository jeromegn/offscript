# Offscript benchmarks · December 20, 2026

These runs used Offscript `a67390f01` with Wasmtime `abf85de3e` in user
space on a Ryzen 9 7950X running Linux x86-64. The static musl CLI included
the script and HTTP runtimes. The embedding host used the same revision
and target. The HTTP peers were Node.js 26.13.0, Bun 1.3.13 and Deno 2.9.8.

| Binary | SHA-256 |
| --- | --- |
| Offscript CLI | `1e98dc34e2379012d0d0359d72293fc5fe92e901baa231f5e6ac5f8e6e70b533` |
| HTTP load generator | `f231a7857694d4064e4fe946ec1a3d29f48cca671756f38c1238a232e6c8ff4e` |
| Hermes | `ae13b09993b46ae44d85880cc2adebf76290adb52ee0f7fad9f0dde270a2eb08` |
| Hermes compiler | `c76eba8530f4134746c853dede6bd4fc59bb61923b3855caef2a6b60b9c5d858` |
| Tenant host | `0f028e9ba3e4a9131c5ec6f5ac835f6ea7049d913550840fc4da58cedfa27cfd` |

The cached, startup and fixed-work tests used the same Hermes binaries.
The tool directory is named `hermes-v0.13.0`. The executable reports
`0.12.0` and HBC bytecode version 96. The table labels identify the
compilation mode. The Zoo suite uses its own pinned Hermes V1 build.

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
| Default tiering | 85.7 ms | 50,398 | 50,139–50,920 |
| Whole program | 4,767.1 ms | 54,638 | 53,404–55,107 |
| Precompiled Wasm | 3,220.4 ms | 63,507 | 62,122–63,932 |
| Node.js 26.13 | — | 75,981 | 75,637–76,365 |
| Bun 1.3 | — | 67,777 | 67,158–68,416 |
| Deno 2.9 | — | 98,245 | 95,180–100,698 |

The first 250 ms of traffic after default startup reached a median
of 4,428 requests/s with an empty cache and
47,135 requests/s after a restart with the
same cache. Restarts have their own samples and are excluded from the
steady rates. Two launches were interrupted before producing a complete sample. We
repeated the affected Deno and Node launches. All reported launches
completed every required response check.

### Hono

Each non-restart launch of the default Offscript server and its three
peers also measured plaintext and JSON after SSR. Each route ran for
three seconds of warmup and four seconds of measurement. The order of
routes alternated by launch. The table uses medians of the three launches.

| Server | Plaintext req/s | Plaintext p99 | JSON req/s | JSON p99 |
| --- | ---: | ---: | ---: | ---: |
| Offscript | 234,349 | 0.86 ms | 142,600 | 1.52 ms |
| Node.js 26.13.0 | 190,772 | 1.50 ms | 97,008 | 2.85 ms |
| Bun 1.3.13 | 275,787 | 3.79 ms | 189,261 | 4.97 ms |
| Deno 2.9.8 | 406,928 | 0.65 ms | 201,856 | 4.03 ms |

### Standalone handlers

[Standalone samples](standalone.json) · [Fetch handler](../../../examples/http/app.js).
Offscript used a standalone executable, Node used `node:http` with cluster
workers, Bun used port reuse, and Deno used parallel workers. Each route
had three fresh launches and each sample followed two seconds of warmup
with five seconds of measurement. Peak RSS sums the high-water marks of
the server and its child processes.

| Server | Plaintext req/s | Plaintext p99 | Plaintext peak RSS | JSON req/s | JSON p99 | JSON peak RSS |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Offscript | 369,152 | 1.29 ms | 43.0 MiB | 235,423 | 0.87 ms | 43.1 MiB |
| Node.js 26.13.0 | 396,395 | 0.72 ms | 402.2 MiB | 306,692 | 0.95 ms | 412.9 MiB |
| Bun 1.3.13 | 406,279 | 1.09 ms | 91.0 MiB | 340,035 | 3.05 ms | 101.2 MiB |
| Deno 2.9.8 | 428,491 | 0.65 ms | 77.3 MiB | 218,281 | 1.81 ms | 363.8 MiB |

## Tenant memory

[Raw samples](tenants.json) include the SHA-256 of each bundled script,
thread counts and Linux memory readings in KiB. We sampled the same
process at one and 100 warmed tenants, waiting 200 ms after the last
tenant verified its output at each size. Values are medians over three
processes in MiB. The [method](../../../docs/benchmarks.md#memory-for-100-tenants)
describes the two workloads and isolation mechanisms.

| App | Runtime | RSS at 1 | RSS at 100 | Anonymous RSS at 100 | MiB per additional tenant |
| --- | ---: | ---: | ---: | ---: | ---: |
| Webhook | Offscript | 27.3 | 220.3 | 163.8 | 1.95 |
| Webhook | Node.js 26.13.0 | 57.1 | 848.4 | 610.5 | 7.99 |
| Webhook | Bun 1.3.13 | 53.3 | 349.4 | 317.0 | 2.99 |
| Webhook | Deno 2.9.8 | 46.2 | 772.5 | 566.4 | 7.34 |
| Catalog | Offscript | 34.2 | 312.5 | 251.7 | 2.81 |
| Catalog | Node.js 26.13.0 | 74.0 | 1,705.4 | 1,456.0 | 16.48 |
| Catalog | Bun 1.3.13 | 67.6 | 635.7 | 601.5 | 5.74 |
| Catalog | Deno 2.9.8 | 53.7 | 1,242.1 | 1,008.8 | 12.00 |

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
| Richards | 3,453 | 1,238 | 2,496 | 2,772 |
| DeltaBlue | 3,270 | 1,175 | 2,642 | 2,771 |
| Crypto | 5,541 | 1,244 | 2,959 | 1,934 |
| RayTrace | 7,488 | 2,511 | 7,944 | 7,356 |
| EarleyBoyer | 9,933 | 2,720 | 9,329 | 10,990 |
| RegExp | 2,381 | 413 | 938 | 4,450 |
| Splay | 11,507 | 3,362 | 4,152 | 6,943 |
| SplayLatency | 7,976 | 9,895 | 11,409 | 5,980 |
| NavierStokes | 10,128 | 1,836 | 4,868 | 2,936 |
| PdfJS | 5,399 | 5,584 | 14,167 | 14,547 |
| Mandreel | 1,137 | 1,000 | 2,375 | 1,467 |
| MandreelLatency | 3,765 | 6,094 | 15,339 | 2,706 |
| Gameboy | 5,673 | 8,289 | 14,632 | 12,092 |
| CodeLoad | 20,223 | 20,630 | 10,419 | 68,352 |
| Box2D | 1,863 | 5,229 | 12,120 | 8,109 |
| zlib | 3,990 | 2,352 | 2,493 | 3,234 |
| Typescript | 10,617 | 14,242 | 31,773 | 34,914 |
| Relative to QuickJS-NG | 1.68× | 1.00× | 1.93× | 1.96× |

Seven programs had a score on at least one engine whose range exceeded
10% of its median. We [repeated these programs](zoo-repeats.json)
three times on every engine, each on its original CPU. Offscript’s
EarleyBoyer median rose 9.7% and Gameboy fell 24.1%. Substituting all
seven sets of repeat medians would give Offscript 1.64× QuickJS-NG.
The table and landing page keep the first three samples for all scores.

### Cached Octane comparison

The [cached run](cached.json) primes the Offscript script cache before
measurement and includes Node’s JIT. The baseline is QuickJS 2026-06-04.
Hermes uses precompiled bytecode. The last row averages 13 throughput
scores. SplayLatency is listed separately and excluded from this average.
QuickJS and Hermes differ from the Zoo reference builds, so this comparison
cannot isolate the effect of caching.

| Score | Offscript | QuickJS | Hermes bytecode | Node jitless | Node JIT |
| --- | ---: | ---: | ---: | ---: | ---: |
| Richards | 3,608 | 1,340 | 2,026 | 2,651 | 81,996 |
| DeltaBlue | 3,329 | 1,274 | 1,744 | 2,587 | 142,379 |
| Crypto | 5,780 | 1,456 | 2,224 | 1,777 | 64,940 |
| RayTrace | 8,140 | 2,700 | 3,294 | 6,640 | 169,975 |
| EarleyBoyer | 11,893 | 3,381 | 6,084 | 10,428 | 113,259 |
| RegExp | 2,557 | 560 | 902 | 3,796 | 15,274 |
| Splay | 11,205 | 4,784 | 3,162 | 5,460 | 27,937 |
| SplayLatency | 8,025 | 9,186 | 9,602 | 5,406 | 20,504 |
| NavierStokes | 10,245 | 2,997 | 2,762 | 2,811 | 60,250 |
| PdfJS | 11,462 | 6,195 | 6,705 | 13,123 | 67,232 |
| Gameboy | 12,126 | 10,411 | 10,721 | 11,842 | 114,072 |
| Box2D | 5,116 | 6,093 | 8,813 | 7,313 | 148,167 |
| zlib | 3,996 | 2,968 | 2,229 | 3,017 | 152,510 |
| Typescript | 27,629 | 19,319 | 26,437 | 33,101 | 78,756 |
| Relative to QuickJS | 2.25× | 1.00× | 1.20× | 1.74× | 24.66× |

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
| app-async † | 6.8521 | 24.8449 | 5.2267 | — | 3.0487 |
| app-classes † | 9.1237 | 19.4152 | 9.3621 | — | 3.1204 |
| app-eventloop | 11.5069 | 70.1591 | 16.9520 | 24.8500 | 5.8465 |
| app-functional | 12.9756 | 45.7294 | 15.5816 | 29.1250 | 7.1692 |
| app-generators † | 54.3094 | 42.4864 | 26.1260 | — | 8.7258 |
| app-json | 36.8964 | 84.0421 | 50.1725 | 53.9000 | 45.2673 |
| app-mapset † | 19.7286 | 89.1858 | 18.7733 | — | 16.1055 |
| app-number | 32.6808 | 99.3197 | 36.3362 | 49.5000 | 9.5549 |
| app-objects | 11.4592 | 31.0265 | 12.2091 | 19.6333 | 9.1734 |
| app-proxy | 22.7322 | 52.2594 | 18.3845 | 69.0000 | 11.9704 |
| app-templating | 12.2318 | 32.5100 | 14.1922 | 28.2000 | 8.9167 |
| app-text | 28.0467 | 94.6192 | 41.9050 | 56.4167 | 16.7085 |
| app-typedarray | 38.8482 | 136.2296 | 49.0901 | 54.1667 | 6.4857 |
| app-vdom | 20.1042 | 91.0624 | 27.1052 | 57.6000 | 11.1833 |
| floor-empty † | 0.0010 | 0.0005 | 0.0035 | 0.0000 | 0.0034 |
| micro-array-callbacks | 0.9090 | 2.6921 | 0.9876 | 4.2900 | 0.7302 |
| micro-array-push | 0.3808 | 1.4417 | 0.5688 | 2.1100 | 0.1194 |
| micro-array-queue | 0.3229 | 3.9233 | 0.1112 | 12.8933 | 0.0902 |
| micro-arrays | 1.3484 | 5.0352 | 1.6968 | 4.9550 | 0.4452 |
| micro-calls † | 0.8600 | 4.7983 | 1.8472 | — | 0.0718 |
| micro-global-vars | 0.6390 | 2.5381 | 1.0255 | 1.5667 | 0.0460 |
| micro-int-math | 2.5501 | 5.2329 | 1.4468 | 3.2067 | 0.0898 |
| micro-json-parse | 2.1526 | 5.8255 | 1.8521 | 4.4500 | 1.7576 |
| micro-json-stringify | 2.4856 | 7.9149 | 1.3939 | 5.6667 | 1.4813 |
| micro-props | 1.0973 | 4.7253 | 2.0539 | 2.9550 | 0.2781 |
| micro-strings | 1.2503 | 4.8565 | 1.6236 | 2.8867 | 0.4355 |
| octane-box2d | 65.5001 | 144.6151 | 82.4869 | 68.3000 | 18.0742 |
| octane-code-load | 15.8192 | 8.4672 | 3.5125 | 14.6800 | 6.5794 |
| octane-earley-boyer | 30.6738 | 116.2446 | 33.1352 | 63.9167 | 10.3818 |
| octane-gbemu | 202.5722 | 506.7592 | 237.4562 | 276.5000 | 77.2016 |
| octane-mandreel | 721.3090 | 3,176.6269 | 1,028.1039 | 916.0000 | 82.6266 |
| octane-pdfjs | 72.8720 | 248.1626 | 81.1633 | 142.0000 | 43.6331 |
| octane-regexp | 36.6759 | 172.4648 | 25.0060 | 104.7500 | 7.8596 |
| octane-typescript | 789.8300 | 1,893.7256 | 922.1200 | 1,134.0000 | 596.0394 |
| octane-zlib | 8,903.7380 | 17,292.6854 | 5,467.1060 | 7,278.0000 | 333.4833 |
| tooling-acorn | 115.5867 | 421.2358 | 156.4265 | 213.7500 | 80.2210 |
| tooling-babel-parser † | 150.3650 | 489.1794 | 195.9155 | — | 103.7702 |
| tooling-csso † | 255.5925 | 646.3240 | 266.7855 | — | 184.0497 |
| tooling-esprima | 167.8037 | 585.2586 | 232.9420 | 278.3333 | 115.3990 |
| tooling-marked † | 33.1310 | 1,301.9762 | 42.9056 | — | 36.4719 |
| tooling-postcss † | 63.2701 | 173.9612 | 75.9543 | — | 48.2516 |
| tooling-prettier † | 222.3577 | 561.0334 | 230.7878 | — | 147.8172 |
| tooling-source-map | 133.6173 | 495.2323 | 179.2988 | 255.6667 | 64.7867 |
| tooling-terser † | 156.1317 | 457.3869 | 192.0985 | — | 151.0828 |
| tooling-typescript-transpile † | 50.0174 | 172.4398 | 89.9302 | — | 48.0899 |
| tooling-uglify | 394.8020 | 791.6330 | 378.8201 | 443.0000 | 330.9204 |
| zoo-crypto | 26.0553 | 211.9646 | 70.3768 | 54.8333 | 5.0743 |
| zoo-deltablue | 1.9944 | 6.6321 | 2.5931 | 3.6500 | 0.2426 |
| zoo-navier-stokes | 17.6727 | 88.1021 | 55.2756 | 56.2000 | 4.9036 |
| zoo-raytrace | 9.9011 | 35.7480 | 11.6529 | 23.6667 | 1.9034 |
| zoo-richards | 0.9793 | 3.6791 | 1.3858 | 1.7733 | 0.1042 |
| zoo-splay | 0.8991 | 2.0762 | 1.6188 | 1.7600 | 0.3731 |
| Relative to QuickJS-NG | 3.27× | 1.00× | 2.90× | 1.54× | 9.77× |

## CLI startup

[Startup samples](startup.json) · a one-line script that prints `ok`,
20 fresh processes per row pinned to CPU 0. The runtime cache is primed
for both Offscript rows. Hermes starts with precompiled bytecode.
QuickJS here is the June 2026 release.

| Program | Median wall time | Peak RSS |
| --- | ---: | ---: |
| Offscript, fresh script cache | 36.28 ms | 39.2 MiB |
| Offscript | 9.81 ms | 32.9 MiB |
| QuickJS | 2.51 ms | 3.0 MiB |
| Hermes | 2.80 ms | 3.9 MiB |
| Node.js jitless | 24.60 ms | 43.2 MiB |
| Node.js | 21.76 ms | 45.6 MiB |

## Reproducing the measurements

Run these commands in Bash from the repository root. Set `CLI` to the
static x86-64 CLI built from the revision above. The Linux build used the
optimized `test262` profile with `http,embed-precompiled-runtimes`,
precompiled for the baseline CPU. Supply the pinned Node, Bun and Deno
versions on `PATH`, install [the app dependencies](../../ssr/package.json),
and follow the [fixed-work setup](../../README.md) for reference binaries.
The HTTP and memory runs used a local module cache. The JavaScript
measurements also require GNU time and `perf stat`.

```sh
scripts/agent-cargo.sh build --bin http-bench
scripts/agent-cargo.sh build --target x86_64-unknown-linux-musl --features http --example tenant_memory
python3 bench/ssr/serve.py --cli "$CLI" --peers --routes > target/ssr.jsonl
python3 bench/ssr/serve.py --cli "$CLI" --peers --standalone > target/standalone.jsonl
taskset -c 6 python3 bench/tenants/run.py target/x86_64-unknown-linux-musl/test262/examples/tenant_memory > target/tenants.jsonl
python3 scripts/zoo-compare.py tools
python3 scripts/zoo-compare.py run --cli "$CLI" --cpu 2 --repetitions 3 --timeout 600 \
  --engines offscript-default-cold quickjs-ng hermes-v1 v8-jitless --output target/octane
python3 scripts/bench-engine-compare.py --offscript "$CLI" --cpu 7 --reps 3 zoo
mapfile -t cases < <(python3 -c 'import json; print(*json.load(open("bench/results/a67390f01/fixed.json"))["workloads"], sep="\n")')
[[ ${#cases[@]} == 52 ]] || exit 1
python3 scripts/bench.py fetch "${cases[@]}"
python3 scripts/bench.py run "${cases[@]}" --offscript "$CLI" --engines offscript,qjs,v8-jitless,hermes,v8 \
  --references none --jobs 8 --cpus 8,9,10,11,12,13,14,15 --output target/fixed.json
python3 scripts/bench-engine-compare.py --offscript "$CLI" --cpu 0 --reps 5 startup
```

The Zoo commands above run each suite sequentially. We split the
programs using `--benchmarks` and one output directory per CPU for
[Zoo](zoo.json), and positional names after `zoo` for the
[cached comparison](cached.json). Both files record CPU assignments.
They used cores 2–5 and 0, 1 and 7 respectively. Concurrent benchmarks
used separate physical cores. On this machine, the SMT siblings of
CPUs 0–15 are CPUs 16–31.
