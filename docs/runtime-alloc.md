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

## String copy threshold

Second change: copies of matching GC string-array widths use array.copy above
four units, retaining inline loops for 1–4 and conversion loops for mixed widths.
Two-repetition fixed-work concatenation probes (100,000 operations, runtime and
units primed) improve 8-unit Latin-1/UTF-16 cases by 11.66%/11.51%, and 16-unit
cases by 24.66%/24.30%. The 1-, 4-, and 32-unit cases are flat (within 0.04%).
RegExp goes 4.436824 -> 4.427418G (-0.21%); pdfjs 3.953091 -> 3.950228G
(-0.07%); Splay 4.333425 -> 4.332350G (-0.02%). No allocations or layouts
change. Native text section size is unchanged. Literal memory-to-array copies
remain per-unit and account for much of Splay: this threshold does not affect them.
Raw runs: alloc-copy4 and copy-{before,four}.

## Allocation evidence

Existing `host::gc_census_probe::measure` with `FERROSCRIPT_CENSUS_SITES=1`,
`FERROSCRIPT_CENSUS_SOURCE=...` counts whole-module construction sites separately
from profiling. Binarytrees(10): 136,304 Object allocations, 136,218 literal
values arrays. Splay(60): 859,803 Objects, 806,889 literal values arrays,
819,321 string byte arrays and 832,567 String wrappers. Startup is included.
Those initial unnormalized runs omit inline generated operators and their grand
totals double-count allocating-call labels. The diagnostic now normalizes WAT
with wasmprinter and excludes those attribution labels from the total.
FERROSCRIPT_CENSUS_WASM accepts a frozen whole-module artifact for before/after
comparison. A 100,000 four-field-construction baseline counts 506,336 dynamic GC
allocation operators, including 199,998 values arrays in generated store helpers.
Immutable global initializers are outside these dynamic counts; startup functions
are included. This test-only dependency does not enter the CLI runtime.
The transition change leaves these allocation sites and layouts unchanged.
An Object is 48 bytes; a two-slot values array is 24 bytes with the current GC
layout. No resident-memory improvement is claimed for this instruction-only win.

## Compact-map initial capacity

Initial growth is 4 slots (32 bytes, the same allocation as 3); the next growth
retains 6, followed by doubling up to 64. Both the JAWSM helpers and generated
store-cache growth use this policy. The new raw control fragment uses flat_body;
encode-checked tier 0 caught and now passes the legacy WAT formatting path.

100,000 four-field constructions: 506,336 -> 406,324 dynamic allocation operators
(-19.75%, including fixed startup); property backing arrays fall from two to one
per constructed object. Holding 10,000 objects: incremental live bytes
880,616 -> 800,616 (8 bytes saved per object, ~9.1%). Object size remains 48 bytes;
its retained backing array drops from 40 to 32 bytes. No additional cache/roots.
100,000 constructions use 263.89 -> 246.84M instructions (-6.46%). Two/three-field
cases cost +0.26–0.30%, five/six/eight fields +0.66–0.78%; five/six retain their
previous final capacity. Full matrix: Splay 4.332350 -> 4.366607G (+0.79% versus
copy4; -0.33% versus session start), earley-boyer +0.49%; other workloads flat or
improved. This is a measured allocation/live-memory tradeoff, not a blanket speed
win. Raw data: alloc-grow46, growth-four-six, growth-census-normal-{before,after}.

## Skip empty growth copies

Fresh compact maps now skip array.copy when size is zero, in both JAWSM growth
and the generated store cache. Nonempty growth still copies every live slot.
Allocations, copied bytes and retention are unchanged by this step. Construction
instructions improve another 0.63–1.30% across 2/3/4/5/6/8 fields; four-field
construction is now 244.14M versus the original 263.89M (-7.48%). In the full
matrix, RayTrace improves 0.48% and earley-boyer 0.62% versus the prior step;
other kernels are effectively flat. Warm-page counts vary ~1%, so release cold
page measurements below are the relevant end-to-end check.

## Correctness and next work

New object-literal-transition regression passes default and unoptimized variants:
branching/repeated prefixes, duplicate keys/order, independence, inherited
setters, accessor replacement, deletion/re-addition and integrity transitions.
All eight nonignored compact_properties unit tests pass. Encode-checked threshold-2
corpus selection (new regression and object-compact-forms) passes four cases.

The new string-copy-ranges regression passes both compiler variants and its
encode-checked threshold-2 selection passes two cases. It covers copy boundaries,
sliced starts, Latin-1/UTF-16/surrogates, mixed widths, joins, owner aliasing and ropes.

Next: fs_string_write spends ~862M sampled instructions in Splay alone, versus
170M in literal creation, 147M in compact stores and 103M in transitions.
Native disassembly shows per-unit checks on copies up to 16 units. The smaller inline
threshold is validated. Two direct literal-initialization variants were discarded:
binarytrees improved 0.6–1.1%, but Splay regressed 0.13–0.31% over three runs.
Compact-map growth now avoids a second array on four-field construction.
A four-way UTF-16 memory-copy unroll was tested and discarded: short copies
regressed 1–3% and Splay +0.19%. Native code retains a bounds check and 32-bit
heap-address overflow check per GC store; unrolling did not remove them. This is
evidence for a later Wasmtime GC code-generation investigation, outside this lane. Allocation reduction remains
needed: Splay also spends ~1.7G sampled instructions in mark-compact GC.
Release/page private-memory measurements and timed Zoo scores remain to be run
for the completed batch. No changes outside this helper family are proposed.
