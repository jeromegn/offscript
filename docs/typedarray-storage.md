# Typed-array element access

Lane: typedarray-perf. Typed arrays drive canvas, WebGL, audio, image and
physics code, and element access in the generic backend cost hundreds to
thousands of instructions per element.

## Costs before this lane

Measured at trunk `1287ed3`, as instructions per operation inside a function
(`perf stat -e instructions:u`, minus a zero-work run):

| Operation | Instructions |
| --- | ---: |
| `a[i]` read, Float64Array, `i` a proven Number | 897 |
| `a[i] = 0.5`, Float64Array | 964 |
| `a[i]` read / write, Uint8Array | 714 / 800 |
| `a[i]` read / write, plain Array (for comparison) | 183 / 200 |
| `a.length`, Float64Array | 2,240 |
| `a.foo` (absent), Float64Array | 1,495 |

Causes:

- The backing store was `[mut i8]`. A Float64Array element was assembled
  from eight `array.get_u` and stored with eight `array.set`, each bounds
  checked, through four or five helper calls.
- A computed key that the numeric-locals pass could not prove to be a Number
  (for example `x[at + STRIDE]` with a global `STRIDE`, or `src[idx[i]]`)
  arrived as a boxed Number. `get/set_property_or_array_value` converted it
  to a string and parsed it back as a canonical numeric index on every access.
- Every named lookup on a typed array (`length`, `subarray`, `set`) went
  through `get_own_property`, which rebuilt the name as a string (a linear
  scan of the name table plus an allocation) to test it as a numeric index.
  `length` then called its getter through the generic function-call path.
- Each read allocated a Number box. With the copying collector, boxes cost
  their allocation plus a share of the next collection, which copies the live
  heap: in the measured loops collection was a large part of each box's cost.

## Representation

```
struct ArrayBufferRecord {
    storage: mut anyref,   // ArrayBufferBytes | I64Array | I32Array
    max_byte_length: i32,
    resizable: i32,
    detached: mut i32,
}
```

A buffer that a typed-array constructor allocates for 8-byte elements
(Float64Array, BigInt64Array, BigUint64Array) holds an `I64Array` of
little-endian elements, and one for 4-byte elements (Float32Array,
Int32Array, Uint32Array) an `I32Array`. `new ArrayBuffer`, resizable buffers
and every other byte producer use `ArrayBufferBytes` as before. Wide storage
is only ever fixed-length.

- A view whose element size equals the storage width reads and writes it
  directly: one `array.get`/`array.set`, plus a reinterpretation for floats.
  So Float64Array and BigInt64Array views of one buffer, or Float32Array,
  Int32Array and Uint32Array views, share the fast path.
- Anything else converts the storage to bytes once (`fs_buffer_materialize`):
  a view of another element size, a DataView access, the Uint8Array
  base64/hex methods, resizing. The buffer keeps bytes afterwards, so a
  buffer converts at most once, in O(n), and both kinds of view keep
  aliasing exactly. `fs_view_storage(view, record)` returns the storage a
  view uses; two-view operations take the first view's storage again after
  the second's, since the second may have converted a shared buffer.
- Byte length, view length, DataView construction, `byteLength`,
  `ArrayBuffer.prototype.slice` (which copies bytes out of wide storage) and
  `transfer` to the same length (which moves the storage) do not convert.
- Detaching stores the shared empty `ArrayBufferBytes`, so a detached buffer
  never has wide storage and fixed-length views of wide storage are always
  in bounds.

A SharedArrayBuffer (docs/atomics.md) is never one of these storages: its
views see the shared sentinel record (detached, empty bytes) from
`fs_arraybuffer_record`, so every fast path here falls through to the
out-of-range branches, where the shared handlers run. A fast path that
reads `buffer.value` directly tests that it is an `ArrayBufferRecord` before
reading its storage, and the `length` shortcuts report a shared view's live
length.

Semantics are unchanged: little-endian element encoding, NaN bit patterns
(stores encode with `f64.reinterpret`/`f32.demote` exactly as the byte path
did, and conversions preserve bits), conversion order (the value converts
before the index is checked, even for invalid indices), detached and
out-of-bounds views, length-tracking views (always byte storage), and BigInt
kinds.

