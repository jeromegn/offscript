# Full correctness sweep

Starting commit: `41c09d51` (merged `test262/trunk` before testing).
Evidence and scratch: `target/full-check/`; full Test262 reports under
`target/test262-agent/`. Reference snapshot: `target/full-check/reference.json`
(original `/data/ferro-agents/trunk-status.json`, same starting commit).

## Checks in progress

- All 102,994 Test262 variants, all scopes: tier threshold 2, with and without
  optional optimization passes; matching non-tiered runs at both settings.
- Full tier 0 corpus at 2, `FERROSCRIPT_CHECK_ENCODE=1`.
- Full independent corpus at inf; JS regressions at both optimization settings.
- All integration targets, explicitly authorized for this lane.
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

## Outstanding

Full runs are still active. Early tiered Annex B differences need diagnosis.
The next all-integration compile exposed an independently stale `Request`
literal; repair and bisect pending. No performance claims are made.
