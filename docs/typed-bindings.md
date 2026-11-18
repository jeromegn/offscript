# Typed host operations in Browser realms

A Browser embedder can compile a trusted JavaScript installer together with a table of Wasm imports. A direct call in the installer selects one import at compile time. The public DOM method that contains the call is an ordinary realm-owned function and stringifies as native code. Author scripts can call that method from the interpreter, promoted code or eagerly compiled code.

The custom-target API constructs standalone modules. Before this interface, a page embedder used the Browser runtime's fixed text bridges for DOM operations. Those bridges are still available. [Custom targets](custom-targets.md) and [host contract](host-contract.md).

## Registering the interface

Call `browser::typed::configure(&'static [Binding], &'static str)` before linking typed operations or preparing, compiling or loading Browser code in **each compiler and embedding process**. Registration freezes on first use. Repeating identical registration succeeds. The installer is a separate classic script, compiled into the runtime prelude after any scripts supplied to `page::configure_bindings`. Keep existing text shims there. Register typed shims in the new installer.

Define each operation on the Wasmtime linker under `typed::IMPORT_MODULE` (`ferroscript:page-host/v1`) and its declared name. Use the normal page compilation, linkage and start sequence. Assign the root policy key with `embedding::set_realm_id` before starting the runtime if installation itself needs that key. The runtime runs the installer before author code in each fresh Store and in every `embedding::create_realm`. Use that creation path for an initial blank frame. Workers get their own Store, linker imports and host state. The declaration, its order and the installer bytes participate in the Browser runtime identity.

Inside the installer, `__pageHost_NAME(a, b)` is a compiler intrinsic. Use the exact declared number of positional arguments. Names consist of ASCII letters, digits and underscores. Reserve the `__pageHost_` prefix in the installer and use direct calls. No global, lexical function object or operations table is created. There is nothing for the installer to delete. The grant belongs to this compilation position. Author scripts, eval, function constructors and separately linked units use ordinary JavaScript identifier lookup, even for identical source. The installer chooses which public methods and validation to expose. Replacing an exposed method only changes calls through that public property. A reference to the original method retains its compiled import.

## Signatures and ownership

Each declaration has up to eight arguments and eight results. These operations expect primitives. Invalid argument types, fractional integer inputs, and integers outside their declared range throw a TypeError. Perform any desired Web IDL coercion in the trusted shim before calling.

| Scalar | JavaScript value | Wasm import parameter |
| --- | --- | --- |
| `I32` | Signed 32-bit integer | `i32` |
| `Handle` | Integer from 0 through 9,007,199,254,740,991 | `i64` |
| `Number` | IEEE double, including signed zero, infinities and NaN | `f64` |
| `Boolean` | Boolean | `i32` containing 0 or 1 |
| `Null`, `Undefined` | The declared singleton | `i32` containing 2 or 0 respectively |
| `String`, `StringOrNull` | Up to 256 UTF-16 code units, including isolated surrogates | `i32 ptr, i32 units`. A nullable input uses `(0, -1)` for null |

Single-result imports return the declared scalar directly. Their Wasm results are `i32` for I32 and Boolean, `i64` for Handle, `f64` for Number and `anyref` for strings. Null and Undefined use a void import with the singleton supplied by the declaration. A zero-result operation also uses void and returns undefined. For example, a count import is exactly `(i64) -> i32`. Its successful Rust path can run without accessing the Store, linear memory, or the realm key.

A tuple can carry I32, Handle, Number, Boolean, Null and Undefined. Only a tuple import takes a final `i32 out` and returns void. Write each field using `Reply::at(memory.data_mut(&mut caller), out)`. Each scalar occupies the low bytes of an eight-byte little-endian slot. Write every nonconstant field on each successful call. Null and Undefined fields need no write.

A call with two or more results returns undefined. Read its fields with `__pageHost_NAME$0()`, `__pageHost_NAME$1()` and so on. **Read all needed fields into locals before another typed call or any code that might make one**, including invoking a getter, calling a visitor, yielding or awaiting. Slots belong to the Store and are shared across its realms. The tuple has no JS identity and needs no array or object. Returning an aggregate to an application remains a choice for the shim.

