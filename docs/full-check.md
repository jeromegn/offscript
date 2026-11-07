# Full correctness sweep

Checked source: `3df85674`, merging trunk `910c4b9f` into `agent/full-check`.
The change since the prior checked trunk `90b5bdd8` is the OXC arena-list and
comment-storage optimization. It touches the front end, so this sweep selects
all Test262 scopes, rather than only feature directories. No runtime repair or
protected runner, adapter, gate, script, or ledger edit is part of this session.

Frozen status reference: `02b8aa3b`, 91,698 variants / 91,595 passes. Trunk
advanced between the initial merge and reference capture: its additional
expression/binding-list optimization is **not in the checked source**. Compare
against both this reference and the lane's previous complete full reports.
Newer trunk changes require the next session's merge and checks.

Executable SHA-256:
`ca4b86a2fd260ef66fd9f5b50f5e8b0668887f30690baa5233e273863abebd5a`.
Scratch, logs, checkpoints, comparisons, and scripts are in
`target/full-check/arena-sweep/`; `correctness.json` records completed checks.

## Results

| Check | Result |
| --- | --- |
| Full tiered Test262, threshold 2, unoptimized | 102,994 variants; 96,870 pass; two raw deadline pass losses |
| Full tiered Test262, threshold 2, shipping | 102,994 variants; 96,875 pass; zero reference/prior pass losses |
| Historical repaired variants | 154/154 pass in both full reports |
| Encoded tier 0 corpus, threshold 2 | 1,014 cases; zero failures; 13,633 interpreter entries / 5,081 compilations |
| Independent corpus, inf | 1,014 cases; zero inherited failures or regressions; native promotion forbidden |
| Native JS, both compiler settings | 1,014 cases pass from 507 scripts |
| All integration targets, including lib | `test --tests` exits 0; 333 binaries; zero failures; native JS passes again |
| Initial eager-fallback rerun, both settings | 1,556/1,556 pass per setting; all batches 4 or 8; zero eager fallbacks |
| Subsequent TypedArray fallback rerun, both settings | 1,454/1,454 pass per setting; all batches 6 or 8; zero eager fallbacks |
| Final fallback rerun, all scopes, both settings | 371/371 pass per setting; all batches 3 or 8; zero eager fallbacks |

The original full runs use batch size 32, eight workers, and a 90-second
process timeout. More than sixty batches per setting reached that timeout and
were retried eagerly. Preserve those reports and their verified checkpoints;
resume with the same binary, threshold, timeout, optimizer setting, adapter,
and suite, using batch size 8. The runner validates reused result provenance.
No result rows or runner implementation were edited.

Initial reports: `20261107T125544.611722345Z` (unoptimized) and
`20261107T125544.611017797Z` (shipping), under `target/test262-agent/`.
Final resumed reports: `20261107T141730.154075363Z` (unoptimized) and
`20261107T141729.136533997Z` (shipping). Both are complete, with identical
variant sets to the prior full reports. `comparison.json` / `final-audit.json`
record comparisons: shipping has zero status changes; unoptimized has only
the two deadline discrepancies below. Both full commands exit zero.
All full selections cover core, annexB, proposals, intl402, staging, and harness:
53,616 files / 102,994 variants. Expected module/import and parse-preflight
standalone cases remain part of the runner's normal coverage.

The first focused fallback selection covers 788 files; its reports are
`20261107T140814.285836075Z` / `20261107T140814.286314108Z`. A second selection
covers 727 TypedArray files; reports are `20261107T142405.469036871Z` /
`20261107T142405.469328676Z`. These use batches of eight and a 300-second timeout
to check tiered execution beyond the standard full runner's eager retries.
A final 191-file selection covers the remaining passing fallbacks across all
six scopes: reports `20261107T152020.503993860Z` /
`20261107T152020.505363365Z`. All **3,381 selected variants per setting** pass
in genuine multi-case tiered batches, with zero fallback. Every passing full-run
eager retry (2,305 unoptimized / 2,509 shipping) is covered by these genuine
tiered passes. Selection lists are `fallback.paths`, `fallback-wave2.paths`,
and `fallback-final.paths`; `fallback-uncovered.paths` is empty.

## Deadline discrepancy

The initial unoptimized full run lost the sloppy/strict reference passes for
`built-ins/Atomics/waitAsync/bigint/true-for-timeout.js`: both printed
`Test262Error: Test timed out`. The script enforces its own one-second deadline.
Keep these two raw discrepancies visible; they have not reproduced in focused
runs, and no semantic cause or runtime fix is established.

The directory's 88 variants pass on the current binary at both optimizer
settings, and on the preserved previous executable. Unoptimized current and
previous binaries also pass 88/88 with separate fresh local Wasmtime caches.
Logs: `atomics-repeat`, `atomics-shipping-repeat`, `atomics-baseline`, and
`atomics-cold-{baseline,current}` in this session's scratch directory.
Do not replace the raw full-run result with these rerun results.

## Reproduction and boundaries

Use `scripts/agent-test262.sh --scopes core annexB proposals intl402 staging
harness --jobs 8`, with `FERROSCRIPT_TIER_THRESHOLD=2`, and
`FERROSCRIPT_AGENT_TEST_OPTIMIZED=1` for shipping. Resume using `--batch-size 8
--reuse-results REPORT`; scratch scripts record exact report paths and options.
Keep `TMPDIR` inside this worktree.

Cargo filters follow `--`. Encoded corpus selects ignored lib test
`tier0::tests::tier0_js_corpus`, with `FERROSCRIPT_CHECK_ENCODE=1` and threshold 2.
Independent corpus selects ignored lib test
`embedding::independent_tests::tier0_independent_js_corpus`, at inf. Native JS
uses `--test js_regressions` and `FERROSCRIPT_JS_VARIANTS=default,unoptimized`.
All integration targets use the explicitly requested exception
`FERROSCRIPT_AGENT_ALL_TESTS=1 scripts/agent-cargo.sh test --tests`, with both JS
variants. A disk-space-interrupted initial integration build is superseded by
the completed clean run; `all-tests.exit` is zero.

Previous runtime repairs and their attribution remain in the history of this
file at `ace3f994`. The 154 historical repaired variants are listed in
`docs/full-check-variants.tsv`. Previous full totals were 96,872 unoptimized /
96,875 shipping, with zero reference-pass losses. Known outside-reference gap:
script-level arrow `new.target` through opaque indirect eval was accepted by
both the original baseline and repaired native executable; this is pre-existing.

This session changes verification documentation only. No new runtime allocation,
copy, cache, root, host crossing, or retention is introduced, and no performance
improvement is claimed. Parser performance measurements belong to
`docs/oxc-arena.md`; correctness timings on this busy host are not performance
measurements. No checkpoint or performance gate, stash, or push was run.

All requested checks and the final fallback audit are complete.
`scripts/agents.py check --path .` and `git diff --check` pass.
Integrator owns the gates.
Next session starts with a fresh trunk merge; newer front-end changes need a
new full selection. The completed reports describe the exact source above.
