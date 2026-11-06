# Oxc frontend: eager default gate repair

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
  **2561/2561 pass at both optimization settings**.
- Encode-checked linked threshold-2 corpus: **906 variants, 0 failures**,
  12525 interpreter entries and 4755 compilations.
- Encode-checked independent threshold-inf corpus: **906 cases, 0 regressions**,
  zero unchanged-off failures and zero native bodies/contexts/promotions.
- `oxc-native-eager-child` ordinary JS regression: pass (unoptimized).
- `scripts/agents.py check --path .` reports only the inherited, authorized
  `src/conformance.rs` path. `git diff --check` passes.

## Remaining stage 4 work

Resume modules, runtime preludes, Boa syntax/scope/feature analysis, typed hints,
probes, REPL and non-tiered eval/Function lowering. Keep the Boa comparison
switch until these consumers are migrated; delete vendor Boa crates and Cargo
entries only when production and test references are gone. Keep module,
eval/Function and prelude Test262 selections with their migration commits.
