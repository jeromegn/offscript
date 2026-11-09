# Zoo performance lane

Source base `ae5a4d5c`; runtime commit `d7e5f6fe`. This session adds unsigned literal-zero coercion in tier
0. Eval-only interpretation and all policy defaults remain unchanged. No push,
merge/rebase, stash, protected-file edits or Test262 runs.

## Completed runtime step

[Unsigned-coercion study](zoo-tier0-uint32.md),
[machine receipt](benchmarks/zoo-tier0-uint32.json), raw `target/zoo-eval-followup/`.

`value >>> 0` now uses one accumulator opcode instead of three dispatches,
saving 14 bytecode bytes per site. The Number branch reuses the existing integer
conversion and unchanged primitive boxes. Other operands use the original shift
helper. Computed RHS effects, nonzero shifts, BigInt/Symbol errors, negative
zero, source reflection and suspension retain their semantics. Unit ABI v19.
No cache, retained field, source copy or new GC root. CLI +1,136 bytes / 0.0014%.

Three interleaved release instruction medians, exact runtime/configuration
primed untimed. Cold keeps runtime artifacts; warm adds script units.

| G instructions | Before | After |
| --- | ---: | ---: |
| Fractional unsigned loop, warm | 0.200505 | 0.188406 |
| Integer unsigned loop, warm | 0.231245 | 0.217607 |
| CodeLoad pair, flag, warm | 0.276245 | 0.276250 |
| Gameboy, flag, warm | 9.297222 | 9.298735 |
| zlib, normal background | 152.346199 | 155.470086 |
| zlib, synchronous | 125.670919 | 125.585016 |
| zlib, deterministic worker | 129.978849 | 129.814427 |

Normal-background counts depend on publication timing; ranges overlap. Its
+2.05% median is observed, not an isolated opcode regression or gain. Controlled
zlib savings are 0.068% / 0.126%; local coercion loops save about 6%. No OSR or
scheduling changes. No broad zlib throughput win is claimed.

Six ordinary Zoo instruction controls stay within 0.008%, two paired repeats.
All twelve setup/run Wasm artifacts are byte-identical. Page/startup/JSON and
fixed CodeLoad are effectively flat. Main controls are the frozen resolved
`ferroscript-main-7f7a0309` executable, separately labelled in the receipt.

## Memory and checks

Page private flag medians: 62.652 -> 62.738 MiB cold; 70.098 -> 70.055 warm.
Initial startup RSS looked 4 MiB higher, with file-backed residency sensitivity
and flat anonymous memory. Three fresh copies of each exact runtime artifact,
nine process samples per binary, instead give least peaks 16.38 -> 16.47 MiB,
faults 1207 -> 1206. No resident-memory saving or new retained-heap cost is
established. Original file-residency and THP controls remain labelled.

Whole-module new fixture passes default/unoptimized. Native-caller policy test
passes 2/inf, with actual worker promotion. Encode-checked threshold 2: 8 cases,
107 entries, 42 compilations. Independently linked inf: 8 cases, 880 entries,
no native compilations. Release CLI passes 0/2/inf. The test State remains 768 bytes.
`agents.py check --path .` and `git diff --check` pass.

## Policy and remaining costs

`--eval-tier0` / `FERROSCRIPT_EVAL_TIER0=1` already covers direct/indirect eval
and all constructor kinds, with bounded managed workers and native fallbacks.
Keep it opt-in. The completed original cold/warm CodeLoad, all-17, first-use,
startup, JSON/template and page study remains labelled separately in
[source-cache validation](zoo-eval-source-cache-validation.md).
This visit is complete, including adaptive CodeLoad/zlib and first use.
Three interleaved medians, release, ready runtime, CPU14 under both host locks:

| Score | Current eager | Current flag | QuickJS |
| --- | ---: | ---: | ---: |
| CodeLoad cold | 317 | 3323 | 17996 |
| CodeLoad warm | 329 | 4063 | 20296 |
| zlib warm | 1846 | 2420 | 2191 |

The opcode leaves fixed CodeLoad instructions flat; these score differences
are not an isolated opcode gain. CodeLoad flag instructions remain 2.22x /
2.58x QuickJS cold / warm. The existing policy cuts eager work about 95%.
Adaptive CodeLoad flag peaks: 88.16 / 93.20 MiB cold / warm, versus eager
127.19 / 130.03; adaptive iteration counts differ, so fixed-work samples remain
separate. Warm first jQuery load: 499 -> 23 ms; unused Function creation:
28 -> 0 ms, first call 0 -> 1 ms (Date.now resolution). Results match.
CLI startup: 19.682 / 20.800 ms cold eager/flag, 7.618 / 7.732 warm, seven
interleaved samples including spawnrss/taskset/exec. Host shared.

One unfinished zlib score hit a job-level cap; only missing cells were resumed.
The complete matrices have no duplicate cells. An initial hard-link startup
trial invalidated the private runtime cache and is excluded in full. Final
startup uses valid 0600 copies and ready native images. Exclusions and all
raw receipts remain labelled; no runtime-compile timing enters reported data.

The wrapper hardwires the test profile. Release builds used its existing `b`
alias with `--release --locked --offline --features test262-cache --bin
ferroscript -j4`, under a host build-slot flock, 4-GiB scope and CPU budget.
No agent script or RUSTC_WRAPPER/CARGO_TARGET_DIR setting changed.

Earlier standing deliverables remain complete: zlib is finite (the old timeout
was insufficient); native-lazy eval cannot close CodeLoad's compile gap;
[tiered-loss analysis](zoo-tiered-losses.md) is report-only. No default change.

CodeLoad remains behind QuickJS. Gameboy's flag penalty remains about 2.4%;
asynchronous zlib startup and absent OSR remain costs. Source staging, parsing
on misses, native fallback/promotion, source retained by live closures, compiler
working sets and runtime/native code remain. This change supplies no evidence
for a new bridge, larger cache or broader architectural switch.