For string inputs, borrow `typed::string_units(memory.data(&caller), ptr, units)` to iterate the original code units. Static literals point directly at immutable runtime data. Other strings copy once into bounded staging memory. A rope is visited leaf by leaf. For a string result, the import returns `wasmtime::Result<typed::TextResult>` (`anyref` in Wasm). Cache a `typed::Strings::new(&mut store, runtime)?` per runtime instance and Store. Its `latin1` and `utf16_le` methods copy from the host slice directly into the final guest backing array. The guest wraps that array as an immutable string. Rust `Ok(None)` returns null for `StringOrNull`. Oversized input or output throws RangeError. Use the existing text or bulk interface for longer values. There is no truncation.

For example, the import for a string getter has the Wasm signature `(i64, i32, i32) -> anyref`. With cached `memory: Memory` and `strings: Strings`, a host can implement it as follows. A one-runtime-per-linker host can capture these handles or obtain them lazily from the first Caller.

```rust
fn get_attribute(
    mut caller: wasmtime::Caller<'_, PageState>,
    handle: i64, ptr: i32, len: i32,
) -> wasmtime::Result<typed::TextResult> {
    let memory = caller.data().memory;
    let is_title = typed::string_units(memory.data(&caller), ptr, len)
        .unwrap().eq("title".encode_utf16());
    if handle == 0 {
        return typed::throw_error(&mut caller, "TypeError", "Invalid node");
    }
    if !is_title { return Ok(None); }
    let strings = caller.data().strings.clone(); // Arc<typed::Strings>
    strings.latin1(&mut caller, b"document")
}
```

### Callerless handle lookups

For a declared `[Handle] -> [I32]`, use `typed::link_handle_i32` when the successful lookup can use state captured at registration. The first closure returns `Some(value)` to finish the operation. Return `None` before doing any work that needs the current realm, a collection, a callback or an exception. The second closure receives a normal `Caller` and the same handle. The guest evaluates its argument once.

```rust
// counts is an embedder-owned, immutable table of store-independent handles.
// Link a Store-specific table on that Store's linker if handles are local.
typed::link_handle_i32(&mut linker, "count",
    move |h| counts.get(&h).copied(),
    |mut c, _| typed::throw_error(&mut c, "TypeError", "Unknown node"),
)?;
```

A lookup that always needs the calling realm can continue to use ordinary `func_wrap`. Both registrations satisfy the same Wasm import and cache identity.

## Errors, re-entry and rooting

Return `typed::throw_error(&mut caller, name, message)` from a fallible Wasmtime import. The helper roots the UTF-8 bytes of the message and any custom name, then enters the runtime on failure. The engine throws an ordinary JS exception in the executing realm. TypeError, RangeError, SyntaxError, ReferenceError, EvalError and URIError select their intrinsic prototypes. Error and custom names use Error.prototype, with an own name for a custom error. Exception names and messages can exceed the short-string limit and are subject to the Store’s normal allocation limits.

Read the realm key on demand with `typed::calling_realm(&mut caller)`, or use `embedding::current_realm_id` with the runtime instance. It is the realm of the executing public shim, including a method borrowed from a child frame. The import receives no implicit realm argument. As on the text path, the host validates handles, origin, quotas and operation-specific policy.

A host import may call back into script synchronously through the normal JS call protocol on the same Store, and may collect. Copy any input bytes that you need after re-entry into host-owned storage. Drop linear-memory borrows before calling Wasm, acquire memory again on return, and **write the complete reply after the last callback**. When a nested call throws, propagate the Wasmtime error directly with `?` to preserve the pending JS exception and its identity. Normal guest call frontends restore the executing realm on return or a JS throw. An unhandled Wasmtime trap is a host execution failure.

