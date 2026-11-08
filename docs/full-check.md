# Full correctness at a8b8c4da

Started by fast-forwarding `agent/full-check` from `01437e3b` to `a8b8c4da`.
Compared incoming source with the previous full run at `71c6de16`: parser
trivia, eval-class outlines, streamed emission/name indexing, lazy RegExp,
startup summaries and mapped Wasmtime/table metadata require full coverage.
This session changes documentation and records results; no runtime repair has
been justified by the completed checks. No performance improvement is claimed.

## Completed corpora and integration

| Check | Result |
| --- | --- |
| Encode-checked corpus, threshold 2, both compiler settings | 1,096 cases; 15,155 interpreter entries; 5,398 compilations; zero failures |
| Independent corpus, threshold inf, both settings | 1,096 cases; zero unchanged off failures / regressions |
| Independent execution counters | All 1,096 rows have zero promotions, native contexts and native bodies |
| JS regressions | 548 scripts at each setting; 1,096 cases; zero failures |
| `test --tests` | 333 executables; exit 0; zero failure markers |
| Default-feature library aggregate | 457 passed; 22 ignored; zero failures |

The integration invocation runs unoptimized JS fixtures by default. A separate
`FERROSCRIPT_JS_VARIANTS=default` invocation supplies the shipping variants.
Integration compilation finished before the Test262 CLI was built. Remaining
integration test execution overlapped the sweeps; it performed no compilation.
A later cached CLI build produced the identical SHA-256.

## Feature-enabled library triage

`test --lib --features http-quickjs,test262-cache`: **466 passed, two failed,
23 ignored**, with no skipped failures. Both failures are the pre-existing
HTTP audit assumptions already documented at `71c6de16`:

- `feature_use::tests::primitive_strings_are_never_an_affix_of_a_trigger`
  rejects the existing HTTP helper `__fsIPv6` because its name ends in a digit.
- `feature_use::tests::runtime_preludes_never_name_the_regexp_entry_points`
  rejects `Name("search")` from the HTTP URL `search` getter, which does not
  invoke the RegExp engine.

The selector and HTTP runtime source are unchanged from the previous full run.
No production selector policy or audit exception was changed. Earlier logger,
collector-layout and async-lifetime repairs (`98c441cf`, `31083c30`,
`71c6de16`, `63a5eafd`) remain passing in this feature configuration.

## Full Test262

Both complete sweeps use threshold 2, eight workers per setting, batches of
32, a 300-second timeout and all six scopes:
`core annexB proposals intl402 staging harness`.
Shipping uses `FERROSCRIPT_AGENT_TEST_OPTIMIZED=1`.

Frozen trunk reference: `a8b8c4da`, 91,698 variants. Previous complete reports
at `71c6de16` contain 102,994 variants each: 96,875 unoptimized passes and
96,873 shipping passes. Compact previous status maps and the trunk reference
were copied before testing. New reports:
`20261108T105313.053170635Z` (unoptimized),
`20261108T105313.052146444Z` (shipping).
CLI SHA-256: `efcb39fd138a56632ac0fe9e0a915798c9f980e3c711b465bd22230af04743c8`.

| Setting | Variants | Passes | Reference / previous pass losses | Passing fallbacks |
| --- | ---: | ---: | ---: | ---: |
| Unoptimized | 102,994 | 96,868 | 8 / 7 | 221 |
| Shipping | 102,994 | 96,869 | 7 / 4 | 109 |

Both cover 53,616 files with identical variant keys to the previous full
reports, zero missing/duplicate variants and zero reused results. Elapsed times
are 7,324 / 7,383 seconds; concurrent correctness runs are not performance
measurements. There are zero gains against the previous full reports.

Every raw pass loss is in `built-ins/Atomics/{notify,waitAsync}`. Notify
failures disagree about whether a worker timeout precedes notification;
waitAsync failures print `Test timed out`. The `true-for-timeout.js` test has
its own one-second deadline, independent of the runner's 300-second limit.
Early two-worker recovery passed 205/206 unoptimized and 204/206 shipping;
remaining failures were in `true-for-timeout.js`. One-worker two-case trials
passed 1/2 and 2/2. The preserved release CLI at `9ac4339f` passed 2/2 at both
settings; that baseline run does not prove the current failures pre-existing.
Final recovery runs after the broad sweeps supply the decisive current-head
coverage below; raw timing failures remain in the full reports.

Passing fallback counts increased by 188 / 94 against the previous full
reports. Recorded staging batch attempts time out at 300 seconds, exit -9;
passing singleton reruns alone do not establish tiered execution. Recovery
selects every pass loss and passing fallback, plus all of Atomics.waitAsync.
Non-Date recovery uses batches of eight and two workers, one setting at a time;
Date uses batches of two. Final recovery: **447/447 pass at each setting**;
Date: **32/32 pass at each setting**. All four reports have zero passing
fallbacks and zero singleton runtime rows. Every raw pass loss and passing
fallback has genuine tiered recovery coverage: **229/229 unoptimized,
116/116 shipping; zero uncovered and zero final recovery failures**.
Only these final reports count toward coverage; exploratory trials do not.
Core/staging elapsed times: 337 / 362 seconds; Date: 109 / 37 seconds.

Final recovery reports, unoptimized / shipping:
`20261108T125621.553743421Z` / `20261108T130200.003485049Z` (core/staging),
`20261108T130802.330622808Z` / `20261108T130802.329223534Z` (Date).
No new non-timing pass loss was found. These passing smaller batches do not
explain the original 300-second batch timeouts or prove they cannot recur.

The shipping full report is recorded by `scripts/test262-progress.py record`
in `tests/test262-progress/3f0467220dee9c178d9a6bdd56e439bfd96d99219ed7a6b9a39fa295fa1d29cd.json`.
The recorder rejects unoptimized runs as non-shipping measurements; that full
report and status comparison remain in local evidence.

## Evidence, risks and next step

Evidence is under `target/full-check/latest/`; previous evidence remains at
`target/full-check/current-next/`. The validation, sweep, focused Atomics and
post-sweep driver scripts retain the exact commands. TMPDIR stays inside this
worktree. Only agent wrappers build or run Test262. No checkpoint/performance
gate, stash, push, protected-file edit or external scratch was used.

No runtime path was changed, so this session adds no runtime allocation, copy,
conversion, cache or retained capacity. Correctness timings and counters from
concurrent runs are not performance or resident-memory measurements.

Repository checks: `scripts/agents.py check --path .` and `git diff --check`.
No runtime fix commit is needed for the checked pass losses; this handoff and
the shipping progress record are the session deliverable.

Remaining risks are Atomics deadlines, the unexplained increase in staging
batch timeouts, and existing non-passing variants. Next session: merge trunk,
compare against these full reports, and investigate recurring staging batch
timeouts before calling that large-batch behavior stable. The two obsolete
HTTP audit assertions remain explicitly failing.

Integrator recovery scopes: `built-ins/Atomics/{notify,waitAsync}`,
`language/{comments,identifiers}`, `language/{expressions,statements}/class`,
and `staging/sm/{Date,Proxy,Reflect,RegExp,Set,String,TypedArray,WeakMap}`.
No runtime code changed in this session; integrator gates remain the next step.
