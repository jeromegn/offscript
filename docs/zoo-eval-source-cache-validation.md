# Eval-only policy refresh after source-cache probes

Keep `--eval-tier0` opt-in. The source-cache optimization is commit `3e3c9235`;
it does not change policy, thresholds or ordinary-script compilation. Its own
before/after instruction controls and correctness checks are in the
[source-cache study](zoo-eval-source-cache.md). This report refreshes the
already implemented policy on the same frozen release.
The later [whole-module compiler fix](zoo-compile-arena-retirement.md) is measured
separately; this report's scores retain the labelled source-cache cohort.

All binaries/configurations prepare their runtimes untimed. Cold empties script
unit caches while keeping runtime files; warm adds script units. One compiler
and one worker. Exact published Zoo QuickJS-NG. Scores and latency use CPU 15
under both host locks; the host is shared. Peak RSS is the least process peak;
scores and latency are medians of three. Other-16 scores below use one pair per
visit and are a smoke comparison, not a stable performance estimate.

## CodeLoad and first use

| Final CodeLoad | Eager cold / warm | Eval tier 0 cold / warm | QuickJS cold / warm |
| --- | ---: | ---: | ---: |
| Score | 323 / 321 | 3390 / 3475 | 16827 / 18555 |
| Peak MiB | 133.19 / 129.29 | 96.39 / 93.95 | 71.77 / 76.54 |
| Process minor faults | 77832 / 84060 | 16171 / 16269 | 19663 / 20538 |

The policy scores **10.50x / 10.83x eager**, but remains **0.201x / 0.187x
QuickJS**. Adaptive score processes execute different iteration counts; their
memory samples must not be pooled with the fixed one-pair instruction study.
Against own before, the cache change moves eager scores **322 -> 323 / 316 ->
321**, flag **3415 -> 3390 / 3404 -> 3475**. It establishes no CodeLoad wall or
memory gain of its own.

Final first-use medians, milliseconds (Date.now resolution):

| Operation | Eager cold / warm | Flag cold / warm |
| --- | ---: | ---: |
| Create unused 350-operation eval function | 35 / 45 | 3 / 11 |
| First invocation of that eval function | 0 / 0 | 0 / 0 |
| Create unused Function body | 29 / 31 | 0 / 0 |
| First invocation of that Function | 0 / 0 | 1 / 1 |
| First Closure load | 35 / 45 | 9 / 17 |
| First jQuery load | 527 / 524 | 24 / 24 |

All results agree. These measure the policy tradeoff rather than attributing
small timing differences to source hashing. Bodies that become hot still pay
promotion; an already running interpreter frame has no OSR.

## Page, startup and private memory

The primary receipt records three-run instruction/fault/RSS controls for page,
startup and JSON/template eval, with exact before, final, main and QuickJS
binaries. Page and startup instruction counts are flat. The fixed CodeLoad
flag's unique-source miss overhead is **0.039% cold / 0.068% warm**; JSON/template
adds **0.12% / 0.16%**. Repeated source is the optimization's target.

Page smaps use dedicated executable copies with their own untimed full-page
prime. Runtime-native marks in cold samples are **0.869–0.914 ms**, confirming
ready runtime images. Copying a different executable's runtime seed initially
missed its cache identity; those unprimed diagnostic samples are excluded and
retained only under `target/zoo-eval-key/final/unprimed-private/`.

Median drained **private MiB**, Private_Clean + Private_Dirty:

| Page | Own before cold / warm | Final cold / warm |
| --- | ---: | ---: |
| Eager eval | 61.230 / 68.469 | 61.445 / 68.652 |
| Eval tier 0 | 61.066 / 68.562 | 61.789 / 69.000 |

All deltas are below 1 MiB. No resident-memory improvement is established.
The microcase instruction gains do not remove guest staging, miss parsing,
interpreter dispatch, promoted native code or source retained by live closures.

## Other 16 scores

One cold and one warm score per binary/configuration, all completed. These
are point measurements on a shared host; the two repeated controls follow.

