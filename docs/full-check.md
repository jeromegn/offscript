# Full correctness sweep

Starting commit: `41c09d51` (merged `test262/trunk` before testing).
Evidence and scratch: `target/full-check/`; full Test262 reports under
`target/test262-agent/`. Reference snapshot: `target/full-check/reference.json`
(original `/data/ferro-agents/trunk-status.json`, same starting commit).

## Checks in progress

- All 102,994 Test262 variants, all scopes: tier threshold 2, with and without
  optional optimization passes; matching non-tiered runs at both settings.
- Full tier 0 corpus at 2, `FERROSCRIPT_CHECK_ENCODE=1`: PASS, 976 cases,
  13,302 interpreter entries, 4,545 promotions, 576.85 seconds.
- Full independent corpus at inf: PASS, 976 cases, zero regressions or
  inherited failures, 67.32 seconds. JS regressions at both settings running.
- All integration targets compile after the repairs below (327 targets);
  execution pending, explicitly authorized for this lane.
- Initial attempts lacked the pinned suite; fetched it with the wrapper.
  An initial corpus filter before `--` ran unrelated ignored tests; discarded
  that attempt and restarted with the exact filter after `--`.

## Fixes

### Stale integration compiler options

All-integration compilation failed with E0063: `JavascriptOptions` literals
omitted `regexp_engine` and `normalizer`. First-parent `git bisect
--no-checkout` using the source-level missing-field predicate identified
`10238939b24714a58a268b5807c6b6cb4c74cee2` (regexp-elision merge).
Bisect evidence: `bisect-options{,-history}.log` under the evidence directory.
Four old all-false literals now use `JavascriptOptions::UNOPTIMIZED`, preserving
the requested settings and following later option additions automatically.
The existing array_at, array_from_construct, array_to_locale_string, and
derived_constructors integration targets all pass (one test each).
This is a test-build repair; no runtime allocation, code size, or execution
cost changes. A JS regression cannot detect a Rust initializer compile error.

### Stale conformance request literals

The all-integration build also found E0063 in three `Request` literals missing
`module` and `path`. Source-level first-parent `git bisect --no-checkout`
identified `3e3b4916dd42b9a09913fdef40b132be89e2b523` (modules merge).
The debugger_statement, object_extensibility, and delete_identifier tests now
fill future optional fields with `Default`, retaining script-mode behavior.
All three integration targets pass (2, 2, and 3 tests respectively), and the
all-integration `--no-run` build succeeds. Evidence: `bisect-request*.log`,
`request-tests.log`, `request-delete-tests.log`, `integration-build.log`.
No runtime path changed; no performance or memory effect expected.

## Outstanding

Full runs are still active. Early tiered Annex B differences need diagnosis.
No performance claims are made.
