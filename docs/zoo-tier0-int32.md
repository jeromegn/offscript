# Literal-zero coercion in tier 0

Eval tier 0 remains opt-in; ordinary eager scripts retain their policy. Commits
`1b5c1748` and `f48ae340` reduce interpreter work in `value | 0`.

## Cost and correctness

The emitter replaces a temporary-register store, numeric zero and binary OR
with one accumulator opcode: 14 fewer bytecode bytes and three dispatches become
one. Only a literal zero, optionally parenthesized, qualifies. Computed RHS
effects still precede coercion. Other values retain the existing bitwise fallback,
including BigInt mixing, Symbols and observable/throwing conversion.

The Number case uses the existing ToInt32 implementation and preserves the
existing helper's reuse of an unchanged primitive Number box. IEEE-bit comparison
keeps negative zero distinct, producing positive zero when required. The initial
opcode always boxed its result; the follow-up removes that avoidable cost.
This preserves the original helper allocation behaviour; the allocation saving
relative to the intermediate opcode applies to large already-int32 values.
Existing small
Number pooling means this is not one allocation saved for every operand.

No persistent state, cache, map, wrapper, payload copy, new GC root or layout
field is added. Sources remain unchanged for reflection. The existing register
counter is scratch space; temporary-register use can decrease. Unit identity
advances to v18 for the new opcode. Code/data capacity, source retention and
native compiler working sets remain costs. Lower traffic does not prove lower RSS.

## Final release instructions

Exact own binaries and labelled main controls; runtime/configuration primed
untimed. Cold removes units while keeping runtime artifacts; warm also primes
units. One compiler and worker. Counts CPU24; synchronous/deterministic controls
CPU25. Three interleaved repetitions. Host shared; no unquiet wall/CPU times
are used as speed evidence. CodeLoad subtracts setup-only from one fixed
Closure+jQuery pair. Other rows include preparation. G instructions:

| Flag workload | Before | Final | Change |
| --- | ---: | ---: | ---: |
| Fractional loop, cold | 0.280441 | 0.265558 | -5.31% |
| Fractional loop, warm | 0.202189 | 0.187186 | -7.42% |
| Integer loop, cold | 0.317824 | 0.300856 | -5.34% |
| Integer loop, warm | 0.231699 | 0.214690 | -7.34% |
| CodeLoad, cold | 0.237762 | 0.237227 | -0.23% |
| CodeLoad, warm | 0.276428 | 0.275697 | -0.26% |
| Gameboy, warm | 9.299820 | 9.298193 | -0.02% |
| zlib, normal background | 159.880808 | 156.054271 | -2.39% |
| zlib, synchronous | 126.325901 | 125.667716 | -0.52% |
| zlib, deterministic worker | 131.109354 | 129.975631 | -0.86% |

Normal-background zlib is schedule-sensitive: publication changes interpreted
work, including under host contention. Its median is an observation, not an
isolated causal gain. Synchronous/deterministic controls establish smaller
repeatable savings. Active frames cannot switch to native code (no OSR).
The earlier instruction-sampled profile put 11.34% of self samples in the
background interpreter loop versus 2.85% synchronous; approximate attribution.

All twelve ordinary Zoo setup/run Wasm artifacts are byte-identical to the
before binary after the final correction. The initial six gate-style instruction
pairs had a largest increase of 0.00056% and decrease of 0.00657%; setup subtracted.
They do not establish that every interpreter-heavy workload improves.

## Warm Zoo scores

CPU15 under both host locks, exact published Zoo QuickJS-NG, three interleaved
repetitions, runtimes/units primed untimed. Median scores; host shared.

| Score | Before flag | Final flag | Final eager | QuickJS |
| --- | ---: | ---: | ---: | ---: |
| CodeLoad | 2461 | 2353 | not repeated | 12500 |
| zlib | 2402 | 2358 | not repeated | 2122 |

The additional final eager score control could not acquire a quiet CPU and was
cancelled without timed samples. Matched final eager instructions are retained;
earlier eager scores remain labelled in the prior policy study. Matched eager
CodeLoad is 5.300927 -> 5.294080G instructions (three repetitions).
Score ranges are retained in the receipt; noisy score deltas are not assigned
to the opcode. Initial opcode score samples are explicitly historical and are
not pooled with the corrected implementation. The prior all-17 policy sweep,
first-call latency and report-only large-program tiering results remain in
[source-cache validation](zoo-eval-source-cache-validation.md) and
[tiered-loss study](zoo-tiered-losses.md). No fresh all-17 flatness claim.

## Actual memory and remaining costs

Standalone peak RSS uses spawnrss, without a perf collector. Least peak MiB
and median process faults, three fixed-work repetitions, each runtime ready:

| Final workload | Eager MiB / faults | Flag MiB / faults | QuickJS MiB / faults |
| --- | ---: | ---: | ---: |
| CodeLoad cold | 91.06 / 18778 | 60.89 / 6767 | 4.75 / 650 |
| CodeLoad warm | 94.19 / 19539 | 58.87 / 6012 | 4.75 / 648 |
| print(0) warm | 20.73 / 1172 | 20.69 / 1174 | 3.08 / 241 |
| Page cold | 64.99 / 11340 | 65.47 / 11368 | 31.23 / 7889 |
| Page warm | 74.39 / 9568 | 74.36 / 9565 | 31.31 / 7889 |
| zlib warm | 234.54 / 69763 | 219.09 / 65255 | 5.95 / 1152 |

Page uses --tiered; eager/flag labels refer only to the eval environment.
Private page memory uses isolated executable/cache copies, each primed untimed.
Drained Private_Clean + Private_Dirty, median MiB (before -> final):

- cold: eager 60.059 -> 60.582; flag 60.691 -> 62.160.
- warm: eager 68.090 -> 68.277; flag 67.973 -> 68.398.

Native eager CodeLoad peak ranges are 88.61–97.57 MiB before and
94.19–96.53 final. Its least peak rises; overlapping ranges do not establish
an isolated memory effect. The new opcode is not executed in that eager control.

No resident-memory reduction is established. Sub-3-MiB peak changes are not
treated as wins. Perf-wrapped RSS and overlapping-executable private snapshots
are retained only as excluded diagnostics. Exact Zoo QuickJS is the reference;
absolute small-process RSS is not comparable with a perf-wrapper floor.

Runtime Wasm: 1,572,322 -> 1,572,410 bytes; code section
933,662 -> 933,750. Serialized native images: [12255600] ->
[12255600] bytes. Code and native images overlap; do not add them as RSS.

## Validation and recommendation

Eight focused whole-module cases pass in default/unoptimized modes; the expanded
new fixture also passes its final rerun. Encode-checked threshold 2: eight cases,
88 entries, 37 compilations. Independently linked infinity: eight cases, zero
regressions or promotion. Final CLI checks at 0/2/inf and native-caller policy
checks pass, including scopes, constructors, source reflection and publication.

An initial misplaced libtest filter ran all 22 ignored library tests, including
conformance probes: 13 passed and nine required absent inputs/configuration.
It completed before cancellation and is excluded. Correct commands put filters
after --. No Test262 runner command was invoked.

Keep eval tier 0 opt-in. CodeLoad remains well behind QuickJS; the Gameboy
one-pass flag penalty remains about 2.36%, background zlib still has startup
overhead, and all-other-score flatness is unproven. This does not justify OSR,
a larger cache, a new bridge or a default change.

[Machine receipt](benchmarks/zoo-tier0-int32.json); raw final cohort, hashes,
binaries, scripts and logs: target/zoo-promotion/reuse/. Initial cohort is in
target/zoo-promotion/ and remains explicitly separate.
