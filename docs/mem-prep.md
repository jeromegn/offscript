# Default-on preparsing and validated-child reuse

Branch `agent/mem-prep`; merged main `cdc7c22e` in `073d196b`.
Default enabled in `7720a418`; `FERROSCRIPT_PREPARSE_SCRATCH=0` preserves the off
switch. `FERROSCRIPT_PREPARSE_AST=1` selects scratch-only validation.
The integrator accepted the prior instruction increase because cycles, memory
and faults improved. No unit format change in this session.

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

## Validation in progress

Four focused syntax/catalog oracle tests pass before the with-context fix.
The initial full linked run (898 cases) found the six with variants above and
one optimized oxc-native-eager-child arguments failure; the initial independent
run found the same failures plus an invalid assertion in the new test fixture,
which was corrected. Off-switch reproduction of native arguments is queued.
Full linked at 2, independent at inf/2, lib and the requested eleven Test262
directories are running; final results replace this section before handoff.
Test262 runs use a freshly rebuilt CLI, at threshold 2 in both optimization
configurations; a full off-switch control identifies inherited failures.

Integrator selections: `language/statements/function`,
`language/expressions/arrow-function`, `language/statements/class`,
`language/eval-code`, `language/statements/let`, `language/statements/const`,
`annexB/language`, `language/expressions/object`, `language/statements/for-in`,
`language/statements/for-of`, `language/statements/switch`.
Next: represent nested lexical regions directly and avoid late layout rejection.
