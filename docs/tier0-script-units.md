# Tiered independent and linked classic scripts

Lane `agent/tier0-units`, starting at `abb72232`, integrates
`agent/tier0-phase1` first at `df7abc8a`, then at `6f64efe1`
(background tier-up checkpoint) before final combined validation at `c525d8b2`.
The final `test262/trunk` merge at `4f319c1c` adds only matrix records/docs.
Tiering remains
opt-in. The background-promotion lane is separate.

Independent and stateful lazy script snapshots now place bytecode, preserve
interpreted Scope layouts for native children/promotion, initialize native
creation helpers, and bind a fresh lazy namespace when linked. Each initial
page script can use the same API as a later-loaded classic script. An empty
initial page unit supplies the existing realm and linked-entry runner.

## Bowser call sequence

Keep the existing runtime, dynamic state and page instance. Assign each classic
script its stable logical source-list index, in document execution order. Use
this path for initial scripts as well as later classics:

```rust,ignore
let policy = ferroscript::lazy::LazyOptions {
    tier_threshold: Some(10_000),
    batch_bytes: 1,
    ..Default::default()
};
// Prepare/cache an empty page shell once for this runtime/configuration.
let shell = ferroscript::browser::page::compile_with_options(&[], &policy)?;
// Per realm: instantiate shell.runtime + shell.unit, enable_dynamic, PAGE_START.
let snapshot = embedding::LazyScriptSnapshot::independent(
    Variant::Browser, javascript_options, owned_source, script_index, policy.clone());
// Or, from the realm thread:
let snapshot = embedding::snapshot_independent_lazy_script_unit(
    &mut store, &source, script_index, &policy)?;
let key_material = snapshot.cache_key_material()?;
let unit = embedding::compile_lazy_script_snapshot(&snapshot)?; // worker
let module = units::quick_module(&engine, &unit.unit.wasm)?;
let metadata = unit.link_metadata()?; // cache with exact Wasm/native/source
let entry = embedding::link_lazy_script_unit(&mut store, &unit, &module)?;
let failed = page.get_typed_func::<Option<wasmtime::Func>, i32>(
    &mut store, units::PAGE_LINKED)?.call(&mut store, Some(entry))?;
```

On a cache hit use `LazyScriptUnit::restore(wasm, &metadata, exact_source)` and
`link_lazy_script_unit`. Retain the exact unit Wasm with the native Module:
restoration reads relocation/name custom sections from those bytes; supplying
empty Wasm with a native-only Module is insufficient. Cache identity also includes origin, compiler/runtime
build and native-engine compatibility. Positive-tier independent snapshot keys
use `tier0-script-v3`; old positive-tier artifacts without bytecode placement
are rejected on restore and must be recompiled. Ordinary lazy/eager keys and
non-tiered Wasm remain unchanged. Do not route tiered scripts through the eager
`snapshot_independent_script_unit` / `compile_script_unit` / `link_script_unit`
functions: their lazy counterparts carry the descriptors and tier policy.

Initial page execution/HTML scheduling remains the host's responsibility. Link
all known scripts in advance or link immediately before executing each one;
declaration instantiation still happens when that script executes. Use the
existing `PAGE_LINKED` runner and its microtask/error handling. No second initial
page unit should be instantiated over an already initialized realm. Keep the
existing Host native-cache/promotion hooks; this lane does not make tier-up
compilation asynchronous by itself. The merged background API is documented in
[tier0-background-tierup.md](tier0-background-tierup.md): enable it after dynamic
initialization, drain requests between turns, compile on bounded workers, then
install or cancel on the page thread. The Browser regression now combines both
APIs, installs requests from distinct linked namespaces, links another tiered
script, and calls the previously installed bodies again.

## Placement and cost model

Compilation records raw-data relocation positions while emitting bytecode,
Scope-key/layout tables, native helper records and source descriptors. A private
Wasm custom section carries relative positions, tag masks and code-index kinds.
Linking copies the unit's data once through the existing linker and patches that
fresh Store copy. It resolves canonical names using the existing indexed name
lookup, relocates jumps/strings/layout pointers, preserves cleanup/site tag bits,
and rebases code-table indices. A separate compact name-use section retains
string-value versus canonical-key evidence hidden by bytecode and outlined
records. This preserves the existing map-local interning guard and lets pure
string values keep their string-key fallback across script boundaries. No bytecode decoding or per-operation host call
is added. Creation helpers and class recipes retain sharing within a unit;
Function objects, mutable captures, source descriptors and property cells retain
their existing per-site semantics. Indexed creator code cells serialize directly
into data, avoiding a native store instruction for every helper on every link.

The interpreter's existing constant-time directory lookup stays unchanged. The
host borrows an initial unit's directory until the first linked tiered unit,
then grows a separate directory geometrically. Installed initial/linked records
and non-tiered namespace gaps survive growth. The first allocation is one 64-KiB
page, then powers of two; old linear regions cannot shrink, but their aggregate
capacity is bounded by the current grown capacity. Data/code/directory lifetime
is the Store's. There is no additional process cache, queue, Function wrapper or
per-call allocation.

