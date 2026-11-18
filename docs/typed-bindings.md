# Typed host operations in Browser realms

A Browser embedder can compile a trusted JavaScript installer together with a table of Wasm imports. A direct call in the installer selects one import at compile time. The public DOM method that contains the call is an ordinary realm-owned function and stringifies as native code. Author scripts can call that method from the interpreter, promoted code or eagerly compiled code.

The custom-target API constructs standalone modules. Before this interface, a page embedder used the Browser runtime's fixed text bridges for DOM operations. Those bridges are still available. [Custom targets](custom-targets.md) and [host contract](host-contract.md).

## Registering the interface

Call `browser::typed::configure_direct(bindings, installer, realm_ops)` before linking typed operations or preparing, compiling or loading Browser code in **each compiler and embedding process**. Registration freezes on first use. Repeating identical registration succeeds. The installer is a separate classic script, compiled into the runtime prelude after any scripts supplied to `page::configure_bindings`. Keep existing text shims there. Register typed shims in the new installer.

Define each operation on the Wasmtime linker under `typed::IMPORT_MODULE` (`ferroscript:page-host/v1`) and its declared name. Use the normal page compilation, linkage and start sequence. Assign the root policy key with `embedding::set_realm_id` before starting the runtime if installation itself needs that key. The runtime runs the installer before author code in each fresh Store and in every `embedding::create_realm`. Use that creation path for an initial blank frame. Workers get their own Store, linker imports and host state. The declaration, its order, ABI version, per-operation realm flags and installer bytes participate in the Browser runtime and code-cache identities.

Inside the installer, `__pageHost_NAME(a, b)` is a compiler intrinsic. Use the exact declared number of positional arguments. Names consist of ASCII letters, digits and underscores. Reserve the `__pageHost_` prefix in the installer and use direct calls. No global, lexical function object or operations table is created. There is nothing for the installer to delete. The grant belongs to this compilation position. Author scripts, eval, function constructors and separately linked units use ordinary JavaScript identifier lookup, even for identical source. The installer chooses which public methods and validation to expose. Replacing an exposed method only changes calls through that public property. A reference to the original method retains its compiled import.

## Direct registration

Register an infallible operation with an ordinary Rust closure. For example, given a declared `[Handle] -> [I32, I32]` and a store-appropriate captured revision table:

```rust
typed::link(&mut linker, "revisions", move |h: u64| -> (i32, i32) {
    revisions.read_pair(h)
})?;
```

`typed::link_with_caller(linker, name, fast, slow)` accepts the same signatures. The first closure consumes a Rust value or tuple and returns `Some(result)` on success. Return `None` before work that needs the Store. The second closure receives a rooted `Caller` and the original arguments, and returns `wasmtime::Result<R>`. It can throw, collect or run script. All arguments are evaluated once. Hooks that deny host entry run before either closure.

Both functions use one generic registration. A sealed scalar trait and macro-generated tuple implementations cover the eight public arguments, the optional ninth realm key, and up to eight results. Rust monomorphizes the slot loads and stores. Registration checks the complete Rust signature against the declaration, including signed integers versus handles, booleans, singleton results and the realm flag. A mismatch is a link error. Wasmtime's general-purpose `func_wrap` also accepts the Wasm signature. Its closure type alone cannot establish that success needs no Store access, roots or fallible result handling.

| Declared scalar | JS value | Rust type for `link` | Wasm |
| --- | --- | --- | --- |
| `I32` | Signed 32-bit integer | `i32` | `i32` |
| `Handle` | Integer from 0 through 9,007,199,254,740,991 | `u64` | `i64` |
| `Number` | IEEE double, including signed zero, infinities and NaN | `f64` | `f64` |
| `Boolean` | Boolean | `bool` | `i32`, 0 or 1 |
| `Null`, `Undefined` | Declared singleton | `typed::Null`, `typed::Undefined` | `i32` in parameters and tuples, void as a single result |
| No parameters or results | An operation with no result returns undefined | `()` | Empty list |
| `String`, `StringOrNull` | At most 256 UTF-16 code units, including isolated surrogates | Use `func_wrap` and the short string API below | Three input values or one `anyref` result |

Nonintegral integers, invalid primitive types and out-of-range integer inputs throw TypeError. The trusted shim performs any desired Web IDL coercion first. For a realm-aware declaration, list its name in `realm_ops`. Its Rust input starts with `typed::CallingRealm` and its Wasm signature starts with `i64`. This full-width policy key is independent of the JavaScript safe-integer limit. The JS call expression takes only its declared public arguments.

