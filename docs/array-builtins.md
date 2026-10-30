# Array built-ins on dense storage

Status: `Array.prototype` push, pop, shift, unshift, splice, slice, concat,
reverse, fill, forEach, map, filter, some, every, find, findIndex, findLast,
findLastIndex, reduce, reduceRight, sort and flatMap are native functions with
a dense-storage path; indexOf and includes (already native) search dense
storage without `strict_equal` calls for Numbers. Reads of `undefined` compile
to the value when no binding can shadow it, and `-` of a numeric literal to the
negative constant. Lane: builtins-array. Code: `Array_push` and the functions
after it in `vendor/jawsm/src/wasm.rs`, `nativeArrayMethod` in
`vendor/jawsm/prepend.js`, `may_rebind_undefined` and `translate_unary` in
`vendor/jawsm/src/lib.rs`, `scalar_callback_calls` in `src/call_arguments.rs`.
Regressions: `tests/js/array-dense-methods.js`, `undefined-reads.js`,
`undefined-shadowing.js`, `negative-literals.js`.

## Why `variablemap_get` was hot

The benchmark lane's profile of `micro-array-callbacks` had `variablemap_get`
at 44% and `app-proxy` at 31%. Profiled per method on trunk `0999f53` (release
build, `FERROSCRIPT_PERF_MAP=1`), only `sort` had it (39% of samples; forEach
and reduce under 1.5%): the prelude's helpers were already closure bindings in
slots. The lookups were of `undefined`. It is an identifier, so every read was
`get_variable(scope, "undefined")`: a walk through each enclosing scope, then
the global object. In the prelude, the second scope is the prepend.js closure
with about 120 bindings, and `variablemap_get` scans a scope linearly on a miss
(its slot cache only remembers hits). `getSortCompare` reads `undefined` up to
four times per comparison and `createResultProperty` once per element.
`app-proxy` sorts and splices a proxied array (`observedArray`), so it paid the
same. User code pays it too: `x === undefined` in a function cost 150
instructions more than `x === void 0`.

The global `undefined` is a non-writable, non-configurable data property, and no
global declaration can replace it (a lexical one is an early error, a `var` or
function declaration leaves it unchanged). Only a binding of that name in a
scope of the script, `with`, or a direct eval that declares one can intercept a
reference. `may_rebind_undefined` scans the script once: every identifier that
is not an expression reference counts as a possible binding (declarations,
parameters, catch and class names, the vars module wrappers declare for
imports, and conservatively assignment targets and shorthand properties), as
does any `eval(...)` call or `with` statement. Without any, the script's reads
of `undefined` compile to `ref.null any`. Eval code is excluded, since it runs
in its caller's environments. `typeof undefined` and `delete undefined` keep
their own lowering.

## Native methods with a complete fallback

Each method is installed by `nativeArrayMethod(kind, generic)`
(`JAWSM.ArrayNativeMethod`), which returns a native built-in with the
specified name and length that keeps `generic`, the complete algorithm in
JavaScript, in its scope. The native function takes its dense path only when
every step it skips is unobservable, decided before any user code can run, and
otherwise calls `generic` with the same receiver and arguments. Since the
checks have no side effects, falling back repeats nothing observable.

The conditions, each re-read on every call so that no cache needs invalidating:

- The receiver is an `Array`. Its dense cells are authoritative: a populated
  cell is an own writable, enumerable, configurable data element unless the
  array is frozen or sealed (`length_writable` bits 1 and 2).
- Plain storage (`fs_array_plain_storage`) for methods that write: extensible,
  not frozen or sealed, writable length, prototype the intrinsic
  `Array.prototype` while no intrinsic prototype has an indexed property
  (`fs_array_indexed_prototype_clean`). Then each [[Set]], move and
  DeletePropertyOrThrow on an index is a plain store, holes included. An
  array with a property map must also have no hole in the range it moves,
  since the map could hold that index (`fs_array_dense_range`).
- Holes read as absent through `fs_array_plain_hole_safe`; otherwise the
  element takes the complete HasProperty and Get (`fs_array_present_element`).
- The default species (`fs_array_species_is_default`) for map, filter, slice,
  splice, concat and flatMap. Results are fresh intrinsic arrays that no user
  code sees before they are returned, so their elements are plain stores.
- Index arguments (start, end, deleteCount) are Numbers or undefined, whose
  ToIntegerOrInfinity runs no user code.
