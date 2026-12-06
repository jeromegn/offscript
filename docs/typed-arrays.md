# Typed-array element access (lane: typed-arrays)

Goal: fast element reads and writes of typed arrays, including
SharedArrayBuffer-backed views, so that PLB spectral-norm (three Float64Array
views of one SharedArrayBuffer; `t += u[j] / a(i, j)`) beats QuickJS-NG, and
the Zoo typed-array benchmarks (zlib, Gameboy, Mandreel) gain.
Storage design: docs/typedarray-storage.md and docs/atomics.md.

## State of the element paths

- **Hinted views** (numeric_locals proves the receiver is a view): units
  call `fs_typedarray_get_f64` / `_set_f64` (ELEMENT_GET/SET). Their inline
  part covers Float64Array over 8-byte storage, linear storage and
  SharedArrayBuffers (fixed-length shared views never leave bounds), then
  `_fast`, then `_slow`. Kept small so whole-module builds can inline it.
- **Unhinted reads/stores** (`fs_element_split_index` via
  `fs_typedarray_index_number`, `fs_get_numeric_index`,
  `fs_set_numeric_index`, `fs_set_numeric_number`) call `_fast` directly
  (session 4). `_fast`/`_set_f64_fast` are hand-written WAT in
  `src/linear_buffers.rs` and cover every fixed-length case: linear storage
  of all element sizes but binary16, 1-byte views of byte storage, 4-byte
  views of 4-byte storage, Float64Array over 8-byte storage and over
  SharedArrayBuffers. Integer stores truncate inline (|v| < 2^63, kinds
  without bits 4|64|1024); others call `fs_typedarray_number_bits`.
- **Numeric stores take the f64**: `view[i] = x` with an unboxed Number
  calls `fs_set_numeric_number` (session 3), and since session 4 the
  assignment's result temporary (`$assigned-N`) is no longer kept boxed for
  element stores (numeric_locals `Sharing`): the store boxes only for
  receivers that need it.
