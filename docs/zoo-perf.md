# Zoo performance lane

Base: `e3cf54b8`, whose tree equals `8c6463f3`. This session changes only this
handoff. All compiler experiments were removed; defaults and unit formats stay
unchanged. The restored CLI is byte-identical to the measured baseline.

## Decision and implementation boundary

Plain `--lazy` does **not** defer ordinary eval/Function bodies. The premise
that this flag already supplies native lazy dynamic compilation is incorrect.
`Runtime::compile_dynamic` passes `None` for lazy policy (`src/units.rs:3500`);
the docs explicitly retain eager dynamic units (`docs/lazy-compilation.md:417`).
Later-linked lazy classic scripts have separate APIs and are a different path.

The refreshed first-call driver genuinely selected lazy compilation: 30 of 31
source functions were deferred, 9,848 of 133,213 bytes, in one batch. Eval
source lives inside strings, outside that selection. Logs still show full
dynamic-unit emission and native compilation before returning from eval or
the Function constructor. A default-policy decision cannot turn this existing
flag into the missing dynamic-body optimization.

## Current CodeLoad confirmation

CPU 14, both `/data/ferro-agents{,/tools}/.measure-cpu-14.lock` held, one compiler
and Rayon thread, three interleaved repetitions. Agent test262 CLI; exact Zoo
published QuickJS-NG binary and frozen transformed input from zoo-compare.
Fixed work is one Closure+jQuery pair minus a zero-eval driver. Both driver
caches are warm; unique dynamic requests still miss. Instructions are user
instructions; RSS is least peak via tools/rss-measure.py/spawnrss.

| Mode | CodeLoad median | Pair G instructions | Pair peak MiB | Minor faults |
| --- | ---: | ---: | ---: | ---: |
| eager | 236 | 7.715419 | 98.2 | 17,602 |
| lazy | 218 | 7.714197 | 101.0 | 17,235 |
| quickjs | 18749 | 0.107203 | 4.8 | 647 |

Lazy changes fixed-pair instructions by -0.0158%; there is no useful reduction.
Timed scores overlap: eager 207–247, lazy 207–245. The observed lazy/eager
median ratio is 0.924, not evidence of a stable slowdown or speedup.
The pair RSS difference is below the stated ~3 MiB small-delta threshold.
Whole timed-script least peaks were 129.2/126.3/75.5 MiB (eager/lazy/QuickJS).
These adaptive timed runs execute different iteration counts; the fixed pair
is the equivalent-work comparison. Whole-run RSS is additional context only.

Median latency, milliseconds (Date.now resolution; 0 means below 1 ms):

| Operation | Eager | --lazy |
| --- | ---: | ---: |
| Unused eval body: create | 55 | 58 |
| Unused eval body: first call | 0 | 0 |
| Function constructor | 42 | 48 |
| Function first call | 0 | 0 |
| First Closure eval | 77 | 69 |
| First jQuery eval | 745 | 706 |

The unused-body fixture has 350 integer operations and identical eval/Function
results. Both modes pay for the body during creation, with no delayed native
compile on first call. Current raw data/scripts: `target/zoo-lazy-report/`.

## All 17 scores: existing complete flag study

This is the earlier complete study at `55945c15`, not a new all-17 run on
today’s head. Three interleaved runs per benchmark, CPU 14, same published
QuickJS-NG and inputs; `target/lazy-zoo/scores.json`, described in `cba4b860`.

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

Lazy/eager geometric mean: **0.912** over all 17; **0.909** over the other 16.
No score was omitted. zlib finishes in approximately 95–110 seconds; the
original 90-second timeout was too short. No infinite-loop regression was
found in that study. These historical scores are not new zlib measurements.

## Native compiler profile and rejected changes

A fresh eight-pair cycle profile (`target/zoo-liveness/profile*.{txt,data}`)
identifies 21.92% of self samples in register-allocation symbols, versus 1.53%
in GC safepoint symbols. These are identifiable self samples, not inclusive
caller percentages. A matching fixed-pair timings trace spends about 222 ms
emitting units and 503 ms in native compilation; instantiate is under 1 ms.
Native compilation remains the largest measured phase.

Rejected, not present in the branch:

- Precompute GC-liveness transfer: -0.115% pair instructions and -0.263% on
  zlib initialization; too small to justify another algorithm in this lane.
- Linear conflict membership below four entries: +0.017% pair instructions.
- Dense conflict bitmap: -0.146% pair instructions, but median faults rose
  17,339 to 18,126 (+4.5%). It required additional scratch (48-byte header
  versus 32, with a 9 KiB retention bound); no useful resident-memory win.

Their raw data is in `target/zoo-{liveness,regalloc,conflict}/`; the bitmap
preparation run was cancelled while waiting for a CPU lock. No artifact from
these experiments is proposed for landing. No new runtime allocation, copy,
conversion, cache, root or retained capacity remains.

## Tiered losses and next step

Historical attribution remains: synchronous promotion, quick-tier native
quality, and no OSR for a long call already executing in the interpreter.
Native-only controls separate the quality component: eager / lazy quick /
lazy full scores were Crypto 2332/2005/2350 and NavierStokes 5072/4070/5102.
Full native compilation recovers those steady losses without interpretation;
this does not remove synchronous promotion or supply OSR. See
`target/lazy-zoo/native-quality.json` and `docs/tiered-execution.md:913`.

Next substantial experiment: native lazy **nested bodies in eval/Function**,
behind an opt-in flag, preserving dynamic environments, source/reflection,
identity and an eager fallback. The existing --tiered threshold-1/full study
did not solve this: a called IIFE still compiled its nested bodies eagerly.
Do not change defaults.

Validation: CLI/probe rebuilt with agent-cargo.sh; baseline CLI byte identity checked;
protected-path and whitespace checks pass. No checkpoint gates run. No new
Test262 selection is needed for this documentation change. The inherited
`8c6463f3` change still requests `language/statements/try` and
`language/eval-code/indirect` from the integrator.
