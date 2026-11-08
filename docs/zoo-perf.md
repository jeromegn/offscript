# Zoo performance lane

Session base: `55945c15`; merged `aca8f7c0` (documentation only) before handoff.
Deliverable: measure existing lazy compilation on CodeLoad and all 17 Zoo scores.
Runtime, execution policy, cache format, and defaults are unchanged.

## Finding

Plain `--lazy` does **not** defer eval or Function-constructor bodies. It defers
program functions; `dynamic::compiler` without a tier threshold calls the eager
`compile_dynamic` path. Ordinary lazy eval is also explicitly excluded in
`compile_dynamic_unit` because its caller environment needs separate handling.
This matches the limitation in `docs/lazy-recovery.md`.

The closest existing first-call alternative is `--tiered` with
`FERROSCRIPT_TIER_THRESHOLD=1 FERROSCRIPT_LAZY_TIER=full`. It includes interpreter
startup and compiles eligible bodies on first invocation; it is not a pure native
lazy-eval policy. Neither configuration closes CodeLoad's gap. Do not change defaults.

## Protocol and full Zoo matrix

Exact prepared Zoo scripts and pinned QuickJS-NG from zoo-compare's `first/`.
Three interleaved runs per mode, fresh processes, CPU 14; both root and tools
measurement locks held. One compiler/Rayon thread. Runtime seeded first; source
and native-batch caches initially cold, then reused. CodeLoad's unique evals stay
cache misses. Scores are medians; small changes are noisy on this host.

Agent binary: `target/code-load/ferroscript-final`, SHA `ee63997fd62a`, matching
`dbd56324` runtime sources, agent **test262** profile (JAWSM unoptimized).
Release main control: supplied `ferroscript-main`, SHA `52c4fc783200` before/after.
QuickJS-NG is Zoo's exact published binary, SHA `5cf4a19adfe2`. Compare flags within
each binary; agent/release differences are not patch effects.

| Score | Eager | --lazy | Lazy/eager | QuickJS-NG |
| --- | ---: | ---: | ---: | ---: |
| CodeLoad | 250 | 241 | 0.964 | 20981 |
| Richards | 1894 | 1716 | 0.906 | 1198 |
| DeltaBlue | 1854 | 1699 | 0.916 | 1127 |
| Crypto | 2335 | 1965 | 0.842 | 1192 |
| RayTrace | 3454 | 3534 | 1.023 | 2427 |
| EarleyBoyer | 6083 | 5749 | 0.945 | 2756 |
| RegExp | 829 | 825 | 0.995 | 396 |
| Splay | 4704 | 4680 | 0.995 | 3431 |
| SplayLatency | 3049 | 3066 | 1.006 | 8747 |
| NavierStokes | 5087 | 3979 | 0.782 | 1820 |
| PdfJS | 7155 | 6789 | 0.949 | 5635 |
| Mandreel | 1028 | 845 | 0.822 | 964 |
| MandreelLatency | 7611 | 4616 | 0.606 | 4921 |
| Gameboy | 7844 | 7440 | 0.948 | 8228 |
| Box2D | 5724 | 5488 | 0.959 | 5453 |
| Typescript | 25712 | 23999 | 0.933 | 15678 |
| zlib | 1517 | 1561 | 1.029 | 2263 |

Lazy/eager geomean: **0.912** over all 17, **0.909** over the other 16.
MandreelLatency is especially variable: lazy cold/warm samples 267/7364/4616;
these mix first-use compilation, native-cache replay, and scheduling effects.

## CodeLoad work, memory, and first calls

Independent CPU-15 selection, both locks, three interleaved repetitions.
Scores use the original timed benchmark. Instructions and memory use one fixed
Closure+jQuery pair; subtract a zero-eval driver for instruction counts. RSS uses
`tools/rss-measure.py`/spawnrss: least peak of three, median minor faults.

| Configuration | CodeLoad | Net G instructions | Pair peak KiB | Minor faults |
| --- | ---: | ---: | ---: | ---: |
| Agent eager | 265 | 7.782379 | 108,584 | 17,870 |
| Agent --lazy | 273 | 7.781028 | 108,056 | 17,068 |
| Agent tiered 1/full | 259 | 10.338726 | 98,636 | 15,459 |
| Agent single-pass | 274 | 8.738113 | 91,216 | 14,360 |
| Release main eager | 352 | 5.423883 | 98,752 | 17,360 |
| Release main --lazy | 356 | 5.424854 | 97,884 | 17,242 |
| QuickJS-NG | 20726 | 0.107186 | 5,084 | 648 |