### Tuple lifetime

A Rust tuple becomes a Wasm multi-value return. After the import returns successfully, the guest publishes its fields in private, unboxed Wasm globals. Slots of the same index and Wasm type are shared across operations and realms of the runtime instance. Only field/type combinations actually used by the declarations have storage. There is no linear-memory out-pointer or JS result object. Private field readers recover the original scalar types. Arithmetic on these statically known numeric and boolean fields preserves JS evaluation order and IEEE arithmetic and can keep intermediates unboxed.

The installation script calls `__pageHost_NAME(args)`, which returns undefined, then reads `__pageHost_NAME$0()`, `__pageHost_NAME$1()` and so on. **Copy every field you need into a JS local before another typed call, a getter, a visitor, an await or a yield.** Nested callbacks can use the slots themselves. The outer call publishes all of its results after its last callback returns.

### Short strings

A direct string argument occupies `(ref null array), i32 offset, i32 descriptor`. Use `typed::with_string(&mut caller, memory, backing, offset, descriptor, read)`. The closure receives `ShortText::Latin1(&[u8])`, `Utf16Le(&[u8])` or `Null`. Static strings borrow immutable UTF-16 in linear memory. A dynamic flat string or slice borrows the checked range of its original packed GC array, in its original width. A rope is copied leaf by leaf into bounded UTF-16 staging. Each string position of the widest declared signature reserves 512 bytes of staging for this case. None of these inputs are transcoded to UTF-8.

The descriptor contains the code-unit count, with bit 30 set for Latin-1 array backing. A null reference selects linear memory, except that descriptor −1 denotes JS null. The offset is in array elements for GC storage and bytes for linear memory. The callback's borrow ends before the host can re-enter the Store. Oversized input or output throws RangeError.

The Wasm result is `anyref`. For a fresh result, `Strings::latin1` or `utf16_le` copies into the final packed array. For a repeated result, create the complete immutable guest string once with `strings.cache(&mut store, runtime, ShortText::Latin1(bytes))?` or the UTF-16 equivalent. Keep the resulting `OwnedRooted<AnyRef>` with that Store. Release it on cache eviction or teardown. The engine keeps no unbounded intern table. The example assumes `PageState` holds the runtime memory handle and one precreated string for the common title value.

```rust
use ferroscript::browser::typed;
use wasmtime::{ArrayRef, Caller, Rooted};

fn attribute(
    mut c: Caller<'_, PageState>, h: i64, backing: Option<Rooted<ArrayRef>>,
    offset: i32, descriptor: i32,
) -> wasmtime::Result<typed::TextResult> {
    let memory = c.data().memory;
    let title = typed::with_string(&mut c, memory, backing, offset, descriptor,
        |key| key.eq_ascii(b"title"))?;
    if h == 0 { return typed::throw_error(&mut c, "TypeError", "Invalid node"); }
    if !title { return Ok(None); }
    let value = c.data().title_value.clone();
    Ok(Some(value.to_rooted(&mut c)))
}
// During link setup:
// linker.func_wrap(typed::IMPORT_MODULE, "attribute", attribute)?;
```

### Existing registrations

`typed::configure(bindings, installer)` selects the original signature convention. Its string inputs use two linear-memory words and `typed::string_units`. Tuple imports take an `i32 out`, return void and write a 64-byte block through `Reply::at`. Existing `func_wrap`, `link_handle_i32`, closure captures and the fixed JSON bindings keep their signatures. Switching a configured runtime to `configure_direct` requires updating its tuple and text imports. Both interfaces preserve the private installer grant.

## Errors, re-entry and rooting

Return `typed::throw_error(&mut caller, name, message)` from a fallible Wasmtime import. The helper roots the UTF-8 bytes of the message and any custom name, then enters the runtime on failure. The engine throws an ordinary JS exception in the executing realm. TypeError, RangeError, SyntaxError, ReferenceError, EvalError and URIError select their intrinsic prototypes. Error and custom names use Error.prototype, with an own name for a custom error. Exception names and messages can exceed the short-string limit and are subject to the Store’s normal allocation limits.

