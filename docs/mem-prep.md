# Tier 0 preparser: memory attribution and next reductions

Branch `agent/mem-prep`, starting at `34d3d5b3`. Code wins: `9954bf93`
(optional chains), `e9c34434` (templates/empty bodies), `4cfb1d5d` (methods/pool),
plus the final name-vector lifetime change. No unit format/cache identity change.

## What owns the preparation peak

Allocation accounting uses actual arena bytes, Rust layouts, vector capacities,
and semantic-table capacities. `FERROSCRIPT_PREPARSE_STATS=1` now also reports
arena capacity, eager Body capacities, largest deferred AST ranges and name-list
capacity. Scratch-only System GlobalAlloc instrumentation measured requested
live/peak bytes and traffic per phase; performance probes do not contain it.
Small side-map/control/malloc overhead is not assigned to individual functions.

On base after the optional step, requested live heap at parse/scopes/catalog/
emission was 80.02/90.94/97.32/109.84 MB. It fell to 39.66 MB on preparation
return and 37.47 MB after setup. AST and semantic leases already end before setup;
earlier setup release cannot remove the preceding emission peak.

| Base structure (decimal MB) | Optional step | Methods/final |
| --- | ---: | ---: |
| AST used / backing capacity | 33.19 / 67.09 | 25.38 / 33.54 |
| AST within disjoint deferred-body unions | 14.21 | 6.50 |
| Other AST, headers and arena growth space (residual) | 18.98 | 18.88 |
| Semantic capacity | 10.43 | 9.34 |
| Main catalog vectors | 3.51 | 3.43 |
| Scope packets | 1.44 | 2.42 |
| Eager Bodies + root | 10.74 | 10.32 |
| Compact creation plans | 0.164 | 0.174 |

Starting-head AST use was 33.96 MB, including 14.88 MB in deferred bodies.
Reusable catalog scratch is ~3.04 MB. The probe owns two 2.659 MB source Strings
(input and snapshot); parsing borrows the snapshot. A registry copy and unit
Wasm/data representations arise later. Unused arena capacity is not resident
memory. The diagnostic emission peak fell from ~99 to ~90 MiB before the final
name-buffer change. The largest former deferred AST was a 147,328 B class method.
TypeScript's final AST/semantic capacities are 23.99/24.48 MB; its main catalog,
packets and eager Bodies are 6.49/4.73/9.73 MB. Semantic storage is now a large target.

## Changes and cost model

- Optional member/call chains and non-name delete use the syntax-only handler.
  Chains stay invalid assignment/update targets through their suffixes. Raw
  optional new callees, tagged chains and strict-sensitive bare delete keep
  full validation. Optional chains caused 428 base rejection attempts initially.
- Untagged, unescaped templates avoid AST quasis/cooked strings. Escapes and
  tags keep full parsing, including tag suffixes across newlines. Empty `{}`
  bodies avoid speculative parser state and redundant scope packets.
- Ordinary class/object methods/accessors with simple headers can preparse.
  Constructors, async/generator methods and computed owner bodies stay intact;
  nested functions remain eligible. Real headers preserve unique parameters,
  strictness and private/super/context validation. Base AST-free bodies rise
  5,071 -> 10,956; TypeScript 12,163 -> 13,548. Full-source catalog oracles agree.
- TypeScript crossed the old 24 MiB arena reuse cutoff (25.35 -> 23.99 MB),
  retaining a partly touched 16 MiB chunk through setup and adding ~5 MB peak
  despite less AST. The AST reuse cutoff is now 16 MiB. The overall worker cap
  remains 64 MiB, with two-second idle and explicit host release unchanged.
- Consuming the owned preparsed-name pointer vector releases its 1 MiB capacity
  before emission on both large scripts. `drain` previously kept it until return.
  The 56,536/51,956 spellings continue borrowing live source/arena storage.

No new persistent cache, root or source copy. A bounded scalar-return shortcut
was rejected: ~0.004 M dom-shim instructions saved did not justify its guard.

## Measurements

Release probes, CPU 11, one compiler thread, cached runtime/fresh script cache;
five interleaved runs. Instructions, process minor faults and RSS are medians;
cycles show least/median. Counter windows exclude fixed runtime compilation.
RSS/faults cover the whole process through wait4. Diagnostic walks are disabled.
Own tests/builds were finished for the final name-buffer comparisons; other
lanes remain active. Cycles vary materially across epochs; no firm speed claim.

