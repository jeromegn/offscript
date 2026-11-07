# Full correctness sweep

Full baseline: `41c09d51` (merged before testing). Later merged trunk
`3b1c4b94`; class/arrow directories and function-probe checks queued.
Evidence and scratch: `target/full-check/`; full Test262 reports under
`target/test262-agent/`. Reference snapshot: `target/full-check/reference.json`
(original `/data/ferro-agents/trunk-status.json`, same starting commit).

## Checks in progress

- All 102,994 Test262 variants, all scopes: tier threshold 2, with and without
  optional optimization passes; matching non-tiered runs at both settings.
- Full tier 0 corpus at 2, `FERROSCRIPT_CHECK_ENCODE=1`: PASS, 976 cases,
  13,302 interpreter entries, 4,545 promotions, 576.85 seconds.
- Full independent corpus at inf: PASS, 976 cases, zero regressions or
  inherited failures, 67.32 seconds. JS regressions at both settings PASS: 976 cases.
- All integration targets compile after the repairs below (327 targets);
  execution running, explicitly authorized for this lane.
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

### Annex B simple catches and absent typeof bindings

First-parent runtime bisect with a focused JS reproduction identified
`c7ab404366f8f5d03cc823583b6d6cd9bddcddb6`; its parent passes.
Evidence: `bisect-annexb*.log`. Library-only historical builds left the
Test262 binary unchanged (SHA-256 checked). New regression:
`tests/js/tier0-annexb-catch-and-typeof.js`.
The emitter now excludes exact simple-catch layouts from Annex B lexical
suppression. Destructured catches and intervening lexicals still suppress it.
Scope-backed typeof uses the absence-tolerant lookup even when semantic
resolution has a suppressed Annex B symbol; register locals retain direct loads.
Focused encoded tier-2 corpus passes both optimization settings (2 cases,
22 interpreter entries, 12 promotions, 5.79 seconds). Annex B language rerun: 838/895 pass at both settings, improving 49
variants; 56 global-declaration variants and one direct-eval case remain.
Cost: one extra word per active simple catch in temporary compiler metadata;
no new runtime allocations, retained caches, copied names, or representation.
The typeof lookup has the same scope traversal as an ordinary resolved read.
Runtime effect remains unmeasured; no performance gain is claimed.

### Intrinsic dependency with independent optimizer settings

The Math.imul intrinsic called `fs_number_to_int32` even with numeric locals
disabled, but only that optimizer installed the helper. A first-parent source
bisect of the missing dependency identifies `10ce99a657f9a413eabf9c46b35127a164bee221`.
The intrinsic now installs its dependency once, only when emitting its fast path.
Existing bitwise, runtime_fast_paths, bigint_addition, bigint_division, and
constant_numbers targets pass (9 tests across mixed optimizer settings).
New JS coverage: `intrinsic-imul-integer-conversion.js`. Evidence:
`bisect-int32*.log`, `int32-tests.log`. No new per-call work or allocation;
the helper is shared and dead-code elimination still removes unused paths.

### Global Annex B declaration classification

Runtime first-parent bisect of a separate global-scope reproduction also
identified `c7ab404366f8f5d03cc823583b6d6cd9bddcddb6`; its parent passes.
Only declarations whose lexical parent is the script are classified as global
function declarations. Applicable block-function var copies use root bindings.
A sorted name-id vector replaces the later BTreeSet and transfers its buffer
in place to relocated keys, preserving the previous validation ordering.
Full scope tables still retire before placement; no names are copied, and
metadata is bounded by this program's declarations.
New test: `tier0-annexb-global-shadow.js`; encoded tier-2 check passes both
settings (2 cases, 14 interpreter entries, 2 promotions, 3.30 seconds).
Evidence: `bisect-global*.log`, `global-fixed.log`. Cache identity refreshed.
Performance/RSS effects are not measured; no gain is claimed.

### Direct eval across simple catch parameters

The tiered catch emitter used lexical flags for simple catch parameters;
sloppy eval therefore rejected permitted var/function declarations. A source
bisect identifies the same `c7ab4043` merge. Catch layouts and initialization
now use Param flags for simple names, retaining lexical flags for patterns.
The generic runtime already supports these flags; no runtime helper changed.
This removes the earlier extra catch-layout word and scan. Cache identity v92
separates old serialized catch metadata. New guarded JS regression exercises
all declaration forms and rejection across destructured catches.
Before: 2/2 focused cases fail. After: encoded catch/global selection passes
6/6 cases, 42 interpreter entries, 16 promotions, 3.74 seconds, both settings.
Evidence: `bisect-catch-eval*.log`, `catch-eval-{before,fixed}.log`.

### If-clause declarations use syntactic top-level membership

The Annex B directory rerun narrowed the remaining losses to five implicit
if-clause block functions whose Oxc lexical parent is the script. Declaration
classification now scans only the root statement list, using existing symbol
name IDs, rather than inferring membership from scope ancestry. It retains the
same compact sorted buffer and avoids scanning nested function records.
New regression: `tier0-annexb-if-global-lexical.js`. Encoded combined selection
passes 8/8 cases at both settings (46 interpreter entries, 16 promotions,
3.68 seconds). Evidence: `global-if-fixed.log`. First bad merge is the same
`c7ab4043` declaration-admission change. Cache identity refreshed to v93.

### Integration expectation maintenance

The broad run exposed stale rejection checks for now-supported syntax, a
frontend-specific diagnostic prefix, legacy sloppy-function reflection
assumptions, exact floating approximations, and obsolete regex fallback limits.
Updated checks validate supported execution and retain invalid-syntax cases.
String.replace coercion expectations follow receiver/search/replacement order
([ECMA-262](https://tc39.es/ecma262/2025/multipage/text-processing.html#sec-string.prototype.replace));
hypot uses a four-epsilon tolerance for implementation-approximated results.
Focused reruns: 63 passing tests; one genuine optional-chain failure remains.
New supported-syntax and argument-generic JS cases pass both native settings.
Evidence: `stale-tests.log`, `stale-followup.log`, `supported-syntax-native.log`.
These are test repairs; runtime defects are tracked separately.

## Outstanding

Full runs are still active. Annex B directory validation is pending.
All-integration execution has exposed additional runtime failures for triage.
No performance claims are made.
