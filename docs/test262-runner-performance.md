# Test262 runner setup cost

The Test262 runner launches a compiler process for each supported variant and
a separate execution process for each successfully compiled variant. The
execution process compiles the generated module with Wasmtime before it can
instantiate and run it. These are conformance measurements, not benchmarks of
normal application throughput.

On source revision `ca2e64a`, a sequential comparison used the same eight
Test262 files (15 strict/sloppy variants), structured adapter, two workers and
90-second per-phase timeouts. The ordinary `dev` build was compared with a
`dev` build using `opt-level=2` for Offscript and dependencies, except JAWSM at
`opt-level=0`. Both runs produced exactly the same structured outcomes: six
passes and nine runtime failures. The selection is deliberately small; it does
not establish a full-suite speedup or conformance rate.

| Measurement | Ordinary `dev` | Optimized dependencies |
| --- | ---: | ---: |
| Runner elapsed time | 150.67 s | 22.21 s |
| Median compile-process time | 5.981 s | 0.915 s |
| Median execute-process time | 12.234 s | 1.366 s |
| Median compile-process peak RSS | 91.6 MiB | 68.2 MiB |
| Median execute-process peak RSS | 489.3 MiB | 468.1 MiB |

The candidate was built with two Cargo jobs in an 8 GiB, no-swap cgroup. It
took 5m49s, reached the limit, and recorded no cgroup OOM kills. This is a
build-memory observation, separate from the per-process execution RSS above.
The dedicated `test262` profile encodes the same package optimization settings.
A clean build of that profile with one Cargo job completed in 11m48s, peaked at
approximately 7.97 GiB in the cgroup and recorded no OOM kills. Repeating the
same selection with that named profile took 22.27 seconds and produced the
same structured outcomes. An 8 GB CI host must also accommodate its operating
system, so this does not establish that the build fits there without further
work. The ordinary `dev` and `release` profiles are unchanged.

A second clean build used one Cargo job with `CARGO_INCREMENTAL=0`, a 7 GiB
no-swap cgroup limit, and completed in 10m06s. Its 15-variant repeat took
21.96 seconds and returned identical structured outcomes. This establishes a
successful bounded local build, not a measurement of GitHub's hosted machines.

The matched reports used for the local comparison are
`/data/offscript-test262-fast-ab-default` and
`/data/offscript-test262-fast-ab-optimized`, with the named-profile repeat at
`/data/offscript-test262-fast-ab-profile`. They include the exact selection,
binary hashes, individual outcomes and process measurements. A fresh store and
instance are still created for each test; this profile does not introduce
cross-test state sharing.

The same 302-file, 559-variant core and Annex B stratified sample was also run
with two workers and a 90-second per-phase timeout. The earlier ordinary-debug
run took 2,942.72 seconds; the named profile took 361.80 seconds (8.1x faster).
All 559 `(path, mode)` statuses matched, including 344 passes. The source
revisions differ because features landed between runs, so the 15-variant
same-source comparison above is the cleaner profile experiment. The sample
is not a full-suite conformance percentage, and its timing should not be
linearly extrapolated to all Test262 variants.

An instrumented run of four runnable variants from the named profile measured a
median 1.278 seconds in Wasmtime's `Module::new`; engine creation, linker setup,
instantiation and the guest call together took less than 0.6 milliseconds at
their respective medians. Two additional parse-negative variants did not enter
the executor. These stage timings identify the main cost on this small set;
they do not prove that every test has the same distribution.

On the 15-variant selection above, a same-binary comparison of Wasmtime's
Cranelift `Speed` and `None` settings took 22.25 and 21.33 seconds respectively,
with identical structured outcomes. The small observed difference does not
justify changing the conformance engine's optimization setting without more
evidence, especially for tests that execute substantial guest code.

## Shared runtime feasibility probe

`examples/wasm_runtime_split.rs` is a small, hand-written Wasmtime probe. It
compiles a base module and a test module once, then creates a fresh store,
memory and base instance for each test. It verifies that a GC reference, a
shared memory and an exception tag cross the module boundary, and that mutable
base state starts fresh in each store:

```sh
scripts/cargo.sh run --example wasm_runtime_split
```

The probe does not use Offscript's generated modules and is not a performance
measurement. A real split still needs to preserve Offscript's runtime/script data
offsets and string tables, function references, initialization order and
structured exception phases. It must also create fresh mutable state per test.

## Incremental native-compilation cache experiment

On source revision `6aaadc2`, an isolated prototype enabled Wasmtime 50's
experimental per-function Cranelift cache only for the Test262 executor. Two
workers shared a temporary on-disk cache across subprocesses. The same binary
ran eight fixed files (15 variants) with caching disabled twice, once with an
empty cache, and twice with a warmed cache. Times below are the runner's
reported intervals; archive verification before that interval is excluded.

| Run | Runner time | Median execute-process time | Median execute peak RSS |
| --- | ---: | ---: | ---: |
| Cache disabled 1 | 24.74 s | 1.47 s | 495.8 MiB |
| Cache disabled 2 | 24.51 s | 1.46 s | 498.2 MiB |
| Empty cache | 22.61 s | 1.21 s | 371.0 MiB |
| Warm cache 1 | 22.29 s | 1.23 s | 364.7 MiB |
| Warm cache 2 | 23.63 s | 1.33 s | 367.6 MiB |

All 15 structured outcomes matched across runs. The small, noisy selection does
not establish a full-suite speedup. The cache held 24,898 files totaling 154 MB
after the three cache-enabled runs; the second warm run still had 7,466 misses
and wrote 50 MB. The earlier directory-store prototype's 256 MiB cleanup
threshold was not a hard limit under concurrent writers; that implementation
was not integrated into CI, and the ordinary CLI remains cache-disabled.
Despite identical prepared source hashes, generated Wasm hashes differed for
all 15 variants across runs. That suggests investigating reproducible Wasm
generation before relying on this cache; the cause of the misses remains
unproven. Reports and the prototype were retained locally under
`/data/offscript-incremental-cache-probe-runs` and
`/data/offscript-incremental-cache-probe`.

The prototype then sorted global declarations during Wasm emission. With the
same 15-variant selection, all generated Wasm hashes matched across five
separate runs, versus zero matches in the unsorted comparison. Structured
outcomes remained identical. Two cache-disabled runs took 23.79 and 23.70 s;
the first run with an empty cache took 19.63 s, recording 30,990 hits and 8,109
misses. A subsequent warm repeat without another Offscript workload took 17.75 s,
with 39,099 hits and no misses. Its median execute-process time was 0.50 s and
median peak RSS was 157.2 MiB; the cache held 5,224 files totaling 25.4 MB.
Two earlier warm repeats took 15.71 and 15.60 s, but may have overlapped with
another workload. These repeats use exactly the same tests and are not a
full-suite forecast. Cold-cache reuse within the selection is more relevant to
a new CI shard; its timing is still only one small local measurement.

A separate prototype replaced the directory of cache blobs with a 256 MiB
logical, sparse fixed-slot file and synchronized access between processes.
On a second selection of 25 files and 49 variants spanning several language and
built-in families, the same binary took 47.15 s with caching disabled and
42.42 s with an initially empty cache; all 49 statuses matched. The cached run
recorded 65,037 hits, 24,425 misses, 13,252 slot collisions, and 238 oversized
entries. It wrote 97.9 MB of payload, with about 47.6 MiB of file blocks
allocated. Median execute-process time fell from 1.47 to 1.22 s. These are
single local runs, not a full-suite estimate. A repeat using the populated
cache took 39.33 s but still wrote 70.2 MB and recorded 17,288 collisions;
collisions and cache churn on
longer runs still need measurement. This fixed-slot backend is now enabled only
in Test262 CI through the `test262-cache` feature. Each shard receives a fresh
private temporary directory; Rust opens its slot file relative to a verified
directory descriptor, rejects symlinks and hard links, and checks ownership
and permissions. Cache data is never restored or uploaded. The ordinary CLI
and builds leave caching disabled.

## Harness setup probe

