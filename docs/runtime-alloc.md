# Runtime allocation and shapes lane

## Delivered commits

| Commit | Change |
| --- | --- |
| 599e1fdb | Append through a matching cached shape child; preserve general fallback. |
| b4af7a75 | Use bulk matching-width string copies above four units. |
| c09c0072 | Normalize the allocation census and accept frozen whole-module artifacts. |
| 6d776587 | Initial compact-map capacity 4, then 6, doubling to the existing 64-slot bound. |
| 1ccdec2e | Skip zero-length backing-array copies in JAWSM and generated store caches. |

Only allocation/shape/string helpers and their diagnostics changed. No Test262,
runner/adapter/gate/agent-script edits, merges, stashes or pushes. The generated
property-cache edits cover its allocation/growth fragment only. No new runtime
cache, host state, roots or unbounded storage was introduced.

## Method

`scripts/runtime-loop.sh` builds through agent-cargo, prepares the native runtime
untimed, primes units, and measures 20 fixed-work workloads concurrently on CPUs
20–29. Process user instructions are exact; helper self-instructions are sampled
estimates. Calls/instructions per call remain unavailable from sampling. Host is
shared; wall scores use the CPU 14 lock and cold-page timings the CPU 15 lock.
Iteration/release again emit byte-identical runtime Wasm and native text.
Full matrix and current top 50: [runtime-perf.md](runtime-perf.md).

## Session instruction results

| Workload | Before G | Final G | Change |
| --- | ---: | ---: | ---: |
| plb-binarytrees | 0.226466 | 0.207860 | -8.22% |
| splay | 4.381067 | 4.365168 | -0.36% |
| raytrace | 1.530124 | 1.524418 | -0.37% |
| regexp | 4.451524 | 4.425991 | -0.57% |
| typescript | 17.703285 | 17.691509 | -0.07% |
| page | 0.443504 | 0.443817 | +0.07% |
| startup | 0.026938 | 0.026867 | -0.26% |
| All 20 (dominated by zlib) | 277.070002 | 276.982044 | -0.032% |

Large binarytrees(18), two repetitions: 106.3788 -> 97.0720G (-8.75%).
Its algorithm constructs 68,332,206 tree nodes: about 136 instructions saved per
node, consistent with the smaller workload. Allocation count/layout is unchanged
for these two-field literals. Matching child transitions prove the key absent,
avoiding a redundant property lookup and helper call without changing ordering.
Native text stays 8,589,312 bytes. Wasm grows 146 bytes (0.0093%); serialized
cwasm grows one 4 KiB page (0.033%).

## Allocations and layout

Four-field construction needs one backing array instead of two. Across 100,000
constructions, dynamic GC allocation operators fall 506,336 -> 406,324 (-19.75%,
fixed startup included). Holding 10,000 objects saves exactly 80,000 bytes:
incremental live storage 880,616 -> 800,616. The Object stays 48 bytes and its
retained array drops 40 -> 32 bytes: 88 -> 80 per object, about 9.1% less.
Initial 4 slots occupy the same 32 physical bytes as 3; retaining 6 on the next
growth avoids increasing five/six-field final capacity. Larger shapes retain
the existing 64-key limit and dictionary fallback. Identity/watch invalidation,
aliasing, accessors, descriptors and key order retain the general path.
Construction instructions across 2/3/4/5/6/8 fields are flat or improved overall;
four fields improve 263.89 -> 244.14M (-7.48%). Skipping the initial empty copy
saves about 27 instructions per construction; nonempty copies still run.
Bulk string copies improve 8-unit probes by 11.5–11.7% and 16-unit probes by
24.3–24.7%; 1/4/32-unit probes are flat. String allocations do not change.

The corrected census counts 14,708,115 -> 14,652,104 dynamic GC operators over
13 workloads (-0.381%); Splay 5,182,513 -> 5,129,719 (-1.02%). Immutable global
initializers are excluded, startup functions included. Seven other cases are
N/A on both sides: the whole-module probe cannot handle their eval lowering,
dynamic eval or whole-module Gameboy behavior. All 20 regular CLI runs succeed.
The old census missed operators packed on one line and double-counted some
boxing attribution labels; use normalized results, not its old grand totals.
`FERROSCRIPT_CENSUS_SITES=1` and `FERROSCRIPT_CENSUS_WASM=whole.wasm` compare
frozen compilers. `FERROSCRIPT_CENSUS_SOURCE=source.js` compiles current source.

