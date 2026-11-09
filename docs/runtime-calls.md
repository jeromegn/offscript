# Function-call runtime lane

Session 7 starts at 3f4ba738: requested trunk merge resolved, both reports kept.
Frozen main CLI/probe SHA prefixes: 3b5e5455b04111f5 / a11343bd9b4fa00e.
Own release: b2b9f3175728a4bc. Artifacts: target/runtime-calls/session7 and
 target/runtime-loop-work/calls7-*. No Test262 runs.

| Commit | Change | Measured instructions saved |
| --- | --- | ---: |
| 06f63b79 | Constructor handoff before reading the bound record | 33.9–34.1/new |
| ff16ebbc + ed55f211 | Selected bound wrappers own only their call-depth level | 61–68/call in sloppy drivers; 2–122 across strictness |

## Cost and semantics

The constructor entry reads its closure record once. Selected bound wrappers
skip execution-context setup, keep one budget level across forwarding and let
each target install its context, receiver, strictness and realm. Both scalar and
generic entries are counted, including vector fallback. The marker starts as a
no-op and is enabled only when scalar lowering installs these entries; disabled
configurations retain the original protocol. Caller landing pads restore levels
on exceptions; a reserved budget local prevents automatic double counting.
Wide prefixes and zero-prefix arguments observers keep their original entry.
Argument snapshots/order, aliasing, new.target and construction fallbacks remain.
No object field, buffer, copy, growing cache or persistent JS root is added.

Fixed work: ready runtime and primed units, instructions:u medians of three,
CPUs 20–29 without a lock. Drivers make 200,000 calls or 100,000 constructions.
An initial “before” binary contained the trial; the identity check caught it.
Only calls7-true-before / calls7-bound-true-before are the unchanged baseline.
The misleading initial label is retained only as a candidate receipt.

| Bound-call driver | Before M | Final M | Saved/outer call |
| --- | ---: | ---: | ---: |
| bound0 | 177.397 | 165.001 | 61.98 |
| bound1 | 179.203 | 166.814 | 61.94 |
| bound4 | 176.813 | 164.619 | 60.97 |
| arguments | 337.406 | 325.002 | 62.02 |
| generic | 348.890 | 335.344 | 67.73 |
| nested | 234.829 | 210.018 | 124.05 |
| wide-prefix | 298.757 | 298.758 | -0.00 |
| method | 160.796 | 160.800 | -0.02 |

Constructor forwarding saves another ~59 instructions after the first change.
Strictness combinations save 62/62/2/122 instructions for sloppy→sloppy,
sloppy→strict, strict→sloppy and strict→strict. The remaining switch costs ~60.
Bind creation itself adds 4.05 instructions (+0.060%); bind-and-call-once saves
57.98 instructions (-0.80%). This is fixed setup work, not another allocation.

## Matrix, code and correctness

Isolated 20-workload matrix: 249.621037 → 249.627459G (+0.0026%, flat).
Release vs supplied main: 246.032092 → 246.107799G (+0.0308%, includes inherited work).
Runtime Wasm/native text and all 19 matching unit Wasm/native pairs are
byte-identical between runtime-loop and release. Native runtime text stays
8,605,696 B; portable Wasm +199 B, serialized image +456 B.
One private marker helper is added; its retained metadata is fixed per runtime.
Fresh sampled top 50 and entry counts are in docs/runtime-perf.md. Counts cover
19/20 workloads: the counter host rejects SharedArrayBuffer in spectral-norm
(confirmed by a tiny diagnostic); normal CLI passes it. All counts are lower
bounds; generated dynamic-unit helpers can also be uninstrumented. Self samples
divided by logical entries are estimates affected by inlining, not exact costs.

474 library tests pass, 22 ignored. Twelve focused default/unoptimized JS
variants pass; the added relative-capacity regression also passes in both.
Eight encode-checked threshold-2 cases and eight independent inf cases pass.
Production release CLI passes 22 encode-checked 2/inf cases. agents.py check
and whitespace checks pass. An initial underscore filter selected zero cases;
the corrected hyphen filter ran the intended cases.

## Zoo

Three-sample setup-subtracted instruction kernels vs frozen main. Timed scores
are original-harness medians of three alternating pairs, after untimed priming;
CPU 15 measurement lock held, shared host. Timing remains noisy.

| Zoo | Instructions | Timed score |
| --- | ---: | ---: |
| Richards | -0.000% | +111.38% |
| DeltaBlue | -0.076% | +2.17% |
| Crypto | +0.000% | -0.19% |
| RayTrace | -0.409% | -0.08% |
| NavierStokes | +0.001% | +4.81% |
| Splay | +0.017% | -1.53% |

SplayLatency timed score: +4.24%.

Richards/Crypto use five three-build rounds on CPU 15. Initial scores were
-22.7%/-20.4%; repeats are +111.38%/-0.19%. Session-start/final scores are
1,315/1,634 and 2,630/3,088. Unchanged binaries vary severalfold across passes;
the early drops did not reproduce. No timed win is claimed. Instructions
remain the primary speed evidence.

## Preparation and memory

Runtime compilation is untimed. Three samples except seven cold-page samples
and nine isolated startup samples. Before/final pairs below use supplied main
except startup, which uses a separate release build of the unchanged merged
source. RSS is median MiB; faults are whole-process rusage medians.

| Workload | G instructions | Peak MiB | Faults |
| --- | ---: | ---: | ---: |
| Startup (isolated) | 0.026244/0.026248 | 18.48/17.52 | 1,127/1,106 |
| Bowser print | 0.060879/0.060953 | 29.71/30.48 | 1,533/1,535 |
| Base prepare | 0.933338/0.933167 | 59.25/59.38 | 9,925/9,924 |
| TypeScript prepare | 1.351225/1.347807 | 80.88/81.18 | 17,136/17,144 |
| Cold page | 1.146262/1.144858 | 64.74/67.38 | 11,358/11,153 |

No RSS win is claimed. The initial startup +8 MiB vs main reversed on repeat:
main 16.7→22.9 MiB across runs; isolated before/final 18.5/17.5 MiB.
Anonymous memory is 3,392/3,396 KiB; file-backed residency varies, including
4 MiB FilePmdMapped in the repeated main sample. Isolated startup instructions
add 3,588 (+0.014%). Page private peaks: 62.53/65.39 MiB. RSS deltas near 3 MiB
are below the shared host’s useful resolution; there is no live-data reduction.

Fresh QuickJS instructions (F/Q G): base .9332/1.6173, TS 1.3478/2.2922,
cold page 1.1449/1.6583. Locked CPU 15, seven runs, shared host: F/Q wall
base 350/403 ms, TS 386/569 ms, page 349/390 ms. Least RSS: 58.3/35.0,
80.2/66.2, 67.9/35.0 MiB. Faults: 9,964/8,631; 17,191/16,666; 11,197/8,679.
Bowser print: 32/9 ms, 30.2/3.5 MiB, 1,577/259 faults. These timings describe
this busy-host run. Startup, RSS and faults still trail QuickJS.

Next: the remaining ~60-instruction strictness switch, numeric argument boxes
and padded scalar ABI spills. Metadata sharing still needs an aliasing proof:
derived super() mutates current_constructor. Broader memory work belongs to
the allocation/retained-memory lanes; captured startup RSS is ~18.5 MiB with
only ~3.4 MiB anonymous, supporting investigation of fixed file/image residency.
