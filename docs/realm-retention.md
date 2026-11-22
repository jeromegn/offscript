# Realm retention in linked units

Baseline: main `f3e4ee38`. The Browser reproduction creates the child inside a
RootScope, runs directly linked code, restores the parent, closes all temporary
roots, finishes tier-up work and collects. Empty realms, plain data, declarations,
closures, accessors, called functions and a global const collect in isolation.
The constructor-only and combined native cases retain two realms. All nine
interpreter-only and threshold-two cases return to one Realm.

The test-only caller invokes `Store::gc_retaining_paths(type_id, names)` after
collection. This diagnostic performs breadth-first traversal of the collector's
actual root sources: every instance's globals/tables/passive elements, host roots,
pending exception, stacks, continuation payloads and the current job's
temporarily kept WeakRef targets. It reads traced GC layouts,
including private author-object wrapper edges, without executing guest code,
creating guest roots or collecting. It reports one shortest path per matching
object. Repeating after removing the first edge reveals independent paths.
Optional module/global-name metadata labels non-exported globals; unknown fields
are identified by concrete engine type id and field/element index. There is no
bookkeeping or tracing until the diagnostic API is explicitly called.

First retaining path, printed by the diagnostic (addresses and engine-local type
ids are specific to this run):

```text
instance InstanceId(3).fs_new_site_bowser_unit_404[0]
 -> type 54.field[0]
 -> type 53.field[0]
 -> type 49.field[0]
 -> type 49.field[1]
 -> type 30.element[0]
 -> type 84 @ 0x5d268
```

The fields are NewSite.constructor → Function.scope → Scope.parent →
Scope.entries → the realm sentinel's entry → Realm. The ordinary parent root is
`instance InstanceId(1).global/fs_realm[0]`.

The existing dynamic release pass covers eval/Function units, not all embedder
script links. It runs after a weighted amount of new dynamic code and clears
idle units' NewSite globals before its collection/census. It cannot prevent this
retention in a browser that links ordinary script units and then collects.

Raw reproduction: `target/realm-retention/repro-before.log`. The baseline release
binary is preserved at `target/realm-retention/baseline`.

## Native cache globals

Native unit NewSite roots are now explicitly registered as disposable caches
with their owning Wasmtime instance. Before each collection, Wasmtime nulls
these roots, cached global Property/const references, and resets the per-name
validity words. The cache hit code and emitted function bodies are unchanged.
A value already loaded into a Wasm local remains an ordinary stack-map root.
The registry contains indices and scalar reset values, never GC values; releasing
an instance unregisters its group before its slot can be reused. Dropping host
roots and collecting is enough for this case; there is no new retirement call.
The reproduction passes all 27 cases after this fix.

## Independent runtime cache roots

The subsequent probes found three more shortest paths. Engine-local type ids
below are from their respective runs; field names in parentheses explain them.

```text
instance InstanceId(1).global/fs_holder_refs[0]
 -> type 60.element[586]
 -> type 48.field[7] (Object.own_prototype)
 -> type 48.field[6] (Object.values)
 -> type 30.element[0]
 -> type 53.field[0] (Function.scope)
 -> type 49.field[0] (Scope.parent)
 -> type 49.field[1] (Scope.entries)
 -> type 30.element[0] -> type 84 @ 0x5d350

instance InstanceId(1).global[1364][0]
 -> NewSite.constructor -> Function.scope -> Scope.parent
 -> Scope.entries -> realm sentinel -> Realm

instance InstanceId(1).global/fs_global_read_properties[0]
 -> type 38.element[360]
 -> type 18.field[0] (Property.value)
 -> type 53.field[0] -> type 49.field[0] -> type 49.field[1]
 -> type 30.element[0] -> type 84 @ 0x5c650
```

The first is a parent reader's cached holder six prototypes down a child's
object chain. The second is a runtime/prelude constructor site populated by
`Promise.resolve.call(ForeignPromise, undefined)` with a foreign ordinary base
constructor. The third is a stale Property retaining a deleted foreign function.
A runtime NewSite or Property cache copied into a dormant realm's bank also kept
its old contents alive, even after clearing the current global.

All mutable NewSite globals now have one agent-wide disposable cell, guarded by
exact constructor identity. The Property cache is agent-wide alongside its
already agent-wide linear records and epoch. Before GC, clear holder slots and
Property slots in place, and advance the Property read epoch (skipping zero).
This invalidates stale linear hit stamps. The existing null-holder fallback
refills holder slots. Registration happens on first realm creation, including
script-created realms; it does not run during ordinary single-realm startup.
There is no added load or branch on a cache hit, and no realm-switch scan.

The holder test also collects while its foreign object remains rooted, then
checks reads after refill. The escaped-function test retains and invokes a
foreign closure and a suspended generator across maintenance, then drops them;
their realm survives while genuinely reachable and collects afterwards.

## Structural feedback and primitive roots

Field-run feedback really contains structural Shapes, integer slots, counts and
state, not prototype objects or closures. Its shape chain therefore cannot reach
a Realm. However, linking identical code repeatedly used new physical site keys
and allocated duplicate feedback records. Cold recording now reuses a record
with the same source-function identity and complete ordered property-name list.
The source fingerprint is a lookup hint, not an executable cache key; exact names
and existing shape/prototype guards remain authoritative even on a collision.
The hit path is unchanged. Three scalar origin fields add 8 aligned bytes per
record (the old record had four padding bytes); there is no duplicate names array. The existing 4,096-record bound rises
by 32,768 bytes, from 1,294,352 to 1,327,120 bytes, excluding existing Shapes.

Indexed lazy code pages hold numeric code/strict bits, not functions. Once no
live Function source or frame can use an ordinary namespace, explicit
maintenance clears its slots and trims empty pages. This prevents 80–160 bytes
of otherwise permanent GC page growth per discarded realm in this workload.
Immutable native-unit strings remain instance roots until an instance can be
retired; they accounted for another 168 GC bytes per native churn round.

## Embedding maintenance contract

Existing function and trait signatures are unchanged. `ScriptUnit` gains a
public `cache_ownership: Option<ScriptUnitOwnership>` field; hosts constructing
struct literals add `cache_ownership: None` when providing real Wasm with its
original global names. Compilation
and decoding APIs fill it automatically. The new type contains
`cache_globals: Vec<(u32, Option<i32>)>` and `code_count: u32`, all scalar data.
`ScriptUnit::link_metadata` and lazy link fields append this optional ownership
to their serialized tuples. Native-only script link records advance from
`fslink2` to `fslink3`; native lazy records advance `fslazyN2` to `fslazyN3`.
Old records fail decoding and recompile; no executable cache key is weakened.

New API:

```rust
pub unsafe fn release_unused_script_units<T: Host>(
    store: &mut impl wasmtime::AsContextMut<Data = T>,
) -> anyhow::Result<usize>;
```

