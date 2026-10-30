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

## Typed entries for Number parameters

JAWSM reads each parameter in the function prologue
(`get_arguments_element`) into an `anyref` local, then the body begins after
`$arguments_declared`. `numeric_locals` keeps proven Numbers in `f64`, but a
parameter can hold anything, so every arithmetic use of it goes through a
guarded helper and every local derived from it with `+` stays boxed.
`type_hints::specialize` uses a hinted Number parameter only when the
prologue reads it directly: a default, a pattern, a rest parameter or an
`arguments` object keeps the function unchanged.

A function whose hint names Number parameters gets a typed copy of its body
behind a guard:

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
body. The copy is kept only when the numeric pass removes strictly more work
from it (unguarded operations, removed boxes and unboxed locals) than from
the plain copy of the same code.

Code growth: one copy of each specialized body (at most 4,096 instructions),
only for functions whose hints pay off. The WAT header reports
`hinted_functions` and `hinted_instructions`.

## Not yet used

- Return types, and Numbers across calls: every call still boxes its Number
  arguments and result and runs `fs_call_scalar`'s execution-context
  protocol.
- `number[]` and `Float64Array` element types, class field and object
  shapes, `boolean`, `string`.
- Locals whose writes include untrusted values (call results, property and
  element reads) stay boxed.
- HTTP (`compile --runtime http`), `--link runtime` units and the REPL
  compile without hints.
