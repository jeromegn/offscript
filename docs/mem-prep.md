# AST-free preparsing: enabled by default

Branch `agent/mem-prep`; baseline `f4e92b0a`; measurement commit `eba2c143`;
fallback closure `a4fa4e40`. Default-on decision: memory/fault and cycle gains
justify the instruction increase; merged `cdc7c22e` in `073d196b`.

## Method and controls

2026-11-06, release, CPU 11, one compiler thread, serial source-cold runs with
runtime cached. Reference: supplied `tier0_prepare-main` / `ferroscript-main-de21a758`
(`de21a758`, not newer main `c7ab4043`). Preparation: `prepare-measure.py`
`--events instructions:u,cycles:u,page-faults --repetitions 5 --phases=total --details=none`.
Cycles are least/median; instructions and perf user faults are medians. Whole-process
faults are median minor faults from `rss-measure.py`; its peak RSS statistic is
**minimum of five**, in KiB. Page RSS is median peak; all page rows have five runs.
Shared-host wall/cycle noise was repeated, not treated as a reliable speedup.

- AST-free plus scratch fallback is the default.
- `FERROSCRIPT_PREPARSE_SCRATCH=0`: disable preparsing (off).
- `FERROSCRIPT_PREPARSE_AST=1`: scratch-only.
- `FERROSCRIPT_PREPARSE_STATS=1`: counts, arena accounting, fallback token/offset
  and lexical rejection reason; disabled in performance runs.

## Step 1: measured before further code changes

Bowser preparation; I/C in millions, WF = window faults, PF = process faults.

| Script | Mode / paired main | I | C least / median | WF | PF | RSS KiB |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| base.js | main vs on | 891.60 | 677.48 / 684.58 | 24,471 | 28,444 | 110,260 |
| base.js | on | 978.54 | 693.97 / 721.58 | 21,613 | 26,121 | 102,572 |
| typescript.js | main vs on | 1393.08 | 1051.59 / 1200.32 | 36,726 | 43,775 | 150,460 |
| typescript.js | on | 1584.37 | 1126.75 / 1228.12 | 32,673 | 40,474 | 136,352 |
| dom-shim.js | main vs on | 2.66 | 1.71 / 1.73 | 65 | 2,747 | 34,800 |
| dom-shim.js | on | 3.08 | 1.98 / 2.00 | 56 | 3,247 | 34,052 |
| base.js | main vs scratch | 891.77 | 1273.04 / 1331.26 | 24,466 | 28,452 | 112,268 |
| base.js | scratch | 983.77 | 1164.59 / 1356.24 | 21,616 | 26,056 | 104,632 |
| typescript.js | main vs scratch | 1393.37 | 1170.42 / 1577.58 | 36,724 | 43,762 | 150,724 |
| typescript.js | scratch | 1642.77 | 1277.08 / 1348.71 | 32,718 | 40,457 | 138,328 |
| dom-shim.js | main vs scratch | 2.66 | 2.58 / 2.61 | 65 | 2,736 | 35,204 |
| dom-shim.js | scratch | 3.65 | 2.54 / 3.54 | 54 | 3,209 | 35,428 |

Both CLI/Bowser were measured. CLI I (main/on/scratch): base 891.79/978.61/983.60 M;
TypeScript 1393.14/1584.61/1640.92 M; dom-shim 2.66/3.09/3.65 M.
The scratch epoch's main base cycle median was 1331 M vs 685 M in the on epoch;
compare paired references, not absolute cycle counts across those epochs.
First `e2e.py` page I: main/on/scratch 7454.58/7545.18/7548.85 M; median peak RSS
140872/131080/134536 KiB. Wall medians 1077/1031/1034 ms were noisy.
Baseline on misses default targets: base I +9.8%, PF -8.2%, RSS -7.0%;
TypeScript I +13.7%, PF -7.5%, RSS -9.4%.

## Step 2: largest fallback groups closed

Initial failed attempts: base 2,877; TypeScript 4,547. First failing-token counts:

| Group | base.js | TypeScript |
| --- | ---: | ---: |
| Object / pattern start `{` | 696 | 886 |
| Nested/loop let + const | 541 | 2,181 |
| new | 536 | 214 |
| switch | 95 | 611 |
| Optional chain / template head / try | 306 / 132 / 141 | 0 / 156 / 37 |

Added data objects/computed keys/spread, constructor calls, lexical classic loops,
simple for-in/of, leaf lexical blocks and switch; reused oxc's >=/>>/>>> re-lexer.
Lexical elision requires unique names, all uses inside the declared region and
no child functions in that body. Other layouts/methods/patterns retain fallback.
Eager-vs-summary catalog oracles match captures, storage/context flags and names:
base **4,891/5,659 (86%) AST-free**, up from 3,016/5,221; TypeScript
**11,051/11,589 (95%)**, up from 7,993/10,039. These percentages are of summarized
functions. Summary source-span unions cover only 28.4%/49.6% of each full script.

