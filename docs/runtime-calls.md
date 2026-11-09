# Function-call runtime lane

## Session and commits

Start: 8ab4a6b9. Frozen main: 3759cba8. Main comparisons include inherited
changes; same-profile session-start comparisons isolate this work. No merges
or pushes. No Test262 cases were read or executed. Raw artifacts are under
target/runtime-calls/session4 and target/runtime-loop-work/calls4-*.

| Commit | Change | Isolated saving |
| --- | --- | ---: |
| 1d168561 | Resolve mapping once per compiled prologue | 631–647 instructions/invocation |
| 399b4079 | Skip empty installation; non-null map helper | 135 with 0 actuals; 23 with 1–4 |
| 79025183 | Guard first arguments binding slot | 92/invocation |
| 50ea3644 | Extend grouped instructions from fixed arrays | One explicit temporary Vec removed per mapped formal |
| 49c01d6d | Share init/map/finish handles across execution tiers | 909–1,011/interpreted invocation |

Both tiers resolve the arguments binding once and pass the existing mapping.
Null handles skip installation; finish returns immediately for null or live
mappings. The first-slot guard verifies local scope, binding key and object
type; other layouts/globals/shadowing retain normal lookup. Duplicate formals
map only their last position, missing actuals stay unmapped, and finish detaches
only its own mapping. A shadow parameter can hold another mapped arguments object.

The private ABI reuses fs_init_mapped_arguments, fs_map_argument and
fs_finish_mapped_arguments, deleting two transitional exports. Scope analysis
keeps the mapped-arguments escape marker. Lazy cache identity is v5.

## Measurements

Every binary/configuration has its runtime prepared untimed; units are primed
for warm measurements. Instructions are three-run perf instructions:u medians
on CPUs 20–29. Matrix counts are one pass/build. Host profiles are compared
with themselves. Sampled helper shares are estimates; call counts are not
inferred from sampling. Fixed drivers make 200k calls and have five formals.

| Actuals | Release main/final M instructions | Main delta | New compiled saving/call |
| --- | ---: | ---: | ---: |
| 0 | 613.924 / 365.935 | -40.39% | 874 |
| 1 | 696.579 / 468.885 | -32.69% | 755 |
| 2 | 725.789 / 496.093 | -31.65% | 752 |
| 3 | 755.208 / 523.616 | -30.67% | 749 |
| 4 | 784.614 / 550.031 | -29.90% | 746 |

The new compiled-prologue work saves 21.31–32.28% versus session start. Controls
for constructors/classes/methods/bound calls are within 0.03%. Sharing the ABI
keeps compiled counts flat. Interpreter-only versus the transitional scope
wrapper path: 1.669019 -> 1.466813G at arity 0 (-12.11%); 1.778054 -> 1.596266G
at arity 1 (-10.22%); 1.915781 -> 1.733389G at arity 4 (-9.52%).

Release interpreter versus frozen main (includes inherited changes):
arity 0: 1.736019/1.466044G (-15.55%);
arity 1: 1.848449/1.595453G (-13.69%);
arity 4: 1.996166/1.732569G (-13.21%).

Full matrix: same-profile 254.069720 -> 254.087096G (+0.0068%, flat). Final
release versus frozen main: 265.810771 -> 252.256681G (-5.10%, mostly inherited).
Runtime Wasm/native text match release byte for byte, as do 19 matching script
units; adaptive page tiering produces additional release units. Top 50 helper
samples are in docs/runtime-perf.md and calls4-shipped/report.md.

Zoo zero-work subtraction uses three instruction medians. Timed scores use
three warm alternating pairs under CPU 14’s measurement lock, on a shared host.

| Zoo workload | Instructions vs main | Final timed score vs main |
| --- | ---: | ---: |
| Richards | -1.17% | +3.24% |
| DeltaBlue | -1.54% | +3.07% |
| Crypto | -3.98% | +14.11% |
| RayTrace | -1.91% | +3.97% |
| NavierStokes | -7.26% | +13.01% |
| Splay | -0.17% | +10.94% |

