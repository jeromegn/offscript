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
- Diff checks and `scripts/agents.py check --path .` pass.
- An initial misplaced test filter ran unrelated ignored diagnostic tests; their
  missing-input failures were discarded. The clean runs above each ran exactly
  the requested corpus test. Receipts: `target/remaining-native/script-clean-*`.

Integrator Test262 selection: `language/literals/bigint`, plus
`language/global-code` for cross-script global declaration behavior.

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

Next: class/private fields and instance private branding, computed class keys and
heritage, then for-of, Annex B block functions, optional chains and wide calls.
Eager eval-child fallback and streaming argument lowering remain open.
