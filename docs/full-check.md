# Full correctness sweep and labelled-function repair

Merged `test262/trunk` from `c45e2520` to
`c38aae2b14bc5c5e3a8a9dbb2fff8b6bc1711cbd`. Previous checked source:
`1cebd2ca`. Incoming frontend, streaming-emission, callable-eval and scope-summary
changes justified full Test262 sweeps at both optimizer settings.
The runtime repair below follows those sweeps; its complete Test262 coverage is
focused, while corpora and integration checks are repeated on the repaired code.

## Full Test262 baseline

Frozen reference: `/data/ferro-agents/trunk-status.json` at `c38aae2b`.
Previous reports: `20261107T212404.268383172Z` / `20261107T212404.269351939Z`.

| Setting | Variants | Passes | Raw reference / prior pass losses |
| --- | ---: | ---: | ---: |
| Unoptimized | 102,994 | 96,873 | 1 / 1 |
| Shipping | 102,994 | 96,871 | 3 / 4 |

Full reports: `20261107T234948.287431859Z` (unoptimized) and
`20261107T234948.285251917Z` (shipping). Both are complete without resumption,
with the identical previous selection: 53,616 files / 102,994 variants across
core, annexB, proposals, intl402, staging and harness. Each uses eight workers,
batches of 32, a 300-second timeout and tier threshold 2.
All 154 historical repair variants pass in both full sweeps.

The reference losses are notification variants in
`built-ins/Atomics/notify/notify-all-on-loc.js` and its `bigint/` sibling.
Isolated reruns pass; all four variants also pass in both repaired-code recovery
reports below. Preserve the raw full reports as timing-sensitive evidence.

## Repair

Repair commit: `ec362338`.

The additional shipping loss against the prior full report is
`staging/sm/lexical-environment/block-scoped-functions-annex-b-label.js`.
It fails in isolation on both merged `c38aae2b` and prior checked `1cebd2ca`;
there is no new bad-commit boundary within the incoming range for this failure.
The prior unoptimized full sweep already failed it. Repairing the underlying
hoisting defect makes the case pass consistently at both optimizer settings.

Function declarations wrapped in labels were omitted from statement-list
hoisting and global-declaration metadata. Native Oxc lowering also gave them
implicit branch scopes. The repair borrows through label chains in existing
scans, initializes block/switch functions at scope entry, preserves conditional
Annex B var copies, and emits labelled function declarations in their actual
surrounding scope. Parameter/body environments and `arguments` use the same
classification. Ordinary labelled control flow retains its existing lowering.

`tests/js/annex-b-labelled-functions.js` covers direct/indirect/nested eval,
warm native calls, interpreter-only execution, Function construction, duplicate
functions, lexical shadowing, skipped var copies and global property attributes.
Dynamic compilation is guarded for ordinary whole-module regression runs.

## Repaired-code Test262 coverage

The final combined selection is 197 files / 256 variants, all passing at each
optimizer setting, without eager fallback. It includes all 154 historical
repairs, all 39 labelled-statement variants, every raw full-sweep pass loss,
and every passing eager-fallback row (33 unoptimized / 15 shipping).
Positive runtime cases have genuine tiered batch coverage; parse-negative
cases validate their expected early errors. Zero uncovered pass losses or
passing fallback rows remain.

Final recovery reports: `20261108T025125.555506182Z` (unoptimized) /
`20261108T025125.554937892Z` (shipping), with two workers and batches of eight.
Smaller standalone label selections produced singleton eager fallback rows;
the combined reports provide their tiered coverage without changing results.

## Repaired-code corpora and integration

| Check | Result |
| --- | --- |
| Encode-checked corpus, threshold 2 | 1,060 cases; zero failures; 14,558 interpreter entries / 2,703 translation attempts |
| Independent corpus, inf | 1,060 cases; zero unchanged off failures or regressions; zero native promotions, contexts or bodies |
| JS regressions, both compiler settings | 1,060 cases pass from 530 scripts, in the final all-integration run |
| All integration targets including library tests | `test --tests` exits 0; 333 executables; zero failures; full JS target passes both settings |

Both corpora and all 333 integration executables also passed on merged
`c38aae2b` before the repair (1,058 corpus/JS cases). The table above records
repeated checks on the repaired code, including the new regression. The final
translation counter reflects warm native caches, not a performance comparison.

## Evidence, cost and handoff

Evidence lives in `target/full-check/stream-sweep/`; repaired-code corpus and
integration logs are under `fixed/`. `run-test262.sh`, `run-fixed-test262.sh`,
`run-final-fallback.sh`, `fixed/run-validation.sh` and
`fixed/run-final-corpora.sh` capture commands.
`comparison.json`, `audit.json`, `test262-audit.json` and `final-audit.json`
record comparisons, historical repairs, completeness, CLI/result hashes and
fallback coverage. Earlier scratch artifacts are isolated in `previous-artifacts/`.

The new helpers borrow AST references and are inline candidates. They reuse
existing scans and collections, with no new map, cache, AST copy or retained
source representation. Hoisted closures now live from scope entry as required.
No RSS or throughput improvement is claimed for this correctness repair.
Remaining risks are timing-sensitive Atomics cases and existing non-passing
variants. Full Test262 was run at merged `c38aae2b`; the repair has focused
Test262 coverage plus repeated corpus/integration coverage.

All builds use `scripts/agent-cargo.sh`; Test262 uses
`scripts/agent-test262.sh`, including `FERROSCRIPT_AGENT_TEST_OPTIMIZED=1`.
All-integration runs use `FERROSCRIPT_AGENT_ALL_TESTS=1`; TMPDIR stays inside
this worktree. No checkpoint/performance gate, stash, push, runner/adapter/gate
edit, or campaign/progress-ledger edit was performed.

Repository checks `scripts/agents.py check --path .` and `git diff --check` pass.

Integrator directories: `language/statements/labeled`,
`annexB/language/statements/labeled`, and `staging/sm/lexical-environment`.
Next: run integrator gates on the repaired head; next session merge trunk and
compare subsequent changes against this source and these full reports.
