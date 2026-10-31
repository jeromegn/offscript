# Lazy compilation recovery

This is an opt-in experiment for one classic JavaScript program unit per
runtime/store. Eager compilation remains the default. Pages, module graphs,
TypeScript/native input and unsupported CLI configurations are rejected when
`--lazy` is requested. Dynamic units and unsupported function forms stay eager.
Batches are compiled per store and are not cached or relocatable across stores.
The initial `807a554d` checkpoint failed the Acorn steady parsing check. The
reviewed property-site ordering fix `4d6e72f7` restores repeated parsing to
within 0.72% of eager instruction cost in the isolated paired experiment.
First-use compilation and peak memory remain materially higher. The combined
candidate passed final conformance and the unchanged merge queue and was
accepted as runtime checkpoint `bbee408b` on 2026-10-31. This remains opt-in,
with no default-use or browser-performance claim.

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

The first benchmark checkpoint is
`807a554d9452ed1305d00ae01c9a564be4d734f3`. It includes artifact/store ownership
`ae5dccef`, Test262 agent-worker dynamic support `153a6393` (root's original
`ff5c7410`), explicit CLI guards `e109ad52`, and deferred-name canonicalization
`3f785f59` through its original branch merge. Current runtime property-site
placement, global-record handling, lexical exclusions and constructor-site
metadata were preserved in the initial unit. Deferred batches had a
property-site pass-order defect, diagnosed and corrected below.

The recovery branch subsequently includes source embedding fix
`f4512e3698e4a473c9f99920a01b247a04ebc7eb` and merges the original property-site
fix `4d6e72f70123f4560e9fefdcec27239c31345d75` through merge
`52e0ebc36e8f2d48f72bb82ceb6dfd509e82735a`. The latter changes only
`src/units.rs`: site installation order and two focused library tests. No
tier, global-record, direct-target, batch-size or dynamic-unit changes were
included.

Exact production file hashes, resource limits and snapshot identities are in
`/data/ferro-agents/recovery-20261031/evidence/lazy-recovery/implementation-provenance.json`.
The test262-profile CLI for the first `807a554d` checkpoint has SHA-256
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
`test262-atomics-{lazy,eager}/` under the evidence directory. The runner was
unchanged. Agents did not edit the ledger; the integrator's merge queue
advances its ordinary-mode ledger only after acceptance.

The broader optimized forced-lazy selection at `f76dbd3a` (embedding source
fix `f4512e36`, before the property-site merge) completed **22,946 variants**:
22,906 passed, 36 retained their inherited runtime failures, and four retained
their inherited unsupported status. There were **zero exact ledger
regressions**. All 688 batch processes had positive lazy selections; 687
recorded runtime batch compilations, totaling 32,327 actual runtime batches.
No runner fallback, lazy failure or truncated stderr capture was reported.
This is broad coverage of the selected paths, not full Test262 or per-test
deferred-body proof. Evidence and exact commands are in
`test262-core-run-manifest.json`, `test262-core-lazy/`,
`test262-core-lazy-analysis.json` and `test262-core-lazy-summary.json`. Its CLI
SHA-256 is `d32193195d4ca0261d92a4efb7f9a9f8890fbc7eb16d127cab8d07f2fe04f224`.
The final combined `bc709236` candidate was rerun using an immutable
test262-profile CLI with SHA-256
`3db954bf0abb43afc423bcef68640eb4b9cd26f44f6d76178bba1ffee22ea015`.
All **22,946 exact statuses matched the snapshotted trunk ledger**, including
the same 40 nonpasses. It again recorded 32,327 successful runtime lazy batch
compilations, with no crashes, timeouts, compilation failures, runner fallback
or truncated stderr. This final run took 221.8 seconds; reports and hashes are
in `test262-final-run-manifest.json`, `test262-final-lazy/` and
`test262-final-lazy-analysis.json`.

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

### Accepted merge-queue result

The unchanged `scripts/merge-queue.py` accepted runtime merge
`bbee408b7cb843f4b8dca58d8204def78f7e7ff6` from base `a0f159d9`:

- 205 Rust tests passed; 14 manual tests remained ignored. Supplemental
  global-TDZ 3/3 and REPL 5/5 passed, for 213 Rust checks in total.
- 472 JavaScript cases passed across default and unoptimized configurations.
- Shipping-configuration Test262 sample 559 and selected paths 22,946 had no
  baseline-pass regressions, in addition to the explicit lazy run above.
- All 34 release-performance comparisons passed. Budgets were instructions
  3%, Zoo score 5%, compile cost 15%, and emitted size 2%; no waivers were used.
  Emitted sizes were unchanged in the gate's ordinary-mode workloads.

