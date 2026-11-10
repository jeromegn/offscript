# Built-in fast paths, prelude calls, numbers and typed arrays

Lane: builtin-fast-paths. Branch `agent/builtin-fast-paths`, on trunk
`741bf41b`. It follows docs/builtin-calls.md ("What is left"). Every number
is user-space instructions (`perf stat -e instructions:u`), release builds
(`scripts/cargo.sh build --release`), unit mode (`ferroscript run x.js`, a
cached unit, as Bowser runs page scripts). Per-operation rows are
instructions per iteration of `for (...) { BODY }` inside a function, minus
the empty loop `t = i` (56 on trunk, 36 here: see "Unit-local helpers");
workload rows are `scripts/bench.py run` (N iterations minus zero, per
iteration).

## Summary

| Workload | Trunk | Branch | Change |
| --- | ---: | ---: | ---: |
| `micro-strings` | 102.5 M | 77.5 M | -24.4% |
| `app-text` | 1,256.2 M | 1,119.4 M | -10.9% |
| `app-json` | 3,818.2 M | 2,833.9 M | -25.8% |
| `app-templating` | 648.8 M | 609.1 M | -6.1% |
| `tooling-acorn` | 4,405.9 M | 4,019.7 M | -8.8% |
| `tooling-esprima` | 6,916.0 M | 6,032.4 M | -12.8% |
| `tooling-babel-parser` | 5,776.5 M | 5,271.6 M | -8.7% |
| `octane-zlib` | 234.844 G | 208.291 G | -11.3% |

Per operation (`s` an 8-unit heap string, `x = 2.5`, `h8`/`h32` views of a
1 MiB buffer):

| Body | Trunk | Branch |
| --- | ---: | ---: |
| `t = s.charCodeAt(i & 7)` | 736 | 352 |
| `t = s.charAt(i & 7)` | 817 | 385 |
| `t = s[i & 7]` | 1,310 | 262 |
| `t = s.slice(1, 4)` / `substring(1, 4)` | 1,049 / 1,045 | 728 / 724 |
| `t = s.indexOf("ef")` | 1,051 | 814 |
| `t = s.startsWith("ab")` | 1,123 | 540 |
| `t = a.push(i); a.pop()` | 1,387 | 952 |
| `t = Math.floor(x)` | 475 | 222 |
| `t = Math.imul(i, 31)` | 561 | 258 |
| `t = Math.max(x, i)` | 859 | 236 |
| `t = Math.abs(x - i)` | 494 | 243 |
| `t = '' + i` | 1,377 | 830 |
| `t = String(i)` | 1,057 | 797 |
| `` t = `<${i}>` `` | 2,258 | 1,994 |
| `t = (i * 7) \| 0` / `t = i & 7` | 52 / 52 | 27 / 28 |
| `t = JSON.stringify(o)`, 3 plain keys | 6,910 | 6,909 |
| `t = JSON.stringify(d)`, a `toJSON` beside plain data | 94,204 | 50,827 |
| `t = invoke(f, null, i)` (the preludes' call) | 1,532 | 355 |
| `t = h8[i & 1023]` / `t = h32[i & 1023]` | 345 / 335 | 261 / 265 |
| `h8[i & 1023] = i` | 543 | 455 |

## Call-site intrinsics

`receiver.NAME(args)` with a constant name and an argument count listed in
`jawsm::intrinsics::INTRINSICS` (charCodeAt/1, charAt/1, slice/1-2,
substring/1-2, indexOf/1, startsWith/1, endsWith/1, includes/1, push/1,
pop/0, Map and Set get/1, set/2, has/1, add/1 and delete/1, and Math
floor/ceil/trunc/abs/sqrt/1, imul/min/max/2) reads its callee as every
method call does (`fs_read_method_at`), evaluates its arguments, and then
calls `fs_intrinsic_NAME_N(callee, receiver, args...)` instead of
`fs_call_scalar`. `src/intrinsics.rs` declares those helpers with the
frontend's call as their body (`install_stubs`, beside
`call_arguments::install_stub`, so a unit's view of its runtime has them
too) and, once code indices are final, gives the runtime's (or a whole
module's) helpers a fast path (`lower`, after `call_arguments::lower`):

