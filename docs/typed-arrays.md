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

Session 2 (6e8b7d22, `a(i, j)` direct), CPU 15 under the lock, one warm
run each, `perf stat -e instructions:u,task-clock`, same output as before:

| n | session 1 (d5961ae1) | session 2 (6e8b7d22) |
|---|---:|---:|
| 2000 | 171.9 G, 7.77 s | 149.3 G, 6.44 s |
| 4000 | 685.8 G, 30.6 s | 595.1 G, 24.1 s |

That puts ferro-js at n=4000 near the V8 jitless row above (23.6 s) and
about half of QuickJS-NG (45.3 s); not yet a same-session interleaved run.

Session 1: ferro-js/QuickJS-NG = 0.73 at both sizes; ts-hints 0.66 / 0.64. Peak RSS is
50-60 MiB against QuickJS-NG's 4 MiB: that's the fixed runtime cost, which
other lanes own. The harness was a copy of the plb lane's
`scripts/plb-compare.py` (since landed). `scripts/agent-cargo.sh` always
builds the test262 profile (`--release` conflicts with it), so the branch
numbers are test262-profile builds.

A cold run of a new binary costs about 60 G more instructions than a warm
one (compiles). Compare warm runs only.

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

## Next

1. **Unboxed arguments for direct calls** (the big one: about 55% of the
   remaining time is boxing `i`/`j` and the pair adds on the boxes). A
   direct call needs no typed-call dispatch table, which is why typed calls
   are whole-module only. Plan: for a function whose name id appears at a
   direct-callable site with proven-Number arguments, synthesize a Number
   hint for those parameters in JS mode and let `type_hints::specialize`
   build the entry (`separate` needs strict; sloppy `a` gets the inline
   entry, which does not save the box). Better: a separate numeric entry
   for any marked scalar body (the call protocol is already proven
   unobserved by `mark`), its parameters as tagged pairs, built by
   numeric_locals before lowering, and `direct_calls` calling it in the
   guarded branch with the caller's f64 locals. Check code size: one more
   body per such function.
2. **Unit-local `fs_direct_target`** (4%): a `fs_local_` copy reading the
   runtime's globals, so Cranelift inlines the guard.
3. **Unit-local `fs_box_number`**: a cross-instance call per box today.
   Inlining at every site grows native code in large scripts; restrict to
   loop bodies or measure base.js native size and compile time first.

## Not done, and why

- Widening a small `new ArrayBuffer` to I64Array/I32Array storage when the
  first Float64Array/Int32Array view is created would make those views as
  fast as typed-array-allocated ones. But it adds a storage swap at view
  creation, so every method that holds a storage across user code would
  need auditing (sort comparators, `set`, `map`). Not worth it for a
  diagnostic path. Mixed-view patterns (WebGL interleaving) favor bytes
  anyway.
- Zoo typed-array scores (NavierStokes, Crypto, Mandreel, zlib, Box2D,
  Gameboy): not measured in either session (measurement CPUs were held by
  gates). None uses SharedArrayBuffer; the session-2 changes reach any
  call through an enclosing function's slot, so lane-check's Zoo gate is
  the check for them.
