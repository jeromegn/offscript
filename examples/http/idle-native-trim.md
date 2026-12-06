# Idle native allocator trimming

This describes the system-allocator build and its historical measurements.
Linux builds now default to jemalloc with background decay. Use
`--no-default-features --features http-quickjs` to reproduce glibc trimming;
jemalloc builds reject this glibc-only policy.

Both HTTP CLIs accept `--native-heap-idle-ms 1000`. The default remains `0`
(disabled). This opt-in Linux/glibc policy supplements the existing Wasm idle GC.
It applies to either engine in the shared Rust HTTP host; it requires no changes
to application JavaScript or TypeScript.

The maintenance task observes existing request/dispatch counters, with no new
per-request clocks, allocations or atomic writes. It waits for request permits,
streams, fetches, I/O tasks and timers to drain. A bounded FIFO barrier checks
each worker and waits for its idle GC, if enabled. One blocking task then calls
`malloc_trim(0)` for the process. It runs once per idle period, not once per
worker or polling tick. New application activity rearms it. Pending background
timers conservatively prevent trimming. Diagnostics do not count as application
activity.

The operation does not free live application data or shrink logical Wasm heap
capacity. It asks glibc to release physical pages from free native allocations.
It cannot release pages still occupied by pooled connection buffers or other
live native allocations. It may leave the virtual mappings in place.

No admission barrier rejects or delays incoming requests for trimming. Requests
can arrive just after the final idle check and contend with the allocator;
future allocations may fault returned pages back in. The call is process-wide,
so an embedding application with other active Rust threads must also consider
their latency requirements. Concurrent trims from multiple Server instances are
serialized, but each server observes only its own activity. A custom allocator
may not use glibc for its allocations.

The metrics endpoint adds `native_idle_trims`, `native_idle_trim_released`,
`native_idle_trim_nanoseconds` and `native_idle_trim_max_nanoseconds`.
`native_idle_trim_released` counts calls for which glibc reported releasing
pages; it is **not a byte count**. All four remain zero with trimming disabled.

## Validation and benchmark protocol

Thirty HTTP heap, timer and async regression tests pass. The new checks cover
both guest engines, two workers, live state across bursts, active async requests,
background timers, once-per-server reclamation, diagnostics that do not postpone
idle, and the disabled default. Tests assert lifecycle/call counts, not an exact
RSS decrease that would depend on allocator placement.

A separate unified-CLI smoke check exercised the flag, observed an automatic
trim, and preserved a counter across it. That check compiled in the serving
process: its first trim took 35.8 ms, much longer than the isolated-compiler
benchmark's calls. Trim cost depends on the whole native heap; the benchmark's
sub-millisecond/millisecond timings are not a universal bound.

`scripts/bench-http-idle.py` uses one uninstrumented release binary with the flag
off/on for each engine. Wasm has two workers with initial 2 MiB GC heaps each;
QuickJS also has two workers and uses native JSON. Each trial starts a fresh
server, and Wasm source compilation occurs in a child that exits before serving.
The allocator profiler and memory-details endpoint are disabled.

The matrix rotates four configurations through three rounds of eight cases:
products/stats at 32 clients, and JSON POST, a gateway with 5 ms upstream delay,
and a 1 MiB streaming proxy at 32/128 clients. Each has a 0.5 s warmup, 5 s oha
load and 2.25 s idle pause. Response status/size is checked throughout load;
complete bodies are checked before and after. Linux `smaps_rollup` supplies
process RSS, separately from the compiler's peak. This is a shared development
host with closed-loop load, not a deployment capacity claim.

The 32-client JSON and 128-client gateway/proxy cases also run three 2 s bursts
per process, separated by 2.25 s idle pauses. A separate Rust client retains one
HTTP/1.1 connection per slot. `/proc` socket inode checks verify that every
connection survives idle. Every burst response is fully byte-validated. A single
request measures wake-up latency before the concurrent burst; the first wave of
concurrent requests is recorded separately. This client differs from oha, so
compare its off/on numbers within that client rather than equating the two
tools' RPS. Summaries use medians per process, then medians across three fresh
processes; the nine cycles per configuration are not nine independent processes.