## Release, memory and QuickJS

Against frozen main 9ac4339f, cold tiered page (five repetitions, ready runtime
and shared engines): 0.203147 -> 0.163124 s; 1.159920 -> 1.151017G instructions.
Page RSS is 65.07 -> 65.16 MiB and faults 17,213 -> 11,393. These comparisons
include inherited work and host/runtime-loading differences; they do not isolate
our helpers. The isolated iteration-profile comparison is flat: RSS 64.92 ->
65.01 MiB, faults 11,580 -> 11,577, sampled private 62.50 -> 62.59 MiB.
No resident-memory win is established for this batch. Ordinary release print(0),
with runtime cache primed: 37.306 -> 26.367M instructions, faults 1,211 -> 1,101.
RSS 19.92 -> 17.68 MiB is below the stated 3 MiB noise threshold.

Preparation against the supplied main-probe snapshot (three runs, Bowser config):
base 0.933324 -> 0.933917G instructions; TS 1.351666 -> 1.351776G. Faults
9,864 -> 9,893 / 17,065 -> 17,113. Least RSS 59.75 -> 54.30 MiB /
80.75 -> 79.98 MiB. These also include inherited changes; raw hashes identify
the untagged supplied probe in prepare-final/results.json.

All 17 original Zoo scores complete (three repetitions, runtime/units primed):
geometric mean +9.83% versus main; worst RegExp -4.99%, DeltaBlue -4.67%.
All stay within 5%, but these two are close. Main comparisons include inherited
numbers-lane wins. Exact fixed-work instructions remain primary.

QuickJS head-to-head used the provided harness with wall timing removed and
perf instruction counts added, seven repetitions pinned to CPU 28; quiet cores
were occupied. Source-cold preparation and cold-page runtime were primed first.
| Workload | Instructions G F / Q | RSS MiB F / Q | Faults F / Q |
| --- | ---: | ---: | ---: |
| prepare print(0) | 0.0617 / 0.0020 | 28.0 / 3.5 | 1594 / 260 |
| prepare base.js | 0.9342 / 1.6177 | 57.9 / 35.0 | 9977 / 8631 |
| prepare typescript.js | 1.3520 / 2.2926 | 77.1 / 66.2 | 17185 / 16665 |
| page (prepare + run) | 1.1540 / 1.6591 | 62.5 / 35.1 | 11398 / 8681 |

## Validation and next targets

466 library tests pass, zero failures, 22 ignored. New regressions pass default
and unoptimized variants. Encode-checked threshold-2 and independently linked
threshold-inf selections each pass eight cases. agents.py check and diff checks
pass. No Test262 was run.

Two literal-initialization rewrites were discarded (Splay +0.13–0.31%). A UTF-16
memory-copy unroll was discarded (short copies +1–3%, Splay +0.19%): native code
still checks bounds and 32-bit heap-address overflow per GC store. Investigate
Wasmtime GC code generation later; no Wasmtime edits were made here.
Next own-family target: bounded, lazy per-unit pooling of immutable literal
wrappers. Splay creates 820,252 StaticStrings (~19.7 MB allocation traffic at
24 bytes each); a 512-entry pool would retain ~12 KiB plus table/metadata. Data
offset/lifetime invalidation must follow the owning unit; do not add a global
unbounded cache. A joint layout/access follow-up could inline two object values,
avoiding a 24-byte backing array per two-field object (~1.64 GB traffic in
binarytrees18), but requires runtime-props coordination and full fallback design.

Raw data remains under target/runtime-loop-work: alloc-before, alloc-noempty,
alloc-release-final, census-matrix, binarytrees18-{before,after}, growth-*,
page-{cold,private}-*, prepare-final, zoo-scores-final and vsq-counts-final.
latest.json points to the complete alloc-noempty matrix for the next fast loop.
