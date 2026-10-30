# TypeScript types as checked hints

`--mode js` checks a program with TypeScript 7 (tsrs), emits JavaScript and
compiles that with the generic backend. Before this work the checker's types
were discarded after checking, so a typed program ran exactly like the same
program with its annotations stripped. This lane feeds those types to the
generic backend as **hints**: facts the backend may speculate on behind a
run-time test, never facts it relies on.

Hints are not proofs. A value disagrees with its static type through `any`,
type assertions (`x as number`), non-null assertions, bivariant method
parameters, index signatures and out-of-bounds reads, optional properties,
`JSON.parse`, and calls from untyped code (other modules' JavaScript, the
runtime calling a callback, `eval`). Every use below therefore tests the value
where it enters typed code and keeps the generic code for values that fail.
**Observable behavior is that of the untyped program in every case**; a wrong,
missing or misattached hint can only cost time or code size.

## Pipeline

```text
TS source --tsrs check--> checker ----collect----> TypeHints (per function, source order)
    |                                                   |
    +--tsrs emit--> JS text --boa parse--> AST --attach (parameter names)--+
                                              |                            |
                                       JAWSM lowering: body address -> Wasm function name
                                              |
                              numeric_locals (typed entries, typed calls) -> ...
```

1. **Collect** (`src/type_hints.rs`, `collect`). After a successful check,
   `checked_javascript_with_hints` (single scripts) and `modules::bundle_file`
   (module graphs, each TypeScript module in bundle order) walk the checked
   AST. For every function with a body (declarations, expressions, arrows,
   methods, constructors, accessors) they record its emitted parameter names
   (TypeScript's `this` parameter is not emitted), a fact per parameter and
   one for the return type. The only fact so far is `Number`: `number`, number
   literal types and their unions, numeric enums. Rest parameters, patterns,
   async functions and generators get none.
2. **Attach** (`attach`). The emitted JavaScript is parsed by boa, which has
   no source positions. A visitor lists every function body with its
   parameter names, in visiting order; the hints are queued per parameter-name
   sequence and taken in order. The emitter keeps each function's parameters
   and source order, so this matches functions one to one. Functions the
   emitter adds (enum and namespace wrappers, the module bundle's wrappers)
   find no queue entry or one with different names. The result maps a body's
   address to its hint; `translate_function_body` (the one place JAWSM lowers
   every kind of function) records the hint under the Wasm function's name in
   `WasmTranslator::translated_function_hints`. A misattached hint is still
   only a hint.
3. **Use** in the generic backend's existing passes, as below.

No type is re-derived from text and nothing is persisted: the side table
lives for one compilation. Plain `.js` input has no hints, so its output is
unchanged. `--no-type-hints` (`run`, `compile`) compiles `--mode js` output
without them, for comparisons.

## Cost model

Measured with `perf stat -e instructions:u` on fixed-work loops (setup-only
runs subtracted), compiled `--mode js` on the trunk merged with
`agent/performance-3` (which keeps uncaptured `let`/`const` bindings in Wasm
locals; without it every loop variable of typical TypeScript lives in a
`Scope` and the costs below are hidden behind about 8,000 instructions per
iteration of scope traffic):

| Operation | Instructions |
| --- | ---: |
| allocating a Number box, collection included | about 360 |
| generic call through `fs_call_scalar` (protocol, `try_table`, dispatch) | about 170, plus boxing its arguments |
| reading a global function binding (`get_variable`) | about 240 |
| empty counted loop iteration | about 45 |

Allocation dominates: every Number argument, every Number result and every
update of a local that is not provably numeric allocates. The hints target
those boundaries.

## Typed entries for Number parameters

JAWSM reads each parameter in the function prologue
(`get_arguments_element`) into an `anyref` local, then the body begins after
`$arguments_declared`. `numeric_locals` keeps proven Numbers in `f64`, but a
parameter can hold anything, so every arithmetic use of it goes through a
guarded helper and every local derived from it with `+` stays boxed.
`type_hints::specialize` uses a hinted Number parameter only when the
prologue reads it directly: a default, a pattern, a rest parameter or an
`arguments` object keeps the function unchanged.

**Inline entries.** A function whose hint names Number parameters gets a
typed copy of its body behind a guard:

```text
prologue (unchanged)
if (p0 is Number) & (p2 is Number) {    ;; one ref.test per hinted parameter
    p0' = ref.cast (ref $Number) p0     ;; typed copy of the rest of the body,
    p2' = ref.cast (ref $Number) p2     ;; every anyref local renamed
    ...rest of the body, renamed...     ;; always returns
}
...rest of the body (original)...
```

Both copies start from the same state (the prologue's writes are copied into
the renamed locals) and run the same JavaScript; only the representation of
the copied locals can differ. Inside the typed copy the hinted parameters
are proven Numbers, so their uses need no test and values computed from them
can live in `f64` locals. A parameter the body never reassigns stays a
non-nullable `(ref $Number)` holding the caller's box: arithmetic reads it
with `struct.get`, and generic uses pass the box on without allocating. Any
other argument (a string through `any`, `undefined` from an out-of-bounds
read, an object from untyped code) fails the test and runs the original
body. The copy is kept only when the numeric pass removes more work from it
(unguarded operations, removed boxes and unboxed locals) than from the plain
copy of the same code, by at least one such item per 64 copied instructions.

**Typed functions.** When the function can also be called without the
execution-context protocol (below), the typed code becomes a separate
function `F_typed` instead, in the typed-call ABI (for at most four
parameters): it receives its arguments as tagged pairs, and its prologue
reads the hinted ones as the Numbers its callers checked them to be (tagged
or boxed). The original function keeps its body, so untyped callers pay
nothing; when the typed function contains a loop and removes clearly
more work than the plain body (a score margin of 4), the original also
forwards Number boxes to it after its prologue (the forward costs a call of
about a hundred instructions, more than a small body saves). Typed functions
get the same per-site property caches (`lookups::read_sites`) as the
functions they copy. `F_typed` is kept only when its own score, minus what
reading the parameters adds, beats the plain body's by the same size margin.

Code growth: one copy of each specialized body (at most 4,096 instructions),
only for functions whose hints pay off. The WAT header reports
`hinted_functions`, `hinted_instructions`, `typed_functions` and
`typed_calls`.

## Typed calls

A call site in a strict hinted function is rewritten when its callee is read
through the name of a function that got a typed function (a binding read by
`get_variable`, a method name read by `fs_get_call_property`, or a binding
local) and it passes at least one Number or typed-call result. Each of its
four argument slots becomes a **tagged pair** `(f64, anyref)`: a Number is
`(value, TAG)`, where `TAG` is the one instance of a struct type no other
type in the module shares; any other value `v`, including `undefined` (a
null reference), is `(0, v)`. The call's name records which slots are known
to be tagged. After code indices are assigned, `typed_calls::install`
inlines the dispatch at each such site:

```text
operands -> locals
required = flags[callee.code]                   ;; one byte per code index: the
if callee is a $Function and required != 0:     ;; slots its hinted parameters read
    if required has slots not known to be tagged:
        each such slot must hold TAG or a Number box (the callee reads either)
    if so: result = call_indirect $fs_typed_code_table[callee.code]
                        (callee, scope, this', slots, count, meta)
otherwise: result = fs_call_scalar(callee, this, decoded slots..., count, meta)
                                                ;; exactly the old call
```

JAWSM passes each argument of a scalar call through a local, so a typed
call's result often reaches the next call as a boxed Number; accepting Number
boxes in required slots keeps such chains (`f(g(x), 1)`) on the typed path.
`this'` is the arrow function's captured `this` when the callee is an arrow,
as the protocol computes it for a strict callee. The typed entry returns a
Number by storing it in the global `$fs_typed_result_number` and returning
`TAG`; the caller reads the global immediately. Consumers that understand
tagged pairs (the addition-pair helpers, typed call arguments, typed
returns) take the result unboxed; others decode it, allocating a box only
then. In `return a(x) + b(x)` neither result nor the sum is boxed; in
`n < 2 ? n : fib(n - 1) + fib(n - 2)` the sum still is, because JAWSM stores
the conditional's value in a local, and such locals stay boxed (below).

Skipping `fs_call_scalar_explicit`'s protocol is unobservable only under
these conditions, checked before a function becomes a typed function:

- the callee is strict, as are its typed callers (TypeScript emits strict
  code), so `global_strict_mode` already has the callee's value;
- it is not a class constructor, async function or generator;
- its body neither reads nor writes `current_function`,
  `current_home_object` or `current_generator_function`, nor calls any
  function that reads them without setting them first (computed over the
  module's call graph): no `arguments` object, `super`, generator creation,
  self tail calls or arrow creation;
- bound functions, proxies, builtins and every other callee have a zero
  flag and take the ordinary call.

Exceptions propagate unchanged: the protocol's handler only restores the
globals, which a typed call never changes.

## Measurements

2026-10-30, Ryzen 9 7950X, `test262` profile, trunk `6e4a6f2` with and
without `agent/performance-3`, before that lane landed. Each program was
compiled once per configuration and run under `perf stat -e
instructions:u` on CPU 31; the table gives the workload in billions of
user-space instructions: the run with the iteration count, minus the same
program compiled with a zero count (Wasmtime compilation, start-up and
setup). Repeated counts agree within about 0.3%; the host was shared with
other lanes, so wall-clock times are not reported. "`.js`" is the emitted
JavaScript with the types stripped, compiled as plain JavaScript; "before" is
`--mode js` on the trunk, "after" with this branch; "native" is the native
subset where it accepts the program (the same code on both bases).

Programs (fixed work; `/*ITER*/` marks the count set to 0 for the
setup-only control):

- `calls`: `numeric(n)` sums `multiplyAdd(multiplyAdd(i, 2, 1), 1, 0)`
  (the `examples/loop.ts` kernel), 20 × 100,000 iterations.
- `m2`: a loop calling `m(i, 2, 1)` with `m(a, b, c) = a * b + c` through a
  `const` alias, 2,000,000 calls.
- `fib`: recursive `fib(27)` with a conditional expression.
- `loop`: `examples/loop.ts`'s `numeric` and `workload` (a record per
  iteration), 10 × 100,000 each.
- `kernel`: a three-point smoothing pass over two 10,000-element
  `number[]`, 200 passes.
- `vectors`: a `Vec` class with `add`, `scale` and `dot` methods, 300,000
  iterations allocating three objects each.
- `navier`: `examples/navier-stokes.ts` with `!` after each `Float64Array`
  read (checked mode enables `noUncheckedIndexedAccess`) and a driver
  stepping 4 frames; native mode compiles the unmodified port.

**With `agent/performance-3`** (`38a1861`, merged into the same trunk for
both columns), which keeps uncaptured `let`/`const` bindings in Wasm locals:

| Program | `.js` | `--mode js` before | after | change | native |
| --- | ---: | ---: | ---: | ---: | ---: |
| calls | 4.883 | 4.878 | 3.786 | -22.4% | 0.031 |
| m2 | 2.059 | 2.060 | 1.091 | -47.0% | — |
| fib | 0.422 | 0.420 | 0.375 | -10.8% | — |
| loop | 6.354 | 6.353 | 5.274 | -17.0% | 0.030 |
| kernel | 3.114 | 3.120 | 2.895 | -7.2% | — |
| vectors | 16.068 | 16.071 | 16.033 | -0.2% | — |
| navier | 38.563 | 38.569 | 38.395 | -0.5% | 0.464 |

Rerun on the trunk at `1287ed3`, which includes `agent/performance-3`,
`--mode js` changed by the same amounts within 0.6 points: `calls` -22.4%,
`m2` -47.1%, `fib` -11.3%, `loop` -17.1%, `kernel` -6.9%, `vectors` -0.3%,
`navier` -0.4%. And on `d8b84e2` (with `agent/fn-tostring`): `calls`
4.889 to 3.793 (-22.4%), `m2` 2.068 to 1.093 (-47.1%), `fib` 0.414 to 0.374
(-9.7%), `loop` 6.375 to 5.286 (-17.1%), `kernel` 3.112 to 2.899 (-6.8%),
`vectors` 16.126 to 16.070 (-0.3%), `navier` 38.575 to 38.406 (-0.4%); plain
`.js` output byte-identical, native `calls` 0.028, `loop` 0.030, `navier`
0.464.

**On the trunk before `agent/performance-3`**, where functions with
`let`/`const` keep `Scope` storage and only `fib` qualifies:

| Program | `.js` | `--mode js` before | after | change | native |
| --- | ---: | ---: | ---: | ---: | ---: |
| calls | 19.909 | 19.901 | 19.899 | -0.0% | 0.031 |
| m2 | 15.261 | 15.262 | 15.256 | -0.0% | — |
| fib | 0.423 | 0.422 | 0.372 | -11.8% | — |
| loop | 23.918 | 23.917 | 23.925 | +0.0% | 0.030 |
| kernel | 33.632 | 33.630 | 33.631 | +0.0% | — |
| vectors | 19.609 | 19.607 | 19.605 | -0.0% | — |
| navier | 161.148 | 161.150 | 161.150 | +0.0% | 0.464 |

Output size and Ferroscript compile instructions (`--mode js`), with
`agent/performance-3`:

| Program | Wasm bytes before → after | compile instructions (G) before → after |
| --- | ---: | ---: |
| calls | 883,437 → 890,745 (+0.8%) | 8.39 → 8.49 (+1.3%) |
| m2 | 882,846 → 889,417 (+0.7%) | 8.38 → 8.47 (+1.2%) |
| fib | 882,472 → 889,662 (+0.8%) | 8.37 → 8.47 (+1.2%) |
| loop | 883,952 → 892,781 (+1.0%) | 8.39 → 8.52 (+1.5%) |
| kernel | 884,439 → 885,767 (+0.2%) | 8.40 → 8.48 (+0.9%) |
| vectors | 885,192 → 892,397 (+0.8%) | 8.40 → 8.51 (+1.3%) |
| navier | 900,874 → 910,645 (+1.1%) | 8.66 → 8.87 (+2.4%) |

Before `agent/performance-3`, the output grew 0.1% (`fib` 0.8%) and compile
instructions 0.8 to 1.2%. Part of the size is fixed: the tagged-pair helpers
and typed-call dispatchers (about 1.3 KB, `kernel`'s whole growth); each
inlined typed call site adds about 200 bytes and each typed function one
copy of its body. Compile time grows with the second analysis of each
hinted function and the module-wide protocol-reader pass.

`calls`, `m2`, `fib` and `loop` gain from typed calls: unboxed arguments,
no execution-context protocol, unboxed results. `kernel` gains from its
hinted parameters (`n` and `weight`, used in every iteration). `vectors`
and `navier` spend their time elsewhere (object allocation and property
access; typed array access, below). Native code remains 80 to 180 times
faster where it applies.

Plain JavaScript compiles byte-identically to the trunk (the six perf-gate
Zoo workloads were compared byte for byte). The merge gate's tool passed:
Zoo workload instructions within ±0.2%, outputs unchanged, compile
instructions +0.1%. Its wall-clock scores of the byte-identical Wasm varied
by up to 35% in either direction between earlier runs on the shared host.
The stratified Test262 sample (shipping configuration) passed 549 of 559
variants, with no variant that passes on the trunk failing.

## Tests: values that contradict their types

`tests/modules.rs` compiles each program with and without its hints and
requires identical output (and, where noted, QuickJS's output for the
emitted JavaScript); each also asserts that the typed code was generated.
`src/typed_calls.rs` counts allocations.

- a string through `any`, `"2" as unknown as number`, `arr[5]!` past the
  end, a JavaScript caller passing an object with `valueOf`, no arguments,
  BigInts, `JSON.parse` results asserted to `{ a: number }`, booleans and
  `null` through `any`, a bivariant method override called through its base
  type, `-0`, `NaN` and overflow;
- an untyped `.js` module importing typed functions, methods and arrows and
  calling them with strings;
- typed calls with arrow and method receivers (including a detached arrow
  field), exceptions thrown through a typed call, `new` on a plain typed
  function through `any`, defaults, `arguments`, closures, `super`,
  generators, a reassigned callee variable, `bind`, and a typed function as
  an `Array.prototype.map` callback (QuickJS's output);
- parameter shapes the hints must not read directly: defaults (including
  one computed from an earlier parameter), rest, object and array patterns,
  optional and more than four parameters, reassigned, captured and shadowed
  parameters, and TypeScript's `this` parameter (QuickJS's output);
- one allocation per typed call instead of two (`i` travels as an `f64`);
- `toString` and `length` of a function with an inline typed entry, of one
  with a separate typed function reached by a typed call, and of an arrow
  created on both a typed and a generic path: the typed copies keep the
  closures' source descriptors (docs/function-tostring.md), so each prints
  the emitted JavaScript's text exactly as without hints.

Plain `.js` input and `--no-type-hints` compile byte-identically to the
trunk: checked for the six perf-gate Zoo workloads.

## Findings and next steps

- **Lexical bindings first.** Before `agent/performance-3`, a function with
  any `let` or `const` kept its parameters and locals in `Scope` storage, so
  typical TypeScript got neither numeric locals nor typed entries: `m2` cost
  about 7,600 instructions per call iteration, 1,000 with that lane and 550
  with these hints on top. That lane was the prerequisite for these hints to
  matter; it has since landed.
- **Accumulators and conditional temporaries.** After typed calls, the
  largest remaining cost in `calls` and `fib` is one Number box per
  iteration: `total += f(i)` and the conditional's result local are written
  from tagged results and additions, which `numeric_locals` keeps boxed. A
  tagged-pair representation for such locals (an `f64` and an `anyref` local,
  decoded only at generic uses) would remove it. Since additions already
  produce pairs, this need not depend on hints.
- **Typed arrays.** `navier` is not call-bound: it runs about 80 times
  native's instructions with `agent/performance-3` because every
  `Float64Array` read decodes eight bytes through the record path and boxes
  the result, and because keys that are not proven Numbers (`x[at + STRIDE]`,
  where `STRIDE` is a top-level `const`) reach `get_property_or_array_value`,
  which converts a Number key to a string and parses it back for typed
  arrays (`NumberToString` and `writeF64AsAscii` in its profile). A
  Number-key fast path there, and a tagged result for typed-array element
  reads, belong to the runtime's typed-array code; `Float64Array` hints could
  then select them.
- **Global function lookups.** A call to a top-level function still reads its
  binding with `get_variable` (about 240 instructions) before the typed
  dispatch.
- **The protocol for untyped code.** The typed-call dispatch skips
  `fs_call_scalar_explicit` only for hinted callees; the same eligibility
  test (strict, no protocol readers) would let plain JavaScript call such
  functions directly.

## Not yet used

- `number[]` and `Float64Array` element types, class field and object
  shapes, `boolean`, `string`.
- Locals whose writes include untrusted values (call results, property and
  element reads) stay boxed: an accumulator updated from a typed call's
  result still allocates one box per update.
- HTTP (`compile --runtime http`), `--link runtime` units and the REPL
  compile without hints.

## Next facts: where they would pay (`agent/ts-hints-2`)

Instructions per operation in a `--mode js` loop on the trunk `1287ed3`
(which includes `agent/performance-3`), 2,000,000 iterations, the empty loop
(48 instructions) subtracted:

| Operation | Instructions | What a fact could remove |
| --- | ---: | --- |
| `new P(1)`, a class with one declared field | ~9,100 | little by itself: most is the generic construct path (a scope and binding declaration per construction, `get_variable` of the class, constructor metadata, the call protocol, field definition, allocation) |
| method call `p.get()` | ~810 | the protocol (~170) through typed calls, for methods without Number parameters too |
| `Float64Array` read / write | ~970 / ~950 | most of it, once element access is cheap (the typed-array lane) |
| `number[]` read / write | ~260 / ~195 | a few dozen: the helper is already inlined; the index conversion, the element box and the guarded use remain |
| property read / write, cached site | ~205 / ~205 | most of it, with fixed slots behind a shape guard |
| `if (flag)` on a boolean | ~32 | at most that |

In `vectors`, three constructions take about half of the 53,000
instructions per iteration; nine property reads and nine field stores about
3,700; three method calls about 2,400. The construct path is generic runtime
and lowering work. Comparisons that feed a branch also convert their i31
result back with `cast_ref_to_i32_bool`, about a third of a property-read
iteration; that is a `numeric_locals` change, not a fact.