Numeric Rust locals have no GC lifetime. Guest locals and Wasm operands are traced across imports. Keep guest references in Wasmtime rooted handles scoped to the active call. Use an owned root for a reference the host must retain beyond that scope and release it when finished. Keep a string backing array immutable after handing it to the guest. A `Memory` handle can survive growth, while a borrowed address or slice is valid only for the current borrow. The reply block and argument staging hold no GC references. One configured Store adds 64 bytes to the requested bridge allocation if it uses tuples, plus 512 bytes for each string argument of the widest string-argument signature. The allocator rounds the combined request to its own block size.

## Two DOM operations

The following examples share one registration. The linker code uses an embedder-owned `PageState` with the runtime's cached `wasmtime::Memory` handle and its document registry. The registry checks the supplied realm and handle, then returns copied scalar data. The same Rust closures can be installed on each worker linker.

```rust
use ferroscript::browser::typed::{self, Binding, Reply, Scalar::*};
use wasmtime::{Caller, Linker};

static DOM: &[Binding] = &[
    Binding { name: "revisions", params: &[Handle], results: &[I32, I32] },
    Binding {
        name: "node", params: &[Handle],
        results: &[Handle, Handle, I32, Boolean, I32, I32, Number],
    },
];

fn configure_compiler() -> anyhow::Result<()> {
    typed::configure(DOM, include_str!("dom-install.js"))
}

fn link_dom(linker: &mut Linker<PageState>) -> wasmtime::Result<()> {
    linker.func_wrap(typed::IMPORT_MODULE, "revisions",
        |mut c: Caller<'_, PageState>, h: i64, out: i32| -> wasmtime::Result<()> {
            let realm = typed::calling_realm(&mut c)
                .map_err(|e| wasmtime::format_err!("{e}"))?;
            let revisions = c.data().documents.revisions(realm, h as u64);
            let Some((tree, style)) = revisions else {
                return typed::throw_error(&mut c, "TypeError", "Invalid node");
            };
            let memory = c.data().memory;
            let mut r = Reply::at(memory.data_mut(&mut c), out).unwrap();
            r.i32(0, tree);
            r.i32(1, style);
            Ok(())
        })?;

    linker.func_wrap(typed::IMPORT_MODULE, "node",
        |mut c: Caller<'_, PageState>, h: i64, out: i32| -> wasmtime::Result<()> {
            let realm = typed::calling_realm(&mut c)
                .map_err(|e| wasmtime::format_err!("{e}"))?;
            let node = c.data().documents.snapshot(realm, h as u64);
            let Some(n) = node else {
                return typed::throw_error(&mut c, "NodeError", "Node removed");
            };
            let memory = c.data().memory;
            let mut r = Reply::at(memory.data_mut(&mut c), out).unwrap();
            r.handle(0, n.parent);
            r.handle(1, n.owner_document);
            r.i32(2, n.node_type);
            r.boolean(3, n.connected);
            r.i32(4, n.child_count);
            r.i32(5, n.revision);
            r.number(6, n.layout_width);
            Ok(())
        })?;
    Ok(())
}
```

The corresponding `dom-install.js` publishes a revision comparison and a node visitor. All seven fields are ordinary locals by the time the visitor can re-enter.

```js
globalThis.revisionsMatch = function (handle, tree, style) {
    __pageHost_revisions(handle);
    return __pageHost_revisions$0() === tree && __pageHost_revisions$1() === style;
};

globalThis.visitNode = function (handle, visit) {
    __pageHost_node(handle);
    const parent = __pageHost_node$0(), owner = __pageHost_node$1();
    const kind = __pageHost_node$2(), connected = __pageHost_node$3();
    const children = __pageHost_node$4(), revision = __pageHost_node$5();
    const width = __pageHost_node$6();
    return visit(parent, owner, kind, connected, children, revision, width);
};
```

## Measured cost

The handle-to-i32 operation adds **76 user-mode instructions** over the equivalent JavaScript control in the interpreter, promoted code and eager native code. The original `func_wrap` implementation added 339. That saves 263 million instructions for a million successful small-handle counts with this callback.

Each cell gives **typed / existing JSON** instructions per complete operation, including the public JS method and its share of the loop.

