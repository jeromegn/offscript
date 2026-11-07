# Oxc frontend lane

Branch: `agent/oxc-frontend`. This session merged trunk `910c4b9f` in
`93cbf079`; the cache-identity conflict keeps a fresh combined identity.

## Deliverable

Remove Boa from deferred native promotion, including preparation helpers.
Module compatibility removal from `1c041472` remains on this branch, as does the
ordinary-script removal from `925f99f8` (neither is yet in trunk).

- `compile_lazy_unit` uses checked oxc translation exclusively. Delete the Boa
  wrapper extractor, parse/scope adaptation, second lowering loop, and parsed
  body retention. Unsupported native wrappers now report explicitly.
- Enable all valid preparation-helper tags in the oxc boundary. Pattern helpers
  preserve the interpreter-selected declaration scope via `meta`; skip nested
  class static-block declarations, as the compatibility implementation did.
- Delete JAWSM's unused `translate_lazy_body` and
  `translate_preparation_helper` compatibility entry points. Existing eager
  outlining consumers remain separate.
- Refresh both ordinary-lazy and tiered cache identities.
- `ff65e568` repairs eight pre-existing losses from removing the ordinary Boa
  fallback: fractional class accessor keys now use oxc's JavaScript number
  formatter. Numeric field names and inferred function names use the same
  canonical spelling, including exponent thresholds. Reuse each field's
  formatted name instead of formatting twice.
- Add `oxc-deferred-native-helpers` and `oxc-numeric-class-keys` regressions.

## Correctness

- Final `--lib`: 402 passed, 18 ignored.
- New JS regressions: four whole-module cases pass at both optimizer settings.
- Fresh-cache, encode-checked tier 0, threshold 2: 142 selected cases pass,
  2,633 interpreter entries and 1,218 native compilations.
- Same independent selection at infinity: 142 cases, zero regressions and zero
  heat promotions, first-use native contexts or first-call native bodies.
- Filter: `oxc-native,oxc-deferred,oxc-numeric-class-keys,tier0-class,`
  `tier0-native-islands,tier0-data-islands,tier0-pattern-bindings,`
  `tier0-statement-islands,tier0-deferred,tier0-template-context`.
- Test262 directories for the integrator: `language/statements/class` and
  `language/expressions/tagged-template`. Also retain the previous module
  selection: `language/module-code`, `language/expressions/dynamic-import`.
- Full selected syntax: 8,683 variants at each optimizer setting. Initial
  candidate: 8,647 passes; supplied main: 8,655 passes. Rerunning the five
  unsupported files after the numeric-key fix restores eight variants at both
  settings; the remaining two unsupported variants also fail on main. Combining
  full runs with these focused reruns gives 8,655 passes and zero main-pass
  losses at each setting. The other 26 failures are unchanged runtime failures.
- `scripts/agents.py check --path .` and `git diff --check` pass. No checkpoint
  gate or full corpus was run.

## Cost model and measurements

Ordinary preparation already uses oxc. This deletion removes promotion's
fallback parser/scope work and its vector retaining parsed fallback bodies.
Successful native translations now place install/name metadata immediately.
A single function's wrapper string, oxc arena and catalog die before the next
iteration. No new cache, runtime root or unbounded retention is introduced.
The pattern rewrite runs only for borrowed initialization helpers. Numeric
keys are formatted at compile time; ordinary nonnumeric fields add no strings.

Matched release CLI `size -A`, merged parent / final, in bytes:

| Section | Before | After |
| --- | ---: | ---: |
| `.text` | 44,437,280 | 44,370,656 |
| `.text.ferroscript_startup` | 3,272,624 | 3,294,432 |
| Combined | 47,709,904 | 47,665,088 |

Net executable-text reduction: 44,816 bytes. Final preparation-probe `.text`:
37,027,056 bytes. The saved before probe predates the trunk merge, so its size
is not a matched deletion comparison.

CPU 19, shared measurement lock, seven process-memory runs and three instruction
runs against the supplied `tier0_prepare-main` / `ferroscript-main` binaries:

| Bowser preparation | Main peak KiB / candidate | Main faults / candidate |
| --- | ---: | ---: |
| print(0), interleaved RSS harness | 34,648 / 34,648 | 2,134 / 2,115 |
| base.js | 76,784 / 74,580 | 19,099 / 18,545 |
| TypeScript | 101,864 / 100,112 | 26,276 / 25,878 |

Bowser total instructions: base 853,203,876 / 841,394,489; TypeScript
1,297,455,850 / 1,285,489,807. These comparisons include merged trunk work;
this deletion does not establish a preparation-memory or speed improvement.

The reported page gate failure is not reproduced on this merged branch.
Seven-run exact `e2e.py --shared-engines --policies tiered` medians, main /
candidate: peak RSS 68,548 / 66,876 KiB, instructions 1,165,855,511 /
1,151,630,947, wall 0.2072 / 0.1846 s. Both return the expected page result.
This is a focused measurement, not a checkpoint gate result.

Final `vs-quickjs.py`, candidate / QuickJS-NG:

| Workload | Wall s | Peak MiB | Minor faults |
| --- | ---: | ---: | ---: |
| print(0) preparation | .016 / .003 | 34.7 / 15.8 | 2,093 / 233 |
| base preparation | .178 / .166 | 70.7 / 35.0 | 18,613 / 8,603 |
| TypeScript preparation | .293 / .258 | 95.4 / 66.2 | 25,948 / 16,638 |
| Page | .203 / .175 | 65.0 / 35.1 | 16,501 / 8,651 |

Small-process RSS disagrees between harness runs; no small-script memory win
is claimed. QuickJS's memory/fault and wall-time gaps remain. All exact
binaries, logs, size output and measurement JSON are in `target/oxc-session35/`.

## Remaining work

Contextual eval and tiered dynamic-function preparation still consume the Boa
script frontend in `src/units.rs`, `src/script_frontend.rs`, and `src/lazy.rs`.
Preserve caller private-name/super/new-target grants and no-native-below-threshold
behavior when migrating them. Then remove the engine's Boa scope adapter,
migrate shared JAWSM AST/interner consumers, and delete Boa Cargo/vendor entries.
Deferred rejection now has no compatibility retry; broader syntax gates remain
with the integrator. Wrapper copies and per-promotion catalogs still cost memory.