The result counts released instances. It includes ordinary scripts, module units and eligible native Wasm module instances.
It collects, censuses live Function code indices and source namespaces, clears
unused numeric lazy cache slots, asks Wasmtime to release unreferenced instances,
then collects their primitive constants. Live closures and suspended generators
protect their code, including lazy Functions still using the shared trampoline.
Immutable artifact Arcs do not own instantiated namespaces. Maintenance cancels
pending/dispatched tier-up tickets for dead ordinary namespaces, drops their
queue cache indexes, and treats late results as stale (`install_tier_up` returns
false). Eval and `Function` units are not touched: the dynamic reuse map can
run them again, so their namespaces, published bodies and tickets stay until
the engine's own release pass retires the unit. The host must keep polling managed completions, or finish workers, to
release completed native artifacts. The artifact/request-held regression keeps
compiler inputs alive while proving the instantiated namespaces disappear.

On frame removal, cancel document timers/listeners/host callbacks and drain or
cancel its jobs according to browser semantics; restore the surviving realm;
drop the document's host roots and **all raw Wasmtime handles obtained from
public script-unit links**. Between guest turns, optionally finish tier-up, then
call this unsafe API. Never use those raw script handles afterwards. Ordinary
JavaScript Function values may remain live and remain callable. Runtime instance
handles are unaffected. The API rejects calls with guest frames on the stack.
If only GC realm reclamation is needed, dropping roots and collecting suffices;
maintenance is needed to remove otherwise permanent unit primitive/code roots.
The API is not a general unload operation and cannot shrink canonical linear
memory or renumber function/name IDs. Unit metadata/native modules must match
trusted compiler output; ownership indices must remain unchanged when stripping
debug names. Foreign Wasm instances must not retain imports of disposed script
exports. A separate `trim_memory(..., TrimLevel::Light)` and allocator purge may
return already-unused pages; neither recycles canonical unit-data addresses.

## Churn experiment

`realm_retention_browser_churn` uses Browser runtime, 100 rounds, three linked
units per round, functions/classes, closures/accessors, Promise jobs, timer
callbacks, EventTarget listeners, repeated calls, and parent → child → parent
callbacks. Each round closes its RootScope, finishes tier-up, drains the parent
scheduler, retires safe units and collects. Runs explicitly select eager native,
interpreter-only and threshold two. The scheduler is the engine's existing host
hook, not a browser document simulation.

The controlled pre-fix run restores main's field-cache emission, disables native
cache registration and omits maintenance. Diagnostic infrastructure is retained;
it is not presented as a byte-identical release benchmark. At round 100:

| Mode | Before live Realms / live GC bytes | After live Realms / live GC bytes | After growth, rounds 10–100 |
| --- | ---: | ---: | ---: |
| native | 101 / 22,417,968 | 1 / 383,992 | 0 bytes/realm |
| interpreter | 1 / 394,600 | 1 / 384,112 | 0 bytes/realm |
| threshold 2 | 101 / 22,397,544 | 1 / 384,112 | 0 bytes/realm |

Raw logs are under `target/realm-retention/`: `churn-reference.log`,
`churn-settled.log`, `retention-artifact-worker.log`, and the final library check. The 16-byte one-time lazy
array growth between rounds one and two is stable thereafter. The GC heap's
capacity/residency is separate from these exact collector live-byte counts.

### Storage outside the collector

This fix does **not** make arbitrary repeated linking constant-space outside the
GC heap. Unit data and canonical names/code IDs use the existing append-only
Store-lifetime address space. The three units consume another 196,608 committed
linear-memory bytes per discarded realm (three 64 KiB growth increments), even
when their objects and native instance are gone. There is no current embedder
call that recycles these addresses. Code-table slots are cleared on release but
not renumbered or shrunk. Unused ordinary-script lazy Program registrations are removed by maintenance;
live source namespaces are conservatively kept, and dead ordinary worker
tickets are cancelled.
Eval-owned registrations remain under the existing dynamic release pass.
These contain source/bytecode, not GC objects.

The original release protocol kept every same-Module instance. It now frees
unused copies independently, even while another copy is active, and unregisters a Module only after its last
instance is retired, once per batch. Duplicate retirement handles reject before
mutation. A regression releases two unused copies, calls the surviving copy,
then retires it and instantiates again. Existing stack, function-reference,
host-trampoline and defined memory/table/tag checks remain conservative.
Synchronous lazy promotions now participate in ordinary script retirement too;
they previously had no ordinary-script owner in this registry. Both cold
promotions and 500 native-cache hits per warm churn run are covered.

The source-free native lazy cache was another independent missed path:
`compile_lazy` linked a cached Native Module with `wasm=None`, so the registration
at `link_unit_with_hashed_names` skipped its Property globals. The full parallel
library run printed `instance InstanceId(10).global[8][0] → Property.value →
Function.scope → Scope.parent → Scope.entries → sentinel → Realm` and retained
101 realms. The new record persists nine bytes per cache-global reset plus eight
bytes for count/code length, within its existing 64 MiB record limit. Linking
registers the scalar indices without reconstructing Wasm, AST or the compiler.
The constructor/closure/accessor probe also runs through native-only public
`encode_script_unit`/`decode_script_unit` records.

Canonical linear-data allocation and scalar host import contexts still outlive
instances. Store replacement remains their complete reclamation boundary.

The structural feedback sharing key includes its append-versus-overwrite mode.
Bytecode cells retain that mode inline; reusing a mutable record across modes
would make an old append cell apply an overwrite proof. The cross-link mode
regression exercises two identical source units with different initial shapes
and then invokes the older function. Exact initial shape, prototype and epoch
checks remain on existing hit paths; this compatibility check is cold only.

## Other ownership leads

