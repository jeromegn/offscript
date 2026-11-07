# Full correctness sweep

Checked source: `dde3f82d3a339ed108eb067b4c90b0350b5d2157`, after the required
`git merge test262/trunk` fast-forward from `7390cc92`.
Previous checked source: `3df85674`. Incoming changes include OXC statement
regions, scoped statement streaming and catalog replay, sparse scope facts,
compact unit relocation encoding, and native cache identity handling. Front-end
and emission changes require all Test262 scopes at both optimizer settings.
This session found no regression requiring a runtime repair.

Frozen reference: trunk status at `dde3f82d`, 91,698 variants / 91,595 passes.
Previous full reports: `20261107T141730.154075363Z` (unoptimized) and
`20261107T141729.136533997Z` (shipping). Both comparison sources are preserved;
no reference or previous passing variant stopped passing in either setting.

CLI SHA-256:
`5b148933f46f497af55b5e67fb86bcd40d59a73028885135a3e0d09f45e7423b`.
Scratch, frozen reference, exact commands, logs, comparisons and audits live in
`target/full-check/stream-sweep/`. `correctness.json`, `comparison.json`,
`status-changes.json`, `audit.json`, `fallback-audit.json`, and `final-audit.json`
record the checks. All requested commands exit zero.

## Results

| Check | Result |
| --- | --- |
| Full tiered Test262, threshold 2, unoptimized | 102,994 variants; 96,872 pass; zero reference/prior pass losses |
| Full tiered Test262, threshold 2, shipping | 102,994 variants; 96,875 pass; zero reference/prior pass losses |
| Historical repaired variants | 154/154 pass in both full reports |
| Encode-checked tier 0 corpus, threshold 2 | 1,024 cases; zero failures; 14,052 interpreter entries / 5,101 compilations |
| Independent corpus, inf | 1,024 cases; zero inherited failures or regressions; native promotion forbidden |
| Native JS, both compiler settings | 1,024 cases pass from 512 scripts |
| All integration targets, including lib | `test --tests` exits 0; 333 binaries; zero failures; native JS passes again |
| Focused tiered fallback coverage, both settings | 84/84 pass per setting; batches 2, 4 or 8; zero eager fallbacks |

Both final full reports are complete and contain exactly the same variant set
as the previous full reports. All scopes are selected: core, annexB, proposals,
intl402, staging, and harness; 53,616 files / 102,994 variants. Existing module,
import, and parse-preflight limitations remain represented in the raw results.
The 154 historical repaired variants are listed in
`docs/full-check-variants.tsv`.

## Full-run provenance and fallback coverage

Initial reports under `target/test262-agent/`:
`20261107T155520.770559155Z` (unoptimized) and
`20261107T155520.771203458Z` (shipping). These used eight workers, batches of
eight, a 300-second process timeout, and threshold 2. They were deliberately
interrupted to increase batch size after approximately 40,000 variants; their
logs and exit 143 receipts are retained as `*-initial.*`.

Final resumed reports:
`20261107T165417.519284983Z` (unoptimized) and
`20261107T165417.516812413Z` (shipping). These use batches of 32 with the same
eight workers, timeout, threshold, executable, optimizer setting, adapter and
suite. The runner verifies checkpoint provenance: 40,600 unoptimized and
40,950 shipping rows are reused with SHA-256 integrity. Results beyond each
verified checkpoint are rerun. No report rows or runner code were edited.
Final result checksums and the unchanged CLI hash pass the audit.

Passing full-run eager fallback rows number 32 unoptimized / 39 shipping.
Every one has a passing genuine multi-case tiered rerun. Four focused selections
at both settings cover 84 distinct variants, with no fallback:

| Selection | Variants per setting | Unoptimized / shipping report IDs |
| --- | --- | --- |
| Annex B try statements | 10 | `20261107T171043.442904906Z` / `20261107T171043.443675614Z` |
| Block-scope redeclaration | 2 | `20261107T173340.954912522Z` / `20261107T173340.952878504Z` |
| Subsequent uncovered files | 20 | `20261107T174101.253304675Z` / `20261107T174101.253914033Z` |
| Final uncovered files | 52 | `20261107T180356.050971814Z` / `20261107T180356.051961842Z` |

Focused runs use batches of eight and a 300-second timeout, with smaller final
batches as needed. Their exact file selections are recorded in `run-fallback*.sh`,
`fallback3.paths`, and `fallback-final.paths`. Final uncovered fallback count is
zero in both settings. The last selection includes class private getters,
identifier/line-terminator cases, and staging DataView/Date tests.

## Status changes and boundaries

Against the previous reports, unoptimized changes only the two variants of
`built-ins/Atomics/waitAsync/bigint/true-for-timeout.js` from `fail-async` to pass.
These were the previously documented one-second deadline discrepancies; this
session establishes no semantic fix. Shipping changes four existing failures
(`language/comments/S7.4_A5.js` and `S7.4_A6.js`, both modes) from process timeout
to runtime failure. There are no passing-to-failing changes. Preserve these raw
results rather than replacing them with focused outcomes.

Reproduce full selections with `scripts/agent-test262.sh --scopes core annexB
proposals intl402 staging harness --jobs 8 --batch-size 32 --timeout 300`,
`FERROSCRIPT_TIER_THRESHOLD=2`, and `FERROSCRIPT_AGENT_TEST_OPTIMIZED=1` for
shipping. Resume only with matching verified provenance. Keep `TMPDIR` inside
this worktree. Exact initial, resumed, focused and corpus commands are in the
scratch scripts.

The encoded corpus selects ignored lib test `tier0::tests::tier0_js_corpus`,
with `FERROSCRIPT_CHECK_ENCODE=1` and threshold 2. The independent corpus selects
`embedding::independent_tests::tier0_independent_js_corpus` at inf. Native JS
uses `--test js_regressions` and `FERROSCRIPT_JS_VARIANTS=default,unoptimized`.
The explicitly requested all-integration exception uses
`FERROSCRIPT_AGENT_ALL_TESTS=1 scripts/agent-cargo.sh test --tests`, with both JS
variants. All builds use `scripts/agent-cargo.sh`.

This documentation-only verification adds no runtime allocation, copy,
conversion, cache, root, or retention cost. No performance improvement is
claimed; correctness timing on this shared host is not a performance benchmark.
No protected runner, adapter, gate, agent script, campaign or progress ledger
was changed. No checkpoint/performance gate, stash, or push was run.

`scripts/agents.py check --path .` and `git diff --check` pass.
Integrator owns the gates. The next session starts with a fresh trunk merge;
subsequent front-end or emission changes require a new full selection.
