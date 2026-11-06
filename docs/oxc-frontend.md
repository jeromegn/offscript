# Oxc frontend: eager repair and native modules

Branch `agent/oxc-frontend`, starting at `9e5c62b3`. This session first repairs
ordinary eager oxc lowering before resuming the remaining Boa removal.

## Changes

- Merged `d31f049d` as `aabf72ad`, including batch 130's tier-0 arguments fix.
  Resolved the lazy cache identity to `tier0-arguments-shadow-oxc-eager-v85`.
- Ported the large-data-literal path to oxc: eligibility checks, compact value
  encoding, duplicate-key ordering, fresh realm-local objects, and unit-local
  key relocation. Both frontends share the existing text-key writer/cache.
  Holes, spreads, computed/numeric keys, shorthand, accessors, methods,
  `__proto__`, excessive depth and non-data values retain ordinary lowering.
- Retained stack-neutral boundaries for outlining large oxc bodies, blocks,
  var initializers and comma sequences. Derived constructors, suspension and
  resource scopes retain the existing restrictions. Small output stays flat.
- Reused an initializer's `$this` parameter instead of declaring a duplicate
  local when lowering a whole-module conformance batch.
- The aligned-name-cache test now starts its generated script with `0;`.
  Previously every string was a directive: the test depended on Boa emitting
  unused directives as string data. Oxc correctly omits them. Ending the
  prologue preserves the intended cache/layout/GC test on actual expressions;
  no runtime cache behavior or assertion was weakened.

The starting commit replaces conformance preflight with oxc. The user explicitly
authorized that protected adapter change; merge with
`--allow-protected src/conformance.rs`. No new adapter changes in this repair.

## Cost and lifetime audit

Large literals replace per-value Wasm construction with existing bulk runtime
construction, reducing native code and compilation work (expected, unmeasured).
Eligibility is bounded to depth 64, like the legacy path; nested small literals
still repeat eligibility scans. Encoding writes UTF-16 directly to the byte
buffer without an intermediate string vector. Small object duplicate detection
uses a linear list; larger objects use a compile-local position map. Names use
the translator's existing interner and text-key cache, with its existing lifetime.
No AST, source root, new guest cache, or request bookkeeping is retained.

Outlining moves owned instruction vectors, never clones ASTs or growing bodies.
Boundary metadata is temporary; var declarations with only one initializer avoid
allocating it. The existing splitter controls chunk size, shared locals, exception
liveness and safe fallbacks. Runtime object identity, attributes and realm
prototypes are still provided by the same data decoder as Boa.

No checkpoint measurements or performance gates were run. RSS, instruction,
page-load and Zoo comparisons belong to the integrator's lane-check.

## Checks

Logs: `target/oxc-eager-repair/` (uncommitted).

- Focused `independent_data_literals_resolve_keys_in_each_realm`: pass.
- Full `scripts/agent-cargo.sh test --lib`: **374 passed, 0 failed, 20 ignored**;
  all seven reported regressions pass, including the outlining size assertions.
- Test262 `language/expressions/object` + `language/statements/variable`:
  **2561/2561 pass at both optimization settings**, rechecked using the rebuilt
  CLI in `target/oxc-modules/test262-repair-checked*.log`.
- Encode-checked linked threshold-2 corpus: **906 variants, 0 failures**,
  12525 interpreter entries and 4755 compilations.
- Encode-checked independent threshold-inf corpus: **906 cases, 0 regressions**,
  zero unchanged-off failures and zero native bodies/contexts/promotions.
- `oxc-native-eager-child` ordinary JS regression: pass (unoptimized).
- `scripts/agents.py check --path .` reports only the inherited, authorized
  `src/conformance.rs` path. `git diff --check` passes.

## Stage 4: native module wrappers

`src/oxc_module.rs` now builds the module record JSON and generator wrapper from
checked oxc syntax. Whole-module bundles attempt it before constructing a Boa
AST. Supported linked modules use one oxc parse/semantic/catalog pass and lower
inside its arena lifetime; no Boa parse or script/wrapper AST is built. Import and
export declarations are moved into the wrapper body, preserving original spans
for function/class source descriptors and tagged-template identity.

The runtime module protocol is unchanged: canonical import/export bindings,
namespace reexports, default-expression snapshots, anonymous default names,
attributes and top-level-await generators still use the existing linker.
Module bindings remain in Scope storage. `import.meta` and dynamic import use
the existing hidden bindings and runtime helpers. Classic dynamic import passes
undefined as its referrer, so resolution uses the host's current script key.

Unsupported syntax/import phases, recorded-layout mode and lazy module policy
retain the Boa fallback. The `FERROSCRIPT_EAGER_FRONTEND=boa` comparison switch
still covers module lowering. Module graph discovery and feature analysis still
use Boa; the shared key ABI still takes its thin interner/Identifier types.
This step does not claim complete module frontend removal.

Preparation state is bounded by one source and released after compilation.
Request and imported-name indexes avoid repeated linear searches. Data-only
modules avoid hashing/registering unused function source. Source descriptors
reuse the original shared source and existing registration lifetime. The callback
is borrowed on the stack; it is never boxed or retained in a compiled artifact.
Import arguments live in locals across suspension, and scratch roots are cleared
before invoking the runtime. Import and registration calls use the existing
scalar ABI when enabled, with the general argument-array fallback otherwise.
These remove avoidable AST copies and argument arrays by inspection; no timing,
RSS or instruction benefit was measured.

Checks for this step (`target/oxc-modules/`):

- Module library tests: 2/2 pass, with native-module statistics confirming use.
- Whole-module Unicode/linked-eval bundle library test: pass.
- Existing `modules` integration target: 20/20 pass, including classes,
  generator hoisting, typed hints, namespace identity, reexports and source text.
- Full library suite on final source: **374 passed, 0 failed, 20 ignored**
  (`lib-verified.log`).
- Rebuilt CLI, Test262 module-code + dynamic-import: 1762/1762 at both settings;
  import.meta: 27/27 at both settings. Final scalar-call checks pass;
  `test262-verified*` and `test262-meta-verified*` use the final rebuilt CLI.
- Rebuilt CLI, object/variable directories: 2561/2561 at both settings.
- Earlier failed dynamic-import reports used the new emitter's incorrect empty
  classic referrer; use `*-checked*` and `*-verified*` reports after the fix.
  The wrapper does not rebuild the CLI: rebuild it explicitly before Test262.

## Remaining stage 4 work

Next: complete module graph discovery/feature analysis and layout/lazy fallback
migration, then runtime preludes, remaining Boa syntax/scope/feature analysis,
typed hints, probes, REPL and non-tiered eval/Function lowering. Keep the Boa
comparison switch until these consumers are migrated; delete vendor Boa crates
and Cargo entries only after production and test references are gone.
