# Function-call runtime lane

## Scope and measurement

Starting branch d1a48315; pinned main/probes 9ac4339f. Main comparisons include
inherited work. Before/after within this branch isolates this lane.
`runtime-loop.sh` builds through agent-cargo with the shared build limits. The
20 fixed-work workloads run concurrently on CPUs 20–29: 15 Zoo drivers (17
scores), PLB binarytrees/nbody/spectral-norm, page and print(0). Every binary/config
has its runtime prepared untimed; warm measurements also prime script units.
Exact instructions: perf stat. Helper self instructions: 997-Hz instruction-event
sampling with perf-map symbols. Sampling does not supply calls/instructions per
call. Microbenchmarks supply known call counts and exact instruction deltas.
Runtime-loop and final release emit identical runtime Wasm, native text hash and
serialized-image sizes. Host load is shared; no iteration wall-time claim.

Generate fixed-work drivers with:
`python3 bench/workloads/runtime-calls/driver.py --out target/runtime-calls/drivers`.
Scalar/escaping/numeric drivers make 200,000 calls; construction/method drivers
make 100,000. Array-selected callees avoid named-call specialization. Merely
reading a fifth formal does not force allocation: wide_calls specializes it.
Numeric-return drivers deliberately use named parameter-returning functions,
which reach the ordinary split-result helper rather than private numeric entries.

Raw data, snapshots, caches and profiles are inside this worktree's target/:
`runtime-loop-work/{calls-before,calls-fixed2,calls-returns,calls-arity,calls-empty}`.
Final release: calls-release-empty. Family probes/results: target/runtime-calls/.
Baseline complete top 50: calls-before/report.md; final: calls-empty/report.md.
Baseline family self instructions, millions: scalar_split 5,019; scalar0 1,039;
scalar1 625; scalar 589; scalar3 518; scalar2 305; scalar_function_call 317;
scalar_fallback 222; new_instance 204; new_scope 37.

## Delivered changes

| Commit | Change | Isolated measurement |
| --- | --- | --- |
| 978bdeb7 | Initialize fallback JSArgs with array.new_fixed | 45/60/75/90 instructions saved per escaping call with 1/2/3/4 arguments |
| fbce0403 | Split ordinary numeric results without private-tag test | 17 instructions/call saved; numeric driver -3.55% |
| bf3783aa | Small-arity split-return entry points | Another 16/19/15/11 instructions saved for arities 0/1/2/3 |
| 1cd6e78c | Unmapped arguments retain a realm intrinsic | Releases otherwise retained callee closures and captured data |
| 2c9b0b09 | Share empty arguments snapshots | 82 instructions and one GC array allocation saved per empty object |

Fallback arrays remain independent, with the general path for wider counts.
Zero retains the existing empty call-buffer helper. Argument evaluation, aliasing,
exceptions, property ordering and reflection retain their ordinary paths.
Ordinary numeric ABI adapters materialize private numeric tags before returning;
guarded direct numeric callers retain their tagged splitter. Disassembly of the
full split helper shrinks 757 -> 706 bytes; its 144-byte frame/root spills remain.
Small-arity entries require matching signatures and constant null padding;
unknown counts/metadata keep the full entry. They add one native text page.
Unmapped arguments store the realm's existing %ThrowTypeError% Function instead
of current_function. Lazy reflection still switches to that Function's realm;
mapped arguments keep their observable callee. Object layout is unchanged.
Empty snapshots share the existing fixed-length empty array. Each observable
arguments object/map remains independent, including index additions/descriptors.
Nonempty snapshots pay ~3 extra instructions for the empty check; they still
copy because native callers may reuse buffers and parameter initialization must
remain independent. No new pool, queue, cache, wrapper or unbounded root is added.

## Effects within the branch

| Stage | All 20, G process instructions |
| --- | ---: |
| Starting build | 277.06819 |
| Fixed argument initialization | 277.01891 |
| Ordinary numeric result split | 276.79417 |
| Small-arity split entries | 276.46107 |
| Realm anchor | 276.46581 |
| Empty snapshots | 276.48942 |

Overall -0.21%. Changes under ~0.01% in this aggregate are not a speed claim.
Mandreel 61.61878 -> 61.11087G (-0.82%); DeltaBlue 1.47848 -> 1.46661G (-0.80%);
PDF.js 3.95548 -> 3.92357G (-0.81%); Raytrace 1.53013 -> 1.51287G (-1.13%).
Warm tiered page 0.44352 -> 0.43924G (-0.97%); startup 0.026944 -> 0.026917G.
Native text 8,589,312 -> 8,593,408 B (+0.048%); portable Wasm +404 B;
serialized native image +9,200 B. Lower allocation traffic is not an RSS claim.

