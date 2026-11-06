# Lazy emission and direct preparation convergence

Branch `agent/lazy-emit`; merge parents `5c355ec8` and `02273996`.

## Combined implementation

- Tiered scripts use prep-wall's oxc-only direct preparation, including name,
  position, recipe and data-placement indexes and its data-only compiler view.
- Retain lazy factories, compact creation plans, deferred eligibility boundaries,
  immutable shared runtime metadata and the original native compilation path.
- `FunctionInput` carries independent `plan` and `script` controls. Plans avoid
  statement emission; script bodies retain completion-value tracking.
- Runtime configurations share one `Arc<Lookups>` containing thread-safe
  `OnceLock`s, including the precompiled script entry, rather than introducing
  a second cache or per-thread copy of the same immutable metadata.
- Cache identity: `tier0-direct-deferred-oxc-scope-v52`.
- The preparation-stack regression accepts the direct data-view phase as well
  as the older native runtime-fork phase. Output/data equality checks remain.

## Cost and ownership

Conflict resolution adds no cache, source copy or AST lifetime. Direct script
preparation keeps its minimal translator and shared canonical runtime names.
The imported recipe ABI index is bounded by its fixed call vocabulary.
The existing deferred bytecode cache remains bounded to 256 entries / 4 MiB.
Headers/plans and lazy eligibility remain available on the original path; direct
preparation still eagerly emits reachable supported bodies. No new instruction,
RSS or generated-size improvement is claimed for this merge.

## Validation and gate for step 2

Logs live under `target/lazy-converge/` (uncommitted).

- Final full library: **339 passed, 8 failed, 19 ignored**. The preparation-stack
  phase expectation was corrected and passes. Seven failures reproduce with
  prep-wall's existing test binary, copied read-only into this worktree and run
  under a host unit slot and memory limit.
- Inherited library failures: `tier0_browser_linked_page`,
  `tier0_data_entry_reuses_code_and_keeps_completion_private`,
  `native_shell_executes_leaf_summaries_without_whole_source_retry`,
  `interpreted_factory_can_keep_its_child_native`,
  `one_shot_backedges_wait_for_another_entry_without_osr`,
  `suspension_boundaries_keep_old_frames_interpreted`,
  `tier_boundaries_execute_and_tier_up`.
- The eighth final failure, `tier0_linked_units`, asserts three first-call native
  compilations at infinity instead of zero. The merge deliberately restores
  this lane's original zero-compilation assertion: prep-wall had relaxed it to
  permit native-only first calls. That relaxation conflicts with the requested
  validation invariant and is not retained.
- Full encode-checked linked corpus, **760 cases at each setting**:
  infinity: 18 failures, 3,092,538 interpreter entries, 1,911 compilations;
  threshold 2: 18 failures, 7,019 interpreter entries, 4,575 compilations.
  Both settings have exactly the same ordered failure signatures as full
  prep-wall binary runs over the same current fixtures.
- Failure sources in both linked settings/configurations: `atomics-wait-async`,
  `lazy-deferred-names`, `tier0-arrows`, `tier0-class-body-context` (also leaks
  59 registers), `tier0-class-context`, `tier0-deferred-factories`,
  `tier0-lazy-parse`, `with-statement`.

- Full encode-checked independent infinity corpus: **760 cases, 430 failures**,
  zero unchanged off failures. **414** failures hit the original zero-native
  assertion; 16 are other execution failures.
- Full encode-checked independent threshold-2 corpus: **760 cases, 16 failures**,
  zero unchanged off failures. These are the same eight source files listed
  above, each in both compiler configurations.

Step 2 is not attempted: the original zero-native invariant fails on the combined direct
path. No release probes or preparation measurements were run. This merge is a
reviewable convergence checkpoint, not a green execution checkpoint.

Integrator Test262 directories: `language/expressions/function`,
`language/expressions/arrow-function`, `language/expressions/object`,
`language/expressions/class`, `language/statements/function`,
`language/statements/class`, `language/eval-code`.

Next: address the direct-path failures with the preparation/class lane, then
reuse deferred eligibility and compact plans in direct emission. In particular,
retain and relocate the child-creation table when direct recipe lowering consumes
`Body.creations`; first-call emission requires that table without native compile.
