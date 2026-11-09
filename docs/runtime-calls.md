# Function-call runtime lane

## Scope and measurement

Session starts at 71afafdf. Frozen current-main probes are **3759cba8**;
9ac4339f is the older overnight reference. Current-main comparisons include this
lane's earlier unlanded work; same-profile starting-build comparisons isolate
this session. No merges, pushes, protected-path changes or Test262 runs.

Build through scripts/runtime-loop.sh/agent-cargo and the shared host slots.
Every binary/configuration has its runtime prepared untimed; warm measurements
also prime units. Runtime-loop and final release emit identical runtime Wasm,
native text hashes and serialized-image sizes (verified for final code).
Instruction counts are perf-stat medians on CPUs 20–29, no timing lock. Helper
self instructions use 997-Hz instruction-event samples with perf-map symbols;
sampling cannot supply call counts or instructions/call. Microbenchmarks have
known call counts. Wall/score measurements hold the CPU-14 lock; host is shared.

Generate drivers with:
`python3 bench/workloads/runtime-calls/driver.py --out DIR`.
Scalar/numeric/bound drivers make 200,000 calls; construction makes 100,000.
Array-selected callees avoid named-call specialization. Data and immutable
binary snapshots: target/runtime-loop-work/calls2-*; scripts/logs and final
memory/score data: target/runtime-calls/session2/. Complete final top 50:
calls2-final-guard/report.md, also recorded in docs/runtime-perf.md.

## Commits and costs

| Commit | Change | Measured isolated effect |
| --- | --- | --- |
| 460da6d1 | Scalar forwarding of small bound calls | 258/442 instructions saved per call with zero/one prefix argument |
| a3ffb32a | Four-argument ordinary/split entries | ~3/7 instructions saved per call |
| 61197232 | Allocate receivers with their final prototype | ~6 instructions saved per ordinary construction |
| 1c0d591e | Share the receiver allocation block | Keeps that saving; helper 2,222 -> 1,566 native B, frame 144 -> 128 B |
| 6d4e075b | Select bound fallback once at bind time | Removes an observed +2.16% regression for zero-prefix arguments targets |

Bound results use the old entry for prefixes wider than four or zero-prefix
targets without the immutable PLAIN marker. Other results use a generic alias
whose scalar entry concatenates up to four references in parameters. Choice
happens before the function escapes. Existing protocol dispatch owns context,
realm switching and call depth; the target uses the explicit-receiver frontend.
Construction/non-null metadata and wider lists retain BoundFunction_invoke,
its overflow check and new.target handling. Scalar targets avoid one incoming
array and, with a prefix, a concatenation array. Targets exposing arguments
still materialize a buffer/snapshot. No layout, retained root, pool or cache is
added. Prefixes and observable argument snapshots remain independent.

| 200k-call driver | Before/after M instructions | Delta | Saved/call |
| --- | ---: | ---: | ---: |
| Scalar target, no prefix, one actual | 297.417 / 245.820 | -17.35% | 258 |
| Scalar target, one prefix, one actual | 336.021 / 247.627 | -26.31% | 442 |
| Arguments target, no prefix, one actual | 689.352 / 689.493 | +0.02% | noise |
| Arguments target, one prefix, one actual | 749.195 / 730.472 | -2.50% | 94 |
| Scalar target, four prefix/four actual | 368.989 / 374.010 | +1.36% | -25 |
| Arguments target, four prefix/four actual | 845.747 / 851.914 | +0.73% | -31 |

General-fallback inspection is a measured tradeoff. A reference-call fallback
saved another 5–6 instructions on small calls but cost 84 on wide calls; rejected.
Four-argument scalar/numeric-return drivers: 213.191 -> 212.616M (-0.27%) and
87.537 -> 86.147M (-1.59%). Ordinary construction: 144.761 -> 144.157M (-0.42%);
class construction is unchanged (existing inline path). Prototype checks,
cache invalidation and realm fallback stay intact. Allocation now follows
prototype lookup, with one final prototype initialization. The first version's
2,651-byte/208-byte-frame helper was replaced by a single-exit lookup; a
flag-based join was ~2 instructions/call slower and was rejected.

## Matrix and memory

