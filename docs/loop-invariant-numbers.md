# Loop-invariant Number operands

`for (let i = 0; i < n; i++)` with an untyped `n` compiled to one helper call
per iteration. `numeric_locals` keeps `i` in an f64 local, but `n` (a
parameter, or a local that also takes other values) stays a reference, so
`i < n` is `$fs_unboxed_less_than_1(i, n)`: test `n` for a Number, unbox it,
compare, box the Boolean as an `i31`, and unpack it again in the caller. The
audit of 2026-11-22 counted about 24 machine instructions for the unboxing
and 9 for the Boolean on every iteration of `propMonoRead` and
`callDirectLeaf`.

`src/loop_invariants.rs` tests such an operand once before the loop. It runs
at the end of `late_cleanup`, so it reaches whole modules, linked units,
whole-script precompiles, ES modules, tier-up batches and the runtime's own
JavaScript. `FERROSCRIPT_LOOP_INVARIANTS=0` turns it off (and changes the
unit, batch and script cache keys; the default keys are unchanged).
`FERROSCRIPT_LOOP_INVARIANT_STATS=1` prints one line per function that has a
candidate call.

## What it rewrites

A candidate is a call to `$fs_unboxed_{op}_{mask}` (or a unit's copy,
`$fs_local_fs_unboxed_…`) with exactly one f64 operand, where `op` is a
comparison, `sub`, `mul` or `div`, inside a Wasm `loop`, whose tested operand
is `local.get $x` of a local that no `local.set` or `local.tee` in that loop
writes. The outermost such loop gets, immediately before it:

```wat
local.get $x  call $fs_local_number_test  local.set $x_ok  local.set $x_num
```

where the helper (`anyref -> (f64, i32)`, the unit's own function; in a whole
module `$fs_number_test`) returns a Number's value and 1, or 0.0 and 0. The
call site becomes

```wat
local.get $x_ok
if    local.get $i  local.get $x_num  f64.lt  i32.eqz  br_if $exit
else  local.get $i  local.get $x  call $fs_unboxed_less_than_1  i31.get_u  i32.eqz  br_if $exit
end
```

The first arm is the comparison helper's own fast path with the test already
done; the second is the original call. A comparison that feeds `br_if` takes
the branch into both arms, so neither merges a Boolean. Other consumers read
the result from one i32 or f64 temporary per function. The loop body is not
copied.

Why nothing observable changes:

- A Wasm local changes only through `local.set` and `local.tee`, so a local
  the loop does not write holds one value for the whole loop, whatever the
  loop calls. A binding that a closure, `arguments`, `eval` or `with` can
  change is not kept in such a local across the loop; the regression changes
  a bound in each of those ways. A loop with raw instruction text or
  slot-addressed locals is skipped (its nested loops are still considered).
- A Number's value is immutable, and small integers are immediates the same
  `ref.test`/`struct.get` handle (docs/small-integers-immediate.md).
- A `loop` is entered only from the instruction before it, so the test runs
  on every entry, including a generator's or async function's re-entry. The
  flag's default is 0, the original call.
- A non-Number takes the original helper on every iteration: `valueOf`,
  `Symbol.toPrimitive`, BigInt comparison and the `TypeError` for a Symbol
  happen as often, in the same order and at the same point as before.

A local written in an outer loop but not in an inner one is tested before
the inner loop. Two sibling loops share the two locals of one operand. At
most 24 sites per function are rewritten.

## The inlining budget, and why the test is a call

Wasmtime inlines a unit's helpers into a function only while the function's
Cranelift values plus the callee's stay under 2,000
(docs/loop-first-inlining.md). The first version expanded the test before the
loop: `ref.test`, `ref.cast` and `struct.get` of the Number type measured
about 100 values per tested local. `findOptimalSegmentationInternal` (1,455
values before inlining, exactly 2,000 after) grew to 1,611, lost three helper
inlines in its innermost loop and ran 3.1% more instructions.

A gate on an estimate of each function's demand (four values per Wasm
instruction, 70 per call to a function of the module) removed that
regression and most of the benefit. Of the functions with a candidate call
in Speedometer's bundles it left alone 23 of 29 in Perf-Dashboard's script,
59 of 103 in React-Stockcharts' largest chunk, 25 of 39 in TodoMVC-Angular's
and 11 of 14 in TodoMVC-React's. Functions with loops are large.

So the test is a call. It adds about five values to the caller, and it sits
outside the loop it serves, so loop-first inlining offers it the budget after
every call inside that loop: in a small function it is inlined like any
helper, in a function over the budget it stays a call made once per entry to
the loop. A rewritten site adds about ten values. No gate is needed.

## Measurements

`test262`-profile CLI, `perf stat -e instructions:u`, the same program with
zero iterations subtracted, runtime-linked units. `8d8d3f05` against the
branch with this pass alone (`FERROSCRIPT_INLINE_LOOPS_FIRST=0`) and with
loop-first inlining as well:

