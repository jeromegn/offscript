# Parallel agent workflow

Many agents can work on separate branches on one host. Each one needs a warm
Cargo target, bounded build and test memory, and a branch that merges without
conflicts in shared ledgers. The scripts below provide those pieces; merging
and regression gating remain the integrator's job.

## Layout and lifecycle

Everything lives under `FERROSCRIPT_AGENT_ROOT` (default `/data/ferro-agents`),
which must be on a reflink-capable filesystem (XFS or Btrfs):

- `golden/src` is a detached worktree whose `target/` is the warm golden target.
  Its `target/tools` links to the main checkout's verified Test262 archive.
- `agents/NAME` is an agent worktree on branch `agent/NAME`, with a
  copy-on-write clone of the golden target in its own `target/`.
- `slots/` holds the lock files for the host-wide build and test pools. The merge
  queue holds one slot of its own pools (`merge-*`, chosen by
  `FERROSCRIPT_AGENT_SLOT_POOL`), so gates never wait behind agent runs.

```sh
# Integrator: build or refresh the golden target after main moves.
scripts/agents.py golden --commit main [--seed /path/to/existing/target]

scripts/agents.py create NAME [--base REV]   # about 1 s; no data is copied
scripts/agents.py list
scripts/agents.py check NAME                 # protected files, new test binaries
scripts/agents.py remove NAME [--delete-branch]
```

When `create` branches from the golden commit, it sets the new worktree's file
times before the golden build so that Cargo reuses the cloned outputs; the first
build is a no-op. Branching from another commit rebuilds the crates that differ.

Inside a worktree:

```sh
scripts/agent-cargo.sh build --bin ferroscript
scripts/agent-cargo.sh test --test js_regressions -- iterator
scripts/agent-test262.sh --path built-ins/Iterator/prototype/toArray
```

`agent-cargo.sh` always builds the `test262` profile with the
`test262-cache` feature, incrementally, with `--locked --offline`, in
`<worktree>/target`. It refuses `cargo test` without a selected target unless
`FERROSCRIPT_AGENT_ALL_TESTS=1` is set. `test` builds the test binaries with
`--no-run` under a build slot, then runs them from the worktree root under a
unit-test slot, separate from the Test262 slots. Each binary runs in its own scope with the test memory limit and,
by default, four test threads: every test compiles a complete module with
Wasmtime, so one thread per CPU exhausted a 4 GiB limit. Other commands hold
their build slot until Cargo exits, including while `cargo run` runs the
program, so run `target/test262/ferroscript` directly. The `test262` profile is optimized
because Ferro's compiler and Wasmtime run for every test; its build cost is
almost entirely the unoptimized JAWSM runtime crate (below).

The library's unit tests share what is expensive to make
(`units::testing`): one Wasmtime engine, and each runtime configuration
built once per process (`units::runtime` keeps built runtimes for every
thread, and concurrent requests wait for one build) and compiled once.
Tests that only check behavior run their scripts as units against it
rather than compiling whole modules, and the library tests' engine compiles
without Cranelift's module-wide inlining, which retains IR for every
function (a whole `print(1)` module peaks at 1,038 MiB with it and 105 MiB
without; the Test262 executor already disables it). With four test threads
and an empty runtime cache, the library tests at `c1b5f83` peaked at
8.27–8.30 GiB (scope `memory.peak`, three runs) in 130–153 s and 504–589 s of
CPU before, and at 1.23–1.41 GiB in 92–104 s and 327–341 s of CPU after.
`js_regressions` runs its whole modules on one shared engine without
inlining too (the CLI, `modules` and `pipeline` tests keep running whole and
linked programs with it). At `a3fd460`, four threads, 147 scripts:

| Variants | Before: peak, wall, CPU | After |
| --- | ---: | ---: |
| `unoptimized` (the default) | 7.95 GiB, 210 s, 817 s | 1.10 GiB, 171 s, 668 s |
| `default` | 7.56 GiB, 231 s, 898 s | 1.19 GiB, 160 s, 628 s |
| `default,unoptimized` (the merge gate) | 7.91 GiB, 465 s, 1,815 s | 1.14 GiB, 399 s, 1,474 s |

