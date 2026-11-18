# WebAssembly JavaScript interface

Current shared-memory support and embedding requirements: [shared Wasm memory](wasm-shared-memory.md).

The engine-owned interface is implemented behind `web_assembly`, with the
explicit profile and proposal limits in the final table below. The study began
at `92860212` on `agent/web-wasm`; its earlier prototype receipts remain here
as history. No Test262 suite was run.
The normative targets are the [JavaScript interface](https://webassembly.github.io/spec/js-api/)
and [Web API](https://webassembly.github.io/spec/web-api/). Local implementation
findings below take precedence over older design notes.

The study and validation through “Final validation” record `352603e2`.
The final “Conformance and scalar-boundary follow-up” section is the current
support and measurement record; the Landing pass and earlier results are
historical. The stable surface has the explicit feature/profile limits below.

## Existing machinery and embedding

JavaScript is Wasm GC code. `src/host.rs::runtime_config` selects the vendored
Wasmtime 50 Cranelift compiler, GC, typed function references, exceptions,
shared-memory allocation, a 2 MiB Wasm stack and an 8 MiB initial GC heap.
`Cargo.toml` unconditionally enables `cranelift`, even with
`embed-precompiled-runtimes`: shipping precompiled JS runtimes does not remove
the compiler. GC, exceptions and function references are explicitly enabled;
tail calls and SIMD default on. Threads default on with the enabled crate
feature; threads here means atomics/shared memories, not a thread-spawn API.
Memory64 is actually on: `Config::features` starts from wasmparser 0.261's
WASM3 set, which includes MEMORY64. The method's old doc comment saying off
is stale. The prototype explicitly removes it; a custom engine can differ. Never deserialize author
bytes as native Wasmtime artifacts.

`javascript::link_host` installs Rust `Func::wrap` imports on a `Linker<T>`
where `T: embedding::Host`. `embedding::link` includes these services for
standalone artifacts; the CLI calls the same linker. State belongs to a store
(`embedding::State`); no new browser adapter should be necessary. Some
capabilities use nullable funcref globals instead (dynamic JS compilation and
shared memory), set after instantiation. Runtime functions/globals/tables are
exported as `func/...`, `global/...`, `table/...`. `Caller::get_export` sees the
calling runtime's exports; a callback from an author module must instead use
captured runtime handles, not look up that module's exports.

The runtime's `call_function(function, this, JSArgs, meta)` enters a JS function,
including getters, Proxy calls and ordinary built-ins, with the call-depth
budget and JS exception machinery. `JSArgs` is a mutable nullable-anyref array.
Numbers are immutable Number records, with the vendored small-integer
optimization encoding many integers as immediate references (not i31 booleans);
strings have several GC string representations,
objects/functions are GC records, booleans are i31 refs, undefined is the null
anyref, and JS null is 2i31. JS throws use the `JSException`
Wasm tag with the original anyref payload. Wasmtime exposes pending exceptions
through `ThrownException`, `take_pending_exception` and `StoreContextMut::throw`;
propagating that error preserves the rooted exception across host/Wasm frames.
Rust cannot treat an arbitrary Wasm trap as a catchable JS exception: it must
create and throw the corresponding JS Error through a runtime helper.

Jobs live in the guest, not a Rust executor. Script entry and host turns run
microtask checkpoints (`__fsDrain`, native promise drain); calls/import callbacks
must not drain them. Timers/stream completions are driven by the existing host
loop. The default JS call-depth limit is 1,000, configurable via
`ferroscript.max_call_depth`; host threads need the documented native stack
(`guest_thread_builder`/`with_guest_stack`). Additional native host frames mean
cross-boundary recursion needs its own conservative guard as well.

`external_buffers::ExternalMemory` already aliases another same-store memory.
One accessor instance per memory imports that memory and the runtime memory;
eight function-table slots supply load/store/bulk-copy/fill operations.
Element operations stay in Wasm, not one Rust call per byte. Buffers are fixed
length, nontransferable, externally owned; detachment replaces their storage.
The accessor module cache holds at most four engines. Accessor instances and
blocks currently live until the store drops. `ArrayBuffer` sizes use signed
i32 lengths, so full 4 GiB memory exposure is not yet possible.

### Trusted compiler rewrites are not generic Wasm semantics

Vendored `wasmtime-environ::ferroscript_is_number_type` recognizes any final,
nonshared, supertype-free struct containing one immutable f64 field by shape.
Cranelift creates equal small-integer instances of that shape as the same
immediate reference, so fresh author structs would lose reference identity.
Opaque externref cells alone do not fix this. Author GC must remain disabled
until these rewrites are gated per module, while preserving runtime fast paths.

There are name-based call intrinsics too: `ferroscript_small_integer_call` finds
`func/fs_is_small_integer` and `func/fs_small_integer_value` in exports/imports;
the call translator substitutes them without checking the signature. Array
search/text-codec intrinsics also use names (and check GC-array signatures).
The prototype rejects author import/export names beginning `func/fs_` or `fs_`,
and custom sections beginning `ferroscript.`, before codegen. A regression uses
an ordinary numeric function with a magic export name that must return 42 in
Node; this prototype rejects it rather than silently rewriting its call.
The existing non-collecting import annotation is checked against actual linked
functions; it is not a trusted promise from arbitrary host callbacks. The
prototype nevertheless reserves it with the other compiler annotations.

Full support requires a per-module trusted-runtime compilation mode disabling
**all** private shape/name rewrites for author modules; include that mode in any
code-cache key. Trust must come from the host compilation API, never an author
custom section. The present process-wide environment switches cannot implement
this per module and are deliberately not changed. A separate Wasmtime Engine
cannot produce a Module usable in this Store. This is additional compiler work
before lifting the profile, not a reason to disable optimizations in ordinary JS.

### Bowser checkout discrepancy

The requested read-only checkout is actually at
`e34054fb727e173de34f18090bb031824f531236` (its last change expects 32-function
tier-up batches). Searching its `src`, `assets/js`, and `crates`, including
ignored files, finds no JS WebAssembly namespace, `ExternalMemory` use, or
`detach_grown`. Its `page_ferroscript.rs`, `page_script.rs` and
`assets/js/browser-io.js` provide the older browser services and tier-up adapter.
Its Rust Wasm app host (`wasm.rs`, `wasm_compiler.rs`) is a separate DOM ABI,
not the WebAssembly JS interface. That checkout's `ferro_engine` has epochs,
and `page_script` installs a store resource limiter and per-turn budgets.
The commit `246f101` cited in `docs/module-embedding.md` is absent from this
checkout's object database. Consequently the precise later adapter described
there cannot be independently verified here; that note reports JS API wrappers,
Rust same-store instantiation, cached `ExternalMemory` accessors and growth
buffer detachment. No Bowser source was copied, modified, built or run.
Browser remains off because this experimental interface lacks constructors,
async operations and complete exceptions, rather than to preserve an adapter.
Once complete, an engine-owned Browser default is preferable. Adoption removes
its own WebAssembly wrappers, conversion and host-call protocol, while retaining
browser resource policy, networking and worker integration.

## Design decisions (before implementation)

1. **Placement.** Engine-owned Rust host service plus guest intrinsic objects,
   enabled by `JavascriptOptions.web_assembly: Option<bool>`. Script on,
   Browser off, Test262 off even when explicitly enabled. The namespace is a
   lazy configurable/writable property. Rust API embedders get the service
   from the existing linker; no JS bootstrap or host implementation is needed.
   A host implementing the Wasm contract itself must implement the optional
   group's service import, or return a defined CompileError when unavailable;
   disabling the option omits the import. Reject an embedder-only API: it
   repeats conversion, rooting, identity and exception work in every browser.
   Add a policy method for denying run-time author compilation; a precompiled
   runtime still contains Cranelift today. A compiler-free future build must
   validate without codegen and throw CompileError on compilation, never panic.
2. **Values.** i32 uses ToInt32; i64 uses ToBigInt then low 64 bits (Number is
   rejected), results are signed BigInts. f32 uses ToNumber then IEEE rounding;
   f64 uses ToNumber; preserve negative zero and NaNs as the spec requires.
   v128 works inside Wasm but cannot cross a JS value boundary (TypeError).
   funcref accepts null or an exported Wasm function, not an arbitrary JS
   function; JS functions become typed imports through trampolines. Signatures
   containing v128 or exnref throw TypeError before argument conversions or
   function execution. Exnref is not a direct JavaScript value conversion;
   Exception wrappers represent thrown exception objects. Internal GC values
   must never become JS implementation records.

   **Externref rooting and opacity:** `ExternRef::convert_any` and
   `AnyRef::convert_extern` preserve the original Wasmtime GC reference with no
   Rust root map. Wasmtime traces it in Wasm globals, tables and stack maps,
   including when re-entered JS allocates/collects. But exposing this raw value
   to a module with GC instructions lets it use `any.convert_extern` and
   structural casts to inspect/mutate JS implementation structs. Reject this
   for the full interface. Instead add an opaque VM host-reference cell with
   a collector-traced nullable anyref edge; `any.convert_extern` sees a host
   object, never that edge. Implement edge scanning/relocation and old-to-young
   barriers in every supported collector. Cache object-to-cell weakly in the
   guest so repeated externalization preserves reference identity; the cell
   traces its JS value and cycles are collectible. Primitive values need
   canonical identity where observable; null and undefined remain distinct.
   Do not put `OwnedRooted<AnyRef>` inside externref host data: unconditional
   rooting leaks JS/Wasm cycles. Do not keep integer/raw GC addresses across
   collection. The prototype proves raw traced references **only after
   rejecting user modules requiring Wasm GC**, so it does not expose this hole.

   JS exceptions should use the agent's cached JSTag (one externref payload) at the
   public boundary. Translate the internal JSException to JSTag on entering
   author Wasm, reverse it on escape; a Wasm catch can observe it. Exceptions
   with ordinary Tags become cached WebAssembly.Exception objects with typed
   payloads and getArg/is; JSTag returns the actual thrown JS value. Traps map
   to RuntimeError, native stack exhaustion to RangeError. Fuel/epoch/budget
   termination must remain host termination, never be swallowed by author JS.
3. **Functions and re-entry.** Create native, nonconstructor function objects;
   name = decimal function index, length = parameter count. Cache by actual
   Wasm function identity across exports/reexports/tables. Reuse typed function
   metadata, not a new descriptor per call. Initially a checked `Func::new`
   trampoline re-enters `call_function` with boxed args, preserving JS throws.
   Later per-signature adapters can batch conversions and use a typed host
   entry, reducing crossings. A pure Wasm-to-Wasm adapter is insufficient:
   ordinary Wasm traps cannot be caught by Wasm exception handlers, so a Rust
   boundary must still translate them into catchable RuntimeErrors. JS call depth stays active across Wasm; add a
   boundary-depth guard to bound native host frames. Do not run checkpoints
   inside import/export calls. No holding a mutable borrow of host state,
   memory slices or scratch buffers over a re-entrant call.
4. **Memory.** Expose the same-store Memory with ExternalBytes, create one
   accessor block lazily, cache one buffer per memory. JS grow, including
   grow(0), detaches it and replaces it; in-Wasm memory.grow must also detach
   before JS can observe the old buffer (including from an import). Checking
   size at call boundaries covers positive growth but misses grow(0); full
   implementation requires a growth notification in vendored Wasmtime,
   including zero and success/failure distinction. One concrete design is a
   generation counter on the memory definition, advanced by every successful
   instruction/libcall/host grow, even zero, and checked at JS boundaries. It
   must also cover any compiler inline grow path and forbid folding away the
   observable zero-grow event. Failed grows leave the generation unchanged.
   Checking before callbacks and returning to JS suffices while Wasm executes
   without JS observers. Never copy whole memories
   on call entry/exit. Shared memory requires adapting the shared-buffer
   storage service to external SharedMemory: fixed SAB buffers keep their
   old lengths and are not detached; otherwise reject with a defined error.
   Resizable/fixed-length conversion methods are absent initially: Wasmtime
   memory plus our fixed external storage cannot yet implement live-length
   external buffers. An ordinary resizable ArrayBuffer alone is insufficient.
5. **Other interfaces and async work.** Table/Global objects cache by store
   identity, with native get/set/grow and spec bounds, mutability and type
   conversion; i64 uses BigInt and v128 value access throws TypeError. Module
   reflection preserves declaration/export order and copies custom section
   payloads into independent buffers. The three error classes extend Error
   with native constructor metadata. compile/instantiate return intrinsic
   promises: snapshot BufferSource before returning, then settle through the
   intrinsic job machinery, including validation/coercion failures as promise
   rejections. Compilation is side-effect-free with respect to the Store.
   Use a bounded background compiler queue for all asynchronous compilation
   initially. Reject the earlier proposed 64 KiB inline cutoff: the code-heavy
   1 MiB result below shows that bytes alone do not establish a short turn
   budget. There is no inline size threshold initially; a tiny-module fast path
   (e.g. ≤1 KiB and ≤8 functions) needs separate worst-case measurements first.
   Synchronous Module construction remains synchronous as required. Limit outstanding
   input bytes (e.g. 16 MiB/store), jobs (e.g. four/store) and worker concurrency
   (one compiler job/store, a process-wide pool). Snapshot buffers transfer to
   workers; only Engine/bytes/Module cross threads. Resolve jobs and instantiate
   on the Store's owner. Drop completed request records immediately after
   settlement, discard abandoned completions, and release byte reservations.
   Bound completed Module count/native-image bytes too, rather than counting
   just queued source bytes; promises/JS roots remain on the owning Store.
   Integrate a completion receiver/wakeup into the CLI's host-loop pending-work
   accounting and the Rust embedding event pump; this is additional work, not
   something today's guest microtask queue does automatically. A custom host
   without that pump can use synchronous compilation plus deferred settlement
   for correctness, accepting latency. Do not block while holding store data.
   Streaming consumes a Response or promised Response, checks successful status,
   response type/CORS, body state and application/wasm MIME per the Web API,
   then reads the captured intrinsic stream with the same byte/backpressure
   limits. An arrayBuffer fallback is a first implementation, not incremental
   compilation. Never infer MIME from a URL or invoke replaced author methods.
6. **Untrusted input and retention.** Compile on the same Engine, instantiate
   in the same Store; memories are private unless explicitly imported. No
   WASI, filesystem or automatic host imports. Honor the existing store
   limiter; do not replace an embedder's policy. Add byte/function/type/code
   limits before codegen and memory/table limits before instantiation/growth;
   rejected resources produce CompileError/LinkError/RangeError appropriately.
   Epoch/fuel automatically cover executing author Wasm compiled by this
   Engine; enable them and set budgets as for JS. They do not interrupt a
   blocking native host call. In particular, the vendored shared-memory wait
   path parks a thread without polling Store fuel/epochs (shared_memory.rs and
   parking_spot.rs). Keep threads rejected until waits are interruptible under
   the embedder's policy; a JS Atomics.wait guard alone does not govern Wasm
   atomic.wait instructions. Synchronous
   Cranelift compilation cannot be cancelled by Wasm epochs/fuel: a bounded,
   killable compiler process is needed for a hard compilation deadline.
   Default author-module disk cache off. Any future cache must key SHA-256 of
   exact module bytes, engine configuration/ISA/collector/compiler version and
   compilation options, with private-directory trust and byte/count bounds.
   Store-owned instances, host trampolines and external accessor blocks cannot
   be blindly reclaimed: exported functions/tables may keep them callable.
   Full lifetime integration must trace these ownership edges and use the
   vendored release API only after proving no live references/active frames.
7. **Presence cost.** One lazy namespace binding and small registration state,
   no compiled user module, signature map, memory accessor, host handle map or
   background task until touched. Source metadata and cache keys include the
   option. Measure fixed generated code/data size separately from allocations,
   startup and resident/live memory. Prototype host calls intentionally retain
   more overhead than the eventual per-signature Wasm adapters.

## Implemented spine and its deliberately restricted profile

At `352603e2`, `src/web_assembly.rs`, `src/web_assembly.js`, and the `fs_web_asm_*` runtime
helpers implement the service. `embedding::link` and `link_page` include it
through `javascript::link_host`; the CLI uses that same generic service.
`Host::allow_web_assembly(realm)` defaults true and can deny author compilation.
There is one runtime per embedding State/store, as with the existing dynamic
compiler. `validate` still works when compilation is denied. The implementation
never uses the JS unit/native disk caches for author modules.

A Module constructor snapshots the selected BufferSource range in Wasm,
copies the packed byte array to Rust in bulk, validates with **Wasmtime's own
0.261 validator and exact engine flags**, then reencodes the export section.
The direct dependency is aliased `wasmparser-runtime`; enabling a second copy
of the 0.262 validator was rejected to avoid duplicate code and extra validation.
Module reflection JSON and its JS descriptors are materialized on first use,
not on compilation. Author function signatures are decoded/cached once.
Public exports and private address-taken/start functions get host entry
trampolines: an internal function that escapes through a table must be callable
from Rust. The existing exports-only setting otherwise supplies an aborting
stub. Ordinary private functions get no additional entries. A deterministic
unused-name search avoids collisions with author export names; reflection
retains only original exports/order. Start is removed from the binary and
invoked after native function-index registration, before returning the Instance.
Thus a start that publishes a private function through an imported table then
throws still leaves that function callable with its correct name. Whole-program
artifacts explicitly export seven host boundary helpers and external-buffer helpers/table.
Only the external table is growable for late accessor blocks; ordinary whole-
program dispatch tables remain fixed. Linked runtimes already support growth.
A per-table AST flag avoids making every table growable: Cranelift uses fixed
limits for constant bounds and readonly/movable base loads. An emitted-table
unit test protects this distinction. No speedup is claimed without measurement.

Exported functions use native Function records, with a private brand and handle
in their scope; testing that scope avoids materializing a Function property map
just to probe a WeakMap brand. Aliases of one function share cached signature metadata; equal signatures of
distinct functions are not interned yet.
The native function-index registry is bounded by the store function budget.
An attempted direct Rust numeric fast path was rejected: public StructRef APIs
do not recognize the vendored immediate Number encoding, and allocating boxed
integers through them would bypass the existing representation optimization.
Guest helpers remain the compatible conversion boundary.

Function handles are in their scope,
so ordinary calls pass the existing JSArgs directly to the host. Small argument
and result lists use stack arrays in both bridge directions. Wasmtime also
reuses its own hostcall value-vector storage. The remaining hot cost is the
checked Rust/Wasmtime dispatch and a guest conversion call for each numeric
argument/result, plus the runtime's existing JSArgs and Number/BigInt boxes.
No JSON, name lookup, signature construction, memory copy, or per-memory-list
allocation occurs on the numerical-only call path. Memory lists are taken and
restored around trusted detach helpers, without retaining host-state borrows.

The public prototype supplies Module, Instance, validate, the three errors,
and exported Memory/Global/Table objects. Memory has buffer/grow; Global has
value/valueOf; Table has length/get/set. **Memory, Global and Table constructors
are stubs that throw TypeError.** Async and streaming entrypoints, Tag,
Exception, JSTag, customSections and Table.grow are absent. Multi-result calls,
non-null funcref results (arguments/table values accept exported functions), complete resource
object identity across instances, full Web IDL conversions and realm integration
remain work. v128/exnref and typed/non-nullable reference signatures reject before argument
conversions or JS callback execution; numeric and externref globals/tables work, including
undefined distinct from null. Immutable globals reject before coercing values.

The following are implementation limits of this prototype, not a proposal to
exclude common ordinary modules in the full interface:

- At most 8 MiB input and 10,000 functions/exports per Module; compiled text is
  checked against 64 MiB after codegen. No compilation deadline is implied.
- At most 64 instance attempts per store, 10,000 total function slots, 10,000
  globals, 16 memories, 16 tables, 100,000 total table capacity, and 8,192 pages
  of total declared memory capacity (512 MiB). One module may reserve at most
  4,096 pages (256 MiB). Failed import construction and starts still consume their store reservation,
  reserved before allocating even the first callback trampoline.
- Author memories and tables must declare maxima. Their maxima bound growth
  through Wasm as well as JS, without replacing an embedder's resource limiter.
  Imported resources are conservatively charged again. Existing store limiters
  still apply to instantiation/growth. Large synthetic compile probes need no
  instance and are accounted separately from these live-instance reservations.
- GC, threads/shared memories and memory64 are rejected at validation;
  Tag declarations/imports are rejected. SIMD and tail calls remain usable
  internally; SIMD values cannot cross JS. This is the safety guard that makes
  raw anyref/externref conversion acceptable for the prototype. Removing it
  before opaque traced host references and a per-module compiler trust mode
  exist would be unsafe.
- At most 64 nested native service crossings (including coercion/error re-entry),
  in addition to the JS call-depth guard. The guard remains active during error
  construction and covers resource methods as well as exported functions.
  RangeError unwinds both counters; subsequent calls remain usable. OutOfFuel
  and Interrupt remain host termination, not catchable RuntimeErrors. An
  interrupted detach keeps its buffer root and dirty bookkeeping for retry.
  The prototype assumes termination ends JS observation in that turn. If author
  Wasm may have grown memory, discard that Store after host budget termination:
  automatic turn-entry reconciliation and a public reconciliation API are not
  implemented. The full VM growth-generation hook must cover interruption as
  well as grow(0) before embedders can safely resume arbitrary JS in that Store.
- Positive Wasm memory growth is detected before a JS import and after an
  export, including an ordinary trap/throw. JS grow(0) detaches too. In-Wasm
  grow(0) is not detected by size comparison. Failed growth does not detach.
- Raw JS objects and their children/cycles are traced by Wasmtime through the
  actual user global/table/local; no Rust root map participates in externref
  conversion. Undefined uses a private immediate marker because its runtime
  anyref is null; JS null maps to the Wasm null externref. A raw GC address is
  never stored in Rust across collection.

### Retention review

Wasmtime's `HostFunc::vmctx_sync` enters/exits a GC LIFO root scope for each
host activation. Temporary ArrayRef/AnyRef/ExternRef handles and conversions
therefore disappear on every return/exception; no completed-call list is kept.
Compiled Module handles live in collectable externref host data, with no
process-wide module cache. The function metadata registry uses weak Arc entries
and prunes dead records at a threshold that grows with the live set (at least
128 new keys or twice the live count after a sweep). Scanning on every insertion
or at a fixed interval was rejected: it makes wrapper creation quadratic.
Keys remain bounded by the total function-slot budget.
Reflection is per live Module.

There are important **bounded store-lifetime costs**:

- Wasmtime instances and host Func closures remain in the store. Imported JS
  callbacks are OwnedRooted values captured by those closures. They can retain
  arbitrary captured JS graphs until store destruction; counting handles does
  not bound the bytes of those graphs. Existing GC/host budgets still matter.
- The runtime's WeakRef currently retains its target (see collections.js), so
  a Map of WeakRefs would not give a weak function cache. The prototype uses an
  explicit strong identity cache, bounded by the 10,000-function store budget.
  Genuine weak reverse lookup needs collector support before lifting that cap.
- Exposed memories are retained until store destruction, at most 16. Each
  retains one current buffer root and one accessor block; growth releases the
  old root. This ensures an old buffer is detached even when only an exported
  grow function and the buffer remain reachable. No memory bytes are copied
  or duplicated by a buffer root, but its small GC records are retained. The
  underlying memories/instances/accessor code are already store-owned.

The full interface should replace these reservations with traced instance/Func
ownership and weak wrapper caches, including closures that reference their own
exports. Simply putting OwnedRooted JS values inside general externref cells
would leak JS/Wasm cycles and is rejected. Opaque host-reference tracing must
include relocation and barriers; object cache entries can live on weak keys.
Primitive canonicalization needs weak live-cell lookup keyed by SameValue
(numbers distinguish -0, strings by UTF-16 contents, symbols by identity), not
an ever-growing strong map. Supporting real weak handles is useful here even
though JavaScript itself does not require a collector to collect any one value.

### Regression construction and coverage

`tests/js/web-assembly-spine.js`, `web-assembly-boundary.js`, and
`web-assembly-memory.js` construct every
binary from small unsigned-LEB128, section, type, export and opcode encoders in
the files. There is no external assembler or third-party fixture. Node 24.16.0
with `--expose-gc` generates their exact `.stdout` files. Ferroscript calls
JAWSM.collectGarbage; the global-retention regression intentionally uses no
WeakRef, leaving the Wasm global as the only root before a forced collection.
The captured object's self-edge and contents survive; identity is also checked
before collection and on the local/import round trip. The larger test retains
a 12,000-node cyclic graph through two collections and checks an 8→16 MiB
external memory, a small view and a second instance re-entering the first.
A 192-function instance also checks function/table identity across a registry
pruning threshold and forced GC. Repeated late import failures verify that
store-owned callback construction cannot bypass the attempt quota. Primitive externrefs include immediate integers, fractions, -0, NaN, BigInt,
strings, booleans and symbols. An oversized invalid input is rejected before
allocating its snapshot.

Covered: four numeric types and conversions, BigInt beyond 2^53 and modulo
2^64, f32 rounding, -0/NaN, native function metadata/nonconstructibility and
alias/table identity, JS→Wasm→JS→Wasm recursion and recovery after overflow,
no checkpoint inside an ordinary export, aliased memory in both directions,
grow detachment (JS zero/positive, Wasm positive, and grow followed by trap),
mutable/immutable globals, externref globals/tables/locals including functions,
SIMD boundary rejection before user effects, bad binary CompileError, missing
function LinkError, ordinary/start traps as RuntimeError, and original JS Error
identity/stack after crossing Wasm frames.

Two intentional profile/version differences have explicit test branches: Node
24.16 rejects DataView BufferSources while this implementation accepts their
selected bytes, following the current AllowSharedBufferSource definition; Node
accepts GC modules while the prototype rejects them. Detached buffers follow
the Web IDL empty-byte snapshot rule: validate returns false and Module throws
CompileError. Shared BufferSource snapshots are still unsupported.


## Rooting model

The measured prototype is the left path. The right path is required before
lifting the author-GC restriction; Rust-owned unconditional roots are not part
of either conversion path.

```mermaid
flowchart LR
  subgraph Prototype[Prototype: author GC disabled]
    P[Wasm global / table / live local] -->|traced externref conversion| J[Original JS GC value]
  end
  subgraph Full[Planned: author GC enabled]
    W[Wasm global / table / live local] --> C[Opaque VMExternRef cell]
    C -->|collector-scanned and relocated edge| V[Original JS GC value]
    E[Guest ephemeron identity cache] -.->|value retained only with live key| C
    E -.->|weak object key| V
  end
```

## Host contract and ownership details

The optional import is now `ferroscript:wasm.bootstrap() -> i32`. It lazily
installs the engine-owned `(i32, anyref, anyref) -> anyref` operation service in
the calling runtime's growable external table, and returns that table slot.
Only a zero-argument integer host entry is registered at linker creation; the
GC signature, full service and State are not registered until first use.
Its opcodes are prototype-private, defined together in `web_assembly.rs` and
`fs_web_asm_operator` (0 compile, 1 validate, 2 metadata, 3 instantiate, 4 export,
5 call, 6 function metadata, 10/12 memory, 20–25 global/table). Guest-only
32–35/38 construct/probe native functions, marshal JS arrays and retain the
failure closure. Operations 36/37 consume private traps and reconcile exposed
memory views. This is not a
stable public protocol to independently reimplement yet. A custom contract
host must either disable `web_assembly` (no import), link the Rust service, or
supply this service including rooting/re-entry/error semantics. Missing the
import is an ordinary artifact link failure; it is not silently polyfilled.
A denying host must throw the guest CompileError via `fs_web_asm_fail(0)` on
compile operations (or use `Host::allow_web_assembly(realm) == false` with our linker).
The helper exports have these signatures:

- bits `(i32, anyref) -> i64`; box `(i32, i64) -> anyref`;
- invoke `(anyref, ref JSArgs) -> anyref`; bytes `(anyref) -> anyref`;
- fail `(i32) -> anyref` (throws); function_handle `(anyref) -> anyref`;
- string `(ref ArrayBufferBytes, i32) -> anyref`;
- numeric callback entry `(anyref, i32, i32) -> i32`, with a scalar JS call ABI.

External buffer creation/detachment also require the existing external-buffer
exports, memory and growable accessor table. Runtime handles are captured once
from the calling JS runtime. User modules are instantiated from an explicit
list of JS-supplied imports, never linked against the engine service linker.
They cannot import this privileged ABI merely by choosing its module name.
Numeric values keep full JS coercion order; plain numeric small signatures use
stack slots in Rust but still allocate the runtime's argument array and any
non-immediate Number/BigInt results. No whole linear-memory copy occurs on calls
or grow. Re-entry allocates separate argument arrays, never aliases a borrowed
scratch slice into a nested activation. Import callbacks retain the surrounding
JS depth budget. The additional boundary guard counts instantiation starts too.

The prototype propagates the **internal** JSException through author frames;
there is no public JSTag yet. It proves identity/stack preservation when the
exception escapes, not interoperable Wasm exception catching. Full translation
must catch the pending internal exception at the import trampoline, externalize
its payload using an opaque traced cell, throw an actual Wasmtime ExnRef with
the agent's JSTag, then reverse on escape. Ordinary typed Wasm exceptions need
cached wrappers, typed payload conversion and optional stack capture. A catch-all
in author Wasm must observe the public exception representation, never a raw
internal JS record. Budget termination stays outside this translation.

## Measurements

The raw observations are in [web-assembly-measurements.json](web-assembly-measurements.json).
These are local design-study measurements, not a Zoo/perf-gate result. The host
is a Ryzen 9 7950X, Linux 7.3.0, with CPU 2 pinned. Earlier repeats had load
averages around 0.5–1.4; other shared-host jobs raised load to about 10 (five-
minute average 20) during the final repeat. No build/test from this lane ran
concurrently. Thus final wall times are load/frequency-sensitive; instruction
counts are the stronger comparison. Both binaries use agent-cargo's optimized
Rust test262 profile with debug assertions, not a release build. The baseline
is `92860212`; final candidate is `d2f14537` (binary hashes in the JSON). Node is
the specified 24.16.0 binary. All runs use scoped timeouts and local cache paths.

### Calls and compilation

Fifteen alternating runs, 2,000,000 calls/run, after 10,000 warmup calls. Instruction
counts are user-space whole-process counts minus the same program with a zero
iteration loop, divided by iterations. Inner-loop time uses performance.now.
Thus instructions include loop/bridge/GC work and time includes any tiering;
this is not an isolated CPU instruction latency. JS→Wasm loops in JS over an
exported `(i32,i32)->i32`; Wasm→JS loops inside Wasm over the same typed import.

| Path | Ferroscript instructions/call | Ferroscript ns/call | Node instructions/call | Node ns/call |
| --- | ---: | ---: | ---: | ---: |
| JS→Wasm | 12,365.9 | 979.8 | 54.5 | 3.34 |
| Wasm→JS | 12,150.9 | 963.5 | 113.1 | 5.87 |

Ferroscript time ranges were 936–1,205 ns and 951–1,147 ns respectively; Node's
export path ranged 2.54–4.66 ns. Earlier low-load repeats gave about 902/917 ns
with nearly the same 12.4k/12.2k instruction counts. The shorter 200,000-call
experiment had larger Node tiering variance (4–14 ns median across repeats).
Node can optimize this JS/Wasm boundary; the prototype cannot. Remaining costs
include checked dispatch, per-value conversion crossings and guest argument
arrays. A 382-sample, 199 Hz cycles profile (no lost samples) found 5.0% in
RegisteredType.try_root, 3.2% in heap-header lookup, 2.9% in RegisteredType.drop,
2.6% in typed-argument checking, 2.4% in ArrayRef.get and 2.1% in an explicit
TypeRegistry debug assertion. This supports investigating typed/batched
adapters; it does not measure their benefit. The test262 profile's assertions
are a material limit on extrapolating these results to a release build.
Rust must still translate traps. No per-call JSON or whole linear-memory copy
remains. Peak RSS at two million export calls was 61,808 KiB versus
57,748 KiB for zero work: evidence against linear per-call retention,
not proof of lower live memory or zero allocation traffic.

| Module | Bytes | Ferro compile ms | Node default ms | Node eager optimizing ms | Ferro / Node default / eager peak RSS KiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| Small (one function) | 31 | 0.974 | 0.0754 | 0.471 | 56,812 / 51,752 / 55,812 |
| Generated code-heavy module | 1,036,315 | 4,284.642 | 2.5055 | 73.472 | 160,732 / 56,144 / 64,520 |

Times surround only the Module constructor after warming the namespace/compiler
with an empty module; RSS is the **whole process including JS runtime, generator,
compiler and code**, not live module memory. The larger binary has 4,096
functions, each `local.get 0` followed by 82 `i32.const 1; i32.add` pairs. It is
real code, not custom-section padding. The small encoder and every opcode are
in `scripts/bench-web-assembly.py`, with no downloaded toolchain. Node default
uses lazy compilation (confirmed by its own --v8-options); eager comparison uses
`--no-wasm-lazy-compilation --no-liftoff`. Even eager Node and Cranelift use
different optimizers, so these are API workload comparisons, not equal compiler
passes. The eager comparison still exposes a substantial Cranelift bottleneck.

A separate 199 Hz cycles profile of the pruned large module had 865 samples,
none lost. Roughly 16.6% was InstDataEtorIter.next, 13.4% contextual hash lookup,
and several 5–6% shares were egraph simplification/insertion and scoped lookups.
The concentration is optimizing compilation, not copying the input. This
supports background compilation and investigating the existing safe quick
compiler separately; it does not justify weakening untrusted-code validation
or using the experimental single-pass allocator.

For the same 4,096 bodies, the internal-only fixture produces 135,168 native
text bytes and a 598,240-byte native image. An otherwise identical fixture
exporting every function produces 823,296 text bytes and a 1,943,152-byte image.
Pruning unnecessary host entries therefore saves 83.6% of text for this case.
The extra export section is 35,632 input bytes. Diagnostic elapsed runs were
about 4.2 versus 4.6 seconds; this is a code-size result with a modest compile
benefit, not a repeat-controlled RSS reduction claim.

### Presence and memory accounting

Fifteen alternating warmed runs, threshold 2, using the unchanged supplied page:

| Probe | Baseline → candidate instructions (median) | Change | Process wall ms | Peak RSS KiB |
| --- | ---: | ---: | ---: | ---: |
| Empty script | 33,717,341 → 33,999,122 | +0.836% | 8.803 → 8.664 | 30,064 → 35,188 |
| Warm page, tiered | 713,775,400 → 713,110,538 | -0.093% | 89.497 → 88.751 | 83,580 → 83,568 |

The page contains window.WebAssembly capability probes; it is not a pure
never-touch workload. It prints the same check marker in both binaries and
compiles no deliberate user module. Tier-up scheduling makes instruction/time
results noisy: final baseline instructions ranged 579–780 million, candidate
566–765 million. Earlier repeats gave -2.7%, +1.7% and +4.1% instruction changes
versus the final -0.09%; no speedup or precise upper bound is claimed. Empty
instructions remained stable within about 0.07%. Empty RSS moved by several MiB
between repeats (final medians differ by about 5 MiB), so neither lower
allocation traffic nor small code growth establishes a resident-memory saving.
The untouched-runtime unit test proves no host State or namespace object is
materialized; it does not assert zero other runtime initialization allocations.

| Fixed artifact | Baseline bytes | Candidate bytes | Change |
| --- | ---: | ---: | ---: |
| Rust CLI executable | 117,520,960 | 118,396,704 | +0.745% |
| Empty whole-program Wasm | 1,584,755 | 1,613,088 | +1.788% |
| Shared Script runtime Wasm | 2,177,573 | 2,208,450 | +1.418% |
| Shared native runtime artifact | 15,108,592 | 15,352,200 | +1.612% |
| Linked empty program Wasm | 3,840 | 3,840 | +0.000% |

Actual host layouts on the final 64-bit build: lazy State 208 bytes, Runtime 688,
Function 80 **plus** parameter/result Vec capacity at 104 bytes/ValType,
MemoryData 96, Compiled 144. Arc headers, maps, native host functions, GC objects
and allocator rounding are additional. Interning equal signatures across
functions remains worthwhile before lifting the function cap: 1,000 exposed
functions with ten parameters and one result currently duplicate about
1,144,000 bytes of ValType elements alone. That is a layout-derived expectation,
not a measured RSS saving. The validator also caps function parameters/results
at 1,000 each; the prototype's count quotas can still permit large native
metadata. A production byte budget must include total arity/import-signature
copies, not just linear memories. Limits bound counts, not captured graph bytes. Default Wasmtime memories reserve 4 GiB virtual address space per memory
before policy overrides; this is not resident memory. A small view intentionally
aliases the whole live linear memory until detached. No grow copy is made by
this bridge. Compilation temporarily overlaps the original JS input, a GC byte
snapshot, a Rust Vec and the rewritten binary, each around the input size,
besides compiler IR. The maximum size is checked before the snapshot allocation.
Reflection JSON/descriptors and memory accessors are on demand, signatures are
shared, and activation-scoped roots disappear after each call. The strong
callback/function/buffer retention costs are listed above rather than hidden by
the allocation-count improvements.

### Reproduction

Build only with `scripts/agent-cargo.sh build --bin ferroscript`. Preserve a copy
built at `92860212` as `target/web-assembly-study/baseline-92860212` before changing
source; do not change this worktree's branch while work is uncommitted. Then:

```sh
python3 scripts/bench-web-assembly.py --phase presence --runs 15 --out target/web-assembly-study/repeat-presence
python3 scripts/bench-web-assembly.py --phase calls --iterations 2000000 --runs 15 --out target/web-assembly-study/stable-calls
python3 scripts/bench-web-assembly.py --phase compile --node-eager --runs 15 --out target/web-assembly-study/eager-compile
python3 scripts/bench-web-assembly.py --phase code --out target/web-assembly-study/code
```

The script builds nothing, downloads nothing, runs each command in a 24 GiB
systemd scope with timeout, pins CPU 2, warms caches and preserves logs/counters
under --out. For portable sizes run each binary's `compile empty.js --link whole`
and `--link runtime -o ...` with separate local FERROSCRIPT_CACHE_DIR paths;
compare output and cached runtime files. Artifacts/profile logs remain under
`target/web-assembly-study/`, not in the source tree.

## Remaining work, in implementation order

Estimates are focused engineer-days including regressions and review, not a
schedule commitment. Several steps can overlap; the minimum complete interface
is roughly 6–11 engineer-weeks, longer if full Wasm GC/thread/worker interoperability
is included. This prototype is not ready to advertise as complete WebAssembly.

| Work | Estimate | Dependency / completion criterion |
| --- | ---: | --- |
| Gate private compiler rewrites per module | 1–3 days | Preserve runtime optimizations; generic author calls/custom names and fresh GC struct identity; include trust mode in code-cache keys |
| Harden the exposed surface and constructors | 3–5 days | Memory/Table/Global constructors, Table.grow, precise ToIndex/default/error ordering, numeric immutable-global imports, multi-value iterable results, non-null funcref results, reflection/customSections, callable Error constructors and subclass/new.target metadata |
| Opaque traced externrefs and weak identity | 5–10 days | Collector scanning/relocation/barriers; cycles including JS callbacks and Wasm resources; enable GC author modules only after adversarial casts cannot reach JS internals |
| Per-agent caches and ownership | 3–6 days | Resource aliases/reexports and cross-realm identity, real weak wrapper lookup, import closure cycles, bounded store resources that can be reclaimed; function names for reexported host imports; structuredClone(Module) shares compiled code, unsupported wrappers fail DataCloneError |
| Typed exceptions | 3–5 days | Tag/Exception/JSTag, imported/exported tags, getArg/is and traceStack, internal/public exception translation and catch/rethrow identity; improve Wasm trap stacks |
| Complete memory behavior | 4–8 days | Vendored successful-grow notification including grow(0), shared external SAB storage/atomic interactions and interruptible waits, fixed/resizable conversion methods only after live-length storage exists; larger buffer indices |
| Promise compilation and instantiation | 3–5 days | Intrinsic promises, bounded background jobs/completions, CLI and embedder wakeup/pending-work integration, cancellation cleanup, small/large/concurrent payload measurements |
| Streaming entrypoints | 2–4 days | Response/status/type/MIME/body rules, intrinsic Streams, backpressure/abort, rejection ordering, bounded buffering, then incremental compilation separately |
| Conformance and boundary performance | 4–8 days | Fetch upstream suites only under target/, run relevant standards checks when authorized, adversarial resource/recursion tests, typed/batched conversion adapters retaining precise catch semantics, signature interning/native-metadata byte budgets; repeat runtime/code-size/perf gates |

Additional feature interoperability (foreign GC reference JS wrappers,
memory64/table64, compile options/string builtins and evolving buffer methods) needs explicit
feature/version decisions rather than accidentally inheriting every Wasmtime
flag. SIMD and tail calls are already suitable internally; v128/exnref crossing
must continue to reject. WebAssembly does not itself create OS threads: shared
memory support must cooperate with the engine's agent/worker architecture.

### Requirements unavailable in the current infrastructure

No minimum-list requirement appears fundamentally incompatible with compiling
JavaScript to Wasm GC in the same Store. The following cannot be met **by the
current prototype/infrastructure without extensions**, and are not claimed:

- Generic author Wasm GC with current process-wide private rewrites: equal
  fresh one-f64 structs are collapsed into Number immediates; private helper
  names can substitute call bodies. A per-module compiler trust mode is needed.
- Opaque, cycle-collectible externrefs with unrestricted author Wasm GC: direct
  anyref conversion leaks structural implementation types; OwnedRooted host-data
  substitutes leak cycles. This needs the collector cell described above.
- Correct detachment after an internal successful memory.grow(0): size polling
  cannot distinguish it from no operation. Add a VM notification/generation or
  comprehensively instrument successful growth; a size check alone cannot work.
- Full 4 GiB/memory64 buffer exposure and live resizable external buffers: the
  current external buffer layout uses signed i32 lengths and fixed views.
  Wasmtime Memory support alone does not supply the missing JS storage semantics.
- Shared external memory through a real SharedArrayBuffer: current ExternalBytes
  only describes ordinary buffers; add the shared backing/lifetime service.
- A hard compile-time deadline or peak compiler-memory bound from fuel/epochs:
  those interrupt executing Wasm, not Cranelift. Preflight quotas help but do not
  cancel compilation; use a bounded isolated compiler process for a hard limit.
  Blocking atomic waits likewise require a VM wait/cancellation change before
  enabling threads under a wall-clock host budget; fuel/epochs alone cannot
  wake today's parked thread.
- Collection of unreachable Store-owned instances/host Func closures in today's
  lifecycle. Counts are bounded but their captured graphs can remain large;
  collector-integrated ownership/release is needed before removing those caps.
- Native-code compilation on an actual compiler-free embedder: no such shipped
  build exists here. Define CompileError for denied/unavailable compilation,
  preserve validation, and document loss of compilation rather than pretending
  precompiled-runtime packaging provides a compiler.

The missing constructors, async APIs and exception APIs are implementation gaps,
not architectural impossibilities. No author-module disk cache is enabled.

## Final validation

At implementation commit `d2f14537`, all required targets passed. Each command
ran in the foreground inside
`systemd-run --user --scope -q -p MemoryMax=24G -p MemorySwapMax=0 -- timeout 3600 ...`,
with stdout/stderr logged under `target/web-assembly-study/` and the wrapper's
host-wide build/test slots intact:

| Check | Result | Log |
| --- | --- | --- |
| `FERROSCRIPT_JS_VARIANTS=default,unoptimized scripts/agent-cargo.sh test --test js_regressions` | 1,594 passed, zero failed | final-js-regressions.log |
| `scripts/agent-cargo.sh test --lib` | 544 passed, 26 ignored, zero failed | final-lib.log |
| `scripts/agent-cargo.sh test --test cli` | 22 passed, zero failed | final-cli.log |
| Three prototype scripts, native / threshold 2 / threshold inf | Nine runs passed against exact Node stdout | mode-checks.log |
| Spine with copying and mark-compact collectors | Both passed; default generational is covered above | collector-checks.log |
| Infinite author Wasm loop with `--fuel 100000000` | Host OutOfFuel; neither JS catch nor return marker executed | fuel.log |
| `python3 scripts/agents.py check --path .` | Passed | final-agents-check.log |

The mode probes used `--tiered` with `FERROSCRIPT_TIER_THRESHOLD=2` and `inf`;
native probes used ordinary eager `run`. Node golden stdout was generated with
the supplied 24.16.0 executable and `--expose-gc`. Test262 was not run. No suites
were downloaded or copied, no Bowser build/run/write was performed, and no push
was made. Benchmark and profile reproduction artifacts remain under target/.
After the checks, `git fetch origin && git merge origin/main` succeeded:
origin/main was `88555121f7978e7d48a2164e6cef7e901c674515`, already an ancestor,
and Git reported “Already up to date.” No merge commit or conflict resolution
was needed. The repository check passed again afterward; source remained at
the tested implementation commit. Only this study/result record changed later.

## Performance follow-up (November 14)

Release CLI built with `scripts/agent-cargo.sh rustc --release --locked
--offline --features test262-cache --bin ferroscript`; prior measurements used
the test262 profile with debug assertions. Five alternating runs, 2 million
calls, CPU 2; background load is retained with each new raw measurement. The
new timing harness waits for the one-minute load average to fall below 3.

| Boundary | Instructions/call | ns/call | Node instructions / ns |
|---|---:|---:|---:|
| Previous prototype, assertions | 12,366 export / 12,151 import | 910 / 909 | 58 / 3.36; 115 / 5.26 |
| Release, checked boundary | 6,771 / 5,427 | 466 / 359 | 60 / 2.96; 112 / 5.61 |
| Typed entries, primitive arguments | 2,028 / 847 | 96.9 / 42.4 | 61 / 3.54; 110 / 5.54 |
| Direct same-store entries | 1,544 / 296 | 66.5 / 11.4 | 59 / 3.42; 113 / 5.60 |

The typed prototype specializes `(i32,i32)->i32`, with a correct generic
fallback. It converts arguments once in Wasm, makes no argument array or Rust
GC root per call, and reuses registered typed entries. The import adapter
retains its JS callback in a Wasm global traced by the collector. There is no
Rust callback root conversion in this path. Other signatures still use the
existing checked fallback; generating further signatures is remaining work.

`examples/web_assembly_floor.rs` measures the primitive Wasmtime floor without
JS conversions or protocol: empty host round trip 78 instructions / 4.09 ns;
`TypedFunc::call` 241 / 11.67 ns; Wasm -> typed host -> typed Wasm 309 / 14.51 ns.
A host frame only at outermost entry is rejected: an inner trap skips the
intermediate JavaScript catch, which cannot be repaired at the outer frame.

The direct alternative uses an empty private tag and Wasmtime's existing
exception tables. Host-only, nonserialized CodeMemory permissions authorize
which author modules' language traps may reach which runtime landing pads.
The native signal handler and software-trap unwind path search only for those
pads, within the current contiguous Wasm activation. A zero-payload non-ref
catch performs no exception-payload loads; its null exception ABI argument is
dead. The catch immediately consumes a TLS integer trap kind, reconciles memory
and throws the guest RuntimeError (RangeError for stack overflow). Ordinary
Wasm catches cannot intercept a language trap. Fuel, epoch interruption,
allocation failures, internal assertions and unknown future trap kinds never
match the allowlist and remain host termination. JavaScript exceptions use
their normal traced exception path, preserving identity and stack. This changes
no compiler code generation. Pulley retains typed host boundaries until its
trap/resume path is separately validated.

The native direct call path uses the existing JS call-depth protocol and the
store's Wasm stack checks. Its memory-view flag is zero until a buffer is
exposed; no-memory calls need one flag load instead of a host reconciliation.
Views require reconciliation on return, trap and JS throw, and before entering
a JS import. No microtask checkpoint is added on a boundary.

A fixed-period `instructions:u` profile with the perf map identifies the
remaining export work: scalar call dispatcher, exported native JS wrapper,
`fs_require_call`, and method lookup. These are JS function protocol/conversion
costs, rather than host type registration/rooting. Further large reductions
need a guarded monomorphic numeric call-site entry or cross-module inlining,
while retaining JS coercion, depth limits and catch semantics. Import calls
are now near the general JS scalar-call protocol floor.

Author compilation now selects the engine's existing quick Cranelift compiler
(no optimization, supported backtracking register allocator), without module
inlining. `FERROSCRIPT_WASM_COMPILER=full` retains a comparison path. Missing
quick compilers fall back to full compilation. The experimental single-pass
allocator is never selected for untrusted author modules. Measurements and
the final measurements below distinguish first-use work from presence.


### Current native facade and startup ownership

The JavaScript facade has been removed. Native runtime kernels use one
operation dispatcher per public function family, rather than embedding and
compiling a JavaScript prelude. Shared Script runtimes carry one private generic
lazy-property function, no new GC type, no author-Wasm service Func and no
WebAssembly host state. Existing `ferroscript:engines.load` handles the cold
native-extension request. `embedding::link` supplies that loader as well as
the ordinary host services; Rust embedders implement no WebAssembly adapter.
A custom host-contract implementation must support this optional trusted
native-extension request, or disable the option. The whole-program path keeps
its native kernels only when feature analysis finds WebAssembly or a potentially
observing dynamic/reflection operation.

The first namespace read creates the namespace and nine private lazy data
properties. It does not construct prototypes, snapshot canonical names, compile
code, register the author service or create its Store state. The first class or
method use links a trusted native unit into the same runtime and installs the
remaining unmodified properties into the original namespace. Writes, deletions,
reflection, inherited assignment, sealing and freezing preserve ordinary data
property semantics. Flags are private and cannot be constructed from a JS
property descriptor. The common getter fast path is unchanged; private flag
handling is confined to existing accessor/cold reflection branches. The one
private materializer uses the general JS call ABI and deliberately gets no
scalar specialization. Hidden getters are engine code, never observable source.

This second level matters: the warm page reads `window.WebAssembly` and tests
property presence without calling Wasm. An intermediate DLL-on-namespace design
cost 172.79 million extra instructions (691.00M -> 863.80M, 25.0%). Its first
use restored compiler metadata and copied/hashed the page's canonical names.
Caching native code alone did not remove that work. Namespace-only probing now
avoids this entire path. First actual class use still pays that cold cost;
packaging a relocatable precompiled facade and reducing the name snapshot are
remaining improvements, not hidden in the presence measurement.

The fixed engine-owned facade's portable unit/native-code cache is private,
build/configuration keyed and bounded by the existing aggregate 512 MiB cache
and a 2 MiB facade-record bound. Its key includes SHA-256 over runtime identity,
placement and canonical-name digest. This is distinct from an author-module
cache: author native artifacts are never accepted or cached on disk.

A precompiled **whole-program** artifact with runtime compilation disabled is
covered: validation works and Module construction throws CompileError. A cold
shared-runtime native-facade load still needs a matching precompiled payload or
a compiler. The current DLL packaging does not supply a portable cold payload
for a genuinely compiler-disabled shared runtime. That is a remaining embedding
gap; ordinary precompiled-runtime builds still link Cranelift.

### Final boundary comparison

The final inline-conversion native facade measures **1,490 instructions / 64.0 ns
per export call** (Node **57 / 3.39 ns**) and **289 / 12.6 ns per import call**
(Node **115 / 5.61 ns**). Before inline conversion, the separate native unit
measured 1,585 / 70.7 and 392 / 16.5: calls back into Core's numeric helpers had
reintroduced crossings. Number boxing and small-integer decoding now occur
inside the generated entry. There is one conversion per value, with full
ToInt32/coercion fallback and constructor rejection through the ordinary call
protocol. `new`, bound construction, Reflect.construct and Proxy construction
are checked. The native wrapper's function name, length and identity remain
ordinary JS function metadata.

These are loop-inclusive measurements, not the hardware cost of `call`: they
include property lookup, the JS scalar dispatcher, numeric result addition and
loop bookkeeping. The signature specialization is `(i32,i32)->i32`; other
numeric signatures remain on the checked fallback. Calling an import re-enters
the JS frontend, including its context/depth protocol. Re-entrancy, nested trap
catches, direct eval context, generators, coercion throws and unchanged
microtask ordering are covered. Memory-exposed instances still require a host
reconciliation scan; the view flag is sticky and those costs are not represented
by the no-memory call loop.

A reachable next target is roughly 100–250 instructions for a monomorphic numeric
export and 150–250 for a numeric import, rather than a promise of Node's inlined
54-instruction loop. It requires a guarded numeric call-site entry that bypasses
general JS dispatch while retaining coercion fallback, dynamic replacement,
context/depth checks and catch semantics. Cross-module/cross-language inlining
would be required to approach Node's direct-call floor generally. More typed
signatures alone do not remove that dispatcher cost.

The private trap extension is intentionally narrow. It touches Wasmtime
CodeMemory permissions, native signal/software trap unwinding, exception-table
landing-pad lookup and TLS trap-kind transfer. It does not turn all traps into
ordinary Wasm exceptions and does not change Cranelift exception-table emission.
The pad has no payload and its null exception-ref ABI argument is never read.
Only the authorized runtime adapter consumes it, immediately. OutOfFuel and
epoch interruption remain host termination, including across nested frames.
The explicit fuel-loop probe terminates without either JS catch or completion
marker. Pulley's typed-host fallback still needs separate direct-unwind work.
Stack overflow in author code is converted to RangeError; deep author recursion
that then overflows a runtime JS callback prologue needs a shared stack-headroom
policy before intermediate JS catches are fully reliable. Fast author traps
also currently lose author backtrace frames; JS import exceptions preserve
their original value and stack.

### Compiler diagnosis and policy

The approximately 1 MiB shapes are reproducible in `scripts/bench-web-assembly.py`:
4,096 small functions, each 82 repeated constant/add pairs (1,036,315 bytes),
and 16 large functions, each 21,500 pairs (1,032,152 bytes). Neither downloads
anything or uses an external assembler. The timed region begins after an empty
Module has initialized the facade/compiler. Node's default compilation is lazy;
its eager optimizing comparison uses `--no-wasm-lazy-compilation --no-liftoff`.

| Shape / affinity | Release full ms/MiB | Quick ms/MiB | Node eager ms/MiB | Node default ms/MiB |
|---|---:|---:|---:|---:|
| Many small, one logical CPU | 2,769 | 272 | 72.5 | 2.48 |
| Few large, one logical CPU | 4,077 | 271 | 118 | 2.24 |
| Many small, four logical CPUs | 1,026 | 141 | 33.7 | 1.57 |
| Few large, four logical CPUs | 1,582 | 134 | 46.7 | 1.28 |

The earlier assertion build took 4,285 ms on the many-small module, versus
2,736 ms in release with the full optimizer, then 269 ms with quick compilation
on one CPU. The 31-byte module takes 0.597 ms full / 0.512 ms quick on one CPU,
0.490 / 0.480 on four. Four logical CPUs here are **two physical cores and their
SMT siblings** (2,3,18,19), not four physical cores. One-CPU comparisons use CPU 3.
`RAYON_NUM_THREADS` was unset. Compilation parallelism was already enabled;
a one-CPU affinity, rather than a hidden environment restriction, limits that
case. More threads help many functions and help less when there are only a few.

A full-compiler trace attributes 2,844 ms to code generation, 15.7 ms to
restricted validation, 5.3 ms to BufferSource snapshotting and 0.26 ms to the
boundary transform. A 20-million-instruction-period profile (no lost samples)
finds Cranelift egraph iteration/insertion/simplification and register allocation
dominant. Both synthetic shapes are straight-line code: this is not a LICM
loop/block-limit regression. Release assertions explain part, not most, of the
old result. The runtime's maximum optimization and module inlining are expensive
for code that should execute promptly after author compilation.

The chosen default reuses the existing same-Engine quick Cranelift compiler:
optimization level none, supported backtracking register allocator, no module
inlining. `FERROSCRIPT_WASM_COMPILER=full` is an experimental comparison override.
No second Engine/Store or unsafe cross-Engine Module transfer is involved.
Small modules also use quick: measured startup is comparable and an arbitrary
size threshold is unsupported by the two execution probes. Missing/unsupported
quick configurations fall back to full compilation. The experimental single-pass
allocator is never selected for untrusted code.

Winch is not enabled by the vendored crate configuration. This version's Winch
configuration rejects GC, typed function references, relaxed SIMD, legacy EH
and stack switching; AArch64 additionally rejects threads, and SIMD instruction
coverage is incomplete. Globally selecting it would reject the GC JavaScript
runtime. A mixed Winch/Cranelift compiler needs callable-convention and proposal
fallback plumbing, rather than silently failing valid author modules. Reusing
quick Cranelift is the smaller sound improvement; a baseline compiler with
per-module fallback remains a future option.

The compute probes execute 20 million iterations inside one Wasm export, keeping
boundary overhead outside the loop:

| Probe | Full instructions / ns per iteration | Quick instructions / ns | Node instructions / ns |
|---|---:|---:|---:|
| Tight integer LCG | 6.00 / 0.736 | 6.00 / 0.736 | 15.97 / 0.783 |
| 2 MiB masked load/xor/store | 10.00 / 0.422 | 12.00 / 0.431 | 20.96 / 1.008 |

Quick therefore costs 20% more instructions and about 2% time on the memory
probe, and no measured tight-loop penalty. These two kernels do not establish
an application-wide tradeoff: the synthetic constant chains, in particular,
lose aggressive folding and produce substantially larger quick code. Code-size
results below count native text and serialized artifacts separately.

`new WebAssembly.Module` remains synchronously expensive: about 270 ms/MiB on
one CPU for these shapes, plus validation/snapshot overhead and first-use
facade work. Quick compilation does not make a seconds-long synchronous compile
appropriate on an event loop. **compile/instantiate promise APIs are still absent**;
no asynchronous API is exposed that secretly blocks the event loop. Their next
implementation must snapshot/check arguments on the JS thread, compile on a
bounded worker queue, transfer the compiled Module back, instantiate on the
owning Store thread and resolve intrinsic promises at the existing job
checkpoint. Completion wakeup, cancellation and retained-input/code quotas
are required before exposing them. A small-module synchronous-in-a-job shortcut
would need measurements and a bounded threshold; none is claimed here.

### Remaining scope and shipping gates

No Part 4 API expansion was undertaken while the performance work remained
unfinished. Memory/Table/Global constructors are still rejecting stubs;
exported resource methods remain the prototype's subset. Table.grow,
Module.customSections, async overloads, Tag/Exception/JSTag and streaming/MIME
handling remain absent. Browser stays off on that basis; replacing a browser
adapter with this engine-owned service is the intended completed design.

Prioritized estimates, including regressions/review:

| Next work | Estimate |
|---|---:|
| Additional typed signatures and guarded numeric export call sites | 5–10 engineer-days |
| Relocatable precompiled facade, cold-name snapshot reduction, complete realm ownership | 3–6 days |
| Memory constructor/full API and successful-grow(0) notification | 3–5 days |
| Table constructor/full API; Global constructor/full API | 2–4 days; 1–2 days |
| Module exports/imports precision and customSections | 1–2 days |
| Bounded background compile/instantiate and event-loop completions | 3–5 days |
| Tag/Exception/JSTag, both directions and stack headroom | 5–10 days |
| Streaming over Response/Streams with MIME/status/body rules | 2–4 days |
| Opaque externref collector cells, unrestricted author GC and reclaimable ownership | 1–2 weeks |
| Hard compile quotas/cancellation, adversarial safety and complete conformance | 2–4 weeks |

No minimum-list requirement has been proven inherently impossible in this
architecture. Current caps, restricted author features, missing successful
internal grow(0) notifications, cold compiler-disabled shared-runtime packaging,
stack headroom and unavailable resizable/shared external buffers are implementation
gaps. Epoch/fuel cannot enforce compiler deadlines; hard compiler isolation
remains necessary for that stronger host policy. The private trap optimization
requires a careful vendored-VM review before shipping, especially unusual
unwind configurations, host callbacks, stack exhaustion and Pulley.

### Presence measurements and remaining budget uncertainty

Fifteen alternating warm-cache release runs on CPU 3, tier threshold 2,
measure empty-script medians of 25,613,609 instructions disabled versus
25,624,387 enabled: **+10,778 / +0.0421%**, versus +0.84% in the assertion
prototype. Elapsed medians are 6.386 and 6.394 ms (+0.008 ms), within run noise.
This meets a practical unmeasurable-time goal but **does not meet literal zero
extra empty-script instructions**. The remaining cost is one lazy global data
binding/hidden native getter and its function metadata; all group-specific
host Funcs, prototypes and GC types are absent before use.

The warm-page medians are 703.48M disabled and 697.91M enabled (-0.79%),
78.55 versus 78.01 ms. These are not evidence of a speedup or proof of the
0.1% budget: asynchronous tier-up causes a wide 422–730M baseline and
499–747M candidate range, even in this quiet window. The namespace probe no
longer loads the service (covered by a host-state assertion), but a precise
0.1% whole-process upper bound remains unestablished. All fifteen runs started
below load 3; recorded one-minute loads were 2.940–2.945. The intermediate
25% first-touch regression is removed, rather than included as noise.

The primitive direct Wasm-to-Wasm floor is **20.0 instructions / 1.42 ns**,
including the Wasm loop bookkeeping. Repeated floor measurements in the same
quiet window give empty typed host round trip 78.0 / 3.95 ns, TypedFunc::call
236.0 / 11.13 ns, and Wasm -> host -> typed Wasm 304.0 / 14.08 ns. Five runs
per mode, two million iterations minus zero-iteration process instructions;
`examples/web_assembly_floor.rs` contains the complete generated modules.

Native size for the many-small synthetic module:

| Exports | Full text / serialized image bytes | Quick text / serialized image bytes |
|---|---:|---:|
| None (4,096 internal functions) | 135,168 / 598,240 | 1,576,960 / 2,732,256 |
| All 4,096 functions exported | 823,296 / 1,943,152 | 2,269,184 / 4,081,264 |

The internal constant-chain probe is 11.7 times larger in text with quick
compilation. The exported case additionally counts typed host entry wrappers;
these are not resident-heap measurements. Host layout probes report a 216-byte
service State only on first use, a 744-byte shared Runtime helper record,
88-byte function records and 96-byte memory records, before collection capacity
and Wasmtime-owned native/store metadata.

Raw measurements and binary SHA-256s remain under
`target/web-assembly-perf/{calls-final,presence-two-stage,floor-final,compile-*-quiet,compute-*-quiet,code-*}`.
Measurements use release binaries; comparisons with the original assertion
profile are explicitly labelled above. Quiet timing runs require a one-minute
load below 3 before each measurement and pin the stated CPUs. Three other
agents were active; fixed-period instruction profiles need not be quiet and
are not used for timing claims. The final profile uses a 20,000,000 instruction
period and a perf map, with no lost samples. It still locates the general JS
scalar dispatcher, native wrapper and JS loop numeric/property operations as
the dominant costs. Compiler profiles use the same fixed period.

## Replayed on main: bounds and attribution

The conflicted squash-history merge was aborted. Only the 19 WebAssembly commits
above `92860212` were replayed onto `origin/main` `de890303`. Four conflicts were
option additions: retain Fetch's server/browser header policy at bit 40 and put
WebAssembly at 41/42. The inverse policy decoder now preserves both, with a
roundtrip test. Main's Console rewrite and encoded startup/source-identity work
remain intact. `git diff origin/main --stat` contains only this lane's work.

The required main baseline is a fresh release CLI built at `de890303` in this
worktree with the requested agent-cargo command, then the branch was restored.
No feature-disabled control substitutes for main. The original browser code
was not used or changed. Measurements below precede the new numeric call entry.
Raw counts, binary hashes, affinities and load ranges are in
[web-assembly-main-followup.json](web-assembly-main-followup.json).

### Presence against main

The old +0.04% comparison was against a feature-disabled build of the prototype;
it did not isolate every Rust-side cost against clean main. The rebased first
101-pair default-threshold run instead measured +0.179% page instructions.
The namespace probe still avoided loading the service; the new comparison
exposed a fixed host cost.

An identical-artifact control ran exactly the same main-built portable Wasm in
both CLIs. Their cached native text was byte-identical (7,200,768 bytes), but the
new host spent about 106,000 extra instructions. Fixed-period startup profiles
found FunctionName deserialization outlined in the new executable and inlined
inside Vec's visitor in main. Each empty-script runtime has over 6,000 such
records. An explicit inline decoder preserves the original struct/sequence/map
wire format and removes that per-record fallible call and associated moves.
A native serialization/backtrace regression covers function indices, name
offsets and lengths. This is a loader improvement, not missing API work hidden
behind a different benchmark mode.

The identical-artifact median becomes 20,062,190 versus main's 20,162,977 after
that change. Sharing cold native services in the old optional Temporal slot
restores the per-Store state size, but did **not** resolve that instruction cost;
it is a layout/ownership improvement, not a claimed measured speedup. Sharing
one namespace scope across its hidden native getters removes eight scopes and
eight capture arrays; the property key lives in the existing private native
Function metadata word, with its source-defined bit clear. Reflection still
exposes ordinary data properties and preserves namespace identity and writes.

| Default-threshold tiered program, 101 alternating pairs | Main instructions | Current instructions | Paired median difference; bootstrap 95% interval |
|---|---:|---:|---:|
| Empty | 21,833,817 | 21,765,228 | -0.3152%; [-0.3188%, -0.3116%] |
| Warm page | 125,695,730 | 125,671,326 | -0.0199%; [-0.0208%, -0.0184%] |

The upper interval is below the +0.1% page budget. CPU 3 is pinned, all process
threads are counted, caches are warm, and the default tier threshold is 1,000.
These are instruction claims; no wall-time claim is inferred from the loaded
host. A quiet repeat is queued separately. New call-path changes require a new
final presence comparison, rather than inheriting this result automatically.

Whole-program empty output is **1,594,605 bytes on main, 1,594,915 now**:
+310 bytes / +0.0194%, versus the earlier +1.79%. The absent group's classes,
service kernels, lazy dispatch entry and types are omitted. The small residual
is shared lazy-data-property reflection handling, not a WebAssembly prelude.

### Native expansion on dynamic shapes, and enforced limits

`benchmarks/web-assembly/code-size.py` generates two original approximately 1 MiB
binaries, with dynamic inputs and observable operations: 4,096 small integer LCG
functions, and 16 large unrolled load/xor/store functions over 2 MiB of memory.
They are not constant chains and contain no downloaded code. Counts are stable
across three repetitions; loaded-host compile times in the raw records are not
quiet timing claims.

| Shape | Full text MiB / Wasm MiB | Quick text MiB / Wasm MiB | Full / quick serialized image MiB per Wasm MiB |
|---|---:|---:|---:|
| Dynamic integer, many small (1,003,562 Wasm bytes) | 0.788 | 0.788 | 1.482 / 1.482 |
| Dynamic memory, few large (1,048,519 bytes) | 0.652 | 1.336 | 0.885 / 1.866 |

The 11.7x constant-chain difference is chiefly lost folding; quick compilation
is not universally an 11.7x expander. The memory shape still doubles native
text, so it is not free. Both forms remain supported by the same Engine/Store.

Accepted author native text, including host-entry trampolines and final text
alignment, is bounded by **min(64 MiB, 64 KiB + 16 * original Wasm byte length)**.
Each function additionally has a **16 MiB** ceiling. The compiler enforces the
function ceiling during machine emission, checks completed/cached function
sizes, charges a shared atomic budget as parallel results finish, and checks
the final text section before executable publication. Hitting a limit rejects
Module construction with CompileError; validate can still return true for a
valid binary. The original 8 MiB input and 10,000-function limits also remain.

Bounded compilation bypasses native disk caches and module-wide inlining.
Unsupported backends fail before compilation; Cranelift advertises the required
emission checks. Worker-local limits restore on both normal return and unwind.
The wide-adapter regression is only 7,090 Wasm bytes but produces excessive
host-entry code without a bound; it now rejects with CompileError. A low-level
failure/reuse test verifies that the next unrestricted compilation still works.
A separate unbounded emission specialization avoids checking the ceiling on
every machine instruction of ordinary runtime compilation.

This is a bound on accepted/published code, not a hard compiler-RSS deadline.
Already running workers may finish their current instruction/function before
cancellation; constant pools and bounded jump-table emission can temporarily
overshoot a function's ceiling before rejection. IR, validation/type metadata,
data images and simultaneous independent Store compilations need their own
resource policies. Hard compiler isolation remains separate work. No author
native-code disk cache was introduced.

### Checks after rebasing, before API expansion

The first full JavaScript run passed 1,620 cases and failed two variants of the
new protocol fixture: it used direct eval syntax in the whole-program harness,
which intentionally has no eval compiler. Following the existing eval fixtures,
the direct-eval callback is now created from conditional source in linked CLI
runs; whole programs still exercise arguments/this/new.target, generator,
re-entrancy, exceptions and construction checks. All 22 WebAssembly variants
then passed. The full suite will be repeated at the end.

The capped foreground library run passed **552 tests, 26 ignored**; CLI passed
**24**, and agents.py passed. After the numeric prototype, all 12 original
regressions pass native, threshold 2 and infinity (**36/36**); the recursion
probe also passes with a call-depth budget of 16. Node golden output is produced
with the pinned 24.16.0 executable. No Test262 suite ran.

Before new constructors, the WPT rerun is **296 passed, 452 failed, 28 pending**
(vs 287/461/28 previously), with six setup failures. Fifteen served-ESM inputs,
four HTML realm/frame tests and one unavailable IDL harness are reported as
unsupported harnesses, not passes. Per-directory counts are retained with each
subsequent group; no upstream source is committed.

## Third-turn continuation: current implementation

This section supersedes earlier status lists and unfinished-work estimates.
The original study and the second-turn numbers above remain historical records.
The first rebase replayed this lane's commits, not its stacked web-platform
ancestors. A final ordinary rebase brought in main `3f7dae8b`, including
compression streams, mapped startup metadata and hashed cache filenames.
Overlapping option/source/linker additions retain both groups. Fetch policy is
bit 40, compression and its Cargo capability bits 41–43, and WebAssembly bits
44–45. The inverse decoder and its expanded roundtrip test preserve all three.
Main's newer files are not replaced with the old stacked versions.

### Export call path and measurement correction

The earlier 1,490-instruction measurement sets the tier threshold to 2, warms
the loop once, and times its second invocation. That invocation still executes
in tier zero: promotion has no on-stack replacement and applies at the next
entry. It is a valid cold-tier measurement, but is not the steady native ABI
floor. The benchmark now records execution mode and warmup count explicitly.
Native and threshold-2 steady measurements warm 100 invocations; the historical
threshold-2/one-warmup case is retained separately. Startup and identical warmup
instructions are subtracted with a zero-iteration run. Node uses the same driver.

Three changes address the export dispatcher, without adding checks to ordinary
JavaScript imports. First, an immutable exported `(i32,i32)->i32` function gets a
native scalar body and the existing PLAIN/AGNOSTIC scalar protocol flags. Its
private unmarked twin handles coercion, construction, odd arity and other slow
cases. The cold fallback makes its argument array only when needed; forwarding
the hot argument vector would defeat scalar eligibility. Second, an opaque
Scope word carries the immutable native table slot instead of loading it from
a captured GC array. The twin has a separate ordinary scope, preserving eval
and coercion callbacks. Third, the numeric two-argument dispatcher recognizes
that private marker, checks realm, source-defined flag and small-integer
arguments, decodes once and calls `fs_web_wasm_fast_number`, returning an
unboxed f64 through the existing split numeric return protocol. Other uses
retain the general boxed-value fallback. Public name/length, identity, native
stringification, argument conversion and thrown-value identity are unchanged.

Without exposed linear-memory views, the numeric path contains no
argument-array allocation, Rust host crossing,
per-call type registration or rooting. It still checks JavaScript call depth,
function/realm/argument guards and both typed indirect-call entries. Coercions
run in their specified order through the general path; arguments outside the
small-integer range and other signatures remain there too. The regression
covers coercion re-entry and eval, recursion limits, numeric/boxed consumers,
large i32 results, errors used inside arithmetic and function construction.

Fixed-period profiles use `perf record --delay 1000 -e instructions:u -c
20000003` and the engine perf map, with no lost samples. The original cold
1,490 path sampled approximately 54% in the tier-zero loop, 21% in scalar
protocol dispatch, 7% number allocation, 7% typed wrapper, 9% property/numeric
helpers, and 2% author code. In the old native path the explicit scalar
protocol alone sampled 43%, the split dispatcher 20%, typed wrapper 14%,
lookup 7%, loop 8%, author 4.5%, and boxing 3%.

After the numeric entry, the final main-based profiles sample 33–38% in the
compiled loop including inlined guards, 21% method lookup, 10–13% private trap
adapter, 6–8% author code, 20–24% split entry and 2–3% number encoding. Earlier
builds sampled substantially different proportions at the same total call cost;
fixed periods, inlining and interrupt skid limit this attribution. Number
encoding includes allocation-free small-integer tagging, not just heap boxing. These are sampled instruction
pointer proportions, **not an exact additive instruction ledger**: this CPU's
instruction event can skid, and generated helpers inline. The accompanying
objdump path shows about 120 executed instructions in the guarded split entry,
including stack/register saves, GC representation/realm guards, call budget,
table checks and return conversion. A 144-byte stack frame and five callee
saved registers remain. The standalone trap-pad probe isolates its cost more
reliably than assigning sampled percentages to individual instructions.
Raw reports and annotated machine paths are in target/web-assembly-third/
profile-{calls,final,main-final}/; `benchmarks/web-assembly/profile.py` reproduces
the fixed-period probes and disassembly. The original floor modules are committed.
The Number-record fallback now decodes primitive payloads directly with the
engine's numeric ToInt32 helper, retaining coercion through the twin only for
non-numeric values. This avoids argument arrays for fractional/large primitive
numbers. The small-integer benchmark already uses the earlier branch, so this
last correction is not presented as a large win for that benchmark.

The direct same-store call floor is 20 instructions; adding the private Wasm
trap pad makes it 48. The empty typed-host round trip is 78, TypedFunc::call
251, and Wasm-to-host-to-typed-Wasm 319 in the current floor executable.
The 28-instruction pad overhead is a real remaining cost. An outer host frame
cannot replace it: a JavaScript catch between nested entries would miss a trap.
Epoch/fuel termination remains host termination and cannot be caught by this
private tag. Ordinary imported JavaScript calls keep the previous protocol.

Further improvement should fuse export lookup with a guarded signature-specific
call site and reduce generic frame spills/guards. Roughly 250–300 instructions
including this loop is a plausible engineering target, not a measured result.
Approaching Node's inlined export requires compiler feedback and cross-module
inlining/effect information; another host trampoline would not provide that.

### Constructors, identity and reflection

Memory now accepts ordinary 32-bit unshared descriptors, has a branded buffer
getter and grow, and exposes fixed external ArrayBuffers. Every successful grow,
including grow(0) inside author code, invalidates the previous buffer. A native
memory growth generation distinguishes zero growth without copying memory.
Failed growth preserves the old buffer. Internal native maximums enforce the
profile's limits when the source descriptor omits a maximum; original module
reflection retains the source declarations. Shared/memory64 construction is
rejected; resizable-buffer conversion methods and tentative type methods are
absent. Those remain explicit compatibility gaps, not silently resizable views.

Table supports anyfunc/externref construction, length/get/set/grow, omitted and
explicit undefined/default values, range/type errors and identity-preserving
function/object storage. Global supports i32/i64/f32/f64, externref and anyfunc,
mutable and immutable value access, f32 rounding and BigInt conversion. v128
JavaScript conversion rejects with TypeError; an immutable setter rejects before
coercing its input. Immutable primitive global imports remain unfinished.

Memory/Table/Global wrappers are canonical across repeated exports and across
instances re-exporting an imported resource. A store-owned native identity map
uses stable same-Store VM definitions, and a traced guest cache keeps wrapper
identity. No VM address is exposed to JavaScript. These caches live until Store
destruction, bounded by the profile's 128 memories, 128 tables and 10,000 globals;
individual resource reclamation is still work, not a weak-cache claim.

Module.exports/imports return fresh metadata. Module.customSections matches
UTF-16 names against the original validated custom sections and returns fresh,
independent ArrayBuffers in a new array. Original bytes are shared immutably in
Rust until a result is requested; only matching payloads cross into GC storage.
There are at most 4,096 custom sections. Tests encode the binaries with small
original LEB/section helpers; no external assembler or fetched source is needed.

### Background compilation and promises

`compile(bytes)` and both `instantiate` overloads now return intrinsic promises.
BufferSource validation and snapshotting happen before returning. Compiling
bytes runs on a lazily created two-worker pool with 8 MiB worker stacks, using
the same Engine and the bounded quick compiler. Workers own bytes, Engine and
Rust completion bookkeeping; they never hold untraced JavaScript values or
enter the runtime Store. At most 16 tickets per Store and 32 process-wide are
admitted, including completed results not yet consumed; excess work rejects
with CompileError. Admission follows BufferSource validation so malformed
arguments retain TypeError precedence. Compiler panic/error text is bounded.

A 1 ms timer through the existing low-level timeout service polls completion
without blocking or spinning the microtask queue. Browser timeout hooks are
honored. The timer's ordinary GC-traced closure owns the promise, ticket and
imports while pending; settlement clears all captures. Failed scheduling drops
the receiver and releases admission accounting. Idle programs create no worker
threads, tickets, timers or completion-service roots. Pending snapshots are
bounded by 32 * 8 MiB process-wide; completed native text is additionally bounded
per ticket, but compiler IR/metadata and aggregate RSS need embedder policy.

Instantiation and import lookup run back on the owning Store thread. For the
Module overload, import reads and the start function execute synchronously,
matching the pinned Node oracle, with an intrinsic fulfilled/rejected promise
returned; promise reactions remain jobs. The bytes overload compiles first on
a worker and then instantiates. A large synchronous Module constructor still
blocks for compilation (previous quiet quick-compiler result about 270 ms/MiB);
the asynchronous bytes APIs no longer block the event loop for that interval.
Snapshots, conversion and owner-thread instantiation still have ordinary
synchronous costs. Compile options/string builtins are not implemented.

Regressions check a timer turn during a generated approximately 1 MiB compile,
source mutation after return, GC while compilation is pending, rejected and
successful requests interleaved without GC, concurrent requests, start-function
exception identity/stack, and replacement of public Promise/setTimeout.

### Remaining compatibility work

The next work is Tag/Exception/JSTag and real Wasm exception payloads crossing
both directions (about 3–5 days), then streaming compilation/instantiation over
Response/Streams with MIME checking (1–2 days). The existing private trap tag is
an internal trap adapter, not the public exception API. Shared-memory and
resizable-buffer integration needs a backing-lifetime design (2–4 days);
memory64 needs a feature/security review; opaque externref cells and author GC
remain a 1–2 week collector integration, as explained above.
Primitive immutable global imports, multivalue results and broad numeric typed
entries need another 2–3 days; per-realm ownership needs 1–2 days, individual Wasmtime instance reclamation
about 1–2 weeks, and compile cancellation/hard compiler time/RSS isolation
3–5 days. Estimates include testing,
not a promise of complete WPT parity. Tentative type/minimum APIs, typed function
objects, JSPI and string builtins are separate proposals in this WPT snapshot.

No new fundamental architectural impossibility was found. There are deliberate
unsupported features and implementation debts: author GC must remain disabled
until externrefs hide JS implementation structs behind collector-traced opaque
cells and private non-collecting-call contracts are protected against untrusted
modules; an unusually deep author-to-JS stack still needs reliable stack-headroom
handling; custom-host and precompiled-without-compiler deployments need the
native facade bundled or must disable/deny the group. Browser remains off by
default because this is incomplete, rather than to preserve its old adapter.
The engine service is the proposed replacement for that adapter when complete.

### Conformance after each group

The fetched `wasm/jsapi` snapshot is `daaca7cbc962aa68b2d23528ffc353ea19de7833`.
The original browser-free shim and runner are reproducible with
`python3 benchmarks/web-assembly/wpt.py --checkout target/web-assembly-wpt`.
Each cell is passed / failed / pending. Registration grows when a previously
missing API lets a file reach additional tests; totals therefore have different
denominators. Unsupported harnesses and setup failures are counted separately.

| Directory | Initial | Memory | Table | Global | Reflection | Async final |
|---|---:|---:|---:|---:|---:|---:|
| . | 62/15/0 | 63/14/0 | 67/10/0 | 68/9/0 | 71/6/0 | 77/0/0 |
| constructor | 66/69/28 | 66/69/28 | 66/69/28 | 66/281/0 | 66/281/0 | 327/20/0 |
| esm-integration | 0/0/0 | 0/0/0 | 0/0/0 | 0/0/0 | 0/0/0 | 0/0/0 |
| exception | 2/20/0 | 2/20/0 | 2/20/0 | 2/20/0 | 2/20/0 | 2/20/0 |
| function | 0/16/0 | 0/16/0 | 0/16/0 | 0/16/0 | 0/16/0 | 0/16/0 |
| functions | 0/0/0 | 0/0/0 | 0/0/0 | 0/0/0 | 0/0/0 | 0/0/0 |
| gc | 0/0/0 | 0/0/0 | 0/0/0 | 0/0/0 | 0/0/0 | 0/0/0 |
| global | 18/127/0 | 18/127/0 | 18/127/0 | 132/13/0 | 132/13/0 | 132/13/0 |
| instance | 53/11/0 | 53/11/0 | 53/11/0 | 133/9/0 | 133/9/0 | 133/9/0 |
| js-string | 4/37/0 | 4/37/0 | 4/37/0 | 4/37/0 | 4/37/0 | 4/37/0 |
| jspi | 1/20/0 | 1/20/0 | 1/20/0 | 1/20/0 | 1/20/0 | 1/20/0 |
| memory | 23/49/0 | 49/23/0 | 49/23/0 | 49/23/0 | 49/23/0 | 49/23/0 |
| module | 35/14/0 | 35/14/0 | 37/12/0 | 37/12/0 | 46/3/0 | 46/3/0 |
| table | 28/67/0 | 28/67/0 | 86/9/0 | 86/9/0 | 86/9/0 | 86/9/0 |
| tag | 4/7/0 | 4/7/0 | 4/7/0 | 4/7/0 | 4/7/0 | 4/7/0 |
| **Total** | 296/452/28 | 323/425/28 | 387/361/28 | 582/456/0 | 594/444/0 | 861/177/0 |

The final run has **861 passed, 177 failed, zero pending**, four setup failures
(three author-GC inputs and one string-builtin input), zero timeouts, and twenty
unsupported harness inputs (fifteen served ESM, four HTML/realm, one IDL).
These are assertion counts, not claims of support for every directory. Some
Tag tests pass by correctly receiving TypeError while the API is absent.
The shared shim also lacks `assert_implements` used by eleven typed-function
proposal cases; those are assertion failures in this conservative accounting.
No upstream source, test or generated suite script is committed.

Basic non-tentative Memory construction/buffer/unshared growth tests pass;
remaining memory failures cover shared/resizable and tentative descriptor/type
APIs. Global's thirteen failures are tentative type reflection. Table's nine
are tentative type/minimum APIs. Module's three failures are AbstractModuleSource
proposal/intrinsic behavior. Standard integration still has genuine gaps:
immutable primitive global imports and multivalue conversions. Conservative
per-Store reservations also reject additional instances when declared maximums
are exhausted: imported resources may be charged again, and successful explicit
growth may be charged on top of a reserved maximum. This policy bounds retention
but can reject small applications early; it needs actual-allocation accounting
through the Store limiter before declaring this a complete implementation.

The asynchronous group was rerun after fixing admission precedence and the
Module overload's synchronous import/start timing. A failed intermediate run
at eight pending tickets is retained under target/ but is not the final count.
The sixteen-ticket bound covers the current suite's simultaneous valid requests
without masking malformed BufferSource TypeErrors. No failures were excluded
from the final assertion total merely because the feature is unfinished.

### Final measurements against current main

Both CLIs were built in this worktree using the requested release agent-cargo
command, with `test262-cache` and release assertions disabled. The baseline is
main `3f7dae8b`; the candidate's engine source is `8adf15d9`. Main was built while
detached and the branch restored before any candidate build/test. No baseline
is a feature-disabled candidate. Binary hashes, count series, load ranges and
per-directory conformance histories are in
[the follow-up records](web-assembly-main-followup.json); raw logs stay under
target/web-assembly-third/. No Test262 suite ran.

The final 101 alternating pairs on CPU 3, warm caches, default tier threshold
1,000, count all process threads. Empty medians are **21,958,228 main /
21,903,742 candidate**, paired **−0.2477%**, bootstrap 95% **[−0.2540%, −0.2406%]**.
Page medians are **123,054,231 / 123,004,873**, paired **−0.04073%**,
95% **[−0.04186%, −0.03830%]**. The upper interval establishes the +0.1% page
budget. These are instruction comparisons on a shared host (one-minute load
14.37–17.03 during the final pairs), not timing claims. The fixed loader improvement more than offsets the absent group's cost;
this is not a claim that the added shell itself executes zero instructions.

Whole-program, non-unit outputs:

| Program | Main bytes | Candidate bytes | Difference |
|---|---:|---:|---:|
| Empty | 1,605,589 | 1,605,899 | +310 / +0.0193% |
| Page | 17,966,379 | 17,979,404 | +13,025 / +0.0725% |

The unused whole program omits class kernels, service imports, per-group types
and globals. Its residual is shared lazy-property reflection support. The page
really references WebAssembly. Its capability probes materialize the namespace
shell, without compiling author modules or starting background workers.

Qualified call timings below use CPU 3, seven alternating repetitions, two
million calls and an equal-warmup zero-iteration subtraction for instructions.
Times use the in-program loop clock. Final runs' recorded one-minute loads are
4.61–4.97; other agents were active elsewhere. The admission threshold is 5.
Some earlier marked-entry runs ended at 5.56; their exact load ranges are kept
rather than relabeling them as wholly idle runs. The repeated floor probes used
loads 3.2–3.8 and twenty million iterations. Node is the pinned 24.16.0 oracle.
All instruction counts include the loop and lookup, not just the Wasm callee.

| Export checkpoint / execution | Ferro instructions / ns | Node instructions / ns |
|---|---:|---:|
| Original second invocation, threshold 2, one warmup | 1,489.6 / 64.32 | 57.7 / 3.41 |
| Original native protocol, one warmup | 517.0 / 21.57 | 63.0 / 3.67 |
| Original native protocol, matched 100 warmups | **517.0 / 21.63** | **49.8 / 2.32** |
| Marked scalar native entry, native, 100 warmups | 434.0 / 17.77 | 49.0 / 2.47 |
| Opaque scope slot, native, 100 warmups | 417.0 / 16.71 | 54.1 / 2.38 |
| Final unboxed entry, native, 100 warmups | **383.0 / 15.13** | **52.6 / 2.37** |
| Final second invocation, threshold 2, one warmup | **1,393.6 / 63.74** | **57.1 / 3.59** |
| Final steady threshold 2, 100 warmups | **363.0 / 15.15** | **51.2 / 2.38** |

The matched-warmup baseline repeats at load 4.985–4.986. Native instructions
fall about 26% and time about 30%; the cold-tier counter falls about 6.4%.
They are separate improvements: changing warmup policy is not a boundary speedup.
An early frontend-wide native guard measured 479 instructions but added about
12 to unrelated import calls; it was rejected. Forwarding an argument vector
prevented scalar eligibility (581 instructions); the private twin/pair fallback
fixed that. Those discarded experiments have counters, not qualified wall times.

The final import loop is **276.0 / 11.80 ns** native (Node **99.7 / 4.27 ns**),
**277.2 / 11.82 ns** steady tiered (Node **99.9 / 4.26 ns**), and **289.2 /
12.78 ns** on the historical second-invocation driver (Node **113.0 / 5.79 ns**).
No new general import dispatch was introduced. Small count differences between
builds include ordinary loop/code-layout changes; the same-signature floor is
still 20 direct, 48 with the trap pad, 78 through an empty typed host, 251 typed
host entry and 319 nested host/typed-Wasm. Quiet medians are respectively
**1.47, 3.44, 4.05, 12.65 and 15.43 ns**.

The last numeric-primitive correction helps values outside the small-integer
path. With fractional inputs the same native driver falls **970 / 45.01 ns →
622 / 25.77 ns** (Node after: **57.9 / 2.41 ns**). With a large i32 input it falls
**950 / 43.92 ns → 596 / 24.45 ns** (Node after: **48.3 / 2.55 ns**). These five-run
comparisons use identical warmup policy, loads 4.26–4.84, and retain full numeric
conversion/exception semantics. They still allocate input Number records when
the caller needs that representation; they avoid the extra argument array and
coercion-twin protocol entry.

An additional exposed-memory probe keeps `e.memory.buffer` alive. Even a module
that never grows then costs **981 / 52.17 ns** for exports (Node **45.6 / 2.39 ns**)
and **875 / 48.44 ns** for imports (Node **101.0 / 4.32 ns**). The current boundary
synchronizes memory generations whenever views exist; this adds about 600
instructions per call. The next performance change should instrument author
`memory.grow` with a private shared dirty flag and synchronize only when needed,
including before JS callbacks and on exceptional exits. That requires hidden
import/global-index rewriting, original reflection preservation and re-entrancy
checks (about 1–2 days). The no-host-crossing claim applies to the measured path
without exposed memory views; it does not hide this remaining service call.

The final realistic-shape code-size repeats are identical to the earlier table:
quick text is **0.788 MiB/MiB** for many dynamic integer functions and **1.336**
for a few large memory functions; full is **0.788 / 0.652**. Quick/full serialized
images are **1.482/1.482** and **1.866/0.885 MiB/MiB** respectively. The 11.7x
constant-chain result is not representative, but lost optimization can enlarge
real code. The enforced accepted-text limit remains min(64 MiB, 64 KiB + 16 ×
original bytes), with 16 MiB per function, rejecting with CompileError. Loaded
compile times in these final size repeats are not quiet claims.

For a 1,036,315-byte synthetic module, five fresh-process async runs on CPU 3
at loads 4.2–5.3 give median API return **5.457 ms**, timer **5.469 ms** and promise
completion **274.927 ms**. Namespace lookup and first timer initialization are
outside the API interval; first worker creation remains inside. Node's default
async pipeline gives **0.409 / 2.617 / 2.719 ms**. This measures default asynchronous
completion, not equal optimizing machine-code generation or the earlier eager
synchronous comparison. All runs began below load 5; one ended at 5.30. A timer
runs while Ferro is still compiling, demonstrating that the ~270 ms compiler
interval no longer occupies the JS event loop. Snapshot, admission and scheduling
still take synchronous time; this is not a zero-latency API.

The final cold native State is 272 bytes and its shared Runtime record 808,
function record 88, memory record 96 and Compiled metadata 168, before collection
capacity, module bytes/images and Wasmtime metadata. None exists for a program
that never uses the service. Two worker stacks reserve 16 MiB of virtual space;
that is not 16 MiB of measured RSS. Pending snapshots and completed native images
have separate bounds as above. Compiler contexts may retain their high-water
capacity, and the code ceiling is not a compiler RSS/time isolation guarantee.

The final allocation/lifetime review found no per-call argument array or Rust
root/type-registration work on the small-integer fast path. Its function/twin,
immutable signature metadata and opaque slot are created once per lazily wrapped
export. Other numeric primitives now avoid the twin's extra argument array;
actual JS numeric representation boxing remains where required. Custom-section
payloads stay in immutable host bytes until requested, and each result copies
only its matching payload into fresh GC storage. Async completion clears all
five captures and drops the receiver/permit immediately; workers retain no JS
values. Whole-buffer GC snapshots avoid an extra guest copy, while subviews and
external storage still need a guest snapshot followed by the owned Rust copy.
The destination Vec also gets zero-filled before copying. These are bounded
compile-path costs, not allocations on the measured hot call path. Wrapper
identity caches and Wasmtime instances remain Store-lived, with the explicit
resource caps and early-rejection debt described above. Compiler high-water
capacity, individual instance reclamation and dirty memory-view tracking remain
concrete work; no lower-RSS claim is inferred from fewer per-call allocations.

A final original byte-array probe also confirms a **logical maximum mismatch**:
a no-maximum `new Memory({initial:0})` can satisfy an import requiring maximum
4,096, and a no-maximum `new Table({initial:0,element:"anyfunc"})` can satisfy an
import requiring maximum 100,000. Ferro currently links both; pinned Node throws
LinkError for both. The hidden physical maximum rewrite therefore affects type
matching, even though reflection retains original source declarations. Preserve
logical declared limits separately and check imports against them, or replace
the physical rewrite with actual-allocation Store-limiter accounting before
calling these constructors fully conformant. Combine that with removing the
conservative duplicate reservations (about 2–3 days). The exploratory source and
both outputs are in target/web-assembly-third/logical-max*. This known failure is
reported rather than encoded as a passing regression for the wrong behavior.

### Final validation on main

The first full JavaScript attempt passed 1,634 cases and failed both variants
of the new fast-call fixture because it referenced eval unconditionally. Whole
programs intentionally omit eval. The fixture now uses a normal coercion hook
there, while linked CLI and Node retain the indirect-eval probe; expected stdout
is unchanged. Its focused whole-program repeat passes both variants, and the
**complete** JavaScript suite was repeated successfully. The implementation did
not need an eval/runtime workaround. The final Rust-source cleanup only removes
whitespace from a blank line left by the rebase.

| Check | Result | Foreground log under target/web-assembly-third/ |
|---|---|---|
| Fifteen fixtures, native / threshold 2 / infinity | 45/45 stdout comparisons pass | fixed-final-modes.log |
| Pinned Node oracle | 15/15 stdout comparisons; updated fast fixture repeated | main-final-node.log, fixed-final-fast-node.log |
| agent-cargo test --test js_regressions, default + unoptimized | **1,636 passed, zero failed** | fixed-final-js_regressions.log |
| agent-cargo test --lib | **561 passed, zero failed, 28 ignored** | boxed-final-lib.log |
| agent-cargo test --test cli | **25 passed, zero failed** | boxed-final-cli.log |
| agents.py check --path . | exit 0; repeated after final commits | final-branch-check.log |
| WPT wasm/jsapi | 861 passed / 177 failed / zero pending; harness limitations above | wpt-boxed-final/ |

Builds and test commands use agent-cargo only. Tests run in foreground scopes
with MemoryMax=24G, MemorySwapMax=0, explicit 300–5,400-second timeouts and logs;
agent wrappers retain their stricter inner limits and shared slots. The full
JavaScript repeat finished after the fixed fixture and covered all 818 scripts.
No Test262, new Rust integration test binary, protected runner/ledger change,
push or browser-checkout write occurred. A fresh fetch and ordinary rebase onto
origin/main are performed before handoff; the baseline remains current main
3f7dae8b unless the final synchronization says otherwise.


## Landing pass (November 2026; historical integration record)

Rebased the WebAssembly commits onto the single-registry integration commit
`e022067c`, after fetching main (`3f7dae8b` at the start of this pass). The
registry now owns the `WebAssembly` name, native facade roots, Fetch/Streams
prerequisites, and the two lazy host-service requirements. The separate backend
feature selector is removed. Before the remaining surface changes, an unnamed
whole program (`print(1)`) was exactly **1,040,024 bytes** in both the fresh
release reference and candidate. Final release measurements appear below.

Logical memory/table types now retain their original optional maximum. Policy
limits no longer rewrite a module's declared type or a constructor's maximum.
Wasmtime's normal linker therefore implements matching in both directions.
Actual allocations and successful growth carry a per-resource charge owned by
the VM resource: aliases are charged once, failed allocations/growth refund
reservations, and many small instances share the same Store totals. The
embedder's existing ResourceLimiter is consulted independently, before the
additional author quota. The quota's synchronous allocation scope ends before
running an author's start function. Default limits are 512 MiB aggregate linear
memory, 256 MiB per memory, 128 memories, 100,000 aggregate table elements,
100,000 per table, 128 tables, 256 instances, and 10,000 functions/globals/tags.
Failed linking does not consume an instance slot; actual retained host import
trampolines do consume function slots even if a later import fails.

The initial quota conformance run was **867 passed / 171 failed / 0 pending**.
It found ordinary bugs in primitive immutable-global imports, multi-value
results, re-exported function identity, and Table.set defaults/error ordering.
Those are fixed in this pass; the final conformance receipt follows below.

Exception identity uses a private **traced GC edge** in each VM exception,
initialized to null by both compiler and host allocation paths. It points to the
canonical JS wrapper. The wrapper contains a small GC struct holding the
exnref, rather than a host-owned permanent root. Thus an exception saved in a
Wasm global keeps its original JS identity across a moving collection, and
wrapper/payload cycles remain collectible. The metadata is not a Wasm payload
field and author code cannot access it. Trusted direct adapters catch escaped
language exceptions; the private trap landing tag remains separate. Epoch and
fuel termination are excluded from trap translation.

Exposed memory views now use a dirty flag, set only after a successful VM grow
(including grow(0)). No-growth direct calls check one flag in Wasm. The flag's
VM global definition is stable for the Store lifetime and private to the facade;
only same-Store, non-shared author resources are bound to it. A dirty boundary
synchronizes exposed generations and detaches changed buffers before JS can
observe them. Failed synchronization leaves the dirty bit set.

Streaming methods use a private, lazily installed guest-to-guest Fetch bridge,
not another eager host import/export. They read branded Response state, require
an OK status and the exact normalized header value `application/wasm`, consume
through the existing Streams bridge, enforce the 8 MiB input limit before
copying each chunk, cancel on failure, and compile on the existing two-worker
background path. Server mode adds no browser-origin/CORS secrecy restriction;
the Fetch browser-policy switch retains the response-type restriction. Public
Response methods/accessors are not consulted. Fetch-only source is unchanged.

Script and Browser default to enabled; Test262 remains disabled. Browser's
engine-owned implementation provides same-Store linking, GC ownership and
resource accounting that a separate browser adapter would have to duplicate.
Embedders using their own host contract must supply the lazy engine loader and
bootstrap contract described in docs/host-contract.md, or explicitly disable
`web_assembly`. Built-in Response streaming additionally requires the built-in
Fetch family; a foreign embedder Response is not a branded built-in Response.


The exception-cycle retention check constructs 1,000 and 10,000 exceptions
with cyclic wrapper/exn ownership, then collects and drains: **407,000 bytes
live in both cases**. Native serialization now rejects earlier layout ABIs
(version byte 4/5), rather than loading code that omits the identity edge.
Vendored patch files/provenance were regenerated against the verified cached
50.0.0 archives; all three replay with zero fuzz. This also repairs stale
pre-existing patch hunks; no upstream source or test was added to the tree.

The final safety checks also cover fuel and epoch termination inside both an
author `catch_all` and a JavaScript try/catch. Both remain host termination.
The Browser default is exercised through the page embedding API with Fetch
disabled: numeric/tag/exception operations work independently of Fetch.
Readonly lazy data descriptors retain the `JSTag` attributes before facade
materialization; streaming methods remain enumerable. Import getters are all
read before type matching, including when an earlier function value is invalid,
matching Node. Immutable import-type metadata is cached only for modules with
at most 128 imports; larger lists are transient.

Same-Store `structuredClone(Module)` shares the immutable compiled module and
creates a new wrapper using the captured intrinsic Module prototype. Graph
identity is preserved; custom own properties/subclass prototypes are dropped.
Other Wasm resource wrappers remain non-serializable. The private guest bridge
registers one traced brand root when classes materialize; no host call is added
to cloning. The clone dispatcher extension is reapplied idempotently after
Fetch's later configuration pass, which otherwise overwrites that dispatcher.
Cross-Store/worker Module serialization is not provided by this service.

### What is implemented, what is not, and limits

| Area | Implemented | Limits / not implemented |
| --- | --- | --- |
| Namespace and defaults | Lazy `WebAssembly`; Script and Browser enabled, Test262 disabled; one whole-program registry selects roots and host requirements | Whole-program `names` policy requires the global name; use the registry's conservative/all policy for reflective access |
| Module | Synchronous constructor, validate, exports/imports/customSections, same-Store structuredClone with new intrinsic wrapper | 8 MiB input, 10,000 functions/globals/tags, 4,096 custom sections; cross-Store/worker serialization and source-phase/AbstractModuleSource integration absent |
| Instance and functions | Import type matching, numeric/BigInt conversion, multi-value iterables, stable function identity, scalar fast entries, callbacks and re-entry, traps as RuntimeError | Fast scalar specialization currently `(i32,i32)->i32`; other signatures use the general path; 64 nested host-service crossings in addition to the JS depth budget; no WebAssembly.Function proposal or JSPI |
| References and collection | externref JS identity and moving-GC roots; funcref tables/globals/exports; canonical traced exception wrappers | Author GC/typed-reference modules, stringref/string builtins, memory64 and shared author memory are deliberately rejected by the current profile |
| Memory | Constructor, buffer aliasing, grow including grow(0) detachment, unmodified logical maxima, embedder limiter plus actual allocation quota | Fixed-length ArrayBuffer only; no shared/resizable views, toFixedLengthBuffer/toResizableBuffer or Memory.type/minimum proposal |
| Table and Global | Constructors, get/set/grow/length, mutable/immutable globals, i64 BigInt, funcref/externref; v128 boundary rejects with TypeError | No Table.type/Global.type/minimum proposal; `anyfunc` is the supported JS spelling |
| Exceptions | Tag/Exception/JSTag, is/getArg, optional traceStack, imported/exported tag identity, exceptions in both directions and across collection | Modern try_table EH supported; vendored compiler rejects the legacy try/catch/rethrow/delegate binary encoding; Tag.type proposal absent |
| Termination | Ordinary author traps become RuntimeError outside author handlers; JS values retain identity/stack; epoch and fuel remain host termination | Host must configure fuel/epoch to bound execution; no new wall-clock watchdog |
| Async and streaming | compile, instantiate (both overloads), compileStreaming/instantiateStreaming on Response/promised Response; existing Streams bridge, MIME/status checks, server/browser Fetch policy | Branded built-in Response required; exact normalized `application/wasm`; two compile workers, 16 pending requests per Store / 32 process-wide; synchronous Module constructor blocks its caller |
| Resource accounting | Actual VM allocation/growth charged once per resource; failed growth refunds; failed initialization retains and charges its real instance; embedder ResourceLimiter remains authoritative | Per Store: 512 MiB linear memory, 256 MiB/memory, 128 memories, 100,000 table elements, 128 tables, 256 author instances, 10,000 functions/globals/tags; trusted accessor/adapter instances are additionally bounded by their resource/function counts. Canonical wrappers and VM instances/trampolines are Store-lived rather than weakly reclaimed |
| Compilation and caching | Separate quick author compiler, background jobs, no disk cache of author modules; input, per-function and total emitted-text ceilings | 16 MiB/function; total text <= min(64 MiB, 64 KiB + 16 × original input bytes), violation is CompileError; ceilings do not impose a hard compiler RSS/time sandbox |
| Embedding | Rust host layer supplies lazy engine-owned service automatically; same Engine/Store, host-owned quotas/budgets | A custom host must implement the documented loader/bootstrap contract or disable the option. Cold compiler-disabled deployments need precompiled facade/accessor/adapter modules; distribution bundling is unfinished. The precompiled-whole check establishes CompileError for author compilation, not the entire resource API |

The memory quota counts accessible linear bytes, not total process RSS or
Wasmtime's reserved virtual address ranges/guard pages. GC heaps, compiled
images, trusted adapters, metadata and compiler temporaries are additional
allocations; this is not a process-memory sandbox.

No stable API requirement above is known to be architecturally impossible.
The unsupported proposals and profile restrictions need additional implementation
and validation. Hard compile-time/RSS isolation would require an isolated compiler
worker/process rather than relying on the current input and emitted-text bounds.

### Remaining conformance groups

The fetched `wasm/jsapi` checkout remains under `target/` (revision
`daaca7cbc962aa68b2d23528ffc353ea19de7833`); `benchmarks/web-assembly/wpt.py` supplies the original
browser-free shim. Assertion counts below are distinct from setup failures and
unavailable HTML/served-module harnesses. A test passing in this harness does
not establish browser realm/worker/ESM integration.

| Remaining group | Classification and reason |
| --- | --- |
| exception/basic (two assertions) | Deliberate compiler-version limit: these binaries use legacy EH operators, not modern try_table. The original modern-encoding regression covers imported/exported tags, JSTag, rethrow identity, traps and termination in all three execution modes. |
| function | Unimplemented WebAssembly.Function proposal (constructor, type, typed table integration), rather than an ordinary exported-function failure. |
| global/type, table/type, tag/type | Unimplemented reflection/type proposal, including its newer funcref descriptor spelling. |
| memory/type, constructor-types; table/constructor-types | Unimplemented type/minimum proposal, including rejection of descriptors containing both initial and minimum. |
| shared-memory constructor/grow, fixed/resizable buffer methods | Deliberate current profile restriction and absent shared/resizable memory-view integration. Ordinary unshared grow and detachment pass. |
| module/moduleSource | Unimplemented AbstractModuleSource/source-phase proposal. |
| js-string | Unimplemented string-builtins/constants compilation options; one setup failure. |
| jspi | Unimplemented JSPI/Suspending/promising surface. |
| gc | Deliberately disabled author GC/typed-reference module profile; three setup failures. Runtime JS GC and ordinary externrefs remain supported and tested. |
| esm-integration, functions HTML, root HTML | Harness coverage unavailable: served ESM, frames and realms (20 files); not included as assertion passes or failures. |

The ordinary bugs found during this pass were fixed: primitive global import
validation, iterable multi-results, native function re-export identity,
Table.set defaults and bounds/error ordering, Exception.getArg index handling,
import getter ordering, lazy readonly descriptors, logical maxima and quota
accounting. No remaining assertion failure in this receipt is classified as an
unfixed ordinary bug; the proposal/profile gaps above remain explicit.

Final assertion receipt: **914 passed / 124 failed / 0 pending**, versus
861 / 177 before this turn. Four files have setup/profile failures and 20
need unsupported browser harness resources; neither is counted as a pass.

| Directory | Passed | Failed | Setup failures | Unsupported harness files |
| --- | ---: | ---: | ---: | ---: |
| `constructor` | 347 | 0 | 0 | 0 |
| `esm-integration` | 0 | 0 | 0 | 15 |
| `exception` | 20 | 2 | 0 | 0 |
| `function` | 0 | 16 | 0 | 0 |
| `functions` | 0 | 0 | 0 | 3 |
| `gc` | 0 | 0 | 3 | 0 |
| `global` | 132 | 13 | 0 | 0 |
| `.` | 77 | 0 | 0 | 2 |
| `instance` | 142 | 0 | 0 | 0 |
| `js-string` | 4 | 37 | 1 | 0 |
| `jspi` | 1 | 20 | 0 | 0 |
| `memory` | 49 | 23 | 0 | 0 |
| `module` | 46 | 3 | 0 | 0 |
| `table` | 88 | 7 | 0 | 0 |
| `tag` | 8 | 3 | 0 | 0 |

### Validation recovery

The first complete library run exposed optional-helper assumptions in partial
runtimes: the Fetch bridge now tests for the actual Fetch kernels as well as
the option, and the scalar import entry requires the scalar frontend (or its
native-extension contract). The serialization safety test now expects ABI 4/5,
which includes the traced exception identity edge. Existing low-level compiler,
realm and legacy-artifact tests cover these paths.

The lazy-intrinsics regression now names `WebAssembly` with a string literal,
without touching it before poisoning public intrinsics. Its old concatenated
name relied on the previous conservative standalone policy; `names` deliberately
omits that hidden capability. Pinned Node output is unchanged.

A test-management script incorrectly signalled the launcher's systemd scope,
terminating this session and the other agents. It was removed. Interrupted
runs are not counted as completed checks; resumed checks run one at a time in
the foreground with timeouts and the wrapper's unchanged 4 GiB build cap.


### Final release measurements against e022067c

Candidate source is `92bef057`; the reference is a fresh release CLI built at
`e022067c` in this worktree. Both use `test262-cache`, release assertions off.
The host is an AMD Ryzen 9 7950X (32 logical CPUs), x86_64 Linux 7.3.0.
Call probes use CPU 3, nine alternating engine/Node repetitions, five million
calls, 100 warmup entries of 10,000 calls, threshold 2, and an equal-warmup
zero-iteration instruction subtraction. Times include the measured loop.
Pinned Node is 24.16.0. The one-minute load during the plain probes was
0.83–1.00 and during exposed-view probes 1.16–1.59; no own check/build overlapped.

| Steady call | Ferro instructions/call | Ferro ns/call | Node instructions/call | Node ns/call |
| --- | ---: | ---: | ---: | ---: |
| Export, no exposed view | 357.0024 | 14.1154 | 51.8228 | 2.4815 |
| Export, exposed view, no growth | 357.0037 | 14.1416 | 51.4472 | 2.5381 |
| Import, no exposed view | 289.0680 | 13.0510 | 99.5204 | 4.1579 |
| Import, exposed view, no growth | 289.1343 | 12.7730 | 101.4795 | 4.1632 |

The exposed-view export fell from the previous 981 instructions / 52 ns to
357 / 14.14 ns. Normal calls perform a dirty-bit check; only successful growth
sets it. There is no per-call view reconstruction, host scan, allocation or
root registration on this path. The previously isolated direct-call floor
remains historical evidence (20 instructions); it was not rerun in this pass.

Presence uses 101 alternating pairs per case, warm caches, CPU 3 and the default
threshold 1,000. One-minute load was 1.66–2.18.

| Tiered process | Main median instructions | Candidate median instructions | Paired median change | Bootstrap 95% interval |
| --- | ---: | ---: | ---: | ---: |
| Empty | 21,960,713 | 22,016,688 | +0.25336% | [+0.25051%, +0.25619%] |
| Warm page | 122,902,902 | 122,873,057 | −0.02277% | [−0.02348%, −0.02184%] |

The page satisfies the +0.1% budget. **The earlier empty-script “nothing
measurable” goal is not met:** about 56,000 startup instructions remain against
this base. The shared portable runtime has four extra functions, one type and
two globals (4,448 extra bytes), while its host-import/export counts are
unchanged. This structural census does not fully attribute every residual
instruction. Further lazy-global/bridge work is needed to remove that fixed
cost; the negative page result is not used to hide it.

| Whole-program source | Main bytes | Candidate bytes | Result |
| --- | ---: | ---: | --- |
| `print(1)` (no WebAssembly name) | 1,040,024 | 1,040,024 | Byte-identical, SHA-256 `739d9fe90d1a516fe9146d919e4a56f88a1ae870d5cd4d6b48fdb56c023ef3a0` |
| `print(typeof Response)` | 1,669,326 | 1,669,326 | Byte-identical |
| `print(typeof WebAssembly)` | 1,040,082 | 1,688,428 | Namespace implemented; streaming selects Fetch/Streams dependencies |

The named WebAssembly program is 19,102 bytes larger than the Fetch-only
candidate. The old base's placeholder supplied no implementation for that name.
All raw counters, binary hashes and the complete gate comparison are recorded in
[web-assembly-landing.json](web-assembly-landing.json); logs and generated inputs
remain under `target/web-assembly-final/`.


### Final checks and performance gate

All resumed correctness checks ran one at a time, in the foreground, with
`MemoryMax=24G`, `MemorySwapMax=0`, per-command timeouts and logs under
`target/web-assembly-final/`. `agent-cargo.sh` retained its default **4 GiB
build cap** and 8 GiB test cap. No Test262 suite ran.

| Check | Result | Timeout / log |
| --- | --- | --- |
| Original WebAssembly fixtures, native / threshold 2 / threshold inf | 72/72 passed (24 in each mode), pinned Node goldens | 2,400 s; fixtures-resumed.log |
| wasm/jsapi, sequential files | 914 passed / 124 failed / 0 pending; per-directory classification above | 2,400 s; wpt-resumed.log |
| js_regressions, default and unoptimized | 1,676 passed / 0 failed | 3,000 s; js-regressions-resumed.log |
| Library | 572 passed / 28 ignored / 0 failed | 1,800 s; lib-resumed.log |
| CLI | 27 passed / 0 failed | 1,800 s; cli-resumed.log |
| Full interpreter corpus, threshold 2 | 1,676 cases; 130,611 interpreter entries, 8,886 compilations, 0 failures; 466.09 s | 3,000 s; corpus-2-resumed.log |
| Full interpreter corpus, threshold inf | 1,676 cases; 25,207,148 interpreter entries, 0 compilations, 0 failures; 87.12 s | 3,000 s; corpus-inf-resumed.log |
| Repository performance gate | All 54 metrics passed, unmodified defaults | 2,400 s; gate.log |

The gate ran on its default CPUs 2/3, reference/candidate interleaved, after all
own correctness/build work ended. It started at one-minute load 2.18; later
samples reached 7.09 as other work started, then 3.22. Thus timed scores carry
that shared-host qualification. Instruction comparisons are primary. No failed
metric was waived, and neither budgets nor the gate were modified.

Every gate comparison follows (RSS is KiB, compile time seconds, output bytes;
score is the workload's own score). The JSON receipt also retains raw metrics.

| Metric | Reference | Candidate | Change | Result |
| --- | ---: | ---: | ---: | --- |
| `string-append.scaling` | 4 | 4.00175 | +0.04374% | pass |
| `minimal.compile_seconds` | 0.243185 | 0.240494 | -1.10656% | pass |
| `minimal.compile_instructions` | 2,161,931,179 | 2,162,728,038 | +0.03686% | pass |
| `minimal.wasm_bytes` | 1,040,024 | 1,040,024 | +0.00000% | pass |
| `minimal.compile_page_faults` | 20,955 | 20,915 | -0.19089% | pass |
| `minimal.compile_peak_rss_kib` | 114,244 | 114,868 | +0.54620% | pass |
| `raytrace.instructions` | 859,576,297 | 859,635,262.5 | +0.00686% | pass |
| `raytrace.score` | 6,801 | 6,834 | +0.48522% | pass |
| `raytrace.compile_seconds` | 0.29773 | 0.30289 | +1.73311% | pass |
| `raytrace.compile_instructions` | 2,783,208,624 | 2,790,904,367 | +0.27651% | pass |
| `raytrace.wasm_bytes` | 1,586,082 | 1,586,082 | +0.00000% | pass |
| `raytrace.compile_page_faults` | 19,650 | 19,754 | +0.52926% | pass |
| `raytrace.compile_peak_rss_kib` | 108,428 | 109,616 | +1.09566% | pass |
| `raytrace.run_peak_rss_kib` | 26,716 | 27,120 | +1.51220% | pass |
| `richards.instructions` | 657,452,631.5 | 657,454,148 | +0.00023% | pass |
| `richards.score` | 3,520 | 3,467 | -1.50568% | pass |
| `richards.compile_seconds` | 0.290223 | 0.296504 | +2.16420% | pass |
| `richards.compile_instructions` | 2,657,313,995 | 2,664,177,189 | +0.25828% | pass |
| `richards.wasm_bytes` | 1,549,859 | 1,549,859 | +0.00000% | pass |
| `richards.compile_page_faults` | 18,603 | 18,541 | -0.33328% | pass |
| `richards.compile_peak_rss_kib` | 104,512 | 104,780 | +0.25643% | pass |
| `richards.run_peak_rss_kib` | 25,532 | 25,532 | +0.00000% | pass |
| `navier-stokes.instructions` | 1,603,093,882 | 1,603,152,633 | +0.00366% | pass |
| `navier-stokes.score` | 7,516 | 7,368 | -1.96913% | pass |
| `navier-stokes.compile_seconds` | 0.288756 | 0.291336 | +0.89349% | pass |
| `navier-stokes.compile_instructions` | 2,685,170,374 | 2,691,484,537 | +0.23515% | pass |
| `navier-stokes.wasm_bytes` | 1,550,533 | 1,550,533 | +0.00000% | pass |
| `navier-stokes.compile_page_faults` | 18,536 | 18,847 | +1.67782% | pass |
| `navier-stokes.compile_peak_rss_kib` | 104,188 | 104,860 | +0.64499% | pass |
| `navier-stokes.run_peak_rss_kib` | 25,532 | 25,556 | +0.09400% | pass |
| `deltablue.instructions` | 840,272,073 | 840,289,350 | +0.00206% | pass |
| `deltablue.score` | 3,438 | 3,415 | -0.66899% | pass |
| `deltablue.compile_seconds` | 0.288468 | 0.296503 | +2.78540% | pass |
| `deltablue.compile_instructions` | 2,736,838,688 | 2,744,333,030 | +0.27383% | pass |
| `deltablue.wasm_bytes` | 1,572,306 | 1,572,306 | +0.00000% | pass |
| `deltablue.compile_page_faults` | 19,440 | 19,497 | +0.29321% | pass |
| `deltablue.compile_peak_rss_kib` | 108,384 | 108,180 | -0.18822% | pass |
| `deltablue.run_peak_rss_kib` | 28,156 | 28,968 | +2.88393% | pass |
| `splay.instructions` | 643,469,155.5 | 643,466,988 | -0.00034% | pass |
| `splay.score` | 8,002 | 7,994 | -0.09998% | pass |
| `splay.compile_seconds` | 0.276164 | 0.277222 | +0.38311% | pass |
| `splay.compile_instructions` | 2,550,509,580 | 2,558,874,705 | +0.32798% | pass |
| `splay.wasm_bytes` | 1,111,770 | 1,111,770 | +0.00000% | pass |
| `splay.compile_page_faults` | 18,074 | 18,105 | +0.17152% | pass |
| `splay.compile_peak_rss_kib` | 103,204 | 104,276 | +1.03872% | pass |
| `splay.run_peak_rss_kib` | 263,876 | 264,492 | +0.23344% | pass |
| `crypto.instructions` | 772,848,990 | 772,855,576 | +0.00085% | pass |
| `crypto.score` | 4,019 | 3,983 | -0.89575% | pass |
| `crypto.compile_seconds` | 0.323905 | 0.334836 | +3.37475% | pass |
| `crypto.compile_instructions` | 3,079,208,969 | 3,085,451,319 | +0.20273% | pass |
| `crypto.wasm_bytes` | 1,671,074 | 1,671,074 | +0.00000% | pass |
| `crypto.compile_page_faults` | 21,032 | 21,098 | +0.31381% | pass |
| `crypto.compile_peak_rss_kib` | 113,528 | 114,388 | +0.75752% | pass |
| `crypto.run_peak_rss_kib` | 25,532 | 25,532 | +0.00000% | pass |

`python3 scripts/agents.py check --path .` also passed (300 s timeout;
`agents-resumed.log`). Vendored patch replay remains zero-fuzz for all three
updated crates. The call records compare candidate and Node; the generic
driver's unused historical-baseline metadata is labelled separately in the
receipt. Presence and the repository gate use the fresh `e022067c` reference.


---

Raw evidence files over 30 KiB that this note links to are not on `main`. They are on branch `agent/web-wasm` at commit `db727bd5`.

## Conformance and scalar-boundary follow-up (2026-11-15)

This is the current support record. The branch starts at the squashed
`e8060e55`, not at the stacked study branch, and was rebased onto main
`396428fd` (WebCrypto) during the round. The performance reference remains the
requested `e8060e55`; comparisons against it also include that main change.
No Test262 was run. Original benchmark generators and regressions are in the
repository; fetched WPT remains only under `target/` at revision
`daaca7cbc962aa68b2d23528ffc353ea19de7833`. Raw local receipts are in
`target/web-assembly-round2/`.

### Conformance and exact causes

Resource reflection now implements Memory/Table/Global/Tag `type`, independent
result records, current minima, logical maxima, mutable flags and key ordering.
The `minimum` descriptor alias rejects simultaneous `initial` and `minimum`;
`funcref` is accepted alongside `anyfunc`. Exception has a branded stack getter
in addition to its captured own stack. Original tests cover these changes.

The shim now loads the real WebIDL2 parser, IDL harness, IDL and binary resources
from the fetched checkout using its offline fetch router. It supplies the
missing `assert_in_array`, `assert_implements` and worker GLOBAL predicates.
One previously excluded IDL file now runs 91 assertions. It does not pretend
that browser realms or Wasm ESM/source-phase module records exist.

The current core Module prototype chain is retained: Function.prototype and
Object.prototype. The tentative source-phase Module tests require a different
AbstractModuleSource chain; implementing that chain made two current core IDL
assertions fail. They cannot both pass on the same intrinsic. The temporary
source-phase inheritance was therefore removed; the three tentative failures
are reported as proposal work, rather than leaving core IDL failures.

| Original failing file/group | Cause and disposition |
| --- | --- |
| global/type, 13 | Missing type reflection and funcref spelling; implemented, including independent records and mutable/value key order. |
| table/type and constructor-types, 7 | Missing reflection, minimum alias and simultaneous-alias rejection; implemented. |
| tag/type, 3 | Missing parameter reflection; implemented. |
| module/moduleSource, 3 | Tentative source-phase inheritance conflicts with current core IDL. Deferred with the ESM/source-phase proposal; current core Module/IDL pass. |
| exception/basic, 2 | Binaries use legacy try/catch/rethrow encoding. Modern try_table works; author profile deliberately rejects legacy EH with CompileError. |
| memory, 23 | Implemented type/minimum aliases and fixed/resizable buffer APIs. Remaining eight assertions require shared author memory. |
| Four setup failures | Three GC fixtures require the deliberately disabled author-GC profile; one js-string fixture requires proposal compilation options. No remaining setup failure is attributed to a missing shim resource. |
| Twenty previously excluded files | Real offline IDL execution recovers one. Fifteen need Wasm ESM/source-phase module records; four need actual DOM/entry/incumbent realms. These are engine integration gaps, not passing assertions. |

The resource-group run reached 948 passed / 90 failed; loading the real IDL
harness expanded this to 1,033 / 96. Fixed-buffer/type policy reached
1,036 / 93; resizable buffers reached 1,044 / 85. Restoring the core Module
prototype contract moves the incompatible tentative assertions into their own
proposal group. The final full rerun and directory counts are recorded below.

### What is supported, rejected, and bounded

| Area | Supported now | Limits / reason for rejection |
| --- | --- | --- |
| Namespace and embedding | Lazy namespace; Script and Browser on, Test262 off; single standalone name registry; Rust host supplies the service lazily | A custom host must implement the loader/bootstrap and job contract in [host-contract.md](host-contract.md), or explicitly disable the group. Reflective unnamed whole programs need the registry's conservative policy. |
| Module and Instance | Constructors; validate; imports/exports/customSections; same-Store Module clone; both instantiate overloads; numeric, BigInt and multivalue boundaries; stable function identities | 8 MiB bytes, 10,000 functions/globals/tags, 4,096 custom sections, 256 instances; compiler-private names `fs_` / `func/fs_` remain reserved until rewrites are trust-gated. No cross-Store serialization, Wasm ESM or source-phase records. |
| Table and Global | Constructors, getters/setters/grow, mutable and immutable globals, i64/BigInt, externref/funcref/anyfunc, reflection | v128 JS conversion is TypeError. Table64/memory64 are explicitly rejected. |
| Memory | Aliased external bytes, fixed buffer detachment including grow(0), logical maxima matching, type/minimum, toFixedLengthBuffer/toResizableBuffer | Unshared 32-bit memory only. Resizable view requires a declared maximum (TypeError otherwise); a declared maximum >= 2 GiB is RangeError because ArrayBuffer byte lengths are signed i32. Actual per-memory quota remains 256 MiB. |
| Resizable memory semantics | Stable RAB identity across grow; in-place length refresh; fixed/resizable mode switches allocate before detaching; nonshrinking page-aligned resize | Trusted Wasm accessor performs memory.grow, including delta zero. Limiter refusal is RangeError; termination remains a host error. One bounded table slot/accessor set is reused per exposed RAB memory, with no host callback closure. |
| Shared memory | Missing maximum is TypeError; otherwise a zero shared-allocation budget rejects construction with RangeError; shared author modules fail compilation | Existing SharedArrayBuffer backing is an allocator block inside the runtime SharedMemory, with allocator headers and stable waiter addresses. Aliasing a separate author SharedMemory as that block would break Atomics/wait/clone assumptions. Requires a second backing representation throughout those operations, not a buffer wrapper alone. |
| Exceptions | Modern EH, Tag/Exception/JSTag, is/getArg/traceStack, canonical traced identity across moving GC, JS values and Wasm exceptions in both directions | Legacy encoding is disabled with CompileError. Ordinary traps become RuntimeError outside author handlers; epoch/fuel are never translated into catchable exceptions. |
| Author proposals | Multi-memory, modern EH, tail calls, SIMD and ordinary references | Memory64 needs 64-bit offsets/BigInt/address metadata. GC/typed references remain off: raw JS AnyRef externalization plus structural type canonicalization is not an isolation boundary; an author must not cast or forge runtime structs. Private name rejection alone is insufficient. |
| Async/streaming | Background compile and instantiate; Response or promised Response streaming; MIME and server/Browser Fetch policy; Streams body bridge | Two workers, 16 pending requests/Store and 32/process; sync Module blocks. No hard compiler cancellation/time/RSS sandbox. |
| Quotas and retention | Original logical maxima; independent embedder limiter; actual successful resource allocations charged once, aliases not double-charged, failed grow refunded | 512 MiB aggregate linear bytes, 128 memories, 100,000 aggregate/per-table elements, 128 tables. VM instances/trampolines and canonical wrappers remain Store-lived. Reservation/guard space, compiler/code/GC memory are additional to linear-byte quotas. |
| Code size/cache | Input/function/count bounds and measured text bounds; author disk cache off | Per-function native text <=16 MiB; total <=min(64 MiB, 64 KiB + 16 × original bytes); violation is CompileError. Limits bound published text, not every compiler intermediate allocation. |
| Deployment | Existing Rust Engine/Store service and precompiled-runtime deployments with a runtime compiler | A compiler-disabled cold deployment still needs bundled precompiled facade/accessor/adapter modules. That distribution packaging is unfinished; the existing precompiled-whole check proves author CompileError behavior, not the entire resource API in such a deployment. |
| Not built this round | JSPI, js-string builtins, WebAssembly.Function, source-phase/ESM and genuine browser realms | These are proposal/integration work, listed with estimates below. |

Resizable behavior follows the current [JS interface draft](https://webassembly.github.io/spec/js-api/#dom-memory-toresizablebuffer).
No supported stable interface requirement is known to be impossible in this
architecture; the explicit limits above are implementation and deployment
constraints. Browser should remain enabled: an engine-owned, traced, quota-aware
service avoids each embedder maintaining a parallel adapter. Embedders with a
custom host still need the documented host service contract.

### Boundary changes and remaining costs

The 357-instruction baseline includes the JS loop and export-property read.
The final profiles use the **exact call-matrix body**, pinned CPU 3, a fixed
5,000,009-instruction period, perf maps, a 1,000 ms delay and warmed caches.
Each native profile has 17–18 thousand samples and no lost samples. Their
leaf-IP distribution is below. The parenthesized baseline column scales the
sample share by 357 only to show its approximate weight; it is **not an exact
retired-instruction ledger**. Skid and inlining make that distinction material:
the earlier, throttled short-period run gave substantially different shares.

| Leaf / annotated component | Baseline share (rough share of 357) | Final native share |
| --- | ---: | ---: |
| `fs_read_method_at` | 41.65% (~149) | Fast read is inlined in caller |
| Caller loop / arithmetic / inlined guards | 37.57% (~134) | 42.58% |
| Trap adapter | 10.20% (~36) | 17.30% |
| Core scalar frontend | 5.41% (~19) | 21.80% |
| Author add | 4.89% (~17) | 0.67% |
| Number encoding | 0.28% (~1) | 17.65% |

The accompanying objdump paths show the real work: stack-limit checks, a
144-byte baseline scalar frame and five saved registers, GC/type/realm/SMI
checks, budget decrement/restore and the checked table entry. The reused-store
ABI's frontend frame is 176 bytes; the cold exception paths still influence
register allocation. Large changes in leaf sampling shares do not prove that
Number allocations or trap work grew by those factors. Counter deltas in the
next table establish the total gain. Physical paths remain in
`profile-exact-{base,candidate}/*.asm`; the original floor probes remain
20 instructions direct / 48 with the private trap pad, excluding the JS
protocol and lookup. These floors were established in the earlier round.

A unit-local own-method fast read reuses the existing shape/slot proof and
correct generic fallback, removing about 40 instructions. Bounded native
signature markers let tier-up emit guarded unboxed i32/f64 calls, removing
another approximately 18–45 instructions. Markers encode table slots, not GC
pointers or host addresses; the live closure slot and realm are checked, so
rebinding/proxies/coercion take the full frontend. Native Core scalar entries
use existing signatures and the existing numeric-result cell, with no added
Core type/global. Native f64 arguments still materialize at the caller; its
result no longer needs a Number box. Void and externref gain typed adapters;
externref retains traced identity. Other signatures retain the general path.
The interpreter reaches scalar frontends, but still pays bytecode and
registration-independent call dispatch; it does not acquire tiered feedback at
threshold infinity. Full monomorphic unboxed native call-site specialization
and guarded void/reference call-site specialization remain opportunities, not
completed claims. The four optimized facade entries can use the existing scalar
argument slots; the unusual-arity/coercion frontend remains general.

For Wasm→JS imports, the existing scalar frontend already reaches compiled
scalar entries without an argument array. A proposed same-realm compiled-source
PLAIN|AGNOSTIC table shortcut increased the measured native/tiered cost from
289 to 334 instructions (about 12.8→13.8 ns), and interpreter cost from 1,127
to 1,172. Its guards and dispatch duplicated work the existing specialized
frontend handles cheaply, so it was removed. The final path retains the lower
baseline cost and full receiver/realm/context semantics. Small-integer Number
construction already lowers to an immediate; a helper would add a crossing,
not remove a heap allocation. Tests cover receivers, proxies/binding, result
coercion and exception identity. No-growth calls with exposed buffers still
take the existing single dirty-flag check.

Typed-array fast paths now tail-call their external-storage fallbacks, removing
a needless retained GC frame. External elements still execute bounds checks and
an accessor-table call; they are not raw accesses to the runtime's own memory.
Memory.buffer now caches its traced wrapper edge and checks detachment before
returning it. Every author→JS boundary synchronizes generations before JS can
run; fixed growth and view-mode switches detach the old record, while RAB
growth refreshes the same record. A detached cache misses into the service.
The cache adds no permanent host root and retains at most one wrapper edge per
canonical Memory object. A new regression checks growth before a JS callback,
grow(0), RAB.resize, and both fixed/resizable switches.

### Compilation investigation

The quick configuration uses Cranelift OptLevel::None with the bounded
backtracking allocator and no author inlining. Twenty repeated memory-heavy
compiles profiled at a fixed 5,000,009-instruction period put approximately
31% in register allocation, 29% in IR work, 14% in lowering, 6% in allocation/
copying, 5% in validation/parser code, 4% in emission, and <1% in identified
translation/publication symbols; the rest is miscellaneous. These are
whole-process leaf-symbol buckets, with generic translation work also counted
under parser/IR symbols, not exact phase timers. Separate coarse author timers
show validation around 10–13 ms and code generation around 130–262 ms on these
shapes. Publishing/relocation is not the dominant cost.

Cranelift previously enabled per-pass clocks/timing tokens unconditionally.
The diagnostic is now opt-in via Cargo `compiler-timing`, default off. This
removes recurring Box/token/clock work without changing generated author code.
The measured gain is small: 136.26→134.17 ms/MiB for dynamic integer-many,
241.99→241.28 for memory-few (the latter is noise-sized). Two cores give
79.93 / 135.20 ms/MiB. Node eager TurboFan gives 70.88 / 98.52; these figures
exclude module-byte decoding and initial namespace setup. Loads were about
0.2–1.3 on the otherwise quiet 32-logical-CPU host.

| Shape | Wasm bytes | Quick text bytes/MiB | Full text bytes/MiB | Quick image bytes/MiB | Full image bytes/MiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| 4,096 dynamic integer functions | 1,003,562 | 825,987 | 825,987 | 1,553,865 | 1,553,865 |
| 16 dynamic memory-heavy functions | 1,048,519 | 1,400,908 | 684,069 | 1,956,402 | 928,250 |

A final repeat on the rebuilt CLI gives 133.32 / 240.59 ms/MiB (five runs,
load about 0.8–1.0); the earlier after-values above remain alongside it to show
variation. Text and image sizes are identical. This supports a modest gain,
not a new compiler-tier result. Both generated shapes export only `run`; most
synthetic bodies are not reachable from it. Eager compilation is requested of
Node too. These are compilation-shape probes, not evidence that applications
normally execute every body. A future conservative reachability pass could
retain validation and function indices while replacing provably inaccessible
bodies; it must include start functions, all exported/address-taken functions
and their call graph. It is not implemented here and should be assessed on
fully reachable modules before claiming an application gain.

Full optimization costs 174.19 / 513.56 ms/MiB on one core. The earlier 11.7×
constant-chain expansion was not representative: these shapes show 1× and
2.05× text. The enforced ceiling remains necessary for adversarial inputs.
Original encoding loops in `code-size.py` reproduce both modules; no downloaded
module or external assembler is required.

Winch is not vendored, resolved in Cargo.lock, or built in this configuration;
selecting it reports compiler-not-built. Its declared feature exclusions include
GC, function references, relaxed SIMD, legacy EH and stack switching (and
AArch64 threads). More importantly, a second author compiler must remain
compatible with this Engine's runtime ABI/tunables, GC and epoch policy. A
per-module compiler/fallback is not available as an existing switch. Therefore
there is no valid Winch measurement in this round and Cranelift remains the
measured production choice. Wasmtime exposes no lazy per-function compilation
API here. Implementing it needs eager validation, executable indirection,
fallible first-call publication and equivalent trap/limit semantics; pretending
host stubs provide it would change costs and error behavior. Async compilation
already runs off the event loop; large synchronous Module remains a documented
blocking operation at the per-MiB costs above.

### Remaining work estimates

| Work | Estimate | Needed change |
| --- | --- | --- |
| Shared author memories | 3–5 days | Distinct SAB backing, Atomics/wait/clone integration, host-thread synchronization and growth tests. |
| Legacy EH encoding | 3–5 days | Complete validated lowering or compiler support for legacy catch/rethrow/delegate, preserving termination. |
| Memory64/table64 | 2–4 days | BigInt addresses, 64-bit accessor offsets and metadata; no signed-i32 truncation. |
| Safe author GC | 1–2 weeks | Opaque externalization with traced JS edges, opaque JS wrappers for author GC objects and a proven type/representation isolation boundary. |
| js-string builtins/options | 3–5 days | Compilation-option validation and engine intrinsics with string/GC conversion rules. |
| WebAssembly.Function | 2–4 days for numeric/externref | Typed JS wrapper/identity/type reflection and table conversion; typed GC references add the GC work above. |
| JSPI | 1–2 weeks | Continuations/stacks, rooted suspended calls, jobs and budgets; not a Promise wrapper around blocking code. |
| Wasm ESM/source-phase records | About 1 week | Module-loader records, linkage/live exports and source-phase intrinsic adoption together. |
| Genuine cross-realm integration | 5–10 days | Realm-keyed service/canonical wrappers and entry/incumbent rules, then real browser harness runs. |
| Further native call-site specialization | 2–4 days | Native provenance/feedback and unboxed caller arguments; guarded void/ref call sites. |
| Winch author compiler/fallback | 1–2 weeks | Vendor/build integration and per-module ABI-compatible compiler selection; measure before adoption. |
| Lazy per-function compilation | Separate engine project | Eager validation plus deferred executable publication and call/error/limit design; no reliable estimate without a prototype. |
| Compiler-disabled distribution | 1–3 days | Bundle the generated facade/accessor/adapter artifacts and validate the complete resource API without a runtime compiler. |
| Remove the remaining unused-namespace tax | 2–3 days | Shared encoded global descriptors/lazy VM metadata; remove the initial getter allocation and extra eager function/global metadata without moving cost to programs with the option off. |
| Typed-array loop specialization | 4–7 days for a prototype | Guard kind/backing/detachment once, retain a correct fallback; pure external loops could import the guarded author memory in a compiled unit rather than call accessors per element. The ordinary-buffer path also needs this specialization. |
| Private-name trust gating | 1–3 days | Restrict runtime intrinsics by trusted module metadata, then accept ordinary author debug/export names without a reserved-prefix restriction. |

### Final measured results

Release CLI (`rustc --release --locked --offline --features test262-cache
--bin ferroscript` through the wrapper), no debug assertions; CPU 3. Each call
cell is **instructions / ns per call**, including the JS loop and export read.
Five final repeats and three base repeats, zero-work subtraction, one million
Ferro warmup calls (2,000 in the infinity control), 10 million Node warmups.
Ferro windows are two million calls (200,000 interpreted), Node 50 million.
Node is always its normal optimizing engine, not an interpreter control.
Call-window one-minute loads were approximately 0.8–1.6; no own build or check
overlapped. Raw rows contain each load, input, counter and binary hash.

| JS mode | Signature | e8060e55 | Final | Node 24.16 |
| --- | --- | ---: | ---: | ---: |
| Native | (i32,i32)→i32 | 357.0 / 14.02 | 327.0 / 14.03 | 49.2 / 2.40 |
| Native | f64→f64 | 5357.2 / 395.69 | 371.1 / 15.71 | 45.1 / 2.41 |
| Native | ()→void | 2578.0 / 196.14 | 239.0 / 15.52 | 36.2 / 2.43 |
| Native | externref→externref | 5335.1 / 404.45 | 455.0 / 17.64 | 14.0 / 0.37 |
| Tiered, threshold 2 | (i32,i32)→i32 | 356.5 / 14.19 | 305.0 / 12.72 | 49.9 / 2.41 |
| Tiered, threshold 2 | f64→f64 | 5357.3 / 399.85 | 261.0 / 11.14 | 45.8 / 2.42 |
| Tiered, threshold 2 | ()→void | 2585.0 / 197.32 | 241.0 / 16.11 | 36.1 / 2.44 |
| Tiered, threshold 2 | externref→externref | 5335.1 / 398.85 | 454.0 / 17.77 | 14.2 / 0.37 |
| Interpreter, infinity | (i32,i32)→i32 | 1366.1 / 60.70 | 1366.2 / 61.72 | 49.2 / 2.41 |
| Interpreter, infinity | f64→f64 | 6477.6 / 477.03 | 1720.6 / 81.88 | 45.2 / 2.41 |
| Interpreter, infinity | ()→void | 3179.0 / 217.92 | 883.0 / 44.73 | 36.1 / 2.43 |
| Interpreter, infinity | externref→externref | 6344.8 / 460.02 | 1506.1 / 69.48 | 14.3 / 0.37 |

Node can optimize the identity-only externref loop especially aggressively;
its sub-nanosecond figure is not an opaque-call floor. Native i32 improved
through the method read; tiered numeric guards reduce further dispatch. Native
f64 still materializes its argument, while tiered f64 carries it unboxed.
A next target around 200 instructions for a numeric whole-JS call appears
plausible with guarded native unboxed call sites and a smaller cold-exception
frame. Reaching Node would also need stronger lookup/loop optimization and
possibly JS-to-author-body inlining; the 20-instruction probe is not that target.

| Wasm→JS i32 import mode | Base instructions / ns | Final instructions / ns | Node instructions / ns |
| --- | ---: | ---: | ---: |
| Native | 289.0 / 12.75 | 289.0 / 12.69 | 100.2 / 4.16 |
| Tiered 2 | 289.0 / 12.78 | 289.0 / 12.66 | 100.2 / 4.17 |
| Interpreter infinity | 1127.3 / 54.36 | 1127.3 / 54.60 | 100.2 / 4.18 |

The rejected shortcut measured 334 native/tiered instructions; it is absent
from the final binary. Import windows use 20 million calls and three repeats.

| Compute-bound export loop | Quick instructions / ns per iteration | Full instructions / ns | Node default instructions / ns |
| --- | ---: | ---: | ---: |
| Integer recurrence | 6.00 / 0.737 | 6.00 / 0.738 | 16.14 / 0.801 |
| Load/store recurrence | 12.00 / 0.429 | 10.00 / 0.423 | 20.70 / 1.012 |

Three repetitions, 20 million iterations, loads around 2.0–2.3. Node uses
its default baseline/tiering policy here, unlike the eager TurboFan compile
comparison above. Quick/full integer-loop execution is equal; the optimized
memory loop saves two instructions, with a small noisy wall-time difference.

| Cached memory.buffer read / identity check | Base instructions / ns | Final instructions / ns | Node instructions / ns |
| --- | ---: | ---: | ---: |
| ordinary | 243.0 / 8.32 | 243.0 / 8.37 | 12.4 / 0.49 |
| wasm | 2417.0 / 126.95 | 1193.0 / 49.49 | 230.4 / 10.66 |

The getter cache saves 1,224 instructions. The remaining 1,193 include
generic property/getter/class protocol and private branding; only the service
work is removed on cache hits. Three repeats, loads around 1.4–1.7.

| One typed-array write + read + sum | Base instructions / ns | Final instructions / ns | Node instructions / ns |
| --- | ---: | ---: | ---: |
| Uint8Array / ordinary | 285.0 / 13.93 | 285.0 / 14.32 | 27.0 / 1.14 |
| Uint8Array / wasm | 616.0 / 27.92 | 614.0 / 28.28 | 27.6 / 1.14 |
| Float64Array / ordinary | 279.0 / 13.41 | 279.0 / 14.15 | 28.5 / 0.86 |
| Float64Array / wasm | 591.0 / 26.57 | 589.0 / 26.90 | 28.1 / 0.86 |

These are per **write/read pair**, not per isolated load. Identical loops use
8 MiB buffers, one million elements, 10 Ferro passes / 50 Node passes, and
zero-work subtraction. Five final / three reference repeats, loads about
1.7–2.3. The two-instruction saving is the tail-call cleanup; the remaining
external penalty is real. A fixed-period memory profile puts about 19% in
get-other, 17% in index dispatch, 12% in the accessor load, 11% in set-other,
10% in numeric set dispatch and 10% in the accessor store. Bounds and backing
dispatch recur for every element. No Rust callback or copied bytes occur per
element.

### Presence, standalone output, and the unmet startup target

41 alternating pinned pairs against the requested e8060e55 reference,
private warmed tiered caches, no concurrent own checks/builds, loads about
1.1–1.4. This comparison includes main's WebCrypto change; it does not isolate
the WebAssembly group.

| CLI case | Reference instructions | Candidate instructions | Paired change, bootstrap 95% interval |
| --- | ---: | ---: | ---: |
| Empty | 22,016,982 | 22,141,494 | +0.56514% [+0.55986, +0.57234] |
| Warm shared page | 122,867,185 | 123,074,823 | +0.17055% [+0.16833, +0.17162] |

The same-binary public-option probe (61 alternating pairs of precompiled empty
Script runtime/unit instances) measures **+0.01560%**
[+0.01224, +0.01967], medians 25,903,316 off and
25,908,027 on. It omits dynamic-service preparation for an empty
unit, and includes normal Store/module destruction, unlike process-final CLI
exit. The strict nothing-measurable target is **not met**.

The on/off runtime has the same 1,024 recursion groups, imports and exports.
The unused group adds three non-exported helpers, two globals and its initial
lazy global-property/getter allocation; the facade and host service remain
unregistered until use. Reusing ExternalStore eliminated the extra numeric
signature. Moving the remaining tax into a shared encoded global-descriptor
mechanism would be broader startup work; adding equally eager work to the off
case would conceal the cost rather than fix it.

| Standalone probe | Reference bytes | Candidate bytes | Change |
| --- | ---: | ---: | ---: |
| print(1), no WebAssembly name | 1,040,024 | 1,039,997 | -27 (-0.0026%) |
| WebAssembly.validate(empty module) | 1,688,770 | 1,691,763 | +2,993 (+0.1772%) |

An initial +284-byte unnamed difference was traced to RAB handling in
ArrayBuffer.resize (+295 body bytes) and byteLength (+20). The registry now
removes these memory-view cases when WebAssembly is absent. Build-time markers
are erased and never become emitted functions or types. The final unnamed
program is 27 bytes smaller, so it carries no net size tax from the group.

### Final WPT directory counts

Each cell is passed / failed assertions. Setup failures and skipped files are
separate and unchanged except for recovering the real IDL harness.

| Directory | Base | Core resources | Real harness | RAB | Final | Remaining reason |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| . | 77 / 0 | 77 / 0 | 162 / 6 | 166 / 2 | 168 / 0 | Current core IDL passes; one realm file excluded. |
| constructor | 347 / 0 | 347 / 0 | 347 / 0 | 347 / 0 | 347 / 0 | None. |
| esm-integration | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 15 Wasm ESM/source-phase files excluded. |
| exception | 20 / 2 | 20 / 2 | 20 / 2 | 20 / 2 | 20 / 2 | Legacy EH encoding. |
| function | 0 / 16 | 0 / 16 | 0 / 16 | 0 / 16 | 0 / 16 | WebAssembly.Function proposal. |
| functions | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | Three HTML/realm files excluded. |
| gc | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | Three disabled-author-GC setup failures. |
| global | 132 / 13 | 145 / 0 | 145 / 0 | 145 / 0 | 145 / 0 | None. |
| instance | 142 / 0 | 142 / 0 | 142 / 0 | 142 / 0 | 142 / 0 | None. |
| js-string | 4 / 37 | 4 / 37 | 4 / 37 | 4 / 37 | 4 / 37 | String builtins/options; one setup failure. |
| jspi | 1 / 20 | 1 / 20 | 1 / 20 | 1 / 20 | 1 / 20 | JSPI proposal. |
| memory | 49 / 23 | 57 / 15 | 57 / 15 | 64 / 8 | 64 / 8 | Shared memories. |
| module | 46 / 3 | 49 / 0 | 49 / 0 | 49 / 0 | 46 / 3 | Tentative source-phase chain; current core IDL passes. |
| table | 88 / 7 | 95 / 0 | 95 / 0 | 95 / 0 | 95 / 0 | None. |
| tag | 8 / 3 | 11 / 0 | 11 / 0 | 11 / 0 | 11 / 0 | None. |

Total **914 / 124 → 1,043 / 86**; zero pending, four feature-dependent
setup failures, nineteen unexecuted ESM/realm files (previously twenty). All
remaining assertion failures belong to the explicit feature/proposal limits
above; no current core IDL or supported unshared-resource assertion remains
failing in this receipt. This is browser-free coverage, not a browser/worker
conformance claim.

### Allocation and lifetime review

The optimized scalar slots avoid argument vectors on the four specialized
facade paths; unusual arity/coercion retains the general frontend. Primitive
Numbers can still need a GC box in a generic caller, especially native f64
arguments and interpreted values. There is no per-call signature registration
or permanent host root on the direct adapter path. Feedback reuses bounded
integer cells; it does not retain Function/Scope GC pointers.

The Memory getter cache reuses an existing record slot, adding one traced edge
and no object-layout field or host root. RAB growth mutates length without a
copy; an explicit representation switch allocates a replacement before
unrooting/detaching the old one. One accessor block and optional resize slot
are retained per memory, bounded by the store memory count. Externally backed
elements call trusted Wasm rather than copy bytes or call Rust per element.
Reflection creates fresh records, using a transient JSON/string conversion;
that cold path remains an allocation cost. Code/metadata/GC and virtual guard
reservations are additional to the linear-memory quota. Compiler input/text
bounds do not establish a whole-process RSS or wall-time sandbox.

### Final verification and repository gate

All final checks ran sequentially in the foreground, each with its own timeout
and log under `target/web-assembly-round2/`, inside a user scope capped at
24 GiB with swap disabled. The wrapper's 4 GiB test262-profile build cap was
unchanged. Final builds used one Cargo job. Correctness checks are not timing
measurements; their load reached about 20.4. No timing probe ran alongside an
own build/test. No Test262 suite was run and no protected gate/runner was changed.

| Check | Final result | Timeout / receipt |
| --- | --- | --- |
| Release CLI, requested rustc command | Passed, no debug assertions | 1,200 s; release-verified.log |
| Optimized debug-assertion CLI | Passed | 1,200 s; cli-build-verified.log |
| All WebAssembly fixtures plus own-method regression, native / threshold 2 / infinity | 96 passed, zero failed | 2,400 s outer / 180 s each; fixtures-verified.log, final-fixtures/results.json |
| Full wasm/jsapi through the offline shim | 1,043 passed / 86 feature/proposal failures / 0 pending; 4 setup, 19 excluded | 2,400 s outer / 90 s each; wpt-verified.log; summary equals the prior full rerun |
| js_regressions, default and unoptimized | 1,714 passed, zero failed | 3,000 s; js-regressions-verified.log |
| --lib | 577 passed, zero failed, 28 ignored | 1,800 s; lib-verified.log |
| --test cli | 27 passed, zero failed | 1,800 s; cli-verified.log |
| Exact interpreter corpus, threshold 2 | 1,714 cases, 131,071 interpreter entries, 9,040 compilations, zero failures; 448.70 s | 3,000 s; corpus-2-verified.log |
| Exact interpreter corpus, infinity | 1,714 cases, 26,381,019 interpreter entries, zero compilations/failures; 82.81 s | 3,000 s; corpus-inf-verified.log |
| RAB and cache-invalidation fixtures compiled/run as standalone whole modules | Both outputs match Node | 300 s per compile/run; web-assembly-{resizable-memory,memory-cache}-*-verified.log |
| Optional compiler-timing diagnostic feature | Cargo check passed | 1,200 s; compiler-timing-check.log |
| Unmodified repository gate, release candidate vs e8060e55 | All 54 metrics passed | 2,400 s; gate-verified.log/json |
| agents.py check --path . | Passed | 300 s; agents-verified.log |

The first library run found an omitted numeric-result cell in a partial
compiler configuration without scalar/numeric-return helpers. The private
store adapter now supplies that cell independently of the optional numeric GC
tag, only when needed; the existing tagged-template test reproduces the case.
Its exact targeted rerun passed, followed by all final checks above. Normal
shared runtimes already have the cell; unused namespaces gain no new global.

The initial corpus command put its filter before Cargo's `--`, which this
wrapper does not forward to the test binary. That accidentally selected all
ignored diagnostics; both actual corpora passed, while thirteen unrelated
missing-input diagnostics failed. The source-audit diagnostic stopped on its
missing inventory variable before reading any Test262 case. The final commands
put `tier0::tests::tier0_js_corpus --exact --ignored --nocapture` **after** `--`;
each selected exactly one test. Both final commands passed. No process/unit was
stopped to replace those runs; they completed normally.

The final gate used default five score repetitions, two fixed-instruction
repetitions, three compiles and CPUs 2/3, with the reference/candidate interleaved.
One-minute load was 3.81 before the gate and 1.58 afterwards. All comparisons
below are from the final rebuilt candidate; there are no waived metrics or
changed budgets. RSS is KiB, compile time seconds, output bytes. The string
scaling row compares against the theoretical 4× baseline rather than a measured
reference value, as the repository gate specifies.

Candidate SHA-256: `283a6a92ad3c891aaab26ac604a5185c327f89687a680ffdce893e4f40412829`.

| Metric | Reference | Candidate | Change | Result |
| --- | ---: | ---: | ---: | --- |
| string-append.scaling | 4 | 4.001619 | +0.04047% | pass |
| minimal.compile_seconds | 0.225327 | 0.227688 | +1.04781% | pass |
| minimal.compile_instructions | 2,162,662,108 | 2,182,188,873 | +0.90290% | pass |
| minimal.wasm_bytes | 1,040,024 | 1,039,997 | -0.00260% | pass |
| minimal.compile_page_faults | 21,162 | 21,010 | -0.71827% | pass |
| minimal.compile_peak_rss_kib | 115,372 | 114,404 | -0.83903% | pass |
| raytrace.instructions | 859,648,146.5 | 859,659,614 | +0.00133% | pass |
| raytrace.score | 6,901 | 6,914 | +0.18838% | pass |
| raytrace.compile_seconds | 0.281116 | 0.284701 | +1.27527% | pass |
| raytrace.compile_instructions | 2,790,840,133 | 2,822,316,318 | +1.12784% | pass |
| raytrace.wasm_bytes | 1,586,082 | 1,586,156 | +0.00467% | pass |
| raytrace.compile_page_faults | 19,668 | 19,657 | -0.05593% | pass |
| raytrace.compile_peak_rss_kib | 108,764 | 108,288 | -0.43764% | pass |
| raytrace.run_peak_rss_kib | 27,048 | 26,716 | -1.22745% | pass |
| richards.instructions | 657,457,714.5 | 657,455,987.5 | -0.00026% | pass |
| richards.score | 3,491 | 3,597 | +3.03638% | pass |
| richards.compile_seconds | 0.269801 | 0.271588 | +0.66234% | pass |
| richards.compile_instructions | 2,664,022,206 | 2,693,678,052 | +1.11320% | pass |
| richards.wasm_bytes | 1,549,859 | 1,549,944 | +0.00548% | pass |
| richards.compile_page_faults | 18,841 | 18,592 | -1.32159% | pass |
| richards.compile_peak_rss_kib | 105,104 | 104,656 | -0.42624% | pass |
| richards.run_peak_rss_kib | 24,560 | 24,296 | -1.07492% | pass |
| navier-stokes.instructions | 1,603,157,181.5 | 1,603,148,780.5 | -0.00052% | pass |
| navier-stokes.score | 7,420 | 7,546 | +1.69811% | pass |
| navier-stokes.compile_seconds | 0.271435 | 0.274607 | +1.16860% | pass |
| navier-stokes.compile_instructions | 2,691,858,941 | 2,721,399,172 | +1.09739% | pass |
| navier-stokes.wasm_bytes | 1,550,533 | 1,550,603 | +0.00451% | pass |
| navier-stokes.compile_page_faults | 18,795 | 18,871 | +0.40436% | pass |
| navier-stokes.compile_peak_rss_kib | 104,952 | 105,528 | +0.54882% | pass |
| navier-stokes.run_peak_rss_kib | 25,512 | 25,184 | -1.28567% | pass |
| deltablue.instructions | 840,292,180.5 | 840,459,251.5 | +0.01988% | pass |
| deltablue.score | 3,425 | 3,465 | +1.16788% | pass |
| deltablue.compile_seconds | 0.281011 | 0.28339 | +0.84659% | pass |
| deltablue.compile_instructions | 2,744,606,103 | 2,775,388,220 | +1.12155% | pass |
| deltablue.wasm_bytes | 1,572,306 | 1,572,467 | +0.01024% | pass |
| deltablue.compile_page_faults | 19,501 | 19,496 | -0.02564% | pass |
| deltablue.compile_peak_rss_kib | 108,084 | 107,388 | -0.64394% | pass |
| deltablue.run_peak_rss_kib | 28,860 | 28,688 | -0.59598% | pass |
| splay.instructions | 643,475,971 | 643,484,088.5 | +0.00126% | pass |
| splay.score | 8,108 | 8,084 | -0.29600% | pass |
| splay.compile_seconds | 0.261034 | 0.263498 | +0.94394% | pass |
| splay.compile_instructions | 2,558,736,103 | 2,588,918,470 | +1.17958% | pass |
| splay.wasm_bytes | 1,111,770 | 1,111,842 | +0.00648% | pass |
| splay.compile_page_faults | 18,175 | 18,379 | +1.12242% | pass |
| splay.compile_peak_rss_kib | 104,372 | 103,524 | -0.81248% | pass |
| splay.run_peak_rss_kib | 263,996 | 264,000 | +0.00152% | pass |
| crypto.instructions | 772,479,197 | 772,744,205 | +0.03431% | pass |
| crypto.score | 3,987 | 4,021 | +0.85277% | pass |
| crypto.compile_seconds | 0.30978 | 0.313545 | +1.21538% | pass |
| crypto.compile_instructions | 3,086,610,582 | 3,139,975,561 | +1.72892% | pass |
| crypto.wasm_bytes | 1,671,074 | 1,683,946 | +0.77028% | pass |
| crypto.compile_page_faults | 21,236 | 21,356 | +0.56508% | pass |
| crypto.compile_peak_rss_kib | 114,888 | 115,020 | +0.11489% | pass |
| crypto.run_peak_rss_kib | 26,016 | 25,624 | -1.50677% | pass |

The code checked and benchmarked includes the partial-configuration fix at
`9f62e41b` (clarified at `5ee8c979`). Subsequent commits update measurement metadata and documentation only. A final
fetch and ordinary rebase found the branch already based on origin/main
`396428fd6684fa0680e0798a25d6691b17f243ba`; no conflicts or content changes.
The performance reference remains the requested squashed `e8060e55`.


## Round 3: scalar entries and author-code reachability (2026-11-15)

This round starts directly at main `6590751d` on `agent/web-wasm-3`. The
reference is a release CLI built with the requested locked/offline rustc command,
without debug assertions. Receipts are under `target/web-assembly-round3/`.
The final measurements and support table below supersede earlier round numbers.

Numeric call sites now have guarded unboxed entries in native units as well as
promoted units. The registry's explicit-name scan is an eligibility hint only;
it does not change standalone feature selection. Feedback or the hint selects
a candidate; the running Function must carry the private signature marker and
current realm, with no source-defined flag. Its private scalar-slot immediate
is read from the live Function. Rebinding to another compatible export uses
that export's own slot; another signature, proxy, JS function, construction or
coercion uses the original frontend. The guard retains no JS or instance root.

Each signature shares one small trusted adapter Module. Its per-export instance
imports the actual author function, the private exception converter, memory-view
dirty flag and numeric return cell. A private empty tag catches the permitted
language traps and consumes them immediately. Fuel, epochs, OOM and unknown
traps remain termination. The per-export scalar slot removes one checked-table
call and the large facade landing frame. An optional adapter refusal falls back
to the original frontend; it never hides interruption. Ordinary Function and
Scope layouts are unchanged: a native Wasm function's otherwise unused
HomeObject slot holds a private i31 table index. Such entries cannot observe
HomeObject, and coercions still enter their unmarked protocol twin. The native
handle in the original Scope keeps the author function alive. Slots/adapter
instances are bounded by the cumulative 10,000-function store limit; code is
shared per signature, and no per-call roots or argument arrays are allocated.

A prototype with a typed funcref in a private GC record was rejected: Wasmtime
stores that field as an interned ID, and `get_interned_func_ref` checks and
resolves it through a libcall on every read. It raised the measured promoted
numeric path above 400 instructions. Integer table slots preserve Wasmtime's
checked indirect call and avoid that libcall. `extern.convert_any` and
`any.convert_extern` themselves emit no instructions in this Wasmtime: the GC
edge remains traced in the author local/global/table. Null/undefined sentinel
conversion is unchanged; no per-call externref handle is allocated.

Budget helpers are now structured instructions, so the existing unit-local
budget pass can inline them. ToInt32 has its ordinary magnitude guard in the
caller, with the complete modulo/nonfinite fallback. A conservative fixed point
proves bounded f64 locals originating in i32 conversions; those do not repeat
the magnitude guard. The interpreter takes a private scalar entry directly from
its already loaded Function, decodes each numeric value once, and restores the
budget on exceptional exits. Its helper reuses the existing scalar signature
and stays unexported, rather than adding a startup type/export.

Author compilation still validates every original function eagerly. A bounded
call graph then roots all exports, start, all element functions and every
`ref.func` (including those in dead bodies), and follows direct/tail calls.
Bodies outside that conservative closure become `unreachable` stubs with their
original type/index. All imports, memories, tables, globals, reflection and
original custom sections remain. Invalid dead bodies still throw CompileError
before transformation. This is not lazy compilation: every reachable function
is compiled eagerly. The synthetic size probe now has an `--export-all` control,
so improvements on its largely unreachable original shapes cannot be mistaken
for a general Cranelift throughput gain.

Initial validation: all 33 WebAssembly fixtures pass in native, threshold 2 and
infinity modes (99 runs; `fixtures-l/results.json`). The new original encodings
cover changed native targets, proxies/bound functions, every externref primitive,
traps followed by successful calls, transitive calls through imports, functions
escaping only through a global/element, start roots, and eager invalid-body
rejection. Final suite, gate and performance receipts follow when complete.


### Round 3 measured follow-ups

The next checkpoint validates all 35 original fixtures in all three modes
(105/105, `fixtures-t/results.json`). `web-assembly-error-prototypes.js`
exposed an actual constructor bug: the facade opts into custom construction,
which skips the common receiver allocation, but the three error constructors
passed that absent receiver to NativeError initialization. They now allocate
with GetPrototypeFromConstructor before message conversion/cause access. This
fix does not establish independent facade intrinsics in different realms.

Constant numeric operands now fold ToInt32 at compilation, including modulo
2^32, negative zero and nonfinite constants. A cast branch decodes the private
i31 entry slot once; realm and source-defined bits share one mask. A numeric
local stays unboxed through the fast arm, and its result stays in the numeric
return pair. The complete coercing/generic arm is unchanged. Repeated caught
traps exercise the existing landing-pad budget restoration within one caller.

Each used call site has a two-field, monomorphic native-code cache: an i32 slot
(initially -1) and a nullable typed funcref. The successful live Function guard
still checks signature, realm, source-defined flag and private HomeObject slot.
A changed slot reloads/checks the engine-private table entry before publishing
both fields. A hit calls the typed global rather than rechecking the table.
Slots are published once and never reused. The cache holds no JS Function or
Scope: its native entry is already held by the Store's table, with the existing
cumulative author-function quota. Re-entrant calls may replace the cache after
the outer call has read its callee; this cannot change that active invocation.
One cache per site bounds retention and replacement; a polymorphic site may
miss repeatedly. Neither globals nor signatures are added to an untouched Core.

Preliminary release counters, measured after each step on CPU 3, include the
loop and property lookup. Exact receipts retain every run and the load:

| Tiered steady state | i32 pair | f64 unary | void | externref identity |
| --- | ---: | ---: | ---: | ---: |
| Main 6590751d | 305 | 260 | 241 | 453 |
| Local budget/conversion guards | 257 | 234 | — | — |
| Private scalar slots / interpreter shortcut | 240 | 216 | 177 | 380 |
| Folded constant conversions / cast guard | 218 | 215 | 176 | 375 |
| Typed call-site cache | 210 | 208 | 169 | 368 |
| Node defaults | 49–50 | 44–46 | 36 | 14 |

The requested 2–3x Node instruction target is **not achieved**. The Wasm
extern/any conversion instructions emit no machine instructions here; the
remaining externref gap is the caller/guard/consumer and exception-safe call,
not a per-call host handle allocation or missing GC edge. Node 24 enables
`--turbo-inline-js-wasm-calls`: it can inline both the wrapper and an eligible
author body. Its identity result is not a standalone boundary floor. Default
Node results remain the main comparison; an explicit disabled-inlining control
is recorded separately below. No author-body inliner is added here.

Rejected experiments: a typed funcref in a GC record invoked Wasmtime's
`get_interned_func_ref` libcall per field read and regressed the call; moving the
pad's cold exception construction through a private typed helper did not reduce
retired instructions and was removed. Setting the quick compiler to Speed did
not change these call counters. The raw fixed-period profiles have large skid
on this Ryzen: one attributed 58% to the author's 12-byte addition. Those leaf
percentages must not be multiplied into a supposedly exact instruction ledger.
The profile driver now preserves the measured driver's global names/warmup and
timing code; deleting them changed the optimized caller's layout. The annotated
caller and all four trusted adapter artifacts can be saved under target/ with
`FERROSCRIPT_WASM_ADAPTER_DUMP`; author artifacts are never written by this hook.

Compilation has two separate improvements. Conservative reachability removes
code generation of bodies that cannot execute, after eagerly validating the
original bytes. The original synthetic probes export only function zero, so
most of their bodies are dead. The `--reachable-all` aggregator and
`--export-all` control prevent that gain being called general throughput.
Exporting 4,096 numeric functions also compiled identical array-to-Wasm host
entries thousands of times. The quick compiler now declares its existing
no-inlining policy explicitly, and a bounded template cache reuses entry
compilation by primitive signature. Each function still gets its own code and
single callee relocation; module/function indices and emitted text are
unchanged. GC/reference signatures, debugging and inlining do not use templates.
The cache has at most 16 signatures (128 parameters / 16 results each), at most
16 KiB of code per signature plus bounded metadata, one compact key allocation
per entry, no Store/JS roots, and is released with compiler caches. Parallel
cold duplicates are harmless. Every copied entry is still charged against
per-function/total text limits. Cross-module/distinct-callee, i64/f32,
multivalue, trap and imported-exception regressions cover the relocation rule.

On one CPU the all-exported integer shape fell from about 254 to 151 ms, with
identical text (1,496,150 bytes/MiB); the 16-function memory shape stays around
244 ms and 1,400,800 text bytes/MiB. Private/dead original shapes fell from
129/240 to 49/37 ms, predominantly unreachable-body elimination. The fully
reachable controls, parallel scaling and final receipt values follow below.
A fresh fixed-period compiler profile puts about 28% in regalloc, 16% in
lowering, 14% in identified IR/translation, 10% in validation/parser, 1% in
identified emission/relocation/publication and the remainder in copying,
containers, allocation and unclassified code. These are approximate leaf-symbol
buckets, not per-phase clocks. Publishing is not the dominant cost.

The external-buffer element path now reuses the initial view/index/storage
validation before its accessor call, with a live external-length check for RAB
bounds. It does not enter the general function and repeat those checks. In
three release repetitions, one store-plus-load-and-sum iteration changed from
614 to 528 instructions (Uint8Array) and 589 to 501 (Float64Array); ordinary
buffers stayed at 285/279. Node used about 27–29. One checked cross-module
accessor call per read/write remains; no per-element allocation or Rust call is
introduced. Allocation/layout, detachment, resizability and bulk operations
retain their existing paths.


### Round 3 final measurements and remaining work

These measurements use the committed production code at `38fec607`; subsequent
changes add diagnostics, harness support, a regression assertion and this report.
Candidate release SHA-256 is
`2fc4e0b5b98a0fc5e4811d58e139b4da20ba732f3d792365bcf9f7139eaaa886`;
reference `6590751d` is
`283a6a92ad3c891aaab26ac604a5185c327f89687a680ffdce893e4f40412829`.
Both were built through agent-cargo's requested release rustc command, without
debug assertions. Hardware is the same Ryzen 9 7950X. Calls use CPU 3,
five alternating zero/work repetitions, unchanged original binary encodings,
and normal optimizing Node 24.16.0. The counter includes the loop, property
read and result consumer; it is not an isolated callee-only latency. Each
receipt records the load and binary hashes. These final timing windows were
quiet (one-minute load below 2); instructions are the primary evidence.

| Mode | Signature | Main instructions / ns | Final instructions / ns | Node instructions / ns |
| --- | --- | ---: | ---: | ---: |
| native | i32 | 327.0 / 13.98 | 212.0 / 8.36 | 49.5 / 2.41 |
| native | f64 | 371.1 / 15.77 | 210.0 / 8.31 | 44.9 / 2.42 |
| native | void | 239.0 / 15.33 | 171.0 / 7.78 | 36.1 / 2.45 |
| native | externref | 455.0 / 17.66 | 370.0 / 13.89 | 14.1 / 0.37 |
| 2 | i32 | 305.0 / 12.77 | 211.0 / 8.44 | 49.7 / 2.42 |
| 2 | f64 | 260.3 / 11.17 | 208.0 / 8.53 | 45.0 / 2.41 |
| 2 | void | 241.3 / 15.62 | 169.0 / 7.59 | 36.0 / 2.44 |
| 2 | externref | 453.5 / 17.80 | 368.0 / 13.36 | 13.8 / 0.37 |
| inf | i32 | 1366.1 / 62.12 | 1326.2 / 62.64 | 49.3 / 2.41 |
| inf | f64 | 1720.6 / 82.73 | 1541.6 / 74.89 | 45.0 / 2.42 |
| inf | void | 883.0 / 44.56 | 799.1 / 39.13 | 36.0 / 2.45 |
| inf | externref | 1506.2 / 68.67 | 1417.0 / 66.96 | 14.3 / 0.38 |

Receipts: `calls-base/`, per-step `calls-{a,i,m,q,r,s}/`, and `calls-final/`.
The requested 2–3x default-Node numeric target remains unmet. Removing a
box/unbox that main already avoided would not explain the remaining gap:
main's promoted numeric arm was already unboxed. This round extends that arm
to native code, void and externref, removes repeated budget/conversion work,
and caches typed call entries. No intermediate native-function frame or
argument vector remains in the interpreter's marked-export arm. Bytecode
dispatch and its generic operators still dominate interpreter measurements.

The normal Node benchmark enables JS/Wasm wrapper/body inlining. With only
Node's `--no-turbo-inline-js-wasm-calls` changed, an explicit secondary control
measures 97 / 3.93 ns (i32), 160 / 6.80 ns (f64), 59 / 4.83 ns (void), and
68 / 3.78 ns (externref). Default Node remains the primary comparison. The
ordinary JS identity-function control costs 366 instructions native, 328 tiered,
and 1,905 interpreted, versus Node's 9; it is evidence of caller cost, not a
quantity to subtract from unlike dispatch paths.

#### Annotated hot path

`trace-call.py` single-steps only the exact process leader it spawns and records
at spawn time. Its optional `web_assembly_trace_cli` host runs the production
CLI setup on that leader with a 16 MiB main stack; the ordinary CLI runs guest
code on a worker and is deliberately rejected by the diagnostic. Breakpoints
are restored and that one child is detached in finally; no unit/group/name
selection or termination is used. Build the example with agent-cargo. The
trace host here uses the test262 profile; this is architectural JIT-instruction
evidence, not release host timing. The inserted pre-loop rendezvous changes
code placement; its counts are close to, but do not replace, the release
retired counters. Three traced hot iterations agree exactly.

| Promoted i32 iteration, executed annotated instructions | Count |
| --- | ---: |
| Loop condition and numeric parameter decoding | 25 |
| Global binding / exported-property lookup | 42 |
| Numeric argument fast-path check | 9 |
| Live Function, signature, realm and private-slot guard | 32 |
| Monomorphic slot-cache hit | 8 |
| Call-depth budget entry | 6 |
| Argument expression and remaining conversion | 7 |
| Typed entry load, GC-safe ABI and call | 8 |
| Adapter/trap pad, including no-growth flag check | 37 |
| Author addition, including its leaf frame | 6 |
| Budget restoration and unboxed numeric result | 5 |
| Consumer addition and loop increment/spills | 24 |
| Total | 209 |

Native traces total 210 (167 caller + 37 adapter + 6 author). Release counters
are 211 tiered / 212 native. The earlier 305-instruction path is bounded by
its measured step deltas above; the skid-heavy profile cannot honestly supply
an exact historical bucket split. The new trace separates actual executed
instructions rather than treating sample percentages as instructions. A hit
performs no table lookup, no runtime argument-array allocation, no result box,
no Rust host call and no memory-buffer recreation. The adapter's common dirty
flag read/test/branch remains; its exception allocation is cold. The old
20-instruction direct-call / 48-instruction trap-pad controls are different
minimal drivers, not the whole-JavaScript-loop floor.

For externref the traced total is 374: 172 caller, 48 adapter, 6 author,
31 generic loop comparison, 43 strict equality, 43 generic addition and
31 number materialization. `extern.convert_any` and `any.convert_extern` emit
zero instructions. They still carry a traced Wasmtime GC reference across
calls/storage/collection; there is no per-call handle/table allocation or
new write barrier to remove. The generic consumer accounts for much of the
apparent externref penalty. Replacing that reference with an untraced pointer
would not be a sound optimization. Receipts are `trace-main-{tier2,native,externref}`.

Further large gains need guarded numeric parameter specialization and numeric
control-flow joins in ordinary JS callers, cheaper cached property/callee
identity guards, and a verified no-GC callable ABI or author-body inliner.
Those changes must preserve callbacks, moving GC, replacement and local catch
semantics; estimated 3–7 days with general-call regressions. A 90–140
instruction non-inlined numeric loop is a plausible next target, not a measured
result or a promise of Node's default inlined floor.

Imports are **unchanged**, 289.9 instructions / 12.78 ns versus Node
100.4 / 4.27 ns (`imports-final/`). The prior attempted shortcut regressed to
334 by adding tests/conversions before entering the same general JS protocol.
The common numeric boxes are already small-integer immediates in this
configuration. A real improvement requires publishing a compiled JS numeric
entry and its signature at import binding (including unhinted functions), then
calling it with numbers from the adapter. Existing scalar entries avoid an
argument vector but are not themselves a universal unboxed-number ABI. That
specialization/linking work remains, estimated 1–3 days; the regressing shortcut
is absent.

A final straight-line guard experiment removed 6–9 instructions by branching
straight to the fallback instead of joining i32 booleans. It passed all 105
fixtures, but six alternating same-window timing pairs confirmed regressions:
tiered i32 8.41→8.52 ns, f64 8.51→8.84, void 7.63→8.77 and externref
13.34→14.37. Instruction counts fell to 205/199/164/361. This is not a quiet-
window claim based on separate builds: `alternate-guard/` interleaves the two
binaries on the same CPU and source files. Native results likewise lost time
except i32. The changed branch/layout dependency is a plausible cause, not a
measured microarchitectural attribution. The experiment was **rejected**, and
the production source restored to the faster typed-cache version above.
`calls-final-w/`, `fixtures-w/` and `alternate-guard/` preserve the negative
result. No assertion, realm check or GC guard was weakened in the retained code.

#### Compilation controls, scaling and compiler choice

All values below are milliseconds per MiB of original Wasm, medians of three
fresh Module compilations; each shape is original generated code. The integer
shape has 4,096 functions; the memory shape has 16 large functions. The
`--reachable-all` root calls every function, so reachability cannot erase their
work. `--export-all` also exposes every host entry. No downloaded module is used.

| Shape/control | Many integer functions | Few memory-heavy functions |
| --- | ---: | ---: |
| Main, all reachable, 1 CPU | 144.49 | 240.46 |
| Final, all reachable, 1 CPU | 145.11 | 241.88 |
| Final, all reachable, 2 CPUs | 94.51 | 136.66 |
| Final, all reachable, 4 CPUs | 67.47 | 84.00 |
| Final, all reachable, 8 CPUs | 53.61 | 58.69 |
| Main, all exported, 1 CPU | 256.20 | 243.04 |
| Final, all exported, 1 CPU | 150.56 | 242.01 |
| Main, original mostly-private probe, 1 CPU | 134.55 | 240.31 |
| Final, original mostly-private probe, 1 CPU | 49.42 | 34.32 |
| Node eager, all reachable, 1 CPU | 71.46 | 99.05 |

CPU masks 0–7 select distinct physical cores on this machine. There is useful
scaling beyond two, but original-byte validation, transformation, metadata,
linking/publication and a few large-function critical paths remain serial.
The runtime's outer compiler thread does not prevent Wasmtime's Rayon workers
from running. `RAYON_NUM_THREADS` and CPU affinity are explicit in these receipts.
The fully reachable one-CPU body throughput is essentially unchanged; this
round does not claim a general register-allocation speedup.

The all-exported text stays identical: 1,496,150 integer / 1,400,800 memory
bytes per MiB before and after entry-template reuse. Fully reachable private
integer text is 861,395 bytes/MiB. Mostly dead original probes now emit only
141,231 / 90,117 text bytes/MiB. Original-byte and emitted-text limits remain
8 MiB input, 16 MiB per function and min(64 KiB + 16×original bytes, 64 MiB)
total text; cached templates are charged as emitted code on every use.
Limit failures are CompileError. The template cache's bounded retained copies
are compiler memory, not excluded module output. Code-size improvement on a
dead-function probe must not be presented as lighter reachable machine code.

`compiler-profile-small/` profiles the all-exported shape with a fixed retired
instruction period of 2,000,003 and perf-map symbols. Approximate leaf buckets
are regalloc 28.35%, lowering 15.85%, translation/IR 14.42%, validator/parser
10.34%, identified emission/relocation/publishing 1.05%, identified allocator
0.70%, remainder about 29.6% (containers/copying/unclassified, including about 2.8%
JS setup/byte construction). These are rounded leaf-symbol buckets, not separate phase wall
clocks. Validation remains eager, including all dead bodies. The largest
avoided recurring cost measured here is duplicate numeric host-entry codegen;
regalloc/lowering of reachable bodies remains a compiler project.

Winch cannot be selected for these modules in the current embedding. Its crate
is not vendored/resolved/built. One Engine has one compiler Strategy; the
quick per-module override exposes Cranelift optimization/register-allocation
settings, not a second compiler. The runtime requires Cranelift's GC and
exceptions. A Module from a second Winch Engine cannot instantiate in this
JavaScript Store: engine identity, canonical types, GC layout and callable ABI
belong to its Engine. A second engine would also duplicate compiler/type/cache
state; no unsupported RSS saving is claimed. This needs a composite,
ABI-compatible per-module compiler inside one Engine (roughly 1–2 weeks), not
a one-line switch or an independent Store bridge.

The vendored config's x86-64 Winch compatibility policy rejects GC, typed
function references, relaxed SIMD, legacy exceptions and stack switching;
its baseline feature policy includes ordinary SIMD, tail calls, ordinary
reference tables, memory64 and multi-memory. Threads are additionally rejected
for AArch64; x86 policy alone is not evidence of complete implementation.
Modern exceptions default off for Winch, and absence from a disabled-feature
mask does not prove a backend supports them. There is no actual Winch backend
here to test, so no Winch time/compute result or automatic fallback is claimed.
Sources: `vendor/wasmtime/src/config.rs` feature compatibility/Strategy and
`vendor/wasmtime-internal-cranelift/src/compiler.rs`.

There is no lazy per-function compiler supported for a Module instantiated in
this existing Store. Reachability pruning is safe eager compilation of all
potentially callable bodies, not a lazy implementation. Synchronous Module
construction still pays the reported large-module cost. Existing async compile,
instantiate and streaming paths compile on bounded background work, with
completion delivered through the event-loop queue.

The quick configuration's compute-bound export remains 6.00 instructions /
0.738 ns per iteration (Node 16.01 / 0.775); memory-bound 12.00 / 0.430
(Node 20.90 / 0.982), `compute-final/`. No run-time optimization policy changed
for reachable bodies. These are the generated benchmark loops, not general
application rankings; entry cost is amortized inside the export.

#### Presence, memory views and whole-program output

41 alternating pinned release repetitions against main measure empty-script
instructions 22,145,381 → 22,143,264: paired median -0.0089%, bootstrap 95%
[-0.0219%, +0.0023%]. Warm page 123,256,244 → 123,039,120: -0.1756%,
95% [-0.1790%, -0.1730%]. `presence-cli-final/` includes all loads and hashes.
There is no measured empty-script regression in this round.

The separate public-option experiment still resolves a tiny presence cost:
61 alternating on/off pairs, precompiled empty runtime/unit, CPU 3, normal
teardown: 25,911,054 off / 25,916,013 on, +0.01898%, 95%
[+0.01405%, +0.02481%] (`presence-t-option/`). Thus the absolute target
“nothing measurable” is **not met**. Three private helpers, two small globals
and the lazy Function descriptor remain. They share existing signatures and
require no eager host-service registration. An experiment replacing that
function with a compact lazy sentinel failed the call-protocol invariant;
a later deferred-getter prototype passed its semantic smoke tests but made
the cost worse (+0.03019%, CI [+0.02609%, +0.03610%]). Both were reverted.
A broader compact lazy-descriptor representation needs an ownership/layout
change and general descriptor tests (1–3 days); adding work to the option-off
case merely to hide the difference is not an acceptable fix.

Whole-program portable output, names policy: empty 1,036,163 → 1,036,798 bytes
(+635, 0.0613%); explicit namespace probe 1,691,433 → 1,692,807 (+1,374,
0.0812%). The tiny empty delta is shared call/buffer code, not an included
WebAssembly group. The existing `src/web_platform.rs` single registry still
omits every Wasm class/service root when unnamed; no separate inclusion
logic was added. Receipts: `sizes-final/`.

| One typed-array store + load + sum iteration | Main instructions | Final instructions / ns | Final ordinary-buffer instructions / ns | Node Wasm-buffer instructions / ns |
| --- | ---: | ---: | ---: | ---: |
| Uint8Array | 614 | 528 / 23.65 | 285 / 14.33 | 27.0 / 1.14 |
| Float64Array | 589 | 501 / 23.64 | 279 / 14.23 | 26.4 / 0.87 |

The external path improves 14.0% / 14.9%, but still exceeds ordinary storage.
One checked cross-module accessor per read/write is the main architectural
remainder; sharing a pointer with inline GC-generated memory loads needs a
validated lifetime/bounds capability and consistent detach/grow handling
(estimated 2–4 days). The external accessor neither copies nor allocates per element; generic JS
number materialization still occurs where its consumer requires it. Final
receipts: `memory-io-final/`; original ordinary and external layouts, RAB
out-of-bounds behavior, offsets, detachment, bulk copy and growth retain their
semantic checks. The successful common path reuses checks rather than
removing a required bound.

### Round 3 conformance and final support table

Pinned checkout remains `daaca7cbc962aa68b2d23528ffc353ea19de7833`, fetched only
under target/. The same core selection before/after is **1,043 passed,
86 failed, zero pending**, four feature-dependent setup failures and nineteen
unexecuted harness files. `wpt-core-final/` contains every per-file assertion.

| Directory | Before P/F | After P/F | Remaining cause |
| --- | ---: | ---: | --- |
| . | 168/0 | 168/0 | 1 realm HTML entry; expanded diagnostic below |
| constructor | 347/0 | 347/0 | None |
| esm-integration | 0/0 | 0/0 | 15 formerly omitted; expanded results below |
| exception | 20/2 | 20/2 | 2 legacy EH decoder/backend failures |
| function | 0/16 | 0/16 | 16 type-reflection Function proposal |
| functions | 0/0 | 0/0 | 3 HTML browsing-context tests |
| gc | 0/0 | 0/0 | 3 feature setups: author GC disabled |
| global | 145/0 | 145/0 | None |
| instance | 142/0 | 142/0 | None |
| js-string | 4/37 | 4/37 | 37 built-in string proposal; 1 feature setup |
| jspi | 1/20 | 1/20 | 20 JS promise integration proposal |
| memory | 64/8 | 64/8 | 8 shared-memory assertions |
| module | 46/3 | 46/3 | 3 tentative ModuleSource prototype-chain rules |
| table | 95/0 | 95/0 | None |
| tag | 11/0 | 11/0 | None |

The shim now executes all fifteen ESM files through the actual module loader:
two pass, 25 fail, three source-phase entries fail at feature setup. The driver
is a real ES module; only its relative fixture URLs are rebased, and original
fixture module graphs/bytes stay unchanged. Failures show the missing binary
Wasm module records (the JS loader attempts UTF-8), not missing `import()` in
the engine. It would be misleading to rewrite those imports to instantiate().
These extended counts are separate from the comparable 1,043/86 selection.

A new headless host creates real same-Store realms with `fs_realm_create` and
runs the constructor-realm HTML assertions without inventing a DOM. Its 120
assertions pass after the error-receiver fix, **but the explicit intrinsic
isolation diagnostic fails**: namespaces are distinct, their lazy Wasm
constructors are shared. These assertions must not be added to the conformance
headline or interpreted as established cross-realm correctness. A pinned Node
vm-realm control confirms the diagnostic (true); it passes 45 NativeError
assertions and fails 75 non-error default-prototype assertions. The extra
isolation check prevents identical constructors from making those tests
vacuous here. Fixing ours requires realm-owned facade instances, prototype
selection and realm-correct service callbacks, not only separate namespace
objects (estimated 1–3 days). Receipts: `wpt-realm-final/`, `wpt-realm-node/`.
The other three HTML files actually require window.open, entry/incumbent HTML
settings, navigation and postMessage source semantics; bare realms cannot
supply those tests soundly. Four original feature setups remain actual GC or
js-string limitations, not missing shim resources.

The current core JS API text (4 November 2026) still specifies Module inheriting
Function.prototype and its prototype inheriting Object.prototype. The separate
ESM-integration draft (10 October 2026) specifies AbstractModuleSource instead;
source-phase imports are a proposal. The three tentative tests are therefore
kept as proposal failures; the core chain is preserved. Sources:
[core JS API](https://webassembly.github.io/spec/js-api/),
[ESM integration](https://webassembly.github.io/esm-integration/js-api/index.html),
[source-phase imports](https://tc39.es/proposal-source-phase-imports/).

| Area | Implemented | Not implemented / reason / next work |
| --- | --- | --- |
| Namespace/defaults | Lazy, Script and Browser on; Test262 off; one standalone names registry | Measurable ~0.019% option cost remains; compact descriptors 1–3 days |
| Module/Instance/validate | Eager validation, imports/exports/customSections, same-Store engine service, errors and synchronous instantiation | Cross-realm facade intrinsics shared: correctness bug, 1–3 days |
| Boundary | All four numbers including BigInt i64, funcref and traced identity-preserving externref, re-entrant JS imports, JS exception identity, RuntimeError traps; the four measured signatures have direct scalar entries | v128 nonconvertible by specification; imports lack unboxed compiled-JS-entry binding; numeric targets unmet |
| Memory/Table/Global | Constructors, logical maxima, aggregate Store quotas, grow/mutability/reflection; fixed and resizable ArrayBuffer APIs | Shared author memory and memory64 unsupported in current representation |
| Tag/Exception/JSTag | Modern EH construction/is/getArg/traceStack, imported/exported tags, JS/Wasm propagation; traps not catchable by author handlers; fuel/epochs terminate | Legacy catch/rethrow/delegate encoding rejected by Cranelift, CompileError; 1–2 weeks backend/lowering work |
| Async and streaming | Background compile, both instantiate overloads, built-in Response/promise, MIME/status/body/Streams checks | Synchronous large Module still costs compilation time; no lazy per-function compiler |
| Author proposals | Ordinary SIMD, tail calls, multi-memory, reference tables and modern exceptions in restricted author profile | GC, memory64 and threads rejected with CompileError; cannot simply enable a flag |
| Shared memory / Atomics | Current explicit shared constructor failure; JS engine's existing SAB/Atomics cluster unchanged | Sound aliased author SAB and unified waiter/grow/quota architecture needed, about 1 week |
| Limits | 8 MiB author bytes; 256 instances; 4,096 pages per memory, 8,192 pages total; 128 memories/tables; 100,000 table entries total; 10,000 functions/globals; bounded text as above | Store-lifetime cumulative accounting; failed allocations cannot bypass quotas |
| Proposal APIs | None added this round | js-string 2–4 days; JSPI 1–2 weeks; type-reflection Function about 1 week; binary Wasm ESM/ModuleSource about 1 week |

Shared memory is feasible with further architecture work, not impossible.
Today JS SharedArrayBuffer is an Arc-owned allocation inside one cluster's
SharedMemory: 16-byte header, cluster-relative addressing, clone/copy/Atomics
paths and lifetime rules all assume that backing. A Wasmtime SharedMemory has
an independent base-zero allocation. Merely exposing it through ExternalBytes
would not make SAB/Atomics address it, and would bypass shared clone/lifetime
assumptions. JS waits use the cluster's Mutex/FIFO hub; Wasmtime atomics use a
separate ParkingSpot queue, so notify/wait would silently fail to interoperate.
JS waitAsync and the window agent's CanBlock=false rule also need preservation
(see docs/atomics.md and docs/host-contract.md). Wasmtime shared grow currently
has no Store limiter callback; maximum reservation/accounting must precede it.
A sound implementation needs a second backing capability through all SAB,
Atomics, copying and clone paths, a unified waiter hub, shared lifetime/quota
accounting and interruption while waiting. No partially working SAB wrapper
or unchecked threads flag was landed. The existing zero shared-allocation
profile rejects construction with RangeError (missing maximum remains
TypeError), and author thread modules fail CompileError.

The legacy encoding is decoded by wasmparser, but the vendored Cranelift
translator explicitly returns Unsupported for Catch/Rethrow/Delegate/CatchAll.
Enabling legacy validation alone would still not compile it. Author GC is
separately unsafe without an opaque boundary: structural canonicalization
could make author-created types confusable with runtime JS GC layouts through
extern/any conversion. Private import/export names alone do not prevent this.
It needs isolated/wrapped runtime values plus tracing/type-boundary checks
(1–2 weeks). Memory64 needs a coherent wider JS index/buffer representation
and corresponding quota/bounds work (roughly 1 week). Those are engineering
limits of this implementation, not claims that the WebAssembly interface
cannot be met in a Wasm-GC architecture.

No new embedder hook is introduced. Browser-on remains the recommendation:
the engine service centralizes quotas, rooting, trap classification and
event-loop completion. Custom hosts must implement the existing loader and
service contract in docs/host-contract.md; the Rust embedding supplies it.


### Round 3 final checks and gate

All requested final checks ran one at a time in the foreground, each under
`systemd-run --user --scope -q -p MemoryMax=24G -p MemorySwapMax=0 -- timeout N`.
The wrapper's default 4 GiB build limit was retained. No Test262 suite, process-
name/group signal, cgroup/unit kill, stash or push was used. The late guard
experiment was discarded, so these checks apply to the retained production
code exactly; its temporary fixture/counter receipts are separate above.

| Check | Result | Timeout / local log under target/web-assembly-round3/ |
| --- | --- | --- |
| Original fixtures, native / threshold 2 / infinity | 105/105 passed (35 per mode), pinned Node stdout | 2,400 s outer, 180 s each; fixtures-final.log |
| js_regressions, default and unoptimized | 1,722 passed, zero failed | 3,000 s; check-js-regressions.log |
| Library | 577 passed, zero failed, 28 explicitly ignored | 1,800 s; check-lib.log |
| CLI | 27 passed, zero failed | 1,800 s; check-cli.log |
| Exact interpreter corpus, threshold 2 | 1,722 cases, 131,149 interpreter entries, 9,096 compilations, zero failures; 471.98 s | 3,000 s; check-corpus-2.log |
| Exact interpreter corpus, infinity | 1,722 cases, 26,392,503 interpreter entries, zero compilations/failures; 84.84 s | 3,000 s; check-corpus-inf.log |
| wasm/jsapi core selection | 1,043 passed / 86 failed / 0 pending; 4 feature setups / 19 omitted files, expanded diagnostics above | 1,800 s outer, 90 s each, jobs=1; wpt-core-final.log |
| Repository policy | agents.py check --path . exits 0 | 300 s; check-agents.log |
| Unmodified performance gate | 54/54 metrics pass, exit 0 | 2,400 s; gate-final.log and gate-final.json |
| Whitespace | git diff --check passes | Final worktree check |

The release gate uses candidate `candidate-t` and a release build of origin/main
`6590751d`, CPU mask 2,3, five timed score runs, two instruction repetitions and
three compiles. The captured one-minute load was 0.43 (five/fifteen-minute
1.04/2.82). No other check/build/timing run of this agent overlapped it.
Reference/candidate binary hashes are recorded above and in the gate JSON.
Every comparison is below; RSS values are KiB. Run peaks are informational,
not evidence of a change in JS live data, and the scaling reference is the
linear ideal 4.0 rather than another binary's observed scaling.

| Metric | Main / baseline | Candidate | Change | Result |
| --- | ---: | ---: | ---: | --- |
| string-append.scaling | 4 | 4.00148883 | +0.03722% | pass |
| minimal.compile_seconds | 0.227308 | 0.227374 | +0.02904% | pass |
| minimal.compile_instructions | 2,182,253,622 | 2,178,665,584 | -0.16442% | pass |
| minimal.wasm_bytes | 1,039,997 | 1,040,632 | +0.06106% | pass |
| minimal.compile_page_faults | 21,243 | 21,004 | -1.12508% | pass |
| minimal.compile_peak_rss_kib | 113,228 | 113,976 | +0.66061% | pass |
| raytrace.instructions | 859,670,240 | 859,924,973 | +0.02963% | pass |
| raytrace.score | 6,935 | 6,841 | -1.35544% | pass |
| raytrace.compile_seconds | 0.288963 | 0.28876 | -0.07025% | pass |
| raytrace.compile_instructions | 2,822,196,218 | 2,815,269,242 | -0.24545% | pass |
| raytrace.wasm_bytes | 1,586,156 | 1,586,895 | +0.04659% | pass |
| raytrace.compile_page_faults | 19,792 | 19,609 | -0.92462% | pass |
| raytrace.compile_peak_rss_kib | 108,044 | 107,872 | -0.15919% | pass |
| raytrace.run_peak_rss_kib | 26,604 | 26,420 | -0.69163% | pass |
| richards.instructions | 657,449,866 | 657,452,349 | +0.00038% | pass |
| richards.score | 3,562 | 3,502 | -1.68445% | pass |
| richards.compile_seconds | 0.276157 | 0.273416 | -0.99255% | pass |
| richards.compile_instructions | 2,693,860,984 | 2,686,549,409 | -0.27142% | pass |
| richards.wasm_bytes | 1,549,944 | 1,550,691 | +0.04820% | pass |
| richards.compile_page_faults | 18,595 | 18,634 | +0.20973% | pass |
| richards.compile_peak_rss_kib | 103,476 | 104,304 | +0.80019% | pass |
| richards.run_peak_rss_kib | 24,648 | 24,648 | +0.00000% | pass |
| navier-stokes.instructions | 1,603,154,460 | 1,603,153,791 | -0.00004% | pass |
| navier-stokes.score | 7,546 | 7,413 | -1.76252% | pass |
| navier-stokes.compile_seconds | 0.275341 | 0.27545 | +0.03959% | pass |
| navier-stokes.compile_instructions | 2,721,932,403 | 2,714,724,009 | -0.26483% | pass |
| navier-stokes.wasm_bytes | 1,550,603 | 1,551,339 | +0.04747% | pass |
| navier-stokes.compile_page_faults | 18,886 | 18,740 | -0.77306% | pass |
| navier-stokes.compile_peak_rss_kib | 104,116 | 104,600 | +0.46487% | pass |
| navier-stokes.run_peak_rss_kib | 24,648 | 25,104 | +1.85005% | pass |
| deltablue.instructions | 840,469,022.5 | 840,324,954 | -0.01714% | pass |
| deltablue.score | 3,461 | 3,415 | -1.32910% | pass |
| deltablue.compile_seconds | 0.284502 | 0.28134 | -1.11142% | pass |
| deltablue.compile_instructions | 2,775,558,501 | 2,768,434,264 | -0.25668% | pass |
| deltablue.wasm_bytes | 1,572,467 | 1,573,274 | +0.05132% | pass |
| deltablue.compile_page_faults | 19,520 | 19,501 | -0.09734% | pass |
| deltablue.compile_peak_rss_kib | 106,964 | 108,100 | +1.06204% | pass |
| deltablue.run_peak_rss_kib | 26,552 | 26,908 | +1.34077% | pass |
| splay.instructions | 643,473,807 | 643,477,152.5 | +0.00052% | pass |
| splay.score | 7,905 | 7,978 | +0.92347% | pass |
| splay.compile_seconds | 0.268286 | 0.264444 | -1.43205% | pass |
| splay.compile_instructions | 2,588,128,786 | 2,582,233,356 | -0.22779% | pass |
| splay.wasm_bytes | 1,111,842 | 1,112,577 | +0.06611% | pass |
| splay.compile_page_faults | 18,127 | 18,164 | +0.20412% | pass |
| splay.compile_peak_rss_kib | 102,832 | 103,600 | +0.74685% | pass |
| splay.run_peak_rss_kib | 263,120 | 263,880 | +0.28884% | pass |
| crypto.instructions | 772,775,515 | 772,776,034.5 | +0.00007% | pass |
| crypto.score | 4,023 | 3,996 | -0.67114% | pass |
| crypto.compile_seconds | 0.31914 | 0.318226 | -0.28639% | pass |
| crypto.compile_instructions | 3,140,542,730 | 3,133,078,641 | -0.23767% | pass |
| crypto.wasm_bytes | 1,683,946 | 1,684,801 | +0.05077% | pass |
| crypto.compile_page_faults | 21,546 | 21,447 | -0.45948% | pass |
| crypto.compile_peak_rss_kib | 114,204 | 114,840 | +0.55690% | pass |
| crypto.run_peak_rss_kib | 25,936 | 24,648 | -4.96607% | pass |

The production-path audit found no new per-call argument allocation, type
registration/rooting, JS-value copy or unbounded cache. Call-site caches have
one native target each and retain no additional JS Function/Scope; native
slots and facade function identities retain the existing cumulative Store
lifetime/quotas. Compiler templates have the explicit signature/code bounds
above and no GC references. External-view access reuses a validated prefix,
checks the live extent and calls the existing accessor without copying its
backing bytes. This does not remove ordinary representation costs from
unoptimized/generic JS operations or the Store's existing native-code lifetime.

Final fetch/rebase found origin/main still at `6590751d`; this branch contains
only the three implementation/diagnostic commits plus this final report on top
of main. The branch is `agent/web-wasm-3`; no push was made. The next correctness
priority is independent realm-owned facade intrinsics; the next performance
priority is caller specialization and verified GC/call effects, rather than
weakening rooting or taking the measured slower guard experiment.

## Round 4: imports, interpreter entries, and remaining core semantics

This round starts from integration squash `62529cf5` on `agent/web-wasm-4`.
The preserved reference executable is a release build of that exact source,
`target/web-assembly-round4/reference-62529cf5`. Receipts in this section stay
under `target/web-assembly-round4/`; fetched suites remain outside the tree.

### Import baseline and cost model

`benchmarks/web-assembly/import-matrix.py` generates original, reproducible
section/opcode arrays. Its counted loop lives in author Wasm, so interpreter
measurements include an interpreted callback without also counting an
interpreted JavaScript caller loop. Callback shapes are integer addition,
f64 addition of 0.25, empty void, and reference identity. Compilation and
warm-up precede the alternating zero/work counter pairs. The matrix uses
CPU 3, three repetitions, pinned Node 24.16.0, and waits for a one-minute load
below 5. Actual loads and binary hashes are in the receipts. These import
figures must not be compared with export loops as though they were identical
workloads; the Wasm loop itself retires 12 instructions per integer callback.

The baseline integer path is exactly 286 instructions in each of three
architectural traces (`trace-import-loop/summary.json`), consistent with the
hardware counter's 286.0013: 12 author-loop instructions, 33 import adapter,
72 `fs_web_asm_invoke_ii_i`, 93 `fs_call_scalar`, 33 compiled callback body,
and 43 general `add`. The last four components are avoidable for a compiled,
protocol-safe callback with numeric arguments. Other signatures did not use
this integer shortcut: their baseline checked host callbacks cost 4,801
instructions (f64), 2,843 (void), and 4,687 (externref), including conversions,
rooting and the general checked call. The baseline matrix records all modes,
not just the formerly quoted integer signature.

The implementation adds private callback entries only to source units that
name WebAssembly. At most 64 source functions and 256 nested instructions per
candidate are copied. Existing specialization proofs reject protocol observers,
argument aliasing and unsupported parameter forms. Numeric entries receive four
f64 slots and an argument count, and return `(f64, anyref)` without materializing
Numbers. A required-argument mask prevents missing arguments from becoming zero.
Reference/void entries use the existing compiled scalar body. The live Function
must be source-defined, protocol-safe and in the running realm; receivers read
by the body are excluded. Strictness is saved, set and restored on both return
and language exception; the ordinary JS call budget is charged exactly once.
There is no microtask checkpoint inside an import call.

An import's immutable callback global supplies its one GC root. The adapter
caches a typed entry against the callback's live code index. Promotion changes
that index; a guard miss resolves once from the scalar code table, the defining
Instance, and bounded private exports. The vector table cannot identify the
body because it shares argument adapters. No per-call host lookup, type
registration, rooting or argument vector is used by the compiled fast path.
The resolver retains no map or extra closure root. Missing/ineligible entries
use the full scalar protocol; trusted-adapter resource refusal falls back to
the checked host import. Fuel/epoch termination and thrown language exceptions
are never swallowed by that optional fallback. A memory-growth flag check
synchronizes exposed views before a JavaScript callback can observe them.

The first release step (`imports-a`) measured i32 260 instructions/14.05 ns,
f64 406/20.81 ns, void 162/7.24 ns, and reference identity 182/8.03 ns in native
mode. Thus the first version substantially improved three previously checked
signatures but did not improve integer time. An architectural trace explains
why: 12 author-loop instructions, 84 adapter, 24 code guard, 95 numeric entry,
17 budget enter, 7 budget leave, and 29 result conversion (268 architectural
steps in the test-profile diagnostic host; not a replacement for the release
hardware counter's 260). Imported budget helpers made the compiler spill
arguments and treat the crossing as a possible GC safepoint. Inlining the same
budget operations eliminates those crossings; hot numeric results now bypass
the conversion helper. This intermediate test-profile build (`imports-b`)
measured i32 174 instructions/6.94 ns. The f64 trace additionally found 81
instructions in `fs_box_number` and 41 splitting that just-boxed result: the
return recognizer now handles that existing small-integer-capable constructor
as well as `new_number`. No GC edge or language call-depth check is removed.

Moving the private specialization before the first generic numeric pass takes
f64 to 162 instructions in the one-repetition diagnostic (`imports-d`). A
conservative proof then removes strictness setup only from bodies with no
unknown calls or strictness-global access, and drops an unused Scope prologue.
The final test-profile diagnostic (`imports-e`, three repetitions) is below;
shipping release confirmation is recorded with the final checks. The final
integer architectural trace is exactly 130 steps: 12 author loop, 78 adapter,
24 live-code/realm guard and 16 numeric callback, including the inline budget.
No argument/result box, host activation, helper GC safepoint or scope lookup
remains in that arithmetic callback. The adapter and cross-instance ABI/guard
are the remaining cost; Node's integer import is about 105 instructions.

| Callback mode | Signature | Base instructions / ns | Intermediate final instructions / ns | Node instructions / ns |
| --- | --- | ---: | ---: | ---: |
| native | i32 | 286.00 / 12.89 | 130.00 / 6.31 | 104.91 / 4.62 |
| native | f64 | 4801.30 / 348.09 | 119.00 / 6.29 | 163.67 / 7.99 |
| native | void | 2842.57 / 227.49 | 162.00 / 7.15 | 75.08 / 4.13 |
| native | externref | 4686.96 / 339.22 | 182.00 / 7.86 | 78.36 / 4.01 |
| 2 | i32 | 285.78 / 12.98 | 129.33 / 6.37 | 105.48 / 4.71 |
| 2 | f64 | 4801.28 / 354.80 | 118.70 / 6.35 | 163.70 / 7.83 |
| 2 | void | 2842.62 / 216.82 | 161.90 / 7.28 | 75.55 / 4.10 |
| 2 | externref | 4687.00 / 343.53 | 181.45 / 7.98 | 78.13 / 4.02 |
| inf | i32 | 1131.93 / 59.45 | 1199.48 / 62.97 | 105.08 / 4.63 |
| inf | f64 | 5471.25 / 391.40 | 1258.75 / 61.40 | 163.39 / 7.91 |
| inf | void | 3411.82 / 259.77 | 944.03 / 51.26 | 75.23 / 4.10 |
| inf | externref | 5248.85 / 370.83 | 1030.44 / 56.91 | 78.11 / 4.04 |

The still-interpreted i32 callback pays about 6% more instructions than the
old integer-only shortcut: detecting promotion adds the live-code guard. Its
fallback uses the existing integer scalar entry, avoiding the first prototype's
additional split-result conversion. The other interpreted signatures lose
their checked-host/vector crossings and improve substantially. Loads for the
final intermediate rows were recorded individually; the earlier final-matrix
attempt waited while host load exceeded 5 and resumed at 4.4 or below. Timing
noise is visible in those receipts, so instructions remain the primary result.
The new original regression covers all four shapes, argument/receiver fallbacks,
coercion order, captures, GC, exceptions/stacks, re-entry and microtask ordering.

### Interpreter call-bytecode path

The original mechanism already skipped the generic native-function frame and
argument vector. Its annotated call-bytecode trace (`trace-interpreter-bytecode-base`)
was 346 steps: 124 interpreter dispatch/guard/argument handling, 173 in
`fs_web_wasm_tier0_call`, 43 in the trap/return pad, and 6 in the author add.
The full benchmark loop was 1,326 hardware instructions: its other bytecodes
include property/local reads, argument arithmetic, sum/update and loop control.
It is misleading to label the whole loop as boundary cost.

A metadata-hoisting experiment made the helper cheaper but added marshalling
and register pressure in the caller; it regressed the full-loop counters and
was discarded. The retained version places the typed-slot call in the call
bytecode handler itself, reuses existing scratch locals and removes the helper.
It adds no type, global, GC-root structure or per-call vector. The live callee's
marker, realm and slot are checked on every call; replacement falls through.
Numeric raw pads do not need another Scope/handle lookup; the resource-refusal
fallback still uses its original Scope handle. Budget and temporary roots are
restored/cleared on normal return and language exception. Epoch/fuel termination
continues to bypass language handlers.

Inlining exposed another cost: the larger dispatcher stopped inlining the
number constructor. Local `struct.new Number` restores local boxing, with the
i32 slot's exact signed-integer result as the boxing proof; f64 preserves its
bits. The final annotated integer call bytecode is 306 steps: 257 dispatcher,
conversion, budget and local boxing, 43 pad and 6 author. The helper frame is
absent. The full-loop improvement is smaller because the surrounding interpreter
work remains; it cannot approach the 20-instruction direct-call floor without
broader bytecode fusion or unboxed interpreter registers.

| Interpreter signature | Base instructions / ns in quiet window | Retained intermediate instructions (timing discarded) |
| --- | ---: | ---: |
| i32, i32 -> i32 | 1,326.19 / 63.71 | 1,298.19 |
| f64 -> f64 | 1,541.69 / 75.70 | 1,528.20 |
| () -> void | 799.15 / 38.66 | 758.02 |
| externref -> externref | 1,417.00 / 68.19 | 1,379.17 |

Receipts: `interpreter-base`, `interpreter-box-inline`, and the two bytecode
traces. The later explicit small-integer predicate branch did not help (the
compiler already shares the test) and was removed. A normal JS identity-call
control is effectively unchanged: 1,904.57 versus 1,903.77 instructions. Busy-host
counter runs set `--instructions-only`; their JSON contains no reported timing.
The host load exceeded 140 during this phase, so those wall times would not
be meaningful. Release timing confirmation follows with the final checks.
The new original regression exercises SMI boundaries, i32 extremes, f64 negative
zero/NaN/infinities, re-entrant coercion and GC, reference identity, target
replacement, traps and budget recovery; it and the import regression pass all
three modes against pinned Node stdout.

### Shared-memory decision (round 4, source audit)

**Decided: retain the explicit zero shared-memory allocation profile in this
round.** This is not a Wasmtime/GC incompatibility. `docs/atomics.md` and the
existing `shared_memory::tests` establish that this vendored Wasmtime can run
shared linear memory next to private GC memories, exceptions and multiple
stores. What is missing is the common backing and synchronization contract
between the two JavaScript APIs; exposing an ordinary external ArrayBuffer
and relabelling it as shared would not supply that contract.

The audit found these concrete requirements:

* `src/shared_memory.rs::Cluster` owns one `SharedMemory`; `Block` is a
  16-byte-aligned subrange with a 16-byte length header. The accessor installed
  in `ferroscript.shared.memory` addresses that cluster memory. In
  `vendor/jawsm/src/wasm.rs`, `SharedArrayBufferRecord` carries a block handle,
  base, fixed length, maximum and growable flag. Shared typed-array/DataView
  and Atomics paths reach that accessor. An independently created author
  memory is not such a block, and its linear address zero cannot simply be
  remapped to a cluster subrange. Importing the whole cluster would expose
  other buffers unless every author memory operation were sandboxed again.
* `src/external_buffers.rs::ACCESSORS` imports an **unshared** memory and
  `ExternalMemory` takes `wasmtime::Memory`; these accessors already run in
  Wasm, rather than borrowing concurrent bytes through Rust slices. They
  need a shared-memory backing variant and per-buffer shared accessors,
  including bulk copies and atomic operations. Fixed SAB wrappers must keep
  their old lengths on growth; a fresh `memory.buffer` wrapper reflects the
  new extent. Growable shared wrappers need their own live-length protocol.
* `Cluster::wait`, `notify` and `State::wait_async` use one FIFO waiter map
  shared by JS synchronous and asynchronous waiters. Wasmtime's
  `SharedMemory::atomic_wait32/64` and `atomic_notify` use its own VM wait
  coordinator. Two independent queues would make cross-language notify
  counts/order wrong and strand `waitAsync` promises. A shared coordinator,
  or a pollable extension to Wasmtime's coordinator, must cover both APIs;
  a thread per asynchronous waiter is not an acceptable bounded design.
* `docs/host-contract.md` distinguishes a window agent that cannot block.
  JS `HOST_WAIT32/64` checks `State::can_block`; author Wasm wait instructions
  need the same policy. Shutdown/epoch cancellation must not strand blocked
  author calls. `SharedMemory::grow` has no Store parameter and calls its VM
  grow with no resource limiter (`vendor/wasmtime/src/runtime/memory.rs`), so
  both JS and author growth also need the same per-backing/per-store quota
  and host refusal hook. The existing private-memory limiter is insufficient.

The preferred implementation is a native shared backing variant, one accessor
per backing per store, and one wait coordinator. Rewriting all author loads,
stores, bulk operations, SIMD and atomics to virtualize cluster subranges is
rejected: it adds a second sandbox and recurring address/bounds work. Estimate:
about one week including concurrent wait/notify/waitAsync, fixed/growable
wrapper, cross-store lifetime, limiter and cancellation tests. This can replace
an embedder adapter rather than constrain itself to its current layout.

The present behavior is deliberate and complete within the restricted profile:
a valid `shared:true` descriptor fails with `RangeError` before allocation;
a missing maximum still fails with `TypeError` first. Author shared memories
and thread instructions fail validation/compilation with `CompileError`.
Ordinary SharedArrayBuffer and Atomics remain available through their existing
cluster backend. The eight shared-memory WPT assertions remain an explicit
unsupported-feature group, not evidence that shared aliases already work.

### Older exceptions and the tentative Module-source chain

The vendored parser recognizes legacy exception opcodes, but
`vendor/wasmtime-internal-cranelift/src/translate/code_translator.rs` explicitly
rejects `Catch`, `Rethrow`, `Delegate` and `CatchAll`. Turning on its validator
flag cannot compile them. `src/exceptions.rs` only modernizes the pinned
Tarnik formatter's result-less runtime try/catch text; it rejects rethrow and
delegate and is not a general author-binary decoder. The two old-encoding
cases remain a deliberate `CompileError` limit. A general binary lowering
needs typed catch payloads, branch-depth adjustment, rethrow/delegate and
validation/error-timing tests; estimate roughly one week. Modern try_table,
Tag/Exception/JSTag and trap exclusion remain supported.

The [core JS API draft, 4 November 2026](https://webassembly.github.io/spec/js-api/)
does not specify AbstractModuleSource inheritance. Its unparented Module
interface uses [Web IDL's interface-object rules](https://webidl.spec.whatwg.org/#interface-object).
The [ESM integration draft, 13 November 2026](https://webassembly.github.io/esm-integration/js-api/#modules)
explicitly changes both Module prototype chains to AbstractModuleSource.
This round follows the core API; those three tentative assertions remain in
the ESM/proposal group. This is a choice between two drafts, not a realm-sharing
exception. Per-realm constructor/prototype identity is required by either.

ESM integration is not implemented in this round. It needs binary/source-phase
module records, linker dependency/namespace handling and AbstractModuleSource
intrinsics; the existing two passes and 25 failures do not establish support.

### Realm intrinsics

The diagnostic was a real bug: the Core runtime's lazy namespace was per
realm, but the one native facade cached its namespace, ten constructors,
prototypes, methods and three error constructors in three store-wide globals.
Consequently the earlier 120 constructor-realm assertions were vacuous while
the isolation diagnostic was false.

The fix gives the facade a three-field GC array in the Core runtime's existing
realm-value bank. Namespace, constructor array and prototype array are allocated
on first touch in that realm; the existing realm save/load machinery traces
and switches the bank. There is still one native instance, one copy of code,
and one service per store. There is no map retaining every realm or an extra
native instance per realm. Resource/function caches and identity-only brands
stay agent-wide; the brand no longer retains a realm's Module prototype.

GetPrototypeFromConstructor reads the public prototype once. A primitive fallback
finds the corresponding intrinsic in newTarget's realm, initializes that realm's
bank when needed, and restores the running realm on success or language exception.
The single-realm proxy/bound-function unwrap also checks revocation after the
prototype getter. Cloning a Module into an untouched realm initializes the bank
through the private loader, without consulting a replaceable global property;
the loader's Fetch table registration is bounded to one slot per store.

`web-assembly-realms.js` compares all ten constructors/prototypes, namespace
identity, native error inheritance, borrowed cross-realm operations, and fresh
newTarget-realm fallbacks. Node 24's fallback for its older Web IDL constructors
is Object.prototype, and its Tag/Exception fallback is the invoking prototype;
those oracle differences are explicit in the test. The engine follows the
current WPT intrinsic fallback rather than adopting those older behaviors.

Focused validation: the real same-store realm host passes the new regression,
and `proto-from-ctor-realm.html` passes 120/120 with
`HARNESS_REALM_ISOLATED true` (`realm-wpt5/`). A useful intermediate failure
made all 120 fail after isolation became true: the Core saver had assumed the
bank was initialization-only, because its writes live in the native unit.
Adding the bank to `realms::UNIT_WRITTEN` makes the ordinary volatile save keep
its identity across switches. The explicit regression also survives collection.

### Shipping-release confirmation

The corrected release was rebuilt with the requested agent-cargo rustc command
in 6m16s under the unchanged default 4 GiB build cap. Its SHA-256 is
`39f762b4168509bd339ff4ef6a860e00c6dc5c8b706401718bffc96d64b3c6c8`
(`candidate-buffer-final`, source `a7da7ced`). The reference build of squash
`62529cf5` is
`2fc4e0b5b98a0fc5e4811d58e139b4da20ba732f3d792365bcf9f7139eaaa886`.
No own check, build or timing command overlapped another.

The first release confirmation (`imports-final`, `interpreter-final`) ran at
loads 6–7 on this 32-CPU Ryzen 9 7950X. The corrected binary was confirmed
again in a quiet window on CPU 3, with three alternating zero/work repetitions;
recorded loads are 1.71–1.94 for `imports-closed` and 1.36–1.50 for
`calls-closed`. Native arithmetic counters agree exactly with the architectural
traces. The earlier short-window results remain in receipts and are superseded
by the tables below.

A measurement correction matters for tiering: perf counts the whole process,
so zero/work subtraction also subtracts different amounts of JIT warm-up.
One short f64 pair reported only 50 instructions against a 119-instruction
independently traced path. The driver now uses **100 million tiered calls**
instead of two million, retaining two million native calls, 200,000 interpreter
calls and the existing long Node windows. The first tiered samples still show
about one instruction of warm-up subtraction noise; three-sample medians
converge to 130/119/162/182. No implementation improvement is inferred from
those noisy samples. Every sample, count and admission/load condition is kept.

| Callback mode | Signature | Base instructions / ns | Final instructions / ns | Node instructions / ns |
| --- | --- | ---: | ---: | ---: |
| native | i32 | 286.00 / 12.89 | 130.00 / 6.16 | 105.26 / 4.55 |
| native | f64 | 4801.30 / 348.09 | 119.00 / 6.33 | 163.27 / 7.75 |
| native | void | 2842.57 / 227.49 | 162.00 / 7.14 | 75.11 / 4.15 |
| native | externref | 4686.96 / 339.22 | 182.00 / 8.24 | 78.26 / 4.01 |
| 2 | i32 | 285.78 / 12.98 | 130.00 / 6.17 | 105.32 / 4.52 |
| 2 | f64 | 4801.28 / 354.80 | 119.00 / 6.24 | 164.59 / 7.85 |
| 2 | void | 2842.62 / 216.82 | 162.00 / 7.31 | 75.55 / 4.03 |
| 2 | externref | 4687.00 / 343.53 | 181.99 / 7.75 | 78.39 / 4.01 |
| inf | i32 | 1131.93 / 59.45 | 1184.95 / 61.98 | 104.61 / 4.56 |
| inf | f64 | 5471.25 / 391.40 | 1250.31 / 60.08 | 163.29 / 7.74 |
| inf | void | 3411.82 / 259.77 | 937.00 / 48.59 | 74.82 / 4.05 |
| inf | externref | 5248.85 / 370.83 | 1015.98 / 54.58 | 77.89 / 3.97 |

The interpreted integer import remains about 4.7% above the old integer-only
shortcut: its promotion/code/realm guard is still charged on that fallback.
The other three interpreted signatures lose the checked host/vector path and
improve substantially. This remaining cost is measured explicitly.

| Export mode | Signature | Base instructions / ns | Final instructions / ns | Node instructions / ns |
| --- | --- | ---: | ---: | ---: |
| native | i32 | 212.00 / 8.36 | 212.00 / 8.35 | 49.57 / 2.41 |
| native | f64 | 210.00 / 8.31 | 210.00 / 8.27 | 45.13 / 2.41 |
| native | void | 171.00 / 7.78 | 171.00 / 7.60 | 35.58 / 2.53 |
| native | externref | 370.00 / 13.89 | 370.00 / 13.78 | 14.79 / 0.37 |
| 2 | i32 | 211.00 / 8.44 | 211.00 / 8.39 | 49.22 / 2.40 |
| 2 | f64 | 207.98 / 8.53 | 208.00 / 8.44 | 44.92 / 2.46 |
| 2 | void | 169.00 / 7.59 | 169.01 / 7.66 | 36.01 / 2.43 |
| 2 | externref | 368.00 / 13.36 | 368.00 / 13.40 | 14.06 / 0.37 |
| inf | i32 | 1326.19 / 63.71 | 1286.15 / 59.03 | 49.38 / 2.40 |
| inf | f64 | 1541.69 / 75.70 | 1507.63 / 72.64 | 45.11 / 2.40 |
| inf | void | 799.15 / 38.66 | 755.98 / 36.58 | 35.78 / 2.43 |
| inf | externref | 1417.00 / 68.19 | 1374.16 / 62.65 | 14.12 / 0.37 |

Only the interpreter export path was changed. Its full-loop instruction gains
are 3.0%, 2.2%, 5.4% and 3.0%, respectively. They are smaller than the
346-to-306 exact call-bytecode trace because dispatch of the other bytecodes
dominates. No intermediate native-function frame or argument vector exists on
the retained typed path. Native and promoted numeric exports are unchanged.
The before native/promoted rows use the prior round's same-hash executable;
the interpreter before rows use this round's initial same-reference run.

After completing the six priority items, `externref-closed-control` changes only
Node's `--no-turbo-inline-js-wasm-calls`. The default Node identity loop is
14 instructions / 0.37 ns because it inlines the wrapper/body; the non-inlined
control below is the fair boundary comparison.

| Mode | Ferroscript instructions / ns | Node without wrapper inlining instructions / ns |
| --- | ---: | ---: |
| native | 370.00 / 13.92 | 68.00 / 3.83 |
| 2 | 368.00 / 13.81 | 67.71 / 3.82 |

The retained export annotated path above still explains the residual gap:
promoted i32 has 25 loop/parameter instructions, 42 binding/property lookup,
9 numeric checks, 32 live Function/signature/realm/slot guard, 8 slot-cache hit,
6 budget entry, 7 argument expression/conversion, 8 typed ABI/call, 37 pad,
6 author body, 5 restoration/unboxed result and 24 consumer/loop: 209 steps
in that test-profile trace, versus 211 release retired instructions. This
round does not claim a fresh trace for unchanged code. The externref trace's
374 steps include 148 in generic comparison/equality/addition/materialization;
`extern.convert_any` and `any.convert_extern` emitted zero instructions, with
no per-call handle allocation or barrier to remove. Current retired counts
remain 368 promoted / 370 native. A combined immutable-own-property/callee
cache could remove repeated property and Function guards, but needs weak
identity, proxy/getter exclusion and replacement/GC regressions. Along with
more numeric caller/control-flow specialization, that remains approximately
3–7 days of broader caller work. A 90–140 instruction non-inlined numeric
loop remains a target, not a measured result. Compilation configuration and
Winch feasibility are unchanged in this fixed-priority round.

### Round 4 conformance and support

The fetched WPT snapshot remains `daaca7cbc962aa68b2d23528ffc353ea19de7833`.
The sequential full rerun (`wpt-shipping/`, 1,800 s outer timeout, 90 s per file)
uses the original shim and the real same-store realm host. All 1,043 previously
passing core assertions remain passing. The 120 additional passes exercise
separate intrinsic banks with the isolation diagnostic true. This is extra
executed coverage, not a claim that 120 of the former 86 failures disappeared.
There are 1,163 passes, 86 failures, zero pending; four feature-dependent
setups and 18 omitted harness files remain separate from assertion counts.

| Directory | Before pass / fail | After pass / fail | Remaining status |
| --- | ---: | ---: | --- |
| constructor | 347 / 0 | 347 / 0 | Complete tested core cases |
| esm-integration | 0 / 0 | 0 / 0 | 15 files omitted here; proposal module records not implemented |
| exception | 20 / 2 | 20 / 2 | 2 legacy-encoding CompileError limits |
| function | 0 / 16 | 0 / 16 | 16 proposal WebAssembly.Function assertions |
| functions | 0 / 0 | 0 / 0 | 3 HTML entry/incumbent/window.open harness files omitted |
| gc | 0 / 0 | 0 / 0 | 3 author-GC feature-dependent setups |
| global | 145 / 0 | 145 / 0 | Complete tested core cases |
| . | 168 / 0 | 288 / 0 | 120 real realm assertions added; isolation true |
| instance | 142 / 0 | 142 / 0 | Complete tested core cases |
| js-string | 4 / 37 | 4 / 37 | 37 proposal assertions; 1 feature-dependent setup |
| jspi | 1 / 20 | 1 / 20 | 20 proposal suspension assertions |
| memory | 64 / 8 | 64 / 8 | 8 shared-memory assertions; explicit profile limit |
| module | 46 / 3 | 46 / 3 | 3 tentative AbstractModuleSource assertions; follow core draft |
| table | 95 / 0 | 95 / 0 | Complete tested core cases |
| tag | 11 / 0 | 11 / 0 | Complete tested core cases |

The 86 failures are eight shared-memory limits, two legacy-EH limits, three
tentative ESM-inheritance assertions and 73 proposal assertions (Function 16,
js-string 37, JSPI 20). No remaining assertion is classified as a known core
bug hidden by a harness substitution. The three omitted browser function tests
need browsing-context entry/incumbent/window.open semantics, not merely a realm
constructor. The four setups require author GC or js-string proposals. The
proposal ESM diagnostic remains the prior 2 passed / 25 failed; it was not
rewritten to instantiate().

| Surface / feature | Implemented | Limits / remaining work |
| --- | --- | --- |
| Module, Instance, validate | Synchronous compilation/instantiation, reflection, custom sections, imports/exports and error classification | Logical maxima and aggregate Store quotas retained; author GC, memory64, threads restricted |
| Memory | Private memory; fixed and resizable ArrayBuffers, external aliases, growth and detachment, fixed/resizable conversion methods | Shared construction RangeError, missing shared maximum TypeError; shared author modules CompileError; native shared backing/coordinator/quota work estimated one week |
| Table / Global | Constructors, mutation/growth, value conversion, type/reflection methods and logical limits | v128 conversion TypeError; implementation-size limits remain |
| Tag / Exception / JSTag | Modern EH and both JS/Wasm directions, exception identity, traceStack; trap/termination separation | Legacy catch/rethrow/delegate CompileError; typed binary lowering about one week |
| compile / instantiate / streaming | Background compilation, both instantiate overloads, Response/promise/Streams body, MIME/status/server checks | Existing module/code-size/pending-job limits; synchronous Module still pays compilation immediately |
| Realms | Distinct namespace, ten constructors, prototypes, methods and errors; foreign borrowed methods; target-realm fallback, collection, cloning and logical memory-buffer realm provenance | One code/service instance per Store; existing bounded resource caches and the 128 memory-prototype roots have Store lifetime |
| Call adapters | Four measured compiled import shapes use scalar entries; numeric returns stay unboxed; interpreter exports enter typed slots directly | Private numeric callback entries limited to 64 eligible functions per Wasm-using source unit; safe protocol fallback otherwise; interpreted i32 promotion guard still costs 4.7% |
| Older Module-source inheritance / Wasm ESM | Core JS API prototype chain | Proposal binary/source-phase module records, linker dependencies/namespaces and AbstractModuleSource intrinsics; deliberately not implemented |
| js-string / JSPI / WebAssembly.Function | Not implemented in this round | Prior estimates remain: js-string ~2–4 days for builtin linking; JSPI ~1–2 weeks for resumable activations/rooting; Function about one week for typed callable wrappers/reflection |
| Defaults / embedding | Script and Browser on; Test262 off; lazy namespace; supplied Rust host provides service | Custom hosts implement the existing loader/service contract in docs/host-contract.md; no new embedder hook |

The first full library check exposed one additional whole-program integration
bug: the shared `fs_web_lazy_materialize` body still used the removed namespace
global. It produced 13 failures with the same unknown-global diagnostic; the
separate runtime/unit fixtures had not exercised that generation path. The
bank rewrite now includes that loader as well as the facade functions. The
focused compiler-disabled, precompiled whole-artifact test passes after the fix
(`check-whole-fix.log`). The presence assertion now checks a null bank value,
not absence of the Core root. Final rerun results are recorded below.

### Allocation and ownership review

The measured numeric-arithmetic import path allocates no argument vector,
Number box, result box, temporary root or type registration per call; uncommon
ToNumber coercions retain their general helper fallback. Each import owns one
immutable callback global and one cached typed target; promotion changes the
live code guard. A miss creates only a bounded temporary export-name list
(at most three private aliases per each of 64 candidates), retained by no map.
The interpreter typed branch uses existing scratch locals and GC stack maps;
its numeric result uses the existing small-integer/Number representation.

The realm fix adds one nullable Core GC global and one reference slot in each
realm-value record. It allocates its three-reference bank only at native facade
initialization. Namespace, constructor/prototype arrays and methods then belong
to that realm; code, service and identity-only brands stay shared. The public
lazy facade and private intrinsic namespace remain separate in the shared-runtime
path so materialization preserves user overrides/deletions. Collapsing them
would require conditional population and careful early-freeze handling; this
round does not claim that extra cold namespace representation disappeared.
Resource/function caches keep their existing explicit Store lifetime and limits.
There is no new map rooting every realm or extra native instance per realm.
These are allocation/ownership facts; instruction reductions are not presented
as measurements of lower resident memory. The repository gate measures compile
and run RSS separately below.

### Buffer provenance found during the final realm audit

A final original Node/real-realm diagnostic found a further realm bug outside
the fetched assertions: the first lazy `memory.buffer` wrapper used the realm
of a borrowed getter, rather than the memory's logical buffer-creation realm.
Node returns the creation realm's ArrayBuffer prototype initially; a grow
resets the buffer in the grow operation's realm, including before first exposure.
The former implementation happened to match when getter and grow realms agreed.

A memory now keeps one traced prototype root for its logical buffer. Creating
that record does not allocate an ArrayBuffer or compile accessors. Successful
growth updates the logical generation/prototype, including grow(0); a resizable
buffer keeps its existing object/prototype, and an explicit representation
switch uses the converting method's realm. The fresh wrapper gets that captured
prototype through a private non-reflective setter, so cached prototype mutation
is preserved and no user `__proto__` hook runs. All JS-visible memories are
registered for the existing dirty-growth notification; the list is bounded by
the 128-memory quota, and the no-growth path still reads/tests the same flag.
The extra prototype roots have the existing cumulative Store resource lifetime.

`web-assembly-realms.js` now covers borrowed buffer getters, user prototype
mutation, grow(0), unexposed JS growth, unexposed growth through the typed Wasm
entry, and fixed/resizable conversion realms. Its pinned Node oracle and real
same-store host pass. The original 54/54 gate is retained as `gate-final.json`;
checks and a fresh gate are rerun after this additional correctness fix below.

### Final validation after the buffer-realm fix

The final release (`candidate-buffer-final`, source `a7da7ced`, including the
`e3ff36b9` buffer fix) built in 6m16s with the requested release rustc command.
SHA-256: `39f762b4168509bd339ff4ef6a860e00c6dc5c8b706401718bffc96d64b3c6c8`.
The before/after counter tables above are confirmed with this exact binary in
`imports-closed`, `calls-closed` and `externref-closed-control`; earlier receipts
are preserved. `wpt-closed` reproduces the per-directory table above, including
120/120 real realm assertions and the isolation diagnostic true. The expanded
Node/real-realm regression also covers logical buffer provenance through the
typed entry. All checks ran serially in foreground, memory-capped scopes with
explicit timeouts. The wrapper's 4 GiB build cap was never raised. No Test262,
stash, push, process-name/group signal or unit/cgroup kill was used.

| Check | Final result | Timeout / local receipt under target/web-assembly-round4/ |
| --- | --- | --- |
| Original fixtures, native / threshold 2 / infinity | 117/117 passed, 39 per mode; pinned Node stdout | 2,400 s outer / 180 s each; fixtures-closed.log |
| Real-realm expanded fixture | Passed against Node oracle; typed grow, collection, cloning, revocation and buffer provenance | 180 s; buffer-realm-typed-fixture.log |
| Library | 578 passed, 0 failed, 28 ignored | 1,800 s; check-lib-buffer.log; 133.17 s run |
| Final expanded realm library fixture | Passed with latest two-argument typed grow case | 300 s; check-realm-final.log |
| JS regressions, default and unoptimized | 1,730 passed, 0 failed | 3,000 s; check-js-buffer.log |
| CLI | 27 passed, 0 failed | 1,800 s; check-cli-buffer.log; 58.77 s run |
| Exact interpreter corpus, threshold 2 | 1,730 cases, 131,267 entries, 9,138 compilations, 0 failures | 3,000 s; check-corpus-2-buffer.log; 452.66 s run |
| Exact interpreter corpus, infinity | 1,730 cases, 26,689,937 entries, 0 compilations/failures | 3,000 s; check-corpus-inf-buffer.log; 89.51 s run |
| wasm/jsapi, per-directory table above | 1,163 passed / 86 feature/proposal failures / 0 pending; 4 feature setups, 18 omitted harness files | 1,800 s outer / 90 s each; wpt-closed.log |
| Unmodified repository gate | 54/54 metrics pass, exit 0 | 2,400 s; gate-buffer-final.log / .json |
| Repository policy / whitespace | agents.py exits 0; whitespace clean; fetched/rebased onto origin/main 62529cf5, already up to date | 300 s; check-agents-final.log; git diff --check |

The gate uses CPU mask 2,3, five timed score runs, two instruction repetitions
and three compiles, alternating candidate and reference. Its initial load was
1.31 / 2.78 / 4.70 (one/five/fifteen minutes). Reference is the release build of the branch base `62529cf5`, SHA-256
`2fc4e0b5b98a0fc5e4811d58e139b4da20ba732f3d792365bcf9f7139eaaa886`.
All seven output SHA-256 hashes and sizes are identical, including the minimal
program at 1,040,632 bytes. Thus ordinary standalone output carries no group
cost. The largest retired workload instruction increase is crypto +0.01202%;
all instruction, score, compile, output, fault, RSS and scaling budgets pass.

Every gate comparison follows (fractional medians retained; change is candidate
relative to reference). These are measurements, including RSS, rather than an
inference from allocation counts.

| Metric | Reference | Candidate | Change | Result |
| --- | ---: | ---: | ---: | --- |
| string-append.scaling | 4 | 4.001561 | +0.03903% | pass |
| minimal.compile_seconds | 0.249908 | 0.252761 | +1.14162% | pass |
| minimal.compile_instructions | 2,178,716,659 | 2,174,903,263 | -0.17503% | pass |
| minimal.wasm_bytes | 1,040,632 | 1,040,632 | +0.00000% | pass |
| minimal.compile_page_faults | 21,044 | 21,020 | -0.11405% | pass |
| minimal.compile_peak_rss_kib | 115,520 | 115,780 | +0.22507% | pass |
| raytrace.instructions | 859,924,258.5 | 859,903,271.5 | -0.00244% | pass |
| raytrace.score | 6,854 | 6,854 | +0.00000% | pass |
| raytrace.compile_seconds | 0.312989 | 0.302864 | -3.23494% | pass |
| raytrace.compile_instructions | 2,815,139,757 | 2,788,256,160 | -0.95496% | pass |
| raytrace.wasm_bytes | 1,586,895 | 1,586,895 | +0.00000% | pass |
| raytrace.compile_page_faults | 19,859 | 19,554 | -1.53583% | pass |
| raytrace.compile_peak_rss_kib | 109,692 | 109,064 | -0.57251% | pass |
| raytrace.run_peak_rss_kib | 26,804 | 27,068 | +0.98493% | pass |
| richards.instructions | 657,442,647 | 657,432,682 | -0.00152% | pass |
| richards.score | 3,509 | 3,513 | +0.11399% | pass |
| richards.compile_seconds | 0.3024 | 0.303521 | +0.37070% | pass |
| richards.compile_instructions | 2,686,914,971 | 2,661,624,528 | -0.94124% | pass |
| richards.wasm_bytes | 1,550,691 | 1,550,691 | +0.00000% | pass |
| richards.compile_page_faults | 18,561 | 18,635 | +0.39869% | pass |
| richards.compile_peak_rss_kib | 104,932 | 104,896 | -0.03431% | pass |
| richards.run_peak_rss_kib | 24,244 | 24,708 | +1.91388% | pass |
| navier-stokes.instructions | 1,603,151,555 | 1,603,130,479 | -0.00131% | pass |
| navier-stokes.score | 7,471 | 7,531 | +0.80311% | pass |
| navier-stokes.compile_seconds | 0.312247 | 0.309462 | -0.89192% | pass |
| navier-stokes.compile_instructions | 2,714,543,021 | 2,689,010,120 | -0.94060% | pass |
| navier-stokes.wasm_bytes | 1,551,339 | 1,551,339 | +0.00000% | pass |
| navier-stokes.compile_page_faults | 18,802 | 18,669 | -0.70737% | pass |
| navier-stokes.compile_peak_rss_kib | 105,992 | 106,128 | +0.12831% | pass |
| navier-stokes.run_peak_rss_kib | 25,148 | 25,496 | +1.38381% | pass |
| deltablue.instructions | 840,329,969.5 | 840,325,480.5 | -0.00053% | pass |
| deltablue.score | 3,441 | 3,425 | -0.46498% | pass |
| deltablue.compile_seconds | 0.320199 | 0.321022 | +0.25703% | pass |
| deltablue.compile_instructions | 2,768,095,066 | 2,742,097,873 | -0.93917% | pass |
| deltablue.wasm_bytes | 1,573,274 | 1,573,274 | +0.00000% | pass |
| deltablue.compile_page_faults | 19,471 | 19,528 | +0.29274% | pass |
| deltablue.compile_peak_rss_kib | 109,220 | 109,756 | +0.49075% | pass |
| deltablue.run_peak_rss_kib | 28,168 | 26,892 | -4.52996% | pass |
| splay.instructions | 643,478,750.5 | 643,474,147 | -0.00072% | pass |
| splay.score | 8,043 | 7,994 | -0.60923% | pass |
| splay.compile_seconds | 0.298556 | 0.294238 | -1.44629% | pass |
| splay.compile_instructions | 2,582,305,050 | 2,556,921,879 | -0.98297% | pass |
| splay.wasm_bytes | 1,112,577 | 1,112,577 | +0.00000% | pass |
| splay.compile_page_faults | 18,211 | 18,154 | -0.31300% | pass |
| splay.compile_peak_rss_kib | 104,812 | 105,016 | +0.19463% | pass |
| splay.run_peak_rss_kib | 263,472 | 264,308 | +0.31730% | pass |
| crypto.instructions | 772,828,274.5 | 772,921,140.5 | +0.01202% | pass |
| crypto.score | 4,001 | 3,997 | -0.09998% | pass |
| crypto.compile_seconds | 0.3569 | 0.35356 | -0.93584% | pass |
| crypto.compile_instructions | 3,132,771,167 | 3,103,627,702 | -0.93028% | pass |
| crypto.wasm_bytes | 1,684,801 | 1,684,801 | +0.00000% | pass |
| crypto.compile_page_faults | 21,468 | 21,526 | +0.27017% | pass |
| crypto.compile_peak_rss_kib | 115,912 | 115,640 | -0.23466% | pass |
| crypto.run_peak_rss_kib | 25,088 | 25,172 | +0.33482% | pass |

Final limits remain 8 MiB author bytes; 256 instances; 128 memories/tables;
4,096 pages per memory and 8,192 pages total; 100,000 table entries; 10,000
functions/globals/tags; 16 pending compiles per Store and 32 process-wide.
Native text is bounded by min(64 KiB + 16 times input bytes, 64 MiB), with
16 MiB per-function text limit. Native Store allocations/accounting and bounded
resource caches have Store lifetime; the extra logical-buffer prototype roots
are bounded by the same memory quota. No disk cache of arbitrary author modules
was added. Shared memory and legacy EH are engineering limits described above,
not architectural impossibility claims. The proposal APIs remain out of scope.

## Round 5: complete-suite audit and additional interface surface

This round starts at `90d16e2b` on `agent/web-wasm-5`. The current [JavaScript
interface editor's draft (4 November 2026)](https://webassembly.github.io/spec/js-api/)
includes string builtins and exported GC objects. They are not dismissed as
proposal-only APIs. The [source-phase draft](https://tc39.es/proposal-source-phase-imports/)
specifies the abstract module-source inheritance implemented here. Node 24.16.0
already has that inheritance. Its typed-function constructor needs
`--experimental-wasm-type-reflection`; its `length` is 1, whereas these WPTs
require 2 (Ferroscript follows the tests). JSPI needs Node's
`--experimental-wasm-jspi` flag.

### First surface checkpoint

The exact fetched suite remains under `target/web-assembly-wpt`, unchanged.
`target/web-assembly-round5/wpt-surface/{results,summary}.json` records **1,217
passed, 32 failed**, four feature-dependent setup failures and eighteen omitted
HTML/ESM files. This is +54 passes and -54 assertion failures from 1,163/86:
string constants/import reflection +37, Function +16, module-source +3, and two
newly exposed stale-IDL conflicts (-2). The per-directory final table below will
include the subsequent checkpoints rather than conceal these setup failures.

Implemented at this checkpoint:

- Compile options on Module/validate/compile/both instantiate overloads and both
  streaming APIs; imported immutable string globals; builtin import filtering.
  Options are snapshotted before asynchronous compilation, with original bytes
  copied before options getters run. Descriptor conversion retains exceptions
  and iterator closing. Default options have no extra metadata allocation.
- Eleven non-array string operations: cast, test, fromCharCode, fromCodePoint,
  charCodeAt, codePointAt, length, concat, substring, equals and compare. They
  retain native string references; operations use the existing rope/slice/code
  unit implementation, not UTF-8 conversions in Rust. Bad inputs trap, including
  a non-string compared with null. The two GC-array operations remain rejected.
- WebAssembly.Function construction, numeric/BigInt/reference signatures,
  non-constructible callable wrappers, type() copies, table/import/export
  identity, quotas and host compilation policy. The existing import adapters are
  reused; no independent JavaScript call implementation was added.
- Per-realm AbstractModuleSource constructor/prototype and branded
  Symbol.toStringTag getter, without a global AbstractModuleSource binding.
  Per-realm typed-function constructors/prototypes use the existing realm bank.
- Non-nullable externref conversion and a checked fallback instead of incorrectly
  entering the nullable-only scalar slot.

Original regressions are `web-assembly-string-builtins.js`,
`web-assembly-function-reflection.js`, `web-assembly-module-source.js` and the
extended `web-assembly-realms.js`. Their encoders directly emit standard binary
sections/opcodes. Node goldens use the pinned Node, with the type-reflection
flag for the typed-function fixture. No external assembler or suite code is
committed.

The two root-directory failures are contradictory expectations in this fetched
suite: `module/moduleSource.tentative.any.js` requires Module to inherit from
AbstractModuleSource and Module.prototype from its prototype; idlharness's old
IDL requires Function.prototype and Object.prototype respectively. Node 24
reproduces those same two failures (`target/web-assembly-round5/node-idl3`:
83/8, with six additional Node surface gaps). Passing both expectations in one
configuration is impossible. The runner now executes Node's non-module tests
as global scripts, rather than CommonJS modules, and exposes UMD WebIDL2 on the
global object; the initial Node IDL setup failure was ours and is fixed. Failure
logs include stacks, without changing assertion counts or suite files.

### Legacy encoding and string-call checkpoint

`wpt-legacy` records **1,219 passed / 30 failed**, with the exception directory
now **22/0**. Original validation accepts legacy try/catch/rethrow for a bounded
lowering to current try_table/catch_ref/throw_ref. Added blocks remap every
branch and saved exception locals preserve identity and stack. Both the source
and lowered module are validated. Limits: 64 nested legacy tries, 256 handlers
per try, 50,000 locals, 10,000 total generated types, 8 MiB each of generated
metadata/code/module; native text still uses the *original* input's 16x ceiling.
Delegate and mixed old/new exception control in one legacy function remain
CompileError cases; unrelated functions using current try_table are preserved.
The original Node-checked regression covers br/br_if/br_table, branches to the
try itself, typed block parameters, nested catches/rethrows, collection while
an exception lives in a catch local, traps and async compilation.

The first fixture sweep passed 126/129: its only failures were the three modes
of the old boundary fixture that deliberately expected non-nullable externrefs
to be rejected. That obsolete expectation was updated to Node's successful
conversion and null rejection, and the updated fixture passes all three modes.
All other fixtures, including the new legacy/Function/string cases, passed in
native, threshold-2 and infinity modes.

String builtin calls now use bounded per-signature cached Wasm modules importing
the runtime's typed string helper. There is no Rust call trampoline, argument
vector, temporary numeric box, per-call type registration or host rooting.
Reference arguments/results stay on the common GC heap. Cache keys include all
reference nullabilities (at most eight signatures per builtin); each instance's
two functions and the cached native image are charged. The no-options path
keeps an empty bindings vector, and singleton builtin lists allocate no set.
String constants copy once to immutable native UTF-16 storage at instantiation.
Typed-function signature iterators coerce and close in iteration order, with
1,000 parameters/results and charged host metadata. Streaming snapshots options
at entry rather than retaining a mutable options dictionary until body arrival.

### Author GC: isolation, identity and collection

Author GC is enabled with the copying, compacting and generational collectors.
This is an engine-owned compilation mode, not an author-selectable Wasm flag.
The serialized module format version changed, so old compiler artifacts cannot
be read with the new metadata/layout ABI. Ordinary runtime modules keep their
existing layouts and type registry domain.

A second hash-consing domain contains recursion groups with author structs or
arrays. Two author modules still agree on structural types; those groups never
canonicalize with a structurally identical runtime group. Function-only groups
retain the ordinary domain so numeric import/export signatures are unchanged.
Function groups mentioning author types are distinct through their canonical
references. Scalar slots are used only for standalone final function signatures;
other signatures take the checked general call path. This is necessary because
matching parameter lists alone do not imply equal recursive function types.

Every author struct has one appended, private traced reference; every author
array has one private reference before its elements (after the unchanged length
word). Public struct field offsets stay unchanged. Compiler and host allocators
initialize this edge to null. The wrapper is an empty, non-extensible object with
null prototype; a private Proxy handler throws on mutation, including non-strict
assignment/deletion, defineProperty, setPrototypeOf and preventExtensions.
The author object caches that wrapper in its private edge. The wrapper's private
target points back to the author object. These are ordinary traced edges, so an
unreachable wrapper/object cycle is collectible and no Rust root cache retains
one wrapper per object. Existing wrappers preserve identity across collections,
modules, globals, tables, WeakMaps and repeated exports. Each new author object
costs one private 4-byte GC edge plus alignment; the JS wrapper/handler is lazy.

A JavaScript object/string/BigInt internalized as anyref must *not* become an
eqref merely because Ferroscript implements it with a GC struct. Reference
conversion instructions in author bodies are rewritten to two private, bounded
host imports. A JS null maps to GC null; an integer in [-2^30, 2^30) except -0
maps to i31; an opaque author wrapper unwraps to its author reference. Other JS
values map to a private host-reference box outside the eqref hierarchy. Its
payload is a collector-traced JS reference, not a Rust-owned root. Externalizing
unwraps this box, preserving the original JS identity (including undefined,
negative zero, symbols and thrown JS values). Ordinary externref arguments that
never use internal-reference conversion retain the existing direct path.

The final traced boxes use VMGcKind::AnyRef, outside eqref, with an inline
trace bitmap. They have no Rust externref data. Ordinary externref copying and
data access therefore need no new box checks. AnyRef type queries recognize
this abstract host-value kind. Author arrays use out-of-line trace
information for their private edge and their reference elements; ordinary arrays
retain the old inline path. Compacting and generational tracing use the same
layout metadata. Setting an old object's wrapper applies the full write barrier.
The collector tests cover all three collectors, young edges in old objects,
traced host boxes, packed array operations, runtime/author cast separation and
collection of private wrapper cycles. The JS regression uses original opcode
encoders and forces collection while references cross calls.

GC conversion instructions inside constant expressions still fail with
CompileError: an initializer cannot call the private bridge. Mixed legacy-EH/GC
lowering is also not supported yet. DRC does not support these traced host boxes
or layouts and rejects author GC rather than exposing raw runtime objects.

The GC checkpoint (`wpt-gc`) is **1,260 passed / 30 failed**, with all four
feature-dependent setups now executing successfully. GC is 36/0 and js-string
46/0. The new array regression also covers nonzero start/end offsets: the
current draft and Node use an end offset, although this fetched WPT's polyfill
names it a count and exercises it only at zero. Validation rejects nullable
string results and non-null string parameters like Node, and requires standalone
final builtin function/array types. Packed i16 transfers use bounded bulk copies
(maximum 8 Mi UTF-16 units), never per-element host calls. The final path below
removes the initial Rust temporary and copies GC storage directly.
The non-array operations still operate on native string references. Compilation
admission additionally charges a conservative retained metadata estimate (four
input bytes per byte plus 256/type, 64/field and 256/function) to the host's
runtime budget; the existing input, count, native text and store quotas remain.

### Shared memory decision (eight assertions remain)

This round does **not** enable a constructor that merely returns a SAB and then
breaks atomics or budgets. Shared construction still throws RangeError before
allocation; shared-memory/threads author modules fail validation/compilation.
This is an implementation gap, not a limitation of Wasm GC or same-Store memory
aliasing. Wasmtime supports GC and shared linear memories together; the existing
`shared_memory` integration test demonstrates that.

The exact missing pieces are:

1. `SharedArrayBufferRecord` currently addresses a block in the agent cluster's
   **one** shared memory. Its accessor/copy functions are runtime-global. A
   Wasm memory is an independent allocation at byte zero and has no cluster
   header before it. Exposing it needs a per-backing accessor (including bulk
   copy), a block lifetime owner, and lengths read from its Wasmtime allocation.
   A fixed SAB object must retain its old length after growth; a new object sees
   the new length. Growable SAB views need a live backing-length query.
2. JS Atomics use `Cluster.waiters`, a FIFO shared by wait and waitAsync;
   Wasmtime's native atomic wait/notify use `SharedMemory`'s separate ParkingSpot.
   Sharing bytes alone does not join these queues. The compiler's wait/notify
   libcalls or SharedMemory's wait backend need a pluggable common waiter list,
   keyed by backing identity and address, including atomic check/enqueue.
3. A native `memory.atomic.wait32/64` libcall currently blocks in ParkingSpot,
   without polling Store fuel/epoch cancellation. A zero/infinite timeout can
   therefore prevent an embedder's interruption budget from stopping the call.
   The unified backend needs cancellable waits, [[CanBlock]] (including the
   window agent), teardown wakeup and waitAsync settlement/removal.
4. SharedMemory growth is not the local-memory Store limiter path. Allocation,
   growth, logical maximum checks and cumulative Store quotas need reservation
   and rollback around SharedMemory operations, including growth from author
   instructions. New views must not double-charge existing bytes.

Sources: `docs/atomics.md`, `src/shared_memory.rs` (Cluster, Block, ACCESSOR),
SharedArrayBufferRecord/fs_shared_op in `vendor/jawsm/src/wasm.rs`,
`vendor/wasmtime/src/runtime/vm/libcalls.rs` memory_atomic_wait32/64 and
`vendor/wasmtime/src/runtime/vm/memory/shared_memory.rs` (ParkingSpot). These
changes are feasible but were not built in this round (roughly 4–7 days with
cross-agent wait/cancellation tests). Copying shared bytes into an external
ArrayBuffer, or silently accepting shared memory while rejecting only waits,
is not a sound substitute for the requested interface.

### JSPI decision (twenty assertions remain)

Suspending/promising remain absent. This is not dismissed as a proposal status
issue. Node 24 exposes them with its JSPI flag; the requested behavior is in
scope. A Promise wrapper around a synchronous export cannot preserve suspended
Wasm locals/handlers or implement rejection/resumption and SuspendError.

There are two plausible enabling routes in this vendor, neither is wired into
the service:

- `Func::call_async`/host async calls use fibers. The Cargo `async` feature is
  currently absent. Its future borrows the Store mutably while pending; retaining
  that future prevents using the same Store to execute the JS jobs that settle
  the awaited promise. The dedicated guest execution stack also cannot simply
  be reused underneath a suspended activation. The smallest host-fiber change
  would be an owned suspended-call handle whose inactive stack/root registration
  survives between turns without borrowing the Store, plus explicit resume and
  cancellation on that Store. It must forbid suspension across arbitrary JS
  frames and preserve call-depth/exception state independently per activation.
- Guest continuation instructions are implemented by Cranelift on x86-64 Unix.
  `stack-switching` is a separate disabled Cargo feature; Config's feature is
  off. Enabling it currently forbids compiler inlining engine-wide, so it is not
  a free author-only option in this Engine. An author-only compiler strategy or
  compatible per-module switch setting, private resume/suspend adapters and
  rooted continuation handles could implement JSPI without a live Rust borrow.
  The vendor already traces suspended continuation frames and payload GC slots
  (`StoreOpaque::trace_wasm_continuation_roots`), including moving collectors;
  lack of *any* suspended-stack tracing is not the obstacle. Public `ContRef` is
  an empty/unimplemented host value type. Continuation allocation/retention,
  jobs, cancellation, teardown, re-entry and the global JS depth state still
  need an owned activation service and limits.

Sources: `runtime/func.rs` call_async/vmctx_async, `runtime/fiber.rs`,
`runtime/vm/stack_switching.rs`, `runtime/store/gc.rs`, `runtime/values.rs`,
Config::wasm_stack_switching and Config's inlining check. No claim is made that
JSPI is fundamentally impossible in this architecture. The missing resumable
activation service is substantial (about 1–2 weeks), and remains unimplemented.

### ESM and browser harness decision

All fifteen ESM drivers can be executed with `--include-esm`; assertions run
against the actual loader, not imports rewritten to instantiate(). The shim now
publishes its testharness functions globally for imported fixture modules, as a
browser harness does. The loader currently accepts only JavaScript/JSON/text
kinds and ModuleAnswer::Ready's String source. A binary `Wasm(Arc<[u8]>)` answer,
source/evaluation phase on module requests, and cached Wasm module records are
needed. Link/instantiate must resolve imports through the same graph; namespaces
need live global bindings (including v128 TDZ), namespaceInstance identity,
reserved-name validation and JS/Wasm cyclic linking. Compiling a wrapper script
that snapshots Instance.exports would conceal these requirements. None of that
module-record implementation is added here (roughly 1–2 weeks).

The three remaining HTML files require real browsing-context entry/incumbent
settings, window.open navigation, nested frames and postMessage source identity.
A headless realm is not a browsing context; fabricating these DOM results in the
shim would not test Ferroscript. Their filenames and blocked assertions are
recorded separately from assertion failures. Constructor-realm HTML already
runs through the real same-Store realm host and remains covered.

### Complete-suite checkpoint by directory

All counts are original WPT assertions, without expectation changes or suite edits. The final ESM-inclusive receipt below supersedes the fifteen omitted ESM drivers in this checkpoint.

| Directory | Passed | Failed | Setup failures | Omitted | Remaining reason |
|---|---:|---:|---:|---:|---|
| constructor | 347 | 0 | 0 | 0 | Passing. |
| esm-integration | 0 | 0 | 0 | 15 | Fifteen actual-loader drivers run separately with --include-esm. |
| exception | 22 | 0 | 0 | 0 | Passing. |
| function | 16 | 0 | 0 | 0 | Passing. |
| functions | 0 | 0 | 0 | 3 | Three HTML browsing-context tests require entry/incumbent settings and DOM navigation/messages. |
| gc | 36 | 0 | 0 | 0 | Passing. |
| global | 145 | 0 | 0 | 0 | Passing. |
| . | 286 | 2 | 0 | 0 | Two stale IDL assertions contradict moduleSource inheritance (Node also fails them). |
| instance | 142 | 0 | 0 | 0 | Passing. |
| js-string | 46 | 0 | 0 | 0 | Passing. |
| jspi | 1 | 20 | 0 | 0 | Twenty assertions require a resumable activation service. |
| memory | 64 | 8 | 0 | 0 | Eight shared-memory assertions; construction remains rejected for the backing/wait/quota reasons above. |
| module | 49 | 0 | 0 | 0 | Passing. |
| table | 95 | 0 | 0 | 0 | Passing. |
| tag | 11 | 0 | 0 | 0 | Passing. |

There are no remaining feature-dependent GC/string setups, timeouts, or pending assertions in this checkpoint. The original library collector test covers three collectors, reference-array elements as well as packed elements, actual minor collections and collectible identity cycles.

The final GC isolation check also warms the native/pre-translation cache with
an ordinary-layout module before compiling identical public types and bodies in
the author domain. Both cache key forms include the layout-domain bit; identical
Wasm bytes cannot reuse the other domain's array/struct allocation code. Numeric
modules without GC types retain their ordinary domain and cache keys. The test
passes with all three tracing collectors. The focused host-service run passed
14/14 tests, including cross-realm opaque-object mutation errors, fuel/epoch
termination, quotas, collectible exception cycles and namespace laziness.

The final path avoids the initial Rust Vec plus GC-byte-array bridge for packed
strings. A checked, allocation-free heap-range copy transfers i16 storage
directly between the isolated author array and runtime StringChars; primitive
elements need no write barrier. From-array allocates only the final immutable
string storage. Into-array borrows an existing flat UTF-16 backing, or allocates
one bounded widening/materialization buffer for Latin-1/static/view strings.
The limit stays 8 Mi UTF-16 units; there is no 16 MiB Rust temporary. The
collector test checks overlapping copies and serialization of the author-layout
flag. Missing values in exported GC tables now use null defaults, while an
explicit undefined still undergoes the table's actual reference conversion.

GC table/global wrappers recognize the whole function-reference hierarchy,
including concrete function types and nofunc. Missing GC-table values get the
Core null default; non-nullable externref tables reject a missing value while
still accepting an explicit undefined. Reflection now names abstract GC types
and concrete `(ref [null] index)` types instead of incorrectly reporting them as
externref. The cold lookup reads the module's original type-index map, never
engine-global type IDs; aliases use the first matching local index. Module
contexts for imported host callbacks and GC resources are materialized only
for concrete references, charged at 96 bytes per entry, and bounded by the
existing cumulative function/global/table/tag quotas. They hold no JS roots.
Numeric modules skip the imported-callback scan. The author type-consing map
itself is now optional, avoiding a second hasher's initialization when author
GC is unused. These changes add no checks to numeric export-call loops.

### Realm-policy integration

The branch rebased onto `d0023457` (realm-policy on main). The one rebase conflict
was the extracted import helper adjoining the moved synchronous compilation
policy check. All three compilation paths, including the new Function
constructor, query `allow_web_assembly(realm)` with the executing callee's key.
The existing policy test's prototype oracle now follows AbstractModuleSource
before Function.prototype. Its new JS regression checks typed construction,
foreign new.target, bound and proxy constructors under both policy directions.
The opaque GC wrapper handler is agent state, not a per-realm brand; a regression
passes GC objects to concrete-reference exports across real realms and checks
mutation errors from both realms. Realm-policy documentation now describes GC
isolation instead of relying on the superseded GC rejection profile.

The first full library run after rebasing passed 585 tests and found one stale
fixture expecting serialized ABI 4/5. That test now expects 6/7 and still mutates
the version back by two to prove old artifacts are rejected. The namespace
codec also checks its 16 MiB byte ceiling before allocating a Rust copy, charges
its bounded native temporary capacity, and decodes UTF-16 directly to String
without an intermediate u16 vector. Final check receipts below supersede this
first run.

### Implemented surface and limits (authoritative round-5 table)

| Surface | Status | Limits / remaining work |
|---|---|---|
| Module/Instance, validate, numeric/BigInt calls, imports/exports | Implemented | 8 MiB input; 10,000 functions/types, 100,000 type fields; private compiler names remain reserved. |
| Module exports/imports/customSections | Implemented | Builtin/constant/private bridge imports are hidden; original custom bytes are retained. |
| compile/instantiate and streaming variants | Implemented | Background compilation; both overloads/options; built-in Response/Streams; MIME/status policy. No JSPI suspension of executing exports. |
| js-string and importedStringConstants | All 13 builtins implemented; 46/0 | Array transfers limited to 8 Mi UTF-16 units. Namespace encoding limited to 16 MiB, checked before Rust copying. |
| WebAssembly.Function and resource type() | Implemented; Function 16/0 | Seven descriptor value types; GC reflection includes abstract names and module-local concrete labels (first canonical local alias). Node's constructor length differs from WPT. |
| AbstractModuleSource inheritance/tag getter | Implemented per realm; module 49/0 | Follows source-phase draft. Two stale core IDL assertions contradict this inheritance. |
| Private Memory, Table, Global APIs | Implemented | Logical limits, growth, fixed/resizable memory views and Store limiter integration. 4,096 pages and 100,000 table entries cumulatively; 128 memories/tables. |
| Shared Memory/SAB/threads | Not implemented; 8 memory failures | Constructor rejects before allocation; author threads modules reject. Per-backing accessors, common wait queues, cancellable waits, CanBlock and growth quotas are missing. |
| Tag/Exception/JSTag, modern EH | Implemented | JS exception identity preserved; traps remain outside author catches; fuel/epoch remain host termination. |
| Legacy EH | WPT 22/0 | Bounded try/catch/rethrow lowering; delegate and mixed legacy/GC lowering remain CompileError limits. |
| Author GC/typed references | Implemented; GC 36/0; all 3 setups run | Copying/compacting/generational collectors; separate canonical domain; traced boxes and opaque wrappers. Constant-expression reference conversions remain CompileError; DRC author GC remains rejected. |
| SIMD/tail calls/multi-memory | Implemented for author code | v128 cannot cross JS directly. Memory64, continuation types and shared-GC proposals remain rejected. |
| JSPI | Implemented on the owned continuation backend | Suspending imports, promising exports, SuspendError and reaction-owned stacks. See [wasm-jspi.md](wasm-jspi.md) for limits. |
| Wasm ESM and source-phase imports | Implemented; 35/0 | Host-declared binary answers, both import phases, cyclic JS/Wasm graphs, live globals, namespaceInstance and v128 TDZ. [Loader, policy, bounds and receipt](wasm-esm.md). |
| Browser entry/incumbent settings tests | 3 HTML files / 5 assertions unexecuted | Require a real browsing-context/navigation/postMessage host. Headless realms cannot substitute for it. |
| Defaults and policy | Script/Browser on; Test262 off | Lazy namespace; Rust HostLayer owns the service. Custom hosts implement the internal lazy contract or disable the option. Compilation uses allow_web_assembly(realm). |
| Code, instances and retained native resources | Bounded/accounted | Native text <= min(64 KiB + 16×input, 64 MiB), <=16 MiB/function; 256 instances; 10,000 globals/tags/functions; depth 64; additional embedding budgets apply. |

The three collectors share one Store heap with the JS runtime. GC object
wrappers add one private 4-byte traced edge plus alignment; the wrapper and
handler materialize on demand. Unreachable wrapper cycles are collectible;
there is no permanent Rust GC-root cache. Wasmtime's retained definitions and
resource/context bookkeeping still have Store lifetime and cumulative quotas.
Packed string copies have a bounded host frame and type/range checks per
transfer; no per-element host calls or Rust byte-vector bridge remain. This is
an allocation/copy count statement, not a claim that resident memory fell by the
same amount. The performance receipts below report measured process behavior.

The full suite is **not complete**: shared memory, JSPI and Wasm module records
remain implementation gaps, and the stale IDL expectations require an upstream
test/spec alignment. The architecture supports routes to the missing features;
this report does not claim they are fundamentally impossible.

### Final complete-suite conformance receipt

Final source `70d7d182`, receipt `target/web-assembly-round5/wpt-final/`. WPT snapshot `daaca7cbc962aa68b2d23528ffc353ea19de7833`, unchanged under target/. The ESM-inclusive run executes every driver the headless host can run. Counts below are assertions, with setup failures and omitted files separate.

| Directory | Passed | Failed | Setup failures | Omitted files | Remaining reason |
|---|---:|---:|---:|---:|---|
| constructor | 347 | 0 | 0 | 0 | Passing. |
| esm-integration | 2 | 25 | 3 | 0 | Binary/source-phase module records and linking are unimplemented; 8 assertions remain behind 3 failed setups. |
| exception | 22 | 0 | 0 | 0 | Passing. |
| function | 16 | 0 | 0 | 0 | Passing. |
| functions | 0 | 0 | 0 | 3 | 3 browsing-context HTML files (5 assertions) need a real DOM/navigation/message host. |
| gc | 36 | 0 | 0 | 0 | Passing. |
| global | 145 | 0 | 0 | 0 | Passing. |
| . | 286 | 2 | 0 | 0 | Two old IDL prototype assertions conflict with the required ModuleSource chain. |
| instance | 142 | 0 | 0 | 0 | Passing. |
| js-string | 46 | 0 | 0 | 0 | Passing. |
| jspi | 1 | 20 | 0 | 0 | Owned suspended/resumable activations are unimplemented. |
| memory | 64 | 8 | 0 | 0 | Shared backing/wait integration, cancellable native waits and quotas remain unimplemented. |
| module | 49 | 0 | 0 | 0 | Passing. |
| table | 95 | 0 | 0 | 0 | Passing. |
| tag | 11 | 0 | 0 | 0 | Passing. |

**Total: 1262 passed, 55 failed; 3 source-phase setups failed, 3 browser HTML files omitted, no pending assertions or timeouts.** The core run excluding ESM remains 1,260/30. No counts are converted from failures to skips.

The flagged Node 24 oracle is 21/0 for JSPI and 30/5 for ESM, with all source-phase drivers executing. Its five ESM failures are two live mutable-global assertions, two namespaceInstance assertions and v128 TDZ behavior. Node also reproduces the two contradictory old IDL parents. These results establish scope, not an excuse for Ferroscript gaps.

| Remaining failing assertion | Reason |
|---|---|
| esm-integration/exports.tentative.any.js #1 | Binary/source-phase module records and linking are unimplemented; 8 assertions remain behind 3 failed setups. |
| esm-integration/global-exports-live-bindings.tentative.any.js #1 | Binary/source-phase module records and linking are unimplemented; 8 assertions remain behind 3 failed setups. |
| esm-integration/global-exports-live-bindings.tentative.any.js #2 | Binary/source-phase module records and linking are unimplemented; 8 assertions remain behind 3 failed setups. |
| esm-integration/global-exports.tentative.any.js #1 | Binary/source-phase module records and linking are unimplemented; 8 assertions remain behind 3 failed setups. |
| esm-integration/global-exports.tentative.any.js #2 | Binary/source-phase module records and linking are unimplemented; 8 assertions remain behind 3 failed setups. |
| esm-integration/global-exports.tentative.any.js #3 | Binary/source-phase module records and linking are unimplemented; 8 assertions remain behind 3 failed setups. |
| esm-integration/global-exports.tentative.any.js #4 | Binary/source-phase module records and linking are unimplemented; 8 assertions remain behind 3 failed setups. |
| esm-integration/global-exports.tentative.any.js #5 | Binary/source-phase module records and linking are unimplemented; 8 assertions remain behind 3 failed setups. |
| esm-integration/js-wasm-cycle.tentative.any.js #1 | Binary/source-phase module records and linking are unimplemented; 8 assertions remain behind 3 failed setups. |
| esm-integration/mutable-global-sharing.tentative.any.js #1 | Binary/source-phase module records and linking are unimplemented; 8 assertions remain behind 3 failed setups. |
| esm-integration/mutable-global-sharing.tentative.any.js #2 | Binary/source-phase module records and linking are unimplemented; 8 assertions remain behind 3 failed setups. |
| esm-integration/mutable-global-sharing.tentative.any.js #3 | Binary/source-phase module records and linking are unimplemented; 8 assertions remain behind 3 failed setups. |
| esm-integration/mutable-global-sharing.tentative.any.js #4 | Binary/source-phase module records and linking are unimplemented; 8 assertions remain behind 3 failed setups. |
| esm-integration/mutable-global-sharing.tentative.any.js #5 | Binary/source-phase module records and linking are unimplemented; 8 assertions remain behind 3 failed setups. |
| esm-integration/namespace-instance.tentative.any.js #1 | Binary/source-phase module records and linking are unimplemented; 8 assertions remain behind 3 failed setups. |
| esm-integration/namespace-instance.tentative.any.js #3 | Binary/source-phase module records and linking are unimplemented; 8 assertions remain behind 3 failed setups. |
| esm-integration/reserved-import-names.tentative.any.js #1 | Binary/source-phase module records and linking are unimplemented; 8 assertions remain behind 3 failed setups. |
| esm-integration/reserved-import-names.tentative.any.js #2 | Binary/source-phase module records and linking are unimplemented; 8 assertions remain behind 3 failed setups. |
| esm-integration/reserved-import-names.tentative.any.js #3 | Binary/source-phase module records and linking are unimplemented; 8 assertions remain behind 3 failed setups. |
| esm-integration/reserved-import-names.tentative.any.js #4 | Binary/source-phase module records and linking are unimplemented; 8 assertions remain behind 3 failed setups. |
| esm-integration/reserved-import-names.tentative.any.js #5 | Binary/source-phase module records and linking are unimplemented; 8 assertions remain behind 3 failed setups. |
| esm-integration/string-builtins.tentative.any.js #1 | Binary/source-phase module records and linking are unimplemented; 8 assertions remain behind 3 failed setups. |
| esm-integration/string-constants.tentative.any.js #1 | Binary/source-phase module records and linking are unimplemented; 8 assertions remain behind 3 failed setups. |
| esm-integration/v128-tdz.tentative.any.js #1 | Binary/source-phase module records and linking are unimplemented; 8 assertions remain behind 3 failed setups. |
| esm-integration/wasm-import-wasm-export.tentative.any.js #1 | Binary/source-phase module records and linking are unimplemented; 8 assertions remain behind 3 failed setups. |
| idlharness.any.js #15 | Two old IDL prototype assertions conflict with the required ModuleSource chain. |
| idlharness.any.js #18 | Two old IDL prototype assertions conflict with the required ModuleSource chain. |
| jspi/js-promise-integration.any.js #2 | Owned suspended/resumable activations are unimplemented. |
| jspi/js-promise-integration.any.js #12 | Owned suspended/resumable activations are unimplemented. |
| jspi/js-promise-integration.any.js #3 | Owned suspended/resumable activations are unimplemented. |
| jspi/js-promise-integration.any.js #4 | Owned suspended/resumable activations are unimplemented. |
| jspi/js-promise-integration.any.js #5 | Owned suspended/resumable activations are unimplemented. |
| jspi/js-promise-integration.any.js #6 | Owned suspended/resumable activations are unimplemented. |
| jspi/js-promise-integration.any.js #7 | Owned suspended/resumable activations are unimplemented. |
| jspi/js-promise-integration.any.js #8 | Owned suspended/resumable activations are unimplemented. |
| jspi/js-promise-integration.any.js #9 | Owned suspended/resumable activations are unimplemented. |
| jspi/js-promise-integration.any.js #10 | Owned suspended/resumable activations are unimplemented. |
| jspi/js-promise-integration.any.js #11 | Owned suspended/resumable activations are unimplemented. |
| jspi/js-promise-integration.any.js #13 | Owned suspended/resumable activations are unimplemented. |
| jspi/notraps.any.js #1 | Owned suspended/resumable activations are unimplemented. |
| jspi/notraps.any.js #3 | Owned suspended/resumable activations are unimplemented. |
| jspi/notraps.any.js #2 | Owned suspended/resumable activations are unimplemented. |
| jspi/rejects.any.js #1 | Owned suspended/resumable activations are unimplemented. |
| jspi/rejects.any.js #2 | Owned suspended/resumable activations are unimplemented. |
| jspi/rejects.any.js #3 | Owned suspended/resumable activations are unimplemented. |
| jspi/rejects.any.js #4 | Owned suspended/resumable activations are unimplemented. |
| jspi/rejects.any.js #5 | Owned suspended/resumable activations are unimplemented. |
| memory/constructor-shared.tentative.any.js #2 | Shared backing/wait integration, cancellable native waits and quotas remain unimplemented. |
| memory/constructor-shared.tentative.any.js #3 | Shared backing/wait integration, cancellable native waits and quotas remain unimplemented. |
| memory/grow.any.js #19 | Shared backing/wait integration, cancellable native waits and quotas remain unimplemented. |
| memory/to-fixed-length-buffer-shared.any.js #1 | Shared backing/wait integration, cancellable native waits and quotas remain unimplemented. |
| memory/to-resizable-buffer-shared.any.js #1 | Shared backing/wait integration, cancellable native waits and quotas remain unimplemented. |
| memory/to-resizable-buffer-shared.any.js #2 | Shared backing/wait integration, cancellable native waits and quotas remain unimplemented. |
| memory/to-resizable-buffer-shared.any.js #3 | Shared backing/wait integration, cancellable native waits and quotas remain unimplemented. |
| memory/type.tentative.any.js #6 | Shared backing/wait integration, cancellable native waits and quotas remain unimplemented. |
| esm-integration/source-phase-string-builtins.tentative.any.js setup | Dynamic source-phase import lowering and the binary/source-phase loader are absent. |
| esm-integration/source-phase-string-constants.tentative.any.js setup | Dynamic source-phase import lowering and the binary/source-phase loader are absent. |
| esm-integration/source-phase.tentative.any.js setup | Dynamic source-phase import lowering and the binary/source-phase loader are absent. |

The three unexecuted files are `functions/entry-different-function-realm.html`,
`functions/entry.html`, and `functions/incumbent.html`. They contain five
assertions requiring browsing-context entry/incumbent settings, navigation and
message-source identity, rather than just another JavaScript realm.

### Validation checkpoint before the final presence work

The production source at this checkpoint is `42372c0c`, rebased on main `d0023457`. A final
fetch/rebase found the branch up to date. The release reference was built at
`d0023457`; the candidate was built at `42372c0c`, both with
`scripts/agent-cargo.sh rustc --release --locked --offline --features
test262-cache --bin ferroscript`. The test-profile builds retained the wrapper's default 4 GiB cap. The requested
release rustc command uses the wrapper's cargo passthrough inside the outer
24 GiB scope. No memory-cap override or enlarged-cap retry was used. No Test262
campaign ran.

| Check | Final result | Receipt under target/web-assembly-round5/ |
|---|---|---|
| WebAssembly fixtures, native / threshold 2 / infinity | 46 each, 138/138 total | fixtures-final.log |
| js_regressions, unoptimized | 872/872 | final-js-regressions.log |
| js_regressions, default optimization | 872/872 | final-js-regressions-optimized.log |
| Library | 586 passed, 30 ignored, 0 failed | final-lib-rerun.log |
| CLI | 27/27 | final-cli.log |
| Interpreter corpus, threshold 2 | 1,744/1,744; 131,449 interpreter entries; 9,234 compilations; 648.19 s | final-corpus-2.log |
| Interpreter corpus, infinity | 1,744/1,744; 26,693,005 interpreter entries; no compilations; 88.51 s | final-corpus-inf.log |
| ESM-inclusive WPT with rebuilt real-realm host | 1,262/55, plus 3 failed ESM setups and 3 omitted DOM files | wpt-landing/ |
| Vendor patch replay and recorded source hashes | Passed for all three modified Wasmtime crates | final-provenance.log |
| agents.py check | Passed | final-agents.log |

The first library run exposed a stale ABI-version expectation; the corrected
full rerun above is the final receipt. The js_regressions runner defaults to
unoptimized only, so the second explicit `FERROSCRIPT_JS_VARIANTS=default` run
verifies the optimized variant separately. There was one brief accidental
overlap while the CLI check was exiting and the optimized regression run
started. It involved no timing samples; subsequent checks were serialized by
waiting for each recorded child PID to exit. No process/unit/group signals
were used. All checks had foreground timeouts and logs inside memory-capped
systemd scopes. Other agents drove load averages above 20 during several build
and semantic checks; those durations are check receipts, not performance claims.

The first release gate passed, but the additional 61-pair presence probe found
+0.1452% empty-script instructions (95% paired-median bootstrap interval
+0.1306% to +0.1483%) and +0.1839% page instructions (+0.1829% to +0.1848%).
A section-by-section comparison found identical functions/globals/types and
196 extra bytes of eager string data and lookup metadata, shifting four bytes
of code offsets.
The new compile-option/typed-function/error texts were embedded by the kernel
DSL even when their functions were removed. They now use the existing late
WebAssembly text table; the omission regression checks those data segments as
well as service imports/functions. Final receipts below supersede this
pre-fix candidate (`42372c0c`), rather than treating a passing broad gate as
evidence that the narrower presence budget passed.

### Directory changes from the landed round-4 baseline

| Directory | Before passed/failed | After passed/failed |
|---|---:|---:|
| constructor | 347/0 | 347/0 |
| esm-integration | 0/0 | 2/25 |
| exception | 20/2 | 22/0 |
| function | 0/16 | 16/0 |
| functions | 0/0 | 0/0 |
| gc | 0/0 | 36/0 |
| global | 145/0 | 145/0 |
| . | 288/0 | 286/2 |
| instance | 142/0 | 142/0 |
| js-string | 4/37 | 46/0 |
| jspi | 1/20 | 1/20 |
| memory | 64/8 | 64/8 |
| module | 46/3 | 49/0 |
| table | 95/0 | 95/0 |
| tag | 11/0 | 11/0 |

The baseline omitted the fifteen ESM drivers and three GC feature setups, and had one failing string feature setup. The final run attempts those drivers, so its full assertion denominator is larger. Excluding ESM, 1,163/86 becomes 1,260/30; the ESM-inclusive final total is 1,262/55.

### Final ownership and performance review

Production source at the final release/check point is `70d7d182`, directly on
main `d0023457`. The full conformance goal is still incomplete; the remaining
shared-memory, JSPI, ESM and browser-host work is listed above. In particular,
no unavailable assertion is counted as a pass.

The final host-value representation uses the existing abstract AnyRef GC kind
with a private inline tracing bitmap and a payload reference at offset 16. It
is outside eqref and cannot satisfy runtime struct/array casts. This removes
the initial representation's special cases from ordinary externref copying and
externref-data access. Opaque author objects keep a private traced wrapper edge;
there is no Rust-owned per-object root cache. All three tracing collectors cover
both host and guest allocation, actual young collections, identity cycles,
serialization and ordinary/author cast separation. DRC is rejected before author
GC compilation because it lacks this traced-box/private-edge implementation.

Author-only array tracing is outlined from the always-inlined ordinary scanners.
Author host allocation uses cold initialization helpers, keeping its extra field
initialization out of the ordinary allocation frame. These are structural cost
reductions, not claims that the overall presence target passed. The original
normal allocator disassembly contained 95 static array instructions and 76
struct instructions; the initial author-aware paths contained 109 and 122. These
whole-function counts are not dynamic executed-path counts.

The larger specialized/mirrored registrar experiments did not improve presence
and were removed. The final registrar retains a bounded, lazy author map and
prepares it once at author-module registration. Ordinary types still have a
small domain selection cost. A layout model confirmed that the relevant native
entry sizes did not grow: tracing entries 16 bytes, optional entries 24 bytes,
and recursion-group records 48 bytes. This model does not establish resident
memory savings.

Fixed-period instruction profiles used period 1,000,003 and 61 empty processes
per binary, with ELF symbols and no perf-map observer. There were no lost or
throttled records, but the samples were too sparse to partition a 0.1% delta.
The dynamic-registry cohort included a cold cache load and is excluded from
comparative leaf percentages. Annotated paths and the paired counters are the
stronger evidence. A temporary, wrapper-built preload probe counted instructions
at existing load marks: about 20–26k of the Core delta appeared in runtime
loading; about 234k of the page delta appeared during top-level execution, which
also loads native engines. The probe and temporary Cargo example declaration
are absent from production; its source and receipts stay under target/.

A diagnostic artifact with author GC disabled and main's ordinary registrar
restored measured -0.0843% empty and +0.1748% page instructions. It was used only
for the original empty/page scripts, never for conformance or the gate. It is
not a candidate implementation. This separates part of the registry cost from
the unresolved page cost; it does not justify assigning all remaining work to
one function.

The final module-constant codec sizes its native UTF-16 temporary and calls the
host admission hook before allocating it, reserving the exact logical capacity.
Namespace encoding checks its ceiling before Rust copying. Packed array string
transfers use a direct checked heap copy; into-array may still materialize a
bounded widening/view buffer for non-flat-UTF-16 strings. Metadata contexts and
store-owned definitions remain cumulatively bounded and have Store lifetime.
Native metadata charges are estimates and do not constitute an RSS limit; an
embedder must enforce its host budget and process/compiler-memory limits.

### Final unused-feature presence measurement

The final production candidate is `70d7d182` (binary SHA-256
`3563eeeabbe3a1807012ea2177939f5ce311233bc8ac6b06cfe0b29c1a713c39`),
against main `d0023457`. `presence-final-actual/results.json` records 61
alternating pairs pinned to CPU 3, using the shared warm page and warm caches.
One-minute host load ranged from 3.33 to 5.47; instructions are the primary
measure and no quiet-window elapsed-time improvement is claimed.

| Program | Main median instructions | Candidate median instructions | Paired median change | 95% paired-bootstrap interval |
|---|---:|---:|---:|---:|
| Empty | 22,144,080 | 22,171,799 | +0.12485% | +0.12144% to +0.13074% |
| Warm page | 123,002,758 | 123,265,682 | +0.21413% | +0.21197% to +0.21542% |

**The narrower presence requirement is not met.** The empty-script cost is
measurable and the warm page exceeds 0.1%. Removing eager string data,
specializing the ordinary registration path, putting author allocation and
out-of-line tracing in cold helpers, and eliminating box checks from ordinary
externref operations did not bring the final build inside that budget. The
larger mirrored registrar experiment was removed. Fixed-period samples and
load-mark counters locate work in runtime loading and native top-level
execution, but do not yet give an exclusive attribution of this small delta.
A passing repository gate must not be read as a pass of this tighter check.
Existing numeric export/import paths were not freshly timed in this round;
earlier call figures are historical receipts, not measurements of this build.

### Recorded full-suite checkpoints

The first checkpoint combined string options, Function and ModuleSource work; it is not presented as three separate runs. Subsequent receipts cover legacy lowering, author GC, and the final ESM-inclusive run. Each cell is passed/failed assertions; setups and omitted files are separate.

| Directory | Surface | Legacy lowering | Author GC | Final (including ESM) |
|---|---:|---:|---:|---:|
| constructor | 347/0 | 347/0 | 347/0 | 347/0 |
| esm-integration | 0/0 | 0/0 | 0/0 | 2/25 |
| exception | 20/2 | 22/0 | 22/0 | 22/0 |
| function | 16/0 | 16/0 | 16/0 | 16/0 |
| functions | 0/0 | 0/0 | 0/0 | 0/0 |
| gc | 0/0 | 0/0 | 36/0 | 36/0 |
| global | 145/0 | 145/0 | 145/0 | 145/0 |
| . | 286/2 | 286/2 | 286/2 | 286/2 |
| instance | 142/0 | 142/0 | 142/0 | 142/0 |
| js-string | 41/0 | 41/0 | 46/0 | 46/0 |
| jspi | 1/20 | 1/20 | 1/20 | 1/20 |
| memory | 64/8 | 64/8 | 64/8 | 64/8 |
| module | 49/0 | 49/0 | 49/0 | 49/0 |
| table | 95/0 | 95/0 | 95/0 | 95/0 |
| tag | 11/0 | 11/0 | 11/0 | 11/0 |

wpt-surface: 4 setups failed; 18 files omitted.
wpt-legacy: 4 setups failed; 18 files omitted.
wpt-gc: 0 setups failed; 18 files omitted.
wpt-final: 3 setups failed; 3 files omitted.

### Final production validation and gate

Production source: `70d7d182`; later commits change documentation only.
Reference: main `d0023457`. The final fetch/rebase is recorded below.

| Check | Exit | Seconds | Load before / after (1 minute) |
|---|---:|---:|---:|
| final5-release | 0 | 407.36 | 1.12 / 3.52 |
| final5-presence | 0 | 23.42 | 3.52 / 5.47 |
| final5-fixtures | 0 | 29.15 | 5.47 / 11.56 |
| final5-lib | 0 | 255.60 | 11.56 / 31.52 |
| final5-js-regressions | 0 | 410.56 | 31.52 / 28.29 |
| final5-js-regressions-optimized | 0 | 370.28 | 28.29 / 17.45 |
| final5-cli | 0 | 60.12 | 17.45 / 14.58 |
| final5-corpus-2 | 0 | 671.94 | 14.58 / 3.29 |
| final5-corpus-inf | 0 | 94.09 | 3.29 / 3.79 |
| final5-example-build | 0 | 13.61 | 3.79 / 3.31 |
| final5-wpt | 0 | 30.61 | 3.31 / 2.85 |
| final5-provenance | 0 | 0.12 | 2.85 / 2.85 |
| final5-agents | 0 | 0.07 | 2.85 / 2.85 |
| final5-gate | 0 | 234.76 | 2.85 / 1.42 |

Semantic results: fixtures 138/138 (46 in each of native, threshold-2 and
interpreter-only modes); js_regressions 872/872 unoptimized and 872/872
optimized; library 586 passed, 30 ignored, zero failed; CLI 27/27.
Both interpreter corpus settings passed 1,744 cases. Threshold 2 recorded
131,449 interpreter entries and 9,234 compilations in 671.41 s; infinity
recorded 26,693,005 entries and zero compilations in 93.48 s. Vendor patch
replay/source hashes passed for wasmtime (61 files), environ (17) and
Cranelift (21); agents.py passed. WPT exit zero means its run completed,
**not** that its 55 assertion failures are waived; its full counts appear
in the conformance receipt above.

Each check runs in the foreground with its own timeout and log in a
24 GiB memory-capped scope; the test-profile build wrapper retains its
default 4 GiB build cap. No process/unit/group signals were used.

Candidate SHA-256: `3563eeeabbe3a1807012ea2177939f5ce311233bc8ac6b06cfe0b29c1a713c39`. The unmodified gate uses
CPU mask `2,3`, 5 timed repetitions and
2 instruction repetitions, with an explicit
15% compilation budget. Every comparison metric follows. Change is
candidate/reference minus one. RSS is KiB; compile time is CPU seconds.
These are whole-process measurements; they do not measure the author
GC object layout in isolation.

| Metric | Main | Candidate | Change | Result |
|---|---:|---:|---:|---|
| string-append.scaling | 4.000000 | 3.999619 | -0.0095% | Pass |
| minimal.compile_seconds | 0.242390 | 0.238353 | -1.6655% | Pass |
| minimal.compile_instructions | 2,175,229,472 | 2,170,975,753 | -0.1956% | Pass |
| minimal.wasm_bytes | 1,040,811 | 1,040,811 | +0.0000% | Pass |
| minimal.compile_page_faults | 21,001 | 20,921 | -0.3809% | Pass |
| minimal.compile_peak_rss_kib | 113,572 | 116,892 | +2.9233% | Pass |
| raytrace.instructions | 859,903,412.500000 | 860,045,348.000000 | +0.0165% | Pass |
| raytrace.score | 6,821.000000 | 6,814.000000 | -0.1026% | Pass |
| raytrace.compile_seconds | 0.296182 | 0.297336 | +0.3896% | Pass |
| raytrace.compile_instructions | 2,811,604,560 | 2,810,193,873 | -0.0502% | Pass |
| raytrace.wasm_bytes | 1,587,074 | 1,587,074 | +0.0000% | Pass |
| raytrace.compile_page_faults | 19,705 | 19,582 | -0.6242% | Pass |
| raytrace.compile_peak_rss_kib | 106,896 | 110,384 | +3.2630% | Pass |
| raytrace.run_peak_rss_kib | 24,728 | 26,596 | +7.5542% | Pass |
| richards.instructions | 657,447,302.000000 | 657,438,120.500000 | -0.0014% | Pass |
| richards.score | 3,537.000000 | 3,537.000000 | +0.0000% | Pass |
| richards.compile_seconds | 0.283024 | 0.288880 | +2.0691% | Pass |
| richards.compile_instructions | 2,684,553,440 | 2,682,630,402 | -0.0716% | Pass |
| richards.wasm_bytes | 1,550,870 | 1,550,870 | +0.0000% | Pass |
| richards.compile_page_faults | 18,597 | 18,679 | +0.4409% | Pass |
| richards.compile_peak_rss_kib | 103,484 | 105,788 | +2.2264% | Pass |
| richards.run_peak_rss_kib | 24,288 | 24,092 | -0.8070% | Pass |
| navier-stokes.instructions | 1,603,155,330.500000 | 1,603,181,916.500000 | +0.0017% | Pass |
| navier-stokes.score | 7,546.000000 | 7,479.000000 | -0.8879% | Pass |
| navier-stokes.compile_seconds | 0.285262 | 0.286174 | +0.3197% | Pass |
| navier-stokes.compile_instructions | 2,711,933,181 | 2,709,990,126 | -0.0716% | Pass |
| navier-stokes.wasm_bytes | 1,551,518 | 1,551,518 | +0.0000% | Pass |
| navier-stokes.compile_page_faults | 18,731 | 18,635 | -0.5125% | Pass |
| navier-stokes.compile_peak_rss_kib | 104,276 | 106,464 | +2.0983% | Pass |
| navier-stokes.run_peak_rss_kib | 24,888 | 25,936 | +4.2109% | Pass |
| deltablue.instructions | 840,322,877.500000 | 840,479,323.000000 | +0.0186% | Pass |
| deltablue.score | 3,428.000000 | 3,451.000000 | +0.6709% | Pass |
| deltablue.compile_seconds | 0.297253 | 0.296026 | -0.4128% | Pass |
| deltablue.compile_instructions | 2,765,672,015 | 2,763,244,505 | -0.0878% | Pass |
| deltablue.wasm_bytes | 1,573,453 | 1,573,453 | +0.0000% | Pass |
| deltablue.compile_page_faults | 19,571 | 19,403 | -0.8584% | Pass |
| deltablue.compile_peak_rss_kib | 107,328 | 109,872 | +2.3703% | Pass |
| deltablue.run_peak_rss_kib | 28,448 | 29,300 | +2.9949% | Pass |
| splay.instructions | 643,480,427.500000 | 643,479,380.500000 | -0.0002% | Pass |
| splay.score | 8,108.000000 | 8,051.000000 | -0.7030% | Pass |
| splay.compile_seconds | 0.279139 | 0.277729 | -0.5051% | Pass |
| splay.compile_instructions | 2,578,848,181 | 2,576,748,470 | -0.0814% | Pass |
| splay.wasm_bytes | 1,112,756 | 1,112,756 | +0.0000% | Pass |
| splay.compile_page_faults | 18,199 | 18,064 | -0.7418% | Pass |
| splay.compile_peak_rss_kib | 102,928 | 105,800 | +2.7903% | Pass |
| splay.run_peak_rss_kib | 263,260 | 265,528 | +0.8615% | Pass |
| crypto.instructions | 772,884,733.500000 | 772,946,550.500000 | +0.0080% | Pass |
| crypto.score | 3,976.000000 | 3,973.000000 | -0.0755% | Pass |
| crypto.compile_seconds | 0.334532 | 0.333857 | -0.2018% | Pass |
| crypto.compile_instructions | 3,128,231,345 | 3,125,208,845 | -0.0966% | Pass |
| crypto.wasm_bytes | 1,684,980 | 1,684,980 | +0.0000% | Pass |
| crypto.compile_page_faults | 21,437 | 21,502 | +0.3032% | Pass |
| crypto.compile_peak_rss_kib | 113,816 | 116,956 | +2.7588% | Pass |
| crypto.run_peak_rss_kib | 25,540 | 25,772 | +0.9084% | Pass |

**Gate: 54/54 metrics pass.**
This does not waive the narrower unused-feature presence budget reported above.

### Final output size, transfer cost and memory observations

`final-size-copy-actual.log` and `size-copy/{sizes,copy}.json` use the same final
candidate and main reference as the gate. Whole-program compilation of
`console.log(1)` produces **1,040,823 bytes in both**, with identical SHA-256
`4bc35539cde4126b0517fc7528b4a2c2dbfbe3379443b596a4dc5a7d9d314e3b`.
`console.log(typeof WebAssembly)` produces 1,694,565 bytes on main and 1,698,612
on the candidate: **+4,047 bytes / +0.23882%**. The registry still omits this
group and its late text entirely when the source does not name it.

Five alternating, CPU-3-pinned pairs compare 24 round trips of 65,536 UTF-16
units with a zero-round control subtracted. Host load was 1.22 during the
samples. The comparison is the initial round-5 string-array implementation at
`03da26f7`, before the realm-policy rebase, versus the final candidate; it is
**not** a comparison with main, which lacks these functions. Median instructions
per round trip fell from **7,108,202 to 1,114,904 (-84.315%)**; median net
task-clock fell from 353.75 to 108.33 microseconds. The measured benefit is
removing per-element host work and intermediate representations, not a claim
that compilation or GC allocation is free.

The release native ELF text section grows from 55,851,488 to 56,224,736 bytes
(+373,248); rodata grows by 19,648 bytes and exception-frame data by 13,548.
These are fixed CLI code/data costs, distinct from the unchanged unnamed Wasm
output. The gate observes compile peak RSS increases of 2.10–3.26% across its
programs; warm-run RSS ranges from -0.81% to +7.55% (RayTrace). Those are process
measurements, not exclusive attribution to the author heap or evidence of
memory neutrality. No claim of reduced resident memory is made from the bulk
copy's lower allocation traffic.

The round ends with full-suite conformance and the narrow unused-feature
budget **still incomplete**. Shared memories need the unified backing/wait/
quota work; JSPI needs an owned activation service; ESM needs actual binary and
phase-aware module records. The two contradictory IDL assertions require
upstream alignment. The final fetch still found main at `d0023457`; rebasing
onto it is a no-op. No branch was pushed.

## Presence follow-up: defer collector-only metadata

This follow-up starts at `f497acb4`, still on `agent/web-wasm-5`, against main
`d0023457`. The change is in Wasmtime's native type-registration/collector
boundary; it does not remove any WebAssembly surface or weaken the isolated
author type domain. Production source is `c5615972`.

### Attribution and eager-state inventory

The retained shared-runtime Wasm declaration view
(`runtime-v18-script-…-direct-window.wasm`) has the following counts on both
main and the round-5 candidate. These are declaration-view counts, not a claim
that every body is in the native Core projection. Wasmtime additionally creates
its own trampoline/type bookkeeping when loading compiled images.

| Declared item | Main | Round 5 | Added |
|---|---:|---:|---:|
| Type records | 1,026 | 1,026 | 0 |
| Recursion groups | 1,025 | 1,025 | 0 |
| Function declarations | 6,156 | 6,156 | 0 |
| Globals | 1,806 | 1,806 | 0 |
| Imports | 56 | 56 | 0 |
| Exported names | 3,707 | 3,707 | 0 |
| Data segments | 2 | 2 | 0 |

The type, import, function-declaration and export sections are byte-identical.
Data grows by 136 bytes for the immutable facade descriptor table; initializer
offsets change accordingly. This table is mapped data, not an array decoded at
store creation. The previous Core native-body comparison changed only
`fs_web_lazy_materialize`, from 2,779 to 2,933 static machine instructions; that
cold body creates members after namespace touch. Thus the approximately 7,400
instructions/type and 1,050/export slopes from startup-lazy cannot explain the
regression as *additional* declarations: both increments are zero.

| New round-5 capability | First creation/decoding point |
|---|---|
| String builtin bindings and adapter cache | Module compilation/instantiation with options; cache initially empty after service load |
| Five string/GC helper exports | Deferred WebAssembly unit load, not Core/store instantiation |
| Function reflection and concrete-type contexts | Existing class dispatch; module context map remains absent until concrete reflection needs it |
| Author wrapper/handler | First author object externalized; uses existing Object/Proxy GC types |
| Author canonicalization map | First module selecting the author-GC domain |
| Legacy exception lowering tables | Compilation of a module containing the legacy encoding |
| AbstractModuleSource and per-realm installation | Existing WebAssembly intrinsic materialization, after touch |

The avoidable recurring work was in the native metadata path these changes
extend. `register_module_types_impl` eagerly looked up GC layouts and built an
`Option<TraceInfo>` slot for **every** registered module type, including function
types with no tracing information. Registration then made another pass to
build a shared-index reverse map. Module teardown dropped these tables even
when no collection had used them. Author-domain/layout handling adds work to
this existing path; a count of newly declared Wasm types does not capture it.

This fix removes the consumer-only table construction from registration rather
than duplicating/specializing the registrar. An intermediate paired experiment
isolating that removal saved 0.7763% empty and 0.1676% page instructions versus
`f497acb4`; receipts are `target/web-assembly-presence-fix/before-after/`.
Those differences include native code-generation effects and are not an
exclusive instruction attribution of every branch in the original 0.125% /
0.214% regression. The final safe build below is the acceptance measurement.

The shared page is not a strict no-touch control: its harness assigns
`window = globalThis`, and the application feature-detects `window.WebAssembly`
and namespace membership. This materializes the facade, including its new
Function placeholder and descriptor loop, though it does not compile a Wasm
module. Empty is the strict no-touch measurement. The original page delta must
not all be assigned to native loading. Separate diagnostic copies below leave
the primary benchmark unchanged and distinguish facade touch from mere presence.

### Lifetime and collector safety

`TypeCollection` now owns a fallible synchronized `OnceLock<TraceMetadata>`.
Before collection, there is no tracing vector, reverse map, per-field tracing
copy or corresponding teardown pass. Canonical type registration, layouts and
cross-module type matching still finish before module execution. Existing
type registrations keep all source layouts alive until the module is released.

Collector preflight prepares the tables for registered modules **before any
heap object or root moves**. Allocation failure therefore returns before a
moving collection can be half-finished. Lookup uses the ready immutable cache;
the same module shares it across Stores. Failed initialization is retryable and
does not publish a partial table. Dropping the module releases it. There are no
new JS roots, global queues or process-lifetime caches.

This defers work, rather than claiming that a long-lived module which collects
will never pay it. The eventual bounds remain one tracing slot per registered
module type, offsets for its GC-reference fields, and one reverse entry per
traceable canonical type. Host-created GC types retain their existing Store
path. Copying, compacting and generational collectors use the same prepared
metadata, including private author-wrapper edges. Native text shrinks by 4,544
bytes relative to the pre-fix binary; dynamic relocation count remains 151.

### Initial production acceptance measurement

Both CLIs use the release build, with no debug assertions or timing observer.
Reference SHA-256 is
`5a290df6cd16b9faf66cfe7f5b37b21ee6e85f2038a5a4790b998c75d4a3f023`;
candidate is
`bb63129a95a8c8c7ccbfda68aea54dacdb6fe4acd04abffd60e982409ed0a8c5`.
The 101 alternating pairs use CPU 3 and independent warmed caches. Host
one-minute load ranged from 0.83 to 1.18. Instructions are the primary metric;
no elapsed-time improvement is claimed from this run.

| Program | Previous round-5 change | Fixed change | 95% paired-bootstrap interval |
|---|---:|---:|---:|
| Empty | +0.12485% | -1.25999% | -1.26260% to -1.25576% |
| Warm page | +0.21413% | -0.06508% | -0.06645% to -0.06331% |

Both are below the maximum +0.05% regression. A fresh 201-pair confirmation,
conformance and complete validation receipts follow after the serialized checks.


### Final follow-up confirmation and checks

The final production binary is from `c5615972`, with SHA-256 `bb63129a95a8c8c7ccbfda68aea54dacdb6fe4acd04abffd60e982409ed0a8c5`. Later commits change documentation only. Reference remains main `d0023457`, SHA-256 `5a290df6cd16b9faf66cfe7f5b37b21ee6e85f2038a5a4790b998c75d4a3f023`. The serialized artifact format does not change in this follow-up: these live-engine lookup tables were never serialized.

The independent confirmation uses **201 alternating pairs per program**, pinned to CPU 3, after the semantic checks. Host load was 2.10–2.48. The shared page is unchanged; its SHA-256 remains `4c02903f751fe5376f31fb4e49b1b7cd71eeebc0c4f40ce82f7e6307d799b478`. Instructions, not time, decide the budget.

| Program | Main median instructions | Fixed median instructions | Paired change | 95% interval |
|---|---:|---:|---:|---:|
| empty | 22,143,449 | 21,865,281 | -1.25461% | -1.25869% to -1.25114% |
| page | 123,004,526 | 122,924,583 | -0.06491% | -0.06593% to -0.06406% |

**The maximum +0.05% regression requirement passes on both programs.** The former +0.12485% / +0.21413% results are superseded by these final -1.25461% / -0.06491% results, not removed from the historical record.

All checks ran one at a time in the foreground with timeouts and logs in 24 GiB scopes; the test-profile build cap stayed at 4 GiB. No override, Test262 run or process/unit/group signal was used. The requested release rustc command uses the wrapper passthrough inside the outer scope. Some semantic checks ran during other agents' builds; their durations are not quiet-window speed claims.

| Check | Result | Seconds | Load before / after |
|---|---|---:|---:|
| release | Pass | 0.32 | 0.60 / 0.60 |
| presence | 101 pairs; target passes | 28.34 | 0.60 / 1.18 |
| fixtures | 138/138; 46 each mode | 16.93 | 1.18 / 1.48 |
| lib | 586 passed, 30 ignored, zero failed | 288.19 | 1.48 / 8.03 |
| js-regressions | 1,744/1,744; both optimization variants | 690.42 | 8.03 / 17.08 |
| cli | 27/27 | 59.23 | 17.08 / 15.57 |
| corpus-2 | 1,744 cases, zero failures; 131,449 entries / 9,234 compiles | 497.28 | 15.57 / 2.25 |
| corpus-inf | 1,744 cases, zero failures; 26,693,005 entries / zero compiles | 87.27 | 2.25 / 3.58 |
| example | Pass | 7.83 | 3.58 / 3.26 |
| wpt | 1,262/55; every directory unchanged | 30.54 | 3.26 / 2.70 |
| provenance | 62 / 17 / 21 source hashes and patch replay pass | 0.12 | 2.70 / 2.70 |
| agents | Pass | 0.08 | 2.70 / 2.70 |
| presence-confirm | 201 pairs; target passes | 45.10 | 2.70 / 2.10 |
| gate | 54/54 comparisons pass | 233.69 | 2.10 / 2.36 |

WPT's full per-directory summary is identical as JSON data to the previous final run: 1,262 passed / 55 failed, three source-phase setups failed and three DOM files omitted. No assertion counts drop and no failures are converted to skips. The per-directory table and individual failure reasons above remain authoritative.

### Attribution controls and limits

The controls compare main with the **pre-fix** `f497acb4` binary, separately from the acceptance cohort. `void WebAssembly` costs 11,889 additional instructions on main and 14,132 on round 5 by differences of medians: about 2,243 extra for facade touch. A local page copy prefixed with `delete globalThis.WebAssembly` still shows +0.21351% (95% +0.21265% to +0.21446%). Thus the benchmark's feature probe is real, but the new placeholder/descriptor setup does **not** explain most of its former regression. Neither the shared benchmark nor fetched suites were edited.

A separate seven-pair, per-thread load-mark counter probe locates about **279,143 fewer empty instructions in runtime loading**, and **276,703 fewer page instructions there**. Program-image loading falls by 12,880 / 11,118 respectively. Page top-level execution still adds about 185,374 instructions versus main; the smaller whole-process total meets the requested budget. These observer-enabled phase counts are diagnostic and do not replace the independent full-process acceptance counters or exclusively assign the residual to one source function. The fix removes a measured recurring cost in the changed registration path; it does not claim a complete exclusive breakdown of every original extra instruction.

GC diagnostics on both binaries report **zero collections** for empty and page. The preflight itself is therefore absent from the acceptance executions. Their savings come from avoiding eager registration/teardown metadata and the generated native code, not from doing a collection sooner. Native tracing work is paid once when a module actually participates in collection. All diagnostic sources, logs and caches remain under `target/web-assembly-presence-fix/`.

### Every final gate comparison

Unmodified gate, CPU mask `2,3`, 5 score repetitions, 2 instruction repetitions, explicit 15% compilation budget. The gate started at load 2.10 and ended at 2.36. RSS is KiB and compile time is CPU seconds. Process RSS is reported rather than inferred from allocation counts.

| Metric | Main | Fixed | Change | Result |
|---|---:|---:|---:|---|
| string-append.scaling | 4.000000 | 3.995687 | -0.1078% | Pass |
| minimal.compile_seconds | 0.241291 | 0.242517 | +0.5081% | Pass |
| minimal.compile_instructions | 2,175,349,255 | 2,170,985,061 | -0.2006% | Pass |
| minimal.wasm_bytes | 1,040,811 | 1,040,811 | +0.0000% | Pass |
| minimal.compile_page_faults | 21,176 | 20,991 | -0.8736% | Pass |
| minimal.compile_peak_rss_kib | 115,032 | 115,760 | +0.6329% | Pass |
| raytrace.instructions | 859,877,773.000000 | 860,167,177.000000 | +0.0337% | Pass |
| raytrace.score | 6,814.000000 | 6,875.000000 | +0.8952% | Pass |
| raytrace.compile_seconds | 0.285010 | 0.287606 | +0.9108% | Pass |
| raytrace.compile_instructions | 2,812,176,579 | 2,809,607,054 | -0.0914% | Pass |
| raytrace.wasm_bytes | 1,587,074 | 1,587,074 | +0.0000% | Pass |
| raytrace.compile_page_faults | 19,616 | 19,657 | +0.2090% | Pass |
| raytrace.compile_peak_rss_kib | 108,412 | 109,072 | +0.6088% | Pass |
| raytrace.run_peak_rss_kib | 25,084 | 25,572 | +1.9455% | Pass |
| richards.instructions | 657,439,385.000000 | 657,432,420.500000 | -0.0011% | Pass |
| richards.score | 3,520.000000 | 3,505.000000 | -0.4261% | Pass |
| richards.compile_seconds | 0.273498 | 0.271329 | -0.7931% | Pass |
| richards.compile_instructions | 2,683,947,570 | 2,682,995,217 | -0.0355% | Pass |
| richards.wasm_bytes | 1,550,870 | 1,550,870 | +0.0000% | Pass |
| richards.compile_page_faults | 18,605 | 18,655 | +0.2687% | Pass |
| richards.compile_peak_rss_kib | 105,332 | 105,324 | -0.0076% | Pass |
| richards.run_peak_rss_kib | 24,584 | 24,584 | +0.0000% | Pass |
| navier-stokes.instructions | 1,603,133,872.500000 | 1,603,193,796.000000 | +0.0037% | Pass |
| navier-stokes.score | 7,508.000000 | 7,361.000000 | -1.9579% | Pass |
| navier-stokes.compile_seconds | 0.272037 | 0.275221 | +1.1704% | Pass |
| navier-stokes.compile_instructions | 2,711,691,819 | 2,710,641,499 | -0.0387% | Pass |
| navier-stokes.wasm_bytes | 1,551,518 | 1,551,518 | +0.0000% | Pass |
| navier-stokes.compile_page_faults | 18,725 | 18,732 | +0.0374% | Pass |
| navier-stokes.compile_peak_rss_kib | 105,896 | 106,212 | +0.2984% | Pass |
| navier-stokes.run_peak_rss_kib | 24,584 | 24,584 | +0.0000% | Pass |
| deltablue.instructions | 840,328,891.500000 | 840,607,933.500000 | +0.0332% | Pass |
| deltablue.score | 3,385.000000 | 3,408.000000 | +0.6795% | Pass |
| deltablue.compile_seconds | 0.281445 | 0.280846 | -0.2128% | Pass |
| deltablue.compile_instructions | 2,765,141,673 | 2,763,887,326 | -0.0454% | Pass |
| deltablue.wasm_bytes | 1,573,453 | 1,573,453 | +0.0000% | Pass |
| deltablue.compile_page_faults | 19,466 | 19,526 | +0.3082% | Pass |
| deltablue.compile_peak_rss_kib | 108,004 | 109,564 | +1.4444% | Pass |
| deltablue.run_peak_rss_kib | 28,120 | 26,936 | -4.2105% | Pass |
| splay.instructions | 643,469,649.000000 | 643,471,856.000000 | +0.0003% | Pass |
| splay.score | 8,108.000000 | 8,059.000000 | -0.6043% | Pass |
| splay.compile_seconds | 0.263046 | 0.261772 | -0.4843% | Pass |
| splay.compile_instructions | 2,578,353,754 | 2,576,352,782 | -0.0776% | Pass |
| splay.wasm_bytes | 1,112,756 | 1,112,756 | +0.0000% | Pass |
| splay.compile_page_faults | 18,224 | 18,151 | -0.4006% | Pass |
| splay.compile_peak_rss_kib | 104,584 | 105,248 | +0.6349% | Pass |
| splay.run_peak_rss_kib | 265,136 | 263,980 | -0.4360% | Pass |
| crypto.instructions | 772,822,700.000000 | 772,971,484.500000 | +0.0193% | Pass |
| crypto.score | 3,970.000000 | 3,959.000000 | -0.2771% | Pass |
| crypto.compile_seconds | 0.315632 | 0.316697 | +0.3374% | Pass |
| crypto.compile_instructions | 3,128,354,075 | 3,125,232,930 | -0.0998% | Pass |
| crypto.wasm_bytes | 1,684,980 | 1,684,980 | +0.0000% | Pass |
| crypto.compile_page_faults | 21,401 | 21,483 | +0.3832% | Pass |
| crypto.compile_peak_rss_kib | 115,896 | 116,520 | +0.5384% | Pass |
| crypto.run_peak_rss_kib | 25,204 | 25,364 | +0.6348% | Pass |

**Gate: 54/54 non-failing comparisons, exit 0.** No gate budgets or protected scripts were changed.

The six gate loop instruction changes range from -0.0011% to +0.0337%; Splay is +0.00034%. This is the measured check against moving startup savings into a large recurring collector cost, not a claim of exactly zero extra instructions on every scan. The final source review found no new JS roots, copied payloads or unbounded cache lifetime in this follow-up.