Memory: wide storage has the same size as bytes (one 8- or 4-byte element
per element). Converting allocates the byte array once and drops the wide
one. No view or buffer record grew.

A fixed-length buffer of 256 KiB or more holds `LinearBytes` instead: its
bytes are a run of pages of the runtime's linear memory, outside the GC heap
(docs/memory.md). Every storage helper (`fs_storage_load`, `_store`, `_byte`,
`_copy`, `_snapshot`, `fs_view_storage`) and the element fast paths read it
with memory loads and stores, and copies between two linear storages are a
`memory.copy`. Operations without a linear path (base64 and hex, copies to and
from shared memory, resizing, which needs a resizable buffer anyway) convert it
to bytes as they convert wide storage. A fixed-length buffer's byte length is
its record's `max_byte_length`, whatever the storage.

## Buffers over another module's memory

A host that runs other Wasm modules in the runtime's store (a browser's
`WebAssembly.Memory`) needs an `ArrayBuffer` whose bytes are that module's
linear memory. The runtime cannot address another instance's memory, and
neither of the alternatives is acceptable: copying the whole memory whenever
control crosses between the module and JavaScript costs the memory's size per
call, and a host call per element costs far more than the access.

`ExternalBytes` is a fourth storage: a length and the base of a block of
eight accessor functions that the embedding host supplies
(`embedding::ExternalMemory`). The host instantiates one small accessor
module per memory (`src/external_buffers.rs`), on that memory and the
runtime's own, puts its eight functions into the runtime's funcref table
`$fs_external_table` (one block per memory, which every buffer of that
memory shares), and makes every buffer of that memory from it, so:

- an element read or write is one `call_indirect` through the table into a
  function that is a single load or store on the other memory (`load`,
  `store`). The accessors were first function references in `ExternalBytes`
  fields, but Wasmtime keeps a GC object's function references interned and
  resolves one with a host call (`get_interned_func_ref`) on every read; a
  table entry is read directly. That removed 265 instructions per element
  access (about 1,575 to 1,310 for a Uint8Array or Float64Array read or
  write loop in the library test probe; ordinary buffers about 840 and
  1,100, unchanged);
- copies between external storage and linear storage are one `memory.copy`
  between the two memories (`copy_out`, `copy_in`), copies within one memory
  a `memory.copy` (`shift`), and fills a `memory.fill`;
- copies to and from a GC byte array run a byte loop inside the accessor
  module (`read`, `write`), not a call per byte.

The general storage helpers know this kind (`fs_view_storage`,
`fs_storage_load`, `_byte`, `_store`, `_copy`, `fs_storage_copy_bytes`, the
DataView byte and integer paths, and `fill`), and so do the element and
DataView fast paths, each testing it after every runtime-owned storage:

- typed-array element reads and writes (`fs_typedarray_get_f64_fast`,
  `_set_f64_fast`, which every compiled and interpreted Number element
  access reaches) call `fs_typedarray_get_f64_other` / `_set_f64_other`
  where they used to call the general function. That function handles
  multi-byte views of byte storage and then external storage, with one
  `call_indirect` into the memory's block (`load` at `base`, `store` at
  `base + 1`) and the kind's conversion in line (binary16 through
  `fs_typedarray_bits_number` / `_number_bits`), and otherwise calls the
  general function. A buffer is attached while its storage is
  `ExternalBytes` (detaching replaces the storage) and fixed-length, and a
  fixed view's extent was checked on construction, so the element bound
  is the only check. Keeping this out of the fast functions keeps their
  code: in line, or as a separate exit, it made them save two or three
  more registers on every call (+6 to +12 instructions per element of an
  ordinary Uint8Array loop);
- DataView getters and setters take linear and external storage through
  `fs_dataview_get_other` / `_set_other` (one load or store, little-endian,
  then a byte swap for big-endian accesses), which the call-site intrinsics
  and the DataView built-ins call after `fs_dataview_get_direct` /
  `_set_direct` decline; the general integer paths make one external load
  or store instead of one per byte.

