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
parameters): it receives its arguments as tagged pairs, and its prologue reads the hinted ones as Numbers that the
callers guarantee. The original function keeps its body, so untyped callers
pay nothing; when the typed function contains a loop and removes clearly
more work than the plain body (a score margin of 4), the original also
forwards Number boxes to it after its prologue (the forward costs a call of
about a hundred instructions, more than a small body saves). `F_typed` is kept only when its own score, minus what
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
        each such slot must hold TAG or a Number box (which becomes tagged)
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

## Not yet used

- `number[]` and `Float64Array` element types, class field and object
  shapes, `boolean`, `string`.
- Locals whose writes include untrusted values (call results, property and
  element reads) stay boxed: an accumulator updated from a typed call's
  result still allocates one box per update.
- HTTP (`compile --runtime http`), `--link runtime` units and the REPL
  compile without hints.
