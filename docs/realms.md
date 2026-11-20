# Realms

Status: realm records, realm switching at calls, `$262.createRealm` and
`$262.evalScript` in the Test262 executor, and the realm-correct built-in
behaviors are in, including code that other realms compile at run time
(`new other.Function()`, `other.eval`, on the dynamic units of
`src/dynamic.rs`). Lane: realms. See [realm-policy.md](realm-policy.md) for compilation permissions, private host
policy keys, the browser-state audit and current call/resumption tests.
Code: `src/realms.rs`, the realm block
after `fs_call_explicit` in `vendor/jawsm/src/wasm.rs`.

## Requirements

- ECMAScript: every function object has a [[Realm]]; calling a function makes
  its realm the current realm (PrepareForOrdinaryCall, and built-ins run in
  their own realm), so objects and errors a callee creates use the callee's
  intrinsics. GetPrototypeFromConstructor falls back to *newTarget's* realm,
  ArraySpeciesCreate ignores another realm's `%Array%`. The agent shares the
  job queue, the Symbol registry and the well-known symbols across realms.
- A single-realm program must not pay: no extra indirection on property
  access, calls or allocation.
- The browser host (every iframe is a realm; same-origin iframes pass
  objects constantly) needs many realms in one heap as the normal case,
  realm creation cheap enough for every iframe, and an explicit host
  interface for which heap a realm joins.

## Where realms live: one runtime instance per agent cluster

A realm is a record inside the one runtime instance of a Wasmtime `Store`,
not another instance. Separate runtime instances in one store were the
obvious alternative (`docs/runtime-split.md` sketched it) and fail on
agent-wide state, every piece of which is per instance:

- exception tags: a `JSException` thrown by one instance's code is not
  caught by another's handlers;
- linear memory and the name table: property keys are data offsets of
  interned names, and a unit's names are registered with one instance, so
  an object created by one realm would have different keys for the same
  name in another;
- well-known symbols and the `Symbol.for` registry would be per instance,
  which breaks iteration and every symbol-keyed protocol across realms;
- code tables: `Function.func` is an index into the instance's table;
- the job queue, shape transition caches and identity hash counters.

Canonical GC types would let objects flow between instances, but each of
these would need importing and sharing, which is a single instance with
extra steps. So: **one Store, one runtime instance, many realms**. The
Store is the unit of a GC heap, which in the browser maps to the HTML
spec's agent cluster (a group of same-origin windows that can reach each
other's objects synchronously).

## Representation

### Agent and realm state

The runtime reads intrinsics from about 100 Wasm globals
(`global_object_prototype`, `fs_type_error_prototype`, ...), referenced
some 1,100 times in `wasm.rs` alone, plus `global_scope` and `global_this`
(about 500 more), and 500 `create_error` sites. Rewriting those reads to go
through a realm pointer would add a load to allocation paths such as
`create_object` and `new_function`, which every program runs constantly.

Instead the **running realm's state stays in those globals**, and a
`$Realm` record keeps a copy of every per-realm global for the realms that
are not running:

```
struct Realm { tag: i32, values: mut anyref, host_id: mut i64 }  // values: (ref $RealmValues)
```