Server, upstream and load-generator CPU sets are `2,3`, `4,5` and `6,7`.
No builds, tests or profilers overlap timed load. Idle assertions check exactly
one trim per enabled idle period, zero with trimming disabled, drained resources,
and no trims during sustained traffic or resumed bursts. RSS samples can miss
brief peaks; loaded RSS varies with allocation placement and work completed.

## Reproduction

```sh
./scripts/cargo.sh build --release --locked -j 2 --no-default-features --features http-quickjs \
  --bin offscript-http --message-format=json > target/http-idle-build.jsonl
python3 scripts/build-http-idle-load.py target/http-idle-build.jsonl target/http-idle-load
python3 scripts/bench-http-idle.py \
  --server target/release/offscript-http --burst-client target/http-idle-load \
  --output target/http-idle-run --oha /path/to/oha --deno /path/to/deno
```

Oha and Deno must already be installed. Choose a fresh output directory. The
server and both load clients remain local; Deno supplies only upstream fixtures.
The report saves the command, startup/compiler metadata, process measurements,
metrics, socket identities and response checks for each trial.

## Results (2026-10-26)

The main matrix completed 96 steady trials and 108 persistent-client bursts, with 3,908,114 validated application requests including warmups, checks and wake probes. All lifecycle, socket-retention and no-active-trim assertions passed. The server binary SHA-256 was `72671bb43bd52cd14f78803d0b52b3447eeaa98956a2cb72d004ffd71e153dfe`.

Every arrow below is trimming **off → on**. Values are three-process medians.

### Steady throughput, latency and RSS

The idle RSS in this table is measured after oha disconnected and ordinary idle GC completed. Loaded RSS is separate; returning pages at idle does not establish a lower peak memory requirement.

| Case | Engine | RPS | p99 ms | Loaded RSS MiB | Idle RSS MiB |
|---|---|---:|---:|---:|---:|
| products32 | wasm | 27,201 → 27,179 | 2.05 → 2.06 | 20.51 → 20.32 | 16.94 → 15.91 |
| products32 | quickjs | 7,861 → 7,811 | 6.98 → 6.98 | 13.77 → 14.05 | 13.77 → 13.30 |
| stats32 | wasm | 42,982 → 42,864 | 1.53 → 1.49 | 20.61 → 20.52 | 17.04 → 16.14 |
| stats32 | quickjs | 9,819 → 9,878 | 5.00 → 5.04 | 13.81 → 13.96 | 13.81 → 13.00 |
| json32 | wasm | 1,660 → 1,677 | 27.34 → 22.12 | 20.54 → 20.41 | 16.96 → 16.12 |
| json32 | quickjs | 881 → 906 | 71.02 → 47.12 | 14.87 → 15.03 | 14.87 → 14.12 |
| json128 | wasm | 1,633 → 1,649 | 100.00 → 82.20 | 24.82 → 24.16 | 21.25 → 16.65 |
| json128 | quickjs | 885 → 894 | 180.13 → 162.45 | 18.61 → 18.77 | 18.61 → 13.89 |
| gateway32 | wasm | 3,658 → 3,633 | 11.35 → 11.66 | 24.38 → 24.41 | 20.81 → 19.62 |
| gateway32 | quickjs | 2,027 → 2,061 | 21.03 → 19.36 | 19.22 → 19.38 | 19.22 → 17.93 |
| gateway128 | wasm | 5,118 → 5,179 | 42.69 → 41.10 | 45.96 → 46.02 | 30.39 → 26.15 |
| gateway128 | quickjs | 1,961 → 1,950 | 123.42 → 124.10 | 30.55 → 31.89 | 30.55 → 25.84 |
| proxy32 | wasm | 975 → 938 | 45.22 → 48.93 | 39.32 → 37.70 | 35.74 → 22.54 |
| proxy32 | quickjs | 728 → 734 | 60.28 → 62.09 | 31.81 → 32.36 | 31.81 → 20.19 |
| proxy128 | wasm | 761 → 741 | 218.12 → 213.47 | 94.30 → 94.31 | 86.73 → 38.28 |
| proxy128 | quickjs | 668 → 666 | 234.89 → 257.95 | 88.50 → 85.50 | 88.50 → 36.79 |

### Repeated bursts with all client connections retained

The same 32 or 128 connected sockets remain open during these idle measurements. These idle figures therefore include live connection buffers which cannot be freed by trimming.

