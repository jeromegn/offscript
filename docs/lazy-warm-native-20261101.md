# Native loading: defer speculative type copies

This lane starts at `0e7cc69ab19f470cf822ce0d8b55891ea68bcc25` and changes
Wasmtime's engine type registration, which runs during both compilation and
native deserialization. It does not cache Modules or instances across requests.

## Cost and change

The calling-thread phase counters in
`/data/ferro-agents/lazy-warm-overhead-20261101/phase-counter-v1` attribute
22.840 M instructions to native loading/type registration and 11.697 M to
instance creation across the large fixture's twelve lazy requests. These are
gross nested costs, not the eager/lazy process difference. The twelve batches
contain 1,622 singleton type groups. The earlier artifact identity census found
243 distinct batch group identities, of which 162 were already in the runtime
or top module. That census motivates targeting registry hits; it is not a new
measurement of registry-hit counts on this candidate.

`TypeRegistryInner::register_rec_group` used to allocate a temporary vector and
deep-copy each original type before looking up its canonical key. A hit then
discarded the vector and copies. The change builds these originals only after a
miss. The canonical key, exact equality, recursion-group ordering, module index
mapping and registered-entry reference counts are unchanged. The singleton
host-type API moves its owned original on a miss, preserving its prior number
of deep copies. Miss construction still finishes every fallible original-type
allocation before any new registry entry is created; registration's existing
rollback guard remains unchanged.

Expected benefit: one temporary vector allocation/free and one deep type
copy/drop per registry hit, including repeated types in different modules on a
fresh process. New registrations retain the previous work. No new cache,
retention bound or invalidation rule is needed; retained types and lifetimes are
unchanged. This alone does not establish a lower process peak RSS or quantify a
whole-program speedup. Root-owned quiet release measurements are pending.

The separate singleton-key follow-up also avoids allocating the canonical
key's outer one-element box on a hit. A function-local scratch enum holds that
type on the stack; exact lookup borrows its slice. `WasmRecGroup` has a single
field, its ordered type slice, so the slice's `Hash` and `Eq` are precisely the
stored group's `Hash` and `Eq`, including length and member position. A miss
moves the type into a fallibly allocated box before registry mutation. Larger
groups retain their boxed-slice path. `RecGroupEntry`, `RecGroupEntryInner` and
the hash table's element type are unchanged: **zero bytes of retained layout
growth**. No additional type cloning occurs on a miss.

Together, a singleton module-origin registry hit avoids two temporary container
allocations and the second deep type copy. The canonical type's internal parameter/field
storage is still copied to perform canonicalization. Metadata decoding,
canonicalization, exact hashing/equality, reference counts and module-local
mapping remain. Allocation traffic reduction is expected; RSS and instruction
effects still require the planned release comparison, including eager loads.

## Correctness evidence

Existing library test module `wasm_cast_checks` now covers native
serialization/deserialization of two modules whose matching recursive groups
have different module indices. It checks distinct same-layout group members,
cross-group array references, subtype tests, rejection of a mismatched function
import, module drop with a live instance, GC, repeated loads with and without a
live registry anchor, a different receiving engine, and four concurrent loading
threads. The artifacts are private bytes produced by each test's compatible
engine. Native trust and compatibility checks are unchanged.

`scripts/agent-cargo.sh test --lib -- wasm_cast_checks --nocapture` passed all
eight tests, including the existing inlining/optimization/cast-trap cases.
`scripts/agents.py check --path . --base 0e7cc69ab19f470cf822ce0d8b55891ea68bcc25`
and `git diff --check` passed. Logs are under
`/data/ferro-agents/lazy-warm-fix-20261101/native/`:
`native-registry-v2.log` (2/2 focused tests) and `cast-checks-v1.log` (8/8).
The singleton-key follow-up also passes 8/8 in
`cast-checks-stack-key-v1.log`.
`native-registry-v1.log` preserves an interrupted run: its filter was mistakenly
placed before the wrapper's `--`, so the wrapper began all library tests. The
owned test process was stopped and the corrected focused invocation was used.