`src/realms.rs` classifies the runtime's mutable globals when the runtime is
built: every reference global is per-realm unless it is agent state (an
explicit list: execution-context state such as `current_function`, the job
queue, the registry and well-known symbols, shape caches, the `[[ErrorData]]`
brand, host bookkeeping, per-site caches of the translator); numeric globals
are agent-wide except the three that describe a realm's global environment
(`fs_global_slot_count`, `fs_global_property_hints`,
`fs_global_lexical_filter`), the pinned typed-array length slot, the iterator-close and JSON prototype
proof scalars, and the browser-only `bp_eval_allowed` gate.
The original implementation had 101 reference and 3 numeric globals; the
classifier derives the current set from the installed runtime. New intrinsic globals become per-realm without any edit. It then
generates the record type `$RealmValues` (one typed, nullable field per
per-realm global, so that copying needs no casts), `fs_realm_save`,
`fs_realm_load`, `fs_realm_reset` (each global's initializer),
`fs_realm_allocate` and `fs_realm_find` (the counterpart of an intrinsic in
another realm), replacing stubs in `wasm.rs`.

A non-running realm's record is always current: `fs_realm_enter` saves the
running realm's globals into its record before loading the target's.

### Cache ownership in linked Browser code

The audit starts with the descriptor and interpreter integration at `8f65b1d7` and includes the range through the held object-construction change `93dce983` and the key-cache repair `09a506d3`. The rows group related readers and writers of the same proof. “Store” means the one runtime instance and its heap, linear memory and code tables. A unit's native code may be shared between Stores, but its imported globals, relocated names, site addresses and live Functions belong to the destination Store.

The cache keys have four different lifetimes. **Layout IDs, positive canonical name offsets, watched map IDs and lazy namespace IDs are Store-local.** Layout and lazy IDs increase monotonically. A watched map ID identifies one map regardless of which realm reads it. Exhausting the watch identity/epoch range disables the proof. **An object's values, prototypes, scope and intrinsics follow that object or realm.** A layout proves ordered keys and attributes and says nothing about the values or prototype of another object with that layout. **A negative key or dictionary ordinal belongs to its map.** **A linear site address, Wasmtime instance slot or native table range belongs to its current link.** Maintenance can recycle released storage and slots after its liveness checks. A new realm can reuse the same embedder-supplied document ID but gets a new engine realm tag. The tests deliberately reuse the host ID.

| Cache family | Storage and key | What validates the result, and what survives retirement |
| --- | --- | --- |
| 1. Active realm and host entry | Per-realm GC bank, Store globals for the active record/tag and optional host key. The prepared copy plan and export handles belong to the Wasmtime instance. | The host fast path validates the instance, bank layout and collector contract. Both paths restore the target bank and advance the global-read epoch. Dropping the last live reference releases the realm. A recycled host ID conveys no cached value. The idle-job check uses the Store's actual queue. |
| 2. Global binding records and lexical slot hints | Banked global scope, slot table/count, property map/table, hint and lexical filter. Store read epoch, shared property records and unit-local global read hints. | A read of a lexical slot checks scope/epoch, initialization and binding metadata. Data-property reads use the live property. Realm changes, binding changes and clearing disposable roots invalidate the appropriate records. A `with` object environment checks the actual object and unscopables. |
| 3. Interpreted resolved variables and register locals | Bytecode read/write/init sites encode a global way or a scope distance and slot. The register window belongs to the activation. | The global case checks the active read epoch. The scoped case checks the reached environment and key. Only proven locals bypass scope lookup. Pop removes the frame's roots. A callee sharing code gets its own scope or reads its actual caller operands under a projection proof. |
| 4. Canonical text and key identity | Store name table/index and admission counters. The define/query last-string and two static-string identities and their offsets are Store globals. The older string/offset lookup arrays are banked together. | Identity serves an immutable spelling. Combined linked and admitted names outlive realm retirement. Admission of computed spellings caps at 32,768 names and 524,288 UTF-16 units. Reusing a host ID cannot change a canonical offset. |
| 5. Dictionary filters and late aliases | Physical key-presence bits on the map, prefix/length summaries, exact misses and local text/index in its interner. | A clear bit excludes a key. An inconclusive result checks the owner's entries or text. Append/promotion updates the index and invalidates exact misses. GC frees both with the owner. Queries of a foreign dictionary use that same dictionary. |
| 6. Layout transitions, filters and slot indices | Store transition table keyed by parent layout, canonical key and flags. A shape has ordered keys, attributes, a key filter, recent child and optional ordinal index. | Compare full transition key, parent and flags. A slot hint checks the receiver's key and size. Recent-child replacement can cost a lookup. The 32,768 transitions and 262,144 key/attribute words persist through retirement. They contain no instance values. |
| 7. Named own data reads and writes | Unit/site cells in linear memory, consumed by the native reader, interpreter and fused register reads. A dictionary may supply an ordinal hint. | A compact hit checks the receiver shape and loads its live value array. A dictionary must validate the current entry, key and descriptor. Changing an object, or reading an equal layout in another realm, cannot substitute a prior value. A new linked cell starts empty. |
| 8. Inherited methods, cached absence and `typeof` | Same 32-byte named site representation. Store secondary table of 4,096 chain entries and 1,024 holder entries. | Guard the layout or watched receiver, actual first prototype's identity and mutation epoch, then read the live holder slot. Reusing an absence across layouts also needs a conclusive own miss. Global, exotic, proxy and unstable chains take the appropriate lookup. GC clears disposable holders and invalidates their proofs. |
| 9. Ordered names for enumeration | Store directory `fs_shape_names` indexed by immutable layout ID and its 8,192-unit budget. | Only complete compact layouts publish. Each immutable internal snapshot costs one unit plus its enumerable key count. Public results get their own container. The same layout can reuse the snapshot after the first realm dies. The directory grows geometrically to cover the highest cached ID, at most 65,536 references. |
| 10. Enumerated and numeric string hints | The primitive String carries a positive name offset and six-bit suggested slot. Non-indexable or oversized keys use normal lookup. | Check the receiver representation, current size, actual key and attributes before using the suggested slot. A mismatch uses the same canonical spelling. The producer emits these ordinals only for compact layouts of at most 64 keys. GC moves the wrapper with its hint. |
| 11. Prototype permission for keyed adds and for-in | Store `fs_terminal_misses` with 64 triples (name, terminal map ID, epoch), and one for-in parent ID/epoch. An iterator with a pending snapshot records deletion state. | Adding requires an extensible receiver with a complete layout and a matching default-data child or a valid new transition. An absent parent or a proof for the actual terminal map excludes setters/read-only inherited keys. Watched edits invalidate the proof. Deletes prompt live enumeration checks. Numeric rows retain no prototypes. |
| 12. Ordinary literals and compact descriptor bags | Realm's 256-entry `fs_literal_shapes` table, keyed by a layout recipe hash. Bytecode operand names are relocated at link. | Check count, all names in order and attributes. Allocate fresh values with the active realm's prototype. Dropping a realm loses its literal table, while its structural transitions may remain. |
| 13. Constructor and field-run sites | Constructor site pins the actual constructor, Store field cache table and count, unit/site identity, structural shape references. | Check constructor or initial receiver layout, prototype/epoch and source-site ownership before using projected slot positions. A `NewSite` pin is disposable. Store field metadata (4,096 records) holds shapes and numeric IDs. Relinks can reuse a bounded record only after checking its source site, mode and ordered names. The record can outlive its creating realm. |
| 14. Own queries and descriptor projections | Store fallback shape ID/key/slot and per-unit own-query cells (12 bytes of data). Descriptor flags returned in `fs_own_view_state` are immediately copied to the activation. | Shape plus canonical name proves an own slot or its absence. Dictionary hits check the live entry. A descriptor result checks intrinsic/realm as needed and reads live flags/value. Projection must materialize if a call or inherited read can observe the descriptor. No slot records a prior property's value. |
| 15. Reflected descriptors and bulk definition | Banked data/accessor, value/configurable and bulk source/target layout references. Literal recipes are immutable code operands. Other descriptor objects are read by their actual layout. | Match schema, representation, attribute prefix and actual descriptor shape. Read every value from this call. Fresh descriptor objects have this intrinsic's realm prototype. Null-prototype input needs no inherited-field proof. Pins die with the bank. |
| 16. Descriptor prototype permission | Store `fs_descriptor_parent_id` plus `fs_descriptor_epoch`. | One verified ordinary terminal prototype lacking all six descriptor names. Check exact watched identity and current epoch. A mutation invalidates and a foreign prototype has its own identity. |
| 17. Intrinsic and argument-method slot hints | Store numeric `fs_create_method_slot`, `fs_define_method_slot`, `fs_arguments_slice_slot` and `fs_arguments_call_slot`. Argument vectors, saved actuals and virtual arguments objects belong to the call. | Bounds, actual key/data entry, intrinsic identity, expected receiver/prototype and actual argument count precede a shortcut. A stale ordinal can only miss. The result uses the current values and applicable realm. |
| 18. Call feedback, projection and bound/collection dispatch | Unit/bytecode header, certified body and scalar target metadata. Bound functions own their target/receiver/args. Object map identity is Store-issued. | Verify the actual Function's code, flags, realm and scope/window requirements. Collection shortcuts check intrinsic and internal brand. The live JS closure supplies captures. Watchers and promotion checkpoints still run. Active functions/frames protect code through maintenance. |
| 19. Decimal strings, hash and flat equality | One Store directory for 10–255, at most 9,544 live GC bytes including the immutable Latin-1 backing. Cached length/hash or shared flat span lives on the primitive. | Integer selects disjoint immutable digits. A hash mismatch rules out equality. Equal hashes require content or backing/range equality. Primitive storage has no realm reference. Strings in live maps remain valid across GC. |
| 20. Typed text and result delivery | Process-wide immutable binding signature/name-ID configuration, Store-local `bp_text_cache_N`, backing and exact kind. Numeric tuple lanes are Store scratch; the reference-valued text lane follows the active bank. The installer must copy the lanes before another call or getter. The calling-realm mirror follows entry/restore. | Each host call still obtains its own result. For at most seven Latin-1 units the key encodes every byte and the length. Larger hits verify width, length and bytes against the saved backing. A rooted local snapshot survives re-entry. One cached result per configured text-producing operation (up to 256 units) survives until replacement or Store destruction. |
| 21. Lazy bodies, checkpoints and installation | Store-indexed code directory, unit namespaces, frame heat, Store/serial tickets and destination relocation. A host can share a separately bounded compiled-history index between visits. | Function objects retain their real scope/realm. Retiring ordinary units cancels their tickets. A live/reusable eval or Function unit keeps its published bodies. Instance/table slot reuse obeys the live-code census. History adoption has a separate replay investigation. This audit exercises promotion without adopting history. |
| 22. JSON key and prototype caches | Store parse/stringify scratch and structural quoted-key caches. The three intrinsic-prototype `toJSON` absence bits (`fs_json_protos`) and their epoch (`fs_json_protos_epoch`) are banked together. | Only the canonical watched Object/Array/Function chains can reuse the proof across calls. Replaced chains are examined anew. Other receivers use their actual chain. A retiring realm takes its prototype proofs with it. |
| 23. Array iteration and closing | Per-realm iterator-method pins, `fs_array_return_checked` and `fs_array_return_epoch`. The mutation clock is Store-wide. | Exact live cells protect iteration. Close also checks the actual prototype, empty own map and the watch epoch at the last successful walk of that chain. Retirement drops the pin and proof. Conservative Store-wide disabling flags for intrinsic shortcuts can send a clean realm to the general path. |
| 24. Equality, truth and quoted `typeof` sites | The unit contains code for the immediate kind or literal from its source. The unshadowed-undefined proof belongs to the lexical body and is omitted in dynamic scopes. There is no mutable operand-kind feedback, previous receiver, Boolean result or realm-owned value at a comparison site. | Each call tests its actual operands. Numeric equality checks NaN and signed zero. A Function's host marker leads to the active runtime's callable semantics. Constructor shortcuts check the actual constructor and its home realm. |
| 25. Canonical string comparisons | A deferred literal of up to 64 UTF-16 units may use an existing name in the **Store** at placement. Otherwise its offset refers to the unit's own immutable data. The optional enumeration-name hint lives on the **string**. | Equal relocated offsets prove equal immutable text within that Store. Different offsets can name the same text and fall through to content comparison. Cached deferred bodies contain fixups. They acquire addresses anew for each Store. The hint contains no realm or object reference. Two surviving strings can share a raw immutable backing array after a content comparison. That array stores code units and has no JavaScript prototype. |
| 26. WebAssembly namespace, constructors, prototypes and JSTag | The lazy native facade uses the active realm’s traced intrinsic bank. Its fourth slot holds the JS wrapper for the Store’s native exception tag. | First exposure through the namespace or a Wasm export creates a wrapper with this realm’s `Tag.prototype`. Re-exports reuse it even after deletion of the namespace property. The wrapper dies with its last JS reference and realm bank. The underlying Wasmtime tag lives until Store destruction so JS exceptions can cross modules and realms. |

#### Differential tests and failures

`realm_audit_cache_generations` uses the embedding API. The same JS body runs from the installed Browser image, the same linked entry called first in the root and then in its child, indirect eval, a Function constructor and a root closure invoked on child objects. Each fresh child gets the same host ID. The runtime tag changes. Each turn compares output to a fresh Store with the corresponding input and checks the expected values, key order and types independently. The child runs again after the compilation checkpoint. Maintenance and full GC follow each child, with exactly one live Realm required. The two runs cover 32 generations each at thresholds infinity and two. The latter requires a recorded native installation. No compiled-history offers are adopted.

The defaults test copies `completed: false` using a variable key and a read-before-write onto both an ordinary fresh object and one with an explicit prototype. The two inputs alternate across generations with different lexical values, prototype methods, iterator closing behavior and typed text results. It checks a separately compiled `with (obj || {})` lookup, `in`, own membership, direct and `typeof` reads. Separate cases check an inherited setter installed after a keyed add, a dictionary with a local spelling, lexical slots, field-run construction, descriptor bags, a bound collection method and borrowed functions. Existing Browser regressions cover global deletion, proxy traps, foreign intrinsic error realms, retirement of dynamic namespaces, interrupted checkpoints, collector reachability and portable versus prepared realm transfer.

| Failing operation on the merged baseline | Observed result and repair | Can it explain the reported template? |
| --- | --- | --- |
| Typed binding with a packed string result | Root received `"missing"`; child received `"denied"`. When root requested `"denied"`, its cache returned `"missing"`. The i64 result key had followed the child but the cached wrapper had followed the root. The wrapper, backing and exact key now all belong to the Store. A second regression uses long repeated Latin-1 prefixes of different lengths. | This can change a string returned by a typed host operation. The reported copy uses JS source fields and a boolean, with no observed typed string result providing its key. |
| JSON intrinsic prototypes in two live realms | The root's stringify of a nested array primed an absence. A child with its own Array.prototype.toJSON then serialized the array as `[1]`, skipping its method. Both the three proof bits and their saved epoch now follow the realm whose intrinsics were examined. | The defaults copy and with-environment read have no JSON stringify step. |
| JSON with an inserted intermediate prototype | Root installed a child object above Array.prototype, then warmed stringify. Adding toJSON to that object in its home realm left the result `{"nested":[1]}` instead of `{"nested":7}`. The clock only watched the three intrinsic maps. Persistent reuse is now restricted to exactly those chains. Custom chains are examined on the next stringify. This issue also applies to a replacement ancestor from the same realm. | Requires a changed prototype chain and serialization. |
| IteratorClose after a foreign proof refresh | Root closed an array iterator, then installed a return method. After a child closed its clean iterator, root skipped the new method (0 calls instead of 1). The prototype reference and its saved epoch now occupy the same bank. The shared watch clock still notices mutations made from anywhere. | The defaults loop is for-in. It never closes an Array iterator. |
| Enumerating one three-key layout in a second realm | The remaining Store quota fell from 8,160 to 8,156 for an already known layout. The ordered snapshot was banked separately from its lifetime quota. One shared directory now charges four units once, then zero for later realms. A full quota falls back to computing the names. | A redundant charge affects work and allocation only. Both paths produce the same keys. |

The Browser bank has a 16-byte stride. Moving three proof scalars into the bank and one enumeration reference out changes its size by **+32 bytes per materialized realm** before any typed bindings. A configured packed string result also removes two 16-byte reference fields per realm. The existing kind word remains in the runtime image. The Store can retain one immutable result per operation and one enumeration directory, with no route through either cache to a document or JS function. The change adds no per-object, per-call or per-site storage.

#### Instruction measurements

The comparison is against `6f5b2a6f`, the merge before the ownership fixes. Both executables include the held call and object-construction changes. These are user-mode instructions on CPU 9. The JSX rows subtract their page callback control. The typed rows include the driver and callback, as in the typed-bindings study. Each pair is before → after.

| Linked child operation | Promoted | Tier 0 |
| --- | ---: | ---: |
| React factory | 6,109 → 6,109 | 18,319 → 18,319 |
| Redux factory | 6,089 → 6,089 | 17,347 → 17,348 |
| Enumerate five fields | 301 → 301 | 3,973 → 3,973 |
| Add five enumerated fields | 1,722 → 1,722 | 5,448 → 5,448 |
| Typed literal-name getter | 612 → 612 | 1,450 → 1,450 |
| Typed handle-only getter | 600 → 600 | 1,291 → 1,291 |
| Typed realm-aware keyed getter | 621 → 621 | 1,459 → 1,459 |
| Fresh 32-unit typed reply, Latin-1 | 1,047 → 1,047 | 2,241 → 2,241 |
| Fresh 32-unit typed reply, UTF-16 | 1,042 → 1,042 | 2,236 → 2,236 |

The foreign `Object.getPrototypeOf` loop from the realm-policy study took **4,910.8 → 4,916.3** instructions per round trip (three paired 200,000-iteration samples after warm-up, zero-work process subtracted). It includes two realm switches. The additional proof fields change the bank transfer size. The named-property and typed-result hot paths acquire no new realm guard.

| Eager linked child measurement | Before | After |
| --- | ---: | ---: |
| Close a clean Array iterator after one item, per iteration | 2,442 | 2,441 |
| Stringify a small object with a nested array, per iteration | 5,043 | 5,042 |
| Same stringify with an extra ordinary ancestor above Array.prototype | 5,043 | 6,285 |
| Repository micro-json-stringify, compact and indented, complete driver | 89,723,019 | 89,679,705 |
| Repository app-json, complete driver | 1,117,361,973 | 1,117,107,112 |
| App-json with fetched input, complete driver | 887,359,029 | 887,141,296 |

The three small loops ran 32,768 iterations; their loop control took 10.2 instructions on both builds. The modified chain costs about **1,242 extra instructions per stringify** in this fixture because the writer checks it again. Reusing that answer would require watching every additional mutable map whose absence contributed to it. The three application/benchmark digests matched. These instruction counts exclude linking.

All 928 JavaScript regressions, 729 library tests and 29 CLI tests passed. The encoded interpreter corpus passed all 1,856 cases at both thresholds (133,202 entries and 10,016 compilations at two; 26,872,695 entries and zero compilations at infinity). The agent-worktree check passed. The gate against `main-d7e54c62-ferroscript` passed 54/54 comparisons.

No history-free run produced the reported `ReferenceError: completed`. Both tiers also passed the defaults-copy churn on the unmodified merge. The confirmed failures above establish independent cache faults. They do not establish what went wrong during the embedder's history-adopted run.

### Function [[Realm]] without a new field

Function objects carry no realm pointer (it would grow every closure).
Two pieces of existing state identify the realm instead:

- **Tag.** `Function.strict` used bits 0..3; bits 8..31 now hold the
  realm's tag, stored by `new_function` from `fs_realm_tag` (a global read in
  place of the constant 0). The first realm's tag is 0; realm *n* has
  `n << 8`, so 16,777,214 realms can be created per store (then
  `RangeError`). The writers of `strict` preserve the tag.