| Case | Engine | Idle RSS MiB | Burst RPS | Burst p99 ms | First concurrent wave p99 ms | Single wake request ms | Trim time ms |
|---|---|---:|---:|---:|---:|---:|---:|
| json32 | wasm | 17.05 → 16.38 | 1,648 → 1,659 | 22.32 → 22.44 | 22.05 → 22.57 | 1.880 → 1.769 | 0.108 |
| json32 | quickjs | 14.92 → 14.04 | 885 → 908 | 56.96 → 39.63 | 37.52 → 37.79 | 2.630 → 2.760 | 0.169 |
| gateway128 | wasm | 31.26 → 27.65 | 5,034 → 5,118 | 43.00 → 41.55 | 41.97 → 40.85 | 7.236 → 7.223 | 0.571 |
| gateway128 | quickjs | 31.96 → 27.18 | 2,030 → 2,001 | 77.94 → 102.03 | 81.92 → 83.86 | 8.072 → 7.925 | 0.873 |
| proxy128 | wasm | 89.46 → 55.80 | 731 → 728 | 215.32 → 226.04 | 213.14 → 225.79 | 3.710 → 3.630 | 2.802 |
| proxy128 | quickjs | 90.00 → 54.46 | 671 → 672 | 232.21 → 233.21 | 238.46 → 236.13 | 3.674 → 4.027 | 2.920 |

Trim time measures the blocking allocator call while idle, not time added to each request. For Offscript, median calls took about 0.1 ms for JSON, 0.6 ms for the gateway, and 2.8 ms for the proxy with pooled clients. The resumed proxy burst had more minor faults (65,301 → 96,145 median faults over the probe plus a two-second burst); this is consistent with refaulting discarded pages, but these are total process faults and the counts also depend on allocation placement and work completed. No exact attribution of every fault to trimming is implied.

Offscript proxy idle RSS drops 56% after load clients disconnect and 38% with all 128 connections retained. Enabled idle RSS is close to QuickJS on these large cases: proxy 38.28 versus 36.79 MiB after disconnect, and 55.80 versus 54.46 MiB with connections retained; gateway 26.15 versus 25.84 MiB after disconnect. Small fixed-response applications still have a larger relative fixed-runtime gap.

This is an idle-memory tradeoff. Steady throughput generally stays close, while individual noisy trials and some tail latencies differ. Offscript proxy burst p99 rises about 5% (215 → 226 ms), even though the single wake-up probe is stable. QuickJS gateway burst p99 also rises (78 → 102 ms), with a much smaller change in the first concurrent wave (82 → 84 ms). These results do not support a claim that reclamation is universally free. The default therefore remains disabled; applications with idle periods can opt in and measure their latency budget.

Raw data: [main report](../../target/http-idle-native-trim/matrix/report.json), [summary](../../target/http-idle-native-trim/summary.json), [regression results](../../target/http-idle-native-trim/tests.log), [CLI smoke check](../../target/http-idle-native-trim/unified-cli-smoke.json), and [source/binary hashes](../../target/http-idle-native-trim/final-hashes.json). The original one-shot [allocator traces](host-memory-reclamation.md) explain the source of the reclaimable pages.

### Longer proxy control

The main matrix's Offscript proxy medians were 2.7–3.8% lower with the setting enabled even though no allocator trim ran during steady traffic. A follow-up therefore used 10 s windows, four fresh processes per setting, and balanced off-first/on-first order for each concurrency. It ran after the full matrix, with the same binary and no bursts. All 16 trials passed, adding 148,110 validated requests (4,056,224 across the main matrix and this follow-up; smoke checks are additional).

| Clients | RPS off → on | p99 ms off → on | Idle RSS MiB off → on |
|---|---:|---:|---:|
| 32 | 980.6 → 1004.0 | 45.03 → 44.63 | 33.79 → 23.13 |
| 128 | 763.4 → 763.4 | 207.63 → 202.78 | 86.57 → 38.69 |

At 128 clients the RPS difference is less than 0.01%; at 32 clients the direction reverses (+2.4%). The earlier few-percent steady differences are not a repeatable trim penalty or a demonstrated speedup. This control does not erase the separately measured burst tail-latency tradeoff. The idle-memory benefit repeats.

[Follow-up raw report](../../target/http-idle-native-trim/proxy-repeat/report.json) and [summary](../../target/http-idle-native-trim/proxy-repeat-summary.json).
