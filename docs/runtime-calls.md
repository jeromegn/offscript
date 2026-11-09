# Function-call runtime lane

Baseline cd6234cc resolves the reported trunk conflict, preserving both reports.
Frozen main CLI SHA256 prefix: 7093ff1356d68339; main comparisons include inherited work.
Artifacts: target/runtime-calls/session6 and target/runtime-loop-work/calls6-*.

| Commit | Change | Isolated instructions saved |
| --- | --- | ---: |
| 7b48e65e | Reuse NewSite's validated constructor eligibility | 11/16/46 per ordinary/class/bound new |
| 0808b5b2 | Scalar slots for small bound constructions | 159–470 per eligible new |

## Cost and semantics

NewSite already retains one validated, non-deferred constructor and metadata.
Identity reuses eligibility; proxies, bound proxies, derived classes and changed
constructors retain validation. Mutable prototypes still resolve after arguments.
The general DSL fallback is checked; the runtime guard uses a non-null eq cast
and tail exit. Constructor flags are immutable for cached ordinary functions.

Ordinary bound calls keep their original body. Constructor metadata selects an
immutable private function reference, keeping allocation out of that body's hot
path. Marked targets with at most four combined arguments forward scalar slots,
preserve the receiver and substitute new.target at each bind layer. Other targets
retain vectors. Metadata allocation remains per bind layer; current_constructor
is mutable during derived super(), so unrestricted sharing would be unsafe.
Both changes revise the lazy cache identity. No object layout or argument ABI changes.

## Fixed-work measurements

Perf instructions:u, medians of 3, CPUs 20–29, no lock. Each binary/configuration
prepares its runtime untimed and primes units before measurement.

| Driver | Calls | Before M | After M | Saved/call |
| --- | ---: | ---: | ---: | ---: |
| ordinary | 200,000 | 241.289355 | 239.122113 | 10.84 |
| class | 200,000 | 268.726741 | 265.557287 | 15.85 |
| bound | 200,000 | 476.921717 | 467.752309 | 45.85 |
| derived | 200,000 | 603.023922 | 606.452068 | -17.14 |
| proxy | 200,000 | 1191.446505 | 1194.072802 | -13.13 |
| plain0-0 | 100,000 | 248.285331 | 232.401702 | 158.84 |
| plain0-1 | 100,000 | 255.088974 | 235.299559 | 197.89 |
| plain1-1 | 100,000 | 274.368547 | 236.154053 | 382.14 |
| plain1-3 | 100,000 | 285.456637 | 240.759098 | 446.98 |
| plain2-2 | 100,000 | 281.761797 | 234.764009 | 469.98 |
| plain4-0 | 100,000 | 268.809916 | 231.258749 | 375.51 |
| arguments1-1 | 100,000 | 399.405342 | 409.008265 | -96.03 |
| plain4-1 | 100,000 | 280.063473 | 289.172738 | -91.09 |

Ordinary bound zero/one-prefix controls: -0.084%/+0.002% (flat).
Constructor misses add 91–96 instructions, up to 3.25%; generic-entry controls
are flat. The allocating combined entry was discarded: ordinary calls +50
instructions. Earlier raw-WAT comments were flattened onto code; removed before
committing, with the focused regressions rerun. No Test262 cases ran.

Isolated 20-workload loop: 252.135309 -> 252.240283G (+0.0416%, flat).
Release/frozen-main matrix: 265.810771 -> 248.731533G (-6.43%, includes inherited work).
Runtime Wasm/native text and all 19 matching unit Wasm/native pairs are byte-identical
between runtime-loop and release (6 additional release cache units are unmatched).
Latest sampled top 50: docs/runtime-perf.md. Call counts were not instrumented this
session; fixed-driver entry counts above are known, sampled shares are estimates.

Zoo: 3 instruction medians with zero-work subtraction; Splay repeated 7 times.
Timed scores: warm alternating pairs, measurement-core lock, shared host; 3 pairs
on CPU 14 except 5 RayTrace pairs on CPU 15 and final 5 Crypto pairs on CPU 14.

