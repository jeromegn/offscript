# Typed-array element access (lane: typed-arrays)

Goal: fast element reads and writes of typed arrays, including
SharedArrayBuffer-backed views, so that PLB spectral-norm (three Float64Array
views of one SharedArrayBuffer; `t += u[j] / a(i, j)`) beats QuickJS-NG.
Storage design: docs/typedarray-storage.md and docs/atomics.md.

## Done (session 1, 2026-11-08)

**Shared views read and write directly** (`vendor/jawsm/src/wasm.rs`):
`fs_typedarray_get_f64` / `_set_f64` test `SharedArrayBufferRecord` after
`ArrayBufferRecord`. A fixed-length view of a shared buffer is always in
bounds (shared buffers never shrink or detach), so an element access is one
index check plus `fs_shared_op` (`call_ref` into accessor module M). Before,
it ran `_fast` → `_slow` → `fs_arraybuffer_record_slow` → ... →
`fs_shared_decode` (a box). The `_slow` paths take direct branches for other
kinds, length-tracking views (`fs_shared_view_length`) and multi-byte views
over small `ArrayBuffer` byte storage, all without boxing.

**Quotients stay unboxed** (`src/numeric_locals.rs`): `$div` joins
`$add`/`$sub`/`$mul` as a split pair result.

Test: `tests/js/typedarray-shared-elements.js`, checked against Node. It
covers every shared kind (conversion and sign extension), out-of-range,
negative and fractional indices, growable and length-tracking views, small
and resizable plain buffers, and BigInt, String and mixed quotients.

## Measurements (sessions 1-2)

spectral-norm (`7.ts` type-erased), CPU 15 under the lock, warm runs,
`perf stat -e instructions:u,task-clock`; every engine printed
1.274224153. plb-compare (session 1, wall s, median of 3):
`target/plbx/target/plb/sn-d5961ae1.md`.

| n | main (aca8f7c0) | session 1 | session 2 | QuickJS-NG | V8 jitless |
|---|---:|---:|---:|---:|---:|
| 2000 | 280.1 G | 171.9 G, 7.77 s | 149.3 G, 6.44 s | 173.0 G, 10.71 s | 5.22 s |
| 4000 | 1162.0 G | 685.8 G, 30.6 s | 595.1 G, 24.1 s | 692.0 G, 45.29 s | 497.8 G, 23.61 s |

The ArrayBuffer variant (diagnostic) at n=1000: 65.6 G -> 57.8 G. Peak
RSS is 50-60 MiB against QuickJS-NG's 4 MiB: the fixed runtime cost,
which other lanes own. A cold run of a new binary costs about 60 G more
than a warm one; compare warm runs only, and same-profile builds only
(`scripts/agent-cargo.sh` builds the test262 profile). Zoo gate metric vs
a same-profile branch point: within ±0.4%.

Test262 built-ins/TypedArray, TypedArrayConstructors, Atomics,
SharedArrayBuffer and ArrayBuffer: 5,668/5,668 at both settings.

## Done (session 2): the `a(i, j)` call (goal 3)

- **Direct calls through environment slots.** `a` is read in `au` as
  `local.get $fs_outer_entries_0; i32.const 1; array.get $EntriesArray`,
  which carried no name, so the site stayed generic. The bindings pass now
  records, per function, which JS function name each entries-local slot
  holds (`WatModule::slot_names`: function -> (entries local, index, name
  id), only ids that name a translated `name-N` function; fixed outer slots
  and `$fs_own_entries` cells). numeric_locals uses it for callee
  provenance (so the call becomes `fs_call_scalar_split`) and
  `call_protocol::direct_calls` for the guarded direct call. The guard is
  still `fs_direct_target` on the value read, so a rebinding or a wrong
  hint only falls back. `call_protocol::mark` takes the table, so it is
  freed before encoding.
- **Numeric returns through pair helpers.** `numeric_returns` also treats
  `call $fs_pair_<op>_<kinds>_value; return` as a boxed return when the
  `_split` variant exists, returning `_split` + `fs_return_sum`. `a`'s
  result now reaches `t += u[j] / a(i, j)` unboxed.
- **Bitwise operators take arithmetic results' pairs** (`numeric_locals`,
  mask bit 4/8): a Sum is `(number, null)` or `(0, String/BigInt)`, a
  subset of the element-pair contract the helper already handles.
  `(i + j) * (i + j + 1) >>> 1` no longer boxes the product.

Test: `tests/js/direct-calls-outer-slots.js` (checked against Node 24):
slot callees, rebinding from a sibling closure, String/BigInt arguments
and results, own-entries cells, `>>>` of products with coercions and
BigInts, shadowed names (two `f`s, which stay generic).

