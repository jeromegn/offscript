# Zoo performance lane

Deliverable: `6891caec`, opt-in native lazy eval. Final trunk merge: `79ba3ef1`;
CLI regression, fixed CodeLoad pair and optimized eval tests passed again.
No default or unit-format change. Triplicate merged measurements are at
`24b4433f`; the final merge's captured-call changes received correctness checks.
Feature details: [native-lazy-eval.md](native-lazy-eval.md).

## Behavior and cost

Use `FERROSCRIPT_LAZY_EVAL=1 FERROSCRIPT_LAZY_BATCH_BYTES=1` without `--lazy`.
Eval roots/IIFEs stay native and eager; eligible children compile on first call.
All captures, including globals, retain eval lookup. Static names are primed
from the checked owner before application maps can intern deferred bodies' keys.
Function constructors, caller-private/with contexts and excluded bodies stay
eager. Tiered dynamic compilation takes precedence; interpretation is not enabled.
The prior `--lazy` study (`250bb7e8`) remains valid: that flag alone does not
defer ordinary eval/Function bodies. This is a separate experiment.

A trace selected 48/49 Closure and 366/377 jQuery functions; 45 native batches
actually compiled per pair. Small batches avoid compiling unused siblings.
The 64 KiB experiment instead increased pair instructions about 4.8%.
First use adds host crossings, per-batch passes, native compilation and linking.
No new queue or per-store cache is introduced. Existing namespace weight includes
source/descriptors; the release census freed 128 units while protecting 37 live
ones in the regression. One live function can retain its eval's entire source;
canonical-name data lives with the runtime. No steady-RSS improvement is claimed.

## Fixed-work measurements

CPU 14, both measurement locks, one compiler/Rayon thread, three interleaved
repetitions. One Closure+jQuery pair minus a zero-eval driver for instructions;
RSS/faults/CPU cover the whole fixed-pair process. Top-level caches are warm;
dynamic requests still miss. RSS uses `rss-measure.py`/spawnrss; least peak,
median faults/CPU. Compilation is included. No checkpoint gate was run.

| Same merged agent CLI, flag off/on | Eager | Native eval |
| --- | ---: | ---: |
| Net instructions, G | 7.715192 | 4.761353 |
| Peak MiB | 101.3 | 81.4 |
| Minor faults | 17106 | 11384 |
| Process CPU ms | 715.9 | 526.3 |

Instruction reduction: 38.29%. The original frozen `55ca47bc` control
measured 7.715161G → 4.760167G, 101.4 → 80.2 MiB, 17,244 → 11,493 faults.
The merged instruction result agrees within 0.03%.

| Central main probe vs merged candidate | Main | Native eval | QuickJS-NG |
| --- | ---: | ---: | ---: |
| Net instructions, G | 5.235788 | 4.760983 | 0.107206 |
| Peak MiB | 98.1 | 85.3 | 4.7 |
| Minor faults | 17331 | 11402 | 649 |
| Process CPU ms | 494.3 | 495.4 | 11.9 |

Main is the frozen `/data/ferro-agents/probes/ferroscript-main-8b7618cf`.
**This comparison crosses profiles**: main is release; agent test262 inherits
dev (opt-level 2, JAWSM 0). Against that probe, instructions fall
9.1%, peak RSS 13.1%, faults 34.2%; CPU is flat.
The 56% score gain below is a matched-agent result, not a release claim.
The wrapper rejects `--profile release` as a duplicate profile argument;
no script was changed to bypass it. Build a release candidate before deciding
on a production default.

## First-call latency

Five interleaved runs, diagnostics disabled, Date.now millisecond resolution.
The unused-body fixture has 350 integer operations and identical results.

| Operation, ms | Eager | Native eval |
| --- | ---: | ---: |
| eval create | 53 | 13 |
| eval first | 0 | 41 |
| Function create | 38 | 37 |
| Function first | 0 | 0 |
| Closure first | 56 | 35 |
| jQuery first | 645 | 458 |