- **Record.** Every function's scope chain ends at its realm's global scope.
  The global scope's parent is an empty sentinel scope whose only entry is
  the `$Realm` record (`fs_realm_link`); `fs_function_own_realm` walks to it.
  Name resolution reaches the sentinel only for unresolvable references,
  and its size is 0, so the lookup fails immediately there. The first realm
  is linked when the second is created.

There is no realm table: a realm stays alive exactly as long as something
reaches one of its functions, objects or its record, and the GC frees it
afterwards (200 realms created and dropped in a loop leave the peak RSS
unchanged).

Functions whose scope is detached (callable proxies, bound functions,
`Proxy.revocable`'s revoker, the internal `Call3` forwarder) have no
[[Realm]] of their own: proxies and bound functions run in the caller's
execution context, as the specification requires ("honoring the Realm of
the current execution context"). The slow path re-tags such a function with
the running realm's tag and calls it without switching.

### Switching realms

All calls of a function object go through `fs_call_explicit` (and its
scalar-argument copy, which `src/call_arguments.rs` now also derives for the
slow path):

```
if fs_realm_count != 0 {
    if ((function.strict ^ fs_realm_tag) & -256) != 0 {
        return fs_call_in_function_realm(function, this, arguments, meta);
    }
}
```

`fs_realm_count` counts realms created after the first. In a module that
cannot create realms (every whole module without a host hook, such as the
CLI's output and the Zoo workloads), `src/realms.rs` makes `fs_realm_count`
and `fs_realm_tag` immutable zeros, which `lookups::specialize_configuration`
folds, and removes every `if fs_realm_count != 0` block from the runtime.
Hot functions are written so that the result is byte-identical to the
code before realms (`fs_function_with_strict`, `fs_binary_prototype`,
`fs_constructor_prototype`, ...): Wasmtime inlines by Wasm body size, a
callee's bytes count against a 2,000-byte budget, and a few extra bytes in
small hot helpers measurably changed which calls of the Zoo workloads were
inlined (splay and raytrace +0.4-0.6% in instructions until they were
removed). The separately compiled runtime and Test262 modules keep the
globals mutable: a single realm then costs one global load and a not-taken
branch per call. With several realms, a same-realm call adds a load, xor,
and and branch. `fs_call_in_function_realm` finds the callee's record,
enters it, calls `fs_call_explicit` again (whose check now passes) and
re-enters the caller's realm on normal and exceptional exits. Calls are the
only switch points: getters, setters, Proxy traps, iterator protocol calls,
promise reactions and generator resumption all call through
`fs_call_explicit`, and direct calls that bypass it (self tail calls) stay
within one function and therefore one realm.

### Creating a realm

`fs_realm_create` (and the JSFunc `fs_create_realm_builtin` that hosts may
bind) materializes the first realm's record on first use, saves the running
realm, allocates a record with the next tag, resets every per-realm global
to its initializer, runs `install_globals` and then the JavaScript preludes
(`fs_realm_prelude`), saves the new realm and re-enters the caller's. It
returns the new realm's global object. Agent state set by the installers is
created once: well-known symbols and the `[[ErrorData]]` brand are only made
when absent. Intrinsic identity caches are disabled while a realm is
partial.

- **Separately compiled runtime.** Its `init` is exactly the preludes, so
  `fs_realm_prelude` calls it again.
- **Whole modules.** `init` runs the preludes and then the program.
  `backend::start_scripts_with_hook` marks the program's start in `init`
  with `if fs_realm_preludes_only { return }`; realm creation runs `init`
  with the flag set. Whole modules get the generated functions only when a
  host hook can create a realm (today: the Test262 instrumentation), so
  ordinary programs keep the stubs. The Test262 executor compiles a batch as
  a whole module when any case cannot be a unit, so this keeps realm tests'
  statuses independent of batch composition.

## Every intrinsic read, by kind

| Kind | Examples | Realm handling |
| --- | --- | --- |
| Allocation with the running realm's prototypes | `create_object`, `create_array`, `new_function`, `create_error`, primitive boxing, iterator and promise objects | Correct by switching: the callee's realm is running. |
| The running realm's global environment | `global_scope`, `global_this`: name resolution, sloppy `this`, global declarations | Same. |
| GetPrototypeFromConstructor fallbacks | `fs_binary_prototype` (Array, String, Boolean, Number, binary data...), `Reflect.construct`, `Array.from`, `Iterator`, `new F()` with a non-object `prototype`, derived constructors' base receiver | `fs_realm_intrinsic_for` / `fs_intrinsic_default_for`: take the same per-realm global of newTarget's realm (`fs_realm_counterpart` maps a value to its slot). These run only when `prototype` is not an object; for a compiled `new`, `fs_constructor_prototype` returns the fallback itself. OrdinaryHasInstance reads the actual property. An object on the left and a primitive constructor prototype throw TypeError in every realm. |
| Identity predicates that decide semantics | `fs_is_intrinsic_constructor` (cached in `strict` bits 2..3), `fs_is_error_constructor`, `fs_intrinsic_default_prototype` | Evaluated in the constructor's own realm when it is not the running one. |
| Pristine fast paths | `fs_array_species_is_default`, `global_array_values`, `fs_builtin_apply`, `fs_regexp_exec`, `fs_array_plain_hole_safe` | Compare with the running realm's intrinsics; another realm's objects take the general path, which is correct. `fs_array_indexed_prototype_clean` is agent-wide; private intrinsic-prototype marker bits make writes to any realm's prototypes invalidate it without retaining those prototypes in an agent list. |
| ArraySpeciesCreate step 4 | `prepend.js` `arraySpeciesConstructor` | `JAWSM.ArraySpeciesForeignArray(C)`: another realm's `%Array%` becomes undefined. |
| Constructors written in the preludes | Map, Set, WeakMap, WeakSet, WeakRef, FinalizationRegistry, Date, Promise | `fs_js_intrinsics`, a per-realm list of each constructor and its prototype, filled from the global object right after the preludes run (`fs_register_js_intrinsics`, at the program start of a whole module, in `fs_runtime_start` and in `fs_realm_create`). `fs_intrinsic_default_prototype` consults it, and `fs_intrinsic_default_for` takes the same entry of newTarget's realm. This also fixes `Reflect.construct(Map, [], C)` with one realm, which fell back to `%Object.prototype%`. |
| Dynamic functions | `Function`, `GeneratorFunction`, `AsyncFunction`, `AsyncGeneratorFunction` (`src/dynamic.rs`) | Without an object `newTarget.prototype`, the new function's intrinsic prototype is mapped to newTarget's realm. |
| Lazily materialized objects | a function's `prototype` object (`fs_function_properties`), an arguments object's `callee` (%ThrowTypeError%) and `@@iterator` (`fs_arguments_properties`) | Materialized in the function's realm when another one is running; arguments objects keep their callee for this, also when unmapped. |
| Intrinsics the preludes capture | `prepend.js` `$Array`, collections, Date, promises | Per realm: each realm runs the preludes. |
| Agent-wide by specification | well-known symbols, `Symbol.for`, job queue | Shared. |

Template objects now use a per-realm map across native/interpreter execution,
linked code and promotions; see [realm-templates.md](realm-templates.md). The
first-realm native fast cache is cleared before a second realm is created,
and intrinsic prototype watchers use private bits instead of strong roots.

Known gaps: the TypeError of a derived constructor
returning a non-object and the ReferenceError of an uninitialized `this`
belong to the callee's realm, while [[Construct]] throws them after the
callee's context is gone, in the caller's realm (they are thrown from the
constructor's own code; 4 Test262 variants).

## Cost model

Single realm, per operation:

| Path | Single-realm module | Realm-capable module, one realm |
| --- | --- | --- |
| `fs_call_explicit` | unchanged | `global.get $fs_realm_count`, `br_if` |
| `new_function` | unchanged (`i32.const 0` after folding) | `global.get $fs_realm_tag` |
| closure creation, `new F()`, GetPrototypeFromConstructor fallbacks, identity predicates | unchanged | one gate each |
| `Reflect.construct`, `Array.from` construction, derived-class base receivers, `Iterator` | one more argument on paths that were already cold | the same |

Measured with whole modules (CLI configuration, `perf stat -e
instructions:u`, 20 M iterations of a function containing the loop): a
method call loop took 1,979 instructions per iteration before and 1,980
after, and a `new V(i).x` loop 4,770 and 4,768. Before folding the realm
globals, the same loops paid about 5 instructions per call.

Code: the realm functions add about 4.4 KB (0.3%) to every program, as
dead code in single-realm modules; whole modules without a host hook do not
get the generated record functions (about 3 KB more in the runtime and in
Test262 modules). One new name (`ArraySpeciesForeignArray`) pushed crypto's
name count over a power of two, which doubles its string index (32 KiB,
+2.0% `wasm_bytes`); any next name in any lane would.

Several realms (Test262 executor configuration, which disables Wasmtime
inlining; `perf stat -e instructions:u`):

| Measurement | Instructions |
| --- | ---: |
| `Object.getPrototypeOf(o)` loop iteration, one realm | 6,450 |
| the same with a second realm alive | 7,250 (the extra 800 are the copying collector copying the second realm's live intrinsics; the Wasm code differs by about 30) |
| the same calling the other realm's `getPrototypeOf` | 8,670: a cross-realm call costs about 1,420, two switches of 104 globals each (7,900 when the record was an `anyref` array and loads needed a cast each) |
| creating a realm, then dropping it | 12.9 M (0.6 ms): 60% runtime code (`install_globals` and the preludes), the rest mostly GC |

A live realm's intrinsics occupy roughly 0.3 MB of GC heap (100 live
realms raised the peak RSS by 29 MB).

A switch saves only the globals that can change after the realm was
created; creation saves them all (`fs_realm_save_all`). `volatile_globals`
proves the rest constant: a global is skipped when every function that
writes it (structured `global.set`s and raw instruction text) runs only
during realm creation, meaning it is reachable from `install_globals` only
and is neither referenced (`ref.func`), exported nor in a table. Units are
compiled later, so the per-realm globals their code writes are listed
(`UNIT_WRITTEN`: the Test262 hook's `Test262Error.prototype`). That leaves
11 of 104 globals in the script runtime (the global environment's caches,
the prelude constructor list, Promise's and AsyncDisposableStack's
intrinsics, which natives the preludes call set), and a cross-realm call
went from about 1,420 to 1,040 instructions. Loading still copies all 104;
reading cold intrinsics through the record instead of globals would leave
about ten to load.

Creating a realm runs the installers and the preludes again. A profile of
200 creations: property map stores and lookups (`propertymap_set`,
`propertymap_get`, `variablemap_get`, `set_property`) take about 30% of all
instructions, the copying collector about 15%; no single cost stands out.
Creating intrinsics lazily, or cloning a pristine realm's object graph,
would cut it; both are larger projects.

**Data offsets.** Property keys are data offsets, and the lookup slot
caches index them by `(key ^ (key >> 9)) & 511`. One name added to the
runtime moves every later name, including all of a program's, and can
change which hot names collide: a `JAWSM.RegisterIntrinsic` native (17
characters) cost raytrace 8.4% in instructions, with
`fs_get_property_value_walk`, `fs_global_own_property` and
`get_variable_slow` growing, and nothing else changed. The registry
therefore reads the constructors by names the preludes already have. The
caches' sensitivity to unrelated name insertions is a hazard for every
lane; a less offset-sensitive index (a better hash, or two-way sets) would
remove it.

## Hosts

### Test262

`$262.createRealm()` creates a realm, defines `$262` on its global object
and returns it. Edits to the protected adapter, kept minimal:

- `scripts/test262-bootstrap.js`: `$262` is built by `host(global, ...)`
  from the given realm's ArrayBuffer operations (`Reflect.apply` stays the
  first realm's, which keeps the bootstrap visibly free of RegExp use for
  `src/feature_use.rs`); `createRealm` exists when the executor binds
  `__fs_test262_create_realm` (as it binds `__fs_test262_html_dda`, and like
  it audited as harmless in `src/feature_use.rs`), and the new realm's `$262`
  comes from the same function.
- `src/conformance.rs`: `instrument` calls `realms::instrument_test262`,
  which binds the const global in every realm.
- `scripts/test262.py`: the structured executor no longer blocks
  `createRealm` or `evalScript`.

`$262.evalScript(source)` compiles the source as a script unit
(`DynamicKind::Script` in `src/units.rs`: ordinary ScriptEvaluation, with
GlobalDeclarationInstantiation against the target realm's global
environment, and the completion value as the result) through the running
store's dynamic-unit compiler, and runs its entry with the target realm
entered (`__fs_test262_eval_script(realmFunction, source)`, bound only in a
runtime that compiles code at run time). Each realm's `$262.evalScript`
passes `global.Object`, captured before any test code runs there, to name
its realm. A SyntaxError is the target realm's.

### Browser

- **Store per agent cluster.** All same-origin windows that can reach each
  other synchronously share one Store and one runtime instance; each window
  (top-level page or iframe) is a realm in it. Creating an iframe is
  `fs_realm_create` in the parent's Store, never a new Store; the host API
  makes this explicit (`create_realm(store) -> RealmHandle`, where a
  handle roots the realm's record and global object). Cross-origin windows
  live in separate Stores and exchange data only through host-mediated
  messaging (structured clone for `postMessage`), so the design never needs
  a reference from one Store into another.
- **Running scripts in a realm.** A host enters the realm
  (`fs_realm_enter`) around a script unit's entry, which captures
  `global_scope` at entry, and leaves it afterwards; event handlers and
  callbacks are function objects and switch by themselves when called.
- **WindowProxy.** A browsing context's `window` must survive navigation,
  when its realm and global object are replaced. The host would represent
  WindowProxy as an exotic object forwarding to the current global; the
  realm record itself needs nothing for it.
- **Tradeoffs.** The GC heap is shared by the cluster: one window's
  allocation rate drives collections that copy every window's live data
  (with Wasmtime's copying collector, collection work is proportional to
  the whole cluster's live heap; each realm's intrinsics add about 0.3 MB),
  and pauses stop every window of the cluster. Memory cannot be attributed
  or limited per window, and a window cannot be forcibly torn down: closing
  an iframe drops the host's handle, and its realm is freed only when no
  object of the cluster reaches it, as in browsers. Isolation between
  windows is the language's (same-origin windows may share objects by
  design); isolation between clusters is the Store's.

Tests: `realms::tests` runs a script that checks the behaviors above
through the executor's unit and whole-module paths, and a second one with
`evalScript`, other realms' dynamic code and constructor defaults through
units (`cargo test --lib` runs in the merge gate); the classification test
pins which globals are per-realm.

## Measurements

Test262, shipping configuration (selection: every file using `createRealm`
or `evalScript` or tagged `cross-realm`, 214 files, 401 variants):

| Step | Passes |
| --- | ---: |
| Before realms | 4 |
| Realms (`$262.createRealm`, switching, built-in behaviors) | 182 |
| With dynamic units on trunk (`324fdf6`) | 300 |
| Lazy objects in their own realm, dynamic functions' default, prelude constructor registry | 344 |
| `$262.evalScript` | 385 |

The same counts hold unoptimized. The remaining 16 variants: 8 need
SharedArrayBuffer, 4 are the derived-constructor errors above, and 4 are
GlobalDeclarationInstantiation details that `evalScript` exposes, not
realm-specific (a `let` after a var declared by sloppy eval; a function
declaration over a configurable global property). Against the trunk
statuses at `324fdf6`, the stratified sample (559 variants, 549 passes) and
the Map, Set, WeakMap, WeakSet, WeakRef, FinalizationRegistry, Date,
Promise, Reflect, Function, GeneratorPrototype, eval, arguments-object and
global-code directories (6,387 variants, 6,324 passes, 95 new) have no
regressions.

Zoo user-space instructions against `324fdf6` (`perf-gate.py`, CPUs 20
and 21): raytrace +0.0%, richards -0.1%, navier-stokes +0.0%, deltablue
+0.1%, splay +0.3%, crypto -0.3%; outputs +0.1%. Earlier, against `6d231c1`:
raytrace +0.2%, richards +0.1%, navier-stokes -0.0%, deltablue -0.2%,
splay -0.2%, crypto +0.2%; outputs +0.3% (crypto +2.0%, a doubled string
index).

## Runtime export handles

The Rust host entry paths use Wasmtime's `get_cached_*` methods for fixed
export names. The first lookup for a key resolves the name through the
module's export table. The instance keeps the resulting function, global,
memory or table handle, or records that the export is absent. A realm switch
changes the values held by the globals and can reuse the same handles. A
second instance in the same Store has its own handles, and releasing an
instance drops its cache before its slot is reused. The cache occupies one
pointer slot per instance, allocates on first use and holds up to 256 entries.
The names have static storage and a cache hit allocates nothing. The typed
lookup still checks the signature.

Browser embedders can use the same methods for their fixed entries, including
`func/fs_realm_enter_probe`, `func/fs_realm_restore`, `func/call_function` and
`page_jobs`. Construct keys in a const expression so the name hash is computed
at build time. Host imports can use `Caller::get_cached_export` when they need an
export of the immediately calling instance.

```rust
const PAGE_JOBS: wasmtime::ExportKey = wasmtime::ExportKey::new("page_jobs");
let jobs = runtime.get_cached_typed_func::<(), i32>(&mut store, PAGE_JOBS)?;
jobs.call(&mut store, ())?;
```

Median user-space instructions per operation on CPU 2, using a Browser
runtime in the `test262` build profile, with 500,000 operations in each of
three runs per path. The same probe measured ordinary Wasmtime name lookups
and warmed cached lookups. The measurements exclude runtime compilation,
instantiation, realm creation and cache population.

| Operation | Name lookup | Cached handle | Change |
| --- | ---: | ---: | ---: |
| Enter a child realm and restore the previous realm | 11,211 | 8,683 | −22.5% |
| Call a JavaScript function returning a small integer | 6,309 | 5,045 | −20.0% |
| Drain jobs with an empty queue | 4,496 | 3,267 | −27.3% |
| Host import reads `fs_first_realm_host_id` | 2,047 | 1,796 | −12.3% |

## Next

- Errors that [[Construct]] throws after the callee returns, in the
  caller's realm.
- Loading only hot intrinsics on a switch; cheaper creation (Cost model).
- The browser host's API on top of `fs_realm_create`, `fs_realm_enter_probe`
  and `fs_realm_restore`.
