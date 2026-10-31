# Lazy compilation recovery

This is an opt-in experiment for one classic JavaScript program unit per
runtime/store. Eager compilation remains the default. Pages, module graphs,
TypeScript/native input and unsupported CLI configurations are rejected when
`--lazy` is requested. Dynamic units and unsupported function forms stay eager.
Batches are compiled per store and are not cached or relocatable across stores.
The recovered feature has not passed its performance gate: the frozen
`807a554d` Acorn run shows a substantial steady parsing regression. Passing
the focused correctness checks does not make this candidate accepted for
integration or default use.

## Provenance

The fresh worktree is `/data/ferro-agents/agents/recovery-lazy-compile`, branch
`agent/recovery-lazy-compile`, based on
`a0f159d9f7ac77a00200a5350f2bdac1d3c3baf5`. The preserved implementation is
snapshot `ca37cc77dc843a36493b3b9dff561afb8a0b4128`, whose branch diverged at
`72a78eb19f6033baec85b19a491e85904eed3e4c`. Its intentional concise-arrow
source-span prerequisite `4a0afc2061428e597873578e71778a346a8f3228` was recovered
as `aaa40827`, then the snapshot as `e1a4d3bf`. The original worktree and WIP
were not modified. The separate data-literal, parser/interner and held scalar
candidates were not included.

The production checkpoint is
`807a554d9452ed1305d00ae01c9a564be4d734f3`. It includes artifact/store ownership
`ae5dccef`, Test262 agent-worker dynamic support `153a6393` (root's original
`ff5c7410`), explicit CLI guards `e109ad52`, and deferred-name canonicalization
`3f785f59` through its original branch merge. Current runtime property-site
placement, global-record handling, lexical exclusions and constructor-site
metadata were preserved when porting.

Exact production file hashes, resource limits and snapshot identities are in
`/data/ferro-agents/recovery-20261031/evidence/lazy-recovery/implementation-provenance.json`.
The test262-profile CLI for this checkpoint has SHA-256
`8da147ff7dabe759601e0d4f1adc4d95673849b626ba32f5d4211d0ef4bd2cd9`.
Release-build provenance is recorded independently by the integrator in the
same evidence directory. Historical performance tables in
[lazy-compilation.md](lazy-compilation.md) are not recovery measurements.

## Correctness and ownership

`Artifact.lazy_program` owns an `Arc<Program>`. Retain the artifact through
instantiation: extracting or serializing only its Wasm drops that ownership.
The unit exports an immutable program key; instantiation resolves it and pins
the descriptor in the runtime's externref global before user code runs. Dynamic
state retains the same owner before the first deferred call. A runtime accepts
one lazy program namespace. A generic store does not need Ferro-specific host
data merely to retain the descriptor root.

A weak index keeps live artifacts/stores discoverable after convenience-cache
eviction. Recompiling the same deterministic key shares its existing live Arc.
The strong recent cache is limited to 256 programs and 64 MiB of conservatively
weighted source plus descriptor capacity. The weak index removes dead entries
on registration and shrinks excess capacity. Descriptor files have a separate
64-MiB read/write cap. Live artifacts and stores may retain more than the recent
cache budget; that is live program data, not additional cache retention.
Program keys distinguish Script and Test262 runtimes and compiler options.

Zero-deferral selections still have an empty descriptor sentinel, so a
profile that keeps all functions eager can reuse its cached top-level module.
Raw Wasm used in another process requires the source/descriptors supplied by
the embedding host and the matching private descriptor cache/build. At the
frozen benchmark checkpoint, CLI source embedding omitted scripts without
source-defined functions, including the drain script required by the lazy
descriptor (`cli-smoke/serialized-source-diagnosis.json`). Followup
`f4512e3698e4a473c9f99920a01b247a04ebc7eb` embeds the complete lazy program's
source identities when requested. It passes borrowed identity iterators, so
embedding disabled performs no new collection or identity traversal. The
source-section payload retains its existing text-copy cost when enabled.
This followup does not change the measured embedding-disabled path at
`807a554d`.

The followup's CLI build and 2/2 source-registry tests passed. Ten separate
CLI steps cover a deferred-function program and a zero-deferral program:
cold source run, warm source cache hit, `compile --lazy --link runtime
--embed-source`, and two new-process serialized runs. All produced their
expected output; raw commands, binary hash, environment and output are in
`embedding-smoke/results.json`, with `embedding-cli-build.log` and
`embedding-source-tests.log`. These checks use the matching private cache;
arbitrary detached Wasm is not a self-contained lazy executable. The existing
process source registry's reflection/eviction limitations remain separate
from descriptor ownership.