`agent-test262.sh` is tuned for iteration. It runs the selection in 32-case
batches and writes its report under `target/test262-agent/`. It reuses a
verified inventory (`--inventory-cache`) and a Wasmtime function cache
(`--wasmtime-cache-dir`), both shared by every agent on the host. It compiles
without the optional optimization passes (`--unoptimized`). Such reports
cannot be reused with, or recorded as, shipping-configuration results.
`FERROSCRIPT_AGENT_TEST_OPTIMIZED=1` restores the shipping configuration. Later
arguments override the defaults, so `--batch-size 1` isolates a case.
`--failing-from REPORT` reruns only the files with a failing variant in an
earlier report, and `--paths-from FILE` runs the paths listed one per line,
such as a lane's failing files. Iterate on failing files: whole directories
mostly contain passing tests, which the merge queue's sample and the periodic
full run cover.

| Variable | Default | Meaning |
| --- | ---: | --- |
| `FERROSCRIPT_AGENT_BUILD_SLOTS` | 4 | concurrent builds on the host |
| `FERROSCRIPT_AGENT_BUILD_MEMORY_MAX` | 4G | memory limit of each build scope |
| `CARGO_BUILD_JOBS` | 4 | rustc jobs within a build |
| `FERROSCRIPT_AGENT_TEST_SLOTS` | 4 | concurrent Test262 runs on the host |
| `FERROSCRIPT_AGENT_UNIT_SLOTS` | 3 | concurrent Rust or JavaScript test binaries on the host |
| `FERROSCRIPT_AGENT_TEST_JOBS` | 4 | workers within one run |
| `FERROSCRIPT_AGENT_TEST_MEMORY_MAX` | 8G | memory limit of each Test262 run or test binary |
| `RUST_TEST_THREADS` | 4 | test threads within one test binary |
| `FERROSCRIPT_AGENT_CPUS` | `0,1,4-17,20-31` | CPUs for agent builds and tests; the gate uses 2, 3 |
| `FERROSCRIPT_AGENT_TEST_OPTIMIZED` | unset | compile tests with the default optimization passes |
| `FERROSCRIPT_JS_VARIANTS` | `unoptimized` | `js_regressions` configurations, e.g. `default,unoptimized` |

The worst-case reserved memory is roughly 4 × 4 GiB for builds plus 4 × 8 GiB
for tests. Observed peaks are much lower (below); the limits only contain
runaway processes. A test scope that reaches its limit kills test processes,
which the runner would report as crashes.

## Page-host and standalone target corpora

Run each ignored test in its own invocation. The page test configures a
Browser runtime with trusted JavaScript and typed imports, then uses linked
lazy scripts, a compiler worker, in-turn checkpoints and one process-local
history. Scripts get independent Stores. Repeat visits create and retire child
realms and share the history with a fresh Store. Output is checked against
`tests/js/*.stdout`. A fixture without a stdout file must complete successfully.

```sh
FERROSCRIPT_TIER_THRESHOLD=2 timeout --foreground 1500 scripts/agent-cargo.sh test --lib -- page_host_js_corpus --ignored --nocapture
FERROSCRIPT_TIER_THRESHOLD=2 timeout --foreground 1500 scripts/agent-cargo.sh test --no-default-features --test cli -- custom_target_js_corpus --ignored --nocapture
```

Repeat with `FERROSCRIPT_TIER_THRESHOLD=300` and `inf`. The standalone target
lives in the CLI integration test so the dependency has no private test API.
The build wrapper enables its usual Wasmtime compilation-cache feature. This
standalone module has no interpreter or promotion worker. The three runs exercise the same
public target API with the three outer environments. Use
`FERROSCRIPT_HOST_CORPUS_FILTER` for comma-separated filename substrings and
`FERROSCRIPT_HOST_CORPUS_THREADS` to change the pool size. The page test uses four workers and the native standalone target uses six. Both
checks report the cases, skips, failures, elapsed test time and peak process RSS.
To check a reduction, set `FERROSCRIPT_HOST_CORPUS_DIR` to a directory with the
same `.js` and optional `.stdout` layout.

For a landing, run both commands at all three thresholds. Each compares its
observed failures with `tests/host-corpus/{page,target}-{2,300,inf}.tsv`.
Rows identify a fixture, execution phase and diagnostic. An unexpected row
fails the run. A missing row prints `NOW PASSING` and passes. Infrastructure
errors, the runtime prelude and the WAT-only helper probe always fail the
check independently of the inventory.