Compiler relocation vectors die with the compiler module. A cached LazyScriptUnit
keeps only a byte range into its existing immutable Wasm for relocation records,
without a decoded relocation-table allocation; host cache bounds
still apply. Metadata transport uses Postcard's bulk byte-buffer path. Its bytes remain
compatible with the previous sequence encoding; restoring borrows both nested
records and copies the final owned data once. This avoids byte-at-a-time growth
and temporary nested buffer copies. Existing metadata readers still work.
Linking retains the existing per-Store bound Program/free-name
metadata and source pins. Bytecode and property cells remain live after promotion.
Serialized native images, Wasm/data and guest linear copies overlap conceptually
and must not be summed as independent resident allocations. No resident-memory
improvement is inferred from code-size or allocation counts.

## Checkpoint evidence

The initial-unit corpus passes all 692 cases across both compiler configurations
at infinity and 2. Infinity records 4,808,292 interpreter entries and zero
compilations; threshold 2 records 6,801 entries and 3,215 compilations. The
additional independent corpus exposes two inherited classic-linker `with`
failures in each configuration: `with-statement-proxy.js` skips the observable
`has` trap for `typeof absent`, and `with-statement.js` resolves a var initializer
reference after deleting the property. Both reproduce with the same error under
ordinary lazy independent units with tiering off: 688 passing cases and four
unchanged failures across the two compiler configurations, at each threshold.
The diagnostic rechecks those
exact errors against off rather than treating them as tiering passes. No native
`with` rewrite or default-output change is introduced in this lane.

The shipping off/2 and unoptimized-2 Test262 selection covers global code,
function code/declarations, let/const and class methods. All three pass all
1,767 variants. Full counts, hashes, source-cold/changed-inline measurements and
final Zoo results are recorded in the
[checkpoint receipt](benchmarks/tier0-script-units-2026-11-05.json). All ten host
embedding tests pass, including restored artifacts in different realms and
thresholds infinity/2/1000. The exact-output linked/background JS fixtures also
pass with tiering off in both variants. All seven default-off Wasm sizes and
hashes match the integration baseline byte for byte; the release perf gate is
therefore skipped under the user's waiver. Scratch and logs
live in `target/tier0-units/`.

Reproduction (build through the agent wrapper, as required by AGENTS.md):

```sh
FERROSCRIPT_TIER_THRESHOLD=inf scripts/agent-cargo.sh test --lib -- js_corpus --ignored --nocapture
FERROSCRIPT_TIER_THRESHOLD=2 scripts/agent-cargo.sh test --lib -- js_corpus --ignored --nocapture
scripts/agent-cargo.sh test --lib -- embedding::independent_tests --nocapture
python3 bench/tier0/units.py --probe target/release/examples/tier0_units \
  --work target/tier0-units/replay --cpu 10 --repetitions 3
```

The replay compares an always-recompiled combined tiered unit to separate
shim/base/inline units in two fresh realms. Only the inline source changes.
Per-unit native text, serialized image, external data, bytecode and relocation
sizes are separate fields. Runtime/fixed-engine preparation is outside the
counter window. Cold frontend/native work and warm cache hits are explicit.
This is a script/embedding replay with the inert shim, not a Bowser application
navigation or a network/DOM timing claim.

## Measured checkpoint and remaining work

CPU 10, one compiler thread, three serial repetitions, threshold 10,000, shared
runtime and all fixed engines cached. Medians below count source preparation,
native compilation, linking and execution. The independent cold path includes
metadata serialization/restoration; combined uses its existing registered
Program path. Counters are the primary comparison; shared-host wall times vary.

| Configuration / visit | Combined instructions | Independent instructions | Change | Combined / independent seconds |
| --- | ---: | ---: | ---: | ---: |
| Full, cold | 15.140G | 16.483G | +8.87% | 2.861 / 2.978 |
| Full, only inline changed | 15.151G | 0.283G | -98.13% | 2.740 / 0.039 |
| Quick, cold | 13.814G | 15.155G | +9.71% | 2.660 / 2.704 |
| Quick, only inline changed | 13.818G | 0.340G | -97.54% | 2.442 / 0.041 |

No functions promote in this replay. The separate existing cold-load gate
(shim + base + workload check, including one promotion) remains within the
14.8G/13.6G budgets: **14.785G full, 13.529G quick**, with medians 2.186/1.911 s.
These counter windows differ from the cache-transport replay above.

Per-script cold medians in milliseconds. Frontend/native/link timers exclude
the metadata roundtrip and size diagnostics; visit totals above include them.