The retained-closures probe keeps 256 strict arguments objects whose callees
captured 64-KiB buffers. Measured around 1cd6e78c, CPU 20, runtime/units ready:

| Metric | Before | After |
| --- | ---: | ---: |
| Live guest heap after full GC | 17,205,064 B | 354,024 B |
| Least peak RSS, five runs | 49.98 MiB | 30.36 MiB |
| Median process faults, five runs | 6,590 | 1,639 |
| Median instructions, three runs | 44.934M | 37.085M |

Live heap drops 98%; RSS drops 39%. This is a retention workload, not a general
page-memory claim. The exact source is emitted by driver.py. Census uses the
existing exact ignored gc_census_probe under standard unit slots.

## Final release versus pinned main

Runtime ready; Bowser preparation uses the release tier0_prepare example.
Instruction medians: three runs. RSS: least of five; faults: rusage medians.

| Workload | Instructions G main / final | Peak RSS MiB main / final | Faults main / final |
| --- | ---: | ---: | ---: |
| print(0), preparation probe | .07834 / .06159 | 30.8 / 29.5 | 2,223 / 1,579 |
| base preparation | .93173 / .93238 | 75.9 / 58.6 | 19,197 / 9,989 |
| TypeScript preparation | 1.38575 / 1.34695 | 99.8 / 79.8 | 26,503 / 17,209 |
| Cold tiered page | 1.15937 / 1.14764 | 64.7 / 65.2 | 17,044 / 11,310 |

These improvements include inherited work. Small RSS differences are noise.
Private-page RSS sampled at 1 ms: median peaks 63.3 / 61.3 MiB; private-dirty
peaks 50.1 / 42.1 MiB. Earlier private totals varied with concurrent page sharing;
no private-page improvement is attributed to this lane. Raw component samples:
target/runtime-calls/page-private-components.json.

Original timed Zoo, CPU 15 measurement lock held, three paired warm medians:
Richards +6.47%, DeltaBlue -4.81%, Crypto -5.91%, Raytrace -1.20%, Navier-Stokes
+1.08%, Splay +12.92%, SplayLatency +2.96%. Scores are noisy on this shared host:
Crypto's five-run repeat is +7.34%; Raytrace earlier repeated -4.03% -> +4.32%.
Use instruction counts as the primary speed evidence. Score JSON/stdout are in
target/runtime-calls/scores-final5 and scores-crypto-repeat.

Direct QuickJS-NG comparison, CPU 14 lock, runtime ready, three medians:

| Workload | Wall ms F / Q | RSS MiB F / Q | Faults F / Q |
| --- | ---: | ---: | ---: |
| base preparation | 115 / 146 | 55.5 / 34.9 | 10,041 / 8,630 |
| TypeScript preparation | 171 / 212 | 78.4 / 66.2 | 17,249 / 16,665 |
| Cold page | 134 / 157 | 64.4 / 35.1 | 11,397 / 8,677 |

Large-workload time wins include inherited changes. Startup and overall RSS still
trail QuickJS; this lane does not meet the overnight goal on every axis.
Full five-workload data: target/runtime-calls/vsq-final5/vs-quickjs.json.

## Correctness and remaining costs

Final code: 466 Rust library tests pass; 22 intentionally ignored. Twelve focused
JS cases pass with default/unoptimized options, including independent empty
arguments mutation. Encode-checked tier-0: threshold 2, 12 cases, 165 interpreter
entries/66 promotions; threshold inf, 14 cases, 1,351 entries; no failures.
All four Rust realm tests pass, including foreign-realm arguments reflection.
The initial misplaced libtest filter ran unrelated ignored developer probes;
those results are excluded. Correct invocation: `test --lib -- FILTER ...`.
No Test262 suite was run. agents.py check passes; protected paths are unchanged.
Rejected receiver short-circuit: +1–4 instructions/call and +1.3% page; reverted.
Remaining: nonempty observable arguments snapshots/objects, argument Number
boxing, and the full dispatcher's frame/spills. Method lookup belongs to props.
The typed/direct ABI could avoid more crossings, but needs separate profiling;
these changes do not establish a general page RSS reduction.
