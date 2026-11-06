# Lazy emission integration merge

Branch: `agent/lazy-emit`; merge parents `86e2683b` and `6ae5ed7f`.
This session merges only `agent/tier0-phase1`, including authoritative oxc
native scope storage (stage 2b). `agent/prep-no-boa` is not merged.

## Resolution

- Keep lazy factories, shared runtime metadata and compact creation plans.
- Keep the authoritative `FunctionCatalog`, scope materialization, early-error
  validation and catalog fields from the integration branch.
- Retain both deferred/source metadata and `Body::has_direct_eval`.
  Eager emission still rejects direct eval under a private class environment;
  the deferred eligibility scanner already rejects eval references.
- First-call emission now builds `FunctionCatalog` from its exact parsed wrapper
  source, including the private-method class wrapper. This replaces the removed
  `islands::field_captures` API and builds the catalog once per emission.
- Combined cache identity:
  `tier0-data-islands-script-record-deferred-oxc-scope-v50`.

## Cost and ownership

The merge preserves on-demand emission and shared immutable metadata. The
additional direct-eval flag introduces no allocation or retained roots. The
first-call catalog is transient and reused across emission branches; nothing
new is cached or retained. Preparation still parses/scans with oxc, while
unsupported deferred bodies retain the native fallback. No new performance,
RSS, code-size or preparation measurements were run; checkpoint measurements
belong to the integrator. Prior preparation gains are expected, not remeasured.

## Validation

All requested corpus runs use `FERROSCRIPT_CHECK_ENCODE=1` and the exact
`tier0::tests::tier0_js_corpus` test. The harness covers default and unoptimized
compiler configurations in every invocation.

Focused filter: `tier0-deferred,tier0-small-script-preparation,prelude_globals,
lexical-environments,lexical-locals,async-lexical-locals,tier0-iteration-handlers,
oxc-`. This includes the five lazy-emission fixtures and integration fixtures.
Infinity: 30 cases, zero failures. Threshold 2: 30 cases, zero failures.

Full infinity corpus: 748 cases, 4,811,393 interpreter entries,
123 native compilation attempts, zero failures.
Full threshold-2 corpus: 748 cases, 7,887 interpreter entries,
3,511 native compilation attempts, zero failures.
Native caching stayed enabled, so compilation counts are not comparable with
the preceding cache-disabled checkpoint. `git diff --check` and
`scripts/agents.py check --path .` pass.
Logs: `target/lazy-emit-merge/` (not committed).

The initial command put the Rust filter before the wrapper separator and also
ran unrelated ignored probes. It was stopped, then the exact corpus rerun passed.
That accidental invocation reported independent-linker execution failures in
`lexical-environments.js` and `oxc-catalog-layouts.js` at infinity in both
compiler settings. These are outside the requested linked-unit corpus, were
not investigated, and should not be interpreted as a clean independent-linker
result. Several measurement probes also lacked their required environment.

## Handoff

Lane-check Test262 directories: `language/statements/for`,
`built-ins/Promise/all`; additional scope coverage:
`language/statements/for-in`, `language/statements/for-of`,
`language/expressions/class`, `language/eval-code`.
No Test262 or checkpoint/performance gate was run this session.
Next: integrator lane-check and preparation/performance comparison. The later
prep-no-Boa merge must preserve the combined expression-emission path.
