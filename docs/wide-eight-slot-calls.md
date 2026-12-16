# Eight-slot calls, direct wide calls and RegExp strictness

Recursive renderers pass many arguments. Preact's `_renderToString` is
`function z(e, r, o, a, l, g, b, x)`, and one Preact SSR request makes about
160 calls to it. This document covers three changes to the call path that such
code takes:

- calls with five to eight arguments no longer allocate an argument vector;
- a function's own name can call its eight-slot body directly;
- RegExp methods no longer switch the strictness around each call from strict
  code.

Each fast path is guarded. When its guard fails, the call takes the previous
general path.

## Eight argument slots (`src/wide_calls.rs`)

The four-slot scalar ABI (`fs_call_scalar`, `call_arguments.rs`) does not
change. The wide ABI next to it now has eight slots instead of six:

- `$fs_wide_code_table` entries and `fs_scalar_body_*` wide bodies take
  `(scope, this, a0..a7, count, meta)`.
- `$fs_call_wide8` is the eight-slot frontend. It has the same checks as the
  six-slot frontend had: Function cast, receiver normalization, and the
  PLAIN/AGNOSTIC/realm test. A protocol callee goes to the cold path.

The frontend (`crates/wasm-runtime/src/oxc.rs`) emits wide calls in two forms:

- 5 or 6 arguments: a six-slot `$fs_call_wide` call;
- 7 or 8 arguments: `array.new_fixed $JSArgs n` followed by `$call_function`.

Passes that run before `lower` slice call operands by the callee's signature,
for example `bindings::analyze`. So `$fs_call_wide` keeps its six-slot
signature until then. `lower` first rewrites every site in the module
(`widen_sites`):

- **Six-slot site** (`..a5, i32.const n, meta, call $fs_call_wide`): two
  `ref.null any` slots go before the count, and the site calls
  `$fs_call_wide8`.
- **Vector site** (`..a{n-1}, array.new_fixed $JSArgs n, meta, call
  $call_function`, n = 7 or 8): the vector allocation becomes `8 - n` null
  slots and `i32.const n`, and the site calls `$fs_call_wide8`.

Operands stay where they were and run in the same order. A `new` site's
metadata local is the same `meta` operand, so the same rewrite covers
constructor calls. In a runtime, `$fs_call_wide` becomes a forwarder that
pads two slots and tail-calls `$fs_call_wide8`, for any site that `lower`
did not see.

### Eligibility

`lower` previously kept the JSFunc ABI for two kinds of function.

- **Functions with any loop.** This rule is removed. The slots are ordinary
  parameters, so they die at their last read. Each call saves the vector
  allocation, the bounds-checked `get_arguments_element` reads and the
  generic dispatch. The perf gate below shows no Zoo instruction regression
  above 0.2%, and crypto improves.
- **Functions with a self tail call** (`return z(...)` in strict code).
  These still may not go through an adapter, because each iteration would
  add a frame. Now the wide body calls itself instead:
  - `call_arguments::self_calls` is `scalar_self_calls` with a width
    parameter.
  - It rewrites each `local.get $parentScope, this, operands,
    array.new_fixed $JSArgs n, ref.null, return_call $self` into
    `return_call $fs_scalar_body_self` with padded slots and the count.
  - A function keeps the JSFunc ABI only when one of its self tail calls
    has another shape.

`_renderToString` has four self tail calls, all with plain operands. It now
gets an eight-slot body.

### `Function.prototype.call` beyond four arguments

`fs_wide_invoke` serves `f.call(receiver, ...)` through the wide table. It
forwards the slots after the receiver to `fs_call_scalar_this`, which has
four slots. A count above 6 (the receiver plus more than four arguments)
now tail-calls `$fs_wide_fallback`. That function builds the vector and runs
`Function_invoke`'s JSFunc body, so no argument is dropped.

`call_adapters::shape` matches eight-slot adapters by `wide_calls::WIDTH`.
Without that, it would stop sharing them.

## Direct calls of wide bodies (`src/call_protocol.rs`)

`direct_calls` already calls a named function's four-slot body directly
when a guard proves that the callee value is that function. Eight-slot
bodies now get the same treatment, through a separate and simpler path
(`wide_direct_call`):

- `wide_direct_targets` maps a name to its single marked eight-slot body
  (`name_targets` with `wide`). The four-slot map keeps its own uniqueness,
  so its existing hints do not change.
- The site must have this shape: a `$fs_call_wide8` call whose callee is a
  local holding a name hint (a module constant or variable read, or a
  binding local), whose receiver is null, and whose operands are all
  duplicable.
