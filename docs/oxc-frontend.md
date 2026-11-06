# Oxc frontend lane

Branch: `agent/oxc-frontend`, based on `6d9c628f`.

## Catch/var binding regression (batch 136)

The eager global fast paths trusted the catalog's set of non-root symbols.
Oxc can merge an Annex B catch/var redeclaration into a root symbol. Reads
then bypassed the catch environment even before the loop ran. While lowering
a simple catch binding, eager lowering now updates the existing non-global
name proof and suppresses folded `undefined` when shadowed. Both are restored
when lowering leaves the catch. Reads and assignment references share this proof.

This adds one compile-time set insertion/removal per affected catch, without
per-identifier frame searches or extra tables. Set capacity is bounded by
existing names plus active nested catches and is released with the script.
Unshadowed names retain their runtime fast path; catch names use the existing
general resolver. No runtime allocations, copied source or ABI changes.
No performance measurements were run; the integrator owns checkpoint gates.

Regression: `tests/js/oxc-catch-var-bindings.js`, covering script and function
catch/for-in collisions, strict functions, captures, outer-binding preservation,
assignment and a catch parameter named `undefined`.

Validation logs: `target/oxc-catch/` (uncommitted).

- JS regression: 2/2 pass, default and unoptimized.
- Requested Test262 selection: 1273/1283 pass at each optimization setting.
  The six catch-redeclaration variants that failed before the fix now pass.
  The ten remaining failures also appeared before the change: eight
  `annexB/language/global-code/*global-block-scoping.js` variants and both
  `language/statements/try/completion-values.js` variants.
- Final library suite: 391 passed, 0 failed, 20 ignored. Tests exercise
  both optimization settings where relevant. The retained layout fixture was
  corrected to print one joined string before this successful rerun.
- `git diff --check` and `scripts/agents.py check --path . --base HEAD` pass.
  The default worktree check flags only the inherited `src/conformance.rs`
  change already present at the starting head; this session did not edit it.
  A corrupt local incremental artifact initially caused linker errors.

Test262 paths for lane-check:

- `annexB/language/statements/try`
- `language/statements/try`
- `annexB/language`

## Interrupted stage 4 edits

Uncommitted layout/native-unit changes from the previous session are retained
for review. They migrate layout fingerprint spans to oxc, reuse checked syntax
for eager units and module layout compilation, and add a Unicode/source-layout
regression. They are not part of the catch fix commit.

After finishing that step, continue in order: preludes; hints and analysis;
non-tiered eval/Function; removal of vendor Boa crates. Stop starting new steps
at 18:40 EST. Remaining global block-scoping and completion failures need
baseline comparison by the integrator; this catch fix does not address them.
