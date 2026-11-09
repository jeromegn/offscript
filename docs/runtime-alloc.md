# Runtime allocation and shapes lane

## Method and scope

Runtime helpers only: object creation/layout, compact shape transitions, array
allocation/growth, string building and concatenation. No Test262 was run.
`docs/runtime-perf.md` contains the inherited matrix and top-50 profile; this
lane's complete profiles are `target/runtime-loop-work/alloc-{before,transition}`.
Use `scripts/runtime-loop.sh --label NAME`; runtime-loop builds/precompiles once,
primes each script, then measures fixed work concurrently on CPUs 20–29. Host is
shared. Exact process user instructions are primary; sampled helper instructions
are estimates and do not provide calls/instructions per call.
Baseline is the immutable pre-change CLI snapshot, with labelled main 9ac4339f
measured separately. All scratch is inside this worktree's target directory.

## Results (billions of whole-process user instructions)

| Workload | Before | Cached transition | Change | Main 9ac |
| --- | ---: | ---: | ---: | ---: |
| binarytrees(10) | 0.226466 | 0.207873 | -8.21% | 0.248548 |
| Splay(60) | 4.381067 | 4.333425 | -1.09% | 4.2929 |
| RegExp | 4.451524 | 4.436824 | -0.33% | 4.4444 |
| TypeScript | 17.703285 | 17.698817 | -0.03% | 17.6908 |
| Page (warm units) | 0.443504 | 0.438824 | -1.06% | 0.2703 |
| Startup | 0.026938 | 0.026875 | -0.23% | 0.0372 |
| Full 20-workload sum | 277.070002 | 276.977299 | -0.033% | — |

Other matrix workloads are essentially flat (code-load +0.15%, an eval/compilation
workload); all six fixed-work Zoo gate drivers are covered. The sum is dominated
by zlib and Mandreel. Main deltas include inherited changes, not only this lane.
Native runtime text remains 8,589,312 bytes (aligned section size); the changed
helper grows from 1,910 to 2,018 bytes. No new allocations, copies, roots or caches.
A matching cached default-data child proves the key absent from its parent,
so fs_compact_store skips hashing/scanning and the transition helper call.
Attribute mismatches, replacements, misses and dictionary form retain fallback.

## Allocation evidence

Existing `host::gc_census_probe::measure` with `FERROSCRIPT_CENSUS_SITES=1`,
`FERROSCRIPT_CENSUS_SOURCE=...` counts whole-module construction sites separately
from profiling. Binarytrees(10): 136,304 Object allocations, 136,218 literal
values arrays. Splay(60): 859,803 Objects, 806,889 literal values arrays,
819,321 string byte arrays and 832,567 String wrappers. Startup is included.
The probe's grand total also sums allocating-call labels, so it double-counts
some Number boxes; use the individual allocation sites, not that total.
The transition change leaves these allocation sites and layouts unchanged.
An Object is 48 bytes; a two-slot values array is 24 bytes with the current GC
layout. No resident-memory improvement is claimed for this instruction-only win.

## Correctness and next work

New object-literal-transition regression passes default and unoptimized variants:
branching/repeated prefixes, duplicate keys/order, independence, inherited
setters, accessor replacement, deletion/re-addition and integrity transitions.
All eight nonignored compact_properties unit tests pass. Encode-checked threshold-2
corpus selection (new regression and object-compact-forms) passes four cases.

Next: fs_string_write spends ~862M sampled instructions in Splay alone, versus
170M in literal creation, 147M in compact stores and 103M in transitions.
Native disassembly shows per-unit checks on copies up to 16 units. Test a smaller
inline threshold, then initialize literal backing storage before allocating its
Object to avoid patching the empty object's fields. Allocation reduction remains
needed: Splay also spends ~1.7G sampled instructions in mark-compact GC.
Release/page private-memory measurements and timed Zoo scores remain to be run
for the completed batch. No changes outside this helper family are proposed.
