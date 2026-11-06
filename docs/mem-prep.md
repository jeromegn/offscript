# Tier 0 preparsing: default-on, child reuse and lexical regions

Code head `db715683`, branch `agent/mem-prep`; merged main `cdc7c22e` in
`073d196b`. Supplied measurement reference: `tier0_prepare-main` (`de21a758`),
which predates the required native-exceptions merge. No unit format change;
cache identity advanced to `preparse-lexical-context-v84`.

## Changes

- `7720a418`: preparsing defaults on within opt-in tier 0.
  `FERROSCRIPT_PREPARSE_SCRATCH=0` disables it; `FERROSCRIPT_PREPARSE_AST=1`
  keeps scratch-only checking. Compact/trivial diagnostic modes remain.
- `b73b85f5`: retain completed syntax-only children after parent rejection.
  Headers still use the normal grammar; validated bodies transfer ownership
  without another AST/semantic pass. Rejected parents with reusable children
  bypass the discarded scratch-parent AST. Lexer/parser errors disqualify
  retention. Cache entries are consumed, cleared outside one 32 KiB source
  window and released with the parser; no arena borrows or cross-script roots.
- `2d9b857b`: represent lexical parents, declarations and child ownership
  directly. Own-body references resolve before eviction; var/lexical conflicts
  retain the full checker. Closing a lexical region is O(1), replacing a scan
  over all lexical names. Packets are sorted once for source-offset lookup.
- `db715683`: prune empty and leaf-only regions before materializing compact
  block boundaries. Children retain their nearest lexical owner. Ordinary
  summaries, including leaves, avoid a heap statement-bucket vector.
- Default-on validation exposed summaries inside `with`; those contexts now
  use complete syntax and main's guarded object-environment emitter.
- `c6fed994`: fix the inherited default-parameter arguments failure. Body
  shadowing preserves the implicit object only when parameters read it. The
  existing scan is reordered, with no extra traversal or unnecessary object
  for rest/literal defaults. Let/const/function shadowing, escaping parameter
  arrows and native BigInt children have JS regressions.

All new scratch is script-local. The existing 64 MiB warm-pool cap, two-second
idle release and explicit host release API are unchanged. Scratch AST fallback
retains its 2 MiB arena cap. No new persistent roots, copied bodies or decoded
source representations were introduced.

## Measurements

Release `tier0_prepare`, one compiler thread, CPU 11, cached runtime, fresh script
cache; five interleaved runs against supplied main. Cycles report least/median.
Perf windows use instructions:u, cycles:u and page-faults; whole-process faults
and median peak RSS use wait4. Later epochs exclude CPU 11 and SMT sibling 27
from this lane's tests. Other lanes remain active; wall time is not a speed claim.

| Step | base.js I M | TypeScript I M | Raw receipt |
| --- | ---: | ---: | --- |
| default-on | 941.43 | 1531.28 | `default/` |
| child reuse | 931.82 | 1462.38 | `reuse/` |
| lexical regions | 928.60 | 1390.54 | `scopes/` |
| pruned/final | 927.19 | 1381.48 | `pruned-final/` |

Main is approximately 891.6 M / 1393.1 M. Final instructions are +4.0% / -0.8%
against main, down 1.5% / 9.8% against default-on. Earlier commits retain the
per-step cycle/fault/RSS tables. Final two independent five-run epochs follow;
WF = preparation-window faults, PF = whole-process minor faults, RSS in KiB.

