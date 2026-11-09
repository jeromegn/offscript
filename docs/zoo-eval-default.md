# Dynamic-code tier 0 default

The user approved this dynamic-only default on 2026-11-09 at 06:53 EST,
communicated by the integrator note and the updated standing brief. This
supersedes the earlier instruction to keep the experiment opt-in. Ordinary
scripts retain their eager compilation policy.

Supported direct/indirect eval and Function, AsyncFunction, GeneratorFunction
and AsyncGeneratorFunction bodies start in tier 0. The CLI uses existing managed
workers when hot. Embedding hosts can configure their own queue/workers after
`enable_dynamic`, or use `FERROSCRIPT_TIER_ASYNC=1` for automatic workers. The
existing synchronous promotion is retained when a host has no workers. Unsupported shapes and unindexed configurations retain their
native fallback. Thresholds, source reflection, scope/arguments, strictness,
cache bounds and worker lifetimes retain the existing protocol.

Opt out with `FERROSCRIPT_EVAL_TIER0=0` or `run --no-eval-tier0`. An explicit
`--eval-tier0` selects interpreter-first code even with the environment opt-out.
Embedders get the same default and can call `set_eval_tier0_enabled(false)` for
future Stores. Existing Stores keep their policy. `set_eval_tier0()` remains an
explicit enable for compatibility. `FERROSCRIPT_EVAL_TIER_THRESHOLD=0` continues
to select eager dynamic code; global script tiering still keeps its own policy.

The process override uses the same one-byte atomic storage, adding an explicit
off state. Environment/default selection is cached once per process. No per-eval
conversion, cache, payload copy, Store field or new root is added. An explicit
Store policy can replace its eval-only threshold; an already tiered ordinary
script keeps its global policy. The unit format remains v19.

The prior [unsigned-coercion study](zoo-tier0-uint32.md) is a frozen pre-decision
cohort. Default-selection validation is recorded separately here.

## Correctness and compatibility

Release CLI trace/result checks pass default interpretation, environment=0,
CLI opt-out overriding environment=1, explicit enable overriding environment=0,
and last CLI switch wins. The native-caller policy test checks the embedding
default before overriding it to 2/inf; ordinary script threshold stays unchanged.

Full library suite: **474 passed**, 22 ignored, zero failures. The initial
patch auto-enabled embedding workers and conflicted with existing explicit
queue setup and synchronous promotion tests. This is corrected by preserving
default embedding hosts' setup window and existing explicit-enable behavior.
The native import-cache test explicitly selects its native path; the expression
test now covers dynamic interpretation under ordinary-script eager policy.

Encode-checked threshold 2: **8 cases / 107 entries / 42 compilations**.
Independently linked infinity: **8 cases / 880 entries / no compilations**.
All twelve ordinary Zoo Wasm artifacts are byte-identical to the frozen prior
release, confirming unchanged ordinary-script code generation and output size.
No Test262 was run. State layout remains unchanged (test State: 768 bytes).

## Method

Release candidate from this worktree, frozen prior source `d7e5f6fe`/`add5ab3d`,
and exact published Zoo QuickJS-NG. Every exact binary/configuration primes its
runtime and shared engines untimed. Cold keeps runtime images but empties units;
warm adds cached units. One compiler and worker. Counts CPU24; scores and wall
CPU15 under both host locks; RSS CPU28, private snapshots CPU26. Host shared.
Instruction medians and targeted scores use three interleaved repetitions; the
all-17 sweep uses one point each, and startup wall seven. RSS is standalone
spawnrss, not a perf collector's peak. Private memory uses isolated executable
and cache copies with their own untimed prime. Raw drivers/logs and frozen
candidate: `target/zoo-eval-default/`.

## Instructions and startup

G user instructions, medians. CodeLoad subtracts setup from one fixed
Closure+jQuery pair. Other rows include preparation. Main-probe controls are
retained separately in the receipt.

| Workload / visit | Prior native | New opt-out | New default | QuickJS |
| --- | ---: | ---: | ---: | ---: |
| CodeLoad cold | 5.297268 | 5.289719 | 0.236879 | 0.107198 |
| CodeLoad warm | 5.335143 | 5.327265 | 0.275460 | 0.107200 |
| print(0) cold | 0.101853 | 0.101835 | 0.101859 | 0.002095 |
| print(0) warm | 0.026392 | 0.026395 | 0.026406 | 0.002095 |
| Page cold | 1.152930 | 1.152598 | 1.152615 | 1.787733 |
| Page warm | 0.342342 | 0.342342 | 0.342324 | 1.787743 |
| JSON/template cold | 5.068359 | 5.065155 | 0.244339 | 0.066733 |
| JSON/template warm | 4.965747 | 4.962253 | 0.110207 | 0.066734 |