To update an inventory, rerun its full command with
`FERROSCRIPT_HOST_CORPUS_REWRITE=1`, then review the TSV diff before
committing it. A filtered run or an external fixture directory cannot rewrite
an inventory. External reductions start with no expected failures.

At threshold 2 the page corpus also compiles every new history batch twice
in the same process. Set `FERROSCRIPT_CHECK_PORTABLE=1` to enable this at
other thresholds, or `0` to isolate ordinary compiler or worker timing. The fixed control
uses the same source, capture layout, feedback and runtime image at different
data and table addresses. A difference in an executable function fails the
check. The summary counts size-dependent inlining choices separately after
verifying them with a fixed compilation that makes the same choice.
`FERROSCRIPT_CHECK_PORTABLE=report` keeps compiling through differences so
one run can identify several passes. Setting `FERROSCRIPT_PORTABLE_DIFF_DIR`
to an existing directory saves up to four pairs of differing normalized bodies,
at most 1 MiB per file. The comparison itself covers bodies of every size.

The default page test runs the classic text, indirect eval and an actual
Function constructor. Each supported form runs in the root, a child and its
replacement, then against the same history in a fresh Store, and synchronously.
The host drops child roots, collects and releases unused script units before
reusing the document id. The engine assigns its own realm tags. The defaults
template also trains in a child while the compiler worker waits. Only after
retirement may that worker compile and publish its cancelled ticket. The
summary counts installed replays and these late publications.

A document cannot synchronously block in Atomics.wait. Tests of server header
visibility require a server. Two Wasm resource-limit cases consume the Store's
quota by design, so each of their exercised realms gets a separate Store
budget. Dynamic skips name the fixture and the change to its top-level
semantics. These fixtures still run as classic scripts. The standalone test
lists unavailable Cargo features separately.

The [page-host corpus report](page-host-corpus.md) records historical controls,
the measured time and memory, and reduced cases for the failing integration fixtures.

## Conflict-free branches

- Regressions are JavaScript scripts in `tests/js/`. Each must run without an
  uncaught exception, compiled without optimizations unless
  `FERROSCRIPT_JS_VARIANTS` also selects `default`; an optional `NAME.stdout`
  file must match its output exactly. The single
  `js_regressions` test binary discovers them at run time, so a new regression
  adds no Rust test target. Each `tests/*.rs` file is its own binary of about
  70 MB that links all of Ferroscript.
- `scripts/test262-progress.py record` writes one file per measurement in
  `tests/test262-progress/`. `tests/test262-progress.json` is frozen.
- Branches do not edit `tests/test262-campaign.json` or
  `docs/test262-progress.{json,svg}`; `scripts/agents.py check` rejects them.
  Feature notes belong in the branch's own `docs/` file. After merging, the
  integrator updates the campaign ledger and renders the chart with
  `scripts/test262-progress.py chart --output docs/test262-progress.svg`.
- The same check protects the code that judges a branch: the Test262 runner,
  pin, bootstrap and grouping, the structured adapter (`src/conformance.rs`),
  the performance gate and its Zoo sources, and the agent and merge scripts.

## Merge queue

`scripts/merge-queue.py merge BRANCH [--path P ...]` merges one branch into
`test262/trunk` in the trunk worktree (`$FERROSCRIPT_AGENT_ROOT/trunk`),
holding a host-wide lock. It undoes the merge unless all of these pass:

1. no protected path changed, and the CLI builds;
2. `js_regressions` in both compiler configurations, plus any `tests/*.rs`
   binary the branch changed;
3. the stratified Test262 sample and the `--path` selections, compiled in the
   shipping configuration: no variant that passes in the recorded trunk
   statuses (`trunk-status.json`) may stop passing;
4. `scripts/perf-gate.py`, comparing the merged CLI with the trunk's CLI from
   before the merge, measured alternately in the same run; retried once.
   `--size-budget` and `--compile-budget` record an explicit approval for a
   feature that legitimately grows the runtime; `--accept-regression METRIC`
   approves one measured regression, such as `splay.score`.

