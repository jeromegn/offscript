# Unsigned literal-zero coercion in tier 0

This is the frozen opt-in study from commits `d7e5f6fe` / `add5ab3d`, before
the user approved the dynamic-only default at 06:53 EST. Its policy
recommendation is historical; see [default validation](zoo-eval-default.md).

Eval tier 0 remains opt-in. Ordinary scripts and all policy defaults retain
the existing behavior. This follow-up extends the earlier signed-coercion
optimization to `value >>> 0`, common in the Zoo zlib asm.js source (618 sites).

## Cost and semantics

One accumulator opcode replaces a temporary register store, a numeric zero
and the binary shift: three dispatches become one and bytecode shrinks by
14 bytes per site. The Number branch uses the existing modulo-32-bit helper,
then an unsigned conversion. It compares IEEE bits before reusing an unchanged
primitive Number; negative zero still becomes positive zero. Other values call
the original unsigned-shift helper, retaining ToNumeric effects and exceptions.
Only a literal numeric zero, optionally parenthesized, qualifies. Computed RHS
expressions and nonzero shifts retain their existing evaluation and conversion
order. Function source text is unchanged.

No new cache, persistent field, wrapper, source copy or GC root is added.
Number allocation behavior matches the existing helper. Fixed interpreter code
increases, while admitted bytecode and temporary-register use can decrease.
Lazy unit identity advances from v18 to v19 for the new opcode.
The CLI grows 1,136 bytes (0.0014%) against the matched before binary.
The shared runtime Wasm grows 88 bytes and its manifest 8 bytes. The serialized
runtime file and mapped `.text` span stay at 12,259,920 / 8,577,024 bytes
(page-aligned sections). Lower dispatch work is not a resident-memory claim.

## Validation

- Whole-module fixture: default and unoptimized configurations, 2/2 pass.
- Native-caller eval-only policy test: thresholds 2 and infinity, including
  source reflection, scope/arguments, all constructors and actual worker promotion.
- Encode-checked threshold-2 selection: 8 cases, 107 interpreter entries,
  42 compilations, zero failures.
- Independently linked infinity selection: 8 cases, 880 interpreter entries,
  zero compilations or failures.
- The new fixture checks numeric boundaries, positive/negative zero,
  coercion order and hints, throwing objects, BigInt/Symbol errors, computed
  RHS effects, nonzero/modulo shifts, source reflection and suspension.

No Test262 was run. Existing policy and all-17 studies remain separately labelled
in [source-cache validation](zoo-eval-source-cache-validation.md) and
[the earlier signed-coercion study](zoo-tier0-int32.md).

## Measurement method

Own before is rebuilt from `ae5a4d5c`; the candidate changes only this opcode,
its admission, cache identity and regression coverage. Main is the labelled
`ferroscript-main-7f7a0309` probe. Every exact binary/configuration primes its
runtime untimed. Cold retains runtime files and removes script units; warm also
primes units. One compiler and worker. Instructions are the primary speed
metric. Counts use CPU24, zlib controls CPU25, standalone RSS CPU28 and private
snapshots CPU26. Scores/first-use latency use CPU14 under both host locks. The
host is shared. Counts/scores use medians of three interleaved samples; standalone
RSS uses the least process peak, without a perf collector. Adaptive score-process
memory and fixed-work memory describe different iteration counts.

Raw commands, drivers, frozen before binary, receipts and logs are under
`target/zoo-eval-followup/`. The final machine receipt links those cohorts.

## Fixed-work instructions

G user instructions; CodeLoad subtracts a setup-only process from one fixed
Closure+jQuery pair. Other rows include preparation. Main and QuickJS controls
are preserved in the receipt.

| Flag workload | Before cold / warm | After cold / warm | Warm change |
| --- | ---: | ---: | ---: |
| Fractional coercion loop | 0.278814 / 0.200505 | 0.266746 / 0.188406 | -6.034% |
| Integer coercion loop | 0.318993 / 0.231245 | 0.305324 / 0.217607 | -5.897% |
| CodeLoad pair | 0.237504 / 0.276245 | 0.237515 / 0.276250 | +0.002% |
| print(0) | 0.101804 / 0.026436 | 0.101830 / 0.026438 | +0.006% |
| Page | 1.152525 / 0.342304 | 1.152747 / 0.342400 | +0.028% |
| JSON/template eval | 0.244396 / 0.110198 | 0.244389 / 0.110214 | +0.014% |