Read the realm key on demand with `typed::calling_realm(&mut caller)`, or use `embedding::current_realm_id` with the runtime instance. It is the realm of the executing public shim, including a method borrowed from a child frame. A direct operation listed in `realm_ops` receives the key as its first argument. Other imports omit it. A configured Browser runtime mirrors the record on entry, creation, restoration and host ID reassignment. The mirror is a private mutable i64. `calling_realm` resolves its typed offset once per compiled module on each thread and loads the value from the live calling instance. The one-entry cache retains only a compiled module ID and offset across calls. Store reuse, module switches and moving GC cannot leave it pointing into a dead instance. Older runtime modules use the record-based query. As on the text path, the host validates handles, origin, quotas and operation-specific policy.

A host import may call back into script synchronously through the normal JS call protocol on the same Store, and may collect. Copy any input bytes that you need after re-entry into host-owned storage. Drop linear-memory borrows before calling Wasm, acquire memory again on return, and **write the complete reply after the last callback**. When a nested call throws, propagate the Wasmtime error directly with `?` to preserve the pending JS exception and its identity. Normal guest call frontends restore the executing realm on return or a JS throw. An unhandled Wasmtime trap is a host execution failure.

Numeric Rust locals have no GC lifetime. Guest locals and Wasm operands are traced across imports. Keep guest references in Wasmtime rooted handles scoped to the active call. Use an owned root for a reference the host must retain beyond that scope and release it when finished. Keep a string backing array immutable after handing it to the guest. A `Memory` handle can survive growth, while a borrowed address or slice is valid only for the current borrow. Direct tuple slots and string argument staging hold no GC references. The allocator rounds the combined staging request to its own block size.

## Two DOM operations

In this example `Documents::revisions` and `snapshot` look up a handle in the supplied realm. They return `None` when the caller lacks access or the node no longer exists. The registry is shared, while each worker Store has its own runtime instance and typed imports.