- **ToInt32** (session 4): `fs_number_int32(f64)` is the Number conversion;
  `ToInt32` tests Number first and the `fs_bit_*` fast paths call it
  directly, so bitwise operators on boxed Numbers no longer call ToNumber.
  numeric_locals copies `fs_number_int32` as the units' `fs_number_to_int32`
  (it used to slice ToInt32's body after a `ToNumber` prefix).
- Direct calls through environment slots, numeric returns through pair
  helpers, `$div` and bitwise ops on arithmetic pairs (session 2): see
  git log 6e8b7d22.

## Measurements

spectral-norm (`7.ts` type-erased), `perf stat -e instructions:u` warm,
CPU 15 under the lock; every engine printed 1.274224153:

| n | main (aca8f7c0) | session 2 | QuickJS-NG | V8 jitless |
|---|---:|---:|---:|---:|
| 2000 | 280.1 G | 149.3 G, 6.44 s | 173.0 G, 10.71 s | 5.22 s |
| 4000 | 1162.0 G | 595.1 G, 24.1 s | 692.0 G, 45.29 s | 497.8 G, 23.61 s |

Session 4, same-profile A/B against the merged trunk (`offscript-base4` =
9f074ca3 vs `offscript-s4d` = 7bd55c0a), CPU 14, two warm reps, identical
output:

| Workload | before | after |
|---|---:|---:|
| asm.js-style heap loop (Int32/Uint8/Int8 over a 16 MiB buffer, eval'd) | 8.065 G | 6.577 G (-18.4%) |
| bitwise on boxed property values (`o.c = (o.c ^ o.a) \| o.b & 255`) | 4.000 G | 3.709 G (-7.3%) |
| spectral-norm n=1000, SharedArrayBuffer | 37.23 G | 36.83 G (-1.1%) |
| spectral-norm n=1000, ArrayBuffer | 52.18 G | 50.02 G (-4.1%) |

Zoo A/B, same binaries, CPU 14/15 under the locks (`target/ta/zp/ab4.log`;
scores per rep, instructions are exact repeats where the work is fixed):

| Benchmark | before | after |
|---|---:|---:|
| zlib score / instructions / task s | 1,448 / 1,743.9 G / 105.5 | 1,722 / 1,492.9 G / 86.3 (+19% score) |
| Mandreel instructions (fixed work) | 192.17 G | 180.77 G (-5.9%) |
| Mandreel score, 4 reps | 925, 961, 860, 983 | 850, 894, 930, 1,069 (noise ±10%) |
| NavierStokes score, 4 quiet reps | 4,942, 4,825, 5,253, 5,243 | 4,883, 4,716, 5,117, 5,127 (about -2%) |
| Crypto (rep 2; rep 1 outlier as in session 3) | 2,195 | 2,280 |
| Box2D, Gameboy | 4,652 / 4,813; 7,259 / 6,787 | 4,989 / 4,747; 7,817 / 6,520 |

NavierStokes (plain Arrays) is unresolved: about -2% in four quiet reps,
+2% in two later reps on a disturbed host (all binaries ~3,100). The
store-box change is the only part that touches it; a variant without it
(`offscript-v3`) was measured only in the disturbed round. Restoring
`fs_typedarray_get_f64` calls in the runtime's unhinted paths (`offscript-v2`)
cost Mandreel 8 G instructions, so the direct `_fast` calls stay.

Test262 built-ins/TypedArray, TypedArrayConstructors, Atomics,
SharedArrayBuffer and ArrayBuffer: 5,668/5,668 at both settings. Bitwise,
shift, assignment and compound-assignment directories plus Math/imul and
String/fromCharCode (optimized): 2,138/2,140; the two failures are
`language/expressions/assignment/fn-name-lhs-cover.js` (both modes), which
fails identically on main: `(fn) = function () {}` names the function.

Measuring notes: compare warm runs only (a cold run of a new binary costs
about 60 G more), same-profile builds only (`scripts/agent-cargo.sh` builds
the test262 profile, `target/test262/offscript`). The Octane harness is
time-bounded, so instructions compare only for fixed-work benchmarks.
Peak RSS is 50-60 MiB against QuickJS-NG's 4 MiB: the fixed runtime cost.

Tests: `typedarray-shared-elements`, `typedarray-number-stores`,
`direct-calls-outer-slots`, `toint32-runtime-paths`,
`typedarray-unhinted-paths` (all checked against Node 24; Node is at
`/nix/store/*-nodejs-slim-24.*/bin/node`, and Offscript's `print` takes
one argument).

## Next

1. **Unit-local element fast paths.** The remaining per-access cost in the
   heap loop is the call chain unit -> `fs_element_split_index` (import,
   never inlined) -> `_fast`: `fs_element_split_index` 14% and `_fast` 14%
   self. Units copy only numeric helpers (`numeric_locals::localize`); a
   unit-local copy of a small typed-array read (Object -> Uint8ArrayRecord
   -> LinearBytes, 1/4/8-byte kinds, else the runtime call) would let
   Wasmtime inline it. Watch the 2% output-size gate: one shared helper per
   unit, not inline code per site.
2. **Global variable reads in eval'd global code are very slow**
   (`variablemap_get`, `get_variable_slow`, `fs_global_binding_property`:
   about 60% of a loop that reads `var H32` declared by indirect-eval global
   code; ~5,000 instructions per iteration). Not this lane's area; worth
   handing to whoever owns global bindings.
3. **Unboxed arguments for direct calls** (spectral-norm: boxing `i`/`j`
   for `a(i, j)` and the pair adds on the boxes are about half the time).
   Spectral-norm already beats QuickJS-NG about 2x, so lower priority.
4. zlib's hot code is `eval`ed (dynamic units, unsymbolized in perf), and
   one run is about 110 s on this host.

## Not done, and why

- Widening a small `new ArrayBuffer` to I64Array/I32Array storage when the
  first Float64Array/Int32Array view is created: a storage swap at view
  creation means auditing every method that holds a storage across user
  code (sort comparators, `set`, `map`). Not worth it for a diagnostic
  path; mixed-view patterns favor bytes anyway.
- Making `fs_typedarray_get_f64` itself the full `_fast` body: it would no
  longer be small enough to inline in whole-module builds, so the runtime's
  own callers call `_fast` instead.