Restored scratch unfinished cover-grammar checking (`{x = 1}` must fail).
Block/Annex B declarations explicitly fall back instead of entering the expression
grammar. Cache identity advanced to `syntax-handler-v77`; unit format is unchanged.
Final failed attempts: base 1,313 (70 child-layout + 24 shadow-layout guards),
TypeScript 1,981 (409 + 229). Remaining token groups: base optional chains 425,
templates 218, try 183, regexps 79; TypeScript patterns `{` 444, nullish 296,
templates 283. Counts describe attempts; a newly accepted parent changes which
children are visited separately. Failed TypeScript source-offset distance grows
1.11 -> 1.72 MB despite fewer attempts; late lexical guards account for 1.00 MB.

## Step 3: remeasurement and decision

Same five-run preparation method after closure:

| Script | Mode | I M | C least / median M | WF | PF | RSS KiB |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| base.js | main | 891.62 | 661.39 / 666.11 | 24,469 | 28,481 | 111,852 |
| base.js | on | 937.00 | 642.39 / 648.88 | 21,056 | 26,217 | 98,232 |
| typescript.js | main | 1393.03 | 1030.81 / 1031.95 | 36,708 | 43,770 | 150,308 |
| typescript.js | on | 1523.31 | 1013.15 / 1015.50 | 30,476 | 38,329 | 128,056 |
| dom-shim.js | main | 2.66 | 1.72 / 1.73 | 62 | 2,763 | 34,896 |
| dom-shim.js | on | 2.95 | 1.84 / 1.87 | 61 | 3,298 | 33,360 |

On vs main: base I +5.1%, C -2.6%, PF -7.9%, RSS -12.2%; TypeScript
I +9.4%, C -1.6%, PF -12.4%, RSS -14.8%. Neither meets the required
<=main I/C plus >=15% PF/RSS reductions. **Default enabled by the integrator: cycles, memory and faults take priority.**
Repeated page with a local copy of `e2e.py` adding cycle/fault counters only:

| Page mode | I M | C least / median M | PF | RSS KiB | Wall ms |
| --- | ---: | ---: | ---: | ---: | ---: |
| main | 7453.30 | 3591.10 / 3625.04 | 28,900 | 139,144 | 796.85 |
| baseline-on | 7544.13 | 3578.10 / 3651.86 | 27,131 | 132,712 | 797.75 |
| baseline-scratch | 7547.52 | 3583.06 / 3612.56 | 26,906 | 132,112 | 787.44 |
| final-on | 7503.22 | 3528.78 / 3573.94 | 26,527 | 129,796 | 774.23 |

Baseline page modes use the frozen pre-change binary. Final page vs main:
I +0.7%, C -1.4%, PF -8.2%, RSS -6.7%; repeated wall no longer shows a regression.
Three-run phase I M (main -> on); nested rows must not be summed twice:

| Phase | base.js | TypeScript |
| --- | ---: | ---: |
| Whole direct preparation | 733.84 -> 773.61 | 1095.99 -> 1216.90 |
| Parse (includes speculation/scratch checking) | 207.31 -> 322.10 | 282.33 -> 584.52 |
| Scopes | 154.57 -> 118.24 | 208.18 -> 132.30 |
| Catalog | 139.66 -> 113.62 | 269.24 -> 203.09 |
| Reachable emission | 202.58 -> 175.56 | 254.28 -> 201.15 |
| Static names | 11.00 -> 11.99 | 58.37 -> 61.64 |
| Direct setup | 87.31 -> 89.90 | 139.64 -> 143.62 |

The excess is in parsing, not the avoided scope/catalog/emission work. Legacy
leaf-plan/compact-clone windows are inactive (0). Emitted units are unchanged:
base/TypeScript 1,608,109/2,406,692 bytes, native entry 4,096 bytes each.
Release probe ELF text grows 14,520 bytes; data/BSS grow 2,024/3,896 bytes.
Per-body maps borrow source; reference extents coalesce, reason cells are on stack,
region closure scans the body's bounded lexical map. No new persistent roots.
Scratch stays script-local, capped 2 MiB; existing 64 MiB pool/idle/release rules hold.

## Validation and next step

Four syntax tests pass (15-function no-AST callback, 7,200 expression combinations,
errors/rewind and catalog oracle), plus both full-script structural oracles.
Encode-checked `tier0-preparse` linked/independent selections pass at inf and 2
(10 cases per path/setting, both optimization configurations). New JS regression
passes both whole-module configurations. Focused bootstrap/cache replay passes.
Object and for-of Test262: **3,693/3,694** at each optimization setting. Sole failure:
`language/statements/for-of/head-await-using-fresh-binding-per-iteration.js` module;
unsupported dynamic compilation reproduces with preparsing off and frozen baseline.
`agents.py check --path .` and diff whitespace checks pass. No checkpoint gates run;
default-on full corpora/lib and eleven-directory Test262 checks now running
(receipts under `target/mem-prep-default/`).
Next: reuse validated child summaries from rejected parents and represent nested
lexical scopes without late rejection; then close patterns/nullish/templates and
remeasure. Keep such caches source/context keyed, script-local and bounded.
Integrator Test262: `language/statements/function`, `language/expressions/arrow-function`,
`language/statements/class`, `language/eval-code`, `language/statements/let`,
`language/statements/const`, `annexB/language`; add `language/expressions/object`,
`language/expressions/new`, `language/statements/for-in`, `language/statements/for-of`,
`language/statements/switch`.
Raw local receipts/scripts: `target/mem-prep-session/`; no shared ledgers changed.
