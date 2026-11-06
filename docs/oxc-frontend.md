# Oxc frontend lane

Branch `agent/oxc-frontend`, session starting at `6d9c628f`.

## Commits and behavior

- `72c6b84c`: fix batch 136 catch/var resolution. Oxc can merge an Annex B
  catch/var redeclaration into a root symbol. Eager lowering now temporarily
  adds the catch name to its existing non-global proof and suppresses folded
  `undefined` when shadowed. Reads and assignments share that proof. No
  per-identifier frame search, extra tables or runtime allocation.
- `2b4444d3`: reuse checked oxc syntax for eager initial/page units and dynamic
  classic scripts, including tracked/independent snapshots and recorded layouts.
  All initial scripts prepare before translator mutation. Tracked scripts collect
  canonical names during the catalog walk; untracked scripts skip that work.
  Layout fingerprints use oxc byte spans, eliminating Boa line/scalar correction
  tables. Source/function/reference budgets stop work before excess traversal.
  Native module units accept recorded layouts without a compatibility AST.
- `e0767951`: correct declaration-site collection introduced by the previous
  commit's final allocation reduction. It must use an explicit builder mode;
  `catalog.direct` is set later. Mislabeling declarations as expressions caused
  recursive bodies to fall back to native compilation and broke background
  acknowledgement. The correction restores all tier/background tests.
- `ab8dd516`: oxc runtime preludes, including dynamic/module helpers and browser
  bindings. Optional async iteration, Temporal and Intl use the same path.
  Builtin closures retain native-code source/packed arity without descriptors,
  source hashing or source retention. Metadata appends into the creation buffer
  without an intermediate instruction vector; native classes skip offset scans.
- `85eb321e`: hints/analysis; ordinary backend scripts also prepare with oxc. Feature
  selection uses checked semantic IDs and lowers the same tree. Already-known
  requirements carry across scripts; an empty compatibility program allocates
  no legacy analyzers. Hints attach to native body/expression pointers, including
  expression-bodied arrows, preserving parameter-default visitation order.

The numeric-key proof follows initializer/assignment dependencies and all
semantic writes. It invalidates unknown/destructuring writes, parameters/var
collisions, loop-head values, catch bindings, script object vars and Annex B
block-function copies. Reverse edges propagate invalidity without repeated
chain scans. Proof tables materialize only for an uncertain computed key.
The existing reason fixtures now compare inclusion decisions with oxc too.
This caught and fixed missing constructor-property `new` calls and optional
reflective accesses such as `JSON?.stringify(x)`.

Detailed `*_REASONS` diagnostics, function probes, explicit Boa A/B selection
and unsupported native syntax retain compatibility paths. After the first
fallback, subsequent sources stay behind its ordered diagnostic barrier.
Whole-module eval/import capability rejection remains in force.

The final eager-dynamic step lowers non-tiered eval and Function-family requests
from checked oxc syntax. Eval declaration instantiation preserves caller lexical
and var environments, strict isolation, configurable globals, `this`, new.target
and declaration property order. Function constructor display sources insert the
anonymous name only in source metadata, preserving UTF-16 nested source offsets.
Caller-private token/nested-eval and super-call contexts conservatively retain
the established compatibility fallback before IR mutation. Unused private-name
lists are omitted only when that caller context cannot be consumed later.

## Cost and lifetime audit

Expected preparation savings: remove Boa syntax and the second oxc parse/catalog
from eager units, eager dynamic requests, runtime preludes and backend programs; replace four
legacy feature traversals with one shared pass. No checkpoint measurements were
run. Instructions/time/RSS/Zoo/output effects are unmeasured and remain the
integrator's responsibility.

Syntax, catalogs, semantic/proof tables and hints are compile-local. Only four
feature flags survive semantic analysis. Canonical-name buffers exist only for
tracked dynamic scripts and are consumed before lowering. Shared parse arenas
retain syntax until that compilation ends; catalogs drop as scripts lower.
No new persistent cache, guest allocation, runtime ABI or unit format changes.
Remaining costs include parsing/scopes/catalog construction, native IR/passes,
optional name sorting, and compatibility paths listed below.

## Validation

Logs under `target/oxc-catch/`, `target/oxc-layout/`, `target/oxc-preludes/` and
`target/oxc-analysis/` and `target/oxc-eval/` are uncommitted.

- Final eager-dynamic library suite: **391 passed, 0 failed, 20 ignored**.
- Feature tests: **25 passed, 2 ignored**, comparing existing reason fixtures
  against native inclusion decisions; later full library run includes added
  compound-assignment, template-affix and catch-binding cases.
- Hint integration tests: **6 passed** (`--test modules -- hints`), including
  wrong hints, module boundaries, parameter shapes and shared typed-array views.
- JS feature/catch/prelude fixtures: **6 passed**, both optimization settings.
  Prelude/declaration fixtures separately passed **4/4** at both settings.
- Filtered declaration corpus, threshold inf: **2 variants**, **70 interpreter
  entries**, **zero native compilations**, no failures.
- Runtime source-embedding check passes with Boa fallback forbidden
  (`FERROSCRIPT_OXC_NATIVE_STATS=assert`).
- Catch Test262 selection: **1273/1283** at both settings. All six previously
  failing catch-redeclaration variants pass. Ten failures also appeared before
  the change: eight Annex B global block-scoping variants and both
  `language/statements/try/completion-values.js` variants.
- Module-code + dynamic-import Test262: **1762/1762** at each setting.
- Function/prototype/toString + AsyncGeneratorFunction: **206/206** at each.
- Optional-chaining + new: **194/194** at each.
- Eager-dynamic source/context/with unit checks pass, including actual linked
  execution of `oxc-dynamic-native.js`. Final caller-private nested-eval guard
  passes the focused source test after the full library run. Ordinary JS fixture
  passes both settings; dynamic code there is guarded by feature detection.
- Eval-code + Function Test262: **1339/1347** at both settings. The same eight
  failures were reproduced against preceding commit `85eb321e`: two variants
  each of derived-return-val-realm, derived-this-uninitialized-realm,
  direct/new.target-arrow and direct/super-call-arrow. No new failures.
- GeneratorFunction + AsyncFunction: **82/82** at each setting;
  AsyncGeneratorFunction separately **46/46** at each.
- Diff whitespace and step-relative agents checks pass. The default agents
  check flags only the inherited `src/conformance.rs` change already present
  at session start; this session did not edit it.

An earlier overlapping test-binary rebuild invalidated subprocess tests.
Subsequent stable runs exposed the declaration bug, then passed after its fix.
No temporary diagnostics remain in source.

Test262 directories for lane-check:

- `annexB/language/statements/try`, `language/statements/try`, `annexB/language`
- `language/module-code`, `language/expressions/dynamic-import`
- `built-ins/Function/prototype/toString`, `built-ins/AsyncGeneratorFunction`
- `language/expressions/optional-chaining`, `language/expressions/new`
- `language/eval-code`, `built-ins/Function`, `built-ins/GeneratorFunction`,
  `built-ins/AsyncFunction`

## Next

Vendor Boa removal remains blocked by actual consumers: ordinary lazy
selection/lowering, module lazy fallback, detailed feature diagnostics, function
probes, unsupported syntax and caller-context fallbacks, plus interner/type APIs.
Port these before deleting vendor/boa-*; keep the A/B switch until then. The
known eval realm/arrow errors above are a separate correctness follow-up.
No new step started after 18:40 EST; no checkpoint measurements or gates run.
