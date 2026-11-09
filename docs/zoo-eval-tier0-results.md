# Eval-only tier 0: all Zoo scores

Own integrated release at `1fa5910c`, default eager scripts and the eval-only
flag off/on. Exact transformed Zoo scripts and published QuickJS-NG. Runtime
primed untimed per binary/configuration; cold drops unit caches with a ready
runtime, warm adds cached units. CPU 15 under both host locks, one compiler
and worker, host shared. Two interleaved repetitions per other score; three
for CodeLoad. Scores are medians. This measures the default eval threshold
1000. Global `FERROSCRIPT_TIER_THRESHOLD` is unset. No defaults changed.

| Score | Cold eager | Cold flag | Ratio | Warm eager | Warm flag | Ratio | QuickJS cold / warm |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Richards | 1654 | 1710.5 | 1.034 | 1017 | 910 | 0.895 | 1053.5 / 782.5 |
| DeltaBlue | 1360.5 | 1416 | 1.041 | 1291.5 | 1407 | 1.089 | 898 / 976 |
| Crypto | 2321 | 2025 | 0.872 | 2124.5 | 2272.5 | 1.070 | 1094.5 / 1067 |
| RayTrace | 3266 | 2932 | 0.898 | 3377 | 3174.5 | 0.940 | 1851 / 2021 |
| EarleyBoyer | 5955 | 5869 | 0.986 | 5197.5 | 3805.5 | 0.732 | 2334 / 1203 |
| RegExp | 859.5 | 852.5 | 0.992 | 823.5 | 794.5 | 0.965 | 395 / 371 |
| Splay | 3894 | 4194 | 1.077 | 3634.5 | 4122 | 1.134 | 2214 / 1934.5 |
| SplayLatency | 3690.5 | 3690.5 | 1.000 | 3552.5 | 3576.5 | 1.007 | 4576 / 4209 |
| NavierStokes | 3379.5 | 3730 | 1.104 | 2725.5 | 2212.5 | 0.812 | 1301 / 752 |
| PdfJS | 3919.5 | 4198 | 1.071 | 5363 | 4939 | 0.921 | 3421.5 / 3599 |
| Mandreel | 1038.5 | 1073.5 | 1.034 | 1121 | 1132.5 | 1.010 | 944 / 958 |
| MandreelLatency | 7354.5 | 7801.5 | 1.061 | 8364 | 8386 | 1.003 | 5551.5 / 5697.5 |
| Gameboy | 8129.5 | 8225 | 1.012 | 6861 | 7154 | 1.043 | 8265 / 6390.5 |
| CodeLoad | 279 | 2964 | 10.624 | 334 | 3632 | 10.874 | 14455 / 18298 |
| Box2D | 3823.5 | 3736 | 0.977 | 3475.5 | 3377 | 0.972 | 3724 / 3750.5 |
| zlib | 1840 | 1847 | 1.004 | 1807.5 | 2046.5 | 1.132 | 2012 / 2227 |
| Typescript | 21472 | 23935 | 1.115 | 24725.5 | 24803 | 1.003 | 14014 / 13900 |

Other-16 geometric mean flag/eager: cold **1.015**, warm **0.977**.

Estimated all-17 geometric mean versus QuickJS-NG: **1.133 -> 1.320 cold**,
**1.197 -> 1.347 warm** (eager to flag). These aggregate score estimates remain
subject to the same small-sample/shared-host variation.

Absolute wall scores vary considerably even in native-only cases. The fixed
instruction series below separates a repeatable cost from that score noise.
Full main/CodeLoad/page/startup/JSON/private-memory and correctness results:
[release validation](zoo-eval-tier0-validation.md).

## Fixed one-pass work

Each transformed input runs each registered benchmark once, with the original
Setup/TearDown checks and deterministic RNG reset. Warm script/runtime caches;
CPU 25, three paired instruction samples, no wall-time claims. Counts include
process setup, source/unit mapping, that one pass, and draining pending native
work. These are not Octane adaptive score iterations or steady-state counts.

| Input | Eager G instructions | Flag G instructions | Change |
| --- | ---: | ---: | ---: |
| richards | 0.066770 | 0.066784 | +0.022% |
| deltablue | 0.099821 | 0.099850 | +0.028% |
| crypto | 1.100481 | 1.100518 | +0.003% |
| raytrace | 0.401893 | 0.401904 | +0.003% |
| earley-boyer | 1.145716 | 1.145726 | +0.001% |
| regexp | 4.421664 | 4.421682 | +0.000% |
| splay | 2.166940 | 2.166952 | +0.001% |
| navier-stokes | 0.713793 | 0.713804 | +0.002% |
| pdfjs | 3.699426 | 3.699426 | +0.000% |
| mandreel | 59.305664 | 59.305674 | +0.000% |
| gbemu | 9.450249 | 9.659693 | +2.216% |
| box2d | 1.921001 | 1.921011 | +0.001% |
| typescript | 17.501044 | 17.501032 | -0.000% |
| zlib | 137.583998 | 156.958970 | +14.082% |

Twelve inputs change by at most **+0.029%**. Gameboy adds **2.216%** and zlib
**14.082%** in this one-pass series. Gameboy repeats **+2.216% / +2.216%**
when both modes share each cache in turn; its native Wasm and compiled images
are byte-identical. Its audio resampler uses a Function constructor, so this
is a real dynamic-code path. zlib flag samples span **152.793–161.168G**,
compared with eager **137.583–137.587G**: asynchronous native publication
changes how much work runs in the interpreter. No OSR replaces an active loop.

These exceptions mean that **flat or better on all other scores is not
established**. Keep the flag opt-in pending the user decision. Reducing the
heat threshold has a native-compilation tradeoff; the independent eval-only
control and its diagnostics are recorded in the validation report.

## Counterexample memory

Whole score-process least peak RSS and median minor faults, two samples. These
include script preparation and score execution. Gameboy adapts its iteration
count; zlib uses the harness's deterministic ten-iteration setting.

| Input | Cold peak MiB eager / flag | Warm peak MiB eager / flag | Cold faults eager / flag | Warm faults eager / flag |
| --- | ---: | ---: | ---: | ---: |
| Gameboy | 109.05 / 112.46 | 56.36 / 57.85 | 24178.5 / 24248.5 | 6764.5 / 7380.5 |
| zlib | 249.23 / 218.16 | 233.95 / 215.74 | 61829.5 / 69125.5 | 63460.5 / 65567.5 |

zlib's lower peak memory comes with more faults and the one-pass instruction
cost above. QuickJS peaks are **6.73 / 6.99 MiB** for zlib and **11.78 / 11.77**
for Gameboy (cold / warm). This policy does not close the memory gap there.

An earlier snapshot matrix in `target/eval-tier0/` had other-16 geometric means
**1.015 cold / 0.958 warm**. Those samples are not pooled with this build.
Raw current scores, instruction receipts, stdout/stderr, cache controls and
binary hashes: `target/eval-tier0-current/`. The measured release is retained
as `ferroscript-1fa5910c` in that directory.

The separate all-program tiering losses remain report-only:
[large-program study](zoo-tiered-losses.md).