## Remaining work

Metadata deserialization and instance initialization remain. Source inspection
finds that import `DefinitionType`
conversion already copies compact scalar metadata; identical function types
already use an equality fast path. Instance creation additionally initializes
passive function references and executes module startup, so its entire phase
must not be described as import checking. Larger changes need finer measured
attribution; no type-check or native validation bypass is proposed.

## Startup: select already-owned shared code

The later diagnostic on production `83eeb25e` is retained in
`/data/ferro-agents/lazy-warm-fix-20261101/native-profile/measure-fd55715f-v1`.
All 36 rows passed exact artifact-payload equivalence, native-hit and counter
coverage checks. Base's twelve learned batch requests contain 11.778 M
instructions in instance creation, of which **10.544 M are startup**. Map work
is another 20.589 M (11.990 M metadata decode, 6.680 M type registration,
1.864 M code loading). These phases are inclusive; startup must not be added
to the instance total. Acorn's three requests contain only 0.478 M startup
instructions, so this work cannot explain its sustained execution difference.

A read-only census of those saved native artifacts, without deserialization
or execution, is in `native/startup/census.py` and `census.json` under the same
evidence root. Base's twelve batches contain 24 passive function-reference
segments with 12,840 elements; Acorn's three contain six segments with 732
elements. Base's eager top has 32,284 elements, whereas the lazy top has 5,382
(18,222 including learned batches). Acorn totals 742 in either mode. Thus this
shared optimization may benefit eager more on base; it is not inherently a
reduction of the lazy/eager gap. These are element totals, including any imported references, not a
measured count of defined-function initialization calls. The metadata retains
segment lengths, not the original element function indices. The original
failed parser assumption that all function segments have the generic `func`
heap type is retained in `census-v1-failure.txt`; concrete typed-function
segments are explicitly accepted after checking the pinned enum.

`module_initialize_passive_element` generates a `ref.func` for each function
element. The builtin reaches `Instance::get_func_ref`; imported functions
return their existing references, while defined functions initialize their
existing `VMFuncRef` slot. This path previously resolved `ModuleWithCode` by
two store-registry tree lookups every time, including repeated references.
The instance already owns the same Module and keeps its native code alive.

The new `ModuleWithCode::for_instance` selects the Module's original text
when `StoreCode` allocation uses shared code. Both decisions use the same
immutable engine-policy helper. Guest debugging's private-code policy retains
the original registry lookup. Instance creation still checks the Engine and
import Store/types and registers the Module before allocation. A debug
assertion verifies the registry's actual code pointer on the shared path.
Exact function ranges, type indices, VMContext offsets, imported-function
identity, and the exports-only missing-host-entry fallback are unchanged.

The first startup checkpoint adds **zero retained bytes** to the Instance,
Module or registry and allocates nothing. Its temporary `ModuleWithCode` holds a text slice instead
of a StoreCode reference, growing from two to three machine words (+8 bytes
of transient Rust layout on 64-bit; optimized stack/register use is not yet
measured). It is not stored in any retained data structure. Function
location-table queries and repeated `VMFuncRef` slot writes remain; there is
no initialization bitmap or same-engine Module cache. Eager loading uses the
same improved path. Root-owned release measurements must establish both the
gross startup benefit and the net eager/lazy difference; no speed or RSS
claim follows from this source change alone.

