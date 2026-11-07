# Full correctness sweep after the interner migration

Checked source: `1cebd2ca9ede88e32e3ca53346d85b66a1e77029`, reached by
fast-forwarding `agent/full-check` from `2bee724e` with `git merge test262/trunk`.
Previous full-sweep source: `6379ad90`. Incoming frontend/interner changes,
preparation-buffer and relocation changes, embedding layout work, and the prior
nested-eval repair justified a complete sweep at both optimizer settings.
This session changes only this handoff; no new runtime repair was necessary.

## Full Test262 results

Frozen reference: `/data/ferro-agents/trunk-status.json` copied at `1cebd2ca`.
Previous full reports: `20261107T184449.344830938Z` (unoptimized) and
`20261107T184449.345855680Z` (shipping).

| Setting | Variants | Passes | Raw reference/prior pass losses |
| --- | ---: | ---: | ---: |
| Unoptimized | 102,994 | 96,873 | 1 / 1; isolated rerun passes |
| Shipping | 102,994 | 96,875 | 0 / 0 |

Full reports: `20261107T212404.268383172Z` (unoptimized) and
`20261107T212404.269351939Z` (shipping). Both are complete, without resumption,
and have exactly the previous variant set: 53,616 files / 102,994 variants,
selecting core, annexB, proposals, intl402, staging and harness. Each uses eight
workers, batches of 32, a 300-second timeout, and tier threshold 2.

All 154 historical repair variants pass in both full reports. The only gains
against the previous reports are both variants of
`staging/sm/strict/eval-variable-environment.js`, now passing in both settings.
This confirms the prior `2bee724e` nested direct-eval variable-environment repair
across the complete sweeps. Every other status is unchanged except the timeout
below. Raw reports are preserved without modifying results.

## Timeout and tiered coverage audit

The unoptimized sweep reported `fail-async` for the sloppy variant of
`built-ins/Atomics/waitAsync/true-for-timeout.js`, with `Test timed out`.
An immediate isolated rerun passes both variants in each optimizer setting:
`20261107T213229.347796835Z` / `20261107T213231.007745102Z`.
The shipping full sweep also passes both variants. This is consistent with a
load-sensitive timeout; no reproducible runtime regression was found or patched.

The full reports contain 33 unoptimized / 15 shipping passing eager-fallback
rows, across 25 files. Rerunning those files with batches of eight and two workers
passes 50/50 variants in each setting, without any fallback. All affected rows
have genuine tiered coverage in batches of eight or two. Focused reports:
`20261107T232030.297159519Z` / `20261107T232030.296813794Z`.
There are zero uncovered reference/prior pass losses or passing fallback rows.

## Corpus and integration results

| Check | Result |
| --- | --- |
| Encode-checked corpus, threshold 2 | 1,048 cases; zero failures; 14,404 interpreter entries / 5,150 compilations |
| Independent corpus, inf | 1,048 cases; zero unchanged off failures or regressions; zero native promotions, contexts or bodies |
| Native JS, both compiler settings | 1,048 cases pass from 524 scripts |
| All integration targets, including library tests | `test --tests` exits 0; 333 executables; zero failures; both JS settings pass again |

All builds use `scripts/agent-cargo.sh`; Test262 uses
`scripts/agent-test262.sh`, with shipping repeated using
`FERROSCRIPT_AGENT_TEST_OPTIMIZED=1`. The expressly requested all-integration
run uses `FERROSCRIPT_AGENT_ALL_TESTS=1` and
`FERROSCRIPT_JS_VARIANTS=default,unoptimized`. `TMPDIR` remains in this worktree.
No checkpoint/performance gate, stash, push, runner/adapter/gate/script edit,
or campaign/progress-ledger edit was performed.

## Evidence and handoff

`target/full-check/interner-sweep/` contains the frozen reference, source and
diff statistics, command scripts, logs, exit statuses, comparisons, and audits.
Reproduce with `run-test262.sh`, `run-corpora.sh`, and `run-final-fallback.sh`.
`compare.py` checks trunk/prior pass preservation; `audit.py` checks historical
repairs and identical full selections. `final-audit.py` verifies completeness,
CLI/result hashes, passing focused coverage, fallback recovery, and command exits.
`final-audit.json` and `correctness.json` capture the final checks.

Verified CLI SHA-256:
`b110f9b5f7555a698c779a4691dfbd342cdf96845565187efe83536a6f43efcc`.

There is no runtime implementation change, so no allocation/copy/retention cost
or performance improvement is claimed or benchmarked. The remaining correctness
risk is timing-sensitive Atomics coverage under host load, alongside existing
non-passing variants. Repository checks: `scripts/agents.py check --path .` and
`git diff --check` pass.

Integrator directories: `built-ins/Atomics/waitAsync`, `language/eval-code`,
and `staging/sm/strict`. All scopes already have complete coverage here at both
settings. Next session: merge trunk, compare against this checked source, and
select scopes from subsequent changes; use these full reports as the baseline.
