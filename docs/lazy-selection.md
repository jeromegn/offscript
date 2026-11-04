# Indexed lazy selection and returning-visit promotion

`agent/lazy-selection` adds arbitrary eager initial-script selection and a
source-bound promotion profile. The embedder contract and example are in
[host-contract.md](host-contract.md#indexed-initial-script-selection-and-returning-visit-promotion).
No automatic size threshold or change to the default lazy selection is enabled.

## API and identity

`LazyOptions.eager_scripts: Option<Arc<BTreeSet<usize>>>` selects zero-based
indexes in the caller's original script slice, unioned with `eager_prefix`.
Scripts execute through the same entries, in their original order and realm.
Browser runtime bindings are outside that slice. Unselected scripts keep the
existing conservative lazy selector and its general fallbacks.

`LazyOptions.eager_profile: Option<Arc<lazy::EagerProfile>>` selects functions by
script index, exact UTF-8 source SHA-256, and source byte range. It supplements
the compatible legacy `eager` line/column set. A source edit or reordering ignores
mismatched hints. Profiles contain hints, never executable code, binding layouts,
or pointers into a previous realm. They are safe across runtime/build changes;
actual initial-unit/native artifacts still require the normal runtime/build keys.

Both indexed options participate in `units::lazy_identity`, including canonical
ordered encodings and domain separators. Descriptors carry the resulting key and
the selected deferred functions; their native digest binds the descriptors and
full input. Thus page/descriptor/native caches cannot alias different requests.
Empty indexed options preserve existing identities. Host-owned page caches must
also include both options in their request keys; compiler identity does not fix
a source-only host cache key.

Enable `embedding::State::enable_lazy_promotion(true)` before execution and drain
`take_lazy_eager_profile()` at a host-chosen checkpoint. Merge this into previous
hints with `EagerProfile::merge`, serialize with serde if desired, and pass it to
the next initial-unit compilation. `Program::eager_profile(batch_ids)` supports
hosts that already record batch IDs. Successful native hits and translated
batches both train. Recording is independent of the diagnostic 128-profile cap.
A changed source replaces its old ranges on merge. Hosts bound profile count,
bytes and age and partition by origin.

Promotion covers loaded batch neighbors and each selected function's nested
bodies. This avoids exposing new lazy children when an outer function becomes
eager. It is conservative loaded-code coverage, not an exact call trace, and
avoids adding work to every function call. Eval/Function bodies, direct-eval
fallbacks, `toString`, realm identity and dynamic-unit release remain unchanged.

## Cost and retention audit

The recurring cost was frontend translation on every batch request in a fresh
realm, even with a native Module cache hit. Promotion avoids translation,
canonical-name snapshotting, dynamic linking and per-batch instances for the
trained path. It moves compilation into preparation of a larger initial unit.
This is useful only when the host prepares and retains that unit's native
artifact; compiling it synchronously on a returning visit can cost more than the
unpromoted cached visit. Previously unseen paths continue to compile lazily.

Default options add no allocation. On this 64-bit build, `LazyOptions` grows
32 to 48 bytes; `Program` stays 176 bytes and its wire layout is unchanged.
`embedding::State` adds an `Option<Vec<u64>>` slot (24 bytes). Enabled recording
allocates a bitset once: ceil(batch_count/64) logical words, with Vec's small
minimum capacity; taking hints clears it, and disabling/dropping the State
releases it. In these workloads the unpromoted bitsets have 176 / 80 / 264
logical bytes (base.js / Mandreel / TypeScript), besides the fixed State slot
and allocator rounding. There is no request queue or additional Program/guest root.

Selection checks each script's hash once when that script has hints, then uses
ordered range lookup per function. Extraction hashes each represented source
once, reads existing byte offsets directly, and materializes only selected
ranges. Its serialized profile sizes are below; map nodes and their spare slots
are additional live memory. Merging new/changed script profiles clones once and
avoids rescanning the just-cloned map. Draining scans only set bits. No decoded
source mirror, frontend artifact cache, per-call host crossing or new dynamic
unit retention is introduced.

## Release experiment

The reproducible probe is `examples/lazy_promotion.rs` plus
`scripts/bench-lazy-promotion.py`. Inputs use the existing `bench/workloads`
assembler, one operation per realm and teardown only after that operation.
It uses 1-KiB batches (Bowser's policy), a fuel-free engine without module-wide
inlining, and the same quick native compiler as initial page units. Runtime
preparation is outside the numbers below and is reported separately in JSON.

Each of three fresh processes runs three unpromoted fresh Stores, merges their
loaded-batch profiles, prepares a promoted initial unit, then runs three more
fresh Stores. The host native cache is bounded to 1,024 entries and 128 MiB of
compiled image bytes, with FIFO eviction, and holds Modules rather than guest
instances. Cached unpromoted visits prove 76/133/496 native hits, zero native
misses, and still translate every requested lazy batch. All promoted visits
prove **zero lazy batch requests**. All digests agree across all 18 visits per
input. TypeScript reports `in=44619 out=39694 diagnostics=0 hash=f3d76992 ts=5.9.3`;
Mandreel reports `ok:1`.

These are fresh-realm measurements with already prepared Modules, not Bowser
worker or fresh-process disk-cache latency. Bowser was read but not modified or
executed. The busy shared host was uncontrolled; processes were pinned to CPUs
8,9 and native compilation used two threads. Wall-clock ranges are retained in
[the data](lazy-selection-results.json); these numbers do not establish a
universal speedup. Sources, binary hash and complete per-run rows are retained
there. Full compiler/setup time for every batch comes from existing lazy stats,
rounded to 0.1 ms; the first-128 telemetry is explicitly a lower bound and was
not used for totals.

Times are medians of three processes, in milliseconds. Totals are formed per
process before taking medians. Cold includes initial
frontend + native preparation + first execution, with the common runtime ready.
Promoted cold assumes an existing profile and excludes its earlier training
visit. Cached columns exclude initial-unit preparation and disk loading. Once an
unpromoted initial unit has already been prepared for training, rebuilding the
promoted unit costs its full preparation again; scheduling that work in the
background changes user-visible latency, not total compilation work.

| Workload | Policy | Initial preparation | Cold | First cached | Later cached |
| --- | --- | ---: | ---: | ---: | ---: |
| base.js | Unpromoted | 7,648 | 9,293 | 623 | 601 |
| base.js | Promoted | 8,814 | 8,830 | 15 | 13 |
| Mandreel | Unpromoted | 1,219 | 24,290 | 17,187 | 15,474 |
| Mandreel | Promoted | 23,422 | 26,589 | 3,333 | 3,294 |
| TypeScript transpile | Unpromoted | 4,293 | 16,304 | 5,658 | 5,167 |
| TypeScript transpile | Promoted | 14,637 | 14,799 | 221 | 192 |

Cached first-visit batch compiler/setup totals were 586 / 13,723 / 5,372 ms for
base.js / Mandreel / TypeScript; all become zero. Remaining time is runtime
initialization and execution. Native hit work in this in-memory host is only a
few milliseconds; this experiment does not include Bowser's native artifact
loading or worker crossings.

| Workload | Initial unit Wasm bytes, unpromoted → promoted | Serialized profile bytes | Unpromoted batch cache image bytes |
| --- | ---: | ---: | ---: |
| base.js | 4,980,456 → 5,441,783 | 11,855 | 4,652,920 |
| Mandreel | 694,446 → 15,014,327 | 5,993 | 32,912,592 |
| TypeScript transpile | 4,508,209 → 9,801,987 | 42,113 | 46,351,440 |

Promoted batch-cache occupancy is zero, but code moved into the initial Module;
this is **not** a claim of those bytes saved from RSS. The JSON `cache_code_bytes` field is `Module::image_range`: compiled image
bytes including code, data and debug information. It excludes other Module/engine
allocations, compiler memory, initial/runtime Modules and allocator capacity. Supplemental `/proc` samples cover whole processes running both
policies, including compilation; they cannot isolate a resident-memory delta.
Sampled whole-process HWM was 645 MiB for an extra base.js run, 2,692–2,701
MiB for two Mandreel runs and 1,370–1,456 MiB for three TypeScript runs. These
include both policies and their preparation in each process; no total-memory
reduction is claimed.

Promotion was chosen over a new frontend artifact cache because the trained
path eliminates all batch requests, not only translation, and requires no new
placement/name-dependent artifact lifecycle. A frontend cache was not implemented
or benchmarked. It remains useful if hosts cannot prepare a new initial unit,
or for unstable execution paths, but would need independently validated source,
runtime, canonical-name and placement identities and bounded persistence.

Reproduce after building the release example in a worktree-private release
target (the merge gate uses the same release profile):

```sh
CARGO_TARGET_DIR="$PWD/target/release-candidate" scripts/cargo.sh build --release --example lazy_promotion
python3 scripts/bench-lazy-promotion.py \
  --binary target/release-candidate/release/examples/lazy_promotion \
  --output target/lazy-selection-measurements --cpus 8,9 --repetitions 3
```

## Validation

Focused tests cover empty/arbitrary/all/out-of-range script selections, original
execution order and shared state, prefix compatibility, descriptor transport,
source/profile/native identities, profile serialization and merging, source
edits/reordering, unvisited scripts, nested closures, reflection, eval/Function,
record draining, recording after native hits, empty/reversed persisted ranges,
and bitsets beyond 128 batches.
The final validation receipts and performance gate are in the data file.

Final code is `885bec3c` (report-only commits follow it). The required selected
Rust targets pass **313 tests**, with 14 intentional library ignores; JS
regressions pass **560/560** in default and unoptimized variants. The shipping,
unoptimized and optimized forced-lazy samples each pass **559/559**. Forced-lazy
`language/eval-code` plus `built-ins/Function` passes **1,339/1,347**, with zero
regressions against `/data/ferro-agents/trunk-status.json`; the eight failures
already fail there. Shipping measurements were recorded only with
`scripts/test262-progress.py record`; unoptimized results are kept separately.

The base release was built from a `git archive 23d458bc` inside this worktree,
with a private `target/release-base`; candidate releases use a separate private
`target/release-candidate`. Release Zoo measurement on CPUs 12,13 passes with
**ten score repetitions, 5% score budgets and a 15% compile budget**. All seven
Wasm SHA-256s match the base, all output sizes are unchanged, runtime instruction
changes are below 0.01%, and compile instruction growth is below 0.1%. Several
prior runs failed wall-score checks while retaining identical output and
instruction counts; the complete records are retained rather than hidden.
These noisy wall scores are not evidence of a code speedup. No gate scripts or
budgets were relaxed. The exact requested `--repetitions 1 --cpus 12,13` command
also passed on the final binaries (`target/lazy-selection-handoff-perf-retry3.json`);
timing-only failed attempts and the passing stricter run are retained in the data.

`git merge test262/trunk` was performed before the final gates; the ref remains
the base `23d458bc`, so every merge check was already up to date.
`scripts/agents.py check --path .` and `git diff --check` pass. Bowser integration
must carry the indexed fields/profile through its worker request and cache key,
prepare the promoted initial native unit, and retain it for later visits; those
read-only Bowser files were not changed.