| State | Result |
| --- | --- |
| Linked declaration/closure/getter storage | Realm scope owns it; the isolated cases collect once temporary roots close. Wasm unit constants are primitive roots, not global-scope roots. Constructor caches were the exception fixed above. |
| Direct-call feedback and published scalar cells | Linear cells contain code identities/integers, not Functions or scopes. Guarded calls pass the live Function's scope. Cached Wasm call targets retain code/vmctx, separately accounted below. |
| Lazy slots and tier-up requests | Indexed slots contain numeric code bits. Requests hold bounded Program metadata (queue limit 1–256 batches), not guest Functions. Dead ordinary tickets/cache indexes are cancelled; late results cannot install. Immutable cached artifacts do not pin namespaces. |
| Jobs, timers, event listeners | Pending callbacks are legitimate roots. The churn scheduler consumes jobs/timers and its document-owned EventTarget dies with the child. Cancelling embedder registrations is the browser's responsibility. No new queue sweep guesses which callbacks may be discarded. |
| Host unit-key map | Eval/Function cache owns native code handles and scalar keys; its existing weighted release pass removes entries. Ordinary script handles now have the explicit retirement path. |
| Host module-loaded sets | Scalar keys, no GC references; maintenance now removes dead Realm-tag partitions using a live-Realm census. A real module-import regression preserves the parent's set while five child partitions disappear. The current tag preserves the pre-record singleton too. Both loaded-key and URL partitions are pruned. |
| Stack-trace names | Scalar strings/metadata, no guest object edge. Existing source-name budget applies. They can affect attribution; this repair does not change source-URL cache keys. Text has a 64 MiB registry budget; URL names have a 4,096-entry bound, not a separate byte quota. |
| WeakMap/FinalizationRegistry | Existing collector notifications and key-owned entries do not add a hidden strong target root. Held values and callbacks are deliberately strong and can themselves retain a realm. |
| WeakRef | Its collector-owned slot is weak. The target is a strong root only through the current job or microtask checkpoint. The churn test keeps a WeakRef to a closure from each discarded realm and checks that it clears after the checkpoint and collection. See [Weak references](weak-references.md#weakref). |
| Agent-wide web host hooks | Fetch/event/clock/user-agent/timer configuration is agent-wide by design. A JavaScript callback installed as configuration legitimately retains its realm until replaced/unset. |
| WebAssembly bridge ownership | This is JavaScript linked-unit churn, not a proof that arbitrary native WebAssembly instances/import wrappers unload. Store-owned Wasm resources and external embedder handles remain their existing owners. |

## At the heap ceiling

The real collector test roots every allocation, caps the heap through a
ResourceLimiter, and tries to fill 2 MiB and 512 MiB heaps with 16 KiB byte arrays
and linked Nodes. All three collectors return a host-visible Wasmtime error
containing `GC heap out of memory: no capacity for allocation ...`. At 512 MiB,
including the entire fill, measured times were Copying 338.6 ms, MarkCompact
211.2 ms, Generational 209.4 ms. The copying collector's semispace means its
usable occupancy is about 256 MiB at this mapping cap; the others hold about
512 MiB. Reclaimed bytes are zero. The failing allocation takes a bounded retry
path in `Store::retry_after_gc_async`: collection/retry, permitted growth and a
final retry, or collection/retry after growth is refused. There is no unbounded
retry loop for one impossible allocation. No OOM algorithm change was needed.

This does not rule out expensive repeated collections across *different*
allocations near the ceiling, nor does it synthesize a catchable JavaScript
EvalError/RangeError: the host receives the Wasmtime allocation error. Removing
the unintended roots prevents the reported churn from reaching that ceiling.
The browser should retain its turn budget and handle the host error.


## Final retained-memory receipt

`churn-settled.log` runs alone on the test thread. At checkpoints it releases
compiler preparation scratch and purges unused host allocator pages before
reading `/proc/self/status`; `mincore` observes the runtime linear mapping without
faulting it in. These actions are diagnostic settling, not implicit work added to
frame teardown. Native images include mapped code/data, so their byte counts are
not anonymous RSS. Exact collector bytes, Wasmtime payload counts and the
process's RssAnon are reported separately.

| Per discarded realm, rounds 10–100 | Native | Interpreter | Threshold 2 |
| --- | ---: | ---: | ---: |
| Live GC heap | 0 B | 0 B | 0 B |
| Native instance/vmctx payload | 0 B | 0 B | 0 B |
| Store-owned native image/text | 0 B | 0 B | 0 B |
| Ordinary lazy registrations / loaded-key partitions | 0 | 0 | 0 |
| Linear logical committed size | 196,608 B | 196,608 B | 196,608 B |
| Resident linear pages | 12,288 B | 12,424.5 B | 12,288 B |
| Logical native code-table entries | 240 B | 0 B | 120 B |
| Host scalar import contexts | 0 B | 576 B (6 × 96) | 576 B (6 × 96) |

Scalar import contexts are immutable host-created globals in Wasmtime's
Store-lifetime arena. Their pointer-vector storage adds at least 48 logical bytes
per lazy round, plus spare vector capacity and allocator overhead. There is no
current per-unit release call for them. They hold only integers, not scopes or
realms. Code-table lengths and namespace IDs stay monotonic; cleared entries are
null, but their storage is not shrunk. The linear increment is three minimum
64 KiB unit allocations in this workload: actual application growth depends on
**emitted data**, and is not a constant 196,608 bytes for arbitrary scripts.
Retired code/source-free unit records do not make these addresses reusable.

At both round 10 and 100, all modes retain exactly **3 native instances,
221,740 bytes of vmctx/instance payload, 11,170,000 bytes of native images and
6,963,200 bytes of native text**. The cache-global registry is fixed at 404
entries / 4,848 bytes of entry-vector capacity; map buckets and the two array
layout entries are additional fixed metadata. Canonical-name snapshots remain
1,634 bytes native / 914 bytes lazy. Ordinary lazy-program bytes are zero.
These payload measurements exclude allocator headers, Engine type registries,
file-system cache files and native Modules an embedder independently caches.
Module-unit reuse is separately bounded at 256 entries and 64 MiB of Wasm/data
(the pre-existing budget does not charge native images). Native opaque function
references or host trampolines can still conservatively prevent an instance's
release; this workload has no such survivors.

| RssAnon after settling, KiB | Round 10 | Round 100 |
| --- | ---: | ---: |
| Native | 120,432 | 114,940 |
| Interpreter | 113,720 | 114,808 |
| Threshold 2, cold native cache | 112,872 | 112,852 |
| Threshold 2, warm native cache (500 hits) | 111,164 | 112,260 |

The warm run increases 1,096 KiB over 90 rounds: **12,470 B/round** of observed
whole-process anonymous RSS. It includes the retained linear pages and scalar
import arena. Other rows fall as process compiler caches/allocator pages expire;
they do not imply negative per-unit ownership. The exact payload table is the
attribution; RSS is an independent end-to-end observation, not its sum.

The ordinary lazy source census is conservative by source identity. A live
function/frame from identical source can preserve other namespaces of that
source, with their code/primitive constants, until the last such owner dies.
It does not keep a discarded Realm alive after disposable cache roots clear.
The churn receipt has no surviving functions from the retired source. This
conservative retention and the append-only linear/scalar-import arenas remain;
reusing arenas or making namespace ownership exact is further work.
Store-owned native Wasm bridge resources remain outside the demonstrated
JavaScript collection guarantee.


## Validation and cost

Baseline release CLI: main `f3e4ee38`, built before edits, preserved as
`target/realm-retention/baseline`. Build command was
`scripts/agent-cargo.sh rustc --release --locked --offline --features test262-cache --bin ferroscript`.
No build was killed by the 4 GiB wrapper limit; no 20 GiB override was used.
All checks ran one at a time, in foreground 24 GiB / zero-swap user scopes with
explicit timeouts. No Test262, browser build/run, other-branch merge or push.

| Check | Result |
| --- | --- |
| Browser retention probes, all three execution modes | 8 tests pass; includes native-only cache reload, stripped names, escaped anonymous generator, retained artifacts and pending worker tickets |
| 100-round Browser churn | Pass native, interpreter, threshold 2, and a second threshold-2 run with 500 native cache hits |
| `test --test js_regressions` | 877 passed |
| `test --lib` | 626 passed, 31 ignored; final ownership/empty-registry version rerun passed |
| `test --test cli` | 28 passed |
| Corpus, threshold 2 + encoder cross-check | Passed (711.45 s test time) |
| Corpus, threshold inf + encoder cross-check | Passed (101.00 s test time) |
| `scripts/agents.py check --path .` | Passed |
| Live heap ceiling | All three collectors pass at 2 and 512 MiB |

No per-hit load/check or realm-switch scan was added. Registry bookkeeping is
on link/first realm use; clearing runs before GC root tracing. Empty registries
skip map take/reset work. Ownership metadata is computed once before an embedder
can strip debug names, then reused on links. Recycled structural proofs can miss
more often when identical-source sites have different live shapes/prototypes;
their existing guards preserve correctness. The scalar shape-cache budget and
its measured increase are stated above.

The first repository gate (default CPUs 2,3) exited 0. Workload instructions
changed between -0.0028% and +0.0011%; compile times fell 0.37–1.71%; every output
was 662 bytes larger (at most 0.0635%). However Splay's timed score fell 8.12%.
A repeat on CPU 14 with the stricter 5% score / 15% compile limits failed only
Splay's score (-5.76%); its instructions changed +0.00132%. These results are
retained, rather than presenting the default gate's looser score budget as a
clean 5% receipt.

To distinguish executable and emitted-Wasm effects, `cross-splay.py` compiled
both modules and alternated all four executable/module pairings, four runs each,
on CPU 14. Splay medians:

| Executable / module | Baseline module | Candidate module |
| --- | ---: | ---: |
| Baseline executable | 7,048.5 | 7,022.0 |
| Candidate executable | 7,009.5 | 7,004.5 |

All medians are within 0.63%; best scores vary from 7,089 to 7,432. The Wasm data
sections are byte-identical (175,308 bytes); type/global/element/code sections
change. This crossed experiment does not reproduce a stable executable or Wasm
penalty. It does not identify a particular CPU/page-cache cause. A confirmation
receipt uses nine score repetitions, alternating binaries on CPU 14, and retains
the stricter budgets. Its complete comparison follows.


Nine-repetition confirmation: **PASS**, including the stricter 5% per-score
and 15% compile budgets. Baseline/candidate measurements:

| Metric | Baseline | Candidate | Change |
| --- | ---: | ---: | ---: |
| `string-append.scaling` | 4 | 3.995530 | -0.1118% |
| `minimal.compile_seconds` | 0.231706 | 0.232784 | +0.4652% |
| `minimal.compile_instructions` | 2,174,038,765 | 2,175,487,995 | +0.0667% |
| `minimal.wasm_bytes` | 1,042,270 | 1,042,932 | +0.0635% |
| `minimal.compile_page_faults` | 20,935 | 20,697 | -1.1369% |
| `minimal.compile_peak_rss_kib` | 116,536 | 116,300 | -0.2025% |
| `raytrace.instructions` | 863,666,727 | 863,653,938 | -0.0015% |
| `raytrace.score` | 6,547 | 6,566 | +0.2902% |
| `raytrace.compile_seconds` | 0.273303 | 0.267129 | -2.2590% |
| `raytrace.compile_instructions` | 2,542,180,969 | 2,543,647,312 | +0.0577% |
| `raytrace.wasm_bytes` | 1,588,569 | 1,589,231 | +0.0417% |
| `raytrace.compile_page_faults` | 24,422 | 24,396 | -0.1065% |
| `raytrace.compile_peak_rss_kib` | 129,240 | 129,412 | +0.1331% |
| `raytrace.run_peak_rss_kib` | 25,840 | 26,368 | +2.0433% |
| `richards.instructions` | 657,434,117.500000 | 657,429,799 | -0.0007% |
| `richards.score` | 3,265 | 3,343 | +2.3890% |
| `richards.compile_seconds` | 0.264654 | 0.264751 | +0.0367% |
| `richards.compile_instructions` | 2,433,095,123 | 2,434,625,373 | +0.0629% |
| `richards.wasm_bytes` | 1,552,366 | 1,553,028 | +0.0426% |
| `richards.compile_page_faults` | 23,765 | 23,780 | +0.0631% |
| `richards.compile_peak_rss_kib` | 126,120 | 125,672 | -0.3552% |
| `richards.run_peak_rss_kib` | 25,056 | 25,056 | +0.0000% |
| `navier-stokes.instructions` | 1,603,215,894.500000 | 1,603,176,305 | -0.0025% |
| `navier-stokes.score` | 7,178 | 7,192 | +0.1950% |
| `navier-stokes.compile_seconds` | 0.261426 | 0.261876 | +0.1721% |
| `navier-stokes.compile_instructions` | 2,460,044,921 | 2,461,716,331 | +0.0679% |
| `navier-stokes.wasm_bytes` | 1,553,014 | 1,553,676 | +0.0426% |
| `navier-stokes.compile_page_faults` | 23,824 | 23,733 | -0.3820% |
| `navier-stokes.compile_peak_rss_kib` | 126,200 | 125,992 | -0.1648% |
| `navier-stokes.run_peak_rss_kib` | 25,056 | 25,056 | +0.0000% |
| `deltablue.instructions` | 842,286,674 | 842,281,819.500000 | -0.0006% |
| `deltablue.score` | 3,296 | 3,293 | -0.0910% |
| `deltablue.compile_seconds` | 0.268642 | 0.264951 | -1.3739% |
| `deltablue.compile_instructions` | 2,496,852,865 | 2,498,453,512 | +0.0641% |
| `deltablue.wasm_bytes` | 1,574,951 | 1,575,613 | +0.0420% |
| `deltablue.compile_page_faults` | 24,113 | 24,046 | -0.2779% |
| `deltablue.compile_peak_rss_kib` | 128,184 | 127,884 | -0.2340% |
| `deltablue.run_peak_rss_kib` | 27,116 | 27,944 | +3.0535% |
| `splay.instructions` | 643,453,901 | 643,472,448 | +0.0029% |
| `splay.score` | 7,228 | 7,302 | +1.0238% |
| `splay.compile_seconds` | 0.255946 | 0.252798 | -1.2299% |
| `splay.compile_instructions` | 2,330,159,825 | 2,331,597,162 | +0.0617% |
| `splay.wasm_bytes` | 1,114,252 | 1,114,914 | +0.0594% |
| `splay.compile_page_faults` | 22,910 | 22,885 | -0.1091% |
| `splay.compile_peak_rss_kib` | 124,904 | 125,156 | +0.2018% |
| `splay.run_peak_rss_kib` | 263,532 | 264,124 | +0.2246% |
| `crypto.instructions` | 772,916,207 | 773,008,216.500000 | +0.0119% |
| `crypto.score` | 3,894 | 3,845 | -1.2583% |
| `crypto.compile_seconds` | 0.303739 | 0.301350 | -0.7865% |
| `crypto.compile_instructions` | 2,836,076,315 | 2,837,578,008 | +0.0529% |
| `crypto.wasm_bytes` | 1,686,495 | 1,687,157 | +0.0393% |
| `crypto.compile_page_faults` | 26,533 | 26,473 | -0.2261% |
| `crypto.compile_peak_rss_kib` | 137,420 | 137,096 | -0.2358% |
| `crypto.run_peak_rss_kib` | 25,104 | 25,688 | +2.3263% |

Whole-process run peak RSS rows above include file-backed mappings and are not
a private-memory attribution. Use the separate RssAnon/churn payload receipt
for retained runtime memory. The confirmation receipt, crossed test and earlier
failures remain in `target/realm-retention/{gate-confirm.json,cross-splay.json,gate-strict.json,gate-final.json}`.

Final measured binary SHA-256:

- baseline: `4e6b41899994e425745cffe8811b6e0a0d5c49771bca310337e097d2ae815c0f`
- candidate: `e96f077df185351c273d2a95da950886047c3cf1bac3cabdbe827bacb0e91382`

## Repeated-script lazy-call investigation (49bce6c5)

### Cause

The function returned to `fs_lazy_compile` was `fs_lazy_compile` itself
(`[i32] -> []`): the background queue's acknowledgement, which
`background::enqueue` returns for any function whose bytecode record is still
in the directory. `fs_lazy_enter`'s hot crossing discards that answer;
`fs_lazy_compile` runs it as an entry, so its cast to `[] -> [anyref]` trapped.
Both requests used the same kind word, and the host told them apart only by
the invariant that a foreground request arrives when the directory has no
record for the function or the body is already published.

Maintenance broke that invariant for eval and `Function` units. Such a unit
stays in the dynamic reuse map (`State::linked`, source digest to entry) until
`release_units` retires its group, and its namespace stays registered. When
its last Function died with a frame, `release_unused_script_units` cleared the
namespace's published bodies (`fs_lazy_clear_range`) anyway, because the
source census found nothing live. The bytecode headers were not touched: for a
function that background tier-up had installed, offset 12 still held 0,
"installed". The next evaluation of the same source text hit the reuse map,
ran the same unit, and created closures over the same lazy IDs. Calling one:
header says installed, so `fs_lazy_enter` skips the interpreter and asks
`fs_lazy_body`; the slot is empty, so `fs_lazy_compile` asks the host; the
directory record is nonzero, so the host acknowledges instead of compiling.

In the browser run the units are the Handlebars templates that TodoMVC-jQuery
compiles with `new Function` (seven `kind=Function` requests in each suite).
The log shows tier-up tickets installed during the suite, the frame removed
and maintenance run, and TodoMVC-jQuery-Complex-DOM requesting `Function`
compilations of the same `app.js` templates 166 ms before the trap
(`bowser.log` line 6080). The log does not name the functions in a ticket, so
that an installed one belonged to a template is inferred from the mechanism,
not read from the run. Without maintenance the bodies stayed published, which
is why the sequence used to complete and why the browser's skip-release
control run passes. The earlier engine probes rendered each template 20 times
per round, so nothing in a dynamic namespace was ever installed and its
headers never said so.

### Fix

- `release_unused_script_units` leaves dynamic namespaces alone: not cleared,
  not retired, whatever the census says. They have an owner already.
- `release_units`, that owner, now unpublishes the bodies of a namespace it
  retires (`clear_lazy_bodies`, shared with maintenance). It left them naming
  released code before; nothing could call them, but 8 bytes per function and
  their pages stayed for the life of the Store, and maintenance can no longer
  see such a namespace to clear it.
- `fs_lazy_compile` marks its request (`lazy::LAZY_DEMAND`, a flag above the
  kind byte). The host compiles a marked request at once and never queues or
  acknowledges it, so the answer is an entry or null (a "Lazy compilation of
  this function failed" TypeError), whatever the directory says. By reading,
  the same answer was possible on other foreground routes with a background
  queue enabled (a first-call bytecode emission that falls back to native
  code leaves a record with threshold 0 and no body; `fs_tier0_deferred`
  asks for a body directly); those were not reproduced. The change is one
  constant in a cold runtime function; lazy-cache hits, ordinary calls and
  the hot crossing are unchanged. Either change alone removes the trap; the
  first also avoids compiling the cleared bodies again in every later frame.

The browser changes nothing: its teardown order and its use of the API were
within the contract. It needs an engine at or after this commit.

### Reproduction

`realm_retention_reused_dynamic_unit_keeps_installed_bodies` (`src/realms.rs`)
follows the browser: Browser runtime, `enable_background_tier_up` with the
host driving the queue, thresholds 2 and 10,000, requests taken and installed
between turns, a `Function` unit (and an indirect eval's) with a hot inner
function in a child realm,
the realm dropped, maintenance, then the same source in the next realm. A
second mode carries the worker's result across the teardown and installs it in
the next realm's first checkpoint. Before the fix it stops in round 1 with
`fs_lazy_compile <- fs_lazy_body <- fs_lazy_enter`, "cast failure". It also
requires that later rounds compile nothing again, in the background or on
demand, which fails when only the demand flag is present.
`lazy_demand_request_is_never_acknowledged` removes the published bodies
behind installed headers directly, without maintenance, and calls an ordinary
and a dynamic function: it traps the same way without the demand flag.
`eval_functions_use_shared_namespaces_and_release_with_units` now checks that
no published body names released code after eval units are released.

With `FERROSCRIPT_LAZY_CAST_DIAGNOSTICS=1` an engine without the fix would
report the cast as `acknowledge=true`, the namespace as `dynamic=true`, a
header threshold of 0 and a `Cleared` event for the ID's range (from the
diagnostic's code; that run was not made). With the fix, a foreground request
for a function that still has a bytecode record is logged as
`ferroscript-lazy-demand` (`DemandWithBytecode` in the history). With a
background queue enabled the browser sequence should produce none; without a
queue every heat promotion is such a request.

### Earlier probes and the diagnostic

The engine-only probes below did not reproduce the failure, for the reason
given above. The added Browser test reloads the same sources after maintenance, leaves
functions uncalled until later interpreter calls, retains a child callback in
the parent across teardown, and rejects late tier-up results after a new copy
has linked. It covers manual and managed background queues at thresholds 2,
10,000 and infinity, independent script snapshots restored from link metadata,
and a directory growth past 16,384 IDs while earlier functions and completed
worker input remain live.

Every maintenance call in library tests now checks that live Function code
slots are populated, shared lazy Functions still have a Program registration,
live native Functions retain their namespace registration, all published numeric
lazy bodies name populated code slots, and the dynamic compiler retains its
four-i32-to-funcref signature. This test-only walk neither executes code nor
changes shipping cache hits. The 100-round churn test also runs maintenance
between different script links, calls an untouched function afterwards, and
creates a `Function` constructor result. Its warm run still records 500 native
cache hits and one live Realm throughout.

An ignored local capture probe accepts semicolon-separated files through
`FERROSCRIPT_RETIRE_PROBE_SOURCES`; third-party source remains under `target/`.
Twenty-round probes of the captured jQuery callback/deferred code and the
captured Handlebars/app code with small local DOM adapters pass. These also
pass with restored independent script records. A separate invocation used the
release engine's inlining setting and a 1 MiB initial heap. These adapters do
not reproduce the real browser's DOM or the full Speedometer workload.

`FERROSCRIPT_LAZY_CAST_DIAGNOSTICS=1` enables a bounded diagnostic for the next
browser run. At either failed cast in `fs_lazy_compile`, it records the lazy ID,
which cast failed, the actual function signature and defining instance, whether
it is the background acknowledgement function, the bytecode header, active
Program range and maintenance history. It then executes the original cast, so
the original error remains visible. Registration, protection, clearing,
retirement, native compilation/cache hits and background acknowledgements are
logged with Store and maintenance IDs. The last 256 scalar events are retained
per Store; the complete event stream goes to stderr. No source text, guest
object, instance handle or Program is retained by this history.

The diagnostic callback and history are created only when the switch is set.
Successful Wasm casts never call it; failure-only blocks replace the two casts.
There is one private nullable function global and an optional host State pointer
when disabled. Fault-injection tests exercise both cast positions and confirm
that the original cast failure remains, then restore the compiler and execute
normal JavaScript successfully.

The recorded PC also narrows the failure without a new browser run:
`0x11a0de - 0x119f6d = 369`. In both preserved Browser runtime images under
`target/realm-policy/layout-cache-{baseline,candidate}`, the call in
`fs_lazy_body` is 369 bytes after the returned-entry cast and 409 bytes after
the compiler-function cast. The relevant generated functions are unchanged in
the reported engine. This points to the returned-entry cast, which is where
the reproduction traps. The diagnostic distinguishes the background
acknowledgement (`[i32] -> []`) from a native entry (`[] -> [anyref]`) and
records its current unit owner.

Maintenance-path review:

| State | Checks and present finding |
| --- | --- |
| Lazy IDs and body directory | `lazy_next` stays monotonic; retirement clears numeric body slots and trims pages, without reassigning IDs. The directory-growth and restored-independent-unit tests pass. |
| Program registrations | Ordinary registrations use the live Function/source and suspended-interpreter-frame census. Identical source remains conservatively protected. Root Programs remain pinned; eval/Function groups use their existing release owner. Registrations were not removed incorrectly, but an eval/Function group's published bodies were cleared while its unit could still be reused: the cause above. |
| Code tables and instance reuse | Function code indices protect native ranges; Wasmtime checks stacks, other globals/tables, GC function references and host trampolines before release. Tests check occupied live slots and published bodies after each maintenance call. |
| Tier-up requests and late results | Store/serial tickets remain distinct; dead ordinary namespaces cancel outstanding tickets and drop their cache indexes. A completed old ticket cannot install after the same source links again. Both manual and managed queues pass. |
| Source-free native cache | Bound Program SHA-256 identity includes the namespace base and remapped free-name keys; background identity also includes the base explicitly. Native placement/name checks and cache-root ownership remain active. The churn's warm native path reports 500 hits. |
| Shared structural/call feedback | Call cells hold scalar source/code identities, not closures. Snapshotting validates namespace/source descriptors. Native calls guard the loaded Function's current code/flags; external scalar entries resolve again at link and unavailable entries remain generic. Shape feedback does not supply executable identity by source hash alone. |
| Module records | Loaded sets/URL maps are pruned by live realm tags; executable exports remain ordinary GC Functions. The subsequent module-retirement section below describes instance ownership and when maintenance releases those resources. |

The reported browser teardown order agrees with the existing API contract; no
browser teardown change or new embedding call is needed. The engine tests
reproduce the mechanism and the trap's three innermost frames, not the browser
run itself: the full Speedometer run has not been repeated on the fixed engine.

## Retiring a frame that loaded modules

The twenty-frame regression uses a single Browser Store and the generational
collector. Every frame loads the same source. It builds 16,000 records, saves
a closure that reads the array and checks the last record from a separate page
script. It runs the child's `page_jobs`, restores the parent, drops its
RootScope, finishes background tier-up, runs `release_unused_script_units`
and collects before taking each sample. The two module lanes call
`embedding::import_module` with a host loader. One disables the compiled
module cache, the other reuses a position-independent native module. The third
links the payload as a classic script. The entry and page callback obey the
selected execution policy. ECMAScript module bodies use the existing native
module compiler in all three modes.

### The reference that kept the child alive

This is the shortest path printed after the first uncached module load on
`7b1fc4d7`. The engine-local global and type indices come from that run.

```text
instance InstanceId(3).global[20][0]
  -> type 85.field[4] -> type 48.field[6] -> type 30.element[1]
  -> type 53.field[0] -> type 49.field[0] -> type 49.field[1]
  -> type 30.element[0] -> type 84 @ 0xb758
```

The emitted unit's Wasm name section identifies global 20 as
`fs_module_constant_918100_value`, the last value read for the
module's constant `rows`. Its cached value is the payload Array. Field 4
is the Array's own prototype, the child's Array.prototype. That Object's
field 6 is its dense property values. Element 1 contains a Function whose
field 0 is its Scope. The Scope's parent has an entries array with the
Realm sentinel in slot 0. In the cached unit the same path starts at
global 35, `fs_module_constant_720896_value`, and ends at `type 84 @ 0xb750`.
The parent has the expected direct root at
`instance InstanceId(1).global/fs_realm[0]`.
The browser's property-dictionary version goes through Object.entries,
PropertyEntriesArray[1] and Property.value before Function.scope. The two
paths in the engine reproduction were resolved against generated units from
`FERROSCRIPT_UNITS_WASM_DUMP`.

A native instance outlives a discarded frame unless maintenance retires it.
The module's constant-read cache held its binding value strongly, which made
the detached realm appear live even after the last application reference was
gone. Uncached module links also omitted instance registration entirely.
Cached module links registered the instance as an ordinary script without
recording which realm owned the graph.

### Ownership and the browser checkpoint

The JS module map, records, bindings, environments and namespaces are guest
objects owned by their loading realm. Cycles between records can collect
together. An escaped namespace, exported function, generator, reachable
pending evaluation or queued reaction can keep its module environment and
realm live. The compiled artifact may be reused by another realm. Each link
gets its own instance, constant-cache cells and graph.

Both loaders now register the linked instance's native code range and the
engine's internal realm tag. The tag is scalar, unique within the Store, and
independent of the host's policy identifier. A collection clears the native
module-constant caches alongside constructor and global-read caches. A miss
reloads the same binding from its environment. The native code for reading
a binding and calling a function is unchanged. Reusable compiled module
records now carry the cache indices and code count so subsequent links can
reuse that metadata.

Maintenance reuses the existing live-realm census for the URL and loaded-key
partitions. It keeps a module's entire graph while its realm is live, or
when it cannot enumerate live realms. A missing realm makes an instance
eligible for the existing live-Function range and Wasmtime reference checks.
The invariant walk still checks every remaining Function's code slot and
lazy registration after every maintenance call in the tests.

The browser's existing teardown order is sufficient. Finish the frame's
checkpoint, restore the surviving realm, drop host-owned roots and native
entry handles, then call `embedding::release_unused_script_units` between
turns. A live callback remains callable across that operation. There is no new
embedding method or signature.

### Escaped exports, pending evaluations and binary modules

The tests run the same library in two realms with different binding values.
The parent keeps a child export, its namespace, a suspended generator, a
fulfilled dynamic-import promise and a resolver for top-level await in separate
runs. Maintenance keeps both realms. Invoking the saved value, or resolving
the promise and draining jobs, still uses the
child bindings. After the parent drops the value, only the parent's graph
and its loaded keys remain. A pending graph with no outside observer can
collect before it settles. The owned-continuation test parks a module export
whose binding holds a closure from a separate linked script. Its shortest
path starts at `continuation stack/payload[0]` and runs through Function.scope,
two parent scopes and the Realm slot. It returns 42 after collection and
releases the realm when the activation is abandoned.

An imported binary has a guest module record, a source Module, a native
instance and JavaScript wrappers for its exports. The Wasm facade previously
stored every exported Function in an agent-wide address-to-wrapper cache at
first access. In a function-only binary the cache could be the only owner of
both the wrapper and the realm whose Function prototype it inherited. For
an ESM binary with no native imports, address-taken functions or exported
resources, the engine can establish that its instance exports own every
way to obtain one of its function addresses. Aliases use the same exports
object and wrapper. Checking the type or calling the exported function leaves
that ownership intact. Supplying the function to a native consumer publishes
the wrapper in the shared identity cache. A table in a surviving realm can
then return the original Function with its own properties.

The Store records a weak reference to the instance wrapper and one
descriptor per distinct exported function for these binaries. After collection, maintenance can
release the native instance when the guest instance wrapper and all its
exported functions are gone. It also removes each released address from
the function indexes and the module-local type reflection registry. Native
call adapters, imported functions, address-taken functions and exported
resources have additional possible owners. A reference-valued native global
can itself hold a guest object. Wasmtime also checks its tables,
globals, frames, outstanding continuations and native code references, and
vetoes instances that define a memory, table or tag. These cases keep their
native owners. Public native addresses and resource wrappers may keep their
JavaScript realm until Store drop. Reclaiming all such graphs would require
tracking the lifetimes of those native owners and their address caches.
A closed binary is registered before running its start function. The test
loads one that traps and then reloads one with a successful start, two aliases
of the same exported function and a concrete reference signature. Each clean
retirement leaves the shared Wasm facade and zero private instance or
reflection records. A table in the parent exercises the native handoff.
The existing cumulative Store limits still apply, including 256 author
instances, 10,000 function slots and 64 MiB of binary module-record code.
The separate 256-attempt budget for binary module records is cumulative as well. Retirement retains those budget
counters even when it releases their native allocations.

### Twenty frames

Each cell is **live realms / live native instances / live GC bytes** after
retirement. The reference columns reproduced exactly on both the reported engine
(`7b1fc4d7`) and main with instance-owned relocation globals
(`894d700f`). The retaining path and all nine frame-20 samples matched.
The cached module loader shares compiled code across frames. Every frame gets
a fresh module graph. The fixed module heap reached 385,632 bytes in frame 2
and stayed there through frame 20.

| Page script mode | Payload loader | Reference frame 1 | Reference frame 20 | Fixed frame 1 | Fixed frame 20 |
| --- | --- | ---: | ---: | ---: | ---: |
| All three | Classic script | 1 / 2 / 379,440 | 1 / 2 / 379,440 | 1 / 2 / 379,440 | 1 / 2 / 379,440 |
| Eager | Module | 2 / 4 / 3,911,192 | 21 / 42 / 70,919,408 | 1 / 2 / 385,552 | 1 / 2 / 385,632 |
| Eager | Cached module | 2 / 4 / 3,911,184 | 21 / 42 / 70,919,248 | 1 / 2 / 385,552 | 1 / 2 / 385,632 |
| Tier 2 + background | Module | 2 / 5 / 3,911,200 | 21 / 62 / 70,918,808 | 1 / 2 / 385,552 | 1 / 2 / 385,632 |
| Tier 2 + background | Cached module | 2 / 5 / 3,911,192 | 21 / 62 / 70,918,648 | 1 / 2 / 385,552 | 1 / 2 / 385,632 |
| Interpreter | Module | 2 / 4 / 3,911,144 | 21 / 42 / 70,918,448 | 1 / 2 / 385,552 | 1 / 2 / 385,632 |
| Interpreter | Cached module | 2 / 4 / 3,911,136 | 21 / 42 / 70,918,288 | 1 / 2 / 385,552 | 1 / 2 / 385,632 |

### One hundred frames and costs outside the GC heap

Each frame links three page scripts and loads the same three-module graph.
Two modules import each other. A dynamic import and Promise reaction call
an imported class through a getter and closure. Retirement also runs between
different links while the child is current. All 500 frame retirements across
five runs left one realm. In the two synchronous tier-up runs the second
recorded 500 native-cache hits. The background run finished worker installs
before each final retirement. The code and lazy-registration invariant walk
ran at every maintenance call.

| Page script mode | Live GC bytes, frames 10–100 | New live GC bytes, instances and native image bytes per frame | Code-table bytes per frame | Host relocation globals per frame before the companion fix (storage bytes) | Host relocation globals per frame on merged main |
| --- | ---: | ---: | ---: | ---: | ---: |
| Eager | 398,432 | 0 / 0 / 0 | 600 | 40 (3,840) | 0 |
| Interpreter | 398,608 | 0 / 0 / 0 | 288 | 46 (4,416) | 0 |
| Tier 2, synchronous | 398,608 | 0 / 0 / 0 | 408 | 46 (4,416) | 0 |
| Tier 2, background | 398,608 | 0 / 0 / 0 | 408 | 56 (5,376) | 0 |

All four configurations kept three native instances (223,164 bytes of
instance storage), 11,224,928 native image bytes including 6,995,968 text
bytes, two cache groups and 405 cache entries. The linked code tables retain
address space for the cleared slots. Canonical linear data grew 196,608
addressable bytes per frame. Between frames 10 and 100 its resident portion
grew 12,288 bytes per frame eager. The other runs touched an additional
4 KiB page over those 90 frames, averaging 12,334 resident bytes per frame. The allocation survives until Store
drop. Host-side module key and URL partitions returned to zero after every
retirement. One lazy Program (509 bytes) and one linked dynamic entry stayed
live. Name storage stayed at 4,292 bytes eager and 2,884 bytes in the other
modes. The process module-artifact cache keeps at most 256 distinct units
and 64 MiB of data plus Wasm input under its existing size accounting.
Native image sizes depend on compiler output and the entry limit. The
entries own compiled artifacts, independent of realm objects. Source
text for function reflection has a separate process-wide registry. Reloading
identical source reuses its entry. Different sources can accumulate until
its 64 MiB eviction threshold (a single larger source may survive). The
separate stack-name registry holds up to 4,096 source identities. Neither
registry holds a guest reference. Discarding a frame does not flush them.

After releasing compiler scratch and purging the host allocator, whole-process
anonymous RSS at frames 10 and 100 was 120,632 → 116,052 KiB eager,
114,768 → 115,864 KiB interpreter, 114,604 → 115,896 KiB synchronous tier 2
(114,288 → 115,380 KiB with the warm cache) and 116,800 → 117,976 KiB
background tier 2. The live-object and mapping counts above separate frame
ownership from allocator fluctuations. Wasmtime reuses the slots of retired
instances. Its registered GC types can outlive individual instances.

The companion change on main (`894d700f`) puts the relocation constants
on their importing instance. At frames 1, 10, 50 and 100 the combined test has
zero host globals, zero private i32 imports and 1,494 slots in the collector's
reference-global scan. The warm-frame assertion checks these counts as well
as the retained instance and native image sizes. The module change passes a
scalar owner into `link_independent_script` and registers the instance beside
its code range. The linker also reserves the first unit's name records at their
known size and skips canonical lookup when the name table is empty. The
relocation-global creation and Wasmtime global scanner changes come from main.

### Reproducing the measurements

The first test below prints frames 1, 2, 10 and 20 for each loader and
execution policy. The churn test includes the 100-frame cache reload and
background-worker cases. Run it with one test thread to measure the process's
anonymous RSS in isolation.

```sh
scripts/agent-cargo.sh test --lib -- realm_retention_same_module_reloaded_after_retirement --nocapture
FERROSCRIPT_RETENTION_SETTLED=1 scripts/agent-cargo.sh test --lib -- realm_retention_browser_churn --test-threads=1 --nocapture
```

### Module loading and startup cost

The shipping reference was built at `894d700f`. Runs alternated on CPU 3
with separate warmed caches. The presence probes used the default tiering
policy. Each of the 15 cached artifacts matched byte for byte, including
the runtime and the page's native code and link records. The JS module graph
has 64 leaves sharing one dependency, a two-module cycle and the entry,
and prints 3108. A second graph calls a function imported from another module
100,000 times. Each call reads a module-local constant array and adds its
element to the accumulator. Both binaries printed 300000.

| Workload | Pairs | Reference instructions | Branch instructions | Median paired change |
| --- | ---: | ---: | ---: | ---: |
| Empty tiered script | 101 | 20,988,440 | 20,977,309 | −0.052% |
| Warm tiered page | 101 | 120,538,956 | 119,350,724 | −0.986% |
| 68-module JS graph | 31 | 58,004,782 | 56,504,777 | −2.572% |
| 100,000 imported function calls | 31 | 368,010,917 | 367,961,042 | −0.014% |

Median sampled peak RssAnon was 6,164 → 6,188 KiB on the 68-module graph
and 8,072 → 8,076 KiB on the call loop. These are separate short-lived CLI
processes. The frame census above measures retained memory in a long-lived
Browser Store.

The first implementation, measured against `d6b40792`, added 0.262% on
the warm page. Profiling included the linker's per-name iterator and
canonical lookup. Avoiding empty-table probes, reserving the first
registration array once and reusing each added name's hash brought the
warm page to −0.923% against that same reference (51 pairs). The table
reports the final comparison with the relocation changes present in both
binaries.

### Landing checks

| Check on the combined branch | Result |
| --- | --- |
| Browser reload, module exports, pending evaluation, Wasm graph, owned continuations and churn | All five tests passed. The isolated 100-frame churn also passed in every execution policy. |
| JavaScript regressions | 901 passed |
| Library | 681 passed, 32 ignored |
| CLI | 28 passed |
| Interpreter corpus, threshold 2, encode checks | 1,802 passed, 9,616 compilations |
| Interpreter corpus, threshold infinity, encode checks | 1,802 passed, zero compilations |
| Agent branch check | Passed |
| Hosted WebAssembly WPT at `daaca7cb`, including ESM | 1,323 passed, two existing Module IDL prototype-parent failures. ESM passed 35/35 and JSPI passed 21/21. Three HTML drivers require a browser. |

The final checks were serialized on the merged code against the reference
built from `894d700f`. During the earlier checkout transition the new
reference build overlapped the preceding revision's interpreter run. The
receipts in this section come from the fresh post-merge checks.

The release gate passed **54/54 comparisons** against `894d700f` with the
5% score, 15% compile-time and 2% size budgets. It used 15 score runs and
seven compiles per workload. All seven compiled outputs, including the
minimal program, had the same SHA-256. String-append scaling was 3.993.

| Zoo workload | Fixed-work instructions | Score | Compile CPU time | Compile instructions | Run peak RSS |
| --- | ---: | ---: | ---: | ---: | ---: |
| Raytrace | +0.00% | −0.98% | +1.34% | +0.46% | +0.00% |
| Richards | +0.00% | +0.09% | −0.96% | +0.47% | +0.00% |
| Navier–Stokes | −0.00% | +0.60% | −0.31% | +0.48% | +0.00% |
| Deltablue | −0.00% | −0.85% | +6.49% | +0.49% | +3.62% |
| Splay | +0.00% | +9.93% | +0.40% | +0.48% | +0.31% |
| Crypto | +0.01% | +0.56% | +0.20% | +0.48% | +0.00% |

The first merged gate (nine score runs) missed Splay's 5% budget. Its best
scores were 7,839 → 7,291 and its medians were 7,188 → 7,036. A separate 25
pairs on CPU 3 gave highest scores of 7,416 → 7,522 and medians of 6,479 → 6,236.
The median paired score change was −6.70%, with a 95% bootstrap interval of
−9.85% to +2.36%. The full repeat gave highest scores of 7,302 → 8,027. The reversal
and spread make the wall-clock result a poor estimate of a speed change.

A fixed-work Splay control ran 600 iterations, alternating 31 pairs on CPU 3.
Each CLI independently produced the same Wasm and the same Wasmtime native
image. Both then ran from the same native cache inode. Median instructions
were 14,430,212,058 → 14,430,206,771. The paired change in cycles was +0.31%
(95% interval −0.40% to +1.18%) and the paired change in CPU time was
+0.49% (−0.50% to +1.12%).

## Class-self sites (found in a browser, 2026-11-22)

A method that reads its class's own name caches the binding per site in two
globals of its unit, `fs_class_self_*_scope` and `fs_class_self_*_value`
(src/class_self.rs). They were not among the unit globals registered as
disposable caches (`unit_gc_caches`), so the scope of the class's realm stayed a
root of the unit's instance: the realm lived, its Functions lived, the census of
`release_unused_script_units` found their code, and the unit was never released.

Bowser ran Speedometer 3.1's Perf-Dashboard, whose 445 KB classic bundle has 142
such sites, as one native script unit per page load. Every load then kept about
12 MB of script heap. The embedder's retaining-path diagnostic named the root:

```text
script unit, code 4241..6070 #14 global[16532]
 → Scope (realm 1792) / parent → Scope / parent → Scope / entries
 → EntriesArray / [0] (scope slot 0) → Realm (realm 1792, host ID 15)
```

Global 16532 of that unit is `fs_class_self_bowser_unit_1019_scope`. Live bytes
after a full collection went 2 → 14 → 27 → 39 → 51 → 64 MB over five loads, and
full collections grew with them: over ten iterations of all 32 suites,
instructions in the scored steps of iterations 9-10 were 4.8% above iterations
4-5 (Perf-Dashboard +21%, and TodoMVC-jQuery +18% from collecting the shared heap).

The sites are now disposable like NewSite and global-const sites. A cleared
site misses, because its hit compares the cached scope with the caller's
`$parentScope`, which is never null, and refills. With the fix the same run is
flat (+0.2%), retirement releases the unit, and one Realm remains. The
`class-self` case of `realm_retention_linked_ingredients` failed in all three
native passes before and passes now.

Unit globals that hold references are found by name here, so a new per-site
cache that holds a Scope, Function or Object must be added to `unit_gc_caches`
when it is introduced; nothing checks that yet.
