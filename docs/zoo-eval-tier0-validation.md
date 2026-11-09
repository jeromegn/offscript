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

Separate, untimed `/proc` smaps snapshots count private clean plus private dirty
pages. At the drained page turn, median private memory is **63.012 -> 62.520 MiB
cold**, **70.172 -> 70.234 MiB warm**. At top-level return, before worker draining,
it is **54.102 -> 52.688**, **61.266 -> 61.031 MiB**. Three repetitions, CPU 26;
these do not establish a policy-related private-memory change.

## Remaining costs and recommendation

The policy adds no source cache or payload copy. Its four-byte optional
threshold belongs to the Store and survives independent script links. Existing
dynamic-unit liveness releases completed bookkeeping, source descriptors and
namespaces; escaped closures retain their source/scope as required. Expression
cache and worker queues keep their existing bounds. Native-only script bodies
do not change when the flag is selected. Arena reuse avoids repeating a
finished translation only when embedded data addresses stay valid; moved
placement retains the general retry.

Parsing, bytecode construction, name placement, interpreter dispatch and
unsupported/hot native compilation remain. Long active loops have no on-stack
replacement. This experiment does not make Ferroscript beat QuickJS on all
axes: fixed CodeLoad instructions, memory and startup still trail it.

Defaults remain unchanged. The large dynamic-code saving makes this a strong
candidate for an eval-only default, but the broad score and correctness results
must accompany that separate user decision. Do not infer a default for ordinary
scripts from these measurements.