- concat: every value is a primitive or an Array without a property map whose
  `@@isConcatSpreadable` lookup finds nothing on the intrinsic chain.
- sort: a comparator function, or no comparator and only string values (the
  default order converts others with ToString, which can run user code).

Callbacks may change the array. The iteration methods read the length once and
re-read the storage at every step, so growth, shrinking, refilled holes and a
callback that dirties `Array.prototype` all take the specified path from that
element on. sort copies the present values first (SortIndexedProperties), sorts
them stably (insertion-sorted runs of 8, merged bottom-up), and writes them back
as stores only if the storage is still plain and the length unchanged, through
[[Set]] and DeletePropertyOrThrow otherwise.

Callbacks are called through `fs_call_callback2/3/4`, which behave as the
JavaScript call `callback(a, b, ...)`. With the scalar call ABI,
`src/call_arguments.rs` replaces their bodies with `fs_call_scalar`, so a call
passes the element, the index and the array in Wasm parameters, without an
arguments vector; the remaining allocation per element is the index Number for
indices of 256 and above (the shared small-integer boxes cover the rest).
`src/iterables.js` installs its own flatMap over prepend.js's; it is wrapped the
same way. The generic iteration code no longer needs the null-prototype result
it used to fill (`arraySpeciesDefaultResult`), which wrote each element through
`fs_reflect_set` with a number-to-string key: that path was 7,700 instructions
per element of `map`.

Method lookups on arrays (`a.push`) walked the receiver with `get_own_property`,
which converts the name to a string and parses it as an index. The named-read
walk now skips an Array's own lookup for names that cannot be an index (the
first code unit is not a digit) and reads only its property map, if any.

## Measurements

Release builds (thin LTO), user-space instructions per element operation, net of
the same script with no repetitions: each case runs one method over an
N-element array inside a function, often enough for about 200,000 element
operations. Queue cases (shift with push, unshift with pop, splice of one
element out of and back into the middle) run 1,000 operations on a queue of N;
drain empties a copy with shift. "Trunk" is `agent/perf-calls` `30f392c`
(trunk `54014ee` plus the protocol-free calls this branch merges after) and
"branch" this branch on it. QuickJS-NG Wasm is the benchmark lane's build of
Bowser's page engine in Wasmtime (`bench/qjs-wasm`). The script is
`target/arraybench/abench.py` in this lane's worktree (not committed).

| method | elements | trunk | branch | QuickJS-NG Wasm | trunk / branch | branch / QuickJS |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| forEach | 10 | 3,639 | 763 | 1,087 | 4.8x | 0.70 |
| forEach | 1,000 | 1,804 | 603 | 652 | 3.0x | 0.92 |
| map | 10 | 9,298 | 755 | 1,880 | 12.3x | 0.40 |
| map | 1,000 | 7,633 | 532 | 1,026 | 14.3x | 0.52 |
| filter | 1,000 | 5,111 | 615 | 898 | 8.3x | 0.68 |
| some | 1,000 | 1,863 | 484 | 618 | 3.9x | 0.78 |
| every | 1,000 | 2,365 | 487 | 618 | 4.9x | 0.79 |
| find (`x === -1`) | 1,000 | 2,058 | 494 | 576 | 4.2x | 0.86 |
| reduce | 1,000 | 1,728 | 600 | 653 | 2.9x | 0.92 |
| flatMap | 1,000 | 17,108 | 1,611 | 2,992 | 10.6x | 0.54 |
| sort (comparator) | 10 | 91,972 | 2,294 | 3,074 | 40.1x | 0.75 |
| sort (comparator) | 1,000 | 293,663 | 5,528 | 6,365 | 53.1x | 0.87 |
| indexOf | 10 | 529 | 237 | 190 | 2.2x | 1.25 |
| indexOf | 1,000 | 250 | 73 | 64 | 3.4x | 1.13 |
| slice | 1,000 | 7,240 | 15 | 392 | 476x | 0.04 |
| push | 10 | 8,960 | 1,795 | 1,336 | 5.0x | 1.34 |
| push | 1,000 | 9,384 | 1,908 | 1,018 | 4.9x | 1.88 |
| push then pop | 1,000 | 21,464 | 3,886 | 2,403 | 5.5x | 1.62 |
| shift (queue) | 10 | 26,104 | 3,130 | 2,145 | 8.3x | 1.46 |
| shift (queue) | 1,000 | 829,160 | 10,144 | 2,503 | 82x | 4.05 |
| unshift (queue) | 1,000 | 1,121,206 | 11,201 | 34,132 | 100x | 0.33 |
| splice (queue) | 1,000 | 2,098,232 | 14,520 | 660,847 | 145x | 0.02 |
| drain with shift | 1,000 | 416,874 | 5,587 | 2,027 | 75x | 2.8 |

