# Lazy linked scripts and learned batch formation

Implementation lane: `agent/lazy-linked-scripts`, based on `328ad430`.
Replays were measured at `b6414122`; the subsequent layout-order fix is inactive
without layout sessions, and final gates are repeated after it.
The [embedding contract](host-contract.md#later-loaded-lazy-classic-scripts)
contains the complete worker/cache/realm protocol and exact Bowser call sequence.
The [measurement receipt](benchmarks/lazy-linked-scripts-2026-11-04.json) includes
input hashes, every measured mode, failures, first-call traces and gate results.

## Changes

* `f34fb99b`: lazy counterparts of the stateful and independent classic-script
  snapshot/compile/link APIs; descriptor transport, store-local lazy namespaces,
  canonical free-name relocation, native cache hooks, layout recording and
  script-indexed promotion. Grow the body directory/final partial page without
  losing earlier bodies. Keep rebased descriptor blobs private raw data.
* `01338a5a`: source-bound learned batching (`BatchPolicy::Profiled` with
  `batch_profile`) and the legacy cold default. Keep size-adaptive grouping as
  an explicit experiment after it reduced requests but increased player work.
* `b6414122`: preserve the existing independent snapshot's diagnostic placement
  fields; exclude live placement/name state from the new independent lazy key.
* A final layout fix keeps canonical names sorted by address when predecessor
  hints make emission order differ; the changed-release insertion regression
  covers that invariant in addition to executing the resulting unit.
* The measurement commit adds the embedding replay, public-source fetch helper,
  traces, receipts and these notes. The corpus preparer now joins all matching
  `*-begin.js`/`*-end.js` fragments, including source-map and Uglify wrappers.

The embedding regressions exercise multiple lazy linked scripts alongside an
initial lazy program, duplicate sources, optimized/unoptimized stubs, source
reflection, captures, arity, metadata restoration, dropping artifacts and GC,
namespace/page growth, shifted canonical names/data/code tables, native Module
reuse in different Stores, stale absolute-state rejection, layout predecessors,
and source-indexed promotion/grouping. Ordinary runtime calls retain their
existing healed body path.

## Bowser integration

Use the page's existing runtime, dynamic State and linked-entry runner. Assign
later scripts stable indexes in the same logical source list as the initial
scripts. Do not instantiate another initial page unit.

```rust,ignore
use ferroscript::{embedding, lazy::{BatchPolicy, LazyOptions}};
let mut lazy = LazyOptions { batch_bytes: 1024, ..Default::default() };
// On a returning visit, after merging source-bound loaded-code hints:
lazy.batch_policy = BatchPolicy::Profiled { hot_bytes: 32768 };
lazy.batch_profile = Some(std::sync::Arc::new(previous_loaded_profile));
let snapshot = embedding::snapshot_independent_lazy_script_unit(
    &mut store, &source, script_index, &lazy)?;
let unit = embedding::compile_lazy_script_snapshot(&snapshot)?; // worker
let module = ferroscript::units::quick_module(&engine, &unit.unit.wasm)?;
let metadata = unit.link_metadata()?; // persist with native artifact
let entry = embedding::link_lazy_script_unit(&mut store, &unit, &module)?;
let failed = page.get_typed_func::<Option<wasmtime::Func>, i32>(
    &mut store, ferroscript::units::PAGE_LINKED)?.call(&mut store, Some(entry))?;
```

The worker can instead construct `LazyScriptSnapshot::independent` from owned
source with no live Store. Snapshots encode/decode for transport. A native hit
restores `LazyScriptUnit::restore(wasm, metadata, exact_source)` and still calls
`link_lazy_script_unit`. Use `snapshot.cache_key_material()` plus origin,
compiler/runtime build and engine identity; include a predecessor layout hash
when requesting layout reuse. The stateful counterpart is
`compile_lazy_script_unit` / `snapshot_lazy_script_unit`.

Keep `Host::dynamic_disk_cache()` false in Bowser and cache exact batch Wasm
through its existing `Host::compile_native(engine, wasm, full)` worker/cache.
The hook still follows translation. Enable promotion recording before execution,
merge `take_lazy_eager_profile()` at a checkpoint, and use it as `batch_profile`
next visit. Set `eager_profile` instead when intentionally moving learned code
into initial preparation. Both use script indexes and exact source hashes.
All controls and lifecycle details are in the host contract.

## Measurement method and limits

Release builds, quick native compilation, fuel-free engine, no module-wide
inlining, two Rayon threads. The replay uses real independent embedding units,
restored link metadata, `PAGE_LINKED` with a microtask checkpoint after each
script, and two fresh Stores. Initial-unit preparation is separated from first
use. A host-owned FIFO native cache has 1,024 entries and a 128-MiB image limit.
The second Store reuses prepared units and batch Modules, never guest instances.
Source-order and trained modes both use a 1-KiB target for unseen functions;
trained batches use 32 KiB for previously loaded source ranges. Training happens
in two prior source-order visits, outside the trained process's measurements.

CPU is process CPU, including completed native compiler threads. Compile CPU is
initial frontend/native CPU plus first-visit lazy translation/native CPU. RSS is
`wait4` peak for the whole process, including runtime preparation, source copies,
compiler trees, native code, both Stores and retained native cache capacity.
It is not compilation-only RSS or a sum of process peaks. Instruction counts
cover runtime preparation and both visits; first-call probes change code and
are excluded from timing comparisons. Shared-host CPU/wall samples are noisy;
all samples and instruction counts are retained in the receipt.

The home/results/watch sets are unauthenticated HTML fetched on 2026-11-04,
classic scripts in document order, followed explicitly by the logged `late,app`
and player bundles. They use the existing inert DOM shim. This is a reconstructed
embedding replay, not Bowser's actual network scheduling, DOM, layout, video,
first paint or first click. The same script exceptions occur in every mode;
their coarse global-type digests describe partial execution, not successful
page compatibility. The supplied legacy YouTube workloads and the isolated
current player complete without exceptions. All eleven tooling operations,
including async Prettier, complete with matching content digests.

The current logged sources were fetched outside the repository:

* `late,app`: 9,569,104 bytes, SHA-256
  `3f5e8c99d55773b58962821206259d1710fee3776b0f235e294338d22b38404e`.
* Player `4a1e575f/player_ias.vflset/en_US/base.js`: 3,016,573 bytes, SHA-256
  `51d819d4d2af7d16f44b6bafe8b203a9687f5ef0f44d32498c5955d5df6720e9`.

## First-use evidence and policy

The first-call probe records function IDs, script indexes, original source spans,
call order and lexical enclosure IDs/spans. In the partial page replays, home
calls 1,006 of 64,047 instrumented source functions, results 1,293 of 103,249,
and watch 1,321 of 80,166: approximately 1–2%. The current isolated player
calls 283 of its 16,104 instrumented source functions; 266 calls share its large enclosing IIFE.
Home's largest enclosures account for 412, 285 and 86 called functions. Grouping
an entire bundle's enclosing function would therefore pull in much cold code.
The receipt's ordered call arrays and enclosure maps preserve the exact probe.

Source-adaptive grouping targets 64 batches per large script, capped at 128 KiB
of adaptive byte target. It lowers cold requests, but broadly compiles neighbors
that never run. It is opt-in. The default stays source-order byte grouping.
Learned grouping reduces requests without broad cold neighborhoods: previously
loaded ranges get larger batches; unknown functions keep the original target.
A source change/reordering ignores mismatching hints. No speculative background
queue or per-call tracing is enabled in normal execution.

The cold visit without hints is still fragmented at a host's explicit 1-KiB
setting. This lane does not establish a faster universal cold policy or a
real-browser first-click improvement. A cold call-graph/creation-neighborhood
policy needs real Bowser startup traces and worker latency measurements; the
inert replay and giant common enclosure are insufficient evidence to enable it.

## Replay measurements

Two-visit instructions include preparation, cold execution and one cached visit.
CPU and RSS are individual shared-host samples; the receipt retains every mode.

| Replay | First-use batches, source → trained | Instructions G, eager / source / trained | Cached ms, source → trained |
| --- | ---: | ---: | ---: |
| Legacy player | 77 → 6 | 190.7 / 100.1 / 95.4 | 737 → 401 |
| Legacy watch set | 93 → 10 | 188.5 / 104.2 / 98.7 | 505 → 413 |
| Current player | 112 → 7 | 172.8 / 71.3 / 64.4 | 1561 → 672 |
| Home (partial) | 356 → 27 | 596.9 / 256.4 / 235.2 | 2522 → 1313 |
| Results (partial) | 468 → 37 | 939.3 / 386.7 / 358.4 | 4189 → 1505 |
| Watch (partial) | 473 → 35 | 748.0 / 307.8 / 279.2 | 3240 → 1281 |

| Replay | Compile CPU s, eager / source / trained | Peak MiB, eager / source / trained |
| --- | ---: | ---: |
| Legacy player | 25.50 / 12.38 / 10.12 | 1471 / 740 / 731 |
| Legacy watch set | 21.60 / 10.34 / 10.95 | 1511 / 744 / 732 |
| Current player | 29.00 / 9.24 / 7.60 | 1480 / 683 / 649 |
| Home (partial) | 74.60 / 26.74 / 34.80 | 2926 / 1463 / 1414 |
| Results (partial) | 179.51 / 67.84 / 43.26 | 3655 / 1733 / 1780 |
| Watch (partial) | 104.07 / 35.40 / 25.35 | 3140 / 1477 / 1423 |

Preparation CPU varied substantially in the broad matrix (notably home). Three
additional sequential home pairs, with this lane's other gates/replays stopped,
had source-order compile CPU 20.96–21.82 s and trained 19.25–20.37 s. Their
medians are 21.38 → 19.82 s (−7.3%); request counts remain exactly 356 → 27.
This resolves the reversed CPU sample above without discarding it.

All tooling content digests agree in all four modes and both Stores:

| Workload | First-use batches, source → trained | Instructions G, source → trained | Digest |
| --- | ---: | ---: | --- |
| acorn | 98 → 7 | 46.02 → 40.72 | `input=285315 nodes=32677 tokens=44606 comments=1775 ast=a7694927 tok=7ef8d44f` |
| babel-parser | 113 → 8 | 56.17 → 49.92 | `input=285315 nodes=35369 tokens=46381 comments=1775 ast=29454aad tok=caad2bc4` |
| csso | 83 → 6 | 54.73 → 49.63 | `in=281045 out=228694 hash=6630aa01` |
| esprima | 16 → 7 | 45.59 → 45.09 | `input=285315 nodes=34452 tokens=44605 comments=1775 ast=1da9d82c tok=b9cf3cfa` |
| marked | 22 → 3 | 29.28 → 27.99 | `in=96642 out=119834 hash=cfba8972` |
| postcss | 48 → 18 | 35.54 → 33.77 | `in=281045 out=283083 rules=2562 decls=5542 atrules=115 comments=13 cloned=64 hash=ddfd25d5` |
| prettier | 186 → 12 | 81.17 → 69.89 | `in=80391 out=82070 hash=9c4e61e5` |
| source-map | 14 → 5 | 37.91 → 37.29 | `mappings=17859 out=134755 map=e7105fbe lookups=5953 lookupHash=3deafc16` |
| terser | 203 → 17 | 67.14 → 56.63 | `in=80391 out=24602 hash=50fffe34` |
| typescript-transpile | 497 → 38 | 207.41 → 181.46 | `in=44619 out=39694 diagnostics=0 hash=f3d76992 ts=5.9.3` |
| uglify | 223 → 20 | 89.57 → 77.72 | `in=80391 out=24247 hash=b5a2c8be` |

The current player completes with `object,object,object,undefined`. The supplied
legacy watch set completes with `object,object,object,object`. The reconstructed
HTML sets have the same global-type digest and the same per-script failures in
every mode; no full-page semantic success is claimed for them.

For the logged 9.6-MB `late,app` in the home replay, eager frontend/native CPU
is 20.73/25.48 s versus lazy 6.73/8.23 s. Its first statement is reached in
34.08 s eager versus 11.16 s lazy in that sample. Whole-set peak falls from
2,926 to 1,463 MiB. It still throws the recorded DOM-shim exception; these are
compilation/partial-execution measurements. The initial top-level/class code,
whole-source parsing and scope checking remain substantial.

Size-only adaptive grouping reduced the current player's requests from 112 to
28 but increased two-visit instructions from 71.30 G to 122.64 G and cached
time from 1.56 s to 4.32 s. Trained grouping uses 7 requests, 64.38 G and 0.67 s.
The remaining cold-policy problem is explicit rather than hidden by compile
counts alone.


## Ownership and remaining costs

The initial Program root remains in the runtime. Each later script pins a
separate Program in the Store's ordered lazy-ID ranges. Lookup is logarithmic
in linked-script count. Descriptors are pinned before any entry can execute and
leave with the Store. Script units/batches remain permanent code for that Store;
there is no new process-global cache, background queue or extra guest Scope root.
The directory materializes sparse body pages, and body records remain code/flag
integers in the indexed configuration. Ordinary calls heal and bypass the hook.

Program layout remains 176 bytes; `LazyOptions` grows from 48 to 80 bytes on this
64-bit build. The embedding State adds 40 bytes of uncapped totals and the dynamic
State a 24-byte script-range Vec. Enabled promotion retains one bit per batch
per script, independent of the 128-detail telemetry limit. Disabling/draining
has the documented release/reset behavior; disabled profiling reads no CPU clocks.
Source bytes are shared through registered source owners, including rebinding.

Linking currently materializes Store-specific descriptor tables to rebind free
names; function records and batch lists are copied along with them. Sharing the
immutable record/list portions would reduce per-page metadata, but was not
introduced alongside the new placement contract. Worker snapshots also own the
source, and independent compilation clones its request to set virtual placement.
These are bounded-to-the-unit/Store copies, included in measured peaks, not
claims of optimal resident memory. A host should bound cached metadata, profiles,
layout records and native artifacts by bytes/count/age and origin. Canonical
names, script-unit linear data and code-table slots retain the existing Store
lifetime. Many unique classic scripts still grow that Store.

Layout records guide virtual strings, literals, environment and code numbering;
all code is compiled from current source. Lazy source descriptors remain private
and fresh; independent property-site blocks currently receive no predecessor
placement reuse. There is no lazy frontend-artifact cache, so native hits still
pay translation. Source parsing/scope checking, eager top-level/class code and
native preparation remain significant for large scripts. Use the measured
request counts/instructions before selecting larger cold batches.

## Reproduction and gates

Prepare complete scripts with `scripts/prepare-independent-corpus.py`; fetch
optional current public page sets with `scripts/fetch-lazy-youtube.py` (outside
git). Run `scripts/bench-lazy-linked.py --binary RELEASE_EXAMPLE --output DIR
--parts MANIFEST...`; `--probe` additionally records the separate eager first-call
trace. The archived input hashes identify the exact measured HTML snapshots;
refetching a page can produce different inputs. Raw local inputs remain under
`/tmp/ferro-lazy-youtube`, assembled manifests under `target/lazy-corpus`, and
replays under `target/lazy-measure/checkpoint-*`.

`git merge test262/trunk` was run before the final gate and returned already up
to date at `328ad430`. The required both-configuration command passes: 299 library
tests (15 intentionally ignored), 586 JS variants, pipeline 9, retained 6,
buffers 5, modules 20, CLI 12 and benchmark 4. Shipping, unoptimized and forced-lazy
stratified samples each pass 559/559 variants. Forced shipping
`language/eval-code` and `built-ins/Function` pass 1,339/1,347, with the same eight
failures as `/data/ferro-agents/trunk-status.json`; no passing trunk variant
regresses. Branch/diff checks pass. Shipping progress was recorded using
`test262-progress.py record`, without editing frozen ledgers or gate code.

Release CLIs are in separate `target/release-base` and
`target/release-candidate` directories inside this worktree. Builds used
`agent-cargo.sh rustc --release --target-dir ...` under the host-wide build lock
and systemd memory/CPU limits, because the script's `build` path fixes the
`test262` profile. No `RUSTC_WRAPPER`/`CARGO_TARGET_DIR` override was made.

The final release comparison at `242ce52c` passes without budget waivers:

```sh
python3 scripts/perf-gate.py \
  --ferro target/release-candidate/release/ferroscript \
  --reference target/release-base/release/ferroscript \
  --cpus 12,13 --repetitions 1 --compiles 7 \
  --score-budget 0.05 --identical-score-budget 0.05 --compile-budget 0.15 \
  --output target/lazy-perf-final-2.json
```

Worst score change **−2.49%**, largest compile CPU growth **+2.37%**, output
size growth **0**. All seven Wasm SHA-256 hashes equal the reference. Runtime
instruction changes range from −0.01405% to +0.00087%; compile instructions
fall 0.12–0.15%. String-append scaling is 3.99950. No runtime throughput
improvement is claimed for these instruction differences.

The exact requested default-budget command also passed in the earlier
comparisons. The receipt retains every attempt: wall-clock outliers failed the
stricter 5% score/15% compile-time limits in several runs despite identical
modules and nearly unchanged runtime instructions. The first final-source run
cleared every score threshold but minimal compile CPU was +15.40%; the repeated
paired run above clears all limits. Seven compile samples reduce that noisy
minimum; runtime repetitions remain one as requested.

Final release CLI SHA-256:
`701905816ba7cbbd78f2aa165562f7c262056be40e8bf01f5986eaeb98350110`.
Reference release CLI SHA-256:
`b69c11eeca5e3b4de9b7907d966630d40a19f4d6298882603243a070cb2c5e6b`.
