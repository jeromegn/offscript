# Eval-only tier 0: release validation

This validates the existing opt-in implementation at `1fa5910c`; no execution
default changes. Use `ferroscript run --eval-tier0 file.js` or
`FERROSCRIPT_EVAL_TIER0=1`. Supported eval and Function-constructor bodies begin
in tier 0 and promote through bounded background workers. Ordinary scripts
keep their existing compilation policy. See [the contract](eval-tier0-policy.md).

## Method

Own release binary: SHA-256
`5a2c2a3349ee3ed71004ffe38fe67f4367cb7b38461265da6bde5dc4f80d9a43`.
The wrapper's `build --release` conflicts with its hard-coded test262 profile;
the build uses its existing `rustc --release --locked --offline --bin
ferroscript` passthrough under build.0, a 4 GiB scope and four jobs. No build
script, profile, target-directory or compiler-wrapper setting changes.

Every binary/configuration primes its runtime untimed. Cold drops unit caches
but retains that ready runtime; warm adds cached units. Compiler/worker budget
is one. Instruction/fault/memory series use CPU 24 without a lock: their wall
times are not speed evidence. CodeLoad scores and first-call latency use CPU 15
under both host measure locks. The host is shared. Three interleaved samples;
medians for counts/scores, least whole-process peak RSS. QuickJS is Zoo's exact
published QuickJS-NG binary. Frozen main means probe `8b7618cf`, not the current
main symlink. Raw evidence is in `target/eval-tier0-current/`.

## CodeLoad

| Metric | Eager cold / warm | Flag cold / warm | QuickJS cold / warm |
| --- | ---: | ---: | ---: |
| Zoo score | 279 / 334 | 2964 / 3632 | 14455 / 18298 |
| Whole score-process peak MiB | 131.83 / 125.88 | 91.25 / 92.95 | 56.50 / 75.56 |
| Whole score-process minor faults | 85340 / 80249 | 15006 / 16379 | 15090 / 21375 |
| Fixed Closure+jQuery net G instructions | 5.2555 / 5.2949 | 0.2388 / 0.2775 | 0.1072 / 0.1072 |
| Fixed one-pair process peak MiB | 94.26 / 102.52 | 60.48 / 57.73 | 4.71 / 4.75 |
| Fixed one-pair process minor faults | 18444 / 18498 | 6828 / 6045 | 637 / 638 |

Score improves **10.62x cold / 10.87x warm**. Fixed-work instructions fall
**95.46% / 94.76%**, but remain **2.23x / 2.59x QuickJS**. Frozen main's net
counts are **5.1976 / 5.2359G**. Fixed counts subtract setup-only work from one
Closure+jQuery load. Octane adapts its iteration count, so score-process memory
and fixed-pair memory describe different workloads and must not be pooled.

Three paired first-call samples, locked CPU 15; milliseconds from `Date.now`:

| Operation | Eager cold / warm | Flag cold / warm | QuickJS cold / warm |
| --- | ---: | ---: | ---: |
| Unused 350-operation eval function creation | 32 / 88 | 3 / 15 | 0 / 1 |
| Its first call | 0 / 0 | 0 / 0 | 0 / 0 |
| Function constructor creation | 27 / 50 | 1 / 0 | 0 / 0 |
| Its first call | 0 / 0 | 0 / 0 | 0 / 0 |
| First Closure load | 34 / 67 | 8 / 27 | 1 / 1 |
| First jQuery load | 460 / 979 | 23 / 37 | 9 / 19 |

Zero means below clock resolution. These demonstrate avoiding up-front native
compilation, rather than moving a comparable compile pause into the first call.
Absolute latency varies substantially across the cold/warm series on this
shared host; use the paired comparisons and fixed instruction counts.

## Page, startup and JSON/template eval

The page is dom-shim + base.js + the page workload check, using `--tiered` in
both configurations, as requested by the page policy benchmark. Startup is
`print(0)`. JSON/template work evaluates 60 unique 80-field object literals and
60 template literals; both modes and QuickJS produce checksum 8280.

