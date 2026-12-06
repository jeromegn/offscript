# Precompiled lane handoff

Base: `df5ef1e9`, merged from `test262/trunk` at session start. This session
completes compressed single-file distributions and startup warm-up. See
[packaging and API instructions](precompiled-runtime.md).

## Implementation

- `embed-precompiled-runtimes`: individual zstd level-19 artifacts stream into
  atomic private-cache publications, then map from verified files. Subsequent
  processes map those files without decompression. Cacheless hosts get one
  diagnostic and temporary in-memory decoding. External packages still map
  directly, with no consumer writes/copies into the private cache.
- Default embedded profiles: `cli,bowser`; select with
  `OFFSCRIPT_PRECOMPILE_CONFIGS`. Public `engine_profile(Profile::Browser)`
  matches the Bowser preset. `scripts/build-embedded.sh` bootstraps and builds
  the final CLI; downstream Cargo instructions are documented.
- Tiny compatibility probes avoid decompressing large artifacts for the wrong
  configuration. Match metadata shares immutable values, is bounded to eight
  engine hashes and retains no Engine/Module roots. Index cache names include
  their content hash, so changing profiles cannot reuse a stale index.
- `runtime::precompile` warms the normal private cache: runtime, full/quick
  entries, shell and all optional engines. Reports compiled/skipped/restored
  names. One artifact at a time; Engine settings govern compiler parallelism.
- `runtime::is_precompiled` and ready warm-up calls use a bounded receipt and
  existence/permission checks, without native deserialization/compiler work.
  Receipt-free ordinary caches use bounded directory/template discovery.
- Warm-up shares runtime/shell/entry publication locks with page loads. Optional
  engines use one publication lock per engine, preserving unrelated-engine
  concurrency. Warm-up calls serialize. Locks coordinate threads, not processes.
- Cold warm-up reuses its compiler view when producing the shell instead of
  restoring another full view on a nested pool worker. Ordinary cache-hit paths
  return before these cold paths. Runtime Wasm/unit formats are unchanged.
- Private-cache eviction remains 48 runtime files. Receipts check native,
  metadata and template files; eviction invalidates readiness. Large target sets
  can exceed that bound and return an error. No new unbounded roots or pools.

## Measurements

CPU 14 held with the host measurement lock; workload pinned there, sampler on
CPU 0. Three runs, empty private caches for cold cases, one compiler/Rayon thread.
Release means O3/thin LTO, including dependencies. No OS page-cache drop.
RSS is process peak; private/dirty are 2-ms sampled peaks (lower bounds), including
unshared file-backed pages. Wall time remained noisy on this shared host.
`examples/precompile_startup.rs` opens an all-engine realm; these include process
startup, runtime preparation and execution, rather than just native mapping.

| First launch | Wall ms | RSS MiB | Private MiB | Private dirty MiB |
| --- | ---: | ---: | ---: | ---: |
| CLI, compile | 5,586 | 298.9 | 296.2 | 263.7 |
| CLI, external directory | 74.9 | 33.6 | 27.0 | 4.1 |
| CLI, embedded/extract | 109.4 | 45.3 | 42.3 | 19.7 |
| Bowser, compile | 5,439 | 259.0 | 257.0 | 222.3 |
| Bowser, external directory | 21.5 | 33.3 | 28.6 | 4.4 |
| Bowser, embedded/extract | 49.1 | 43.6 | 40.3 | 19.2 |

After extraction, external/embedded wall medians were 46.8/50.3 ms (CLI) and
18.6/21.3 ms (Bowser); RSS was 28.8/30.4 MiB and 28.5/28.7 MiB respectively.
Minor faults were 2,024/2,045 and 2,008/2,022: no second decompression-sized fault
burst. Small RSS differences are below the host's 3 MiB noise floor.

Same-profile binary sizes: release CLI 86,294,216 bytes without embedding and
93,927,232 with both profiles: **+7.28 MiB**. O2 comparison: both profiles
**+7.26 MiB**, Bowser only **+3.69 MiB**; Bowser's compressed payload is
3,702,552 bytes. The old uncompressed CLI-only feature added 17.65 MiB.
Bowser-only build/run and profile switching passed; the switch created a distinct
cached index and compiled zero optional-engine artifacts.

