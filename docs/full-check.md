# Full correctness sweep at 0596349a

Merged `test262/trunk` by fast-forward from `73199ced` to
`0596349a784aec829526a72cfa8ca81b3367435d`.
Incoming frontend, streaming-emission, packed metadata, independent-linking and
precompiled-runtime changes justified full Test262 sweeps at both settings.
This session changes documentation only; no runtime repair was needed.

## Full Test262 results

Frozen reference: `/data/ferro-agents/trunk-status.json` at `0596349a`, copied
before testing. Previous full source: `c38aae2b`; previous reports:
`20261107T234948.287431859Z` / `20261107T234948.285251917Z`.
The intervening labelled-function repair is `ec362338`.

| Setting | Variants | Passes | Raw reference / previous pass losses |
| --- | ---: | ---: | ---: |
| Unoptimized | 102,994 | 96,866 | 10 / 9 |
| Shipping | 102,994 | 96,868 | 8 / 5 |

Reports: `20261108T042003.254536904Z` (unoptimized) and
`20261108T042003.255109483Z` (shipping), under `target/test262-agent/`.
Both are complete without resumption: 53,616 files, identical variant keys to
the previous full reports, zero missing/duplicate variants. Settings: eight
workers, batches of 32, 300-second timeout, threshold 2, all six scopes
(`core annexB proposals intl402 staging harness`). Elapsed times were
8,261 / 8,292 seconds; concurrent correctness runs are not performance evidence.
The CLI hash stayed unchanged throughout validation.

Both sweeps gain two sloppy variants against the previous full reports:
`staging/sm/lexical-environment/block-scoped-functions-annex-b-label.js` and
`staging/sm/lexical-environment/block-scoped-functions-deprecated-redecl.js`.
These validate the previously landed labelled-function repair.

## Timing losses and tiered recovery

All raw reference losses are Atomics timing cases:

- `built-ins/Atomics/notify/{,bigint/}notify-all-on-loc.js`: four variants at
  each setting; worker reports cross the harness's timeout boundary.
- `built-ins/Atomics/waitAsync/returns-result-object-value-is-promise-resolves-to-timed-out.js`
  and `true-for-timeout.js`: four variants at each setting.
- `built-ins/Atomics/waitAsync/bigint/true-for-timeout.js`: two additional
  unoptimized variants. The waitAsync failures print `Test timed out` from
  the tests' one-second lifespan checks.

Focused reruns use two workers, batches of eight and threshold 2:

| Selection | Files / variants | Unoptimized / shipping |
| --- | ---: | --- |
| Historical repairs, labelled statements and notification losses | 197 / 256 | 256 / 256 pass, both settings |
| Entire `built-ins/Atomics/waitAsync` directory | 101 / 202 | 202 / 202 pass, both settings |
| Combined historical, loss and passing-fallback files | 319 / 494 | 489 pass / 5 timing failures, both settings |

No focused report has passing eager-fallback rows. The last combined selection
repeats two notification and three waitAsync timing failures; their passing
coverage comes from the first two selections. Timing sensitivity remains;
focused passes do not erase the raw failures or establish that they cannot recur.
No new non-timing regression was identified, so no bisect or source fix followed.

Full sweeps contain 129 / 175 passing fallback rows, principally after slow
TypedArray batches. Across the focused reports, every raw pass loss and passing
fallback has genuine tiered batch coverage, or expected early-error coverage:
139 / 183 required variants, zero uncovered at either setting. Runtime coverage
requires a passing batch larger than one without fallback; singleton retries do
not count. All previously tracked repair variants also have passing coverage.

Recovery reports, unoptimized / shipping:

- Historical: `20261108T042858.370512429Z` / `20261108T042858.369889997Z`.
- waitAsync: `20261108T043455.790960082Z` / `20261108T043553.664628619Z`.
- Combined: `20261108T055534.919574339Z` / `20261108T055534.920098978Z`.

## Corpora and integration

| Check | Result |
| --- | --- |
| Encode-checked corpus, threshold 2 | 1,072 cases; zero failures; 14,822 interpreter entries / 3,008 translation attempts |
| Independent corpus, inf | 1,072 cases; zero unchanged off failures or regressions; all 1,072 counter rows have zero promotions, native contexts and native bodies |
| JS regressions, both settings | 1,072 cases from 536 scripts; zero failures |
| `test --tests`, including library tests | 333 executables; exit 0; zero failure markers |
| Library aggregate within all-tests run | 452 passed; 22 ignored; zero failed |

Corpus counts and translation counters are correctness evidence, not a memory or
throughput comparison. No allocation, copy, cache or retention behavior changed
in this documentation-only deliverable; no performance improvement is claimed.

## Evidence and next step

Evidence: `target/full-check/current/`. Commands are captured in
`run-sweeps.sh`, `run-validation.sh`, `run-recovery.sh` and
`run-tiered-recovery.sh`. `audit.json`, `coverage.json`, `recovery-summary.json`,
`validation-summary.json` and `final-audit.json` retain selection, comparison,
coverage and CLI-hash checks. Compact previous statuses and the frozen trunk
reference are saved there. An initial misfiltered ignored-probe run was stopped;
its log is `misconfigured-ignored.log` and is excluded from the reported results.

All builds and Test262 runs used the agent wrappers; shipping reruns set
`FERROSCRIPT_AGENT_TEST_OPTIMIZED=1`. Full integration builds explicitly set
`FERROSCRIPT_AGENT_ALL_TESTS=1`; scratch/TMPDIR stayed inside this worktree.
No checkpoint/performance gate, stash, push, protected runner/adapter/gate edit,
or campaign/progress-ledger edit was performed.

Repository checks: `scripts/agents.py check --path .` and `git diff --check`.
Integrator directories: `built-ins/Atomics/notify`,
`built-ins/Atomics/waitAsync`, and `staging/sm/lexical-environment`.
Next session: merge trunk and compare incoming changes against `0596349a` and
these complete reports. Remaining risks are the recorded Atomics timing cases
and existing non-passing Test262 variants.
