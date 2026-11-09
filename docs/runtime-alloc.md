# Runtime allocation and shapes lane

## Current change

Small (1–16 element), non-spread application array literals evaluate their values
in order, then initialize their backing with `array.new_fixed`. The Array wrapper
is allocated last. This replaces filling the backing with holes and overwriting
its live prefix with separate checked stores. Empty/large literals, spreads and
the runtime prelude retain the existing lowering. Elisions and spare slots carry
the same hole marker as before; capacity remains `length | 3`, so later growth,
truncation, independence and mutation keep the previous policy.

Value locals are cleared after construction, with at most 16 simultaneously live
values per literal. No cache, root, extra backing or host/Wasm crossing is added.
Allocations remain two per nonempty literal. This targets initialization traffic
and instruction overhead, not resident object size. The constructor is registered
as scope-safe; the lazy-unit identity is v14 for the new constructor ABI.

## Measurements so far

Session starts at 9efd0e41. Runtime and script units primed untimed; own binaries,
CPUs 20–29, two exact process instruction counts, runtime-loop profile. The
structured snapshot below precedes the final prelude guard; final release and
memory measurements are in progress under target/runtime-loop-work/.

| Workload | Starting G | Structured G | Change |
| --- | ---: | ---: | ---: |
| Splay | 4.7945 | 4.7503 | -0.92% |
| PDF.js | 3.9302 | 3.9284 | -0.05% |
| RegExp | 4.4133 | 4.4133 | approximately flat |
| Page, warm tiered | 0.4501 | 0.4502 | approximately flat |

100,000 ten-element constructions improve 171.643 -> 160.415M instructions
(-6.54%); with two appends, 313.417 -> 297.153M (-5.19%). Other widths 5–9
improve about 5–7% in the same focused cases. These preserve backing capacity.

Whole-module allocation census of 10,000 held ten-reference arrays: both
46,323 allocation operations, 25,754 live objects, 1,322,144 live bytes. No
allocation-count or resident-memory win is claimed for bulk initialization.
Census artifacts: alloc-fixed-array-census; micro artifacts: alloc-fixed-array-micros.

## Correctness

469 library tests pass, 22 ignored. Four whole-module variants pass for
array-literal-initialization and array-dense-methods. The new regression covers
elisions, independent storage, identity, appends, truncation/regrowth, expression
order, abrupt completion, nested arrays, spreads, the size fallback and values
held across generator suspension.

Encode-checked threshold-2 corpus: six cases, 78 native compilations, no failures.
Independently linked threshold-inf corpus: six cases, no regressions. No Test262
was run. Full artifacts have the alloc-fixed-array prefix.

## Rejected experiments

* Typed-branch string-copy dispatch saves only 15 native bytes and 0.02% of
  Splay instructions. Reverted; artifacts alloc-copy-dispatch.
* Updating initial reference-array padding to the collector's current 16-byte
  array header / 8-byte alignment reduces Splay instructions 4.4%, but small
  arrays followed by two appends regress 8–10% from extra growth. Reverted;
  artifacts alloc-array-alignment. A compact policy needs a lifetime/growth
  design, not only a corrected alignment formula.
* Reusing the bounded name cache for medium static-string copy sources improves
  Splay only about 0.4%, adding lookups and cache competition. Reverted;
  artifacts alloc-literal-source-cache.
* An opaque `ref.i31` instruction in the initial bulk-literal prototype inhibited
  later optimization and regressed PDF.js 5.6%. Structured W::RefI31 removes it;
  keep compiler-visible instructions structured.

## Remaining costs and previous work

The QuickJS memory/fault goal remains open. Strings still copy UTF-16 from linear
memory to GC arrays one unit at a time. Small objects retain a separate backing;
inlining fields needs a joint property-access/layout design with measurements.
The stale reference/numeric-array padding policies deserve follow-up, including
append-heavy and larger-size workloads before changing growth or retention.

Previous shape-transition, bulk-string-copy and literal-backing wins and their
measurements remain in git history (e1a48f63) and docs/runtime-perf.md. All scratch
is under target/runtime-loop-work. No merge, rebase, stash, push or landing signal.