An isolated prototype cached verified harness helper text during each runner
invocation, with an 8 MiB limit. A setup-only microbenchmark assembled harnesses
for 127 selected files ten times. Across nine warm-filesystem-cache rounds,
median time was 0.1435 seconds without the cache and 0.1358 seconds with it:
7.7 ms saved over 1,270 assemblies, while retaining 311,162 bytes of helper
text. The focused runner tests passed 15/15. This does not measure process
launch, Wasm compilation, or full-suite wall time. The small saving did not
justify adding the cache, so the prototype was not integrated.

A more substantial experiment would split the generated shared runtime from
per-test Wasm and reuse its compiled Wasmtime `Module` within a shard. Each
variant would still need a fresh Store and runtime instance. This requires an
explicit ABI for runtime functions, globals, GC types and exception tags; a
safe layout for runtime and test strings and lookup tables; and preservation
of the Test262 phase boundaries. Whole-module lowering and function dispatch
also need to work across the boundary. A persistent executor or reusable
serialized artifact would be necessary for the split to avoid recompiling the
base in each one-shot process. The small proof of the Wasmtime boundary above
does not establish that Offscript's actual generated module can be split or that
the result is faster than the existing function cache.

## Current runner profile and direct function-key lookup

On committed source `6fc60d5`, an empty Test262 request still emitted a
1.05 MB module with 1,731 Wasm functions. A tiny passing test emitted 1.08 MB
with 1,766 functions. The tiny test's source was 388 bytes; its harness was
6,470 bytes. In three isolated, instrumented runs, median Offscript compilation
was about 2.5 seconds. Its Boa source and runtime parsing took 15 ms, while
module-wide finishing passes took 2.24 seconds. The largest measured passes
were binding optimization (842 ms, including 588 ms of analysis and 245 ms of
rewriting), hoisting (504 ms), and binding metadata pooling (265 ms). WAT
serialization, exception conversion, and WAT-to-Wasm encoding together took
about 193 ms. In the execution process, Wasmtime `Module::new` took 2.08
seconds; store/linker/instantiation and the guest call took about 0.8 ms
combined. These are tiny-test stage timings, not averages across Test262.

`InstructionsCursor::set_current_function_by_key` had converted its key to a
name, copied the module's function-key list, and searched the list by name to
recover the same key. Each module-wide pass repeated this for many functions.
Using the key directly and clearing the cursor's reusable stack removed that
scan. The three-run tiny-test compiler median fell from about 2.50 to 1.94
seconds. The emitted Wasm hash was identical.

The same fixed, 302-file core and Annex B sample selected 559 variants. The
baseline was the clean `6fc60d5` binary; the candidate was that source with
only the cursor-key change. All 559 statuses and all 333 generated Wasm hashes
matched (420 passes). The 29 standalone `tarnik-ast` unit tests passed.

| Matched sample measurement | Before | After |
| --- | ---: | ---: |
| Sum of compiler-process wall time | 851.8 s | 684.9 s |
| Median compiler-process wall time | 2.517 s | 2.016 s |
| Median compiler-process peak RSS | 110.6 MiB | 113.3 MiB |
| Sum of execution-process wall time | 736.8 s | 747.4 s |
| Median execution-process peak RSS | 742.7 MiB | 744.2 MiB |
| Sum of all process wall time | 1,588.7 s | 1,432.3 s |

The summed compiler time fell 19.6%; total process work fell 9.8%. The
execution and RSS differences are small and may be run-to-run noise; the
measured time reduction is in the compiler. The candidate completed in 365.8
seconds with four workers.
The baseline sample was interrupted after 250 results with two workers, then
resumed with four, so its two runner wall times are not a matched wall-clock
comparison. The reports are `/data/offscript-conformance-6fc-cap1-resumed` and
`/data/offscript-t262-key-559`.

The next measured compiler targets are binding analysis and hoisting. Each
walks the large shared module for every test. Wasmtime native compilation is
the other major cost: a fresh module is generated for each variant. Removing
the 449 KB Wasm name section from the tiny test changed three-run execution
medians only from 2.203 to 2.164 seconds, so metadata size is not the main
driver. The existing Test262-only incremental cache and the proposed shared
runtime split are described above; neither effect is included in this
cursor-key comparison.

