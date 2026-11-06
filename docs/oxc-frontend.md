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

## Stage 4: layout and eager native units

Correction to `2b4444d3`: declaration-site collection now uses an explicit
builder flag. Checking `catalog.direct` during construction was premature and
misclassified deferred declarations as expressions. Recursive declarations then
fell back to native compilation, breaking interpreter-only and background paths.
`oxc-deferred-declarations.js` covers recursive declarations. The full library
suite passes after correction: 391 passed, 20 ignored, including both tier
boundary tests and background tests (`target/oxc-preludes/lib-declarations-fixed.log`).

Reviewed and finished the retained edits in layout, module and unit compilation.

- Layout fingerprints borrow oxc function-body UTF-8 spans. Removed Boa's
  line/scalar conversion tables. Fingerprinting checks the source budget before
  walking syntax and stops requesting sources when function/reference limits
  are full. Span collection uses one vector rather than converting two vectors.
- Eager initial/page units prepare all checked oxc scripts before mutating the
  translator, preserving the all-or-fallback boundary. The arena/catalogs are
  compile-local. Layout fingerprinting borrows that same syntax.
- Dynamic eager classic-script units now take the same direct path, including
  tracked/independent snapshots. The catalog collects canonical names only when
  tracking requires them, in its existing walk. Native name collection omits
  the unused direct-tier declaration-end set. Canonical names remain UTF-16
  sorted and support lone surrogates. Semantic syntax errors keep their dynamic
  SyntaxError classification.
- Native module units now accept recorded layouts. Fingerprints are collected
  before constructing the wrapper and passed to placement; no Boa AST is needed.
- The new `oxc-layout-sources` fixture covers Unicode source offsets, nested
  functions/arrows, strictness, private fields, generators and async functions.
  Its unit test compiles three source revisions at both optimization settings.

No unit format or runtime ABI changes. Expected preparation savings: eliminate
Boa syntax and the second oxc/catalog pass from eager units and dynamic classic
scripts, and eliminate Unicode offset tables from layout fingerprints. Owned
canonical-name buffers exist only for tracked scripts and are consumed before
lowering. Unsupported syntax retains the existing compatibility fallback.
No checkpoint measurements were run; time/instructions/RSS/output effects are
unmeasured. Remaining costs include the initial catalog, optional canonical-name
sorting, native IR and passes, plus the compatibility frontend on ordinary lazy
selection/fallback paths. This step does not claim removal of those lazy paths.

Validation: `target/oxc-layout/` (uncommitted).

- Full library suite after adding the dynamic path: 391 passed, 20 ignored.
- After omitting the unused native declaration-end set: focused layout tests,
  7 passed, 4 ignored (both optimization settings inside the relevant tests).
- Module-code + dynamic-import Test262: 1762/1762 at each optimization setting.
- Earlier final-source JS fixtures: 4/4 pass, both optimization settings.
- `git diff --check` and the step-relative agents check pass.

Additional Test262 paths for lane-check: `language/module-code` and
`language/expressions/dynamic-import`.

Next: preludes, then hints/analysis, non-tiered eval/Function, and vendor Boa
removal. Ordinary lazy selection and compatibility fallback references still
need migration before deletion. Start no new step after 18:40 EST.