Against the frozen prior default, page instructions change **-0.027% cold /
-0.005% warm**, startup **+0.006% / +0.053%**. Page uses the existing `--tiered`
workload policy; ordinary scripts otherwise keep native preparation. These
controls establish no material page/startup regression. CodeLoad instructions
fall **95.5% cold / 94.8% warm** against the new native opt-out, while still
remaining about 2.2x / 2.6x QuickJS.

Startup wall medians, ms, including spawnrss/taskset/exec overhead:

| Visit | Prior native | New opt-out | New default | QuickJS |
| --- | ---: | ---: | ---: | ---: |
| cold | 19.211 | 19.096 | 19.129 | 2.006 |
| warm | 5.802 | 5.499 | 5.459 | 1.740 |

## Scores

One cold point per published score, all 17 complete. Values vary sharply even
between native controls with unchanged generated Wasm; do not assign causal
gains/losses to this noisy point sweep.

| Score | Prior native | New opt-out | New default | QuickJS |
| --- | ---: | ---: | ---: | ---: |
| Richards | 204 | 335 | 758 | 306 |
| DeltaBlue | 527 | 520 | 852 | 574 |
| Crypto | 1217 | 964 | 1018 | 580 |
| RayTrace | 3006 | 2794 | 3243 | 2117 |
| EarleyBoyer | 6034 | 5952 | 4045 | 1914 |
| RegExp | 787 | 807 | 785 | 338 |
| Splay | 3732 | 3069 | 5100 | 2771 |
| SplayLatency | 3822 | 3536 | 5149 | 5501 |
| NavierStokes | 1962 | 1217 | 1186 | 689 |
| PdfJS | 7099 | 6402 | 7037 | 5114 |
| Mandreel | 1091 | 944 | 1082 | 928 |
| MandreelLatency | 8028 | 7081 | 7964 | 5627 |
| Gameboy | 8126 | 8202 | 7451 | 8001 |
| CodeLoad | 356 | 357 | 3774 | 19054 |
| Box2D | 5659 | 5665 | 5580 | 4661 |
| zlib | 2084 | 2254 | 2675 | 2251 |
| Typescript | 27931 | 27432 | 27509 | 15568 |

Repeated warm controls, three interleaved medians:

| Score | Prior native | New opt-out | New default | QuickJS |
| --- | ---: | ---: | ---: | ---: |
| CodeLoad | 391 | 364 | 4464 | 22587 |
| Gameboy | 8799 | 8814 | 8705 | 8202 |
| EarleyBoyer | 7322 | 7341 | 7377 | 3104 |

CodeLoad improves **10.6x cold / 12.3x warm** against the current native
opt-out. Gameboy's initial -9.2% point becomes **-1.2%** in the repeated warm
medians, consistent with the existing policy cost. EarleyBoyer's initial -32%
point does not reproduce. The sweep and two repeats do not establish every
other score is flat or better. No whole-program tiering default changed.

## Actual memory

Standalone fixed-work samples: least peak MiB / median process minor faults.
These are separate from adaptive score processes, which run different iteration
counts and whose peaks are preserved in the receipt.

| Workload / visit | Prior native | New opt-out | New default | QuickJS |
| --- | ---: | ---: | ---: | ---: |
| CodeLoad cold | 101.45 / 18546 | 97.81 / 18330 | 58.96 / 6817 | 4.76 / 647 |
| CodeLoad warm | 100.28 / 18239 | 96.59 / 18155 | 54.79 / 6125 | 4.74 / 647 |
| print(0) warm | 16.45 / 1206 | 15.96 / 1212 | 16.24 / 1212 | 3.01 / 239 |
| Page cold | 64.16 / 11392 | 63.46 / 11388 | 63.80 / 11394 | 31.23 / 7888 |
| Page warm | 71.29 / 9666 | 70.48 / 9657 | 70.93 / 9673 | 31.42 / 7891 |

Drained page private MiB, Private_Clean + Private_Dirty medians:

| Visit | Prior native | New opt-out | New default |
| --- | ---: | ---: | ---: |
| cold | 61.656 | 62.715 | 62.234 |
| warm | 68.684 | 69.168 | 69.086 |

The new default differs from prior page private memory by **+0.58 MiB cold /
+0.40 MiB warm**; this does not establish a retained-memory regression. Fixed
CodeLoad peaks fall from **97.81 -> 58.96 MiB cold** and **96.59 -> 54.79 warm**
against the current native opt-out. Startup and page are effectively flat; no
general resident-memory reduction is claimed.

Completed request cleanup, bounded expression/source reuse and queue limits
are unchanged. Remaining costs include source staging/parsing on misses, eager
bytecode for cold functions, interpreter dispatch, native fallback/promotion,
surviving source/closures, compiler working sets and fixed runtime/native code.
There is no OSR. CodeLoad remains behind QuickJS and Gameboy retains a small
cost; the user approved this default with an explicit native opt-out.

[Machine receipt](benchmarks/zoo-eval-default.json). Earlier opt-in score and
first-call measurements remain separately labelled in the prior study.
