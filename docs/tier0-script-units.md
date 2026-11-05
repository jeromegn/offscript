# Tiered independent and linked classic scripts

Lane `agent/tier0-units`, starting at `abb72232`, integrates
`agent/tier0-phase1` (`df7abc8a`) before checkpoint validation. Tiering remains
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
`link_lazy_script_unit`. Cache identity also includes origin, compiler/runtime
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
compilation asynchronous.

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

The initial-unit corpus has 690 cases in both compiler configurations. The
additional independent corpus exposes two inherited classic-linker `with`
failures in each configuration: `with-statement-proxy.js` skips the observable
`has` trap for `typeof absent`, and `with-statement.js` resolves a var initializer
reference after deleting the property. Both reproduce with the same error under
ordinary lazy independent units with tiering off. The diagnostic rechecks those
exact errors against off rather than treating them as tiering passes. No native
`with` rewrite or default-output change is introduced in this lane.

The shipping off/2 and unoptimized-2 Test262 selection covers global code,
function code/declarations, let/const and class methods. All three pass all
1,767 variants. Full counts, hashes, source-cold/changed-inline measurements and
final Zoo results are recorded with the checkpoint receipt. Scratch and logs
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
