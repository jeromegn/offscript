# Oxc native script and class frontier

Branch `agent/oxc-frontend`; session base `2f398840`.
The complete no-Boa goal remains unfinished. No unit format or cache identity changed.

## Script and borrowed-frame ABI

- Deferred classic scripts now lower directly from oxc. Script declarations keep
  the caller's global Scope, validate all global names before instantiation, and
  use the existing script boundary/hoisting marker. Top-level `this` is global.
- Script completion is invocation-local, including directive values, empty
  control-flow completions, catches and normally completing finalizers. Real
  child functions have independent completion behavior.
- Supported creator/expression helpers borrow their interpreter frame. They do
  not allocate a function Scope or declare their own `arguments`. Raw frame
  access retains the generic ABI and its trailing WAT separator.
- Current borrowed tags: creator, regexp, supported class/object expressions,
  async/generator expressions, and anonymous-class assignments. Statement,
  declaration, variable-initializer and template-object helpers retain fallback.
- Script statements move into the body adapter without AST copies. Unsupported
  script syntax rejects before catalog construction. Owned catalog construction
  now releases semantic tables before native IR generation on both body paths.
- Direct eval, with, unsupported class shapes and other unsupported syntax retain
  the checked legacy fallback.

## Named classes and static private elements

- Native class declarations predeclare their outer mutable lexical binding.
  Named expressions/declarations create an independent inner const binding,
  preserving TDZ, shadowing, identity, captures and complete class source sites.
- Classes without heritage keep straight-line setup. Heritage paths restore
  the outer scope on abrupt completion. Completed scope/value roots are cleared.
- Static private methods, generators and accessor pairs use the existing private
  descriptor/brand runtime. Getter/setter halves share a descriptor; repeated
  class evaluations get independent environments. Private names remain absent
  from ordinary own keys and methods retain their private function names.
- Private-name indexing materializes only for classes with private elements.
  Public classes allocate no private map or descriptor vector. The legacy class
  seam retains its existing shape guard; native support uses a separate plan.
- Fields, instance private elements, static blocks, computed keys and nontrivial
  heritage remain guarded fallbacks.

## Validation

- Clean linked and independent helper selections: **96 variants each**, zero
  failures/regressions, threshold 2, both default and unoptimized options.
- Same 44 preexisting script-helper cases, requests / oxc / Boa:
  **95 / 6 / 89 -> 95 / 52 / 43**. Thus 46 requests (23 helpers in both
  configurations) leave Boa. This is a filtered selection, not full-corpus data.
- Expanded helper selection including the new regression and borrowed creation
  cases: **139 / 96 / 43**. The new script ABI regression alone is **2 / 2 / 0**.
- Test262 `language/literals/bigint`: **118/118** at threshold 2, repeated with
  `FERROSCRIPT_AGENT_TEST_OPTIMIZED=1`: **118/118**.
- Class selection: **44 linked and 44 independent variants**, zero failures or
  regressions at threshold 2. Same 20 preexisting sources, relative to session
  base: **368 / 285 / 83 -> 368 / 299 / 69** requests / oxc / Boa. This comparison
  includes both session steps; it is not an isolated performance measurement.
- New class regression: **14 / 14 / 0**. Both new regressions pass strict
  no-Boa assertions in linked and independent execution (four variants each,
  **16 / 16 / 0**), including class source text and private environment lifetime.
- Each new JS regression passes ordinary whole-module execution with both
  default and unoptimized options.
- Current CLI Test262 class selection: **36/42** in both optimization settings:
  six name-binding files plus 15 private-static method/accessor files under
  `language/statements/class/elements`. All six failures (three direct-eval
  visibility files, both modes) exactly match `target/baseline-ferroscript`:
  TypeError, `Dynamic compilation of this source is not supported`.
- The final BigInt and class Test262 runs explicitly rebuilt the CLI first;
  `agent-test262.sh` itself uses the existing binary.
- Diff checks and `scripts/agents.py check --path .` pass.
- An initial misplaced test filter ran unrelated ignored diagnostic tests; their
  missing-input failures were discarded. The clean runs above each ran exactly
  the requested corpus test. Receipts: `target/remaining-native/script-clean-*`.

Integrator Test262 directories: `language/literals/bigint`,
`language/statements/class/name-binding`, `language/statements/class/elements`.
Also consider `language/global-code` for cross-script global declarations.
Focused receipts are `target/remaining-native/{script-clean-*,class-selection-*,
abi-assert-*,*-test262-current*,class-eval-baseline-test262.log}`.

## Costs and remaining work

Expected preparation saving: one Boa parse, compatibility scope materialization
and Boa lowering per accepted helper. No new runtime helper, persistent cache,
host crossing or retained AST. Borrowed entries avoid an ordinary-function Scope
allocation. Script name vectors and native metadata live for one compilation;
completion and scope snapshots are bounded by source syntax. Finalizer completion
scratch can remain live until function exit on an abrupt finalizer.

Zoo, generated code size, preparation instructions and peak RSS are owned by the
integrator's lane check; this session does not claim new performance measurements.
The ordinary function execution path adds no runtime completion bookkeeping.
Named/private classes allocate the scope their identity/capture semantics need;
private descriptor and brand allocations use the existing runtime. Compiler-only
class plans gain an empty private vector and methods gain optional slot metadata;
private layouts and indexes die after lowering. Aggregate layout/RSS is unmeasured.

Next: class/private fields and instance private branding, computed class keys and
heritage, then for-of, Annex B block functions, optional chains and wide calls.
Eager eval-child fallback and streaming argument lowering remain open.