- The rewritten site runs `fs_direct_target` (or
  `fs_local_direct_agnostic_target` for an `AGNOSTIC` body) on the current
  callee value.
  - On a hit, it calls `fs_scalar_body_*` with the callee's scope and the
    same operands.
  - On a miss, it runs the original `$fs_call_wide8` call.

This is safe for the following reasons:

- **Live bindings.** The guard reads the binding's value at each call, so
  reassigning the name sends calls to the generic path. The regression
  test reassigns a recursive function in the middle of a recursion.
- **Stack depth and `Error.stack`.** A marked body counts its own frame
  (`counted`, `fs_call_enter`), just as it does when called through the
  frontend. Recursion still throws `RangeError` at the configured depth.
  The direct call is a real Wasm frame, so `Error.stack` keeps it.
- **Strictness and realm.** The non-agnostic guard checks the callee's
  strictness and realm against the running ones, as for four-slot direct
  calls.

In `_renderToString`, all four recursive `z(...)` calls and the self tail
calls now skip both `$fs_call_wide8` and the indirect table dispatch.

## RegExp methods and the strictness flip (`src/call_protocol.rs`)

A marked built-in that cannot read the strictness global is `AGNOSTIC`.
Strict code calls it directly. Every other marked sloppy built-in goes
through `fs_call_scalar_flip`, which sets the strictness for the call and
restores it on every exit, inside a try region.

Most built-ins are already `AGNOSTIC`. This includes `Array.isArray`,
`Array.prototype.slice`, `Set.prototype.has` and `Function.prototype.call`:
calls through `call_function` and the other dispatchers set the callee's
strictness, so the strictness graph does not follow those calls. The
remaining flips in the Preact profile were RegExp methods (`g.test(e)` in
the escape function, attribute-name tests in the renderer). Every RegExp
method reaches `fs_regexp_set_last_index_cell`:

1. When the target has no own `lastIndex` cell, that helper falls back to
   `set_property_value`.
2. `set_property_value` calls `fs_assignment_rejected` on a failed write.
3. `fs_assignment_rejected` reads `$global_strict_mode`.

The specification writes `lastIndex` with `Set(R, "lastIndex", v, true)`. A
failed write throws whatever the caller's strictness. So the helper is
listed in `THROWING_SETS`, and the strictness graph does not follow its
edges (context still does, because the helper can call a setter). The RegExp
methods then become `AGNOSTIC`. The fallback now uses the caller's
strictness instead of the forced sloppy strictness that the flip installed:

- a sloppy caller gets the same result as before;
- a strict caller gets the specified TypeError instead of a silent failure.

The own-cell path already throws for every caller. Other built-ins whose
strictness reads are real stay non-agnostic, for example `Reflect.set`,
`Object.defineProperty` (through mapped arguments) and constructors that
store properties.

## Measurements

Workload: unbundled Hono 4.13, Zod 3.25 and Preact 10 (the
`bench_real_http_app.py` app). One worker is pinned to CPU 4 and
`http-bench` to CPUs 20 and 21. The metric is `perf stat -e instructions:u`
over the server process for 2 s of single-connection load, divided by the
requests served. Each value is the median of 3 runs. The SSR body (3,489
bytes) is byte-identical to the base build.

| route                    | base      | after     | change |
|--------------------------|-----------|-----------|--------|
| `/ssr?category=compute`  | 3,683,869 | 3,580,874 | -2.8%  |
| `/json`                  | 351,513   | 351,254   | -0.1%  |
| `/fixed`                 | 166,396   | 165,807   | -0.4%  |

The SSR change by step:

| step                                       | instructions/request | change |
|--------------------------------------------|----------------------|--------|
| base                                       | 3,683,869            |        |
| eight slots and wide self tail calls       | 3,626,125            | -1.6%  |
| RegExp methods `AGNOSTIC`                  | 3,604,548            | -0.6%  |
| direct wide self calls                     | 3,580,874            | -0.7%  |

In the cycle profile:

- `fs_call_scalar_flip` (1.3% before) no longer appears.
- `_renderToString` runs as `fs_scalar_body_z-2`.
- `fs_call_wide8` drops to the non-recursive wide calls.

`scripts/perf-gate.py --reference` against the base CLI passed:

- Zoo instructions: navier-stokes +0.2%, crypto −3.5%, the others ±0.0%.
- Compile instructions: +0.0 to +0.2%.
- Output size: −0.2 to +0.0%.

## Remaining costs

- **One-argument calls to aliased built-ins.** Calls such as `T(e)` (for
  `Array.isArray`) and `n(e)` still go through `fs_call_scalar1`. A built-in
  has no `name-N` entry, so name hints cannot reach it.
- **Shape requirements.** The wide direct call needs a null receiver and
  duplicable operands. Method calls with five or more arguments keep the
  frontend.
- **Call-site count.** Sites with 9 or more arguments still build a vector.
