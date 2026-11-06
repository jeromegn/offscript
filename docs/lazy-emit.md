# Lazy emission: preserve preparation-time fallback boundaries

Branch: `agent/lazy-emit`, based on `f3f926b0`.

## Fix

The deferred eligibility scan admitted bodies which the real emitter or its
isolated source reparse could not handle. Their placeholder survived selection,
then the first call compiled natively below the tier-up threshold.

- Inspect shared AST nodes, including assignment targets and property keys,
  for private/super contexts and unsupported BigInt/meta/debugger constructs.
- Extend the existing nested depth walk to detect enclosing private/super
  requirements. Such owners keep their original contextual preparation path.
- Reject duplicate semantic parameter symbols and special binding names from
  deferred eligibility. Keep self-referencing named expressions on the original
  eligibility path; named expressions without self references can still defer.
- Limit the allocation-free duplicate scan to 32 parameters; larger signatures
  use ordinary eager eligibility/emission.
- A failed deferred eligibility check still runs the original emitter. Thus
  previously supported contextual bodies retain prepared bytecode, while
  previously unsupported bodies retain their preparation-time native boundary.
  Ordinary supported functions still emit bytecode on first call and compile
  natively only on promotion.
- Bump the tiered cache identity to `...deferred-oxc-scope-v51` so old cached
  placeholders cannot preserve the rejected eligibility decisions.
- Add `tests/js/tier0-deferred-eligibility.js` covering the affected boundaries.
  No existing assertion or runner was changed.

## Cost and ownership

The common path adds scalar checks to existing AST/depth walks, a borrowed
self-name, and bounded symbol-ID comparisons for parameters. No new traversal,
heap allocation, cache, copied source, or retained root is introduced by these
checks. The existing bytecode cache remains bounded to 256 entries / 4 MiB.
Context-dependent and unsupported bodies do more preparation than the buggy
placeholder path, avoiding failed first-call parsing and native compilation.
All other lazy emission and compact creation-plan machinery remains intact.

No instruction, RSS, code-size or page measurements were run: those belong to
the integrator. Preserving the previous preparation gains is an expectation,
not a new measurement. Conservative contextual guards can eagerly emit some
self-contained nested-class cases; a richer reparse context is future work.

## Validation

Logs are under `target/lazy-emit-fix/` (uncommitted).

- `--lib -- tier0::tests::`: 7 passed, 1 ignored, including both originally
  failing tests, with unchanged assertions. The boundary test checks thresholds
  0, infinity and 2 in both compiler configurations.
- Focused encode-checked linked corpus, both compiler configurations:
  infinity: 22 cases, 3,511 entries, **0 native compilations**, 0 failures;
  threshold 2: 22 cases, 587 entries, 265 compilations, 0 failures.
  Filter: `tier0-deferred,tier0-class-body-context,tier0-class-context,`
  `tier0-boundaries,tier0-factory-native-child,oxc-catalog-layouts,`
  `lexical-environments`.
- Focused independent corpus at infinity and 2: **218 cases each, 0 regressions**.
  Infinity retains the unmodified assertion of zero first-call compilations.
  Filter: `tier0-,oxc-,lexical-,async-,class-,function-,destructur,arguments`.
- Additional independent infinity selection: 192 cases, 0 regressions;
  filter `array,object,promise,generator,eval,typed,math,string,scope`.
- Deferred-emission unit tests: 6 passed.
- New ordinary JS regression: default and unoptimized configurations passed.
- `git diff --check` and `scripts/agents.py check --path .` passed.

Full library/corpus checkpoint runs, Test262, and performance measurements are
left to lane-check as instructed. Test262 selections for the integrator:
`language/expressions/function`, `language/statements/function`,
`language/statements/class` (private assignment targets and nested super).
Next: run lane-check, verify the full zero-compilation invariant at infinity,
and compare preparation instructions against the prior 5.07G / 4.68G result.
