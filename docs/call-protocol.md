# Calls without the execution-context protocol

Every JavaScript call used to run `fs_call_explicit`'s protocol: save four
globals (`current_function`, `current_home_object`,
`current_generator_function`, `global_strict_mode`), set them for the callee,
convert a sloppy callee's receiver, call it inside a try region and restore the
globals on every exit. Most functions never read those globals. This change
calls such functions directly.

## Cost per call before

Measured with `perf stat -e instructions:u` on fixed-iteration loops (an empty
loop subtracted), whole-module compiles at `3662c9d`, and attributed with
`perf record -e instructions:u` sampling on JIT code (Wasmtime perf map,
`FERROSCRIPT_PERF_MAP=1`):

| Component | Instructions |
| --- | ---: |
| reading a global function binding (`get_variable`, cache hit) | ~157 |
| `fs_call_scalar` (`call_function`'s scalar clone): `ref.test` plus `ref.cast` of the callee, receiver, call | ~35 |
| `fs_call_scalar_explicit` (the protocol): frame, callee-saved registers and spills (~35), realm test, four globals saved, set and restored (~25), kind and strictness tests (~15), receiver conversion (~10), try region (spills around the call), table dispatch (~12) | ~130 |
| callee prologue (`new.target` from `meta`, parameters) | ~25 |
| call with 5 or more arguments: `JSArgs` allocated, generic entry | +~350 |

A call of a function held in a local cost about 200 instructions; through a
global function declaration about 360. Richards spent 28.7% of its JIT
instructions in `fs_call_scalar_explicit` and `fs_call_scalar`.

## Design

`src/call_protocol.rs` runs after code indices are final (`function_tables`,
`call_arguments`). It computes, over the module's direct call graph, the
functions whose execution can read a protocol global as their caller left it
(*observers*):

- a body that reads one directly (in instructions or raw instruction text);
- a body with an indirect call that can enter JavaScript code without the
  protocol (`call_ref`/`call_indirect` on JS signatures and code tables, and
  the dynamic-compilation entry); calls into the RegExp, normalizer and
  Temporal engines, the shared-memory host and the dynamic compiler do not;
- any caller of an observer, except the protocol's own functions (which set
  the globals before calling and restore them) and the call frontends
  (`call_function`, `fs_call_scalar`, `fs_call_scalar_flip`), which give the
  protocol to every unmarked callee.

A JavaScript function whose executed body (its `fs_scalar_body_*`, or the
function itself) neither observes nor writes the protocol globals is *plain*.
Its closures are marked at their creation sites (`translate_function_generic`'s
sequence `new_function`, `fs_function_with_site`/`with_strict`): bit 5 of the
strictness constant. Built-ins created by the runtime's install code
(`new_function` followed by `fs_named_builtin` or `fs_lazy_builtin`, which set
`builtin` bit 0, so they never get receiver conversion) are marked by
`fs_plain_builtin` when their bodies are plain. Units mark their own creation
sites, using the runtime's observers recorded in the manifest
(`call_observers`, manifest version 9).

### The frontend

`call_arguments::frontend` builds `fs_call_scalar` (four scalar argument
slots) in WAT; every exit is a tail call, so it keeps no frame, and it is small
enough for Wasmtime to inline at call sites:

```text
function = br_on_cast_fail func (ref $Function)          ;; one type test
if this is null or function is an arrow: this = function.this
x = function.strict ^ (fs_realm_tag | PLAIN | global_strict_mode)
if x & -224:  return_call fs_call_scalar_explicit(...)   ;; unmarked, or another realm
if x & 1:     return_call_ref fs_call_scalar_flip(...)    ;; only the strictness differs
global.set $fs_scalar_code (function.func)
return_call_indirect $fs_scalar_code_table (function.scope, this, args...)
```

Not a function: `return_call_ref` to a helper that throws the TypeError. The
cold exits go through constant function references because Wasmtime inlines
small direct callees, and the inlined throw (its allocation) or the flip
function would give the hot path a frame.

