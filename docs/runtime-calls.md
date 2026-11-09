# Function-call runtime lane

Session start: 22f652e2, merging test262/trunk into 395a75f5 and preserving both
sides of the runtime-perf.md conflict. Supplied main probes resolve to
3759cba8; main comparisons include inherited work. Raw artifacts:
target/runtime-calls/session5 and target/runtime-loop-work/calls5-*.
No Test262, pushes, stash operations or protected-file edits.

## Commits and cost model

| Commit | Change | Measured saving |
| --- | --- | ---: |
| afb80703 | Initialize closure metadata in struct.new | ~15 instructions/creation |
| ac11d53f | Check ordinary-constructor proxy record once | ~5/ordinary new, ~13/class new |
| 3cff5345 | Outline allocating constructor failures | ~12/construction |
| 116cd417 | Verify mapped formal slot/key before name lookup | 20–65/mapped invocation |

Closure creation formerly wrote builtin/strict/source twice and kept the fresh
object across a realm branch. The layout-guarded initializer preserves the
composed fallback and runtime/unit helper identity. Function identity, lazy
reflection, source descriptors, realm tags and receiver flags are unchanged.
Helper native code 415 -> 320 B; frame 80 -> 48 B. Objects remain 48 B.

Constructor receiver traversal tests proxies inside the bound-target walk and
once after it. Proxies with copied bound flags stop before interpreting their
scope as a bound record. Constructor validation uses a single cast/flag check;
an immutable reference enters the original failure path. Identical error
branches share one copy. Call analysis follows the actual cold body's effects,
so protocol marks remain correct. Guard native code 3,238 -> 148 B; hot frame
112 -> 0 B; cold body 1,548 B. Lazy cache tag: constructor-guard-cold-exit-v1.

Mapped installation checks index + 1, its actual binding key, and local scope.
Duplicates, arguments shadowing, global aliases and other layouts fall back to
variablemap_get. The 40-actual regression covers indexed scopes, captured
formals, deletion, descriptor detachment and collection. No speculative slot
is stored, so no invalidation or retention mechanism is needed.

## Isolated fixed-work measurements

Each binary/configuration prepares its runtime untimed and primes units.
Instructions are perf instructions:u medians, three samples on CPUs 20–29.
Host profiles are compared with themselves. Known driver call counts provide
per-call deltas; sampled matrix helper shares do not provide call counts.

| Driver | Before M instructions | After M | Saving/call |
| --- | ---: | ---: | ---: |
| 200k ordinary closures | 140.517168 | 137.515950 | 15.006 |
| 200k capturing closures | 159.709284 | 156.708005 | 15.006 |
| 200k arrows | 203.288654 | 200.281000 | 15.038 |
| 200k methods | 338.676530 | 335.674182 | 15.012 |
| 100k ordinary constructions, receiver dispatch | 142.373635 | 141.877639 | 4.960 |
| 100k class constructions, receiver dispatch | 165.944405 | 164.643193 | 13.012 |
| 100k ordinary constructions, validation | 141.877639 | 140.687412 | 11.902 |
| 100k class constructions, validation | 164.643193 | 163.449044 | 11.941 |
| 200k mapped calls, 4 actuals | 549.344403 | 536.340865 | 65.018 |
| 200k mapped reads | 621.614267 | 608.612165 | 65.011 |
| 200k mapped writes | 1073.246911 | 1060.241645 | 65.026 |

Five-formal mapped drivers at actual counts 0/1/2/3/4 save approximately
0/20/35/50/65 instructions per invocation; zero-actual control is flat.
Mapped reads/writes improve 2.09%/1.21%. Small controls include fixed startup
variation, so fractional per-call deltas are approximate.

20-workload session matrix: 253.806371 -> 253.781412G (-0.0098%, flat).
Final release/main: 265.810771 -> 250.319562G (-5.83%, includes inherited work).
Runtime Wasm/native text and all 19 matching unit Wasm/native pairs are
byte-identical between runtime-loop and release. Top 50: docs/runtime-perf.md.

Zoo instructions use three medians with zero-work subtraction. Timed scores
use warm alternating pairs under a measurement-core lock on the shared host.