Result, n=1000 SharedArrayBuffer, instructions:u warm: 42.9 G (session 1)
-> 38.3 G (direct call + numeric return) -> 37.2 G (shift pairs). Whole
base.js linked compile: 59.96 G -> 59.99 G instructions (noise), output
+929 bytes (+0.008%).

Profile now (n=1000, before the shift step): `fs_box_number` 23% (the two
argument boxes and the product), runtime pair adds 32% (`a`'s body works
on boxed arguments), au/atu with `a` inlined 29%, `fs_direct_target` 4%,
element reads 8%.

## Done (session 3): typed-array stores without a box

Zoo typed-array profiles (CPU 15, `perf record`, `target/ta/zp/`): plain
ArrayBuffer views, not shared ones, are what Zoo exercises. Against
QuickJS-NG's local scores (docs/zoo-comparison.md in the zoo-compare lane)
Ferroscript trailed on zlib (1.4k vs 2.3k), Gameboy (6.2k vs 8.3k) and
Mandreel (0.93k vs 1.0k).

- **`fs_set_numeric_number` stores into typed arrays directly**
  (`vendor/jawsm/src/wasm.rs`). A store of an unboxed Number
  (`view[i] = x | 0` with numeric locals) boxed the value and went through
  `fs_set_numeric_index`, which unboxed it for `fs_typedarray_set_f64`. A
  non-BigInt, non-DataView view (`length_tracking & 776 == 0`) now calls
  `fs_typedarray_set_f64` with the f64: the same TypedArraySetElement
  path, without the box or the Array/arguments tests.

Test: `tests/js/typedarray-number-stores.js` (checked against Node 24):
every non-BigInt kind over small, large (LinearBytes) and typed-array
storage, conversions (NaN, ±Infinity, -0, wraparound, clamping), invalid
indices (no property added), detached views, BigInt kinds (TypeError),
DataView (ordinary properties), a subclass with a prototype setter, and
ToInt32 through every bitwise operator.

Interleaved A/B, CPU 15 under the lock, warm cache, two reps each
(`target/ta/zp/ab.log`; session-2 binary vs this one). The Octane harness
is time-bounded, so instructions compare only for fixed-work benchmarks:

| Benchmark | before | after |
|---|---:|---:|
| Gameboy score | 5,161 / 6,067 | 6,312 / 7,336 (+21%) |
| Gameboy task ms | 2,575 / 2,617 | 2,541 / 2,172 |
| zlib instructions | 1,801.8 G | 1,743.9 G (-3.2%) |
| Mandreel instructions | 192.98 G | 192.17 G (-0.4%) |

NavierStokes, Crypto, Box2D and Mandreel scores: unchanged within noise
(rep-1 Crypto 796 was an outlier; rep 2: 2,345 vs 2,330). zlib scores
swing ±10% between reps of one binary.

## Next

1. **ToInt32 of a Number** (zlib: `ToNumber` 6.5% self, 4.2% under
   `fs_bit_or`). `fs_bit_*`'s Number fast paths call `ToInt32`, which
   always calls the large `ToNumber`. A Number test in `ToInt32` breaks
   `numeric_locals::integer_conversion_helper`, which derives
   `fs_number_to_int32` from ToInt32's body after its exact
   `ToNumber` prefix: move the conversion into a `fs_number_int32(f64)`
   runtime function, have ToInt32 and the derived helper call it, and use
   it in the bitwise fast paths.
2. **Inline element paths for 1- and 4-byte kinds.** `fs_typedarray_get_f64`
   and `_set_f64` inline only Float64Array; Int32Array, Uint8Array and
   friends over LinearBytes or I32Array storage (zlib, Mandreel, Gameboy)
   call `_fast` (5-7% self each in those profiles).
3. **Unboxed arguments for direct calls** (spectral-norm: about 55% of the
   remaining time is boxing `i`/`j` and the pair adds on the boxes).
   Plan: a numeric entry for a marked scalar body, its parameters as
   tagged pairs, built by numeric_locals before lowering, and
   `direct_calls` calling it in the guarded branch with the caller's f64
   locals. Spectral-norm already beats QuickJS-NG about 2x, so this ranks
   below the Zoo items.
4. zlib's hot code is `eval`ed (dynamic units, unsymbolized in perf), and
   one run is about 110 s on this host (Zoo's priming timeout).

## Not done, and why

- Widening a small `new ArrayBuffer` to I64Array/I32Array storage when the
  first Float64Array/Int32Array view is created would make those views as
  fast as typed-array-allocated ones. But it adds a storage swap at view
  creation, so every method that holds a storage across user code would
  need auditing (sort comparators, `set`, `map`). Not worth it for a
  diagnostic path. Mixed-view patterns (WebGL interleaving) favor bytes
  anyway.