| Result | Interpreter | Promoted | Eager native |
| --- | ---: | ---: | ---: |
| Handle → i32 | 1,083 / 9,798 | 303 / 9,018 | 372 / 9,096 |
| Handle and short string → string or null | 3,328 / 12,283 | 2,242 / 11,197 | 2,313 / 11,282 |
| Handle → i32 pair | 1,461 / 11,332 | 681 / 10,564 | 750 / 10,641 |
| Handle → seven fields | 2,073 / 15,685 | 1,279 / 14,918 | 1,348 / 15,002 |

The fixture uses handle 17. The getter reads the literal `title`, returns `value`, and the driver consumes its length. The other consumers sum their results, including every tuple field. The text adapter uses the document import, JS stringify and parse, and Rust JSON decoding, dispatch and encoding. These counts exclude Bowser’s DOM work and policy checks.

| JS control with no import | Interpreter | Promoted | Eager native |
| --- | ---: | ---: | ---: |
| Count | 1,007 | 227 | 296 |
| Attribute | 1,326 | 232 | 302 |
| Pair | 1,044 | 264 | 333 |
| Seven fields | 1,561 | 767 | 836 |

The Linux probe counts retired user instructions on one pinned thread on an AMD Ryzen 9 7950X. It warms each method, takes the median of three 8,192-call batches and divides by 8,192. Two independent processes at each tier produced the same integer counts. The interpreter disables promotion. The promoted run waits for background compilation and observed 19 installations. The eager run directly compiles the JS driver. Each uses the same native installer, module-wide inlining and a 1 MiB initial GC heap. Rust uses the repository’s optimized agent profile with debug assertions enabled. To reproduce, run the `realms::tests::browser_typed_bindings` library test with `--exact --nocapture`, `FERRO_TYPED_BENCH=1`, `FERROSCRIPT_RETIRE_PROBE_FULL_ENGINE=1` and `RUST_MIN_STACK=8388608`. Set `FERROSCRIPT_TIER_THRESHOLD` to `inf`, `2`, or leave it unset, respectively. `FERRO_TYPED_STOCK=1` selects ordinary linker registration in the fixture.

### The original 275-instruction crossing

A separate GDB run single-stepped a taken iteration of the same warm native loops. Its dynamic path lengths matched the PMU counts. The [x86-64 instruction transcript](typed-bindings-x86.txt) lists every executed instruction between the Wasm import call and its return, in order, for each registration below. It also lists both JavaScript facades and both raw Wasm controls. `FERRO_TYPED_TRACE=1` enables the test-only `typed_trace_entry` marker before warm-up. Its arguments are the array of Wasm entry addresses, entry count, label pointer and label length. `FERROSCRIPT_PERF_MAP=1` supplies the guest symbol map.

| Registration and successful Rust work | Complete raw Wasm loop | Import call through return, inclusive |
| --- | ---: | ---: |
| Wasm identity | 4 | — |
| `func_wrap(h) -> i32`, return low 32 bits | 244 | 232 |
| `func_wrap(Caller, h) -> i32`, same body | 244 | 232 |
| `func_wrap(h) -> Result<i32>`, return Ok | 244 | 232 |
| `func_wrap(Caller, h) -> Result<i32>`, same body | 244 | 232 |
| Original `func_wrap(Caller, h) -> Result<i32>`, count with cold error cases | 279 | 267 |
| New callerless registration, count with fallback cases | 55 | 43 |

In the four identity callbacks, LLVM folded the embedder expression into result marshalling. There is no separately executed Rust closure call. Omitting the `Caller` parameter still selects stock Wasmtime’s adapter that constructs one. Plain returns also use its fallible result protocol. The count callback with real error cases has its own machine-code body. Instruction 141 enters that body, instruction 163 returns from it, and instruction 267 returns to the Wasm caller.