Measured with the library probe (`external_buffer_loop_probe`, a script
unit, `i < v.length` in the loop): external element reads and writes went
from about 1,300 to 920–960 instructions per element (ordinary byte storage
about 840 for Uint8Array, 905–955 for the other kinds); external DataView
`getUint32`/`setUint32` from about 3,400 to 2,550 (ordinary 2,280–2,380).
An external access remains 50–100 instructions above an ordinary one: the
fast path's failed casts, the call to the out-of-line function and its
checks, and the accessor's own width tests. A per-site or per-view cache of
the block's base would not help: the base is one field read after the
storage cast, which the access needs anyway. The accessors run no
JavaScript, and the call protocol pass knows their signatures
(`enters_code` in `src/call_protocol.rs`): otherwise each function that
calls one, and so nearly every built-in, would count as observing the
protocol.

An external buffer is fixed-length and its storage is never replaced.
`fs_buffer_bytes` therefore returns a copy for it, where it converts wide and
linear storage in place; the operations that write through those bytes into a
caller's buffer (copies from shared memory) commit them afterwards
(`fs_buffer_commit`). The base64 and hex methods work on one view, so over
external storage they copy and commit only the view's range
(`fs_view_bytes`, `fs_view_origin`, `fs_view_commit`), not the memory.

The table grows by eight slots per `ExternalMemory::new`, and blocks are
never reused: a detached buffer holds no slot of its own, and the block
lives exactly as long as the accessor instance it points to, which the store
keeps until it is dropped. An embedder makes accessors once per memory.

`external_buffers_behave_as_ordinary_buffers` (library) checks every
storage operation on an external buffer against an ordinary one, including
each kind's element reads, arithmetic reads and stores at the first and last
element of an offset view, out of range and inexact indices, every store
conversion, DataView range errors, and every element path and DataView
accessor on views kept across the host's detach (against views of a
transferred ordinary buffer). A new typed-array fast path must keep it
passing. A program cannot detach or
transfer such a buffer (`transfer` throws a TypeError); the host detaches it
(`embedding::detach_external_buffer`) when the memory grows, since a memory
only grows and the buffer's length does not follow. Nothing in a program can
construct one: `fs_external_buffer` is reachable only as a runtime export.

## Float16Array

Float16Array (ES2025) is kind 1040: the two-byte width bit (16) plus bit 10
(1024), which marks binary16. Every mask that identifies a kind includes
the new bit (`& 2046` with the DataView bit, `& 2038` without it, `& 2032`
for width and format), so Float16Array is never taken for a Uint16Array, for
example by same-type raw copies in `set`, `slice` or the copy constructor.
Its buffers use byte storage, like the other two-byte kinds.

- Stores convert with `fs_dataview_number_to_float16_bits`, which DataView's
  `setFloat16` already used. It rounds the binary64 significand directly to
  11 bits, half to even, so there is no double rounding through binary32. It
  produces subnormals down to 2^-24, rounds values at or above 65520 to
  Infinity and below 2^-25 to signed zero, and stores NaN as the quiet
  0x7E00. The specification leaves the NaN encoding to the implementation;
  every path uses this one function, so typed-array and DataView stores
  agree.
- Reads widen exactly through binary32 (`fs_dataview_float16_to_f64`).
- Atomics rejects it with the other float kinds (`kind & 1220`). Shared
  views decode it in `fs_shared_decode`.
- Its name is a late text (`fs_shared_text(44)`, `shared_memory::TEXTS`).
  A `wasm!` literal would move the data offset of every later name, and the
  lookup caches hash those offsets (docs/atomics.md).
- Test262's harness adds Float16Array to `floatArrayConstructors` and to the
  resizable-buffer constructor lists when it exists, so the existing
  TypedArray and TypedArrayConstructors tests cover it. The pinned suite
  has no Float16Array-only directory.

## Element access

- `fs_typedarray_get_f64(view, index) -> f64` and
  `fs_typedarray_set_f64(view, index, value)` are the element primitives for
  non-BigInt kinds (the ts-hints lane uses them for statically typed code).
  The get returns NaN for an invalid index; `fs_typedarray_index_valid` tells
  that apart from a NaN element. Each is a small function (about 130 Wasm
  bytes) for a fixed-length Float64Array over wide storage, which Wasmtime
  inlines (its limit for small callees is 250 bytes,
  vendor/wasmtime/src/compile.rs), plus an out-of-line `_slow` function. That
  one handles 4-byte views over wide storage and one-byte views over bytes
  without further calls, and everything else through
  `fs_storage_load`/`fs_storage_store`, which handle every storage kind.