| Kernel | Base (M) | This pass | With loop-first inlining |
| --- | ---: | ---: | ---: |
| `loopBound`: `for (i < n) s += i & 7` | 841.0 | 603.0 (-28.3%) | 602.1 (-28.4%) |
| `loopBoundNested`: two counted loops, both bounds parameters | 458.8 | 351.6 (-23.4%) | 351.6 (-23.4%) |
| `loopScale`: `s += (i * k - d) & 15` | 682.4 | 420.6 (-38.4%) | 422.0 (-38.2%) |
| `propMonoRead` | 1,051.4 | 990.7 (-5.8%) | 990.5 (-5.8%) |
| `callDirectLeaf` | 415.3 | 355.4 (-14.4%) | 356.8 (-14.1%) |
| `callMethodLeaf` | 831.5 | 756.1 (-9.1%) | 756.1 (-9.1%) |
| `callPropLeaf` | 865.8 | 801.1 (-7.5%) | 801.8 (-7.4%) |
| `callClampLeaf` | 1,033.0 | 971.7 (-5.9%) | 971.6 (-5.9%) |
| `callClassMethod` | 3,285.4 | 3,216.0 (-2.1%) | 3,217.4 (-2.1%) |
| `callClosureLeaf` | 1,436.3 | 1,371.3 (-4.5%) | 1,369.8 (-4.6%) |
| `callCostBetween` | 1,553.8 | 1,533.8 (-1.3%) | 1,531.1 (-1.5%) |
| `findOptimalSeg` (500 runs) | 1,946.8 | 1,971.2 (+1.3%) | 1,929.2 (-0.9%) |

Every kernel but the last is a loop over an untyped parameter: the pass saves
12 to 26 instructions per iteration. `findOptimalSeg` is the function at
the inlining budget: with layout-order inlining the added values still cost
it 1.3% (the expanded test cost 3.1%); with loop-first inlining it is 0.9%
faster than the base, against 1.1% for loop-first inlining without this pass.

Coverage and size on Speedometer's bundles (unit Wasm, runtime-linked):

| Script | Functions with a candidate call | Rewritten | Sites | Tested locals | Wasm bytes |
| --- | ---: | ---: | ---: | ---: | ---: |
| Perf-Dashboard `bundled-scripts.js` | 29 | 13 | 23 | 18 | +729 (+0.04%) |
| React-Stockcharts `2.8e539c84.chunk.js` | 103 | 79 | 133 | 120 | +3,935 (+0.15%) |
| TodoMVC-React `app.bundle.js` | 14 | 2 | 4 | 4 | +183 (+0.02%) |
| TodoMVC-Angular `main.….js` | 39 | 11 | 16 | 13 | +580 (+0.04%) |

The gated first version rewrote 4, 36, 0 and 5 of those functions.

Zoo gate (`scripts/perf-gate.py`, all 54 checks ok, with the rest of the
branch): Wasm +1,038 bytes on the minimal program (+0.10%: the helper and the
runtime's own rewritten functions) and +1,038 to +1,281 on the workloads
(+0.07% to +0.09%), compile instructions +0.5%. The workloads' instruction
counts barely move with this pass: the first version measured within 0.02%
of `8d8d3f05` on all six with layout-order inlining, and this version is
within 0.02% of the first with loop-first inlining. The branch's Zoo gain is
loop-first inlining's.

The pass reaches tier-up batches (`FERROSCRIPT_LOOP_INVARIANT_STATS=1` prints
the batch's functions) and ES modules, checked by hand.

## Tried and rejected

- **The test expanded before the loop, behind a size gate**: built and
  measured, see above.

## Considered and not built

- **Testing only for a small integer** (`fs_is_small_integer`, six values)
  with the general arm calling the runtime's helper rather than the unit's
  inlined copy: smaller than the call, but a bound or factor that is a double
  would cross the module boundary on every iteration, slower than before the
  pass.
- **`$fs_lazy_value` as the test**: its companion is the box itself for a
  Number, not null, so the flag would still need a test of its own.
- **Copying the loop** for the Number case: the 2% code-size gate, and the
  flag test is one predictable branch.
- **Hoisting property and element reads** out of
  `findOptimalSegmentationInternal`'s inner loop
  (`costOfOptimalSegmentationThatEndAtCurrentStart[k]`, `values.length`,
  `this.costMatrix` in `costBetween`): the loop stores to
  `cost[segmentEnd][k + 1]` and `previousNode[segmentEnd][k + 1]` and calls
  `costMatrix.costBetween`, a JavaScript method. Without an alias analysis
  for element stores and an effect summary for the callee a read cannot move
  out of it. `costBetween` itself has no loop.

## Tests

- `tests/js/loop-invariant-bounds.js` (`.stdout`): every kind of bound and
  factor (integers, doubles, NaN, -0, strings, Booleans, null, undefined,
  BigInt, Symbol, objects with `valueOf`, `toString` and
  `Symbol.toPrimitive`, wrappers), call counts and exception points, bounds
  written in the loop, in an outer loop, through a closure, `arguments`,
  `with` and a global, generators and async functions, equality and
  comparison results used as values. The runner compiles whole modules,
  which have no `eval`: the same file with a bound assigned by direct `eval`
  inside its loop was run by hand with the linked CLI, eager, `--lazy` and at
  tier thresholds 2, 1000 and inf.
- `loop_invariants::tests` (six unit tests on the rewrite and the helper).