- **The guard** is the callee's code index: a `Function` whose `func` is
  the built-in's entry in `$fs_js_code_table`. Another realm's copy of the
  built-in shares it; a replaced, wrapped, bound or proxied method, an own
  property of the receiver, a getter or a deleted method never reaches the
  helper with that code (the read already ran). The callee is read before
  the arguments run, as before.
- **The operands** must have the kinds the fast path handles: a String or
  StaticString receiver (ropes take `fs_string_code`, which flattens, as the
  built-in does), Number arguments that are integral where an index is
  needed (fractions, NaN, out-of-range indices and every other kind take
  the call), an Array receiver for push/pop (whose common cases now live in
  `fs_array_push_one` and `fs_array_pop_plain`, shared with the built-ins),
  an Object whose internal slot is a Map's or Set's table for the
  collection methods (the Map built-ins require a Map's, the Set ones a
  Set's, as `fs_collection_receiver` does).
- **Program methods of the same names.** `get`, `set`, `has`, `add` and
  `delete` are common method names. `call_protocol` counts an intrinsic
  site of those as a scalar call: when its callee is the program's own
  unambiguous method, the site keeps its guarded direct call, its operands
  padded to a scalar call's, with the helper as the guard's fallback
  (docs/runtime-builtins-app.md, round 5).
  The fast path computes what the built-in returns without running user
  code, so nothing observable differs; everything else tail-calls
  `fs_call_scalar` with the same operands.
- **Numbers.** The numeric-locals pass calls an `_f64` variant when every
  argument is a proven Number (only the slow path boxes them), and the
  methods whose result is usually a Number have `_split` variants returning
  the element-read pair of src/element_reads.rs, `(number, null)`, which
  arithmetic, comparisons and bitwise operators take without a box. So
  `h = Math.imul(h ^ c, 16777619) >>> 0` allocates nothing.

Not covered: the method read itself. For a string receiver it costs about
270 of `s.charCodeAt(i)`'s remaining 352 (`fs_read_method_at` ->
`fs_read_primitive_holder_at` -> `fs_read_holder_at`), and it reads the
property maps the object lane is restructuring, so this branch leaves it.

Regression: `tests/js/builtin-intrinsics.js` (every intrinsic's fast and slow
cases, conversions with side effects, -0, NaN, ropes, two-byte strings,
replaced, wrapped, bound, proxied, deleted and accessor methods, own
properties, frozen arrays and read-only lengths, array-likes, `new`).

## String elements

`s[i]` converted the Number key with ToPropertyKey and parsed the string
back. `get_property_or_array_value` (after the Array path) and
`fs_get_numeric_index` (after the typed-array path, so neither pays a test)
return the unit at an integral index in range as a one-unit string, pooled
when ASCII. `tests/js/string-element-reads.js`. Trunk does not read an
out-of-range index from `String.prototype` (`String.prototype[7] = 'x';
'ab'[7]` is undefined); that is unchanged.

## Prelude calls: `__es.invoke`

The JSON, URI, case-mapping, Date/ToPrimitive, Intl, Temporal and
AsyncDisposableStack preludes called user functions through
`Function.prototype.call.bind(Function.prototype.call)`: a bound-function
call with a `JSArgs`, then `Function.prototype.call` twice. `__es.invoke(f,
receiver, ...args)` is one built-in (`Function_invoke`) whose scalar entry
(`fs_scalar_invoke`, src/call_arguments.rs) checks the target and calls it
through `fs_call_scalar_this` with the arguments shifted by two, as
`fs_scalar_function_call` does for `call`; it counts one call level. JSON's
reviver walk calls the captured `Reflect.defineProperty`,
`Reflect.deleteProperty` and `Object.keys` directly (none reads its
receiver). `invoke(f, null, i)`: 1,532 -> 355 instructions.
`tests/js/prelude-invoke.js`.

## JSON.stringify below toJSON

