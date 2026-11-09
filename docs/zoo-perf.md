# Zoo performance lane

Session source base `c20e7526`. Runtime commits `1b5c1748` and `f48ae340`;
final receipts/handoff are the subsequent documentation commit. No pushes,
merges/rebases, stash, protected-file edits or default-policy changes.

## Completed experiment and recommendation

`--eval-tier0` / `FERROSCRIPT_EVAL_TIER0=1` is already implemented for direct
and indirect eval and all Function constructor kinds, including suspended
async/generator bodies. Ordinary scripts retain eager defaults. Existing
managed workers promote hot supported bodies. Scopes, arguments, strictness,
source reflection, independent 0/2/inf thresholds and bounded cleanup are
covered. [Policy](eval-tier0-policy.md). Keep it opt-in.

The earlier full policy study already records cold/warm CodeLoad, all 17
scores, first-call latency, startup, JSON/template and page/private memory.
Its frozen source-cache cohort is labelled in
[zoo-eval-source-cache-validation.md](zoo-eval-source-cache-validation.md).
Do not pool it with this session. All-other-score flatness remains unproven.

## This session: literal-zero coercion

[Final study](zoo-tier0-int32.md),
[machine receipt](benchmarks/zoo-tier0-int32.json), raw `target/zoo-promotion/`.
Final cohort is `reuse/`; root files are the intermediate opcode cohort.
Exact binary hashes, sampled profiles and all repeats are retained.

The emitter uses one opcode for `value | 0`: 14 fewer bytecode bytes and
three dispatches become one. Number conversion retains the runtime helper's
IEEE-bit test and reuses an unchanged Number primitive. Other values use the
general bitwise path. A computed RHS retains its side effects and order.
The first commit always boxed results; `f48ae340` fixes that recurring cost.
No cache, state field, wrapper, copy or persistent root is added. Unit ABI v18.

Three interleaved release medians, runtime/configuration primed untimed:

| Fixed instructions, G | Before | Final |
| --- | ---: | ---: |
| Fractional coercion loop, warm | 0.202189 | 0.187186 |
| Integer coercion loop, warm | 0.231699 | 0.214690 |
| CodeLoad pair, flag, warm | 0.276428 | 0.275697 |
| Gameboy, flag, warm | 9.299820 | 9.298193 |
| zlib, normal background | 159.880808 | 156.054271 |
| zlib, synchronous | 126.325901 | 125.667716 |
| zlib, deterministic worker | 131.109354 | 129.975631 |

Cold also retains ready runtime artifacts; warm adds units. Counts CPU24,
controls CPU25. Scores CPU15 under both host locks; host shared. Score medians:
CodeLoad **2353 flag / 12500 QuickJS**;
zlib flag **2402 -> 2358**, QuickJS **2122**.
The final extra eager score repeat could not acquire a quiet CPU and was
cancelled without timed samples. Matched eager instruction controls are complete.
Ranges are in the receipt. They do not establish a causal wall-time gain.
Normal-background counts vary with publication timing; the controlled savings
are the stronger zlib evidence. No OSR or scheduling policy is changed.

All twelve ordinary Zoo Wasm artifacts remain byte-identical after the final
correction. Six initial gate-style instruction pairs were flat: largest
increase 0.00056%, decrease 0.00657%. Final isolated page-private snapshots and
standalone RSS/faults are in the study. No resident-memory reduction is claimed.
Perf-wrapped RSS is excluded because it includes collector memory. Sub-3-MiB
small-process peak changes remain unresolved measurement noise.

## Correctness and caveats

Eight whole-module cases pass at default/unoptimized; the expanded new fixture
passes a final two-case rerun. Checked threshold 2: eight cases, 88 interpreter
entries, 37 compilations. Independently linked inf: eight, no regressions or
promotion. Native-caller policy and final CLI 0/2/inf checks pass. All constructor
kinds, suspension, coercion effects, BigInt/Symbol errors and source are covered.
`agents.py check --path .` and `git diff --check` pass.

A wrapper-filter mistake initially ran all 22 ignored library tests, including
conformance probes; 13 passed and nine lacked external inputs/configuration.
That run completed before cancellation and is excluded from validation.
Correct filters go after `--`. No Test262 runner command was invoked.

## Earlier standing deliverables and remaining costs

zlib is finite; its old 90-second limit was insufficient. Prior fused native
integer reads saved 3.80% steady instructions; [study](zoo-zlib-int32.md).
Native lazy eval scored 364 -> 524 against QuickJS 19648;
[release study](zoo-eval-release.md). It cannot close the compile gap.
Report-only large-program tiered/default ratios were 0.576 Box2D, 0.567
Gameboy, 0.552 MandreelLatency and 0.616 PdfJS;
[tiered-loss study](zoo-tiered-losses.md). No default tiering change is proposed.
The prior Crypto compiler-page retirement fix `a67df565` remains intact;
[separate study](zoo-compile-arena-retirement.md).

The flag still costs about 2.36% one-pass Gameboy instructions; normal-background
zlib has startup overhead. CodeLoad remains behind QuickJS. Source staging,
hashing/parsing on misses, dispatch, native fallback/promotion, absent OSR,
surviving source/closures and compiler/runtime working sets remain. The data
does not justify a new bridge, larger cache or default change.

The local wrapper hardwires the test profile. Release builds used its `b` alias
with `--release --locked --offline --features test262-cache --bin ferroscript
-j4`, enclosed in the same build-slot flock, 4-GiB scope and CPU budget.
No agent script or RUSTC_WRAPPER/CARGO_TARGET_DIR setting was changed.