- `fs_get_numeric_index`/`fs_set_numeric_index` (keys proven to be Numbers)
  dispatch typed arrays inline before the generic path.
- `get/set_property_or_array_value` index typed arrays directly when the key
  is a Number at run time: a Number's canonical numeric index is the Number
  itself (`-0` reads element 0), so no string is built or parsed.
- Named reads: a compile-time name whose first unit is not a digit, `-`,
  `I` or `N` cannot be a canonical numeric string, so it is an ordinary
  property and the walk treats the typed array as an ordinary object.
  Canonical numeric names (`NaN`, `Infinity`, `-0`, `1.5`) now end [[Get]]
  and [[Set]] at the typed array, as specified, instead of reaching the
  prototype chain.
- `length`: the read computes the length directly when it would reach the
  intrinsic `%TypedArray%.prototype` getter: the instance and its direct
  prototype have no `length` (a clear key-filter bit or a lookup), the
  direct prototype's prototype is `%TypedArray%.prototype`, and its `length`
  property is still an accessor whose getter is the original function. This
  is checked on every read, so redefining, deleting or shadowing `length`,
  or changing prototypes, is observed at once. When a read does reach the
  getter through the general path, the getter call is skipped too.

## Element reads in arithmetic

The numeric-locals pass (src/numeric_locals.rs) already passes proven
Numbers unboxed and represents dynamic sums as a `(number, other)` pair
(src/addition_pairs.rs). An element read whose single consumer is an
arithmetic or comparison operator now uses that pair too
(`Repr::Element`, src/element_reads.rs). The read's call becomes a split
producer returning `(number, null)` for a Number and `(0, other)` otherwise.
The pair helper then runs the operator on f64 values, or materializes both
operands and calls the generic operator.

- `$fs_element_split_index` (a proven Number key) and `$fs_element_split_key`
  (any key) read a dense Array element holding a Number inline, and a
  non-BigInt typed array through `fs_typedarray_index_number`, without a box.
  Every other case (holes, accessors, Proxies, NaN elements, BigInt arrays,
  non-Number keys, nullish receivers) runs the original runtime read, once,
  at the read's position. A Number result only loses its box.
- In the pair, null means a Number, so undefined is carried as a private i31
  marker that `$fs_element_value` maps back when the helper materializes it.
- Evaluation order is unchanged. Both reads run before the operator, and
  `valueOf`/`toString` conversions happen in the generic operator, in order.

Stores were not changed. Passing a proven Number to element stores unboxed
saves a box per typed-array store: i32 -14%, stencil -12%, image -8% on the
benchmarks below. But plain Arrays then box at every store, so literal
stores lose the pooled constant box (`u[i] = v[i] = 0`) and chained
assignments box once per store. That cost Zoo navier-stokes 19%. Doing it
safely needs a use analysis of JAWSM's assignment temporaries: unbox only a
temporary that is not a literal and has no use that needs a box.

## Bulk operations

On wide storage, same-type `set`, `slice`, `subarray` (no data access),
`copyWithin` and the copy constructor use `array.copy` on the wide arrays;
`fill` uses `array.fill`; `reverse`, `toReversed`, `with` and iteration move
whole elements. Conversions between types move one element at a time without
boxing.

## Wasm DSL notes

- `!=` on references in the `wasm!` DSL lowers to `ref.eq`, which inverts
  the test; write `!(a == b)`. Five existing sites use it
  (`fs_proxy_compatible_descriptor`, `fs_proxy_define_property`,
  `fs_string_flatten`), so the DSL was not changed in this lane.
- A float literal such as `-1.0` passed as a call argument is an `f32`; use
  `-1 as f64`.
- An integer literal above `i32::MAX` needs a typed binding:
  `let low: i64 = 4294967295 as i64;`.

## Measurements

Instructions in user space (`perf stat -e instructions:u`) minus a zero-work
run of the same program (benchmarks/typedarray/measure.py, CPU 16 of a
shared Ryzen 9 7950X; Wasmtime compiles about 34 G instructions per run, so
results below 100 M carry about ±10% noise; these are all larger). Trunk is
`1287ed3`.