Warm Gameboy is 9.297222 -> 9.298735G
(+0.016%). Its existing flag/eager penalty remains about 2.4%.

| Fixed zlib | Before G | After G | Change |
| --- | ---: | ---: | ---: |
| Eager | 133.090387 | 133.088707 | -0.001% |
| Normal background | 152.346199 | 155.470086 | +2.051% |
| Synchronous | 125.670919 | 125.585016 | -0.068% |
| Deterministic worker | 129.978849 | 129.814427 | -0.126% |

The normal-background median increases in this visit. Its ranges overlap
and the amount of interpreted work depends on publication timing. This is an
observed result, not a controlled causal regression or gain. Synchronous and
deterministic controls establish smaller repeatable savings. No OSR or
scheduling policy changes. The strong local evidence is the 6% coercion-loop
instruction saving, not a general zlib throughput improvement.

All twelve ordinary Zoo setup/run Wasm artifacts are byte-identical to before.
Two paired gate-style instruction repetitions stay within 0.008% of before.
No ordinary Zoo output-size growth. These controls do not prove all interpreted
workloads improve.

## Resident memory and faults

Standalone fixed-work samples, least peak MiB / median process minor faults:

| Workload | Before flag | After flag | After eager | QuickJS |
| --- | ---: | ---: | ---: | ---: |
| CodeLoad cold | 61.96 / 6730 | 61.80 / 6775 | 101.80 / 18707 | 4.69 / 648 |
| CodeLoad warm | 57.82 / 6090 | 59.57 / 5995 | 102.95 / 18214 | 4.76 / 648 |
| Page cold | 66.35 / 11333 | 66.02 / 11345 | 65.80 / 11351 | 31.43 / 7890 |
| Page warm | 73.66 / 9599 | 74.99 / 9534 | 75.20 / 9524 | 31.22 / 7892 |
| zlib warm | 220.67 / 58101 | 218.37 / 60479 | 236.55 / 62022 | 5.96 / 1150 |

Page uses `--tiered`; eager/flag labels refer only to the eval policy.
Drained page private memory (Private_Clean + Private_Dirty), median MiB:

| Visit | Before eager / flag | After eager / flag |
| --- | ---: | ---: |
| cold | 62.516 / 62.652 | 62.355 / 62.738 |
| warm | 70.266 / 70.098 | 69.766 / 70.055 |

The initial warm startup cohort appeared about 4 MiB higher after the change.
Its runtime file mapping had 6 MiB FilePmdMapped; anonymous memory differed by
only 12 KiB. Per-process THP disable removed PMD mappings but did not remove
the file-residency difference. Three fresh, byte-identical runtime artifact
copies per binary (each runtime/unit primed untimed; nine process samples per
binary) instead give least startup peaks **16.38 -> 16.47 MiB**, faults
**1207 -> 1206**, no huge file mappings and flat anonymous memory. The initial
startup delta is cache-file residency sensitivity, not evidence of new retained
heap. Those original samples remain in the receipt, separately labelled.

No general resident-memory reduction is established. A zlib diagnostic prime
reports 129.88 MiB logical linear memory but 2.03 MiB resident; drained process
memory is 25.7 MiB anonymous + 39.2 MiB file-backed, below its 224.8 MiB peak.
That distinguishes capacity, final residency and temporary peak; it does not
by itself attribute every peak allocation. Source staging, parsing on misses,
bytecode dispatch, native fallback/promotion, surviving source/closures and
compiler/runtime working sets remain costs.

## Current policy instructions

G user instructions in the current candidate:

| Workload | Eager cold / warm | Flag cold / warm | QuickJS cold / warm |
| --- | ---: | ---: | ---: |
| CodeLoad pair | 5.294683 / 5.335281 | 0.237515 / 0.276250 | 0.107196 / 0.107195 |
| print(0) | 0.101788 / 0.026425 | 0.101830 / 0.026438 | 0.002093 / 0.002094 |
| Page | 1.147817 / 0.342367 | 1.152747 / 0.342400 | 1.787761 / 1.787735 |
| JSON/template eval | 5.064369 / 4.964252 | 0.244389 / 0.110214 | 0.066732 / 0.066733 |

CodeLoad flag/eager instructions fall about 95%, but flag work remains
2.22x / 2.58x QuickJS cold / warm. This is the existing policy benefit;
the unsigned opcode itself leaves CodeLoad fixed work effectively flat.