The initial unit establishes static binding/property names used by deferred
bodies before user code runs, matching eager canonical-name availability.
This fixes map-local name collisions at first lazy call, including private-name
and literal `in` forms. Value-only strings are not added to that set. Methods
on classes with computed instance-field keys stay eager: reparsing those bodies
without the original class translation state could allocate a different key.

## Focused validation

All builds/tests used the unchanged agent wrappers, build slots 1, Cargo jobs
4, unit slots 1, two Rust/JavaScript test threads, Test262 slots 1/jobs 2, and
4-GiB test scopes. Commands:

```sh
scripts/agent-cargo.sh test --lib -- lazy::tests --nocapture
FERROSCRIPT_JS_VARIANTS=default,unoptimized FERROSCRIPT_JS_THREADS=2 \
  scripts/agent-cargo.sh test --test js_regressions -- lazy-recovery lazy-deferred-names function-tostring-concise-arrows
scripts/agent-cargo.sh build --bin ferroscript
scripts/agents.py check --path . --base test262/trunk
git diff --check
```

Five focused library tests pass. The four independent semantic fixtures run
eight eager comparisons and sixteen lazy executions, under default and
unoptimized compiler options, with 1-byte and 64-KiB batches. Every lazy
execution asserts actual deferred bodies, rather than relying on an environment
label. Their deferred counts are 11 closures, 10 protocol, 4 reflection and
6 fallback functions; the smallest batch setting creates one batch per body.
The canonical-name fixture also runs eight lazy executions with both first-call
orders; the original semantic fixture runs four. Ownership tests cover repeated
same-key compilation, more than 256 cache registrations before instantiation,
dropping the artifact before the first call, successful delayed invocation,
store-root release, variant key separation and zero deferral.

Twelve whole-module JavaScript cases pass in both compiler configurations,
covering the six selected scripts. Those checks are eager parser/runtime
regressions; explicit unit tests above supply the lazy coverage. The CLI builds,
and protected-path/whitespace checks pass. Logs are `integrated-lazy-tests.log`,
`integrated-js-tests.log` and `integrated-cli-build.log` under the evidence
directory. CLI guard, cold/cache-repeat and separate-process smoke evidence is
recorded under `cli-smoke/` when complete.

## Conformance and measurements

The optimized forced-lazy sample passed **559/559 variants**, with zero exact
status regressions against the snapshotted ledger. All 18 shared batch
processes recorded positive deferred selection and runtime batch traces:
400 selection records, 11,430 deferred-function records including repeated
harness functions, and **405 runtime batch compilations**. Those counts prove
actual lazy execution but are not per-variant claims that every test body was
deferred. No runner batch-fallback retries, lazy compilation failures or
truncated stderr captures were observed; successful in-process whole-module
fallback is not explicitly labeled by the runner.

The focused `built-ins/Atomics/wait/no-spurious-wakeup-on-or.js` check passed
both variants in forced-lazy and eager controls. Its lazy process recorded
four selection records, 80 deferred-function records and six runtime batches,
including worker activity. This replaces the preserved experiment's historical
Atomics timeout evidence; it does not imply the entire Atomics suite passed.

Reports, exact wrapper commands, resource settings, source/binary identities
and row/process analyses are in `semantics-review.md`,
`test262-run-manifest.json`, `test262-sample-lazy/` and
`test262-atomics-{lazy,eager}/` under the evidence directory. The runner and
ledger were not changed. Broader conformance and paired release measurements
are pending. The integrator schedules them separately.

Normal Test262 batches first use
`execute_units`, which can force lazy compilation; whole-batch fallback may be
eager. Separate one-case compile/run disables forced lazy compilation. Reports
must therefore distinguish actual lazy execution, worker execution and eager
fallback instead of treating an environment flag as coverage.

The focused correctness checks alone make no performance claim. The expected
saving is fewer bodies compiled before first use. Costs
remain: a first-call host crossing and batch compile, per-store linked batch
code, the creating function's closure and code-table slot, descriptors/source
retained for live programs, and compiler-thread runtime views. Profiles can
keep load-time functions eager, but an inaccurate profile moves compilation
into a cached visit. Batch caching is a later relocation/ownership feature.

### Paired release measurements at the frozen checkpoint