## Larger bounded Wasmtime function cache

On source `0de1a4a`, the fixed 302-file / 559-variant core and Annex B sample
was run locally with four workers, a 90-second timeout, and the same runner,
selection, and test inputs. Each cache-enabled run started with a fresh empty
cache. The uncached run was the preceding clean-source checkpoint; the 8,192-
slot run used the existing `test262-cache` feature; the 65,536-slot candidate
changed only the slot count and cache-file version. All 559 outcomes (420
passes) and all generated Wasm hashes matched across the three runs.

| Measurement | No cache | 8,192 slots | 65,536 slots |
| --- | ---: | ---: | ---: |
| Runner elapsed time | 365.8 s | 338.0 s | 283.4 s |
| Sum of execution-process time | 747.4 s | 585.3 s | 415.9 s |
| Median execution-process time | 2.218 s | 1.616 s | 1.166 s |
| Median execution-process peak RSS | 744.2 MiB | 478.1 MiB | 372.9 MiB |
| Cranelift cache hit rate | — | 81.5% | 91.7% |
| Slot collisions | — | 209,154 | 43,793 |
| Cache bytes written | — | 971 MB | 539 MB |

The larger cache cut runner time 22.5% relative to uncached and 16.2%
relative to the old cache in these single cold-cache runs. Execution-process
time and collision counts support the direction of the result. Compiler-process
time did not improve: it still rebuilds the complete shared runtime for each
variant. The 65,536 slots impose a 2 GiB logical file limit; the file is sparse
and occupied about 283 MiB of disk blocks when 450 variants had completed.
The runner deletes its private cache directory on exit, so final physical disk
use was not recorded. Per-process RSS excludes the cache's reclaimable OS page
cache and is not total runner memory. The cache remains opt-in behind the
`test262-cache` build feature and `--wasmtime-cache` runner flag.

The exact reports are `/data/offscript-t262-key-559`,
`/data/offscript-t262-cache-559-0de`, and
`/data/offscript-t262-cache-large-559-0de`. A full-suite result and repeated
large-sample timings are still needed before projecting the gain to the entire
Test262 corpus.

## Generated-code batch feasibility probe

The test-only `src/test262_batch_probe.rs` compiles the real Offscript runtime plus
two small, synthetic harness/test pairs into **one** generated Wasm module. It
exports one function per pair, compiles the module with Wasmtime once, and runs
each function in a fresh `Store` and instance. Both pairs declare the same
global variable and function names with different values; the second checks
that a global written by the first is absent. Three executions passed, as did
the corresponding two separate-module executions. This confirms the basic
generated-code mechanism and mutable-state isolation for these cases.

| Three-run median | One shared module | Two separate modules, summed |
| --- | ---: | ---: |
| Offscript compilation | 1.750 s | 3.399 s |
| Wasmtime module compilation | 2.087 s | 3.771 s |
| Generated Wasm bytes | 1,052,465 | 2,103,238 |

The combined compilation medians are 3.837 and 7.170 seconds, a 46.5%
reduction for these two cases. The shared module saves one copy of the large
runtime in this probe.
This is a fixed-order microexperiment, not a Test262 runner speedup: it uses
synthetic positive scripts without Test262 instrumentation or fuel metering,
and measures neither peak memory nor larger batches. A runner needs per-case
parse and compile failure isolation, precise harness/test exception phases, negative-test
classification, asynchronous completion, bounded batch sizes, and fallback
when one case cannot be included. At the time of this probe, the runner used
the one-case subprocess protocol; its sample conformance count was 420/559.

The probe is ignored by default because it compiles three large generated
modules. Run it explicitly with:

```sh
scripts/cargo.sh test --profile test262 --lib \
  conformance::batch_probe::generated_cases_share_compilation_but_not_runtime_state \
  -- --ignored --exact --nocapture
```

## Experimental bounded Test262 batches