| Epoch/script/mode | I M | C least/median M | WF | PF | Peak RSS |
| --- | ---: | ---: | ---: | ---: | ---: |
| first/base.js/main | 891.63 | 733.98/744.00 | 24,469 | 28,468 | 112,176 |
| first/base.js/lane | 927.19 | 754.35/760.90 | 20,872 | 24,847 | 100,120 |
| first/typescript.js/main | 1393.13 | 1392.05/1835.00 | 36,728 | 43,758 | 150,976 |
| first/typescript.js/lane | 1381.48 | 1474.26/1602.02 | 26,796 | 33,848 | 120,072 |
| first/dom-shim.js/main | 2.66 | 2.08/2.55 | 65 | 2,749 | 35,188 |
| first/dom-shim.js/lane | 3.03 | 2.20/2.34 | 52 | 2,805 | 33,284 |
| repeat/base.js/main | 891.69 | 771.37/825.40 | 24,467 | 28,518 | 110,400 |
| repeat/base.js/lane | 927.33 | 778.91/800.61 | 20,830 | 24,847 | 101,004 |
| repeat/typescript.js/main | 1393.07 | 1204.07/1535.14 | 36,722 | 43,810 | 148,960 |
| repeat/typescript.js/lane | 1381.69 | 1064.64/1227.40 | 26,725 | 33,865 | 121,756 |
| repeat/dom-shim.js/main | 2.66 | 1.83/1.85 | 64 | 2,797 | 33,168 |
| repeat/dom-shim.js/lane | 3.03 | 2.02/2.12 | 57 | 2,787 | 35,112 |

Base: median cycles -3.0% to +2.3%, faults -12.7% to -12.9%, RSS -8.5% to -10.7%.
TypeScript: median cycles -12.7% to -20.1%, faults -22.6% to -22.7%, RSS
-18.3% to -20.5%. Cycle noise precludes a firm base speedup claim. Small dom-shim
retains +0.37 M instructions (~14%); its RSS flips by about 2 MiB between epochs,
tracking fixed-process variation. No reliable small-script memory win is claimed.
Probe ELF text: default 59,193,455 B -> final 59,253,683 B (+0.10%); data grows
360 B and BSS 792 B. Resident measurements above include all fixed/runtime cost.
Unit Wasm shrinks 1,608,109 -> 1,576,578 B on base (-2.0%) and
2,406,692 -> 2,057,661 B on TypeScript (-14.5%). Shared native entry text remains
4,096 B; dom-shim's 9,584 B unit is unchanged.

## Correctness

All nine final wrapper checks exited zero.

- Full linked corpus at 2: 904 cases, zero failures.
- Full independent corpus at inf and 2: 904 cases each, zero regressions.
- Library: 376 passed, 20 ignored; four focused syntax tests and both large-source
  catalog oracles also pass.
- Whole-module JS regressions: 16 cases pass across default and unoptimized.
- Test262 unoptimized: 16,084 variants, {'pass': 15935, 'runtime-failure': 141, 'unsupported-compiler': 2, 'fail-expected-runtime-error': 6}; `20261106T202714.913145562Z`.
- Test262 optimized: 16,084 variants, {'pass': 15935, 'runtime-failure': 141, 'unsupported-compiler': 2, 'fail-expected-runtime-error': 6}; `20261106T202714.910914095Z`.
- Test262 off: 16,084 variants, {'pass': 15935, 'runtime-failure': 141, 'unsupported-compiler': 2, 'fail-expected-runtime-error': 6}; `20261106T202928.362848882Z`.
- unoptimized vs off: 16,084 paired variants, 0 new failures.
- optimized vs off: 16,084 paired variants, 0 new failures.

Four focused syntax/catalog oracles include 7,200 expression combinations and a
no-AST callback for nested lexical captures. Full-source catalog oracles cover
base (5,071 AST-free / 5,762 summaries) and TypeScript (12,163 / 12,641).
The frozen CLI separately passed native-eager-child, parameter arguments and
promoted lexical-parent regressions. The full independent corpus checks no
first-use native contexts or first-call native bodies below the threshold.

Test262 selection (threshold 2, both optimization configurations):
`language/statements/function`, `language/expressions/arrow-function`,
`language/statements/class`, `language/eval-code`, `language/statements/let`,
`language/statements/const`, `annexB/language`, `language/expressions/object`,
`language/statements/for-in`, `language/statements/for-of`, `language/statements/switch`.

Next: integrator lane-check/page measurements at the converged head; profile
remaining optional-chain/template/pattern fallbacks before expanding grammar.
No checkpoint/perf gates ran here; no protected/shared ledgers changed.
`agents.py check --path .` and diff whitespace checks pass. Raw receipts and
frozen binaries are in `target/mem-prep-session2/`; initial controls are in
`target/mem-prep-default/`. Superseded mutable-binary Test262 runs are excluded.
