# Default-on preparsing and validated-child reuse

Branch `agent/mem-prep`; merged main `cdc7c22e` in `073d196b`.
Default enabled in `7720a418`; `FERROSCRIPT_PREPARSE_SCRATCH=0` preserves the off
switch. `FERROSCRIPT_PREPARSE_AST=1` selects scratch-only validation.
The integrator accepted the prior instruction increase because cycles, memory
and faults improved. No unit format change in this session; cache identity is now
`preparse-lexical-context-v84` to invalidate prior context handling.

## Child reuse

A rejected syntax-only parent retains completed child summaries in a script-local
cache. The normal grammar still parses/validates each child's header; the body
transfers its validated summary without an AST, semantic pass or copy. Failed
parents with reusable children bypass the discarded scratch-parent AST.
Cache entries are limited to a 32 KiB source window, consumed on reuse, cleared
when the parser leaves that window and released with the parser. They contain
owned facts/source offsets, never arena pointers or cross-script roots. Parser
or lexer errors disqualify the failed window from retaining children.
The existing 64 MiB warm pool, two-second idle trim and host release API remain.

Default-on corpus testing exposed summaries inside `with`: those functions
require dynamic object lookup and now force the existing complete-syntax path.
This preserves main's guarded `in_with` emitter behavior. The source/catalog
oracle and a JS regression cover late rejected parents, captures, arrows,
rejected grandchildren and early errors.

## Five-run measurements, 2026-11-06

Release `tier0_prepare`, one compiler thread, CPU 11, cached runtime, fresh script
cache, interleaved with supplied `tier0_prepare-main` (`de21a758`). Preparation
windows use instructions:u, cycles:u and page-faults. RSS and minor faults cover
the whole process via wait4; RSS below is the median peak of five. Cycles were
noisy while other host lanes were active; least and median are both reported.
Raw receipts: `target/mem-prep-session2/{default,reuse}`.

Bowser preparation, instructions/cycles in millions:

| Step/script | I | C least/median | Window faults | Process faults | RSS KiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| default main/base.js | 891.70 | 695.10/1010.67 | 24,468 | 28,509 | 110,168 |
| default/base.js | 941.43 | 753.53/981.19 | 21,047 | 25,684 | 101,712 |
| default main/typescript.js | 1393.12 | 1794.30/1807.40 | 36,725 | 43,792 | 148,824 |
| default/typescript.js | 1531.28 | 1699.75/1862.75 | 30,473 | 37,750 | 129,596 |
| default main/dom-shim.js | 2.67 | 2.39/2.84 | 63 | 2,793 | 33,148 |
| default/dom-shim.js | 2.98 | 2.82/3.12 | 50 | 2,748 | 34,952 |
| reuse main/base.js | 891.63 | 1056.85/1150.72 | 24,469 | 28,481 | 110,432 |
| reuse/base.js | 931.82 | 951.50/1170.14 | 21,104 | 25,089 | 100,368 |
| reuse main/typescript.js | 1392.96 | 1495.43/1637.24 | 36,705 | 43,781 | 149,156 |
| reuse/typescript.js | 1462.38 | 1497.93/1646.29 | 30,434 | 37,799 | 128,332 |
| reuse main/dom-shim.js | 2.67 | 2.67/2.81 | 63 | 2,760 | 33,264 |
| reuse/dom-shim.js | 3.03 | 2.99/3.04 | 57 | 2,805 | 33,572 |

Child reuse cuts instructions relative to default-on by 1.0% on base.js and
4.5% on TypeScript. Against main, reuse is +4.5%/+5.0% instructions;
process faults are -11.9%/-13.7% and median peak RSS -9.1%/-14.0%.
Cycle medians are +1.7%/+0.6%; least cycles are -10.0%/+0.2%. Repeat under a
quieter host before treating cycle differences as a reliable effect.
Small dom-shim remains dominated by fixed cost and pays preparsing overhead.

## Lexical regions

The syntax handler now records scope parents, declarations and child ownership
instead of rejecting nested lexical captures, disjoint shadowing or external
uses of a shadowed name. It resolves the function's own references against those
regions, retaining only external uses. Var/lexical conflicts still fall back to
the general early-error checker. Compact block boundaries and child headers are
materialized only when descendants can capture locals; leaves retain no block
ASTs or lexical symbols. Closing a region is O(1), replacing a scan of all lexical
names. Packets are sorted once for source-offset lookup.

Structural oracles: base 5,071 AST-free / 5,762 summaries; TypeScript 12,163 /
12,641, up from 4,891 / 5,659 and 11,051 / 11,589 before this session. Scope records
are script-local, bounded by each 32 KiB parse attempt. No new warm-pool roots.
Release probe text: default 59,193,455 B; reuse 59,169,327 B; lexical 59,240,003 B.
Lexical step vs reuse: +70,676 B text (+0.12%), +640 B data, +2,464 B BSS.

