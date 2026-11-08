# Zoo performance lane

Base: `e09dec8e` (the preceding native-buffer ownership commit is still on
this branch). Main controls: release probes at `8b7618cf`.
Deliverable: avoid redundant work in Cranelift GC safepoint rewriting.
Execution policies, defaults, cache policies and unit formats are unchanged.

## Change and cost model

`vendor/cranelift-frontend/src/frontend/safepoints.rs`, `SafepointSpiller::rewrite`:

- Save the original predecessor before inserting reloads. Previously, every
  rewritten reference use inserted a stack address and load, and the backwards
  walk visited those new instructions too: copying their operands/results,
  resolving aliases, and looking up spill slots and safepoints. Their fresh
  values cannot be in the original liveness sets, and neither instruction can
  collect or contain a reference operand requiring another reload.
- Reserve loop-invariant stack slots directly from sorted, unique live-out
  vectors. Filtering preserves order; the scratch copy and second sort were
  redundant. Stack-slot assignment order stays the same.
- Skip rewriting when no value is live across any safepoint. Then no spill,
  reload, stack-map entry or edge split can be emitted.

State remains local to the existing function-builder context. There is no new
allocation, cache, root or retained capacity. Fewer visits and scratch copies
reduce compilation traffic; live JS data and native-code lifetime do not
change. The host binary shrinks 1,848 bytes; its size(1) text/data/BSS total
changes by +24 bytes, so this is not a meaningful fixed-runtime memory saving.

## Measurements

CPU 14 with both `/data/ferro-agents{,/tools}/.measure-cpu-14.lock` held.
One compiler/Rayon thread. Five interleaved repetitions for fixed work and
unmodified timed Zoo CodeLoad scores; three for large eval and preparation.
Fixed work is one Closure+jQuery eval pair, subtracting a zero-eval driver's
instructions. Driver/runtime caches are warm; eval units remain misses.
The first fixed repetition includes a cold top-level once-driver cache;
the all-warm repeat below checks sensitivity. RSS uses rss-measure.py/spawnrss:
least peak, median faults. These are agent test262 builds (JAWSM opt-level 0,
debug assertions enabled); release main is context, not patch attribution.

| Configuration | CodeLoad | Net G instructions | Pair peak KiB | Minor faults |
| --- | ---: | ---: | ---: | ---: |
| Before | 242 | 7.771534 | 98,112 | 17,774 |
| Candidate | 246 | 7.715792 | 97,236 | 17,774 |
| Release main control | 296 | 5.236124 | 94,300 | 17,256 |
| Exact Zoo QuickJS-NG | 13,517 | 0.107196 | 4,844 | 648 |

Instructions fall **0.7173%** (55,741,976 instructions). The +1.65% median
score is within the wide observed ranges: before 201--248, candidate 173--250,
QuickJS 8,060--18,797. Pair CPU 986.7 -> 1,023.0 ms and cycles 4.370 -> 4.711G
do not establish a timing win. The 876 KiB peak delta is below the supplied
3 MiB noise floor; faults are unchanged. No RSS improvement is established.

Seven more interleaved repetitions with both top-level drivers pre-warmed:
net instructions 7.770776 -> 7.715835G (**-0.7070%**, 54,941,452 instructions),
CodeLoad 248 -> 252 (+1.61%; ranges 241--251/244--256), median CPU 749.3 ->
743.6 ms, cycles 3.417 -> 3.370G. This confirms lower instruction work and a
small positive score median, without establishing a large throughput win.

RSS was checked again with ten further interleaved pairs. Individual repeat
minimum deltas were +6,100 and +4,008 KiB despite much smaller median deltas.
Across all 22 equivalent RSS pairs, peak KiB min/median/range are before
96,436/102,152/[96,436,105,372], after 97,236/103,402/[97,236,105,952]. The
pooled minimum/median increase 800/1,250 KiB, below the supplied noise floor;
per-batch minima are unstable. This is not evidence of lower resident memory.