Latest cold warm-up and page timeline, after the view-reuse/per-engine-lock fixes:

| Config | Pure warm-up s / RSS MiB | Ready call us | Base page wait without/with warm-up s | Page RSS without/with MiB |
| --- | ---: | ---: | ---: | ---: |
| CLI | 6.589 / 299.8 | 50 | 5.715 / 5.030 | 307.2 / 349.7 |
| Bowser | 4.207 / 258.6 | 46 | 4.879 / 4.499 | 276.3 / 321.2 |

The page opens 500 ms after launch: dom-shim + base.js + benchmark check, using
this example's lazy-program API. Warm-up compiles all optional engines, whereas
this page does not use all of them. It starts work earlier but increases peak
memory/concurrent work; it does not remove cold compilation. The all-engine mini
realm waited 5.401/5.099 s (CLI) and 4.710/5.317 s (Bowser), without/with warm-up:
background warm-up is not a universal page-latency win on one CPU. Prefer shipped
artifacts; ready calls compile/deserialize nothing. Embedded API warm-up compiled
zero native artifacts for both matching presets.

Two simultaneous warmed CLI processes, common cache (KiB per process):

| Native mappings | External | Embedded/extracted |
| --- | ---: | ---: |
| RSS | 8,776 / 9,156 | 8,624 / 8,944 |
| PSS | 4,420 / 4,800 | 4,342 / 4,662 |
| shared file-backed | 8,712 each | 8,564 each |
| anonymous native | 60 each | 60 each |

External pages were Shared_Clean; newly extracted files were Shared_Dirty until
writeback. This is shared file-cache dirtiness, not anonymous executable memory.
Total anonymous memory was 6,284/6,536 KiB external, 6,280/7,116 KiB embedded.

Required warm comparisons used `/data/ferro-agents/probes/*-main`; the symlinks
advanced to `72d20271` during this session, newer than this lane's base. Matching
release profiles: base preparation 0.9014G/0.9197G instructions (main/candidate),
RSS 63.2/61.9 MiB; TypeScript 1.3556G/1.3827G, RSS 86.6/85.7 MiB. The roughly 2%
instruction gap includes newer main work; do not attribute it to packaging.
`vs-quickjs.py` (3 runs): base preparation 0.153/0.176 s, TypeScript 0.362/0.364 s,
page 0.186/0.195 s (Offscript/QuickJS); RSS 62.0/34.9, 85.3/66.2, 64.8/35.1 MiB.
The existing warm-memory gap remains. Initial O2-vs-release comparisons and
sampler-on-workload-CPU timings were discarded.

## Checks and remaining costs

- Focused unit tests pass with/without embedding: both profile round trips, all
  optional engines/entries, rejected config/header/permissions/symlinks, bounded
  indexes, warm-up/page races, exactly one compile per artifact, ready calls,
  receipt-free discovery and eviction/recovery. Fixtures recognize omitted
  profiles as intentional fallback cases. Filtered `tier0-eval-expressions.js`
  passed encode-checked threshold 2 and independent linking at inf.
- Test262: `built-ins/RegExp/prototype/test` and
  `built-ins/String/prototype/normalize`: 118/118 variants unoptimized and
  optimized, including a final optimized rerun. No runner/gate/progress edits.
- Fuel-mismatched embedded config falls back and returns correct engine results;
  cacheless embedded execution returns the same results with one diagnostic.
- Readiness is an existence/security hint; normal loads validate native contents.
  Explicit API imports can serialize package/in-process modules into the ordinary
  cache namespace. Native compilation retains its existing bounded compiler-view
  and allocator costs. Custom serialized engine-config input is not implemented;
  custom hosts use the packaging API with their exact Engine.

Next: integrator lane-check/merge gates, then Bowser packages its selected preset
or uses an external directory with its exact custom configuration. Full checkpoint
corpora/gates were deliberately left to the integrator.
