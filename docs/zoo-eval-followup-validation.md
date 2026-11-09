# Eval-only tier 0 follow-up validation

This cohort validates the integrated `4fa1617b` build and the source-decoding
change `6480a4ed`. Defaults stay unchanged. [Policy contract](eval-tier0-policy.md)
and [earlier all-17 study](zoo-eval-tier0-results.md).

## Method and attribution

Primary measurement cohort (buffer reuse, before mixed-text guard tuning), SHA-256:
`3a106bab907efe9e8b047a0dcdea30e8d8c71234e5362179a13718cface96b1f`.
Frozen at `target/zoo-eval-followup/ferroscript-cohort-6480`. The final guard
release is SHA-256
`7aea5c6e32155466ecdbd9c09fd664650f4632a4ff5bbb4630bca704c84c7361`;
its source-shape and fixed-CodeLoad checks are recorded separately below.
Own before is `target/zoo-eval-followup/ferroscript-integrated`; main is frozen
probe `ferroscript-main-3759cba8`. QuickJS-NG is Zoo's exact published binary.
Every binary/configuration primes the runtime untimed. Cold discards unit
caches while keeping that ready runtime; warm adds cached script units. One
compiler/worker. Three samples, medians for instructions/faults and least
whole-process peak RSS. Instruction series use CPU 24, Zoo controls CPU 27.
The host is shared; their wall times are not speed evidence. All measurements
use the own release binary explicitly, rather than a shared-probe default.

Own-before/final comparisons isolate this change. Main comparisons also
include integrated work from other lanes. Raw evidence and scratch reproducers:
`target/zoo-eval-followup/`, especially `codeload/` and `zoo-instructions/`.

## CodeLoad fixed work

One Closure+jQuery pair, subtracting setup-only instructions. Dynamic source
is unique within a pair; no adaptive score iteration-count effects.

| Metric | Eager cold / warm | Flag cold / warm | QuickJS cold / warm |
| --- | ---: | ---: | ---: |
| Net G instructions | 5.252636 / 5.294447 | 0.237743 / 0.276561 | 0.107198 / 0.107197 |
| Whole pair peak MiB | 93.25 / 83.95 | 61.33 / 54.95 | 4.74 / 4.75 |
| Whole pair minor faults | 19086 / 20398 | 6701 / 6055 | 637 / 638 |

Own-before flag instructions are **0.240232 / 0.278845G**: the decoder saves
**1.04% cold / 0.82% warm** on CodeLoad itself. Main eager instructions are
**5.259844 / 5.298105G**. The final flag avoids **95.47% / 94.78%** of current
eager instructions but still uses **2.22x / 2.58x QuickJS**. A source-decoding
win does not eliminate the unique-source preparation gap. Do not pool this
fixed-pair memory with adaptive-score process memory.

Three interleaved adaptive score samples on CPU 15 under both host measure
locks; the host is shared. Runtime precompiled, same cold/warm definitions.
This is the primary 6480 cohort, separate from the final guard recheck:

| CodeLoad score | Own before, flag | Current eager | Current flag | Main eager | QuickJS-NG |
| --- | ---: | ---: | ---: | ---: | ---: |
| Cold | 3082 | 312 | 4252 | 367 | 20440 |
| Warm | 2145 | 173 | 2320 | 178 | 12450 |

Flag/eager score ratios are **13.63x cold / 13.41x warm**. These scores do
not isolate a decoder-only wall-time effect: warm samples span 103–223 eager,
1419–3023 flag, and 12032–18724 QuickJS. Fixed instructions establish the
roughly 1% decoder gain more reliably than adaptive wall scores. Adaptive
flag-process peak RSS is **100.63 / 74.78 MiB**, eager **125.31 / 124.12 MiB**,
QuickJS **81.29 / 51.86 MiB**; their different iteration counts prevent a
fixed-work memory attribution.

## Page, startup and JSON/template eval

Page uses dom-shim + base.js + page workload check, `--tiered` in both modes.
Startup is `print(0)`. JSON/template evaluates 60 unique 80-field objects and
60 templates, checksum 8280. Million instructions:

