# Full correctness after Boa-removal batches at 6d38b8d1

Fast-forwarded `agent/full-check` from `78669fe4` to `6d38b8d1`.
The complete sweeps validate WP1 `487f1bf1` (dynamic Boa fallback removal),
WP2 `9b6125d6` (owned source positions), WP3 `91df742f` (optional jawsm Boa
lowering), and the intervening streamed-name changes together.
No passing variant regressed, so no cause-level repair or bisect was needed.
This commit changes documentation/results only; no performance win is claimed.

## Corpora, integration and libraries

| Check | Result |
| --- | --- |
| Encode-checked corpus, threshold 2, both settings | 1,108 cases; 15,295 interpreter entries; 5,441 compilations; zero failures |
| Independent corpus, threshold inf, both settings | 1,108 cases; zero unchanged off failures / regressions |
| Independent execution counters | All 1,108 rows have zero promotions, native contexts and native bodies |
| JS regressions | 554 scripts per setting; 1,108 cases; zero failures |
| `test --tests` | 333 executables; exit 0; zero failure markers |
| Default-feature library aggregate | 461 passed; 22 ignored; zero failures |
| `test --lib --features http-quickjs,test262-cache` | 470 passed; two pre-existing failures; 23 ignored |

The integration invocation includes unoptimized JS fixtures; a separate
`FERROSCRIPT_JS_VARIANTS=default` invocation checks shipping JS variants.
Both corpora include both compiler settings. The tested CLI SHA-256 remained
`1d3d098872c06d446e03e84a28324e44c5e0dc0d20f4d2dbd2015456afa4b5b2`.

The two feature-enabled failures match the audit assertions documented at
`71c6de16` and reproduced at `a8b8c4da` and `751d8218`:

- `feature_use::tests::primitive_strings_are_never_an_affix_of_a_trigger`
  rejects the HTTP helper `__fsIPv6` because its name ends in a digit.
- `feature_use::tests::runtime_preludes_never_name_the_regexp_entry_points`
  rejects `Name("search")` from the HTTP URL `search` getter, which does not
  invoke the RegExp engine.

The audit/selector file is unchanged by these landings. No production selector
policy or audit exception was changed. Earlier HTTP and async repairs pass.
The isolated cache-corruption test from `c2c0bcaa` passed in both complete
library runs, including its child. This session adds two full-suite stability
confirmations; it does not repeat the already-completed isolation repair.

## Full Test262 and comparison

Both settings cover all six scopes (`core annexB proposals intl402 staging
harness`), threshold 2, eight workers, 32-item batches, timeout 300 seconds.
Each report is complete: 53,616 files, 102,994 variants, zero reused results,
zero missing previous/reference keys and zero duplicates.
Frozen reference: `6d38b8d1`; previous full reports: `751d8218`.

| Setting | Passes | Reference / previous pass losses | Passing fallbacks |
| --- | ---: | ---: | ---: |
| Unoptimized | 96,876 | 0 / 0 | 3 |
| Shipping | 96,876 | 0 / 0 | 15 |

Unoptimized gains the two modes of Atomics waitAsync bigint
`true-for-timeout.js`; shipping gains Atomics notify bigint
`notify-all-on-loc.js` sloppy. These timing-sensitive gains are not evidence
of an implementation win. No non-timing pass changes were found.

Prioritized scope coverage, per setting: eval-code 454 variants,
class expressions 8,027, class statements 8,662, Function.prototype.toString
160, Annex B 1,377. Every scope has zero pass losses. Eval-code, reflected
function source and Annex B have no passing fallbacks.
The corpus and JS checks also cover early errors and source positions.

Complete report IDs (unoptimized / shipping):
`20261108T154141.389876258Z` / `20261108T154141.389416150Z`.
Elapsed times were 6,262 / 6,330 seconds under concurrent correctness load;
these are not performance measurements.

## Tiered recovery and remaining risks

Every passing fallback has a genuine multi-item tiered recovery pass:
**3/3 unoptimized, 15/15 shipping; zero uncovered variants**.
Ordinary-compiler singleton retries do not count toward this coverage.
Focused runs pass at both settings without fallbacks:

| Selection | Variants per setting |
| --- | ---: |
| Previous five class-statement recovery files | 10/10 |
| Expression-form nested-private eval error + companion | 4/4 |
| Both nested-private eval error forms + companion | 6/6 |
| Current fallback files selected before the statement-form result | 16/16 |

Current broad-run fallbacks are the strict expression/statement versions of
`elements/nested-private-indirect-eval-err-contains-newtarget.js`, sloppy
`language/identifiers/val-underscore-via-escape-hex.js`, and (shipping only)
both modes of comments `S7.4_A4_T{2,3,5,6,7}.js` and
`hashbang/eval-indirect.js`. Focused recovery establishes tiered coverage,
not stability of the larger batches. These class/comments/identifier batch
failures remain an investigation target. The earlier Unicode-eval comments
stress costs are not declared fixed.

## Evidence and handoff

Commands, logs, frozen baselines, comparisons and recovery audit:
`target/full-check/session-6d38b8d1/`. Full reports remain in
`target/test262-agent/`; `coverage.json` records recovery IDs and completeness.
Previous evidence remains in `target/full-check/session-751d8218/`.
TMPDIR stays inside this worktree. Only agent wrappers build or run Test262.
No checkpoint/performance gate, stash, push or protected-file edit was used.

Shipping results were recorded with `scripts/test262-progress.py record` in
`tests/test262-progress/e103205e124415fa27d48a24168dd5e99fe3319c4d3c4ff5000106a6156da87c.json`.
No runtime path changed: this session adds no allocation, copy, conversion,
cache or retained capacity. No resident-memory or performance effect is claimed.
Repository checks: `scripts/agents.py check --path .` and `git diff --check`.

Next session: merge trunk and compare both complete settings and both corpora
against these reports after further frontend landings. Keep the two obsolete
HTTP audit assertions explicitly failing until their audit policy is repaired.
Integrator recovery selections: `language/{expressions,statements}/class/elements`,
`language/identifiers`, and `language/comments`; broader Boa-removal selections
remain `language/eval-code`, `built-ins/Function/prototype/toString` and `annexB`.
