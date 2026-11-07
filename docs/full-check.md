# Full correctness sweep and nested-eval repair

Merged `test262/trunk` by fast-forward to `6379ad90ccbb109cbf6323ec14f51afa019f1ccc`.
Previous checked source: `dde3f82d`. Incoming changes include streamed emission,
compact relocation linking, arena reuse, sparse scope facts, OXC constructors,
leaf eval, and removal of the standalone Boa frontend. Front-end/emission
changes required all Test262 scopes at both optimizer settings.

## Regression and repair

The full shipping sweep lost both variants of
`staging/sm/strict/eval-variable-environment.js`. The previous unoptimized
sweep already failed those variants. A focused reproduction failed in both
settings on the merged source.

A first-parent bisect identifies `9dc1de08` (landing `860e3292`, OXC leaf eval)
as the first bad shipping merge. `93b7f68d` and `7f881188` pass;
`9dc1de08` and `d4a54355` fail. Exact commands and results are in
`target/full-check/oxc-sweep/bisect{,-history}.log` and `bisect-*.log`.

OXC script entry saved the nested direct-eval variable environment before eval
installed its declaration scope. Nested sloppy eval could consequently declare
into the global placeholder instead of its caller's variable environment.
Save that environment after choosing the strict eval's fresh scope or the
sloppy eval's caller var scope, before creating a separate lexical scope.
The obsolete entry store is omitted for eval code.

`tests/js/nested-eval-variable-scope.js` covers sloppy and strict nested eval,
strict-root reads, lexical shadowing, repeated calls, and absence of global
leaks. Dynamic syntax stays in strings behind feature detection for whole-module
execution. The fixture fails on the preserved merged CLI and passes after the
repair. The lazy frontend identity advances to
`oxc-tiered-leaf-eval-var-scope-v6`.

## Full sweep on merged source, before repair

Frozen reference: `trunk-status.json` copied at `6379ad90`, with 91,698 variants.
Previous full reports: `20261107T165417.519284983Z` (unoptimized) and
`20261107T165417.516812413Z` (shipping).

| Check | Result |
| --- | --- |
| Full tiered Test262, threshold 2, unoptimized | 102,994 variants; 96,872 pass; zero reference/prior pass losses |
| Full tiered Test262, threshold 2, shipping | 102,994 variants; 96,873 pass; zero reference losses; two prior pass losses repaired below |
| Historical repaired variants | 154/154 pass in both full reports |
| Encode-checked corpus, threshold 2 | 1,040 cases; zero failures; 14,370 interpreter entries / 5,142 compilations |
| Independent corpus, inf | 1,040 cases; zero unchanged off failures or regressions; native promotion forbidden |
| Native JS, both compiler settings | 1,040 cases pass from 520 scripts |
| All integration targets, including lib | `test --tests` exits 0; 333 binaries; zero failures |

Full reports: `20261107T184449.344830938Z` (unoptimized) and
`20261107T184449.345855680Z` (shipping). Both are complete, without resumption,
and contain exactly the previous full variant set: 53,616 files / 102,994
variants, selecting core, annexB, proposals, intl402, staging and harness.
Runs use eight workers, batches of 32, a 300-second timeout, and threshold 2.
The raw results remain unchanged. Besides the two shipping pass losses,
290 existing failures change classification from `compiler-failure` to
`unsupported-compiler` in each setting. No other previously passing variant
stops passing.

## Verification on the final repaired binary

| Check | Result per setting, where applicable |
| --- | --- |
| `language/eval-code` and `staging/sm/strict`, threshold 2 | 549/549 pass, both settings; no eager fallback |
| All files with a passing full-run eager fallback | 50/50 pass, both settings; genuine batches of 2 or 8; zero fallback |
| Encode-checked corpus filtered to `eval`, threshold 2 | 38 cases; zero failures; 1,036 interpreter entries / 256 compilations |
| Independent corpus filtered to `eval`, inf | 38 cases; zero unchanged off failures or regressions |
| New native JS regression, both settings | 2/2 pass |
| Library unit selection `eval` | 13/13 pass |

Final eval-directory reports: `20261107T205331.525454190Z` (unoptimized) /
`20261107T205331.522699115Z` (shipping). Final fallback reports:
`20261107T205331.523787718Z` / `20261107T205348.642675105Z`.
Every one of the 33 unoptimized / 15 shipping passing full-run fallback rows
has passing genuine tiered coverage on this binary. Both prior shipping pass
losses are covered and pass. These focused results supplement the raw full
reports; a complete sweep and all-integration run were not repeated after repair.

Final CLI SHA-256:
`9a8a4130c452e9057ac85822b5f83b6ce070033b68c9a6e4cd53a053c0fcb442`.
`target/full-check/oxc-sweep/` preserves the frozen reference, merged CLI,
commands, logs, comparison, bisect, status changes, and audits.
`final-audit.json` verifies complete identical full selections, historical
repairs, final focused CLI/result hashes, recovered losses, and zero uncovered
fallbacks. `correctness.json` records command exits.

Reproduce with `run-test262.sh`, `run-corpora.sh`, `run-eval-directories.sh`,
`run-final-fallback.sh`, and `run-fixed-corpora.sh` in that scratch directory.
All builds use `scripts/agent-cargo.sh`; Test262 uses `scripts/agent-test262.sh`
and repeats shipping with `FERROSCRIPT_AGENT_TEST_OPTIMIZED=1`.
`TMPDIR` stays inside this worktree. The explicitly requested all-integration
exception uses `FERROSCRIPT_AGENT_ALL_TESTS=1`, with both JS variants.

## Cost and handoff

The runtime change moves an existing scope save rather than adding a second
save. Ordinary non-eval scripts keep their existing emission. By inspection,
there is no additional runtime allocation, copy, conversion, host crossing,
cache, or root; lowering performs one borrowed-name local lookup per eval
script. Preventing accidental global declarations also prevents their erroneous
retention. No RSS, CPU, or performance improvement is claimed or benchmarked.

`scripts/agents.py check --path .` and `git diff --check` pass. No protected
runner, adapter, gate, agent script, campaign or progress ledger was changed;
no checkpoint/performance gate, stash, or push was run.
Integrator selection: `language/eval-code` and `staging/sm/strict`.
Next session: merge trunk again and select scopes from subsequent changes.
