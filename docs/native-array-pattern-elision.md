# Native array-pattern elisions

Port of the native correctness change in `e38481b6`, without its tier-zero
changes. Array-pattern holes call the cached iterator `next`, validate its
result, and read `done`, but must not read the result's `value`. Previously
`pattern_iterator_step` always called the value-reading `$fs_iterator_step`,
so a skipped value getter could run or throw in declarations, assignments, and
parameters.

The translator emits `$fs_iterator_elision_step` once, on the first native
array-pattern elision in a module. It calls the existing `get_iterator_next`
and `is_iterator_done` primitives and returns the existing exhausted marker or
null. Non-hole elements retain the existing value-reading helper and its
intrinsic fast paths. There is no AST prepass, additional global, cache, or
runtime root. The per-hole compile-time function-name lookup reuses the
module's existing index. Linked units and lazy function batches carry their
own helper only when needed, rather than expanding the shared runtime.

The existing destructuring code marks a step done before invoking guest code
and clears that flag only after a successful non-exhausted step. This preserves
abrupt-completion and IteratorClose behavior. Intrinsic iterator `next` still
computes its own values (including indexed array getters); skipping the result
value must not skip these effects. The helper uses the general next protocol,
which can construct intrinsic iterator result objects, rather than the
value-reading helper's result-object-free intrinsic paths. Those allocations
are temporary; there is no added persistent state or unbounded retention.
Runtime allocation traffic and timing were not benchmarked here.

## Validation

`tests/js/native-array-pattern-elision.js` has exact stdout generated and
checked with Node v26.13.0. Before the fix, both `default` and `unoptimized`
failed: skipped value getters were logged and the poison iterator printed
`poison 3 0 3` instead of Node's `poison 0 3 0` (reads, closes, failures).
Both configurations pass after the fix. Coverage includes let/const/var,
assignment, function and arrow parameters, consecutive/trailing holes,
exhaustion/defaults, throwing skipped getters, abrupt next/done, closing, and
intrinsic array indexed getters. Whole modules, linked runtime, and lazy
execution match Node.

Shipping Test262: all 2,755 variants in the five requested destructuring
directories pass before and after, with no passing variant lost. The stratified
sample passes all 559 variants before and after in shipping configuration and
all 559 after without optional optimizations.

The complete requested Cargo gate passed with
`FERROSCRIPT_JS_VARIANTS=default,unoptimized`: 606 JavaScript cases,
299 library tests (15 ignored), 9 pipeline, 20 modules, 12 CLI, 5 buffers,
4 benchmark, and 6 retained tests. `python3 scripts/agents.py check --path .`
and `git diff --check` also pass. Test262 shipping measurements were recorded
with `scripts/test262-progress.py record` in separate measurement files.
Local logs and before/after artifacts are under `target/native-elision/`.

## Output size

Whole-module CLI compilation, same test262-profile build configuration before
and after; all seven non-elision outputs are byte-identical, not just equal in
length. No fixed runtime code growth is imposed on these programs.

| Program | Before bytes | After bytes | Change |
| --- | ---: | ---: | ---: |
| Minimal `print(1)` | 968,954 | 968,954 | 0 |
| Zoo raytrace | 1,512,550 | 1,512,550 | 0 |
| Zoo richards | 1,483,937 | 1,483,937 | 0 |
| Zoo navier-stokes | 1,488,750 | 1,488,750 | 0 |
| Zoo deltablue | 1,501,962 | 1,501,962 | 0 |
| Zoo splay | 1,008,020 | 1,008,020 | 0 |
| Zoo crypto | 1,596,032 | 1,596,032 | 0 |
| Elision regression | 982,412 | 982,468 | +56 |

The elision regression has many holes but only one helper. This is measured
encoded Wasm growth; it is not a resident-memory measurement. The merge queue
runs the performance gate separately.
