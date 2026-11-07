# Preparation walks: measured instruction win, wall target open

Branch `agent/prep-wall`; parent `61542720`, main reference `9ac4339f`.
The initial `git merge test262/trunk` was already up to date.
**The base.js and page wall-time target was not achieved.**

## Change and cost model

Class-field discovery used to walk all syntax whenever a script contained a
class. It now sorts the catalog's class starts once and skips statements,
functions and arrows containing no class. Discovery order is preserved,
including parameter defaults, heritage, computed keys, fields and static blocks.
The extra allocation is four bytes per class, released before body emission;
class-free input allocates nothing extra. No source bytes are copied.

Descendant discovery now revisits an emitted function's syntax only when its
retained body admitted children. Completed ordinary-function admission entries
are removed, as arrow entries already were. Hash capacity still lives until
preparation completes; removing entries does not shrink it.

Deferred-plan eligibility stops walking after rejection, including immediately
on a suspending child. The first rejection reason is unchanged; rejected scans
never return partial facts. Accepted scans pay predictable checks at expression,
statement and function boundaries. No caches, retained roots or host/Wasm calls
were added. Unit format and cache identity are unchanged.

## Profile and measurements

A release library/probe with frame pointers recorded 30 acknowledged base.js
`total` windows with `perf record --user-callchains`, CPU 18, one compiler
thread. No lost samples. Field discovery accounted for about 3.9% of user
cycles and deferred eligibility scanning about 2.7%. Kernel recording is denied
by this host's `perf_event_paranoid=2`; sys CPU is measured via wait4 instead.
Artifacts: `target/prep-profile/{window.data,window-inclusive.report}`.

Five interleaved Bowser preparation windows, final candidate against main:

| Workload | Instructions main / final | Cycles main / final | Faults main / final |
| --- | ---: | ---: | ---: |
| base.js | 845,721,793 / 833,943,218 | 1.051G / 1.041G | 15,670 / 15,669 |
| typescript.js | 1,293,196,708 / 1,282,691,817 | 1.617G / 1.565G | 19,894 / 19,775 |

Instructions fall 1.4% and 0.8%. These include the inherited small-name-set
commit. Cycles and elapsed time in this run were contended, so they do not
establish a latency win. Results: `target/prep-final-fallback/results.json`.

The isolated traversal change against `61542720` reduced base instructions
844.930M -> 834.948M and TypeScript 1293.199M -> 1282.208M. Five interleaved
window medians were 156.24 -> 148.22 ms and 225.75 -> 223.04 ms; treat elapsed
results cautiously under host activity (`target/prep-delta/results.json`).
The additional rejection checks saved another 1.1M base instructions; TypeScript
was essentially neutral (+0.01%). Their elapsed/cycle benefit is unproven
(`target/prep-scan-fallback/results.json`).

Final same-harness QuickJS comparison: release probe and CLI, CPU 18 under the
shared flock, one compiler/Rayon thread, 11 repetitions. Acquisition required
three low-load seconds on both physical siblings; sibling CPU 2 averaged 4.15%
busy during the harness (brief maximum 46.15%). F / Q below; wall/user/sys are
medians, RSS is the least sample, as defined by `vs-quickjs.py`.

| Workload | Wall ms F / Q | User ms F / Q | Sys ms F / Q | RSS MiB F / Q | Faults F / Q |
| --- | ---: | ---: | ---: | ---: | ---: |
| base.js | 154.60 / 149.12 | 118.33 / 130.60 | 38.03 / 17.89 | 76.50 / 34.96 | 19178 / 8603 |
| typescript.js | 232.58 / 224.31 | 181.58 / 192.20 | 49.83 / 32.80 | 100.71 / 66.18 | 26338 / 16638 |
| page | 183.07 / 167.49 | 140.87 / 149.24 | 37.84 / 18.82 | 65.21 / 35.05 | 17103 / 8651 |

Results: `target/vsq-accept/vs-quickjs.json`, `target/vsq-accept.log`.
Earlier runs were heavily contended and are not used for the wall conclusion.
Wasm sizes remain exactly 1,474,466 bytes for base.js and 1,936,529 bytes for
TypeScript, with 4 KiB native text, matching main and the traversal-only build.

Seven interleaved whole-process RSS samples against main, with absolute seeded
cache paths (`target/prep-wall-rss-final.json`):

- base.js: RSS 80,160 -> 80,420 KiB; faults 19,131 -> 19,157.
- typescript.js: RSS 104,348 -> 104,696 KiB; faults 26,350 -> 26,310.

These are whole-process peaks, including fixed runtime, live data, retained
capacity and temporary copies. No component-wise or RSS reduction is claimed.

## Correctness and handoff

- Six focused `tier0::deferred::tests` pass.
- `packed_direct_data_matches_segments` compares full discovery against pruning:
  payloads, addresses, names, relocations and lazy sites match across packed,
  staged, compact and nonzero-ID-base variants, including the new fixture.
- Final encode-checked threshold-2 corpus: eight cases, 140 interpreter entries,
  36 native compilations, no failures; `FERROSCRIPT_AGENT_TEST_OPTIMIZED=1`.
- Independent-unit corpus at infinity: eight cases, no regressions, no heat
  promotions, first-use native contexts or first-call native bodies.
- Ordinary `js_regressions -- tier0-class-discovery`: one passed.
- Filters: `tier0-class-discovery,tier0-named-site-closures,tier0-name-indices,`
  `tier0-suspension.js`. Logs: `target/prep-wall-scan-{tests,corpus-final,`
  `oracle-final,independent-final,js}.log`.
- `git diff --check` and `scripts/agents.py check --path .` pass.

Integrator Test262 directories: `language/statements/class` and
`language/expressions/arrow-function`. No local Test262 or checkpoint gates.

Risk: missing descendants/discovery order, covered by the oracle and regressions;
extra eligibility checks on accepted scans, with essentially neutral TypeScript
instructions in the incremental comparison. Fixed runtime/startup remains.
The remaining CPU gap is dominated by sys time: base 38 vs 18 ms and page 38 vs
19 ms. Next focus should be allocation/copy-driven faults in setup, placement
and linking, coordinated with the memory lanes. Do not claim the wall target
from this change; the integrator still needs to gate the branch.