`fs_call_scalar_flip` sets `global_strict_mode` to the callee's strictness,
calls it in a try region and restores the strictness on every exit (the
`JSException` and `GeneratorReturn` handlers rethrow), as the protocol would.
A sloppy script calling a class method takes it.

`call_function` (the `JSArgs` entry the runtime uses for callbacks, getters
and more than four arguments) has the same test in the DSL; its strictness
mismatches take the protocol.

The scalar signature no longer passes the callee's code index: the shared
fallback (`fs_scalar_fallback`, for callees that need a real `JSArgs`) reads
it from `$fs_scalar_code`, which both dispatchers set immediately before
`call_indirect`. That leaves four stack arguments, the frontend's own, so its
tail call needs no larger frame.

### Self tail calls

A function whose body contains a `return_call` of its own generic entry
(strict named self tail calls, and the identity guard that every dynamic
tail call `return f(...)` gets, docs/test262-strict-self-tail-calls.md) used
to keep only the generic entry, so every scalar call of it went through
`fs_scalar_fallback` and allocated a `JSArgs`: 137 of acorn's 372 functions
(`isIdentifierChar`, `isIdentifierStart`, the parser's `current`), 545 K
argument arrays per iteration. Such functions now get scalar bodies like any
other; the self tail call still enters the generic entry, whose adapter for
these functions ends in `return_call_indirect` of the scalar body instead of
`call_indirect`, so tail recursion keeps a constant stack
(`tests/js/scalar-self-tail-calls.js`: 200,000 levels). Instructions per
iteration, test262-profile build: `tooling-acorn` -1.7%,
`tooling-babel-parser` -2.7%, `octane-typescript` unchanged; the fallback's
argument arrays fell from 545 K to 136 K (acorn) and 382 K to 165 K (babel),
the rest being `Array.prototype.push`.

### Receivers

The protocol converts a sloppy callee's receiver (OrdinaryCallBindThis:
globalThis for undefined, a wrapper for primitives). A plain sloppy function
that reads `this` converts it in its prologue instead:

```text
if this is null: this = globalThis
else if !(this is Object): this = call_ref fs_sloppy_receiver(this)
```

The conversion is idempotent (`fs_sloppy_receiver` returns objects and
globalThis unchanged), so a protocol call that converted it already sees no
difference. The cold call goes through a constant reference so that Wasmtime
does not inline it into every such function (inlined, it used the caller's
inlining budget: crypto's `am3` stopped inlining its arithmetic helpers,
+0.8% instructions). Arrows never convert (the frontend passes their captured
receiver), and built-ins receive their receiver unchanged, as before.

### `Function.prototype.call`

`f.call(t, a, b)` used to run the protocol twice: once for the built-in
(`Function_call`, through the shared fallback, which allocated a `JSArgs`),
which then copied its arguments into a second `JSArgs` and called
`fs_call_explicit`. Its scalar-table entry is now `fs_scalar_function_call`:
it checks the target and tail-calls `fs_call_scalar_this` (the frontend
without `call_function`'s "missing receiver is the function's own" rule,
since `fs_call_explicit` passes `t` on as given) with the arguments shifted
by one. The target gets exactly the call `fs_call_explicit` gave it: an
arrow keeps its captured receiver, a sloppy callee converts `t`, and an
unmarked callee gets the protocol. `tests/js/call-protocol-function-call.js`
covers receivers, argument counts, arrows, bound functions, Proxies,
built-ins, `call.call` and the TypeError for a non-callable target.

### The call depth budget

The recursion guard (docs/stack-overflow.md) counts calls in
`fs_call_explicit`, which marked calls skip. They count themselves, without a
try region:

- A marked function's body (and a marked built-in's) starts with
  `fs_frame_budget = fs_call_enter()`: load the budget, throw the RangeError
  when none is left (through a constant reference, so the inlined helper
  stays small), store it less one. Before every `return` (and `return_call`,
  and at the end of the body) `fs_call_leave(fs_frame_budget)` writes back the
  value it saw. `fs_call_explicit` takes no level for a marked callee, so a
  call counts once on every path. `Function.prototype.call`'s scalar entry
  takes its own level, as the built-in did.
