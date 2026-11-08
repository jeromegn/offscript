# Full correctness at 751d8218

Fast-forwarded `agent/full-check` from `42b8bae6` to `751d8218`.
Incoming changes since the last full run at `a8b8c4da` touch capability checks,
eval base/derived constructors and lexical new.target, streamed names/captures,
and reflected-source ownership. Both complete Test262 settings are required.
This session changes documentation/results only; no runtime repair is justified
by the completed checks. No performance improvement is claimed.

## Completed corpora and integration

| Check | Result |
| --- | --- |
| Encode-checked corpus, threshold 2, both settings | 1,106 cases; 15,293 interpreter entries; 5,456 compilations; zero failures |
| Independent corpus, threshold inf, both settings | 1,106 cases; zero unchanged off failures / regressions |
| Independent execution counters | All 1,106 rows have zero promotions, native contexts and native bodies |
| JS regressions | 553 scripts per setting; 1,106 cases; zero failures |
| `test --tests` | 333 executables; exit 0; zero failure markers |
| Default-feature library aggregate | 460 passed; 22 ignored; zero failures |

The integration invocation includes unoptimized JS fixtures. A separate
`FERROSCRIPT_JS_VARIANTS=default` invocation checks shipping JS variants.
Both corpora include both compiler settings. The CLI was built before the
sweeps; its SHA-256 remains
`db125cdc388166eb23c03e72b6ff866ad8260115bd22caa974d24c7963d44109`.
Concurrent correctness runs are not performance measurements.

## Feature-enabled library and cache isolation

`test --lib --features http-quickjs,test262-cache`: **469 passed, two failed,
23 ignored**. Both failures match the pre-existing audit assertions documented
at `71c6de16` and reproduced at `a8b8c4da`:

- `feature_use::tests::primitive_strings_are_never_an_affix_of_a_trigger`
  rejects the HTTP helper `__fsIPv6` because its name ends in a digit.
- `feature_use::tests::runtime_preludes_never_name_the_regexp_entry_points`
  rejects `Name("search")` from the HTTP URL `search` getter, which does not
  invoke the RegExp engine.

Neither the selector/audit code nor HTTP runtime source changed in these merges.
No production selector policy or audit exception was changed. Earlier HTTP and
async lifetime repairs remain passing. The isolated
`units::script_record::tests::fixed_entry_wasm_cache_loads_and_repairs_corruption`
test from `c2c0bcaa` passed in both full library runs, including its child.

## Full Test262

Both settings cover all six scopes (`core annexB proposals intl402 staging
harness`) at threshold 2, eight workers each, timeout 300 seconds. The frozen
trunk reference is `751d8218` (91,698 variants); the previous full reports are
at `a8b8c4da` (102,994 variants each). Both new reports cover 53,616 files,
with identical previous variant keys, zero missing keys and zero duplicates.

| Setting | Variants | Passes | Reference / previous pass losses | Passing fallbacks |
| --- | ---: | ---: | ---: | ---: |
| Unoptimized | 102,994 | 96,874 | 2 / 0 | 3 |
| Shipping | 102,994 | 96,875 | 1 / 0 | 25 |

Each setting gains six raw passes against the previous full reports, all in
Atomics timing tests. These are not evidence of a language implementation win.
The reference losses are unoptimized
`built-ins/Atomics/waitAsync/bigint/true-for-timeout.js` (both modes), and
shipping `built-ins/Atomics/notify/bigint/notify-all-on-loc.js` (sloppy).
They were also non-passing in the previous raw full reports. Focused Atomics
runs pass all 304 variants at each setting in genuine eight-item tiered batches.

Initial eight-item sweeps were resumed with normal 32-item batches after slow
TypedArray progress. The runner's verified `--reuse-results` accepted 47,500 /
48,550 rows, all with SHA-256 integrity, from the same unchanged CLI. Original
reports remain preserved. Resumed reports contain the entire suite; their
2,050 / 2,096-second elapsed times exclude the initial runs and are not whole
sweep timings or performance measurements.

Final reports (unoptimized / shipping):
`20261108T144152.727970352Z` / `20261108T144152.727546081Z`.
Initial reports: `20261108T133738.422787566Z` /
`20261108T133738.421991229Z`.

## Tiered recovery and remaining batch risks

Every raw reference loss and passing fallback has a genuine tiered recovery
pass: **5/5 unoptimized, 26/26 shipping; zero uncovered required variants**.
Singleton ordinary-compiler retries do not count toward that coverage.
Focused recovery, using two workers:

| Selection | Unoptimized | Shipping |
| --- | --- | --- |
| Atomics notify + waitAsync | 304/304 pass | 304/304 pass |
| Annex B try/catch | 10/10 pass, batch 10 | 10/10 pass, batch 10 |
| Selected class elements | 10/10 pass, batch 10 | 10/10 pass, batch 10 |
| Arrow fallback + companion | Already covered in full run | 4/4 pass, batch 4 |
| Staging types fallback + companion | 3/3 pass, batch 3 | 3/3 pass, batch 3 |
| Comments | 77 passes; four existing traps | 16/16 selected fallback variants pass |

The four unoptimized comments traps are both modes of `S7.4_A5.js` and
`S7.4_A6.js`, matching previous full statuses. The exploratory whole-comments
shipping run was stopped after a 300-second batch timeout entered long ordinary
retries of these known non-passing cases; it is not counted as completed
coverage. Only its subsequent completed 16-variant selection counts for shipping
comments recovery. All selected passing recovery variants avoid fallbacks.

The full shipping comments batch also timed out at 300 seconds. Earlier
shipping reports had fallbacks in this group. Preserved stalled requests show
A5/A6 each loop through all 65,536 Unicode values with eval; that identifies
expensive neighboring inputs, not a complete profile or proof of the timeout's
cause. Selected class elements also needed broad-run fallbacks but pass in the
focused batches. Broad batch behavior is not declared stable; profile the
Unicode-eval stress cases and investigate class batch failures before claiming
these costs fixed. No new non-timing pass loss was found, so no runtime fix or
bisect commit is justified by these results.

## Evidence, record and next step

Current evidence, exact commands, comparisons and coverage audit:
`target/full-check/session-751d8218/`. Previous evidence remains at
`target/full-check/latest/`. `coverage.json` records recovery report IDs and
required variant coverage. TMPDIR stays inside this worktree. Only agent
wrappers build or run Test262. No checkpoint/performance gate, stash, push,
protected-file edit or external scratch was used.

The shipping report was recorded with `scripts/test262-progress.py record` in
`tests/test262-progress/cd2a7662b5695fdd80ebee721588535495c59c7ddc09eec150d686398765b5ce.json`.
No runtime path changed, so this session adds no runtime allocation, copy,
conversion, cache or retained capacity. Concurrent correctness timings and
counters do not measure runtime performance or resident memory.

Repository checks: `scripts/agents.py check --path .` and `git diff --check`.
Next session: merge trunk, compare both full settings and both corpora against
these reports, and investigate recurring comments/class batch fallbacks. The
two obsolete HTTP audit assertions remain explicitly failing.

Integrator recovery directories: `built-ins/Atomics/{notify,waitAsync}`,
`annexB/language/statements/try`, `language/comments`,
`language/expressions/arrow-function`, `language/statements/class/elements`,
and `staging/sm/types`. No runtime code changed; integrator gates remain next.
