# Calls into built-ins, case mapping and equality

Lane: perf-builtins. Branch `agent/perf-builtins`, on trunk `b14156e7`.
Every number here is user-space instructions (`perf stat -e
instructions:u`), unit mode (`ferroscript run x.js`, as Bowser runs a
cached script). Per-operation rows are instructions per iteration of
`for (...) { BODY }` inside a function, minus the empty loop `t = i`
(test262-profile build; its Wasm is the release build's). Workload rows are
per iteration (N iterations minus zero), release builds.

## Summary

Release builds of trunk `b14156e7` and of this branch, instructions per
iteration (N iterations minus zero, unit mode, CPU 24):

| Workload | Trunk | Branch | Change |
| --- | ---: | ---: | ---: |
| `micro-strings` | 212.4 M | 103.3 M | -51.4% |
| `app-text` | 2,377 M | 1,647 M | -30.7% |
| `app-templating` | 1,426 M | 1,172 M | -17.8% |
| `app-mapset` | 1,377 M | 1,223 M | -11.1% |
| `app-json` | 4,481 M | 4,080 M | -9.0% |
| `tooling-acorn` | 4,898 M | 4,751 M | -3.0% |
| `tooling-babel-parser` | 7,047 M | 6,894 M | -2.2% |
| `tooling-esprima` | 6,997 M | 6,902 M | -1.4% |

`scripts/perf-gate.py` against trunk (CPUs 16-17): workload instructions
richards -9.6%, crypto -3.1%, splay -2.1%, navier-stokes -1.2%, deltablue
-0.6%, raytrace -0.4%; compile instructions -0.2%, outputs -0.1%,
`string-append.scaling` 4.02. A first run at load average 78 failed on
`richards.score` (-33.9% with 9.6% fewer instructions, while splay's score
rose 52%); the rerun at load 9-22 passed (richards +7.3%).

## Map and Set methods

`fs_collection_method` and `fs_collection_getter` installed Map's and Set's
methods, but `call_protocol::builtin` only knew `fs_named_builtin` and
`fs_lazy_builtin`, so `m.get(k)` took the whole protocol
(`fs_call_scalar_explicit`, 12% of app-mapset). Both are now creation
patterns; the getter returns its function so the mark can follow it.

The method itself was never served from the read site's cell: a Map is an
`Object` whose `value` holds its `CollectionTable`, and the site paths took
only `value == null`. `fs_read_named_property_miss` now treats every value
for which named reads are ordinary (`fs_plain_object_value`: Maps, Sets,
Dates, RegExps, Errors, Promises, boxed primitives other than strings) as a
plain Object. Proxies, typed arrays and String wrappers keep the complete
lookup. Regression: `tests/js/collection-method-calls.js`.

| Body | Before | After |
| --- | ---: | ---: |
| `t = m.get('a')` | 1,268 | 725 |
| `t = m.has('b')` | 1,678 | 1,135 |
| `m.set(i & 15, i)` | 1,382 | 839 |
| `t = s.has(i & 3)` | 1,391 | 849 |

## Strictness-agnostic built-ins

Built-ins are created sloppy (`Function.strict` bit 0 clear), so every call
of one from strict code (class bodies, modules, `"use strict"` bundles: the
tooling workloads) took `fs_call_scalar_flip`, which saves, sets and
restores `global_strict_mode` around the call inside a try region: about 57
instructions, and 5-9% of the tooling profiles' samples together with
flips between user functions.

`call_protocol` now also follows reads of `global_strict_mode` through the
direct call graph. Functions that write it (the protocol, the flip, and
everything that saves, sets and restores it) and the dispatchers stop the
propagation: their callees run with their own strictness. A plain built-in
that cannot read it gets bit 6 (`AGNOSTIC`, `fs_agnostic_builtin`); the
frontends flip only when `strict & 65 == 1`, and `call_function` calls such a
built-in directly in either mode.

Every built-in reached a read through `create_error`, which assigned the new
error's own `constructor` with `set_property_value`, whose rejection
consults the strictness. It now assigns with the strictness switched to
sloppy (as built-ins always ran), so errors do not depend on the caller's
mode; with a read-only `constructor` on an error prototype, strict code used
to recurse until the stack ran out (`fs_assignment_rejected` making another
error). 372 of the 390 marked built-ins are agnostic; the others set
properties (RegExp `lastIndex`, `defineProperty`, `freeze` and `Reflect.set`
through Proxies, `Array.from`, `Array.prototype.sort`). Regression:
`tests/js/builtin-call-strictness.js`.

| Body, strict caller | Before | After |
| --- | ---: | ---: |
| `t = s.charCodeAt(i & 7)` | 584 | 527 |
| `t = Math.floor(x)` | 323 | 266 |
| `t = a.indexOf(3)` | 606 | 549 |
| `t = m.get('a')` (with the step above) | 1,267 | 726 |

## Case mapping

`toUpperCase`/`toLowerCase` were prelude JavaScript walking code points
through a bound `Function.prototype.call`, with a chunk writer and a table
lookup per changed unit: 114,000 instructions for a 9-unit ASCII string.
They are native built-ins now (`String_toUpperCase`, `String_toLowerCase`,
made by `JAWSM.StringCaseMethod` with the prelude's function as the general
fallback, which receives the converted string, so `ToString` runs once).
`fs_bytes_case_fast` maps strings whose units are below 0x100 and map
within one byte (all lowercase mappings; all uppercase ones but µ, ß and ÿ)
in one pass, copying the unchanged prefix, and returns the input when
nothing changes. Regression: `tests/js/case-mapping-one-byte.js`.

`s.toUpperCase()`, 9 units: 114,000 -> 1,220. micro-strings: 214 M -> 105 M
per iteration.

## Equality

`strict_equal` tested types pairwise in a fixed order, so an object against
`null` or two Arrays passed every test (about 280 instructions), and
`typeof x === 'string'` allocated a `StaticString` for typeof's result
before comparing literals.

- `src/equality.rs` replaces the runtime's `strict_equal` with WAT: two
  Objects by identity first; then Numbers by value, strings by units (a
  literal pair by offset and length before the memory comparison), BigInts
  through the general comparison (`fs_strict_equal_general`, the former
  body), and every other kind by reference (`ref.eq` after casts to `eq`,
  which a host reference fails: it equals nothing, as before).
- `type_of` returns one shared literal per kind (`fs_typeof_kind`).
- The compiler lowers `typeof x === 'name'` (and `!==`, `==`, `!=`, either
  order) to `fs_typeof_is(x, kind)`; a Function's kind goes through
  `type_of`, which the Test262 adapter extends for `[[IsHTMLDDA]]`.
- `x === undefined` is `ref.test nullref`; `x === null`, `true` or `false`
  is `fs_is_immediate`; `x == null` and `x == undefined` are
  `fs_loose_nullish` (which asks `loose_equal` for Functions, again for
  `[[IsHTMLDDA]]`).
- `late_cleanup` turns `cast_ref_to_i32_bool` of a comparison into
  `i31.get_u` (`!==` into the positive comparison and `i32.eqz`), and of
  `ref.i31` of an i32 boolean into nothing.

Regression: `tests/js/strict-equality-kinds.js`.

| Body | Before | After |
| --- | ---: | ---: |
| `t = o === p` (Objects) | -8 | -34 |
| `t = a === b` (Arrays) | 233 | 42 |
| `t = o === null` | 284 | -66 |
| `t = o === undefined` | 36 | -81 |
| `t = typeof o === 'string'` | 141 | 12 |
| `t = typeof o === 'object'` | 128 | 12 |
| `t = s === 'abc0'` (String, other length) | 115 | 114 |

(Negative: cheaper than the loop's own `t = i`, which stores a Number.)
The `i31.get_u` rewrite also applies to the loop's own `i < n`: the empty
loop went from 168 to 143 instructions per iteration.

## What is left

Measured per call on the base, release (`t = ...` loop minus `t = i`):
`s.charCodeAt(i)` 527, `s.charAt(i)` 608, `s[i]` 1,092, `s.indexOf('ef')`
840, `s.slice(1, 4)` 851, `s.split(',')` 3,512, `a.push(i)` 960,
`Math.floor(x)` 255, `Math.max(x, i)` 638, `String(i)` 828, `'' + i`
1,167, `s + s` 1,477, a 3-part template 2,736, `f.call(null, i)` 1,033,
`JSON.stringify` of a 3-key object 7,843.

- **Intrinsics for the hottest methods.** A call site whose callee is read
  as `charCodeAt`, `charAt`, `slice`, `indexOf`, `push`, `Math.*` could
  test the read function's code index (`Function.func`, realm-independent
  and unforgeable: a clone with the same code runs the same body) and run a
  Wasm fast path for the common receiver and argument kinds, falling back to
  the call. That skips the frontend (about 100), the scalar body's prologue
  and the generic argument conversions; charCodeAt's body alone is 2-4% of
  the tooling profiles.
- **Prelude `invoke`.** JSON, URI, Intl and Temporal preludes call through
  `Function.prototype.call.bind(Function.prototype.call)`: two protocol
  runs and argument vectors per call (`fs_call_scalar_explicit` 8% of
  app-json). A scalar `__es` entry like `fs_scalar_function_call` would
  make them one frontend call. `JSON.stringify` also leaves its native path
  for any `toJSON` (app-json's dates).
- **Number to string** (`'' + i`, `String(i)`) goes through
  `writeF64AsAscii` and linear memory even for small integers.
- **String indexing** `s[i]` costs twice `charCodeAt` (generic element read).
- **Concatenation** of short strings (`s + s`, 1,477) and templates.
- **zlib**: `fs_number_to_int32`, `fs_typedarray_get_f64_slow`, bit
  operators on unboxed pairs.
