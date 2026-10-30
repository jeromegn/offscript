# Iterator helpers and joint iteration

Lane: `iterator` (tail wave). Branch `agent/tail-iterator`, based on trunk `3a18c6b`.

## Implemented

- `Iterator.prototype.reduce`, `forEach`, `some`, `find`, `[Symbol.dispose]`,
  `includes` (with `skippedElements`), `flatMap`, `chunks`, `windows`. All 990
  `built-ins/Iterator/prototype` variants pass on trunk `3a18c6b`.
- `Iterator.concat`, `Iterator.zip`, `Iterator.zipKeyed` (`src/iterables.js`,
  after `windows`), built on `__es.iterator_helper`. Their error messages reuse
  existing runtime strings, so they add no string literal data.

## Measurements

Shipping configuration (`FERROSCRIPT_AGENT_TEST_OPTIMIZED=1`).

| Set | Result |
| --- | --- |
| Tail list `/data/ferro-agents/lanes/tail-iterator.files` (212 variants, `concat`, `zip`, `zipKeyed`) | 204 pass, 8 fail |
| Stratified sample, `--sample-per-group 1` (559 variants) | 557 pass, 2 `syntax-rejected` (the same as trunk); no variant that passes on trunk fails |
| Minimal program output (`print(1);`) | 914,045 -> 928,233 bytes (+1.55%) |

The 8 remaining failures are runtime defects, not zip logic:

- `zip` basic-longest, basic-shortest, basic-strict (6 variants). The harness
  `verifyProperty(array, "length")` assigns 2^32-1, and the array length
  setter throws `RangeError` (the array length is a signed 32-bit value). A
  plain array fails the same probe. With the length and index property probes
  removed in a diagnostic copy, all three pass.
- `zipKeyed` basic-longest (2 variants). Under the harness a Proxy `get` trap
  that reads `key.split(...)` fails with `Cannot read property of null or
  undefined`. The same failure occurs on the reference trunk without any zip
  call.
- Separate defect: `Object.prototype.propertyIsEnumerable` returns `false` for
  an array index on a plain array (`getOwnPropertyDescriptor` reports
  enumerable). The harness uses it for index properties.

`Array.prototype.slice` in `vendor/jawsm/prepend.js` still assigns the undeclared
globals `result` and `n` (line 615 on this trunk), so a user global of that name
is overwritten. The helpers in this branch avoid `slice`.

## Not verified

- The merge-gate test set (`--lib --test js_regressions --test pipeline
  --test retained --test buffers --test modules --test cli --test benchmark`)
  was queued behind other agents' unit slots and was stopped before it ran.
  `tests/js/iterator-sequencing.js` passes in the lane's build, but the suite
  has not been run through the trunk script on this head.
- `scripts/perf-gate.py` (CPUs 6,7, reference `ferroscript-3a18c6b`) was not run.
- Zoo instruction counts are not measured. The concat, zip and zipKeyed code is
  not on any Zoo path that was measured.

## Notes

The `windows` buffer shift and `zip` round are linear in the window size or the
number of records per element; no benchmark was taken.