The runtime's writer (`fs_json_stringify`, docs/json.md) gave up on the
whole value as soon as anything on the way had a `toJSON`, such as
app-json's dates, and json.js then serialized everything. Without a
replacer function or property list, the general algorithm now offers each
object it reaches to `fs_json_stringify_at(value, gap, depth)`, which
writes it with that depth's indentation and nesting limit when its own
subtree is plain data, and otherwise returns null having done nothing
observable. Its cycle check starts at the given depth: a cycle through
json.js's levels comes back to the value inside the subtree, which then
takes the general path and its TypeError. Reentrant calls from `toJSON` are
safe, since the writer finishes before any user code runs.
`JSON.stringify({at: {toJSON}, list: [1, 2, {q: 3}]})`: 94,204 -> 50,827.
`tests/js/json-tojson-subtrees.js`.

Deliberately not done: calling `toJSON` from the native writer. It would
run user code in the middle of a native walk, which can then neither start
over nor trust its key snapshots, cached prototype checks or (through a
reentrant `JSON.stringify`) its own output buffer.

## Numbers to strings

`NumberToString` wrote every Number through `writeF64AsAscii` in linear
memory. Integers of i32 range (and -0) now write their digits into one
exact ASCII `StringBytes` (`fs_integer_string`), single digits from the
character pool; `ToString` tests for a Number first, and the generic `add`
concatenates a string with a string or a Number at once (ToPrimitive of a
primitive is the value itself). `'' + i` 1,377 -> 830, `String(i)` 1,057 ->
797, `` `<${i}>` `` 2,258 -> 1,994. `tests/js/integer-to-string.js`.

## Unit-local helpers

A unit calls its runtime's functions as imports, which cross into the
runtime's instance and are never inlined. Three changes keep the hottest
small helpers in the unit:

