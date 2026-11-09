# Zoo performance lane

Session base `4fa1617b`. `6480a4ed` reuses the decoded source buffer across
Unicode eval text; the follow-up guard keeps scalar streaming for regularly
mixed text. Execution defaults, eval thresholds and unit formats stay unchanged.
No Test262, merges, pushes or protected-file edits.

## Current change

Every dynamic request previously discarded its ASCII-prefix work on the first
wide character, allocated a complete UTF-16 copy and another output String.
The decoder now owns one output buffer, preserves its prefix and converts the
tail directly. A bounded 32-unit density/run probe selects bulk narrowing only
when consecutive ASCII can amortize scalar boundaries; the general streaming
decoder preserves validation. No cache, retained representation or per-Store
field is added. Output UTF-8 capacity can still grow geometrically.

Final own release SHA-256:
`7aea5c6e32155466ecdbd9c09fd664650f4632a4ff5bbb4630bca704c84c7361`.
CLI **81,354,872 bytes**, **4,584 bytes / 0.0056%** above the own before build.
[Source cost, stress matrix and reproducer](zoo-eval-source-decoding.md).
[Current release validation](zoo-eval-followup-validation.md).

The final source-shape matrix includes small/large ASCII, sparse and dense
Unicode, and regular mixtures with periods 3, 4, 5, 8, 12, 16, 20 and 32.
The first bulk-only variant regressed dense text; the initial density guard
missed regular mixtures. Both were corrected before handoff. The probe and
fallback are performance choices; both validate all source units identically.
Final large sparse inputs save **38.2–46.8%** instructions, dense **5.8%**,
periodic mixtures **13.4–23.1%** against main. Large sparse/dense faults fall
**10.5–13.2%** against own before. ASCII is flat against own before; RSS has
no established reduction.

## Eval-only tier 0

Use `ferroscript run --eval-tier0 file.js` or `FERROSCRIPT_EVAL_TIER0=1`.
Supported direct/indirect eval and all Function-constructor kinds begin in the
interpreter; hot bodies use bounded background workers. Ordinary scripts keep
their selected native policy. Unsupported bodies retain the native fallback.
Strictness, scope/arguments and source reflection keep the dynamic compiler
protocol. `FERROSCRIPT_EVAL_TIER_THRESHOLD=2|32|inf|0` tunes eval heat without
selecting ordinary-script interpretation. The older global threshold retains
its global meaning. [Contract](eval-tier0-policy.md).

Primary buffer-reuse cohort, SHA `3a106bab…`, frozen as
`target/zoo-eval-followup/ferroscript-cohort-6480`. The guard-only follow-up is
measured separately. Each binary/configuration primes its runtime untimed;
cold keeps that runtime but empties unit caches, warm adds cached units.
Three repetitions, one compiler/worker. Instructions CPU 24; scores CPU 15
under both host locks. Host shared; wall scores vary substantially.

| Primary cohort | Eager cold / warm | Flag cold / warm | QuickJS cold / warm |
| --- | ---: | ---: | ---: |
| CodeLoad score | 312 / 173 | 4252 / 2320 | 20440 / 12450 |
| Fixed pair net G instructions | 5.252636 / 5.294447 | 0.237743 / 0.276561 | 0.107198 / 0.107197 |
| Page G instructions | 1.152003 / 0.343685 | 1.150415 / 0.338862 | 1.789132 / 1.789185 |
| Startup M instructions | 101.715 / 26.332 | 101.716 / 26.343 | 2.093 / 2.093 |
| JSON/template G instructions | 5.054836 / 4.955175 | 0.247362 / 0.113395 | 0.066727 / 0.066729 |

The source change saves **1.04% cold / 0.82% warm** fixed CodeLoad instructions
against the own-before flag build. Flag/eager instruction savings remain
**95.47% / 94.78%**; CodeLoad still uses **2.22x / 2.58x QuickJS** instructions.
Scores improve **13.63x / 13.41x** against eager, but cannot establish an
isolated decoder wall-time gain. Do not pool adaptive-score and fixed-work RSS.

Page faults **11376/9600 -> 11386/9593**, drained private MiB
**62.398/69.605 -> 61.953/69.641**, and startup establish no policy-related
memory improvement. Private smaps sampling was rerun without overlapping own
CLI workloads: concurrent executable mappings change private-clean counts.
No small-script RSS reduction is claimed.

Six fresh Zoo instruction controls are within **0.003%** of own before, with
largest measured increase **0.00015%**. All twelve setup/run Wasm artifacts
match byte-for-byte. Main probe **3759cba8** comparisons also include integrated
runtime work; the source change is isolated against the own before binary.
The final guard reproduces all twelve artifacts and rechecks CodeLoad at
**0.237589 / 0.276369G** cold/warm, **1.10% / 0.89%** below own before.

Correctness: two focused Rust checks; six whole-module JS runs; 32 final CLI
cases at eager and eval-only 0/2/inf. Linked corpora pass **10 cases each**:
encode-checked threshold 2 **124 entries / 13 compilations**, inf **2374 / 0**.
An earlier full library run passed **468 tests**, 22 ignored. No Test262 run.

## Policy decision and remaining costs

The earlier complete all-17 study finished every score. Other-16 flag/eager
geometric means were **1.015 cold / 0.977 warm**; all-other-workload flatness
was not established. Fixed Gameboy added **2.216%**, zlib **14.082%**.
Three repeated zlib controls were **137.594G eager / 165.334G background /
131.139G synchronous**; the synchronous latency tradeoff remains unmeasured.
Lowering heat from 1000 to 32 increased fixed CodeLoad from **0.278G to 0.420G**
without helping Gameboy. Active frames have no OSR. Keep eval tier 0 opt-in.
[All scores](zoo-eval-tier0-results.md), [prior release study](zoo-eval-tier0-validation.md).

Remaining source costs: guest UTF-16 staging, host conversion/hash before a
linked-cache hit, output capacity, parsing, bytecode/dispatch, native fallbacks
and promotion. The large cached ASCII control still costs about 2.25G for 64
evals. Checking the existing cache before UTF-8 materialization is a supported
next investigation; key encoding and scope/flag compatibility need coverage.
The change does not alter bounded expression-cache, worker-queue or dynamic-unit
lifetimes; escaped closures retain their source/scope as required.

## Earlier standing deliverables

zlib is finite; its initial 90-second timeout was insufficient. Fused integer
element reads in `99b19663` saved **3.80%** steady instructions and **5.14%**
faults versus its session baseline; scores **1296 -> 1431**, QuickJS **2246**.
[Detailed study](zoo-zlib-int32.md).

Native-only lazy eval (`FERROSCRIPT_LAZY_EVAL=1 FERROSCRIPT_LAZY_BATCH_BYTES=1`)
scored **364 -> 524**, QuickJS **19648**; it cannot close the gap.
[Native-lazy study](zoo-eval-release.md).

Report-only large-program tiering ratios: **0.576 Box2D, 0.567 Gameboy,
0.552 MandreelLatency, 0.616 PdfJS**. Dispatch, next-entry promotion, worker
competition and no OSR explain the limitations. No script-default change.
[Evidence](zoo-tiered-losses.md).