| Work between the Wasm call and its return | Fallible count | Each identity signature |
| --- | ---: | ---: |
| Wasm import call instruction | 1 | 1 |
| Compiled Wasm-to-array trampoline, both directions | 26 | 26 |
| Rust array entry, including finding the Store and instance, building the protected invocation, testing status and returning | 31 | 31 |
| `maybe_catch_unwind` body, including register saves, closure state, preparing the Caller, LIFO watermark, building/inspecting results and restoring registers | 91 | 79 |
| Debug host-state TypeId callee | 4 | 4 |
| `Instance::from_wasmtime` callee | 3 | 3 |
| Load typed parameter, including its two collector guard calls | 40 | 40 |
| Embedder count body, including its frame and successful Result | 23 | 0 |
| Store typed result, including its two collector guard calls | 46 | 46 |
| Unit-to-success ABI conversion callee | 2 | 2 |
| Total | 267 | 232 |

These are exclusive instruction counts. The trampoline saves the exiting FP and PC, spills the i64 to one stack `ValRaw`, calls the Rust array entry, checks its boolean status and loads the i32. In the transcript, B06 at offset 0x7a saves the LIFO root watermark, B07 retrieves the instance, and B14 writes the Store and instance fields for the Caller before calling the embedder. On return B20 compares the LIFO watermark at 0x10e and branches past the drop path. B22 packages the success status and B23 skips TLS trap recording. The successful numeric callback added zero roots and executed zero root drops. `AutoAssertNoGc::disabled` still enters and exits the guard in this Rust profile. Argument and result marshalling each spend 12 instructions inside those two collector calls. Rust panic catching uses an exception table. The success trace includes its ordinary frame and result handling, with zero instructions in the unwinder or TLS trap-recording branch. The raw import’s caller itself executes 13 instructions per iteration versus four for Wasm identity. Hence the earlier estimate of 275 equals 266 inside the crossing plus nine extra in its driver.

**Attribution.** The array ABI, FP/PC stores, Caller creation, LIFO scope, debug guards, panic protection and canonical result handling come from Wasmtime 50.0.0. The 24 instructions inside the guard callees execute Ferroscript’s vendored mark-compact collector implementation of Wasmtime’s counter operations. No weak-table tracing, root census or Browser policy lookup ran. The benchmark build compiles out host call hooks. The success path in that build executed zero hook instructions and zero epoch/fuel checks inside the import. Wasm function-entry stack-limit checks and enabled guest loop/entry interruption checks belong to guest code. A fresh host-to-Wasm stack-limit setup is needed when the host re-enters Wasm.

**The other 64 instructions.** The JS loop, global lookup, public-method dispatch and arithmetic were identical in the two native traces. Outside the stock trampoline, the trusted count facade retired 90 instructions and the JS control facade retired 17. The difference is 73. Subtract the nine extra instructions already charged to the raw driver to recover 64. The transcript lists all 90 and all 17. They cover frame and depth bookkeeping, the numeric tag test and extraction, the f64-to-safe-handle range and round-trip checks, loading and calling the declared import, converting the i32 result through f64 back into a tagged JS number, and frame restoration. The small-integer tag and its tests are Ferroscript’s vendored GC representation. The checked ABI conversions and choice of import come from the Browser installer compiler.

| Executed instructions in the trusted JS facade | Original | Revised |
| --- | ---: | ---: |
| Frame, stack-limit and recursion-depth bookkeeping before conversion | 20 | 18 |
| Inspect tag, extract input and prepare numeric check | 14 | 13 |
| General f64-to-safe-handle validation on the taken path | 21 | 0 |
| Load import context and call | 5 | 4 |
| Convert i32 result to guest number | 19 | 8 |
| Restore depth and frame, then return | 11 | 8 |
| Total, including the Wasm call instruction | 90 | 51 |

### What the scalar entry removes

The callerless success shape reads one i64 slot, calls the embedder and writes one i32 slot. It retains the existing Wasm-to-array trampoline. It creates no Caller, LIFO root scope, dynamic argument vector, or generic Wasmtime Result on success. The linker owns both closures and can share them across Stores. Use separate linkers when captured handle tables belong to individual Stores. The scalar entry adds no per-Store cache. With call hooks compiled in, the entry checks the concrete Store for a registered hook or active protection key before running either callback. An active hook uses Wasmtime’s normal transition protocol. A callerless panic is recorded and rethrown through Wasmtime. A request for the Store enters a root scope before giving the embedder its Caller. The import retains its ordinary potentially-collecting status for stack maps and re-entry.

