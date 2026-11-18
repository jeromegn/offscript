# Reading a realm retaining path

A capture answers “which root has a shortest chain of strong references to this object right now?” Request `"Realm"` to get one line per reachable Realm Record. A pending job, an embedder handle, and a property of a surviving global can each keep a callback's realm alive. The root and the first named property or call site usually tell you where to investigate.

## Capture in the browser

Run the capture between turns, after the usual teardown, job checkpoint, release of temporary roots, retirement and collection. Use the Wasm bytes that produced the **shared runtime instance**, including the embedder's bindings. The host can read its portable runtime artifact from disk at capture time.

```rust
use ferroscript::embedding::{Host, RetainingPathLabels, named_retaining_paths};
use wasmtime::{Instance, Store};

fn frame_paths<T: Host>(
    store: &mut Store<T>,
    runtime: Instance,
    runtime_wasm: &[u8],
    labels: &RetainingPathLabels<'_>,
) -> anyhow::Result<Vec<String>> {
    named_retaining_paths(store, runtime, runtime_wasm, "Realm", labels)
}
```

Pass `&RetainingPathLabels::default()` for a first capture. The optional fields borrow the caller's existing metadata for the duration of the call.

| Field | Type | Meaning |
| --- | --- | --- |
| `roots` | `&[(&wasmtime::AnyRef, &str)]` | A label for the **original registration**, e.g. `(&*owned_window, "top frame window")`. Borrow the existing handle. Creating another root for the capture would change the graph. Two registrations of the same JS object can have different owners. |
| `instances` | `&[(wasmtime::Instance, &str)]` | A loader key or URL for a currently live instance in this Store. For a linked Wasm entry, its defining instance is available from `Func::ferroscript_defining_instance`. Instance numbers can be reused after retirement. |
| `unit_globals` | `&[(wasmtime::Module, Vec<String>)]` | Optional names indexed by Wasm global index for units whose original compiler name sections the host kept. Same format as `Store::gc_retaining_paths`. |

The shared runtime, ordinary and lazy script units, module units, and cached dynamic units are identified from the linker's existing records. Output includes the Store's instance number. For an eager unit without a recorded URL, the report gives its code range and a SHA-256 fingerprint of the compiled native text. The fingerprint compares code in two captures of the same build. The loader may supply its own key for the particular link. Private globals without available compiler names retain their Wasm indices.

A host root is a Wasmtime rooting registration. The report matches the engine's pending fetch packets, Blob registry guards and WebAssembly memory buffer/prototype handles by registration identity. Between turns, a remaining unlabelled host registration is a place to check the embedder's handles and scopes. During a host call it can also be a temporary local root. The job ring and timer registry are Wasm globals. The module registry is the guest object at the runtime’s private `__es.module_map`, also captured as `__fsModuleMap` in its scope. The collector identifies its own roots, including WeakRef kept objects, exceptions and suspended stacks.

## Reading the line

Read left to right. Each slash introduces a field or array slot of the preceding object. The text in parentheses gives its meaning where the storage carries more information.

* `PropertyMap.entries` leads to dictionary property cells. `Object.values` leads to compact values whose keys come from the object's shape. String keys come from the runtime or linked-unit name table or the object's local interner. Symbol properties carry the actual symbol and its description. An array slot and a JS property named `"177"` are different things.
* A Function shows its stored name or the function name in its registered source. A source descriptor supplies the source identity and UTF-16 offset. Registered source text gives one-based line and column. A registered source URL is keyed by source identity, so identical source loaded under two URLs can have the same displayed URL. Instance labels can identify the particular load. Builtins and evicted source have less information.
* Functions carry a dispatch realm tag. A linked Scope chain ends in a sentinel containing its Realm. A Realm also prints the embedder's host ID, which may be reused. A change such as `[realm 0 → 256]` marks the first **known** different realm since the preceding known owner. An ordinary object or its backing array has no intrinsic realm field. A prototype can be replaced by script. The report leaves that interval unattributed.
* A Scope binding names its variable when the metadata and interned name are available. Builtin captures, the sentinel, and anonymous slots keep their indices.
* `WeakTable.slots` belongs to the **key**. In the captured runtime, each occupied triple contains a collection slot, its generation and the stored value. An object in the value slot means WeakMap storage, which engine-private brand tables also use. An ordinary WeakSet stores an immediate presence marker. The line reports whether the generation is current, stale, or the host already has a death notice. For a current generation, also request `named_retaining_paths(..., "WeakCollection", ...)` and match the slot and generation to find a path to the **map**. A current generation by itself does not establish that the map has an independent owner.
* Strings from the guest are escaped and limited to 96 UTF-16 units. Inspecting keys, function names, symbols, metadata and prototypes reads storage directly. It does not invoke getters, coercion, proxies, guest functions, or a job checkpoint.