| Benchmark | Trunk | This lane |
| --- | ---: | ---: |
| f64 (`a[i] = a[i] * 0.5 + b[i]`, bound `a.length`) | 962 M | 403 M |
| i32 | 953 M | 491 M |
| u8 | 799 M | 440 M |
| stencil (`x[at + w]`, `w` a parameter) | 1,077 M | 284 M |
| image (Uint8ClampedArray RGBA pass) | 1,206 M | 754 M |
| gather (`out[i] = src[idx[i]]`) | 1,451 M | 512 M |
| navier (typed-array NavierStokes, 6 frames) | 57.9 G | 29.4 G |

Per element operation, Float64Array in a loop with a proven Number index,
1.6 M operations (each read still allocates the box its anyref result
needs): read 908 -> 372, write 964 -> 360. Uint8Array read 719 -> 444,
write 805 -> 440. Plain Array read, for comparison: 196.

Zoo instruction counts (perf-gate drivers): navier-stokes 4,874 M -> 4,503 M
(-7.6%, from its plain Array element reads), crypto 2,761 M -> 2,643 M
(-4.3%), richards -0.6%, deltablue +0.4%, raytrace +0.2%, splay +0.3%.

Minimal program output: 885,431 -> 889,839 bytes (+0.5%), from the wide
storage helpers and the split producers. Compile instructions +0.5%.

About half of the typed-array navier port's remaining cost is reading its
top-level `const` bindings (`WIDTH`, `STRIDE`) through `get_variable` on
every loop iteration. With those constants inlined by hand it measures
28.0 G on trunk and 10.4 G with this lane. Removing that cost is the binding
optimizer's work (performance lane), not element access.

## Remaining costs

- A read whose value is not consumed by arithmetic still allocates a Number
  box (about 30% of a Float64Array read above); stores box their value.
  Unboxed stores need the temporary-use analysis described above.
- `length` on a typed array costs about 1,100 instructions: the
  per-read prototype validation (about 600) and the named-read slow path plus
  a box. Comparison operands (`i < a.length`) pass through `$lhs`/`$rhs`
  temporaries, which the element split does not see through yet; an Array's
  `length` in the same position costs about 800 on trunk too.
- Uint16Array/Int16Array and views on buffers made by `new ArrayBuffer` use
  byte storage, so their multi-byte elements are assembled from bytes.
- Each check of a GC reference type in Wasmtime costs about ten instructions
  (null, i31 and header tests); the DSL's `ref_test!` followed by `as` checks
  twice.

## Resizable WebAssembly memory views

The original public ExternalMemory embedding constructor above still creates
fixed buffers. The engine-owned WebAssembly service also creates resizable
unshared views. ExternalBytes.length is now mutable; `base` remains the first
of the same eight accessor slots. Its third word is 8 for a fixed buffer, and
the separate resize callback's table slot for a resizable buffer. The latter is
interpreted only when ArrayBufferRecord.resizable is true. The load/store/copy
ABI and existing embedder buffers are unchanged.

The service reuses one accessor instance/block per memory and lazily adds at
most one `(i32 new_byte_length) -> i32` resize slot. Trusted Wasm performs
memory.grow; -1 means ordinary refusal, while interruption stays a host error.
Resize accepts only nonshrinking whole pages within the declared maximum and
normal store quotas. A RAB requires a declared maximum below 2 GiB, matching the
current signed-i32 ArrayBuffer representation. It is non-transferable.

Memory.grow updates an exposed RAB's length in place, including tracking
views. Fixed views detach and are replaced, including on grow(0). Explicit
fixed/resizable switches create and root a replacement before detaching the
old view. A Memory wrapper's traced buffer cache checks detachment; every
Wasm-to-JS boundary synchronizes growth before a callback can read it. The
ordinary no-growth export path still checks only the dirty flag. Neither
cached getters nor element access add host-owned JS roots per operation.

These memory-specific ArrayBuffer resize/length cases are retained only when
the WebAssembly registry row is selected. Build-time markers are removed from
the generated bodies before emission; they add no runtime function or type.
The original fixed-storage element fast paths remain fixed-only; RAB tracking
uses the general bounds/length path. See the final measurement table in
[web-assembly.md](web-assembly.md) for equivalent ordinary/external loops.