The current measurements use frozen release candidate `807a554d` (SHA-256
`44ed5be065b8daea457ad9b284c727df2461bc02782b193b6988ed270e9b7656`) and
reference `a0f159d9` (SHA-256
`11d9f3fd7e9873c4b7145e28ec123c4d29a158abc9608329e536da8d68f1b58c`).
The model is one program unit and realm, with a shim followed by the library;
these are script-load measurements, not browser results. Runtime caches were
warmed; a cold source visit includes source compilation, native compilation
and top-level execution. Compile-only time is not added again. `TIMINGS=0`
keeps GC diagnostics off; `LOAD_TIMINGS=1` supplies the CLI load clock, which
excludes launcher wall time. RSS is the normal process high-water mark.

For network/SPF, three cold and three cached visits were measured per mode
without active builds. The table compares eager and profile-guided execution
of the same candidate. The eager reference also ran; its instruction counts
are within about 0.3% of candidate eager for these two source visits.

| Cold source visit | Eager instructions | Guided instructions | Eager → guided load | Eager → guided peak RSS |
| --- | ---: | ---: | ---: | ---: |
| network | 3.899 G | 2.711 G (−30.5%) | 345.9 → 235.9 ms | 90.9 → 81.7 MiB |
| SPF | 6.555 G | 3.332 G (−49.2%) | 562.7 → 278.1 ms | 102.8 → 88.8 MiB |

With an existing profile, cached visits compile zero batches and stay near
eager load/RSS: network 5.1 ms/23.1 MiB eager versus 4.8 ms/23.0 MiB guided;
SPF 4.9 ms/23.6 MiB versus 4.9 ms/23.3 MiB. These small latency differences
are not claimed significant.

Without a profile, every new store recompiles load-time batches. Cached
network needs 1.440 G instructions, 128.5 ms and 76.5 MiB; SPF needs 3.332 G,
279.1 ms and 92.5 MiB. Each compiles one batch per visit. That is substantially
worse than eager cached execution and rules out enabling this mode by default.

The large base.js check is exploratory: one cold visit per mode and three
cached visits. Candidate eager → guided cold load is 25,345.5 → 9,771.1 ms,
262.38 → 108.12 G instructions and 1,015.3 → 525.7 MiB peak RSS. Cached
instructions are 286.2 → 258.9 M and RSS 58.3 → 49.6 MiB. Cached load medians
28.2 → 24.9 ms have overlapping ranges (28.0–44.3 versus 24.5–47.0 ms), so
they establish comparable latency, not a reliable speedup. Unprofiled cached
base.js costs 5.47 s, 66.25 G instructions and 172.3 MiB, recompiling twelve
batches on every visit.

**Profile acquisition is a separate cost.** The guided rows assume a profile
already exists. The measured cold profiling processes cost 4.736 s/264.3 MiB
for network (232 functions, 19 ran), 5.157 s/267.6 MiB for SPF (426/32), and
about 38.5 s/1,291 MiB for base.js (14,505/167). Their cache/setup conditions
are recorded separately. These costs are excluded from guided visit rows;
training from scratch before one visit does not establish an end-to-end win.
Reusing a profile or obtaining it from work already being done is the
condition for the reported cold-visit saving.

Exact sources, profiles, normalized outputs, command/environment records,
binary hashes and raw/summary results are under
`runs/small-807a/` and `runs/base-807a/` in the evidence directory. No general
application or browser performance claim follows from these load-only results.

The paired Acorn N0/N1/N4 results are in `runs/acorn-807a/`. Candidate eager
matches the baseline closely, but the N0-profile-guided lazy configuration
uses 5.568 G instructions per repeated parse, estimated as `(N4 − N1) / 3`,
versus 3.512 G for candidate eager: a **58.6% regression**. First-work
instructions, estimated as `N1 − N0`, rise from 7.656 G to 16.840 G
(+120.0%). The repeated-parse timing estimate also rises, and N4 peak RSS is
about 267 MiB versus 213 MiB. N0 avoids runtime batch compilation; parsing
still compiles deferred bodies, and unprofiled lazy shows a similar steady
regression. These current results supersede the preserved experiment's
within-5% claim. The full native-tier control in `runs/acorn-fulltier-807a/`
still uses 5.543 G instructions per repeated parse (+57.8%): quick native
optimization alone does not explain the regression. That control records
external contention in some N0/N1 samples; instruction counts and the quiet
guided N4 samples remain useful, while its timings need that qualification.
Generated-code analysis is pending; the cause and a safe fix have not been
established.