- `numeric_locals::localize` copies the unboxed comparison, arithmetic and
  bitwise helpers a unit calls (`fs_unboxed_*`, generated exactly as the
  runtime's were) as `fs_local_*` and points the unit's calls at them.
- ToInt32 of an f64 (`fs_number_to_int32`) becomes inline code in the unit:
  a magnitude below 2^63 (NaN is not) truncates to i64 and keeps the low 32
  bits, the helper's own first branch; the runtime's helper handles the
  rest. A copy was not enough: zlib's large functions exhaust Wasmtime's
  per-caller inlining budget, and the copy took 14% of its samples.
  `tests/js/int32-conversions.js`.
- `call_protocol::localize_budget` gives the unit `fs_local_call_enter` and
  `fs_local_call_leave` (every marked call runs both), after the landing
  pads.

The empty loop `t = i` (a parameter bound) went from 56 to 36 instructions
and `t = i & 7` from 52 to 28 over it; octane-zlib 233.3 G -> 208.3 G per
iteration from the inline ToInt32 alone. `late_cleanup` recognizes the
copies of comparison helpers, so their i31 results still feed branches
without `cast_ref_to_i32_bool` (missing that made loops 5 instructions
slower in an intermediate build).

## Typed-array elements

`fs_typedarray_get_f64_slow`/`_set_f64_slow` tested storage and kind with
the `wasm!` language's double type tests and reached linear storage of 1-,
2- and 4-byte kinds (an Emscripten heap's views) after failing the wide and
byte tests. `fs_typedarray_{get,set}_f64_fast`, written in WAT by
src/linear_buffers.rs, handle the fixed-length cases with each storage
tested once: linear storage of every kind but binary16, one-byte views of
byte storage and 4-byte views of 4-byte storage; everything else (shared,
detached, length-tracking, resizable, out of range, BigInt) calls the
general function unchanged. A read of a 1 MiB buffer's `Uint8Array`
345 -> 261, a store 543 -> 455. `tests/js/typedarray-element-paths.js` (with
its `.stdout`, Node's output).

## Allocation

Bytes the collector reclaimed (`FERROSCRIPT_TIMINGS=1`, N iterations minus
zero, the same scripts as `bench.py`), and the collections, trunk and branch:

| Workload | Trunk | Branch | Change |
| --- | ---: | ---: | ---: |
| `micro-strings` | 543.0 MB, 300 | 461.7 MB, 255 | -15.0% |
| `app-text` | 491.6 MB, 77 | 374.5 MB, 63 | -23.8% |
| `app-json` | 3,516.1 MB, 67 | 2,612.8 MB, 47 | -25.7% |
| `app-templating` | 738.0 MB, 179 | 677.2 MB, 162 | -8.2% |
| `tooling-acorn` | 280.1 MB, 12 | 280.0 MB, 12 | -0.0% |
| `tooling-esprima` | 344.6 MB, 13 | 324.4 MB, 14 | -5.9% |
| `tooling-babel-parser` | 313.6 MB, 13 | 280.4 MB, 12 | -10.6% |

The savings are argument arrays and bound-call frames (invoke), the JSON
writer's pieces, the boxes of Math and charCodeAt results and arguments
(the `_f64`/`_split` variants), and the linear-memory round trip of integer
strings. Resident memory was not measured separately; no structure grew,
and the runtime's code grows by about 12 KB (below).

## Performance gate

`scripts/perf-gate.py --cpus 16,17 --repetitions 1` against trunk
`741bf41b` (instruction counts are exact; scores and compile seconds were
measured at load average 35-50 and only reported):

| Metric | Change |
| --- | ---: |
| splay / deltablue / raytrace / crypto instructions | -7.1% / -1.2% / -0.5% / -0.1% |
| richards / navier-stokes instructions | +0.0% / -0.0% |
| compile instructions | +0.8% to +1.0% |
| outputs | +0.8% to +1.3% (`print(1)`: 943,177 -> 955,207 bytes) |
| `string-append.scaling` | 4.02 |

Three runs on the loaded host moved scores both ways with unchanged
instructions: deltablue +17.5%, -31.6%, +17.8%; navier-stokes +4.9%,
+5.7%, -18.7% (and its compile seconds +0.2%, -4.3%, +25.5%, with compile
instructions +0.9% every time). The last run reports those two as failures.

The 12 KB of runtime are the intrinsic helpers (18 methods, four variants
for the numeric ones, each a guard, a fast path and the frontend call), the
invoke entry, the typed-array paths and the integer formatter.

## Correctness

- Test262 (`scripts/agent-test262.sh`, compared with `trunk-status.json`):
  built-ins/String, Array, Math, Number, JSON, TypedArray,
  TypedArrayConstructors, Function/prototype/{call,apply,bind} and
  language/expressions/{call,template-literal,addition,bitwise-and,
  bitwise-or,bitwise-xor,bitwise-not}, 15,511 variants: shipping
  configuration 15,485 pass, none of trunk's passing variants regressed;
  without the optional passes 15,470, the 15 others failing the same way on
  the golden trunk build (`e9c81c7b`) in that configuration (Array iteration
  methods' `-c-i-25..27` cases and `value-string-escape-ascii`). The
  stratified sample: 559 of 559 in both.
- `js_regressions` in both configurations, the library tests and the
  pipeline, retained, buffers, modules, CLI and benchmark tests pass.
- New regressions: `builtin-intrinsics`, `string-element-reads`,
  `prelude-invoke`, `json-tojson-subtrees`, `integer-to-string`,
  `int32-conversions` (with `.stdout`) and `typedarray-element-paths` (with
  `.stdout`); the expected outputs are Node's, and every script also passes
  on trunk.

## What is left

- **Method reads of primitives** (`s.charCodeAt`, about 270 instructions,
  now most of an intrinsic call; 6-9% of the parsers' samples in
  `fs_read_method_at` and `fs_read_primitive_holder_at`): a read site could
  cache the holder's validated function behind a cheap check once the
  object lane's property maps settle.
- **Calls with more than four arguments** still allocate a `JSArgs`: JSON's
  reviver (`invoke(reviver, holder, key, value, context)`).
- **Number-returning functions** (`mix`, `hashString` in the templating and
  parser digests) still box their results; a pair-returning entry for
  direct calls is the general form (docs/boxed-numbers.md).
- **Typed-array element calls** remain imports in units
  (`fs_get_numeric_index`, `fs_element_split_index`); about 200 of a
  zlib-style read's 266 instructions are the loop around it, the import and
  the type tests before the fast path.
- **Code size**: the intrinsic helpers and their variants, the typed-array
  paths and the invoke entry add about 12 KB to every program's runtime.