At 100,000 elements (measured on trunk `0999f53` and this branch on it, before
the protocol-free calls), the per-element costs stay within 20% of the
1,000-element ones except for the O(n) queue operations: shift 79.8 M -> 703 K
instructions per operation (QuickJS 40 K), unshift 109 M -> 803 K (3.1 M),
splice 192 M -> 756 K (65 M), sort 480 K -> 9,750 per element (10,806), map
8,112 -> 719 (1,013). Draining a 20,000-element queue with shift: 8.4 M -> 72 K
per shift (QuickJS 5.6 K).

`x === -1` was a negation and a Number allocation per call before the literal
fold (about 460 instructions). The benchmark lane's array workloads,
instructions per iteration on `30f392c` and this branch on it (three runs,
digests equal to QuickJS's), with QuickJS-NG Wasm and, for reference, trunk
`0999f53` before both:

| workload | trunk `0999f53` | trunk `30f392c` | branch | QuickJS-NG Wasm |
| --- | ---: | ---: | ---: | ---: |
| micro-array-callbacks | 2.073 G | 2.047 G | 0.055 G | 0.061 G |
| micro-array-push | 0.331 G | 0.325 G | 0.061 G | 0.035 G |
| micro-array-queue | 0.807 G | 0.782 G | 0.011 G | 0.121 G |
| micro-arrays | 1.333 G | 1.257 G | 0.110 G | 0.093 G |
| app-functional | 4.708 G | 4.135 G | 1.829 G | 0.972 G |
| app-proxy | 15.825 G | 15.045 G | 1.774 G | 1.315 G |

Peak RSS of `map` over 100,000 elements twice: 47.4 MiB on trunk, 36.5 MiB on
the branch (median of seven); push 35.4 against 36.9 MiB and an empty script
20.8 against 19.8 MiB, within run-to-run spread. The empty program's whole
module grows by 7.9 KB (0.9%).

## Remaining costs

- The call protocol: before the protocol-free calls, `fs_call_scalar_explicit`
  was 45-60% of the samples of a callback loop (forEach, find, map on small
  arrays), the rest of the loop about 5%. Those calls reach callbacks through
  `fs_call_scalar` as they reach JavaScript callees: forEach over 1,000
  elements went from 740 to 603 instructions per element with them.
- Index boxes: indices of 256 and above allocate a Number per callback call
  (copying GC 10-13% of a forEach profile). That is the boxed-numbers lane's.
- shift is O(n): a bulk `array.copy` costs about 7 instructions per moved
  element, because Cranelift copies arrays of GC references element by element
  (`emit_raw_array_or_table_copy` in wasmtime-internal-cranelift 50:
  "FIXME: should add a method to `GcCompiler` to detect when the compiler
  doesn't actually need barriers"); the copying collector needs none, and
  QuickJS's memmove costs about 0.4 per element. Making that copy a memmove
  would make shift, unshift and splice about 15 times cheaper per element. An
  amortized O(1) shift needs a start offset in `Array`, which every reader of
  `Array.array` would add: about 100 sites in `wasm.rs`, the compiler's inline
  element reads (`src/element_reads.rs`, `vendor/jawsm/src/lib.rs`) and the
  HTTP, JSON and Temporal helpers.
- push: each call of a native built-in allocates a JSArgs vector in the scalar
  fallback (built-ins that forward or loop over their arguments are not
  scalar-eligible), and the lookup of `push` on `Array.prototype` is a hash
  lookup with no inline cache (about 15% of a push loop).
- Hole fast paths are off for good once a program creates a second realm:
  `fs_array_indexed_prototype_clean` is agent-wide and cleared then
  (`docs/realms.md`). A per-realm flag would keep them in iframes.
- Default sort of non-string values, toSorted, toSpliced, with, flat and
  copyWithin keep the JavaScript algorithms.
