# Iterator helpers: consuming methods, includes, flatMap, chunks, windows

Lane `iterator` (branch `agent/iterator`). Remaining lane work: `Iterator.concat`,
`Iterator.zip` and `Iterator.zipKeyed` (212 failing variants at the trunk
baseline, 1218 variants in the four lane directories).

## Implemented

- `Iterator.prototype.reduce`, `forEach`, `some`, `find` and `[Symbol.dispose]`
  (`src/iterables.js`). They follow the protocol of `every`: the callback is
  checked before `next` is read, step errors propagate without closing, and
  callback errors close the iterator.
- `Iterator.prototype.includes(searchElement [, skippedElements])` with
  validation of `skippedElements` (no coercion; non-integers and NaN are
  TypeErrors; negative or too-large values are RangeErrors; Infinity skips all).
- `Iterator.prototype.flatMap`, `chunks` and `windows`. These return
  `%IteratorHelperPrototype%` objects built by the native constructor
  `__es.iterator_helper(step, close)` (`fs_iterator_js_helper_create` in
  `vendor/jawsm/src/wasm.rs`). Helper record kind 4 runs the JavaScript step
  closure from `next` and the close closure from `return`; completion and the
  running flag stay native.

## Measurements

Test262 with `scripts/agent-test262.sh` (`--unoptimized` on iteration runs; the
final pre-handoff rerun uses `FERROSCRIPT_AGENT_TEST_OPTIMIZED=1`).

| Step | Lane variants passing (of 722 baseline failures) | Output bytes (minimal program) | Growth |
| --- | ---: | ---: | ---: |
| Trunk baseline `8523266`-era build | 0 | 1,247,060 | 0 |
| consuming methods and dispose | 212 | 1,260,794 | +1.10% |
| includes | 292 | 1,264,718 | +1.42% |
| flatMap, chunks, windows | 510 | 1,285,470 | +3.08% |

No baseline-passing variant in any rerun was lost. The final pre-handoff
rerun of the 361 lane-failing files in the shipping configuration
(`FERROSCRIPT_AGENT_TEST_OPTIMIZED=1`, after rebasing onto `test262/trunk`
`0591e41`) gives 510 passing and 212 failing of 722. The 212 are exactly
`concat` (58), `zip` (70) and `zipKeyed` (84).

## Size gate

The merge gate allows 2% output growth. The helper family is already above it
(+3.08%). Each helper costs roughly 2.7 KB (consuming methods, about 2.7 KB
each), 3.9 KB (includes) and about 21 KB for the three helper-returning methods
together. `concat`, `zip` and `zipKeyed` would add more. The integrator should
either approve a size budget for this family or pick a cheaper encoding. A
broader fix is to compile optional prelude families only when a program uses
them, since every program currently carries the whole prelude.

## Notes for other lanes

`Array.prototype.slice` in `vendor/jawsm/prepend.js` (about line 677) assigns
the undeclared names `result` and `n`. In sloppy code those are globals, so a
user's global `result` is overwritten and reads of it can fail while it is in
its temporal dead zone. The array lane should declare them. The helpers in this
branch avoid `slice` for that reason.

## Not measured

Performance (`scripts/perf-gate.py`) was not run; the merge queue owns those
measurements on CPUs 2 and 3. The windows implementation shifts a buffer of the
window size, which is linear in the window size per element.