In the trusted installer a nonnegative immediate handle can reach the import as an integer. Wide numbers, fractions, invalid types and negative values take the general checked conversion. Valid handles fit in a signed i64, so signed truncation and conversion suffice after validating the range. The caller receives an i32 producer directly, allowing the compiler to tag its result without an f64 round trip. The new native facade retires 51 instructions, versus 17 in the control. Of the 16 instructions in the new Rust entry, the first eight establish the frame and check the slot and host context. One reads the handle, two test the inlined lookup, two store the i32 result and three return success. Add the 26 trampoline instructions and 16 in the Rust scalar entry to obtain **76**. Eight calls inside one facade cost 446 more than one call, or about **64 per additional import**.

With Wasmtime call hooks **compiled in and none registered** (`--features http`), the raw scalar loop took 62 instructions, seven more than the default build. The revised JS count took 1,090, 310 and 379 instructions across the three tiers, respectively, or **83 over control** in each. Ordinary registration of the same count in this build took 303 in the raw loop. Each of the four stock identity registrations took 269. With a hook registered, the hook itself controls the operation and its cost depends on the embedder.

The existing per-signature trampoline already provides a portable ABI and the frame information required by error unwinding and collection. A direct machine-code call to a C function pointer would have to supply an equivalent exit for fallback, panics, hooks and the supported calling conventions. The measured 26 instructions are the most that removing this trampoline alone could save on the successful path. Realm identity remains opt-in through the Caller. The current key is owned by the active realm and can move with its GC record. A raw pointer cached at registration would become stale across collection or a realm switch. Neither the old nor the new count trace spends an instruction reading the realm.

The string and tuple imports use ordinary Wasmtime registration. The updated native getter costs 2,011 over its control. Returning `value` instead of null with an identical null test adds 1,252 instructions, including successful lookup, packed array allocation, rooting and wrapping. Over 128 typed pair or node calls, the GC heap census showed zero new JS arrays or objects in every tier. Both matched their controls’ argument-vector and boxed-number counts. The text path added 256 arrays and 384 argument vectors above control.

### Empty Browser runtime at introduction

With no typed declarations the Browser Wasm was byte-identical at `fcc418b8` and after the change, **2,127,910 bytes** (SHA-256 `aeb8585522e57c98e08000ebcd771ab4ed1f25350097f66081d0a0280b875d9b`). The configured fixture, including its eight declarations and entire JavaScript correctness and benchmark installer, was 2,136,300 bytes (+8,390). The serialized native Browser runtime also matched byte for byte at 14,821,920 bytes. The configured version occupied 14,924,352 bytes (+102,432). The gate’s embedding/compiler CLI binary grew by 52,840 bytes on disk.

Three alternating, warm-cache process starts on core 2 measured instantiation, dynamic linking setup, runtime start and page initialization. Compiler work, linker registration and Store construction precede the counter. The startup probe uses `FERROSCRIPT_RETIRE_PROBE_FULL_ENGINE=1` and `FERRO_PAGE_START_PROBE=1` in the `realms::tests::browser_json_member_lookup_for_wasm_metadata` library test.

| No typed declarations | Before | After |
| --- | ---: | ---: |
| Median instructions | 11,343,507 | 11,343,379 |
| Instruction range | 11,343,166–11,343,807 | 11,342,982–11,343,460 |
| Median process RssAnon, before → after startup | 6,868 → 7,736 KiB | 6,876 → 7,744 KiB |
| RssAnon added by startup, every warm run | 868 KiB | 868 KiB |

The median fell by 128 instructions (0.001%) within overlapping run ranges. With the unit-test engine’s default inlining and heap settings, the corresponding instruction medians were 10,093,312 before and 10,093,497 after (+0.002%), and startup added 856 KiB on both builds. Empty runtimes allocate no typed scratch. The configured fixed allocation and per-result string allocations are described above.