The first performance attempt rejected Splay's best score (-6.97%). Its Wasm
was byte-identical and instructions essentially equal. The queue's built-in
rerun passed every metric, including Splay score +2.58%; budgets were not
relaxed. Complete integrity-checked reports, both performance attempts,
release binaries/hashes and invocation are preserved in
`/data/ferro-agents/recovery-20261031/evidence/lazy-merge-gate/`.
The accepted release CLI SHA-256 is
`044c7eb5f5b5fa483b35ecc95930f9bbb09fb9fc6315c61c450961e8e32e3e00`.
The golden worktree was refreshed at the accepted runtime commit.

Original work was preserved: the final independent check found all 1,328
manifest-listed files in 319 original worktrees unchanged, including all 15
lazy-lane files matching snapshot `ca37cc77`.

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
These 194 original measurement samples remain valid evidence for `807a554d`,
but its Acorn regression is superseded by the isolated fix below.

## Property-site correction and paired Acorn result

`call_arguments::lower` moves a function's sole implementation into
`fs_scalar_body_*` and replaces the original body with an adapter. Deferred
batches previously installed property-cache sites after that move, visiting
the original names and missing operations in the scalar bodies. The normal
initial-unit finisher already installed sites before the move. Fix
`4d6e72f7` makes the batch ordering match, so the implementation retains its
sites when moved. WAT inspection restores exactly 1,959 sites: generic named
reads/method lookups/stores fall from 1,023/646/290 to zero, and cached counts
match eager at 2,281/1,603/920. Direct-target guards are unchanged at 48.

The restored sites reserve 47,016 bytes of zero-initialized data cells across
three batches (24 bytes per site); they live with the store and are also
present in the transient dynamic-unit data buffer copied during linking.
Aggregate batch Wasm grows by 8,552 bytes, from 286,978 to 295,530 (+2.98%).
The reorder introduces no new per-call allocation, decoding or host crossing.
The existing guarded general miss path preserves property mutation behavior.
Eight selected library tests passed, including scalar cached-import checks
and four property mutation/invalidation fixtures under both compiler options
and 64-KiB/one-byte batch settings. Independent review and static evidence are
in `direct-targets-807/property-sites-validation.md`.

The isolated release A/B used fix source
`4d6e72f70123f4560e9fefdcec27239c31345d75`, binary SHA-256
`960d2633e215f10d79c14060e2f204afae7e7dc87bed0ee25cb33f8ccbe2d23c`, against
the frozen `807a554d` release. All 60 normal `TIMINGS=0` samples matched
outputs, with no active builds. The same N0 training profile kept the same
13 functions eager; profile acquisition is excluded as above. Exact inputs,
commands, samples and summaries are in `runs/acorn-sites-4d6e/`.

Repeated parsing, estimated as `(N4 − N1) / 3`, uses 3.537 G guided
instructions versus 3.512 G eager (**+0.72%**), with cycles +1.25% and
guest later-parse times about 201 versus 197 ms. Unprofiled lazy is similarly
close at 3.536 G (+0.68%). Guided repeated instructions fall 36.5% from the
failed `807a554d` result. This supports the pass-order diagnosis for this
workload; it does not establish general browser or application parity.

First work, estimated as `N1 − N0`, still costs 12.173 G guided instructions
versus 7.656 G eager (**+59%**); the guest first parse takes about 610 versus
242 ms. Three batches compile on first use in each new store. N4 peak RSS is
267.3 MiB versus 213.0 MiB (**+25.5%**). These costs remain despite the steady
repair: lazy bodies and compiler work are materialized on demand. Batch code
lives with the store; idle compiler threads can retain runtime views after
the store is released. Batches have no native cache across stores. The choice to
defer bodies trades load work for first-use latency and memory; a load-only
profile does not predict a later parsing workload.

Separate `TIMINGS=1` N4 diagnostics recorded 13 collections in both modes:
copied surviving bytes were 185,018,128 eager versus 185,050,256 guided
(+0.017%), last post-GC occupancy 41,839,952 versus 41,861,280 bytes, and
capacity differed by only 128 KiB. Normal GC residency was about 184.43 MiB
in both modes. These counters do not measure total allocation traffic.
Normal process residency was 190.9 MiB anonymous/21.5 MiB file-backed eager
versus 214.8/52.5 MiB guided. The difference is not explained by a larger live
GC graph or copying traffic; compiler/runtime-view/module/allocator retention
and mapped compiler/code support remain host-side costs whose exact split was
not measured. Diagnostic RSS is not substituted for normal RSS because
`TIMINGS=1` resets the kernel peak counter. Evidence is in
`runs/acorn-sites-gc-4d6e/` and `sites-4d6e-summary.md`.

Retention bounds are separate: the source registry and recent lazy-program
cache each have a 64-MiB budget; the latter also limits recent entries to 256.
Up to two idle compiler threads retain runtime views and up to four store-name
maps each. Those map counts are bounded, not their total byte size. Live
descriptors, linked modules, table entries and GC data depend on the programs
and stores kept alive. This is not a cap on total process memory.
