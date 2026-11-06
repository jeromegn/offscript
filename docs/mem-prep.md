# Preparation memory: control-flow summaries and semantic reservations

Starting head `9a265d0d`, branch `agent/mem-prep`. Reference probe/CLI frozen at
main `a71575b5` (no moving symlinks). Receipts, binaries and scratch diagnostic
sources: `target/mem-prep-session11/`. No setup, placement, encoding, link or
unit-format/cache-identity change.

## Peak attribution

Decimal MB: actual arena use and vector capacities. PREPARSE_STATS now splits
semantic arena use/capacity from flat capacity. Scratch-only System GlobalAlloc
instrumentation is absent from shipping source and performance probes.

| Base structure | Starting head | Final |
| --- | ---: | ---: |
| AST used / backing capacity | 25.381 / 33.537 | 22.400 / 33.537 |
| Deferred-body AST unions (subset above) | 6.497 | 3.845 |
| Other AST, headers, arena growth waste (residual) | 18.885 | 18.555 |
| Semantic arena used / capacity | 4.418 / 5.321 | 4.180 / 5.321 |
| Semantic flat capacity | 4.015 | 4.391 |
| Main catalog vectors | 3.431 | 3.364 |
| Scope packets | 2.424 | 2.599 |
| Eager Bodies + root | 10.317 | 9.991 |
| Compact creation plans | 0.174 | 0.184 |

Catalog scratch adds about 3 MB. The probe owns two 2.659 MB source Strings;
parsing borrows one. Native/runtime code pages, allocator bookkeeping and small
side maps are outside these totals. Untouched arena capacity is not resident.
Starting-head requested live heap after parse/scopes/catalog/emission is
47.82/57.62/63.92/74.90 MB; final 47.88/58.09/64.31/74.97 MB. Maximum heap is
75.17 -> 75.25 MB, preparation return 37.83 -> 37.82 MB, after setup
36.12 -> 35.96 MB. The RSS win comes from touching less AST memory, not shrinking
reserved heap. Parse allocation traffic stays 64.75 MB; emission traffic falls
26.68 -> 26.02 MB. These heap observations include diagnostic bookkeeping.

## Changes and cost model

- Syntax-only summaries cover ordinary labels/labeled jumps, nullish operations,
  try/catch/finally and simple array bindings in iterator heads. Flat facts
  replace deferred AST. Labels use a function-local depth-bounded stack; catch
  bindings retain the lexical region needed by child closures. Names borrow source.
- Nullish/logical mixing retains early errors. Chained labels, catch/var aliases,
  destructured catch parameters, array defaults/rest/nesting retain full parsing.
- Round large semantic capacity hints to power-of-two growth boundaries. An
  estimate of 29,166 for 29,216 symbols otherwise doubles monotonic-arena vectors,
  retaining old buffers. After the AST cut this inflated base semantic capacity
  to 20.09 MB; rounding restores 9.71 MB. TypeScript 25.95 -> 23.93 MB.
  Small-script hints are unchanged. Tables still grow normally; no new cache,
  source copy or root. The 64 MiB worker cap, two-second idle and explicit release
  remain unchanged.

## Measurements

Release probes, CPU 11, one compiler thread, cached runtime/fresh source cache,
five interleaved runs. Instructions/cycles are total-window counts; faults/RSS
are whole-process wait4 medians. Own builds/tests finished for these runs. The
shared host still makes cycles and wall time noisy.

| Source / reference | Instructions M | Cycles least / median M | Faults | RSS KiB |
| --- | ---: | ---: | ---: | ---: |
| base / main | 925.170 | 1291.024 / 1340.650 | 24,696 | 101,032 |
| base / final | 848.576 | 1073.681 / 1094.612 | 21,117 | 87,984 |
| TypeScript / main | 1377.913 | 1020.914 / 1042.616 | 33,346 | 121,228 |
| TypeScript / final | 1334.612 | 914.992 / 949.610 | 32,115 | 117,608 |
| dom-shim / main | 3.054 | 1.996 / 2.086 | 2,684 | 34,816 |
| dom-shim / final | 2.952 | 2.068 / 2.156 | 2,660 | 34,860 |

Against main: base instructions/faults/RSS -8.3%/-14.5%/-12.9%; TypeScript
-3.1%/-3.7%/-3.0%. Dom-shim RSS +0.1%; no clear cycle win there.
Against this session's head: base -4.4%/-4.2%/-2.4%; TypeScript
-2.1%/-3.6%/-0.8%. Head-pair TypeScript median cycles +1.5% (least -3.5%).
Dom-shim instructions unchanged from head; RSS 31,388 -> 32,996 KiB while fixed
print(0) varies 30,800 -> 32,748 KiB. Do not claim a small-script memory win.
Five-run repeated-worker/head comparison: base faults/RSS -6.8%/-4.4%;
TypeScript -6.1%/+3.9%. TypeScript live peak falls 116.52 -> 115.55 MB and pooled
semantic capacity 18.18 -> 17.64 MB. Higher RSS remains unexplained by live
capacity; watch it. It is within 5% in these samples.

Page (shared engines): main 1,248.10 M instructions / 118,244 KiB (three runs),
final 1,166.82 M / 110,348 KiB (five): -6.5%/-6.7%. Median wall 306 vs 208 ms
in different epochs: no firm speed claim. Base/TypeScript unit bytes shrink
1,512,499/2,018,363 -> 1,474,461/1,936,529. Native entry remains 4,096 B.
Probe ELF text grows 6,240 B (+0.017%).

## Correctness and next step

- Four focused syntax/early-error/precedence/catalog tests pass. Complete-source
  base/TypeScript catalog oracles match eager capture/storage and static-name ABI.
- Three new whole-module regressions pass. Filtered linked corpus at 2 and
  independent corpus at inf: six variants each, zero failures. Repeated catch
  closures and iterator bindings exercise promotion/environment identity.
- Test262 at threshold 2, both optimization settings: 1,913 variants each,
  1,910 pass. Three existing runtime failures also fail on main: try/completion-values.js
  (sloppy/strict), for-of/head-await-using-fresh-binding-per-iteration.js (module).
  Reports: target/test262-agent/20261106T224430.*, 224441.*, 224635.*, 224735.*.
- Integrator directories: language/statements/try, language/statements/labeled,
  language/statements/for-of, language/expressions/coalesce. Also include
  language/expressions/assignment for nullish assignment validation.

The dominant remaining AST is the 18.55 MB residual beyond 3.85 MB deferred
interiors. Attribute its node/list layouts before a streaming/per-top-level arena
change; the present bump arena cannot free individual completed functions.
Remaining fallbacks include object/rest patterns, regexes and private/super
context. TypeScript retains 5.15 MB deferred AST and a 9.87 MB semantic arena
working set. No checkpoint gates or protected ledger/runner/adapter/script edits.
