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

## Stage 4: runtime preludes

- Runtime scripts, including dynamic/module helpers and configured browser
  bindings, now prepare and lower with oxc. Optional async-iteration, Temporal
  and Intl preludes use the same path. Compatibility syntax retains the
  source-ordered interner barrier and remains available behind the A/B switch.
- A compile-local frontend packet distinguishes oxc syntax from remaining Boa
  consumers. Runtime optional engines stay included without analyzing helper
  implementation details. Async-iteration detection uses oxc syntax and with
  detection reuses catalog scope facts.
- Native-code closures use packed arity/strictness without source descriptors,
  hashing or retained source. User closures keep their original descriptors.
  Metadata appends directly into the creation buffer, avoiding a temporary
  instruction vector per function. Native classes skip source-offset scans.

Preparation cost: runtime sources previously built both an oxc catalog and a
Boa compatibility tree. They now keep one oxc tree/catalog until lowering;
all syntax, catalogs and the arena are released at the compilation boundary.
The shared arena retains parsed prelude syntax through that boundary, while
catalogs drop as each script lowers. No new process cache or guest allocations.
Expected parse/copy savings and generated-code performance are unmeasured;
the integrator owns instruction/RSS/Zoo/output checks. No unit format changes.

Validation: `target/oxc-preludes/` (uncommitted).

- Full final-source library suite: 391 passed, 20 ignored.
- Runtime source-embedding check also passes with Boa fallback forbidden
  (`FERROSCRIPT_OXC_NATIVE_STATS=assert`).
- Prelude/declaration JS regressions: 4/4 pass, both optimization settings.
- Filtered declaration corpus at threshold inf: 2 variants, 70 interpreter
  entries, zero native compilations, no failures.
- Function/prototype/toString + AsyncGeneratorFunction Test262: 206/206 at
  both settings. Step-relative agents check and diff whitespace check pass.
- An earlier overlapping rebuild invalidated subprocess tests; the stable
  rerun exposed the declaration-site bug above. Its correction restores all
  tier/background tests. No temporary diagnostics remain in source.

Additional Test262 paths: `built-ins/Function/prototype/toString` and
`built-ins/AsyncGeneratorFunction`.

Next: hints/analysis, non-tiered eval/Function, then vendor Boa removal.
Ordinary lazy selection and compatibility fallback references still need
migration before deletion. Start no new step after 18:40 EST.