| Score | Eager cold / warm | Flag cold / warm | QuickJS cold / warm | Flag/eager cold / warm |
| --- | ---: | ---: | ---: | ---: |
| Box2D | 2061 / 5159 | 1313 / 5130 | 1433 / 4784 | 0.637 / 0.994 |
| Crypto | 2504 / 2611 | 2536 / 2600 | 1158 / 1201 | 1.013 / 0.996 |
| DeltaBlue | 1942 / 2019 | 1968 / 1986 | 1134 / 1166 | 1.013 / 0.984 |
| EarleyBoyer | 6034 / 6302 | 6084 / 6452 | 2405 / 2373 | 1.008 / 1.024 |
| Gameboy | 8039 / 7371 | 7983 / 7209 | 7667 / 7725 | 0.993 / 0.978 |
| Mandreel | 1073 / 1193 | 1078 / 1184 | 868 / 895 | 1.005 / 0.992 |
| MandreelLatency | 8028 / 8777 | 8364 / 8855 | 5484 / 5770 | 1.042 / 1.009 |
| NavierStokes | 5808 / 5759 | 5808 / 5742 | 1741 / 1817 | 1.000 / 0.997 |
| PdfJS | 8076 / 7714 | 8165 / 7656 | 5662 / 5503 | 1.011 / 0.992 |
| RayTrace | 3964 / 3998 | 4095 / 3895 | 2389 / 2401 | 1.033 / 0.974 |
| RegExp | 838 / 840 | 838 / 847 | 384 / 388 | 1.000 / 1.008 |
| Richards | 2063 / 2105 | 2076 / 2155 | 1174 / 1233 | 1.006 / 1.024 |
| Splay | 7359 / 7513 | 6772 / 7489 | 3520 / 3561 | 0.920 / 0.997 |
| SplayLatency | 5978 / 5276 | 5754 / 6042 | 11119 / 11110 | 0.963 / 1.145 |
| Typescript | 26339 / 25593 | 23891 / 24021 | 14242 / 14960 | 0.907 / 0.939 |
| zlib | 2029 / 2232 | 2065 / 2486 | 1936 / 2142 | 1.018 / 1.114 |

The initial point geometric mean is **0.967 cold / 1.009 warm**.
Box2D's QuickJS score changed sharply between the first cold/warm samples,
so Box2D and TypeScript received two additional interleaved repetitions.
Three-run medians, including the original point:

| Repeated control | Eager cold / warm | Flag cold / warm | QuickJS cold / warm | Flag/eager cold / warm |
| --- | ---: | ---: | ---: | ---: |
| Box2D | 2061 / 5159 | 1329 / 4836 | 1824 / 4784 | 0.645 / 0.937 |
| Typescript | 22424 / 22484 | 22652 / 23174 | 12065 / 12465 | 1.010 / 1.031 |

Replacing those two point scores with their three-run medians gives a
flag/eager geometric mean of **0.975 cold / 1.011 warm**.
The cold Box2D loss persists in these repetitions; its dynamic path needs
profiling before a broader rollout. TypeScript's initial loss does not
reproduce in the three-run medians.
The later [Box2D recheck](zoo-box2d-policy-recheck.md) repeats the exact frozen
executable near parity and finds no eval/Function construction in this input.
Equivalent fixed-work counts are flat across policies. The old cold ratio
therefore remains a historical measurement, without an established causal
link to dynamic interpretation.
Neither the point sweep nor these partial repeats establishes that every
workload is flat or better. The earlier repeated fixed-work study found
Gameboy +2.216% instructions and zlib +14.082%, with asynchronous promotion
and no OSR. Keep eval tier 0 opt-in; this source-cache change does not resolve
that tradeoff or supply a reason to change defaults.

[Additional machine receipt](benchmarks/zoo-eval-source-cache-validation.json)
includes every point, the repeated controls and primed private-memory samples.
Raw score and diagnostic files remain under `target/zoo-eval-key/final/`.
