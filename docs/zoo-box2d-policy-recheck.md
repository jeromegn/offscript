# Box2D eval-policy recheck

Keep eval tier 0 opt-in. This follow-up changes no runtime code or defaults.
It resolves the request to investigate the cold Box2D loss in the
[policy refresh](zoo-eval-source-cache-validation.md): that loss does not
reproduce in the new samples, including the exact frozen executable.
The independently measured Gameboy and zlib promotion costs still prevent
an all-workload flatness claim.

## Execution and ownership

The published Box2D input contains no eval or Function-constructor calls.
Its two lines mentioning `Function` use `instanceof`. Diagnostic runs show
no dynamic compilation or promotion. Eager scripts keep their existing native
path when the flag is enabled; the background queue holds idle bookkeeping,
without starting a worker pool. There is no dynamic source, bytecode, pending
job or escaped eval closure to retain in this workload.

The eager and flag caches have byte-identical script Wasm (728929 bytes),
runtime Wasm (1572322 bytes), script native images (3573160 bytes) and runtime
native image (12255600 bytes). Shell and entry images also match. Thus an
interpreter-dispatch profile would not explain this particular score loss.
The diagnostic cold runs map their already prepared runtime images; runtime
native loading consumes 1.089 / 1.699 ms user CPU, with no runtime compilation.
These unquiet diagnostics are excluded from score and instruction samples.

## Equivalent fixed work

Session base `fddd50dc`. Current release SHA-256
`f3e576c8e948edf93919e2d6d706b8685b34fcefdefcf4bb7750001f5be83b51`.
The labelled main snapshot and exact published Zoo QuickJS-NG hashes are in
the [receipt](benchmarks/zoo-box2d-policy-recheck.json).

Every exact binary/configuration runs the full script untimed before sampling.
Cold copies ready runtime artifacts and leaves script/unit caches empty; warm
also primes each script. Each process gets a fresh Store. Compiler and Rayon
budgets are one. Counts use CPU 24, three interleaved repetitions, without a
wall-time claim. Scores use CPU 14 under both host measurement locks; the host
is shared. Score medians still vary substantially between visits.

Replace the final `BenchmarkSuite.RunSuites(...)` invocation with a reset RNG,
`setupBox2D()`, zero or eight `runBox2D()` calls, `tearDownBox2D()` and a completion
print. Each pair executes the same fixed work across engines. Subtract the
zero-call process's user instructions, including its ordinary compilation and
startup, from the eight-call process. Medians, billions of user instructions:

| Eight calls, setup subtracted | Eager | Eval flag | Main probe | QuickJS-NG |
| --- | ---: | ---: | ---: | ---: |
| Cold | 14.775282 | 14.774626 | 14.766491 | 10.835590 |
| Warm | 14.772604 | 14.772605 | 14.763872 | 10.835545 |

Flag/eager changes **-0.00444% cold / +0.0000084% warm**. Current eager is
**+0.060% / +0.059%** against the main snapshot. The workload still costs
about **1.36x QuickJS's instructions** in either policy. These counts establish
policy equivalence here; they do not establish a new speed optimization.

## Published adaptive score

Three interleaved runs per cell, runtime ready, original unmodified Zoo input:

| Executable | Eager cold / warm | Flag cold / warm | QuickJS cold / warm | Flag/eager cold / warm |
| --- | ---: | ---: | ---: | ---: |
| Current release | 5724 / 4817 | 5697 / 5049 | 4912 / 4255 | 0.995 / 1.048 |
| Frozen policy cohort | 5422 / 5899 | 5463 / 5802 | 4908 / 5219 | 1.008 / 0.984 |

The current main probe scores **5285 / 5021** in the first visit. The frozen
cohort is the exact `2c2b133a...` executable from the earlier refresh, measured
again in a separate visit. Its earlier cold ratio was 0.645. The new data does
not support attributing that old ratio to interpreted dynamic code. It cannot
rule out every cache, placement or scheduling effect in the older run.
Do not pool the adaptive score processes' memory with the fixed-work samples.

## Resident memory control

The first fixed-work warm samples used separate eager/flag cache files:
least peaks were **27868 / 33404 KiB** despite identical compiled artifacts.
A follow-up uses the same cache directory and files for both policies, six
interleaved processes each, CPU 28. Least peaks are **27728 / 28012 KiB**;
median process minor faults are **3022.5 / 3030**. RSS ranges are
**27728–28216 / 28012–28284 KiB**. This does not establish a retained-memory
regression from idle background bookkeeping. The separate-file discrepancy
remains a measurement limitation; no general RSS improvement is claimed.

## Required Crypto rejection recheck

The rejection's fix is already commit `a67df565`; see the
[compiler retirement study](zoo-compile-arena-retirement.md). Five new
interleaved exact-collector samples use CPU 25 with the automatic compiler
budget. Each binary primes its runtime untimed. These are whole-module Wasm
compiles, including embedded-runtime Wasm generation, separate from runtime
execution or page preparation memory.

| Crypto compile | Main snapshot | Pre-retirement frozen cohort | Current release |
| --- | ---: | ---: | ---: |
| Least peak RSS, KiB | 119040 | 115576 | 114832 |
| Median peak RSS, KiB | 121880 | 121036 | 115232 |
| RSS range, KiB | 119040–122612 | 115576–121368 | 114832–115332 |
| Median instructions | 2493833911 | 2505214770 | 2499638077 |
| Median faults | 22549 | 22824 | 23171 |
| Output bytes | 1612708 | 1612408 | 1612708 |

Current least peak is **3.53% below main**; instructions add **0.233%**, faults
**2.76%**, and output size matches. The pre-retirement control has one low RSS
sample, so this repetition establishes only **0.64%** lower least peak against
that cohort, despite **4.80%** lower median. The earlier study's 5.51% least-peak
reduction remains labelled as its own run, rather than replacing these samples.

## Checks and remaining work

The current release passes **36/36 CLI semantic cases**: nine fixtures at eager
and eval-only thresholds 0, 2 and inf. They cover direct-eval scopes, constructors,
async completion, Unicode/source caching, live roots and released units.
The focused native-caller Rust policy test passes, including actual background
publication and interpreter-only operation; State remains 768 bytes. The
encode-checked threshold-2 selection passes **12 cases / 214 interpreter entries /
27 compilations**, zero failures. The independently linked interpreter-only
selection passes **12 cases**, zero regressions and no native promotion.
No Test262 was run. No cache, layout,
allocation path, ownership protocol or unit format changes in this follow-up.

Raw drivers, commands, diagnostics and samples: `target/zoo-box2d-profile/`.
The receipt preserves counts and scores with executable identities. The earlier
all-17 policy results and CodeLoad latency/RSS study remain separate cohorts.
Keep the flag opt-in because those results do not establish flatness for every
workload; this Box2D recheck supplies no reason to change that recommendation.