| Workload/metric | Eager cold / warm | Flag cold / warm | QuickJS cold / warm |
| --- | ---: | ---: | ---: |
| Page G instructions | 1.153861 / 0.343416 | 1.153885 / 0.338619 | 1.788619 / 1.788641 |
| Page minor faults | 11372 / 9634 | 11366 / 9636 | 7887 / 7887 |
| Page peak MiB | 64.49 / 70.98 | 64.63 / 70.98 | 31.35 / 31.54 |
| Startup M instructions | 101.374 / 26.335 | 101.425 / 26.349 | 2.091 / 2.091 |
| Startup minor faults | 2920 / 1182 | 2911 / 1197 | 228 / 228 |
| Startup peak MiB | 41.09 / 16.78 | 40.93 / 16.92 | 3.25 / 3.20 |
| JSON/template G instructions | 5.021471 / 4.921851 | 0.247228 / 0.113416 | 0.066730 / 0.066732 |
| JSON/template minor faults | 5274 / 5195 | 3605 / 1826 | 246 / 246 |
| JSON/template peak MiB | 50.62 / 48.91 | 45.61 / 23.31 | 3.23 / 3.19 |

Page instructions change **+0.002% cold / -1.40% warm**; asynchronous promotion
can change the interpreted/native work split. Startup adds about **0.05%**
instructions and establishes no memory change. JSON/template instructions fall
**95.08% / 97.70%**. RSS differences below 3 MiB are not treated as wins.
The frozen-main page is **1.147863 / 0.242990G**; the current page's larger warm
cost is present with the eval flag off too, and cannot be attributed to this
policy switch.

The currently pointed-to main probe was also frozen as **`3759cba8`** and
measured separately, with its runtime primed untimed. Its fixed pair net is
**5.2572 / 5.2968G**, page **1.153936 / 0.343599G**, startup **101.285 / 26.339M**,
and JSON/template **5.019553 / 4.918036G**. These native baselines are within
0.08% of this build. In particular, the warm-page difference above is versus
the older main snapshot, not current main. Raw comparison: `main-3759/`.

Separate, untimed `/proc` smaps snapshots count private clean plus private dirty
pages. At the drained page turn, median private memory is **63.012 -> 62.520 MiB
cold**, **70.172 -> 70.234 MiB warm**. At top-level return, before worker draining,
it is **54.102 -> 52.688**, **61.266 -> 61.031 MiB**. Three repetitions, CPU 26;
these do not establish a policy-related private-memory change.

## Remaining costs and recommendation

The [all-score and one-pass study](zoo-eval-tier0-results.md) records the
counterexamples as well as wins. One-pass Gameboy adds 2.216% instructions,
including in shared-cache controls; zlib adds 14.082% with asynchronous
publication variability. Thus all-other-score flatness is not established.

Follow-up configuration fix `4309981f` adds
`FERROSCRIPT_EVAL_TIER_THRESHOLD=2|32|inf|0`. It reads the threshold once per
Store, uses the existing field, and leaves ordinary-script selection alone.
`FERROSCRIPT_TIER_THRESHOLD` retains its existing global forcing behavior.
Exploratory files under `thresholds/` used that global setting and are **not
eval-only tuning measurements**; do not pool them with the primary study.
The isolated control's seven CLI fixtures pass at 2 and inf, plus zero and
invalid-value checks. It changes no unit format, generated runtime or defaults.

Its own rebuilt release is SHA-256
`8515c95aef802ee8b9f5c6f1c72557229514b2724a961d12de8d8d2cfce0e99b`.
CLI size is **81,248,568 bytes**, versus **81,259,128** for the primary study
binary (10,560 bytes smaller; no code-size increase). Seven release CLI
fixtures also pass at each independent threshold 2 and inf, with global
script tiering unset. The primary score table remains the frozen 1fa5910c
cohort; it is not pooled with this follow-up.

Warm-cache eval-only threshold diagnostics, one instruction sample after an
untimed prime per binary/configuration, CPU 22. Dagger zlib cells instead use
three paired repetitions. CodeLoad subtracts setup-only; Gameboy/zlib include
the complete fixed one-pass process. Other cells remain exploratory:

| Eval threshold / promotion | Gameboy G instructions | CodeLoad pair net G | zlib G instructions |
| --- | ---: | ---: | ---: |
| 2 / background | 9.659656 | 0.911122 | 154.908041 |
| 32 / background | 9.659644 | 0.419885 | 159.239952 |
| 128 / background | 9.659647 | 0.417266 | not measured |
| 1000 / background | 9.659653 | 0.278225 | 165.334438† |
| inf / interpreter only | 9.953466 | 0.278194 | not measured |
| 1000 / synchronous | 9.648028 | 0.278217 | 131.138814† |