```rust
use ferroscript::browser::typed::{self, Binding, CallingRealm, Scalar::*};
use std::sync::Arc;
use wasmtime::Linker;

static DOM: &[Binding] = &[
    Binding { name: "revisions", params: &[Handle], results: &[I32, I32] },
    Binding {
        name: "node", params: &[Handle],
        results: &[Handle, Handle, I32, Boolean, I32, I32, Number],
    },
];

fn configure_compiler() -> anyhow::Result<()> {
    typed::configure_direct(DOM, include_str!("dom-install.js"), &["revisions", "node"])
}

fn link_dom(linker: &mut Linker<PageState>, docs: Arc<Documents>) -> wasmtime::Result<()> {
    let revisions = docs.clone();
    typed::link_with_caller(linker, "revisions",
        move |(realm, h): (CallingRealm, u64)| revisions.revisions(realm.0, h),
        |mut c, _| typed::throw_error(&mut c, "TypeError", "Invalid node"),
    )?;
    typed::link_with_caller(linker, "node",
        move |(realm, h): (CallingRealm, u64)| {
            let n = docs.snapshot(realm.0, h)?;
            Some((n.parent, n.owner_document, n.node_type, n.connected,
                  n.child_count, n.revision, n.layout_width))
        },
        |mut c, _| typed::throw_error(&mut c, "NodeError", "Node removed"),
    )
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

## Direct signatures, tuples and short strings at 527b93cc

The revision read now takes **320 promoted instructions**, 17 more than the scalar count. The seven-field read takes **408** and the cached literal attribute read takes **1,332**. Against the previous counts of 681, 1,279 and 2,242, the savings are 361, 871 and 910 instructions per operation. At 279,000 revision reads, the first change alone saves about **101 million user instructions per iteration** of the reported workload. This estimate excludes DOM work.

Each cell gives **complete instructions per operation (difference from its JavaScript control)**. The control uses the same call site, consumes the same result and calls a JS shim with no import. The one-argument drawing command takes a Number. The four- and eight-argument commands take a Handle followed by Numbers. The Rust drawing callbacks consume all inputs. The attribute getter reads `title` and returns a cached `value`. The attribute setter reads its short key and returns void.

| Signature | Interpreter | Promoted | Eager native |
| --- | ---: | ---: | ---: |
| Number → void | 1,652 (+75) | 841 (+75) | 785 (+75) |
| Handle, 3 Numbers → void | 1,947 (+132) | 874 (+132) | 853 (+132) |
| Handle, 7 Numbers → void | 2,738 (+192) | 1,091 (+193) | 1,197 (+192) |
| Handle → I32 | 1,083 (+76) | 303 (+76) | 372 (+76) |
| Handle → Number | 1,136 (+102) | 342 (+102) | 411 (+102) |
| Handle → Handle | 1,097 (+90) | 317 (+90) | 386 (+90) |
| Handle → Boolean | 1,462 (+71) | 774 (+71) | 843 (+71) |
| Handle → Null | 1,586 (+65) | 733 (+65) | 802 (+65) |
| Handle → Undefined | 1,642 (+65) | 831 (+65) | 775 (+65) |
| Handle → two I32s | 1,100 (+56) | 320 (+56) | 389 (+56) |
| Handle → seven fields | 1,202 (−359) | 408 (−359) | 477 (−359) |
| Handle, short string → string or null | 2,390 (+1,064) | 1,332 (+1,100) | 1,402 (+1,100) |
| Handle, short string → void | 1,681 (+583) | 814 (+583) | 883 (+583) |
| Implicit realm key → Handle | 1,009 (+84) | 276 (+84) | 345 (+84) |

Each additional numeric argument costs roughly 15–19 instructions in these drawings. JS inputs need tag inspection and conversion to the declared primitive, and the Wasmtime array trampoline marshals one native stack slot per operand. The promoted count and pair use different JS controls (227 and 264 instructions). The seven-field control costs 767. Its equivalent JS sum uses generic additions, whereas the trusted installer can add statically typed fields without intermediate boxes or dynamic coercions. That specialization accounts for the negative difference. Over 128 promoted calls, the pair created zero JS arrays, objects, argument vectors or boxed numbers. The node read created 128 boxed final sums and zero of the other three, matching its control.

| Complete operation through the existing JSON binding | Interpreter | Promoted | Eager native |
| --- | ---: | ---: | ---: |
| Handle → I32 | 9,796 | 9,021 | 9,098 |
| Handle, short string → string or null | 12,281 | 11,200 | 11,280 |
| Handle → two I32s | 11,334 | 10,566 | 10,645 |
| Handle → seven fields | 15,689 | 14,921 | 15,002 |

The two tables use the pinned-core PMU procedure described below. The library fixture is `realms::tests::browser_typed_bindings`. Set `FERRO_TYPED_CHILD=1` for one configured runtime per process. Two independent processes at each threshold reproduced every cell in both tables. The promoted driver recorded 69 installations. Setting `FERRO_TYPED_LEGACY=1` selects the old ABI in the expanded fixture.

### What the revision pair cost

The original 681-instruction read was 378 instructions above the 303-instruction count. In the expanded fixture the same legacy read takes 683. The following promoted controls isolate the stages, including the small differences in Rust closure bodies. They measure whole operations.

| Legacy path or control | Instructions | Change from previous row |
| --- | ---: | ---: |
| Specialized scalar count | 303 | |
| Ordinary rooted import, one handle, void, shim returns input | 473 | +170 |
| Rooted import also receives the tuple out-pointer, skips writes | 507 | +34 |
| Same conditional import obtains memory, bounds-checks and writes both fields | 658 | +151 |
| Unconditional ordinary pair import, fields discarded | 648 | −10 |
| Same pair import, read both fields through the two intrinsics and add | 683 | +35 |

The conditional out-pointer control measures both marshalling and its branch. Moving back to the unconditional closure removes the ten-instruction difference. The largest costs were the ordinary rooted crossing and host-side staging. On the direct path, discarding the pair costs 295 and reading and adding it costs 320. The raw Wasm loop takes 55 for the scalar, 58 for a two-result import and 61 for an import returning two I32s packed into one I64.

The compiled x86-64 pair import returns its two fields in EAX and ECX. Immediately after the call, the caller restores the runtime context register and stores ECX and EAX into the two private globals. The Wasmtime array trampoline still uses native-stack slots to exchange values with Rust. The seven-field fixture also returned all seven fields in registers on this host. Its seven private stores publish the result after execution of the callback. Neither operation uses the previous linear-memory reply block.

### What a short string costs

| Promoted attribute getter, consuming the result length | Instructions | Guest strings / backing arrays allocated in 128 reads |
| --- | ---: | ---: |
| Literal argument, complete cached result, skip inspecting the name | 1,108 | |
| Literal argument, read the name, complete cached result | 1,332 | 0 / 0 |
| Same read, return cached backing array and wrap in guest | 1,420 | 128 / 0 |
| Same read, allocate and fill fresh backing and wrap in guest | 2,206 | 128 / 128 |
| Dynamic flat argument, complete cached result, skip inspecting the name | 1,296 | |
| Dynamic flat argument, read the name, complete cached result | 1,927 | |

The literal's byte transfer costs zero copies. The host's memory/range checks and ASCII comparison add 224 instructions. The remaining 876 over the 232-instruction JS control on the skipped-read path include argument validation, Wasmtime's rooted reference crossing in both directions, returning a scoped guest reference and checking the result type. Reusing the complete string saves 88 instructions for its wrapper and another 786 for constructing, copying and rooting fresh backing. Using identical null-test consumers, a cached hit takes 1,767 and a miss 1,334. The 433 difference includes handling the successful reference result.

A flat argument also crosses without copying. Against separate JS controls of 244 for flat and 232 for static, staging the checked GC reference and slice descriptor adds 176 instructions over passing the literal when the read is skipped. Inspecting the flat name adds 631, including the checked packed-array borrow. A dynamic flat write takes 1,502 versus 814 for the literal. In the same fixture the legacy ABI takes 1,143 for this five-unit flat write. At that length borrowing costs 359 more instructions than copying to staging, even though the new path transfers zero bytes. The literal write improved from 910 to 814. Short strings of either width can cross safely even if the host subsequently collects or re-enters. A rope still needs one bounded copy to present contiguous code units. The regular Wasmtime reference ABI and its roots remain the largest opportunity here. The previous published literal read was 2,242. With the additional comparison branches in this round's fixture the legacy ABI measures 2,322 for the literal and 2,575 for the flat input.

### Cost of the calling realm

A direct realm-aware constant-result import takes 276 promoted instructions versus 271 for the same registration returning the constant without a key. The **five-instruction increment** holds in all three tiers and includes passing the value. The guest reads one i64 at a fixed offset in its instance. Imports without the flag omit that load. A host that already requested a Caller can instead use `typed::calling_realm`. In the promoted fixture this costs 547 versus 487 for the stock constant (60 additional). Looking up both exports and reading the GC realm record in that fixture costs 3,899 (3,412 additional). The latter lookup varies across processes. The declared direct key avoids export lookup on every call.

### Verification against f52589c1

The library suite passed 704 tests with 33 ignored. All 906 JavaScript regressions, all 29 CLI tests and the agent path check passed. The focused Browser fixture passed with both ABIs and with immediate integers disabled. The additional call-hook build passed its panic, interruption and hook regression. The first library run caught an eight-byte increase in the compiler's Wasm type enum. Keeping the multi-value list in a boxed slice restored the checked layouts of 24 bytes for a type, 40 for a struct field and 40 for an instruction. Wasmtime vendor replay verified 254 pristine files, 266 files after applying the patch, and all 73 patched-file hashes.

The gate against the supplied main binary passed 52 of 54 rows. RayTrace's best score went from 5,470 to 5,101 (−6.75%) and Splay's from 4,323 to 3,846 (−11.03%), both outside the 5% budget. Their median scores rose from 4,698 to 4,722 and from 2,738 to 2,996, respectively. Their execution instruction counts fell by 0.165% and 0.043%. All seven Wasm digests exactly match this branch's round-two gate artifacts. Each output is 194 bytes smaller than the separate main reference, which includes two commits after the merge base. The two best-score misses stand. All instruction, compile and size thresholds passed.

Both linked interpreter corpus runs passed all 1,812 cases with encoding checks. With promotion disabled the run recorded 26,807,617 interpreter entries and zero compilations. At threshold two it recorded 132,360 entries and 9,654 compilations.

Three alternating warm process starts measured the empty Browser runtime against the retained stage binary at `46405c47`. Median startup instructions went from 11,346,911 to 11,346,933 (+22). The ranges overlapped at 11,346,772–11,348,065 and 11,346,828–11,347,172. The median paired increase in RssAnon was 868 KiB for both binaries. Median process RssAnon before and after startup was 6,872 and 7,736 KiB for the stage binary and 6,888 and 7,756 KiB for this build. Unconfigured window Wasm (2,127,910 bytes) and serialized native code (14,821,920 bytes) were byte-identical. The configured fixture including its expanded correctness and measurement installer occupies 2,152,003 Wasm bytes and 15,007,944 serialized bytes.

## Crossing measurements at 6e0d9f79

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