After a merge, the gated statuses advance, the golden target is rebuilt at
the new trunk, and `merges.jsonl` records the result, including newly passing
variants and the performance changes. Variants outside the gated
selections can still regress; run the full selection on the trunk periodically
and adopt it with `scripts/merge-queue.py statuses REPORT`.

## Performance gate

`scripts/perf-gate.py` compiles the six supported Zoo workloads and a minimal
program, three times each per CLI, and keeps the fastest compile CPU time and
the median compile instruction count. Its primary speed metric is an
instruction count: each Zoo script's timed suite runner is replaced by a driver
that resets the benchmark's deterministic random-number generator, runs
`Setup`, a fixed number of iterations of each benchmark function and
`TearDown`, and prints a marker. `perf stat -e instructions:u` counts the whole
process (all threads, user space only); the count of the same driver with zero
iterations, which covers Wasmtime compilation, runtime start-up and setup, is
subtracted. Each driver runs twice per CLI, and the median counts. Since the
counts do not depend on scheduling, these driver compiles and runs share the
measurement CPUs concurrently, one process per CPU. On the loaded shared host,
repeated counts agree within about 0.5%, while wall-clock scores of the same
binary vary by 2-5x. The workloads' own timed scores are still measured, five
runs each, as a secondary metric for regressions that instruction counts miss,
such as cache misses or memory traffic. Load only slows a run down, so the best
score and the fastest compile count; under heavy load even those can move by
more than their budgets.

A scaling guard measures the candidate alone: a string built by 250,000
`s += 'x'` appends inside a function, and the same with 1,000,000, each with
the same instruction counting minus a zero-append run. The row
`string-append.scaling` reports instructions(4n) / instructions(n) against
linear growth (4.0) and fails above `--scaling-budget` (4.5); a quadratic
implementation measures about 16, and a run that fails or exceeds 60 s counts
as failing. It keeps superlinear concatenation (docs/strings.md) from
returning unnoticed.

With `--reference`, it measures a second CLI alternately in the same run, so
load on a busy host affects both; `--baseline` compares with a recording.
Measurements are pinned to CPUs 2 and 3 by default. Agent builds and tests stay
off CPUs 2, 3 and their SMT siblings. It fails when a workload's instructions
grow more than 3%, its score falls more than 15%, a compile time or compile
instruction count grows more than 20%, or an output grows more than 2%. Each
budget has an option, and `scripts/merge-queue.py --accept-regression METRIC`
approves one metric such as `deltablue.instructions` or `splay.score`. `perf`
must be able to count user-space instructions (`kernel.perf_event_paranoid` 2 or
lower); otherwise the gate exits with an error rather than falling back to
timings. The minimal program's output is the fixed runtime every compiled
program carries. Every built-in in the runtime ships in every program, so even
correct additions show up here. `--record` writes a new baseline; changing a
driver's iteration count changes its metric, so record again after one.

The merge queue measures release builds (`scripts/cargo.sh build --release`):
the test262 profile keeps every crate's debug assertions, which make host code
such as Wasmtime's collector much slower than it ships. Build a release CLI in
a target directory inside your own worktree (for example
`CARGO_TARGET_DIR=target-release`), never one shared with another worktree:
`scripts/agents.py create` gives a new worktree's files old modification
times, so Cargo would take another worktree's stale artifacts of the vendored
crates (jawsm, tarnik-ast and others) as current and link outdated code.

## Failure clusters

`scripts/test262-clusters.py REPORT` groups a run's failing variants by a
normalized signature and writes `clusters.json`, with every member, and a
ranked `clusters.md`. A signature combines the status with the error type and
thrown message, compiler diagnostic, panic message, trapping Wasm function or
harness blocker, without source positions and test-specific values. Test262
assertion failures use the harness template, such as
`Expected SameValue(«», «») to be true`, rather than the test's own text.
A cluster suggests a shared cause and a unit of work; it does not prove one.

The structured executor records a thrown object's `message` in
`outcome.message`, truncated to 1,024 characters. After the exception is
classified, the script entry reads `message` as ordinary script output would,
inside a catch-all, and the host moves it out of the guest's stdout. A getter
or Proxy trap that throws leaves the field empty. Classification never uses the
message, and statuses do not change.

## Measurements

Local measurements on 2026-10-29 at `8523266`, Ryzen 9 7950X, 64 GiB, XFS
`/data`, `test262` profile. Other workloads shared the host, and some runs
overlapped a full Test262 run, so times are indicative, not benchmarks.
Peaks are systemd scope `memory.peak`, which includes page cache.