Focused source regressions cover serialized native reloads, dropping the public
Module handle while the Instance remains live, active and typed
passive segments, duplicate/global function identity, Wasm calls to hidden
functions under the exports-only policy, host and cross-module imports,
three Stores, wrong-Store/Engine rejection, dropped-segment traps, and
recovery after Wasm and host startup errors. The standard dependency build
does not enable Wasmtime's guest-debug feature, so private-debug fallback
has source-policy review rather than a runtime claim. Validation results
are retained in `native/startup/correctness-v2.log` and the lifetime-strengthened
`correctness-v3.log`: all ten `wasm_cast_checks`
tests passed, including both new startup tests and the previous recursive-type,
concurrent-load, cast, GC and trap checks. `git diff --check` and the agent path
check passed. `correctness-v1.log` preserves the initial 1/2 result: the new
test incorrectly expected an imported function's raw pointer to equal its
source handle. Wasmtime copies imports into instance-local records; the test
now checks repeated references within that instance and observable cross-module
calls. No production change was needed for that test correction.

## Borrow canonical singleton keys with no indexed references

A subsequent change targets the remaining inner key copies. The
measured production83 `map_types` phase is 6.680 M instructions for twelve base
batches; it includes all registration, map construction and metadata
canonicalization, not just key hashing. Registration already holds one write
lock for the whole module. No lock change is proposed.

For a module-origin singleton, the existing `TypeTrace` traversal now checks
for any indexed reference. A zero-reference key is unchanged by canonicalization,
so the lookup borrows its exact one-element type slice instead of copying the
signature or field buffer. All indexed singletons and multi-member groups use
the existing path. On a miss the borrowed type is fallibly cloned into an owned
key before original copies and registry mutation; there is no second lookup.
Hash/Eq, group/member identity, refcounts, rollback, locks and retained layouts
are unchanged. Host singleton registration retains its original path.

Historical shared-trampoline58ef artifacts contain 778 eligible nonempty inner
buffers across twelve batches (716 function signatures, 62 structs). Their 71
distinct modeled identities all occur in the saved runtime/top. This motivates
avoiding copy/allocation/free work on hits, but is not current83 hit traffic or
an instruction/RSS forecast. Classification replaces canonicalization's traversal
on eligible hits; misses add a read-only classification pass. Full hashing,
equality, per-module maps and final metadata canonicalization remain.

The evidence and bounded cost model are in
`/data/ferro-agents/lazy-warm-fix-20261101/native/type-registration-followup.md`.
A focused source regression adds generic-reference signatures, mutability
distinctions, indexed fallback and a same-layout two-member brand group with no
indexed fields; anchored/unanchored native reloads also drop public Modules
before execution. Independent source review found no blocker. All eleven
`wasm_cast_checks` tests pass in `native/borrowed-singleton-v1.log`, including
the existing empty signatures, subtype/recursive groups, wrong imports,
concurrent reload/drop, cast traps, GC and startup error recovery. Diff and
agent path checks pass. Fallible miss allocation/rollback ordering was checked
in source; there is no injected host-allocation failure test or new OOM claim.
Release performance remains unmeasured.

## Restore the transient code view's original width

A separate follow-up changes `ModuleWithCode` from `(&Module, &[u8])` to
`(&Module, &CodeMemory)`. This restores the original two-pointer width instead
of keeping a three-word slice pair. Compile-time assertions require both the
view and `Option<ModuleWithCode>` to occupy two machine words (16 bytes on
64-bit). Actual optimized stack/register use remains a compiler decision.

`from_raw` borrows `StoreCode::code_memory()` and the shared-instance path
borrows the original CodeMemory already pinned by its Module. Function lookup
forms the same text slice from that object. Private-debug selection, lifetimes,
range checks and all retained layouts remain unchanged. No allocation or cache
is introduced. This removes an avoidable transient representation increase;
it is not an explanation or fix claim for the measured startup RSS increase.
Independent source review found no blocker. Both size assertions compiled and
all eleven selected `wasm_cast_checks` tests passed in
`native/startup/thin-view-v1.log`; diff and agent path checks passed. Guest-debug
runtime coverage remains explicitly unavailable in the standard dependency
feature set; its unchanged private-code fallback has source review. Comparative
performance and the memory investigation remain open.