| Workload | Current eager cold / warm | Current flag cold / warm | Main eager cold / warm | QuickJS cold / warm |
| --- | ---: | ---: | ---: | ---: |
| Page | 1152.003 / 343.685 | 1150.415 / 338.862 | 1153.770 / 343.657 | 1789.132 / 1789.185 |
| Startup | 101.715 / 26.332 | 101.716 / 26.343 | 101.264 / 26.336 | 2.093 / 2.093 |
| JSON/template | 5054.836 / 4955.175 | 247.362 / 113.395 | 5019.544 / 4919.518 | 66.727 / 66.729 |

Own-before flag values are page **1152.135 / 338.911M**, startup
**101.672 / 26.347M**, JSON/template **247.353 / 113.374M**. There is no
material source-decoder effect in these ASCII-heavy cases. Asynchronous page
publication changes the interpreted/native work split; its small differences
are not assigned to the decoder.

| Page memory | Eager cold / warm | Flag cold / warm |
| --- | ---: | ---: |
| Process minor faults | 11376 / 9600 | 11386 / 9593 |
| Peak MiB | 63.73 / 71.42 | 63.64 / 70.96 |
| Private MiB after draining | 62.398 / 69.605 | 61.953 / 69.641 |
| Private-dirty MiB after draining | 37.582 / 45.273 | 37.430 / 45.309 |

Private memory is separate untimed smaps sampling on CPU 26, three repeats,
private clean + dirty. The first snapshot series overlapped other own CLI
measurements, sharing executable clean pages and depressing private-clean
counts; use **`private-alone.json`**, not `private.json`. The isolated series
does not establish a policy-related memory reduction. No startup RSS win is
claimed; small-process RSS varies on this host.

## Zoo instruction controls

Gate-style fixed iterations, setup subtracted, warm artifacts and runtime
primed untimed. Two paired samples. G instructions:

| Driver | Main | Own before | Primary eager | Primary flag |
| --- | ---: | ---: | ---: | ---: |
| RayTrace | 1.432478 | 1.403026 | 1.402985 | 1.402991 |
| Richards | 0.994316 | 0.980613 | 0.980614 | 0.980614 |
| NavierStokes | 2.201633 | 2.051484 | 2.051486 | 2.051478 |
| DeltaBlue | 1.241677 | 1.225209 | 1.225206 | 1.225200 |
| Splay | 1.751775 | 1.742232 | 1.742226 | 1.742223 |
| Crypto | 1.198767 | 1.133097 | 1.133095 | 1.133056 |

Against own before, the largest measured increase is **0.00015%**; all are
within 0.003%. Main differences include integrated runtime work. All twelve
own-before/final setup/run Wasm artifacts are byte-identical. The host-side
decoder does not change runtime code or unit formats.

## Recommendation

Keep `--eval-tier0` / `FERROSCRIPT_EVAL_TIER0=1` opt-in. The earlier complete
Zoo study established the large CodeLoad gain, but Gameboy and zlib promotion
costs remain. This follow-up improves Unicode source handling in both modes;
it does not justify making an interpreter policy the default. Active loops
still have no OSR. [Source cost and remaining copies](zoo-eval-source-decoding.md).

## Final guard checks

The final guard requires a 16-unit ASCII run as well as low Unicode density.
This avoids scalar-boundary overhead in regularly mixed text. Its 24-case
small/large matrix passes; large periodic mixtures save **13.4–23.1%** against
main. The final binary's fixed CodeLoad pair is **0.237589G cold / 0.276369G
warm**, **1.10% / 0.89%** below own before; the primary table above remains a
separate cohort. Raw final pair: `codeload-final/fixed-code-load.json`.

All twelve final-guard Zoo artifacts also match own-before byte-for-byte.
Correctness passes: focused Rust decoder and native-caller tiering checks;
six whole-module JS runs; 32 final release CLI cases at eager and eval-only
0/2/inf; linked corpus **10 cases at threshold 2** (encode checked,
**124 entries / 13 compilations**) and **10 at inf** (**2374 / 0**), no failures.
An earlier complete Rust library run also passed **468 tests**, 22 ignored.
No Test262 was run. Final retained output capacity remains input-bounded; no
source cache, worker queue, source-root lifetime or unit format changed.