| Unit of work | Previous loop: 1 job, non-incremental | `agent-cargo.sh` |
| --- | ---: | ---: |
| Runtime edit (`vendor/jawsm/src/wasm.rs`) | 39.6 s, 0.97 GiB | 5.7–6.8 s, 1.1 GiB |
| Compiler edit (`src/lib.rs`) | 31.2 s, 0.56 GiB | 1.7–3.4 s, 0.56 GiB |
| JavaScript prelude edit (`src/javascript.js`) | — | 2.0 s, 0.64 GiB |
| Runtime edit, library plus six test binaries | — | 8.7 s, 1.5 GiB |
| Runtime edit, all 333 test executables | — | 61.8 s; ~23 GB written; reached a 12 GiB scope limit |

- Creating an agent took 1.1 s. Its first build was a no-op (0.4 s). A
  reflinked 32 GB target used no additional space when created; one target
  had about 2.1 GiB of its own data after nine builds, including 0.7 GiB of
  incremental state.
- rustc's incremental state is tied to the worktree path. In a new worktree,
  the first runtime edit took 17–24 s; later edits took about 6 s.
- With kache as `RUSTC_WRAPPER`, a runtime-edit rebuild stayed at about 17 s,
  versus 5.7–6.0 s without it in the same tree. Switching the wrapper on or off
  also discards the incremental state once. The reflinked golden target already
  provides kache's dependency reuse, so the scripts pin `RUSTC_WRAPPER` empty.
- Test262 run on 43 files (86 variants), four workers. Run individually, each
  variant took about 5.1 CPU-seconds: 3.3 s of Ferro compilation, which
  rebuilds the complete runtime, plus 1.8 s of Wasmtime compilation. Each
  process peaked at about 140 MiB. In 32-case batches, the same statuses took
  0.27 CPU-seconds per variant, with process peaks up to 254 MiB.
- `js_regressions`: two scripts in both variants took 11 s, including the
  build after a test-only change. Run one at a time, compiling and running a
  script took 3.5 s without optimization passes and 5.1–5.4 s with them.
- A one-file Test262 run (two variants) took 12.4 s end to end. Of that,
  2.7 s re-verified the extracted suite and 4.0 s rebuilt the 53,616-entry
  inventory, before a 5.1 s batch process. With the cached inventory, the
  persistent Wasmtime cache and `--unoptimized`, repeated runs took 2.4–2.6 s,
  and the batch process 1.9 s. The first run on a host took 10.1 s while
  creating the caches.
- With `--unoptimized` and otherwise identical settings, the full selection
  took 16.2 minutes instead of 34.7–35.1. All but 8 of the 91,698 statuses
  matched. Six variants of `built-ins/Proxy/{get,set}/trap-is-{null,undefined}-target-is-proxy.js`
  pass optimized but trap unoptimized, in recursion between `fs_reflect_get`
  and `fs_proxy_get_with_record`. Two variants of
  `built-ins/Array/prototype/reverse/length-exceeding-integer-limit-with-proxy.js`
  fail optimized but time out at 90 s unoptimized.
- After a runtime edit, `cargo build --timings` attributed 7.8 s to the JAWSM
  crate, 0.7 s to the Ferroscript library and 0.5 s to linking the CLI.
  Within JAWSM, `-Z time-passes` reported 5.1 s of LLVM code generation,
  1.5 s of borrow checking, 1.1 s of macro expansion and 0.9 s of type
  checking. Edits that do or do not change string literals rebuilt in a
  similar 6.0–8.4 s. Runtime edits therefore cost a fixed several seconds while
  the runtime is Rust code generated by one macro.
- The full pinned core and Annex B selection (91,698 variants) took 35 minutes
  with 16 workers in 32-case batches with the function cache. A second full
  run with the message-recording executor matched every variant's status. In
  the 73,219 rows where both runs recorded an outcome, stdout, error type and
  phase also matched. All but two of the 13,283 runtime and harness failures
  recorded a message.

Each worktree's target diverges as it rebuilds, so remove finished agents.
Agents that branch from an older golden commit rebuild the crates that changed
since then; refresh the golden target as `main` advances.