The matrix is 15 Zoo drivers (17 scores), three PLB kernels, page and startup.
Same-profile process total: **267.03599 -> 266.90177G (-0.050%)**. Zlib -0.093%,
Raytrace -0.103%; most workloads are effectively flat. Warm page varies with
tiering: .44063 -> .44158G (+0.22%). Runtime-loop host compilation is slower than
release; compare its process counts only within that profile, not against main.
Final release versus main: **265.81077 -> 265.07896G (-0.275%)**, including prior
work; warm page .340990 -> .341015G, startup .026071 -> .026072G (both flat).
Native text +8,192 B (+0.095%); serialized image +9,208 B; portable Wasm +248 B.
Fewer transient argument arrays do not establish a general RSS reduction.

Release, runtime ready, three instruction medians, versus frozen 3759cba8:

| Workload | G instructions main/final | MiB least RSS main/final | Median faults main/final |
| --- | ---: | ---: | ---: |
| print preparation | .060825/.060764 | 27.70/27.67 | 1,584/1,580 |
| base preparation | .933371/.933335 | 57.37/57.52 | 9,964/9,955 |
| TypeScript preparation | 1.351131/1.351464 | 78.91/78.66 | 17,173/17,169 |
| Cold tiered page | 1.149212/1.148921 | 64.61/65.04 | 11,260/11,140 |
| CLI print startup | .026105/.026098 | 17.14/19.54 | 1,109/1,096 |

Page RSS/faults are a seven-pair repeat: an initial three-pair run showed
64.75/69.05 MiB, which did not persist. Initial private-peak medians sampled at
1 ms were 50.12/48.46 MiB; no private-memory improvement is attributed here.
Small RSS differences below ~3 MiB are noise. Raw: metrics/results.json and
page-repeat.json under the session directory.

Batch 300 rejected old head 8f6ba90c for Crypto compile RSS +6.5%; another trial
was +2.4%. Twenty-one paired final-release compiles of the exact Crypto source,
runtime ready, versus 3759cba8: least 114,880/117,844 KiB (+2.58%); medians
121,336/122,288 KiB (+0.78%); median faults 22,808/22,606. Instructions are ~0.4%
higher. The over-budget RSS regression did not reproduce; no allocator/compiler
change is inferred from these noisy peaks. Samples: crypto-memory{,-repeat}/.

## Scores and QuickJS

Original timed Zoo, three paired warm medians, locked CPU 14: Richards +1.20%,
DeltaBlue +0.36%, Crypto +3.74%, Raytrace 0%, Navier-Stokes +3.63%, Splay -0.32%,
SplayLatency +2.13%. Shared-host scores are secondary to instruction counts.
Raw: scores/results.json. Final direct QuickJS-NG comparison, same harness,
three medians, CPU-14 lock, runtimes ready (includes inherited work):

| Workload | Wall ms F/Q | MiB RSS F/Q | Faults F/Q |
| --- | ---: | ---: | ---: |
| base preparation | 146/179 | 60.2/35.0 | 9,945/8,636 |
| TypeScript preparation | 223/258 | 78.8/66.2 | 17,039/16,666 |
| Cold page | 194/215 | 65.9/35.0 | 11,309/8,680 |

Startup and overall RSS still trail QuickJS; the overnight goal is not met on
every axis. Raw: vsq/vs-quickjs.json.

## Validation and next costs

Final code: 467 library tests pass, 22 intentionally ignored; scalar regressions
and eight construction variants pass default/unoptimized with encode checking.
Bound coverage includes 0–5 prefix/actual arguments, snapshots, strict/sloppy/
arrow receivers, nesting, exceptions, proxies/revocation, builtins, strict poison
properties, construction, derived construction, and evaluation order.
Encode-checked tier-0: threshold 2, 14 cases, 208 entries/80 promotions; threshold
inf, 14 cases, 1,306 entries, no promotions. No failures; no Test262 suite run.
Remaining costs: nonempty arguments snapshots, Number boxing on call arguments,
and the full split dispatcher's 144-byte frame/root spills. Method lookup belongs
to props. Prior retention win (1cd6e78c): strict arguments live heap
17,205,064 -> 354,024 B; least RSS 49.98 -> 30.36 MiB in its captured-buffer probe.