| Zoo | Instructions vs main | Timed score vs main |
| --- | ---: | ---: |
| Richards | -1.20% | -0.73% |
| DeltaBlue | -1.55% | +2.64% |
| Crypto | -3.99% | -2.04% |
| RayTrace | -3.05% | -0.80% |
| NavierStokes | -7.40% | +8.60% |
| Splay | -2.21% | +12.96% |

Timing CPU: 14; SplayLatency +24.70%.
RayTrace uses the 5-pair repeat (-0.80%); its first 3-pair result was -6.36%.
The repeat includes a 1,554 candidate outlier versus its 3,718 median.

## Memory, preparation and QuickJS

Three preparation samples; instructions are medians. RSS is the median of
process peaks, faults are rusage medians. Page unit caches are empty with ready
runtimes; private page peaks are sampled at 1 ms. No memory win is claimed.

| Workload | Main/final G instructions | Main/final peak MiB | Main/final faults |
| --- | ---: | ---: | ---: |
| CLI print | 0.026075/0.026186 | 20.33/16.10 | 1,105/1,126 |
| Bowser print prepare | 0.060816/0.060853 | 27.55/31.33 | 1,589/1,532 |
| Base prepare | 0.933169/0.933446 | 57.42/61.03 | 9,974/9,913 |
| TypeScript prepare | 1.351086/1.351288 | 79.03/79.78 | 17,176/16,984 |
| Cold page | 1.153600/1.153251 | 64.92/65.39 | 11,319/11,321 |

Page private peaks: 62.82/63.13 MiB. Cold-page instructions -0.03%; preparation
within 0.03% of main. Startup instructions +0.43% vs frozen main (includes
inherited work); same-profile isolated startup is flat. Raw RSS moves in both
directions: base preparation +3.61 MiB, CLI print -4.23 MiB. Attribution of
resident-memory variation remains open; no change in live object size proves
nothing about total RSS by itself.

QuickJS compile-only/page-run instruction comparisons, three medians with
ready Ferro runtimes (CPUs 20–23, no wall-time claims):

| Workload | Ferro G | QuickJS G | Ferro change |
| --- | ---: | ---: | ---: |
| Print prepare | 0.060853 | 0.001595 | +3715.04% |
| Base prepare | 0.933446 | 1.617341 | -42.29% |
| TypeScript prepare | 1.351288 | 2.292253 | -41.05% |
| Page | 1.153251 | 1.658289 | -30.46% |

Locked shared-host head-to-head (F/Q; 3 runs, RSS least):
prepare print(0): 15/3 ms; 28.6/3.5 MiB; 1,623/258 faults.
prepare dom-shim.js: 16/3 ms; 29.2/3.5 MiB; 1,691/295 faults.
prepare base.js: 160/179 ms; 58.4/35.0 MiB; 10,010/8,632 faults.
prepare typescript.js: 269/259 ms; 80.0/66.2 MiB; 17,222/16,667 faults.
page (prepare + run): 175/232 ms; 64.4/35.1 MiB; 11,370/8,680 faults.

## Fixed costs, validation and next work

Net session cost: runtime native text +8,192 B (0.095%), portable Wasm +194 B;
final native text 8,605,696 B, serialized image 12,293,112 B. Short-guard inlining
expands some callers. One fixed immutable function reference/runtime instance
is added. No per-call allocation, argument copy, object field, growing cache or
lasting JS root is added. Snapshot independence and mapped storage sizes stay
unchanged; incoming vectors, escaping snapshots and numeric boxes remain.

Final library suite: 470 passed, 22 intentionally ignored. Focused JS checks:
32 default/unoptimized variants. Encode-checked threshold 2: 26 cases, 321
interpreter entries, 128 compilations, zero failures. Independent inf: 26 cases,
zero regressions. Production release CLI: 8 encode-checked 2/inf cases pass.
agents.py check passes. No Test262 was run.

Next experiment: cached_new_setup still performs constructor validation and
receiver-deferral calls before consulting NewSite's ordinary-constructor hit.
Reusing validated eligibility could remove those two calls; benefit is
unmeasured and proxy/derived/revocation misses must retain the general path.
Numeric call-argument boxing and split-call spills remain; fs_box_number is
3.74% of sampled guest instructions across all uses. The all-axes QuickJS goal
remains open, especially startup, peak RSS and faults.
