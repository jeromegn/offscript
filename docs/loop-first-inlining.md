# Helper inlining: innermost loops first

Wasmtime inlines a unit's helpers (`fs_unit_read_at`, `fs_unit_dense_number`,
the unboxed comparison and pair helpers, `fs_local_call_enter`) into a
JavaScript function body while the function's Cranelift values plus the
callee's stay under 2,000 (`inlining_sum_size_threshold`). The budget was
offered to the calls in layout order, and the function's size grows with each
inline, so a large function spent it on the helpers at its start and kept
the calls in its innermost loops.

`findOptimalSegmentationInternal` (Speedometer's Perf-Dashboard; three
nested loops, 1,455 values before inlining) is the measured case. In layout
order it inlined the call-budget entry, a global read, the two outer loops'
comparisons and element reads, and reached 2,000 with two of the innermost
loop's nine helper calls inlined. This is the cliff the audit of 2026-11-22
described from the other side: any change that added values near the start of
such a function evicted an inner-loop helper (`seg_S1_inlined_f32`, +8.3%;
the loop-invariant test of `docs/loop-invariant-numbers.md`, +3.1% before it
was gated).

## The change

`wasmtime-internal-cranelift`'s `InliningCompiler::inline` now offers the
calls by loop depth, deepest first:

1. If the function's values plus 250 (the callee ceiling) per direct call
   cannot exceed the threshold, every call that passes the other rules is
   inlined whatever the order: one walk in layout order, as before.
2. Otherwise it computes the control-flow graph, dominator tree and loop
   nest, groups the direct call instructions by loop depth (depths past three
   share a group), and walks the function once per group, deepest first,
   then the calls outside loops. Within a group the order is layout order.

A walk only considers the call instructions that existed before inlining
began, so calls copied in from an inlined callee are left alone, as the
single walk left them (`visit_callee: false`). The size accounting, the
threshold, the callee ceiling and the small-callee rule in
`wasmtime::compile` are unchanged: the same budget is spent, on different
calls. The analyses are cleared afterwards; the compile pipeline computes
its own.

`FERROSCRIPT_INLINE_LOOPS_FIRST=0` restores layout order. It is a
measurement switch: it is not part of any cache key, so use an empty
`FERROSCRIPT_CACHE_DIR` when flipping it.

## Measurements

`test262`-profile CLI, `perf stat -e instructions:u`, setup subtracted.

**What a large function inlines.** `findOptimalSegmentationInternal`, 1,455
values before inlining, budget 2,000 (callee sizes in parentheses):

| Order | Inlined | Left as calls |
| --- | --- | --- |
| Layout | call-budget entry (16), global read (21), outer loop: comparison (47), element read (95); middle loop: comparison (73), two element reads (95, 95); inner loop: its condition (47), one comparison (56) | inner loop: method lookup (175), six element reads (95 each); the call-budget exit (6) |
| Loops first | inner loop: its condition (47), method lookup (175), three element reads (95 each); then call-budget entry (16), global read (21) | inner loop: three element reads, one comparison (56); everything in the two outer loops; the call-budget exit |

500 runs of that function: 1,949.0 M instructions in layout order, 1,923.4 M
loops first (-1.3%). With a budget of 3,000, where everything fits, a
separate pair measured 1,938.1 M against 1,866.2 M (-3.7%): the ceiling for
any ordering.

**Zoo gate** (`scripts/perf-gate.py` against `8d8d3f05`, fixed-iteration
instructions; all 54 checks ok). The second column is the same candidate
binary with `FERROSCRIPT_INLINE_LOOPS_FIRST=0`, which isolates this change
from the others on the branch:

| Workload | Loops first | Layout order |
| --- | ---: | ---: |
| navier-stokes | -17.5% | +0.0% |
| crypto | -6.6% | -0.0% |
| splay | -1.3% | -0.0% |
| richards | -0.9% | +0.0% |
| deltablue | -0.3% | +0.0% |
| raytrace | -0.1% | -0.0% |

Wasm bytes are unchanged by this change (it only reorders native inlining).

**Compile cost.** One cold compile and start of a Speedometer bundle with a
warm runtime cache, whole process (frontend, Wasmtime, link): Perf-Dashboard's
`bundled-scripts.js` 53,248 M instructions in layout order, 53,603 M loops
first (+0.7%); React-Stockcharts' largest chunk 94,787 M and 95,165 M
(+0.4%). The extra work is the control-flow graph, dominator tree and loop
analysis of the functions that can exceed the budget, and one walk per depth.

Eleven small kernels whose own functions fit the budget moved by -0.8% to
+0.6%. Their functions take the single walk as before; the runtime's larger
JavaScript functions, which they call, do not (inferred, not traced).

## Not done

- Weighting by more than depth (a cold path inside a deep loop still goes
  first), or by callee size (several small helpers against one large one).
- Raising the threshold: `docs/codegen-passes.md` measured 2 to 3.5% fewer
  instructions for 11 to 20% more runtime code, and the Speedometer audit of
  2026-11-22 measured larger thresholds slower in wall time in Bowser.