Final SplayLatency score is +12.40%. Timings are secondary: the byte-identical
pre-consolidation binary gave Splay -1.42/-15.54/-4.33% in 3/5/7-pair runs,
and NavierStokes -11.88/+10.34% on repetition. Raw scores*/results.json retain
that variability; instruction counts are primary.

## Memory, startup and preparation

Instructions: three medians. RSS is the median of process peaks, faults are
rusage medians. Preparation uses 3 samples, cold page 7, startup 15. Runtimes
are ready and page unit caches are empty. No resident-memory win is claimed.

| Workload | Main/final G instructions | Peak RSS MiB | Faults |
| --- | ---: | ---: | ---: |
| CLI print startup | 0.026078/0.026110 | 16.19/20.56 | 1,127/1,107 |
| Print preparation | 0.060834/0.060826 | 27.13/28.32 | 1,574/1,539 |
| Base preparation | 0.933231/0.933979 | 56.91/58.62 | 9,961/9,905 |
| TypeScript preparation | 1.351221/1.352165 | 78.50/80.00 | 17,030/17,114 |
| Cold page | 1.149023/1.153683 | 64.96/65.39 | 11,322/11,313 |

Page private peaks: 62.88/63.09 MiB. Page instructions varied from -0.24% to
+0.41% across pre-final/final passes; preparation is within 0.09% of main.
Raw startup RSS is +4.37 MiB, persisting with THP disabled. Nine sampled
print runs show about +4.06 MiB Pss_File versus +0.13 MiB anonymous memory.
A held fixed loop converges to 21.81/21.87 MiB RSS and ~3.36 MiB anonymous
memory in both builds. File-backed startup residency remains a risk; loader
fault-around/readahead deserves investigation with matched cache conditions.
See startup-{shipped,thp0,smaps} and rss-regions artifacts.

No new per-call guest allocation, copy, object field, cache or lasting root is
introduced. Temporary handles are cleared before the body and are not stored
in interpreter activations. Snapshot independence and mapping/slot sizes stay
unchanged. Runtime text remains 8,585,216 B; portable Wasm +66 B and serialized
image +96 B versus start (the transitional image was +536 B). Formal-slot
lookups, incoming JSArgs and independent escaping snapshots remain.

## Validation and remaining work

Final code: 467 library tests pass (22 intentionally ignored); 18 focused
encode-checked default/unoptimized JS variants pass. Exact threshold-2 corpus:
14 cases, 216 interpreter entries, 92 compilations, zero failures. Independent
threshold-inf corpus: 14 cases, zero regressions. Production CLI: 14 encode-
checked cases across both thresholds. agents.py check passes.

The wrapper forwards filters only after --. An initial command put its filter
before -- and accidentally ran all ignored tests: nine fixture-dependent audits
failed, while requested corpora passed. The Test262 source audit stopped at
its unset inventory variable, before reading cases. Qualified --exact reruns
pass. No runner/adapter/gate/campaign/progress file changed.

A shorter split-return wrapper was rejected: identical native text and frames
(112 B at arity 0/1, 128 B at arity 4), under 0.11 instruction/call difference.
Remaining: formal-slot lookup, escaping storage/snapshots, numeric call-argument
boxing and split-call root spills. A different callee ABI needs measured code-
size/dispatch tradeoffs. The all-axes QuickJS goal remains open.

Latest locked shared-host QuickJS comparison (F/Q; three runs, RSS least):
Base prepare: 136/184 ms; 59.8/34.9 MiB; 9,973/8,631 faults.
TypeScript prepare: 329/364 ms; 81.5/66.2 MiB; 17,191/16,665 faults.
Page: 225/236 ms; 64.1/35.1 MiB; 11,390/8,677 faults.