Large eval, zlib initialization with zero compression loops: process
instructions 26.855093 -> 26.690131G (**-0.6143%**). Median CPU 2,318.1 ->
2,294.6 ms. Peak KiB min/median/range: before 262,152/263,584/[262,152,271,664],
after 263,492/263,596/[263,492,269,060]. The minimum rises 1,340 KiB and ranges
overlap; no resident-memory benefit is established. Median faults 70,693 ->
68,305, with overlapping ranges [69,706,71,902]/[68,076,69,970]. This driver
isolates compilation and initialization; it is not a new Zoo zlib score.

Bowser preparation instruction canaries: base 1.339866 -> 1.339943G (+0.0058%),
TypeScript 2.202198 -> 2.202007G (-0.0087%); native-shell counts match.
Paired preparation peak KiB/faults: base 63,676/10,224 -> 63,724/10,253;
TypeScript 85,172/17,422 -> 85,256/17,428. These do not show a memory change.
Release-main preparation control base/TypeScript peaks are 58,432/79,844 KiB;
profile differences matter when comparing them with the candidate.

Three-run tools/vs-quickjs.py context, candidate test262 build, seconds/MiB:

| Workload | Wall F/Q | Peak F/Q | Faults F/Q |
| --- | ---: | ---: | ---: |
| print(0) preparation | .0158/.0025 | 32.6/3.4 | 1,817/257 |
| base preparation | .1809/.1658 | 61.6/35.0 | 10,222/8,632 |
| TypeScript preparation | .2612/.2479 | 83.6/66.2 | 17,417/16,664 |
| Page | .2104/.2063 | 70.2/35.0 | 11,797/8,678 |

## Correctness and boundaries

- CLI and preparation probe build through scripts/agent-cargo.sh.
- Native text matches byte for byte: 13 artifacts, 10,407,936 bytes. Their
  stack maps, exception tables, unwind records, trap tables, function locations
  and Wasm data also match byte for byte (paired by contents, not cache name).
- gc-compaction, gc-noncollecting-calls and oxc-eager-dynamic-boundary:
  6/6 JS regressions pass across default and unoptimized configurations.
- Test262 `language/statements/try`: 386/388 pass without optional optimization
  passes and 386/388 with FERROSCRIPT_AGENT_TEST_OPTIMIZED=1. The saved before
  binary has exactly the same outcome for every variant at both settings.
  Both pre-existing failures are completion-values.js (strict/sloppy).
- Protected-path and whitespace checks pass. No checkpoint gates run.
- Integrator directories: `language/statements/try`,
  `language/eval-code/indirect`.

## Remaining work

The earlier `cba4b860` study already measured plain --lazy on all 17 scores:
ordinary eval/Function bodies stay eager; CodeLoad instruction changes were
<0.02%, all-score lazy/eager geomean .912, other-16 geomean .909. First-call
create/call latency was 54/<1 ms with plain lazy versus 13/45 ms with tiered
1/full; fixed-pair peaks 108,584/108,056 KiB were within noise. Tiered 1/full
still eagerly compiles nested bodies of a called IIFE. Do not change defaults.

That study's zlib completed in 95--110 s, beyond the original 90 s timeout;
no infinite-loop regression was found. Median eager/lazy/QuickJS scores were
1,517/1,561/2,263. Historical tiered-loss attribution remains synchronous
promotion, quick-tier native quality and no OSR for an already-running long
call on Box2D/Gameboy/Mandreel/PdfJS; this patch changes no execution policy.
Historical native-only controls support the code-quality component: eager /
lazy quick / lazy full scores were Crypto 2,332/2,005/2,350 and NavierStokes
5,072/4,070/5,102. Full native bodies recover the losses without interpreting
those bodies; synchronous promotion and absent OSR remain separate costs.

This small instruction win does not close CodeLoad's roughly 55x local gap.
The previous caller-stack profile put register allocation at ~32% and
safepoint analysis/rewrite at ~8% (overlapping native-codegen categories);
Register allocation and the liveness fixed-point algorithm are unchanged. A fresh percentage profile was
not collected. Next: native lazy nested bodies in eval/Function behind a
flag, preserving dynamic environments, reflection, identity and eager fallback.

Raw measurements/helpers: target/zoo-safepoint/{measure,extra,repeat,summary}.py
and their JSON/logs, rss-repeat.{py,json,log}, native-verify.json,
rss-{paired,main}.json, prepare/ and
vsq/. Earlier all-score lazy evidence remains under target/lazy-zoo/.