Eval creation 53 → 13 ms moves about 41 ms to first call. Function remains eager.
Verbose timing traces are separate; their extra per-batch probes distort latency.

## All 17 Zoo scores

Exact published QuickJS-NG and transformed zoo-compare inputs. Frozen control
`55ca47bc`, candidate feature behavior `6891caec`; both agent-profile binaries.
Medians of three interleaved runs; † rows pool three additional noisy-row repeats.
No score is omitted. Every process completed without error or timeout.

| Score | Eager | Native eval | Ratio | QuickJS-NG |
| --- | ---: | ---: | ---: | ---: |
| CodeLoad | 259 | 404 | 1.560 | 19689 |
| Richards | 1875 | 1897 | 1.012 | 1187 |
| DeltaBlue | 1865 | 1916 | 1.027 | 1155 |
| Crypto | 2294 | 2306 | 1.005 | 1174 |
| RayTrace | 3016 | 3123 | 1.035 | 2352 |
| EarleyBoyer† | 4856.5 | 5206 | 1.072 | 1711 |
| RegExp† | 351.5 | 645.5 | 1.836 | 370 |
| Splay† | 3133.5 | 3801.5 | 1.213 | 2625.5 |
| SplayLatency† | 2275.5 | 2521.5 | 1.108 | 5463 |
| NavierStokes | 4759 | 4764 | 1.001 | 1762 |
| PdfJS | 6311 | 6300 | 0.998 | 5148 |
| Mandreel | 658 | 632 | 0.960 | 787 |
| MandreelLatency | 5113 | 4309 | 0.843 | 4883 |
| Gameboy | 5256 | 4901 | 0.932 | 7118 |
| Box2D | 4711 | 4865 | 1.033 | 4613 |
| Typescript† | 18554.5 | 16343.5 | 0.881 | 10365.5 |
| zlib | 1022 | 1046 | 1.023 | 2005 |

Observed native/eager geometric means: **1.045 other 16**, **1.070 all 17**.
These noisy timings do not establish a broader policy gain. RegExp's large
binary-comparison difference did not reproduce in the same merged binary:
flag off/on medians 734/768, with overlapping ranges. Initial cached Wasm images
match across the frozen builds. The stable evidence is CodeLoad fixed work.
zlib finished in 113–184 s for Ferro and 71–80 s for QuickJS; the original
90-second timeout was insufficient. Scores are throughput, not process time.

## Correctness, risks and next step

- Merged optimized direct+indirect eval selection: **450/454**, same four baseline
  failures (`new.target-arrow.js`, `super-call-arrow.js`, both modes).
- Function fallback+direct selection: **1221/1229**, eight baseline failures.
- New JS regression: **2/2** whole-module configurations; merged CLI with native
  eval and both one-function/64 KiB batches passes. Covers mutation, rebinding,
  self names, strictness, lexical context, reflection, Unicode, key aliasing,
  methods, exceptions, fresh closures, source survival and namespace release.
- `agents.py check --path .` and whitespace checks pass. Lane-check directories:
  `language/eval-code/direct`, `language/eval-code/indirect`, `built-ins/Function`.

Existing issue, reproduced in eager and flagged paths: repeated identical eval
source shares tagged-template objects; QuickJS-NG gives distinct objects.
Reproducer: `target/zoo-native-lazy/template-identity.js`. Not fixed here.

Report only on historical tiered losses: current `--tiered` now promotes in the
background with full native optimization and mid-turn installation; the older
synchronous/quick attribution cannot be carried forward unchanged. No OSR remains:
active interpreter frames and loops without entries/crossings cannot migrate.
See `tier0-background-tierup.md`. No tier policy was changed in this session.

Next: obtain the release comparison, then profile the 45 surviving native batches
and their repeated setup. Function deferral needs source/display mapping that
preserves `anonymous` reflection without creating an `anonymous` self binding.
Keep this opt-in; small batches can add module overhead when most bodies run.
Raw data/scripts/manifest: `target/zoo-native-lazy/`; clean latency and the original
paired study are in `chosen/`, merged verification in `merged/`, main in `main-fixed/`.