- An exception leaves the levels it passed taken. Every landing pad gives its
  frame's level back: `call_protocol::landing_pads`, after every other pass,
  gives each function with a try region a `fs_frame_budget` (the counted
  body's, or the budget saved at entry) and writes it back first thing in
  every handler: JavaScript `catch` and `finally`, the protocol's handlers,
  the runtime's (job loops, iterator closing, promise reactions) and, since
  each resumption is a call that saves anew, generator and async frames.
  Within a frame the budget only changes during calls, which give back what
  they took on normal return, so the value at entry is the value at every try.
  The host's entry points (`wasi:cli/run`, `ferroscript.setup`, units'
  entries, and the other exports that run guest code) get a handler that does
  the same and rethrows to the host.
- A body is marked only if it can count: nothing calls it directly (that
  would count a call the protocol does not), and all its returns are
  instructions the pass can see (none in raw text).

The depth at which the RangeError comes is the trunk's on every path
measured: plain, strict, method, constructor, class method, getter, Proxy
trap and `try`/`finally` recursion 997 levels, `[1].map(f)` 333,
`f.call(null)` 499. Marked frames are smaller: with the limit removed
(`--max-call-depth 0`, 2 MiB stack), plain recursion reaches 10,050 levels
before Wasmtime's trap (trunk 5,675), getters 2,250 (2,000), Proxy `get`
2,375 (2,100), `map` 1,775 (1,375), so the default limit of 1,000 keeps at
least the trunk's headroom.

### Direct calls

A call whose callee is read through a name (`get_variable`, `fs_global_get`
or a binding local) that exactly one marked function has (`$f-N` is named
`f`, so mostly a function declaration) calls that function's scalar body
directly when the value read is that function (`call_protocol::direct_calls`):

```text
callee = <the name, read as before>
f = fs_direct_target(callee, CODE)   ;; Function with code CODE, marked, of the
                                     ;; running realm and strictness, or null
if f is null: fs_call_scalar(callee, ...)          ;; exactly the old call
else:         fs_scalar_body_f(f.scope, this, ...) ;; a direct call
```

The check is on the value actually read, so it holds whatever rebinds the
name: assignment, `globalThis.f = ...`, `defineProperty`, a later script's
declaration or another realm's function (agent/global-reads' "Design 1").
A direct call costs no table dispatch and lets Wasmtime inline small
callees. Operands both branches evaluate (one runs) are locals, globals
(pooled constants), constants or a local Number boxed. Only the program's
own functions get direct sites (`JAWSM::program_functions`): the runtime's
preludes would add about 16 KB to every program. Units are all program.

### Parameters without a parameter environment

A function whose parameters are not simple gets a separate parameter scope
(`fs_predeclare_parameter`), which keeps every binding in a dynamic scope,
always creates an `arguments` object (whose `callee` reads
`current_function`, so the function is never marked) and is opaque to the
binding optimizer. A trailing rest identifier is not a parameter
expression, and a default that creates no closure, contains no `yield`,
`await`, `super`, `arguments` or `eval`, and reads no parameter at or after
its own position and no name the body declares cannot observe the parameter
scope; such lists now take the simple path, where the binding optimizer
keeps the bindings in locals and drops an unread `arguments` object.

## Why it is unobservable

During a marked call:

- nothing reads `current_function`, `current_home_object` or
  `current_generator_function` before something sets them: the callee does
  not, nor anything it calls directly; dynamic calls go through the frontends,
  which give unmarked callees the full protocol;
- `global_strict_mode` holds the callee's strictness (the comparison or the
  flip ensures it), and the callee belongs to the running realm (its tag);
- nothing changes the protocol globals without restoring them: only the
  protocol's functions write them (class static blocks write
  `current_home_object` and restore it in a finally), and a marked body
  writes none. So no handler is needed: exceptions leave the globals as the
  caller had them.