| Zoo | Instructions vs main | Timed score vs main |
| --- | ---: | ---: |
| Richards | -1.42% | +2.97% |
| DeltaBlue | -1.57% | -0.45% |
| Crypto | -4.07% | +5.94% |
| RayTrace | -3.29% | -0.39% |
| NavierStokes | -7.41% | +25.48% |
| Splay | +7.61% | +7.63% |

SplayLatency score +11.37%. Splay's +7.61% instruction gap predates this lane:
session-start/final release, 7 samples: 2.001762156/2.001623607G (-0.0069%).
The runtime baseline also matches the loop baseline byte-for-byte. Frozen main
has more favorable host-GC code/cost; this lane does not modify Wasmtime.
Crypto initially scored -38.7%, then -36.6% during builds; after builds +5.94%.
The session-start/final pair is -2.17%. Timing is noisy; instructions are primary.

## Preparation and memory

Three samples; instructions and peak RSS are medians, faults are whole-process
rusage medians. Cold page has empty unit caches and a ready runtime; private peaks
are sampled at 1 ms. Startup isolated before/after release (7 samples) adds
21,059 instructions (+0.080%); the +0.58% frozen-main difference includes inherited work.

| Workload | Main/final G instructions | Main/final peak MiB | Main/final faults |
| --- | ---: | ---: | ---: |
| CLI print | 0.026078/0.026228 | 20.78/20.54 | 1,101/1,104 |
| Bowser print | 0.060818/0.060957 | 29.72/30.37 | 1,527/1,537 |
| Base prepare | 0.933094/0.932628 | 58.84/59.94 | 9,936/9,931 |
| TypeScript prepare | 1.351048/1.347026 | 80.79/81.26 | 17,149/17,136 |
| Cold page | 1.148922/1.144338 | 65.19/65.19 | 11,330/11,329 |

Cold-page instructions -0.40%; private peaks 62.96/63.20 MiB. No RSS/fault win.
RSS changes are below the host's roughly 3 MiB uncertainty. Runtime native text
+24,576 B (0.286%), portable Wasm +2,052 B, serialized image +25,128 B.
Final native text/image: 8,622,080/12,305,952 B. One immutable Wasm function
reference/runtime is added. No growing cache, extra object field or persistent JS
root. Plain scalar targets avoid incoming/prefix-copy vectors; zero-length vectors
were already shared. Real arguments snapshots and their independent storage remain.

Fresh QJS instruction medians (Ferro/QJS G):

- prepare-print: 0.060957/0.001595 (+3720.85%).
- prepare-base: 0.932628/1.617340 (-42.34%).
- prepare-typescript: 1.347026/2.292240 (-41.24%).
- page: 1.144338/1.658145 (-30.99%).

Locked shared-host F/Q, 3 runs: base prepare 131/209 ms, TS 212/244 ms,
page 164/215 ms; least RSS 58.8/35.0, 80.3/66.1, 65.1/35.0 MiB;
faults 9,996/8,629, 17,061/16,665, 11,406/8,680. Print prepare 18/3 ms,
29.3/3.4 MiB, 1,604/259 faults. This run favors Ferro's time, not memory/faults.

## Validation and next work

474 library tests pass, 22 ignored; 14 default/unoptimized JS variants pass.
Encode-checked threshold 2 and independently linked inf: 14 cases each, no failures.
Production CLI: 14 encode-checked 2/inf cases pass. agents.py check and whitespace
checks pass. A misplaced filter initially selected unrelated ignored probes;
stopped and rerun with the filter after `--`. No Test262 cases ran.

Next: remove the duplicate bound-record lookup on constructor misses; investigate
metadata sharing only with a proof that derived/proxy paths cannot mutate it.
Numeric argument boxes, split-call spills and receiver selection remain. The
all-axes QuickJS goal remains open: startup, RSS and faults are still behind.
