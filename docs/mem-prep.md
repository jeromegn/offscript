# Preparsing measurement and fallback work

Branch `agent/mem-prep`; initial implementation `f4e92b0a`.
Preparsing remains opt-in pending the decision below. Unit format is unchanged.

## Baseline: before further code changes

Measured 2026-11-06, release binaries, CPU 11, one compiler thread, five
repetitions, serial runs, runtime cached and script caches cold. Reference is the
supplied `/data/ferro-agents/probes/tier0_prepare-main` (`de21a758`), not current
main (`c7ab4043`). `prepare-measure.py --events instructions:u,cycles:u,page-faults
--phases=total --details=none`; whole-process memory uses `rss-measure.py`.
Table: Bowser configuration; instructions/cycles in millions; cycles least/median;
window faults are perf user faults; process faults are median minor faults.
RSS is the RSS tool's **minimum** peak across five runs, in KiB (not median).

| Script | Mode / paired reference | Instructions M | Cycles least / median M | Window faults | Process faults | Peak RSS KiB |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| base.js | main (vs on) | 891.60 | 677.48 / 684.58 | 24,471 | 28,444 | 110,260 |
| base.js | on | 978.54 | 693.97 / 721.58 | 21,613 | 26,121 | 102,572 |
| typescript.js | main (vs on) | 1393.08 | 1051.59 / 1200.32 | 36,726 | 43,775 | 150,460 |
| typescript.js | on | 1584.37 | 1126.75 / 1228.12 | 32,673 | 40,474 | 136,352 |
| dom-shim.js | main (vs on) | 2.66 | 1.71 / 1.73 | 65 | 2,747 | 34,800 |
| dom-shim.js | on | 3.08 | 1.98 / 2.00 | 56 | 3,247 | 34,052 |
| base.js | main (vs scratch) | 891.77 | 1273.04 / 1331.26 | 24,466 | 28,452 | 112,268 |
| base.js | scratch | 983.77 | 1164.59 / 1356.24 | 21,616 | 26,056 | 104,632 |
| typescript.js | main (vs scratch) | 1393.37 | 1170.42 / 1577.58 | 36,724 | 43,762 | 150,724 |
| typescript.js | scratch | 1642.77 | 1277.08 / 1348.71 | 32,718 | 40,457 | 138,328 |
| dom-shim.js | main (vs scratch) | 2.66 | 2.58 / 2.61 | 65 | 2,736 | 35,204 |
| dom-shim.js | scratch | 3.65 | 2.54 / 3.54 | 54 | 3,209 | 35,428 |

Both CLI and Bowser were measured. CLI instruction totals (main/on/scratch):
base.js 891.79/978.61/983.60 M; TypeScript 1393.14/1584.61/1640.92 M;
dom-shim 2.66/3.09/3.65 M. Cycle results vary strongly between the two measurement
epochs (paired main base.js median 685 M versus 1331 M). Use paired comparisons;
do not interpret the scratch epoch as evidence of a speedup. Instructions and
memory are stable enough to reject default-on without relying on noisy cycles.

Page: `bench/tier0/e2e.py`, tiered policy, five repetitions, CPU 11. It measures
the complete dom-shim + base + harness load, not just the preparation window.
Page RSS and wall are medians; this harness reports instructions, not cycles.

| Mode | Instructions M | Peak RSS KiB | Wall ms (noisy) |
| --- | ---: | ---: | ---: |
| main | 7454.58 | 140,872 | 1077.08 |
| on | 7545.18 | 131,080 | 1030.51 |
| scratch | 7548.85 | 134,536 | 1034.07 |

Baseline on vs main: base.js instructions +9.8%, process faults -8.2%,
RSS -7.0%; TypeScript +13.7%, -7.5%, -9.4%. Page instructions +1.2%,
RSS -7.0%. Small-script process faults increase ~18% despite lower window faults.
The requested <=main instructions/cycles and >=15% process fault/RSS reductions
are not met. AST-free vs scratch-only improves instruction counts, especially
TypeScript, but does not remove enough of the summary path's recurring work.

## Controls and ownership

- `FERROSCRIPT_PREPARSE_SCRATCH=1`: AST-free handler with scratch fallback.
- Also set `FERROSCRIPT_PREPARSE_AST=1`: scratch-only comparison.
- `FERROSCRIPT_PREPARSE_STATS=1`: summary/arena accounting (do not time with it).
- Unset `FERROSCRIPT_PREPARSE_SCRATCH`: ordinary preparation.

Accepted subtrees avoid scratch AST/semantics; unsupported attempts rewind into
the full parser. Per-body temporary maps borrow source names. Summary vectors
and synthetic headers live until script preparation completes. Scratch reuse is
script-local and capped at 2 MiB; existing 64 MiB compiler warm-pool and release
controls are unchanged. Rejected parents can repeat token work and scratch
parents build ASTs for descendants. Those costs remain to be profiled.

## Next step

Count syntax-handler fallback locations, extend the largest safe grammar groups,
remeasure, and retain the off switch. Default-on requires the stated thresholds;
coverage alone does not justify enabling it.

Integrator Test262 selections: `language/statements/function`,
`language/expressions/arrow-function`, `language/statements/class`,
`language/eval-code`, `language/statements/let`, `language/statements/const`,
`annexB/language`. If default-on qualifies, run full linked corpus at 2 and
independent corpus at inf, and all seven selections with the new default.

Raw local measurements: `target/mem-prep-session/{perf-*,rss-*,page-*}`.
No checkpoint gates were run.