The structured runner can now pass up to 32 cases to one generated module
with `--batch-size 4`. It compiles that module once and selects each case in a
fresh Store and instance, inside the normal structured exception boundary.
The default remains one case. A per-case preflight reports parse failures and
known unsupported syntax before compiling the shared runtime. A parse-negative
case that parses successfully still uses the individual compiler, so a later
compiler failure is not mistaken for a successful parse. Marked Offscript or
Wasmtime module compilation errors split the group, with at most eight batch
attempts per original group; remaining cases run individually. A timeout, crash,
invalid protocol or execution error triggers individual retries without
splitting. Batch output retained between cases is bounded; the existing
per-case host output buffer can still grow while that case executes. A batch
timeout can add up to one timeout before the individual retries.

In three local runs of the fixed 559-variant sample, four workers, a 90-second
timeout and an initially empty function cache, batches of up to four took
158.1, 159.2, and 158.7 seconds. The last run included the output retention
limit. The earlier individual run took 283.4 seconds. All
559 statuses matched, including 420 passes. For the 263 variants that completed
in shared modules, phase, outcome status, error type, and stdout also matched
their individual-run outcomes. In the final run 129 variants were retried
after 44 failed batch attempts; the others took the individual path directly.
This is a sample, not a full-suite conformance or speed estimate. The batch runs used an 8 GiB
no-swap cgroup; its observed peak was approximately 2.9 GiB, including the
runner, child processes, and cgroup-accounted file cache.

The report records each shared process once, on one of its case rows; its
`execute` measurement includes both Offscript and Wasmtime compilation. The
preflight is recorded once as `preflight_process`, failed batch attempts as
`batch_attempts`, and each individual retry as `batch_fallback`. The runner's
adapter hash includes the batch implementation, so historical results from
the older adapter are not silently reused.

```sh
python3 scripts/test262.py --output /data/test262-batched \
  --offscript /path/to/offscript --sample-per-group 1 --jobs 4 --timeout 90 \
  --wasmtime-cache --batch-size 4
```

### Larger bundles

Increasing the batch limit alone did not improve the mixed 559-variant sample.
With four workers and an empty function cache, the existing four-case limit
took 158.7 seconds and shared 263 cases. A limit of eight took 166.5 seconds,
shared 191 cases, and retried 201. An experimental limit of 32 before the
top-level `this` fix took 276.2 seconds, shared 23 cases, and retried 369.
After that fix, the 32-case run took 249.4 seconds, shared 55 cases, and
retried 337. Every variant had the same status as the individual baseline,
and the 55 shared cases also matched in phase, error type and output. These
runs used an 8 GiB no-swap cgroup; timings are single runs under each configuration.

For a separate, deliberately selected set of 32 previously batchable positive
variants, a single 32-case module took 8.24 seconds and peaked at 1,506,736
KiB RSS in its compiler/executor process. Four separate groups of eight took
about 20.4 seconds summed; the first group peaked at 933,028 KiB. Each case's
phase, status, error type, and output matched its earlier result. These runs
used one Wasmtime compilation thread and no incremental cache. They are a
feasibility measurement on a favorable subset, not a suite-wide forecast.

The experiment also found that a script-level `this` reference in a batch
entry could fail Wasm compilation. The batch entry now receives the global
receiver so ordinary and lexical `this` can be evaluated in the same context
as a standalone script. A failed batch still falls back to individual cases;
separating incompatible cases before shared compilation remains a major
opportunity.

### Batch compiler memory and Wasmtime inlining

An instrumented build ran the same 32 previously batchable positive variants
with one Wasmtime compilation thread and no function cache. With Offscript's
normal Wasmtime inlining configuration, Offscript had about 205 MiB RSS after
producing a 1,837,217-byte Wasm module. Wasmtime's `Module::new` raised peak
RSS to about 1,475 MiB. Jemalloc reported only about 40 MiB of live allocations
after compilation; after three seconds of idle background decay, process RSS
fell to about 91 MiB. Allocator live bytes do not include every process mapping,
and the high transient RSS still counts against a memory limit until released.

