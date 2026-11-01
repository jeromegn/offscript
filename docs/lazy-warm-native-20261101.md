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

Together, a singleton registry hit avoids two temporary container allocations
and the second deep type copy. The canonical type's internal parameter/field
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