The Browser fixture `realms::tests::named_retaining_paths_identify_frame_owners` gives these three examples (middle scope chains abbreviated here).

```text
shared runtime #1 fs_global_property_map (globalThis own properties), realm 0 → PropertyMap / entries → PropertyEntriesArray / [107] (property ["heldHandler"]) → Property / value → Function editorCallback (realm 256, https://fixture.test/editor.js:1:24) [realm 0 → 256] / scope → … → Realm (realm 256, host ID 742)
host root[3] (embedder "test frame root") → Function editorCallback (realm 256, https://fixture.test/editor.js:1:24) / scope → … → Realm (realm 256, host ID 742)
shared runtime #1 fs_jobs (engine job queue) → AnyrefArray / [1] (job ring entry 0, argument A) → PromiseReaction / on_fulfilled → Function editorCallback (realm 256, https://fixture.test/editor.js:1:24) / scope → … → Realm (realm 256, host ID 742)
```

The same fixture reads the untouched builtin name `hasOwnProperty` from its interned offset. Its host-root case installs a throwing getter for the callback’s `name`. Source attribution still succeeds. The fixture also covers map-local string keys, symbol descriptions, Map entries and a WeakMap value whose prototype has the child callback. It also finds the matching live WeakMap under the parent's `editorMap` property.

## Decoding the browser captures at e7cb8abd

All nine numeric type IDs in the two paths match an isolated stock Browser runtime at this revision. The adjacent field types and the independently reported Realm ID agree. This gives high confidence in the storage interpretation. The browser builds with additional binding sources and canonical type IDs are engine-local. Only a capture made with that running instance and its own Wasm establishes the names and values conclusively.