## Adaptive scores and first use

This is a new visit, separate from the earlier policy and signed-coercion
cohorts. Exact published Zoo inputs and QuickJS-NG, three interleaved samples,
locked CPU14; the host is shared. Fixed-work counts above isolate the opcode
more closely than these adaptive clock-based scores.

| Score / visit | Before eager / flag | After eager / flag | QuickJS |
| --- | ---: | ---: | ---: |
| CodeLoad cold | 338 / 3537 | 317 / 3323 | 17996 |
| CodeLoad warm | 273 / 3067 | 329 / 4063 | 20296 |
| zlib warm | 1754 / 1973 | 1846 / 2420 | 2191 |

Whole adaptive CodeLoad score processes, least peak MiB / median minor faults:

| Visit | Before eager | Before flag | After eager | After flag | QuickJS |
| --- | ---: | ---: | ---: | ---: | ---: |
| cold | 128.05 / 82365 | 93.81 / 17213 | 127.19 / 88868 | 88.16 / 15980 | 62.53 / 19692 |
| warm | 129.79 / 84392 | 90.36 / 14980 | 130.03 / 88709 | 93.20 / 17232 | 66.55 / 22937 |

The score ranges are retained in the receipt. They do not establish a causal
score improvement from this opcode: CodeLoad fixed work is flat, and normal
zlib publication changes the work split. The flag still substantially improves
CodeLoad over eager compilation while trailing QuickJS. Whole adaptive score
RSS reflects different iteration counts and is retained separately from fixed
one-pair samples.

First-use medians, milliseconds from Date.now (zero is below clock resolution):

| Operation / visit | Before eager / flag | After eager / flag | QuickJS |
| --- | ---: | ---: | ---: |
| Eval function creation, cold | 100 / 12 | 86 / 10 | 3 |
| Eval first call, cold | 0 / 0 | 0 / 0 | 0 |
| Function creation, cold | 113 / 1 | 100 / 2 | 0 |
| Function first call, cold | 0 / 1 | 0 / 1 | 0 |
| First Closure load, cold | 79 / 32 | 179 / 30 | 3 |
| First jQuery load, cold | 2041 / 84 | 3018 / 89 | 31 |
| Eval function creation, warm | 41 / 10 | 42 / 10 | 0 |
| Eval first call, warm | 0 / 0 | 0 / 0 | 0 |
| Function creation, warm | 27 / 1 | 28 / 0 | 1 |
| Function first call, warm | 0 / 1 | 0 / 1 | 0 |
| First Closure load, warm | 45 / 16 | 44 / 16 | 1 |
| First jQuery load, warm | 500 / 22 | 499 / 23 | 9 |

All first-use scripts complete with matching result checks. Hot bodies still
pay promotion; an active interpreter frame has no OSR. The existing all-17
score sweep remains separately labelled in the policy study, and the current
Gameboy fixed-work and ordinary Zoo controls do not prove every other score
is flat or better.

CLI startup wall medians in ms, seven interleaved processes per cell, CPU14
under both host locks. The clock includes the spawnrss/taskset/exec harness.
Runtime artifacts are prepared untimed; cold empties units and warm adds units.

| Visit | Before eager / flag | After eager / flag | QuickJS |
| --- | ---: | ---: | ---: |
| cold | 19.474 / 21.014 | 19.682 / 20.800 | 2.444 |
| warm | 7.558 / 7.946 | 7.618 / 7.732 | 2.552 |

An initial startup attempt hard-linked runtime artifacts. The private-cache
link-count check rejected them, so those samples compiled the runtime and are
excluded in full. Final trials use private 0600 copies and ready native images;
all final startup samples take less than 31 ms. A separate elapsed job cap
interrupted an unfinished zlib score sample. The completed sample matrix was
resumed from missing cells; the interrupted raw output is separately retained
and excluded. The receipt records both exclusions.

## Policy recommendation

Keep `--eval-tier0` opt-in. The existing complete policy study already records
all 17 scores, cold/warm CodeLoad and first-use latency; this opcode does not
resolve the Gameboy penalty, schedule-sensitive zlib startup or CodeLoad gap.
The report-only large-program tiering analysis remains in
[tiered losses](zoo-tiered-losses.md). No default change is justified.

[Machine receipt](benchmarks/zoo-tier0-uint32.json).