## Verification against fcc418b8

The JavaScript regression suite passed all 904 cases and the CLI suite passed all 29. The full library run passed 701 with 33 ignored. After refining scalar returns and error delivery, the focused Browser regression passed again, including in both final benchmark runs at each tier. It exercises root and child realm identity, a fresh worker Store, dynamic strings, exception identity through a re-entrant callback, collection during a call, and an untrusted copy of the installer. The agent path check passed.

The Zoo gate missed one threshold. Richards’ best score fell from 1,931 to 1,830 (−5.23%, budget 5%). Its generated Wasm matched byte for byte and its measured execution instructions moved from 677,170,905 to 677,184,238 (+0.002%). The five Richards scores ranged from 1,179 to 1,931 on the reference and from 812 to 1,830 on the candidate. All six workloads and the minimal program produced identical Wasm. Every other gate row passed, including compile time, compile instructions, execution instructions and output size. This was a single gate run against the supplied reference.

## Verification against 500fd353

The merge and vendor-record commit is `46405c47c93b55ba29e2c47170062422dedb5b1e`. The vendored Wasmtime 50.0.0 archive matched all 254 pristine file digests. Replaying the stage patch reproduced all 266 files and matched all 72 recorded patched-file digests. The final scalar patch replay also reproduced all 266 files and verified all 73 patched-file digests. The stage library run passed 703 tests with 33 ignored, the JavaScript suite passed 906 cases, the agent check passed, and all 54 performance gate rows passed against the supplied main binary.

With the scalar entry, 704 library tests passed with 33 ignored. All 906 JavaScript regressions and all 29 CLI tests passed, as did the agent check. The focused Browser regression also passed with immediate integers disabled. A separate `--features http` run exercised registered call hooks, including a hook that denies entry. The regressions cover a collecting, re-entrant scalar call that succeeds, one that propagates the exact thrown JS object, a host error, a Rust panic, epoch interruption, fuel exhaustion and reuse of the Store after an error.

The linked JavaScript interpreter corpus passed all 1,812 cases at each threshold with encoding checks enabled. With promotion disabled it recorded 26,807,617 interpreter entries and zero compilations. At threshold 2 it recorded 132,360 interpreter entries and 9,654 compilations.

The final gate passed 53 of 54 rows. Crypto's best score fell from 3,019 to 2,588 (−14.3%, budget 5%). Its five reference scores ranged from 2,306 to 3,019, and its five candidate scores from 2,403 to 2,588. The median fell from 2,613 to 2,525 (−3.4%). Crypto retired 848,464,625 instructions against 848,518,329 on the reference (−0.006%). All six workloads and the minimal program produced byte-identical Wasm. Every compile, size and instruction row passed. Crypto uses ordinary imports. The timing samples overlap and the measured instruction counts show no additional work on its execution path.

### Empty Browser runtime after the scalar change

Three alternating warm starts per binary on core 2 used the startup probe described above. The reference here is the stage commit, which already includes typed bindings. Neither side registered any bindings for this measurement.

| No typed declarations | Stage | Revised crossing |
| --- | ---: | ---: |
| Median startup instructions | 11,348,763 | 11,347,034 |
| Instruction range | 11,348,545–11,348,801 | 11,346,959–11,348,826 |
| Median process RssAnon before startup | 6,868 KiB | 6,884 KiB |
| Median process RssAnon after startup | 7,736 KiB | 7,752 KiB |
| Median of the paired RssAnon increases | 872 KiB | 868 KiB |

The instruction median moved −0.015% and the sample ranges overlap. The unconfigured Browser window runtime matched byte for byte in both Wasm (2,127,910 bytes) and serialized native code (14,821,920 bytes). The configured benchmark fixture moved from 2,136,300 to 2,136,897 Wasm bytes and from 14,924,352 to 14,916,280 serialized bytes. Those figures include an added literal-wide-handle assertion in the installer. The final embedding/compiler CLI was 52,144 bytes larger on disk than the supplied main binary.