| Script | Full frontend / native / link / execute | Quick frontend / native / link / execute |
| --- | ---: | ---: |
| dom-shim.js | 19.731 / 27.913 / 0.243 / 0.252 | 16.226 / 17.390 / 0.179 / 0.168 |
| base.js | 2084.049 / 754.870 / 14.255 / 11.289 | 2038.655 / 533.490 / 15.991 / 14.394 |
| changed inline | 3.268 / 2.629 / 0.040 / 0.013 | 3.443 / 2.281 / 0.052 / 0.015 |

Per-unit sizes, bytes; bytecode means logical headers/opcodes, with directory
and external data reported separately. The data region also contains auxiliary
tables and padding. Native text is full/quick; serialized image is not resident
memory. Combined image includes embedded data whereas independent data is external.

| Unit | Bytecode | Directory | External data | Wasm | Native text full / quick | Image full / quick |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| dom-shim.js | 7,016 | 596 | 17,752 | 57,495 | 61,440 / 69,632 | 115,264 / 123,512 |
| base.js | 8,099,847 | 61,804 | 9,555,284 | 4,465,750 | 1,548,288 / 1,728,512 | 2,756,152 / 3,047,400 |
| inline | 44 | 4 | 220 | 3,676 | 8,192 / 8,192 | 21,400 / 21,448 |
| combined | 8,106,907 | 62,404 | embedded | 10,616,839 | 1,556,480 / 1,736,704 | 12,746,536 / 13,041,880 |

The six Zoo instruction deltas at threshold 2 versus eager after warmup are
raytrace -0.145%, richards +4.408%, navier-stokes +0.037%, deltablue +2.463%,
splay +1.086%, crypto +0.027%; all satisfy 5%. All measured windows have zero
interpreter entries and zero compilations. These are steady instruction checks,
not the default-off release perf gate.

The final allocation/copy review removed the retained decoded relocation copy
(3,489,320 bytes for base), reused immutable Wasm, and changed byte-at-a-time
metadata transport to bulk bytes with borrowed nested decoding. A legacy-wire
test measures base data decode capacity shrinking from 16,777,216 to exactly
9,555,284 bytes. The earlier three-repeat experiment saved approximately 0.54G
cold independent instructions with bulk transport. Its absolute totals predate
the final name-use evidence/background merge and are separately labeled in the
receipt. Final mixed compilation/two-realm peak RSS is 439.5–440.3 MiB full and
430.8–431.5 MiB quick for independent mode; this does not establish steady memory.
Actual host layouts are WatModule 832, LazyScriptUnit 256, Program 184 bytes;
DynamicState is 712 bytes in the test build, including background queue and
diagnostic fields. Unit work changes no Function/frame layout or shared runtime
Wasm. The background lane's fixed runtime cost belongs to its own receipt.

This checkpoint establishes the cache/linking behavior and warm benefit. Cold
independent preparation remains about 9% above combined and is the next-session
performance task. Profile the residual frontend/native/transport work before
choosing a broader change. Base still carries 3.49MB of relocation records and
117,056 additional Wasm bytes for hidden name-use evidence. Existing per-Store
Program binding also copies immutable function/batch metadata into rebased
views; separating shared immutable metadata from free-name bindings is a
candidate to measure, not a demonstrated saving. Bytecode, source pins,
property cells and directories remain live after promotion. Host artifact caches
require embedder bounds. No new unbounded process cache or per-call allocation
was introduced. Stop here for the requested checkpoint; full threshold-matrix
validation remains the final integration gate before main.

## Guarded data-only entry modules

The no-native continuation adds a shared entry for positive-tier units whose
root and creation sites are entirely data. `LazyScriptUnit::uses_shared_entry()`
reports that guard; unsupported code retains the existing native unit path.
`units::quick_module` automatically shares the fixed entry Module. Full native
embedders should use `units::script_module(&engine, &unit.unit.wasm, true)` rather
than constructing a source-specific `Module::new` for every data-only unit.
The default `embedding::Host::compile_native` uses this entry point.

Optionally call `units::prepare_tier0_entry(&engine, &runtime, full)` alongside
shared-runtime/engine preparation. It parses no source and creates no source
compiler worker. The bounded native cache belongs to the exact Engine and
runtime interface, outside source-specific keys. Its private disk artifacts
follow the existing 48-file runtime-cache limit and executable-build retirement.
An embedder can avoid persisting duplicate native images for units reporting a
shared entry; retain each source's exact Wasm, link metadata and source pins.
The Wasm still carries the source-specific data/name/namespace relocation record.

The unit root and threshold bind through immutable imports. Completion lives in
the runtime recipe's private register window, so repeated/reentrant execution
uses independent completion storage. Linking remains before execution; source
and namespace pins and the page's completion/error/microtask runner retain their
existing lifetimes and calling conventions. Direct eval roots and unindexed
Function stubs retain their native fallback. This path does not remove native
IR lowering/capture analysis before setup encoding; the measured boundary and
remaining work are in [the no-native lane report](tier0-no-native.md).