| Script/reference | I M | C least/median M | Process faults | Peak RSS KiB |
| --- | ---: | ---: | ---: | ---: |
| base.js/de21a758 | 891.79 | 743.06/780.08 | 28,416 | 111,952 |
| base.js/final | 889.31 | 654.04/781.04 | 22,237 | 90,688 |
| typescript.js/de21a758 | 1393.07 | 1192.48/1551.99 | 43,715 | 150,748 |
| typescript.js/final | 1366.81 | 1068.45/1263.92 | 32,939 | 117,940 |
| dom-shim.js/de21a758 | 2.66 | 1.82/2.00 | 2,703 | 34,928 |
| dom-shim.js/final | 2.93 | 2.00/2.23 | 2,769 | 33,688 |

Paired against this session's starting binary (not crediting earlier preparsing):

| Script | Instructions | Process faults | Peak RSS |
| --- | ---: | ---: | ---: |
| base.js | -4.1% | -10.3% | -10.6% |
| typescript.js | -1.1% | -2.6% | -2.9% |
| dom-shim.js | -3.9% | +1.4% | -1.8% |

Stage base/TS instructions M: start 927.2/1381.5; optional 908.7/1381.6;
templates 894.8/1361.9; methods/trim 889.3/1363.2; final 889.3/1366.8.
Dom-shim retains ~0.26 M overhead against de21a758, down ~0.11 M this session.
Small-script RSS varies by a few MiB across epochs; no reliable memory win.
Repeated-worker preparation before the final 1 MiB release: measured-window
faults 11,301 -> 5,754 (base), 13,999 -> 7,520 (TS); whole-process faults
-30.2%/-29.8%, RSS -13.0%/-14.6% against de21a758. All buffer retention is bounded.
Base/TS units shrink 1,576,578/2,057,661 -> 1,512,499/2,018,363 B versus start.
Native entry text stays 4,096 B. Probe ELF text grows 2,868 B (+0.005%).

Page medians (three runs, shared engines): de21a758 1,231.21 M I / 143,088 KiB;
final 1,220.91 M / 128,004 KiB. Newer main a71575b5 is 1,247.98 M / 120,012 KiB:
final instructions -2.2%, but standalone page RSS +6.7%, above the 5% budget.
These are different bases: a71575b5 includes startup-text clustering, compiler
page reclaim and setup-index release absent here (57 changed files; CLI text
71.70 vs 78.89 MB). This does not prove the RSS cause. Integrator must check the
merged head; do not treat the older-base page win as a current-main gate pass.
The shared main symlink advanced mid-session; `methods/` uses a71575b5, other
final reference runs freeze versioned de21a758. `names-vs-start/` freezes 34d3d5b3.

## Correctness and handoff

- Four syntax/precedence/early-error tests and both complete-source catalog
  oracles pass. Eight pool lifecycle tests pass (20 MiB release regression).
- Final lifetime change: five direct-preparation tests pass; linked corpus at 2
  and independent corpus at inf: 24 cases each, zero failures/no native below
  threshold. Whole-module preparser regressions: 20 default/unoptimized variants.
- Class/object Test262: 10,887 variants in each configuration, 10,861 pass;
  24 runtime failures and two unsupported results exactly match prior statuses.
  Reports `20261106T213744.478454395Z`, `20261106T215656.392391980Z`: zero regressions.
- Function statement/expression Test262: 1,267/1,267 pass in each configuration
  (`20261106T220112.021164439Z`, `20261106T220137.328581721Z`). Optional-chain/delete
  179/179 and templates 114/114 also pass in both configurations.

Integrator directories: `language/statements/function`, `language/expressions/function`,
`language/expressions/optional-chaining`, `language/expressions/delete`,
`language/expressions/template-literal`, `language/statements/class`,
`language/expressions/object`; retain earlier arrow-function, eval-code, let,
const, annexB/language, for-in, for-of and switch selections.
Next: merged-head page/RSS/cycle gates, then remaining nullish/pattern/try AST
fallbacks and TypeScript semantic storage. Main catalog records are a smaller
item. No checkpoint gates or protected ledger edits ran here. Agent/whitespace
checks pass. Raw receipts and frozen binaries: `target/mem-prep-session3/`.