Lower heat alone does not remove Gameboy's cost and adds substantial CodeLoad
compilation work. Source policy records loop heat but waits for another entry;
active frames cannot benefit without OSR. In the repeated zlib control, eager
is **137.594245G**, background **165.334438G** and synchronous **131.138814G**:
synchronous is **4.69% below eager / 20.68% below background**. Background
samples range **156.979–169.537G**; publication timing changes the amount of
interpreted work. The primary older three-run sample had a lower 156.959G
median, so do not treat a single asynchronous instruction count as constant.
The synchronous path also reuses compiler-thread state. These controls do not
attribute the whole gap to publication, justify replacing the background
policy, or measure its impact on interactive latency. Existing
`FERROSCRIPT_TIER_ASYNC=0` selects that diagnostic; defaults remain unchanged.
Raw isolated controls: `eval-thresholds/`; direct scope/constructor receipts:
`release-semantics-{2,inf}.log`; repeated zlib: `repeat-zlib.json`.

The six Zoo gate-style drivers subtract setup-only from fixed iterations and
run warm whole-module artifacts, with runtime/code primed untimed. Two paired
instruction repetitions, CPU 27. These are integrated-build effects versus
current main probe **3759cba8**, not savings attributable solely to the eval flag:

| Driver | Main 3759cba8 G instructions | Current eager G | Current flag G |
| --- | ---: | ---: | ---: |
| RayTrace | 1.432469 | 1.421891 | 1.421884 |
| Richards | 0.994322 | 0.980620 | 0.980624 |
| NavierStokes | 2.201645 | 2.051489 | 2.051466 |
| DeltaBlue | 1.241679 | 1.231284 | 1.231252 |
| Splay | 1.751795 | 1.742430 | 1.742426 |
| Crypto | 1.198659 | 1.133085 | 1.133138 |

All twelve current off/on Wasm artifacts are byte-identical.

An additional independently compiled **linked-script** off/on series enables
the policy in actual dynamic Stores: largest measured instruction increase
**0.00056%**; six-driver changes range **-0.02264% to +0.00056%**. Thus the flag
does not establish a native-only execution regression in these fixed workloads.

Current-build correctness checks pass:

- Focused Rust policy test: native ordinary scripts, caller scope, strict and
  mapped arguments, constructor kinds/source reflection, actual background
  publication at threshold 2 and no native requests at inf.
- Rust dynamic-unit retention check: shared namespaces, dead-unit reclamation,
  surviving closures and nonreused lazy IDs at thresholds 2 and inf.
- Whole-module JS selection: **8/8**, default and unoptimized.
- Encode-checked threshold-2 corpus: **14 cases**, **88 interpreter entries**,
  **21 compilations**, zero failures.
- Linked interpreter-only corpus: **14 cases**, **2459 interpreter entries**,
  **zero compilations/failures**.
- Seven CLI semantic cases at threshold 2 and inf: **14/14**. No Test262 run.

The policy adds no source cache or payload copy. Current test layouts are
State **768 B**, releasable-unit record **128 B**, namespace **80 B**, expression
cache header **96 B**, Program **200 B**. Its four-byte optional
threshold belongs to the Store and survives independent script links. Existing
dynamic-unit liveness releases completed bookkeeping, source descriptors and
namespaces; escaped closures retain their source/scope as required. Expression
cache and worker queues keep their existing bounds. Native-only script bodies
do not change when the flag is selected. Arena reuse avoids repeating a
finished translation only when embedded data addresses stay valid; moved
placement retains the general retry.

A separate current-build phase trace counts both representations: the fixed
pair's dynamic data grows **64,544 -> 369,820 bytes**, while the serialized
quick native images shrink **2,077,984 -> 57,144 bytes**. Bytecode uses more
linear data while avoiding most native code and its compiler working set.
This is consistent with the measured process peaks, but does not equate fewer
allocations or smaller native images with resident-memory savings by itself.
Both sides still compile two small/root modules; native compilation is reduced,
not eliminated. Trace phase times are diagnostic and excluded from timings.

Parsing, bytecode construction, name placement, interpreter dispatch and
unsupported/hot native compilation remain. Long active loops have no on-stack
replacement. This experiment does not make Ferroscript beat QuickJS on all
axes: fixed CodeLoad instructions, memory and startup still trail it.

Recommendation: **keep the policy opt-in**. CodeLoad and JSON/template eval
improve substantially, but the cold Gameboy/zlib costs require a promotion
tradeoff decision before making it the eval default. Do not infer a default
for ordinary scripts from these measurements.