Functions using `arguments` (which records `current_function` as `callee`),
`super`, arrow creation (captures the home object), generators, self tail
calls and direct eval are observers and keep the protocol.

`tests/js/call-protocol-fast-path.js` covers receivers of sloppy and strict
callees (missing, primitive, method, arrow, `call`/`apply`/`bind`), strictness
in both directions across throws, `arguments`, `new.target`, `super` and
generators after plain calls that throw, constructors, recursion, closures,
callbacks, Proxy `apply`, getters, function creation and source text.

## Measurements

Instructions per call (`perf stat -e instructions:u`, whole modules, an empty
loop subtracted, 4,000,000 iterations, native-code cache disabled), release
builds of trunk `93595ce1` (with the call depth guard and performance-5's
method sites) and of this branch on it:

| Call | Trunk | Branch |
| --- | ---: | ---: |
| local function `g(o)` | 195 | 96 (-51%) |
| nested declaration `inner(o)` | 195 | 93 (-52%) |
| closure | 225 | 128 (-43%) |
| arrow | 183 | 98 (-47%) |
| global function declaration, 0-4 arguments (~158 of it the global read) | 353 | 253 (-29%) |
| global function, 5 or 6 arguments (`JSArgs`) | 660-705 | 573-621 |
| strict callee from sloppy code (flip) | 347 | 314 (-10%) |
| `add(i, 1)` returning a Number | 585 | 498 (-15%) |
| `obj.m(o)`, own method | 398 | 275 (-31%) |
| `p.m(o)`, prototype method | 579 | 486 (-16%) |
| class method from sloppy code (flip) | 549 | 519 (-6%) |
| `this.n(a)` inside a class method | 554 | 512 (-8%) |
| recursive `fib(10)`, per call | 669 | 559 (-16%) |
| `f.call(o, o)` | 1,906 | 1,305 (-32%) |
| `new K(o)` | 2,625 | 2,537 (-3%) |
| `arguments.length` (protocol) | 1,218 | 1,223 |
| `...rest` (protocol) | 2,352 | 2,358 |

The budget costs a marked call about 9 instructions (`fs_call_enter`'s load,
test, subtract and store, the local, and `fs_call_leave`'s add and store):
before it, the branch's local call was 85 instructions.

`scripts/perf-gate.py` on release builds against trunk `93595ce1` (CPUs 24
and 25): workload instructions richards -4.0%, deltablue -7.0%, splay -2.1%,
navier-stokes -1.2%, crypto -0.9%, raytrace -0.5%; outputs +1.0% to +1.4%
(about 15 bytes per counted function: 853 in `print(1)`'s runtime); compile
instructions +3.4% to +3.6% (the marking pass takes about 19 ms and the
landing pads 4 ms of a `print(1)` compile; the rest is the larger output).

## What is left

- Reading a global function binding costs about 158 instructions per call
  (`get_variable`), more than the call itself now; method lookups through a
  prototype about 450 (`p.m(o)`). Both are property and binding reads.
- Functions with a rest or default parameter keep their parameters in a
  dynamic scope and always create an `arguments` object (`declare_arguments`
  in `translate_function_generic`), whose `callee` reads `current_function`:
  2,700 instructions per call, 520 of them the protocol. Declaring
  `arguments` only when the parameters or body contain it (or a direct
  `eval`, including in nested arrows) would make most of them plain.
- `Array.prototype.push` is prelude JavaScript using `arguments`: every call
  takes the protocol, the shared fallback's `JSArgs` and an arguments object
  (DeltaBlue's `OrderedCollection.add`).
- `new K(o)` costs about 2,700 instructions, mostly object creation, the
  constructor's first property store (`fs_compact_store`, transitions) and
  `fs_proxy_record` tests; the per-construction `FunctionMetadata`
  allocation could pass the constructor itself as `meta`.
- Calls with more than four arguments allocate a `JSArgs`; `Function.prototype.apply`
  and `Reflect.apply` still take the protocol twice.
- Direct calls of statically known callees (declarations a function never
  reassigns) would skip the frontend's cast and table dispatch and let
  Wasmtime inline small callees.