Same five-run method; lexical-step own tests exclude CPU 11 and SMT sibling 27.

| Script/mode | I M | C least/median M | Window faults | Process faults | RSS KiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| base.js/main | 891.74 | 1243.27/1397.43 | 24,469 | 28,501 | 110,348 |
| base.js/lexical | 928.60 | 1256.78/1350.14 | 20,872 | 24,903 | 101,648 |
| typescript.js/main | 1393.12 | 2070.60/2084.28 | 36,723 | 43,786 | 148,916 |
| typescript.js/lexical | 1390.54 | 1786.64/1846.97 | 27,058 | 34,096 | 123,188 |
| dom-shim.js/main | 2.66 | 3.15/3.22 | 65 | 2,791 | 33,092 |
| dom-shim.js/lexical | 3.06 | 3.39/3.75 | 58 | 2,738 | 35,368 |

Against paired main: base I +4.1%, median C -3.4%, process faults -12.6%, RSS
-7.9%; TypeScript I -0.2%, median C -11.4%, faults -22.1%, RSS -17.3%.
Against default-on, lexical regions plus reuse reduce I by 1.4%/9.2%.
Small-script cost remains: dom-shim I +14.9% (0.40 M absolute), median C +16.6%
and RSS +6.9%. The fixed print(0) process also grows 32,692 -> 34,504 KiB;
the supplied main reference predates the required native-exceptions merge.
These measurements therefore include that baseline difference; no fixed-cost
saving is claimed. Recheck small-process RSS at the converged integration head.

## Materialize only capturable regions

A final allocation audit removes empty boundaries and regions without child
functions. Children move to their nearest retained lexical owner; references and
var/lexical conflicts are resolved before pruning. A summary without lexical
regions no longer allocates a heap statement-bucket vector, including every
summarized leaf. No copied summaries or additional persistent caches.
Five-run receipt `target/mem-prep-session2/pruned-final` (same method):

| Script/mode | I M | C least/median M | Window faults | Process faults | RSS KiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| base.js/main | 891.63 | 733.98/744.00 | 24,469 | 28,468 | 112,176 |
| base.js/final | 927.19 | 754.35/760.90 | 20,872 | 24,847 | 100,120 |
| typescript.js/main | 1393.13 | 1392.05/1835.00 | 36,728 | 43,758 | 150,976 |
| typescript.js/final | 1381.48 | 1474.26/1602.02 | 26,796 | 33,848 | 120,072 |
| dom-shim.js/main | 2.66 | 2.08/2.55 | 65 | 2,749 | 35,188 |
| dom-shim.js/final | 3.03 | 2.20/2.34 | 52 | 2,805 | 33,284 |

Final vs main: base I +4.0%, median C +2.3%, process faults -12.7%, RSS -10.7%;
TypeScript I -0.8%, median C -12.7%, faults -22.6%, RSS -20.5%. Cycles are being
repeated due to least/median disagreement. Fixed-cost RSS varies by about 2 MiB
between epochs; dom-shim's latest RSS is -5.4%, instructions +0.37 M. Text grows
13,680 B over the lexical step, data +488 B, BSS -1,976 B.

The inherited default-parameter failure is fixed in `c6fed994`: body-level
arguments shadowing preserves the implicit object only if parameters read it.
The existing scan is reordered, with no extra traversal or object for rest/literal
defaults that do not read it. New regressions cover let/const/function shadowing,
escaping parameter arrows and native BigInt children. The final frozen CLI passes
those cases, oxc-native-eager-child and promoted lexical parents at threshold 2.

## Validation

Four focused syntax/catalog tests pass, including a no-AST callback for nested
lexical captures. Both full-source catalog oracles pass. The 24-case filtered
independent selection at inf and 2 passes with zero first-use native contexts or
first-call native bodies. All 14 whole-module preparser regressions pass across
both optimization configurations. The earlier full lib check passed 376 tests.
Initial full-corpus failures from summaries inside with are fixed. The optimized
native-eager-child arguments failure reproduces with preparsing off; a focused
fix is being checked. Full linked at 2, independent at inf/2, lib and the requested
eleven Test262 directories are running; final results replace this paragraph.
Test262 uses a freshly rebuilt CLI at threshold 2, both optimization settings;
the off-switch control matches the first 116 inherited Annex B failures.

Integrator selections: `language/statements/function`,
`language/expressions/arrow-function`, `language/statements/class`,
`language/eval-code`, `language/statements/let`, `language/statements/const`,
`annexB/language`, `language/expressions/object`, `language/statements/for-in`,
`language/statements/for-of`, `language/statements/switch`.
Next: close remaining optional chains/templates/pattern fallbacks and measure
source-cold preparation and page RSS at the converged head. No checkpoint gates
were run. Receipts remain under `target/mem-prep-default/` and
`target/mem-prep-session2/`; no shared progress ledgers changed.