Wasmtime's inlining path compiles the module's functions, keeps their
intermediate representations, constructs a call graph and then processes its
layers. In a single same-input comparison, disabling inlining reduced peak RSS
to 219 MiB and elapsed time from 8.53 to 6.14 seconds. All 32 structured
outcomes matched. The instrumented jemalloc build included stats support; the
elapsed times include compilation, instantiation and execution, not build time.
In separate runs, sampling jemalloc every 100 ms during `Module::new` observed
peak live allocations of 1,787,808,544 bytes with inlining and 121,255,224
bytes without it. Allocated bytes include pages that may not be resident and
cannot be added to RSS. The trace shows substantial live temporary compiler
allocations during the inlining run, followed by freed pages retained until
background decay; the high-water mark is not explained by retention alone.

The Test262 executor now disables Wasmtime inlining for both individual and
batched cases. Normal application execution keeps the standard runtime config.
This trades away inlining for the suite's short scripts; some unusually
execution-heavy tests could run slower and need measurement separately.

On the fixed 559-variant sample, with four workers, 32-case batches and a cold
function cache, the inline and no-inline runs took 249.4 and 215.5 seconds.
All statuses and all 55 shared cases' structured phase, outcome, error type
and output matched; 420 passed. Median per-process execution peak RSS fell
from 324 MiB to 102 MiB, and median process elapsed time from 1.016 to 0.715
seconds. These medians combine individual executors and the few successful
batch executors; batch process time includes Offscript compilation. The medians
exclude file cache and failed batch attempts, which are recorded separately.

With four-case batches, a separate matched baseline using the same source
revision as the candidate took 135.9 seconds with inlining and 114.1 seconds
without it. All 559 statuses and all 292 shared-case outcomes matched. Median
execution-process peak RSS fell from 502 MiB to 162 MiB. This is one run per
configuration with four workers and a fresh cache; some execution-heavy cases
outside the selection may have a different time tradeoff.

The matched reports are `/data/offscript-inline-4-559-head`,
`/data/offscript-noinline-4-559`, `/data/offscript-batch-32-fixed-559`, and
`/data/offscript-noinline-32-559`. The four-case binaries are retained at
`/data/offscript-inline-test262` and `/data/offscript-noinline-test262`; the earlier
32-case inline binary is no longer at its recorded shared Cargo target path.
That shared path has since been rebuilt. Instrumented
allocator traces are `/data/offscript-mem-live-sampled.log` and
`/data/offscript-mem-live-noinline.log`.

### Per-case preflight and bounded splitting

On the same fixed 559-variant selection, using the Test262 profile, four
workers, 90-second timeouts and a cold Wasmtime function cache, per-case
preflight and bounded splitting changed the results as follows:

| Batch limit | Earlier runner | Preflight and splitting |
| --- | ---: | ---: |
| 4: elapsed | 114.1 s | 103.2 s |
| 4: shared / individual retries | 292 / 100 | 314 / 34 |
| 32: elapsed | 215.5 s | 74.7 s |
| 32: shared / individual retries | 55 / 337 | 294 / 54 |

In each new run, 192 variants were resolved by preflight and 19 were blocked
by the existing harness checks. All 559 statuses matched the corresponding
earlier run, with 420 passes. Where structured outcomes were available in both
reports, phase, status, error type, and stdout matched for 506 cases in the
four-case comparison and 486 in the 32-case comparison. The 32-case run recorded
18 preflight processes and 22 failed batch attempts; a preliminary version took
74.0 seconds with the same statuses, but did not include the final compiler
error marker and Wasmtime error discrimination.

The largest measured child-process peak RSS in the 32-case runs was 407.1 MiB
before and 411.8 MiB after. In the four-case runs it was 576.7 and 637.5 MiB;
both maxima came from a batch containing the same failing `instanceof` test,
with different neighboring cases. These are individual process peaks, not
whole-run memory. The new four-case run's observed cgroup peak was 985 MiB,
including the runner, workers and file cache. Each configuration was measured
once, and this selection cannot establish full-suite speed or coverage.

The matched reports are `/data/offscript-noinline-4-559`,
`/data/offscript-preflight-v2-4-559`, `/data/offscript-noinline-32-559`, and
`/data/offscript-preflight-v2-32-559`. The candidate binary is retained at
`/data/offscript-preflight-test262`. The prior report's shared Cargo binary path
has since been rebuilt; its binary is retained at `/data/offscript-noinline-test262`.
