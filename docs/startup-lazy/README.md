# Startup measurement materials

This directory now also contains the approved production follow-up on
`agent/startup-build`, based on clean main `88555121`. See the report's
[built section](../startup-lazy.md#built-on-clean-main-88555121). The reproduction
and handback notes below describe the historical study; do not apply its old
diagnostic patch to the production branch. New `build_*.py` drivers use saved
release binaries and separate private caches under `target/startup-build/`.

The report is [../startup-lazy.md](../startup-lazy.md). All files here are study output; no runtime change is landed. Original and final handback head: `a67fa166c3f2ba8c4f6da47ee24e65f34245c71c` on `agent/startup-lazy`. Experiments used local `exp/startup` at that same head, with uncommitted diagnostic changes. They are now preserved in `diagnostics.patch`; `git apply --check` passes against the restored tree. No commits, merges, pushes, stashes, Test262 runs or gate/adapter changes were made.

`manifest.json` records binaries, input digests, cohort settings and quiet-window load evidence. Saved binaries, private artifact caches, all raw receipts and profiles remain under `target/startup-lazy/`. This target directory is intentionally not a portable deliverable and is not included in the file-size cap. Each file here is at most 100 KiB.

## Reproduction

Build only through the agent wrapper, from this workspace. Preserve the unmodified release executable before applying the diagnostic patch:

```sh
scripts/agent-cargo.sh rustc --release --locked --offline --features test262-cache --bin ferroscript
mkdir -p target/startup-lazy/bin
cp target/release/ferroscript target/startup-lazy/bin/baseline
python3 docs/startup-lazy/measure.py --binary target/startup-lazy/bin/baseline --label baseline --warmup --reps 31 --cpu 3
```

Do timed runs during quiet host windows; `measure.py` records loads but has no automatic quiet gate. `experiments.py --quiet` implements the gate used for the paired/focused runs. CPU 3's sibling is 19 on this machine; adjust the code's sibling check if porting to another topology. PMU kernel access failures are not a reason to alter host sysctls. See the report for the unavailable events.

To reproduce diagnostics, use local `exp/startup` (create it at the base if absent), apply `diagnostics.patch`, build with the same release command, and save that executable under `target/startup-lazy/bin/experiment-final` and `experiment-entry` as required by drivers. The final patch is a **superset of diagnostic switches**, not the exact source snapshot for every intermediate binary. Intermediate v3/v5/v6/v7/v8/v9 hashes are preserved; exact historical wall measurements use the corresponding saved binary. Disabled diagnostics still change host code layout and introduce a few checks; all claimed elision savings compare the same binary, never original vs instrumented wall time.

```sh
git switch exp/startup
git apply --check docs/startup-lazy/diagnostics.patch
git apply docs/startup-lazy/diagnostics.patch
scripts/agent-cargo.sh rustc --release --locked --offline --features test262-cache --bin ferroscript
cp target/release/ferroscript target/startup-lazy/bin/experiment-final
cp target/release/ferroscript target/startup-lazy/bin/experiment-entry
python3 docs/startup-lazy/experiments.py --prepare
python3 docs/startup-lazy/experiments.py --quiet --reps 31
python3 docs/startup-lazy/experiments.py --quiet --programs empty,page --modes tiered --variants control,no-teardown,no-bg,main-thread,encoded,populate-gc4 --passes time --reps 101 --label paired-focus
python3 docs/startup-lazy/experiments.py --binary target/startup-lazy/bin/experiment-entry --cache-prefix entry --prepare --variants control --label entry-prepare
python3 docs/startup-lazy/experiments.py --binary target/startup-lazy/bin/experiment-entry --cache-prefix entry --variants control,provided-entry --quiet --reps 51 --label entry-paired
python3 docs/startup-lazy/experiments.py --variants control,retain-modules --quiet --reps 51 --label retain-paired
```

The identity driver extracts the full key from an **already verified control run** for the exact unchanged source; it does not demonstrate secure use of an untrusted cache header as a source identity. Both arms use the same artifacts/inodes. A production API would take a caller-supplied digest scoped to the exact input, with a normal hashing fallback.

Other drivers:

* `slope.py`: isolated runtime padding, 0/256/1,024 functions/globals, 0/128/512 types, text-only 0/12/48 KiB, web groups off/four/all. `--time` separately collects faults/RSS; these sequential timing values are not used to rank optimizations. `small_grid.py` covers private fields and early web-install elision. `shape.py` counts actual compiled Module metadata. `elf.py` measures exact section/image bytes.
* `script_slope.py`: 0/1,024/4,096 uncalled nested functions in an uncalled outer function. Generated sources stay in target, including the >100 KiB input.
* `trace.py`: seven syscall summaries, full per-thread traces, nine diagnostic phase runs and phase smaps. `analyze.py` reduces these. Original no-probe baseline phases have rusage only; `final-control` has hardware phase counters. `mappings.py` groups smaps, not page-cache accounting.
* `kernel_usage.py`: 51-run before-main/after-main CPU boundaries (v6 binary), no fabricated kernel stack partition.
* `profile.py`: original release fixed-period profiles, with `--map` or ELF symbols. Low-rate profiles have no throttles/lost records; earlier aggressive profiles were superseded.
* `phase_profile.py`: 15 repetitions, instruction period 8,000,009 and cycle period 2,000,003, **`--clockid mono`** to align samples with `CLOCK_MONOTONIC` span timestamps. `--map` changes observer cost; `--reduce` uses existing files. Entire throttled runs are excluded from its leaf reductions. Native page cycles are replaced by 31 clean visits at period 5,000,003 (`--programs page --modes native --events cycles --cycles-period 5000003 --label phase-elf-nativepage-low`, and the corresponding `--map` label). Some short phases have no samples. Temporal assignment uses the named guest thread only; main/other workers remain outside guest spans. This is qualitative per-phase corroboration, not a precise sampled cost partition. Earlier `phase-elf`/`phase-map` files without explicit clock alignment are unused.
* `faults.py`: fault address/MMAP2 joining. Its period-one records were throttled. `faults.json` explicitly marks incomplete samples/lower bounds; use wait4/rusage and smaps for totals/residency. It cannot count all kernel-origin or CoW faults.
* `cold.py`: nine paired deliberate private-file evictions/primings with `mincore` validation. It never evicts the shared benchmark or host caches, and does not measure cold compilation. `cold.json` preserves residency checks.
* `reuse.py`: shared Engine in both arms, N=1/N=8 sequential stores, with/without Module retention. Subtract N=1 effects before dividing the N=8 increment by seven. This is per additional store, not a fresh-process registry snapshot. No concurrent-worker snapshot study was performed.
* `census.py`, `globals.js`: initial own-property descriptors/order and observed global name probes. Census code changes generated Wasm and is used for counts only; it is not complete coverage of explicit computed global-object reads.
* `verify.py`, `verify_extra.py`, `descriptor-oracle.js`, `reflection-oracle.js`: output/status checks for primary, identity/retention, and 600-function reflection/capture/live-binding checks. BENCH setup/init clocks alone are normalized. Oracle default and encoded/two-store outputs match in target logs.
* `paired_summary.py`, `consolidate.py`, `profile_summary.py`, `tables.py`: bootstrap intervals and small reductions. `tables.py` fills markers in the initial report draft; it does not regenerate an already-filled report. `probe.rs`/`padding.rs` are convenience copies of diagnostic source already included in the patch.

The selected library-test command was broadened by the agent wrapper to all library tests: 518 passed, 24 ignored, none failed. No Test262 command was used. Its log is `target/startup-lazy/descriptor-tests.log`. Do not use an unselected cargo test target to reproduce checks.

After experiments, reverse only your own unchanged diagnostic patch (verify first), return to `agent/startup-lazy`, and run `python3 scripts/agents.py check --path .`. The delivered source tree has already been restored, so do not reverse the patch again now.

## Data interpretation

`baseline-summary.json`: original release, 31 visits; `phases.json`: nine diagnostic visits, nested spans; `syscalls.json`: seven strace medians; `kernel-usage-summary.json`: entry/exit interval means; `slopes.json`: exact shapes, counts, faults and sampled RSS; `script-slope.json`: uncalled script function grid; `experiments-{tiered,native}.json`: broad paired reductions; `focus-summary.json`: 101-run focused timing; `entry-identity.json`: clean 51-run identity pair; `source-reflection.json`/`reflection-phases.json`: native CLI short-identity deferral, including the measured page regression; `retain-modules.json`: 51-run process-final Module retention; `reuse-summary.json`: incremental same-Engine store effects; `cold.json`: deliberate cold-file comparison; `mappings-{tiered,native}.json`: grouped phase smaps; symbol/phase leaf summaries: sparse supplementary attribution.

Positive saved values mean control minus candidate. The user/system split is noisy at this duration; opposite-signed deltas are not evidence of shifting work into the kernel. No `instructions:k`/`cycles:k` result is measured. A decrease in user-mode fault events after population does not imply fewer physical pages: syscall-origin faults and total wait4 faults must be counted. RSS peaks are sampled lower bounds, and file-backed RSS is not exclusive process memory. All profiles stay in target; only small evidence is here.

The final v9 `experiment-reflection` binary adds `STARTUP_DEFER_SOURCE_ID=1` only on the native warm-cache CLI path. Prepare and measure with `experiments.py --binary target/startup-lazy/bin/experiment-reflection --cache-prefix reflection --label reflection-paired --variants control,defer-source-id --modes native` (first `--prepare`, then `--quiet --reps 51`). `reflection_phases.py` verifies whether instructions disappear or move into execution. This copying diagnostic regresses the native page; it is not a proposed implementation. It preserves SHA-256 keys. The pending-source Unicode/reflection oracle passes. The 60 extra stdout/status checks include this final cohort.


## Production follow-up reproduction

Keep the saved binary paths stable after warming: executable build identity is
part of the cache scope. All `build_*` drivers keep raw profiles/receipts under
`target/startup-build/` and only reductions here. The primary cohorts use
`final3` (CLI) and `identity3` (reference library example), 71 repetitions per
pass. The aborted partial `final2` cohort is not used in the production tables.
Older `final`/`identity` cohorts remain raw corroboration in target; the current
compact `built-*` files identify their cohort explicitly.

```sh
scripts/agent-cargo.sh rustc --release --locked --offline --features test262-cache --bin ferroscript
mkdir -p target/startup-build/bin
cp target/release/ferroscript target/startup-build/bin/final3
python3 docs/startup-lazy/build_measure.py --prepare
python3 docs/startup-lazy/build_measure.py --quiet
scripts/agent-cargo.sh rustc --release --locked --offline --features test262-cache --example startup_identity
cp target/release/examples/startup_identity target/startup-build/bin/startup_identity3
python3 docs/startup-lazy/build_identity_measure.py --prepare
python3 docs/startup-lazy/build_identity_measure.py
python3 docs/startup-lazy/build_results.py
python3 docs/startup-lazy/build_tables.py
python3 docs/startup-lazy/build_verify.py
python3 docs/startup-lazy/build_exit_checks.py
bash docs/startup-lazy/build_checks.sh target/startup-build/checks-replay
```

For native mode, prepare and measure with `build_measure.py --modes native
--label final3-native --cache-prefix final3` (first `--prepare`, then `--quiet`).
Never run another process pinned to CPU 3 during the timing passes. Warm caches
are private 0700 and separated per program/mode; switch values share cache
records. RSS passes are separate from timing and peaks are sampled lower bounds.
Only BENCH init/setup clocks are normalized in stdout comparisons.

Kernel reproduction requires the clean-main saved `baseline`, warm caches,
perf_event_paranoid <=1 and visible kallsyms for symbol attribution. Run
`build_kernel.py`, `build_kernel_jitter.py`, `kernel_summary.py` (also with
`--jitter`), `build_faults.py` (also with `--jitter`) and `build_syscalls.py`.
The baseline is built from clean main with the same release command; do not
rename a production binary to pretend it is the baseline. The retained
5,000,003-cycle profiles exclude all throttled files. Fault samples use period
257, include kernel-origin read faults, and must not be described as an exact
census. The jitter wrappers' samples are excluded. Perf trace's raw syscall
tracepoint access is still denied; seven strace summaries supply counts/elapsed
times. The extra strace -k trace is caller evidence only, since it changes
background-decay behavior. All these profiles are untimed attribution work.

`built-manifest.json` records source/binary hashes, test-log hashes, switches,
load windows, sync and the forbidden-file check. `built-exit-checks.json` records
SIGINT/timeout, jemalloc atexit statistics, perf-map publication and proof that
library use fully releases Stores even with the CLI exit environment enabled.
`built-verification.json` contains the actual normalized workload outputs/status.
The original slope/phase/cold-cache files remain historical study evidence.
