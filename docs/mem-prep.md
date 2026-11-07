# Streaming preparation: compact first-pass ownership

Branch `agent/mem-prep`, based on required merge `52ed3104`.
Streaming remains **off by default**. This session saves 2.5% of base.js
streaming instructions and preserves its fault reduction. It does **not** meet
the streaming-on budget; automatic selection and default enablement are deferred.
No unit format or cache identity change.

## Change and cost model

Previously, both parser passes built semantic scope graphs for every statement.
The first pass now collects borrowed declaration/use facts for flat statements
and validated deferred scope packets, then commits owned whole-list facts.
Parameters, named function expressions, implicit arguments and packet lexical
bindings resolve references before capture summaries are committed. Unused
read/write bits were removed from the ownership summary.

Eager bodies, classes, complex parameters and unsupported lexical contexts retain
the semantic collector. Linear name checks are limited to 32 declarations or
parameters per scope. A rejected fast attempt discards its provisional facts;
replay still performs semantic validation on every statement before publication.
An executable failure retains the logged, checked whole-file fallback.

The fast path covers **5,120/6,992** base statements and **4,524/5,326** TypeScript
statements. Both large sources and the page finish with `fallback=none`.
`fast_scan=` now reports admission counts. Captures, hoist order, binding spans,
flags and canonical IDs agree with the semantic collector and whole-file oracle.

Facts borrow only the current callback's AST/packets and die before its arena
resets. Name strings are copied only when whole-list ownership requires them.
The local vectors allocate on demand and have statement lifetimes; there is no
new cache or pool. Existing semantic reuse stays bounded at 2 MiB. Remaining
memory includes runtime/code, source, summaries, final bytecode/catalogs, largest
statement scratch and allocator capacity. Stage vectors remain an allocation
cost; fewer scope graphs alone does not establish an RSS win.

## Operation

`FERROSCRIPT_STREAM_SCOPE_BODIES` still selects sorted opening-brace offsets:
`30` for base.js, `838` for TypeScript, `9426` for the measured page;
an empty value selects the script root. The two selected regressions use `22`.
Unicode source, nested selected contexts, named/async/generator selected headers,
non-simple or lexically enclosed parameters, dynamic scope, contextual packets,
root resources and native helper ordinals keep their existing logged fallback.

## Measurements

Authoritative receipts: `target/mem-prep-cheap/final15/`; frozen binary hashes:
`target/mem-prep-cheap/binaries.sha256`. CPU 15 held its host-wide flock.
Both builds use the same release-equivalent test262 overrides: opt-level 3,
all packages including jawsm at 3, thin LTO, 16 codegen units, no incremental,
debug assertions or overflow checks. Probe: system allocator; CLI: jemalloc.
Saved main binaries were copied from the supplied probes (mtime 09:21 EST).
All final cache paths are absolute; runtime cache directories are mode 0700.
Earlier overlapping/relative-cache measurements were discarded.

`prepare-measure.py`: medians of three acknowledged preparation windows.
Billions of instructions, Bowser configuration:

| Workload | Saved main | Prior streaming | New streaming | QuickJS-NG |
| --- | ---: | ---: | ---: | ---: |
| base.js | .872212 | 1.583506 | 1.543924 (-2.50%) | 1.587881 |
| TypeScript | 1.323286 | 2.173105 | 2.131225 (-1.93%) | 2.250811 |
| page, complete CLI process | 1.181998 | 1.900307 | 1.862909 (-1.97%) | 1.658122 |

Base pre-scan: **.477190 -> .439161G**; replay: **.880796 -> .880467G**.
Total-window cycles: **.868273 -> .856507G** base, **1.406203 -> 1.333134G**
TypeScript. Page cycles: **1.093540 -> 1.066352G**. Cycles/timing depend on
host conditions; instruction reductions are the stronger attributable evidence.
Same candidate, streaming off: **.882019G** base; streaming still costs **75%**
more. Removing the entire remaining pre-scan would leave 1.105G: replay and
other work must save another .179G to reach the off +5% budget.

`vs-quickjs.py`, seven runs: median wall seconds / least peak MiB / median
process minor faults. These include bootstrap, unlike preparation windows.

| Workload | Saved main | Prior streaming | New streaming | QuickJS-NG |
| --- | --- | --- | --- | --- |
| base prepare | .176 / 72.7 / 18079 | .216 / 65.2 / 10623 | .211 / 68.1 / 10496 | .173 / 34.9 / 8606 |
| TypeScript | .260 / 97.8 / 25125 | .334 / 94.6 / 18869 | .333 / 97.0 / 18764 | .252 / 66.1 / 16638 |
| page | .190 / 65.1 / 16526 | .256 / 66.2 / 12019 | .253 / 66.3 / 11893 | .200 / 35.1 / 8654 |

Interleaved `rss-measure.py`, five-run medians, prior -> new streaming:
base **10675 -> 10539 faults**, **63.90 -> 65.92 MiB**;
TypeScript **18925 -> 18807 faults**, **93.25 -> 95.00 MiB**.
RSS differences are within the host's few-MiB noise: **no new RSS win claimed**.
Interleaved saved main -> new: base 18044 -> 10533 faults, 69.77 -> 66.17 MiB;
TypeScript 25199 -> 18795 faults, 94.57 -> 95.53 MiB.
Small-script matched RSS differs by 1.7 MiB; no floor claim.
CLI ELF text: **70,767,795 -> 70,773,371 bytes** (+5,576; +0.008%).

## Validation and next step

Final scope differential tests, selected regression scope oracle, base whole-file
scope/catalog oracles and executable selected-header/child oracle pass.
Both JS regressions pass whole-module compilation in both configurations (8
variants). Their filtered encode-checked linked corpus passes at threshold 2;
independent corpus passes at `inf`, in both configurations, asserting zero
native compilations below threshold. New regression covers forward captures,
packet lexical/parameter shadowing, named recursion and mapped/arrow arguments.
An earlier ordinary `--lib` run passed 435 tests / 21 ignored before the final
scope-size cap; final focused oracles check that cap. A mistakenly unfiltered
ignored-probe run was stopped; its unrelated missing-input failures are discarded.

Test262 `language/statements/variable` and `language/arguments-object`:
**769/769 variants pass at each optimization setting**. Full corpora,
language/ and annexB/ were not run; checkpoint/merge gates belong to the integrator.
Agent path and whitespace checks pass.

Skipping common scope graphs removed .038G; .439G of pre-scan remains.
A small exploratory sample put `Lexer::next_token` first (35% of 480 samples).
Treat that sample as direction, not full attribution. Next, supply
whole-list declaration/hoist/use packets without repeating full grammar work,
and profile replay's semantic/catalog versus emit/link costs separately.
Removing only pre-scan semantics will not reach the measured .926G target.