Plain lazy changes fixed-work instructions by less than 0.02% in either build.
CPU-14 scores move down while CPU-15 scores move up: no established score win.
Pair peak differences below 1 MiB are below the supplied 3 MiB noise floor.
Original timed benchmark peak KiB/faults: eager 134,580/104,774,
lazy 136,232/79,202, QuickJS 56,180/14,702.
The timed benchmark can execute different iteration counts; use the fixed pair
for memory-effect comparisons, not time-limited throughput runs alone.

Instrumented first/second calls in ms, median three processes with reused caches:

| Configuration | Closure first/second | jQuery first/second |
| --- | ---: | ---: |
| Agent eager | 60 / 49 | 629 / 618 |
| Agent --lazy | 59 / 49 | 603 / 616 |
| Agent tiered 1/full | 58 / 48 | 918 / 876 |
| Release main eager | 46 / 36 | 459 / 440 |
| Release main --lazy | 45 / 36 | 462 / 441 |
| Release main tiered 1/full | 50 / 36 | 637 / 609 |

Initially empty private caches: agent Closure first 324 ms eager, 334 ms lazy;
jQuery first 574/584 ms. Release main: Closure 238/236 ms, jQuery 409/418 ms.
Calls include dynamic-compiler setup and wrapper healing. A synthetic
350-operation body confirms where compilation happens:

| Agent configuration | Eval create/first call ms | Function create/first call ms |
| --- | ---: | ---: |
| Eager | 54 / <1 | 37 / <1 |
| --lazy | 54 / <1 | 40 / <1 |
| Tiered 1/full | 13 / 45 | 1 / 40 |

Date.now has 1-ms resolution; diagnostics enable timings/stats. Both body forms
return -179591076 in all modes. Tiering moves compilation to first invocation; plain lazy pays during creation.

## Remaining cost and alternatives

Warm-cache pair trace: jQuery emission 177 ms CPU, Wasmtime quick compilation
458 ms, instantiation about 0.1 ms. Plain lazy emits the same dynamic units and
serialized native sizes (Closure 166,640 bytes; jQuery 1,951,224 bytes).
Tiered 1/full still compiles a 94,816-byte jQuery initialization IIFE, including
nested functions: 180 ms translation plus 666 ms native compilation. Deferring
that called outer body does not avoid compiling its unused nested bodies.

Fresh eight-pair cycle profile: 9,220 samples, zero lost. Reported leaf symbols
sum to 20.7% for register allocation, 1.33% for safepoint-named routines; memmove
is 4.36%. Generic helpers are not attributed to their callers. DWARF caller
unwinding is incomplete; these are leaf evidence, not full inclusive totals.
Native compilation dominates; eliminating only those named costs cannot close
an approximately 60--80x CodeLoad score gap.

Existing single-pass allocator flag: fixed-pair peak drops about 17 MiB, but
instructions rise 12.3% and jQuery serialized native code grows 47.7%
(1,951,224 -> 2,881,016 bytes). More retained code can offset compiler-scratch
savings over repeated evals. No steady-state memory win is established. This
measurement-only allocator is also unsupported by Wasmtime for untrusted code.

Focused CPU-15 eager/lazy/lazy-full scores: Crypto 2332/2005/2350;
NavierStokes 5072/4070/5102. Full optimization recovers the quick-tier losses;
first-use native compilation and cache state remain separate latency costs.
Prior tiered-loss finding remains: synchronous promotions and quick native code
hurt Box2D/Gameboy/Mandreel/PdfJS; no OSR means a current long call stays interpreted.
Evidence: `target/zoo-debug/measure/tiered-zoo.json` (previous session).

## Validation, evidence, next step

All 135 full-matrix benchmark processes return their expected scores; zlib
finishes in 95--110 s eager/lazy and 67--69 s in QuickJS. No new zlib bug found.
All targeted/first-call checks and 18 native-quality runs pass. CLI builds.
No runtime changes: no extra Test262 paths. No checkpoint gates run.
Protected-path (`scripts/agents.py check --path .`) and whitespace checks pass.

Raw data/reproduction scripts: `target/lazy-zoo/` (`scores.json`, `targeted.json`,
`diagnose.json`, `native-quality.json`, `profile-flat.txt`, Python harnesses/drivers). Both instruction and memory measurements include compilation.
Next: test opt-in native lazy **nested** bodies inside eval/Function IIFEs, with
correct captured environments and eager fallback; the existing flags do not
supply that policy. Preserve identity, source reflection, ordering, and aliasing.
Do not recommend a default change from the present results.