| Type ID in the log | Interpretation on this path |
| --- | --- |
| 48 | Object and PropertyMap share one struct. Fields 1, 3, 6, 7 and 8 are `entries`, `interner` (cold state, here a WeakTable), `values`, `own_prototype` and `value` (exotic object's internal slot). |
| 38, 18 | PropertyEntriesArray, then Property. Field 0 is the property's `value`. The compiler's RegexBuilder has the same structural ID as Property, but this array is declared to hold Properties. |
| 31, 30 | WeakTable, then its `slots` array. ID 30 is shared by several mutable reference-array declarations. Elsewhere on these paths it means property values, collection entries, or scope entries, according to the incoming field. |
| 53, 49 | Function field 0 is `scope`. Scope fields 0 and 1 are `parent` and `entries`. |
| 82, 84 | CollectionTable field 0 is `entries`. Realm is the target record. |

**Path from the global.** The shared runtime's current global property map holds dictionary cell **177**. Its value is an object used as a weak key. That object's cold-state field holds a WeakTable. Element **5** of its slots is the **value of triple 1**. That value is an object whose own prototype is another object. Compact property slot **0** of the prototype holds a Function. Its scope's parent scope has the discarded Realm in entries slot **0**, the realm sentinel. Neither 177 nor 0 identifies a JS property name in the old text.

**Path from the host.** Host registration **2** holds an object. Compact property slot **0** holds a Function. Its scope's parent has an object in entries slot **1**. That object's internal value is a CollectionTable. Element **47** of its entries is Map entry **23**'s value or Set entry **47**, depending on the table's flags. This object is a weak key. Its cold-state field leads through WeakTable slots **5** to the stored object, its prototype, compact value **0**, Function, scope, parent, sentinel entries **0**, and Realm, just as in the first path. The log supplies neither the flags nor the scope metadata. Registration 2 is an enumeration position for that snapshot.

**Attribution.** Both paths reach the child through a WeakMap value. Neither path identifies who created the map or installed its key, who owns host slot 2, or which names occupy the property slots. A page-owned map, a map in browser bindings and an engine brand map all use this representation. The numeric log also omits the generation. A key which has been idle since its map died can physically retain the old value until its table is purged (see [weak references](weak-references.md)). The engine fixture produces the same suffix with an intentionally live page-owned map. The subsequent collector change and the capture needed to establish map liveness are documented in [Weak references](weak-references.md#dead-collections-and-surviving-keys).

For the next editor run, label the browser's existing window/document and binding handles and capture both `Realm` and `WeakCollection` immediately after retirement. Start with the property at 177, the matched WeakMap owner's path, the key and value of the collection entry, and the callback's source. A stale generation or a queued collection death specifically points to the engine's lazy purge. A live map reachable from a binding or page registry identifies the registration to inspect. If there are multiple owners, removing one can reveal a different shortest path on the next capture.

## Implementation and cost

Wasmtime's previous text result discarded object identities for intermediate nodes and the identity of each host registration. Property keys and map generations are values in the live heap. They cannot be recovered by translating the old text. The vendored change exposes typed edges and rooted values for the chosen paths from the **same** breadth-first search, plus the correspondence between Wasm-local and canonical type IDs. Root enumeration finishes before diagnostic handles are created. The original numeric API remains available. Ferroscript owns the JS layout, property/source decoding and subsystem labels.

A capture builds temporary indexes over the supplied names, live objects and predecessors. It roots the selected paths and inspected fields in a temporary RootScope. Startup, allocations, collection, unit linking and realm switching have no new registration or tracing step. The stock Browser Wasm already has 3,161 bytes of type-name payload and 10,782 bytes of field-name payload. Additional Wasm name data for this diagnostic is **0 bytes**. Identical structural types use the declaration on the incoming edge when available.

The default CLI build compared with the supplied e7cb8abd reference measured as follows. The report and its collector walk were absent from the linked CLI symbol table.

| Bytes | Reference | Candidate | Change |
| --- | ---: | ---: | ---: |
| CLI file | 132,871,280 | 132,869,448 | −1,832 |
| Native `.text` | 72,980,560 | 72,980,928 | +368 |
| Native `.rodata` | 20,119,724 | 20,118,188 | −1,536 |

With the diagnostic unused, 51 alternating pairs of warm-cache tiered launches on CPU 3 gave these user-space instruction counts. Changes are medians of the paired differences.

| Input | Reference median | Candidate median | Paired change | Paired bootstrap 95% interval |
| --- | ---: | ---: | ---: | ---: |
| Empty script | 28,522,812 | 28,523,777 | +0.0061% | −0.0006% to +0.0153% |
| Shared warm page | 134,799,114 | 134,798,667 | +0.0010% | −0.0014% to +0.0028% |

The JS suite passed 904 cases, the library passed 693 with 33 ignored, and the CLI passed 29. The agent check passed. The landing gate passed all 54 comparisons with a 5% Zoo score budget, a 15% compile budget and a 2% output-size budget. The minimal workload and all six Zoo workloads emitted byte-identical Wasm against the supplied reference. After that run, the builtin-name decoder gained coverage for an interned name and a throwing getter. The focused Browser test passed. The rebuilt CLI used for the startup measurements has byte-identical executable text to the gate candidate. Its only changed ELF sections were the symbol strings and read-only data containing two copies of the source build ID.
