# Typed-array element access (lane: typed-arrays)

Goal: fast element reads and writes of typed arrays, including
SharedArrayBuffer-backed views, so that PLB spectral-norm (three Float64Array
views of one SharedArrayBuffer; `t += u[j] / a(i, j)`) beats QuickJS-NG.
Storage design: docs/typedarray-storage.md and docs/atomics.md.

## Done (session 1, 2026-11-08)

**Shared views read and write directly** (`vendor/jawsm/src/wasm.rs`):

- `fs_typedarray_get_f64` / `fs_typedarray_set_f64` (the inlinable fast
  paths) test `SharedArrayBufferRecord` after `ArrayBufferRecord`. A
  fixed-length Float64Array view of a shared buffer is always in bounds,
  because shared buffers never shrink or detach (a growable one only grows).
  So an element access is one index check plus `fs_shared_op` (a `call_ref`
  into the accessor module M: `i64.load`/`i64.store`, code 3/7). Before, it
  failed every ordinary check and ran `_fast` → `_slow` →
  `fs_arraybuffer_record_slow` → `fs_uint8array_length_for` →
  `fs_shared_get_index` → `fs_shared_view_length` → `fs_shared_record` →
  `fs_shared_decode` (a box) → unbox.
- `fs_typedarray_get_f64_slow` / `_set_f64_slow`: other kinds, and
  length-tracking views of growable buffers, take a direct branch that
  checks `fs_shared_view_length` (the live length) and loads or stores the
  bits without boxing (`fs_typedarray_bits_number` /
  `fs_typedarray_number_bits`, the same conversions as before).
- Multi-byte views over *byte* storage (a `new ArrayBuffer` under 256 KiB,
  which keeps `ArrayBufferBytes`) get a direct branch in `_slow` too, with
  the one-byte branch's bounds check against the bytes' length. That length
  is exact for resizable buffers too: `fs_buffer_byte_length` uses it.

**Quotients stay unboxed** (`src/numeric_locals.rs`, owned by zoo-perf):
`$div` joins `$add`/`$sub`/`$mul` as a split pair result (`arithmetic_result`
and the `pending` table). `$div` returns a nonnull Number or BigInt, so it
satisfies the pair contract. `t += u[j] / x` now uses
`fs_pair_div_er_split` + `fs_pair_add_ss_split` instead of a boxed quotient.

Test: `tests/js/typedarray-shared-elements.js`, checked against Node. It
covers every shared kind (conversion and sign extension), out-of-range,
negative and fractional indices, growable and length-tracking views, small
and resizable plain buffers, and BigInt, String and mixed quotients.

## Measurements

spectral-norm (`7.ts` type-erased, plb-compare's `7-erased.js`), `run`,
`perf stat -e instructions:u`, warm caches. Main is the release
`ferroscript-main-aca8f7c0`; the branch is a test262-profile build (the hot
code is Cranelift output either way).

| Run | main | branch | QuickJS-NG |
|---|---:|---:|---:|
| n=1000, SharedArrayBuffer | 72.2 G | 42.9 G | |
| n=1000, ArrayBuffer (diagnostic) | 65.6 G | 57.8 G | |
| n=2000, SharedArrayBuffer | 280.1 G, 17.1 s CPU | 171.4 G, 10.3 s CPU | 173.0 G, 12.4 s CPU |
| n=4000, SharedArrayBuffer | 1162.0 G, 68.0 s | 685.7 G, 38.5 s | 692.0 G, 48.1 s |

The n=2000 and n=4000 times are single runs on shared cores (CPU 20, 21).
V8 jitless at n=4000: 497.8 G, 31.7 s. Every engine printed 1.274224153. plb-compare on CPU 15, median of 3, output-checked, wall s
(`target/plbx/target/plb/sn-d5961ae1.md`):

| n | ferro-js | ferro-ts-hints | QuickJS-NG | V8 jitless |
|---|---:|---:|---:|---:|
| 2000 | 7.79 | 7.12 | 10.71 | 5.22 |
| 4000 | 33.22 | 28.84 | 45.29 | 23.61 |
| 8000 | skipped (4000 ≥ 30 s) | 115.93 | skipped | 93.86 |

ferro-js/QuickJS-NG = 0.73 at both sizes; ts-hints 0.66 / 0.64. Peak RSS is
50-60 MiB against QuickJS-NG's 4 MiB: that's the fixed runtime cost, which
other lanes own. The harness is a copy of the plb lane's
`scripts/plb-compare.py`, whose spectral-norm support hasn't landed yet. Its
tools and upstream are symlinks into agents/plb.

A cold run of a new binary costs about 60 G more instructions than a warm
one (compiles). Compare warm runs only.

Profile after (n=2000, cycles): `fs_scalar_body_a-1` 20%, `fs_box_number`
19%, `fs_call_scalar2` 12%, pair-add helpers 26%, `au`/`atu` bodies 10%,
`fs_element_split_index` 4%, `fs_typedarray_get_f64` 4%. Element reads are
done. What's left is the call to `a(i, j)`.

Perf-gate Zoo instruction metric (run minus setup, warm, minimum of 2;
`target/ta/zoo/gate.py`). The comparison is against a test262-profile
build of the branch point 8b7618cf: raytrace +0.09%, richards 0.00%,
navier-stokes -0.40%, deltablue 0.00%, splay 0.00%, crypto 0.00%. Against the
*release* main probe, splay reads +37% and the rest +1-3%. That's the build
profile (Wasmtime's collector is Rust), not this change. Compare same-profile
builds only.

Test262 built-ins/TypedArray, TypedArrayConstructors, Atomics,
SharedArrayBuffer and ArrayBuffer: 5,668/5,668 at both settings.
js_regressions: typedarray/shared/atomics/float16/arraybuffer (24) and
div/numeric/pair/bigint/arith/element/number/tier0 (187) pass, as do the
addition_pairs and bigint_division tests.

## Next: the `a(i, j)` call (goal 3)

Per inner iteration, `au` boxes `i` and `j`, calls `fs_call_scalar2` (table
dispatch), and `a`'s body runs pair adds on boxed arguments, boxes `(i + j) *
(i + j + 1)` for `>>>`, and returns a box: four boxes and a generic call.
Steps, cheapest first:

1. **Direct calls through outer-scope reads.** `call_protocol::direct_calls`
   recognizes a callee read by `get_variable`/`fs_global_get` or a binding
   local. `a` is read as `local.get $fs_outer_entries_0; i32.const 1;
   array.get $EntriesArray` (src/environments.rs resolves it to a slot), so
   the site stays generic. That needs the slot → name id, which the
   environments pass knows (`bindings::resolve_outer`). With it, the site
   becomes a guarded direct call to `fs_scalar_body_a-1`, which Wasmtime can
   inline (same unit).
2. **Numeric return for `a`.** `numeric_returns::available` needs a boxing
   call right before `return`. `a` ends in `fs_pair_add_sn_value`. Emit the
   split helper plus `$fs_pair_local_box` (`fs_return_sum`) there instead.
3. **Bitwise operators taking Sum pairs.** `>>>` takes pair locals and element
   reads (mask bits 4/8) but not an arithmetic result, so `mul_ss_value`
   boxes. The Element helper's slow path (`fs_element_value`) already
   handles any `other`, so a Sum can use it.
4. Typed calls in JS mode (no hints) would remove the argument boxes. They
   need inferred numeric parameters and are disabled for linked units
   (docs/plb.md), so this is a bigger project.

## Not done, and why

- Widening a small `new ArrayBuffer` to I64Array/I32Array storage when the
  first Float64Array/Int32Array view is created would make those views as
  fast as typed-array-allocated ones. But it adds a storage swap at view
  creation, so every method that holds a storage across user code would
  need auditing (sort comparators, `set`, `map`). Not worth it for a
  diagnostic path. Mixed-view patterns (WebGL interleaving) favor bytes
  anyway.
- Zoo typed-array scores (NavierStokes, Crypto, Mandreel, zlib, Box2D,
  Gameboy): not measured this session (both measurement CPUs were queued).
  None of them uses SharedArrayBuffer. The element changes touch only
  branches that ordinary views reach after their existing fast paths fail.
  The `$div` change reaches ordinary code: a division of operands that
  aren't proven Numbers can now be a split pair or a pair local, under the
  same heuristics as `$sub`/`$mul`. The six perf-gate Zoo workloads were
  checked with the gate's instruction metric (below).
