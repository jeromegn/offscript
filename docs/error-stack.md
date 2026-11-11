# Error stacks

Status: design (this commit); implementation follows in separate commits,
recorded at the end. Branch `agent/var-slots`, from main `e6a95b6c`.
`agent/error-stack` (bb7b4895, 2026-10-30) implemented stacks on the
architecture of that time (one whole module, boa front end, no interpreter);
its program-visible semantics, runtime code and tests carry over, its
capture does not.

## What a program sees

As on `agent/error-stack`:

- `Error.prototype.stack` is the accessor of the Error stack accessor
  proposal (Test262 `built-ins/Error/prototype/stack`, feature
  `error-stack-accessor`): on `Error.prototype`, not enumerable,
  configurable, getter `get stack`, setter `set stack`. The getter returns a
  string for an object with [[ErrorData]] (an error, a subclass instance, an
  error of another realm) and `undefined` for any other object; it throws a
  TypeError for a primitive receiver. Instances have no own `stack`. The
  setter is the proposal's SetterThatIgnoresPrototypeProperties: it throws
  for a primitive receiver or a non-string value and for `Error.prototype`
  itself, and otherwise sets or defines an own data property on the receiver.
- The text is `Name: message` (formed like `Error.prototype.toString`, when
  the stack is first read) and one line `    at name (location)` per
  captured JavaScript frame, innermost first; `    at location` for an
  anonymous function; `new Name` for a class constructor called with `new`.
  A location is `script:line:column` (both from 1); `<anonymous>` when the
  host gave the script no name.
- `Error.stackTraceLimit` (writable, enumerable, configurable data property
  of `Error`, initially 10) is how many frames an error captures when it is
  created; a value that is not a positive number captures none; at most 100.
- `Error.captureStackTrace(target[, constructorOpt])` (V8) gives `target`
  the stack of its caller: an error inheriting the accessor keeps it and gets
  new frames; any other object gets an own non-enumerable data property with
  the text. With `constructorOpt` (a function with source text), the frames
  above its last activation and that activation are left out; if it is not
  on the stack there are no frames.
- Errors the runtime creates (`null.x`, `undefined()`, `new Array(-1)`,
  `JSON.parse` failures) have stacks like any other; their first frame is the
  JavaScript function that executed the failing operation.

## What changed underneath since `agent/error-stack`

A stack today interleaves:

- **native unit code**: the initial program's unit and lazily compiled
  batches (`run`), with one Wasm function per JavaScript body and derived
  functions (`fs_scalar_body_*`, async/generator pieces);
- **interpreted functions** (tier 0): every activation, whether entered by
  `fs_tier0_run` or by a direct interpreted call, is one Wasm frame of
  `fs_tier0_loop`, which keeps its function, record and pc in Wasm locals;
- **promoted bodies** (tier-up batches, their own modules);
- **eval and `Function` code**, compiled to units at run time;
- **resumed generators and async functions** (resumed from the microtask
  queue: the frames below them are the job loop's, not their creator's);
- **runtime frames**: the runtime module's own functions and its
  JavaScript preludes, and host frames, none of which are shown.

Neither the host nor the runtime can read another Wasm frame's locals, so an
interpreted frame cannot be identified from the Wasm stack alone.

## Capture

Capture happens when an error gets [[ErrorData]] (`fs_native_error`,
`create_error`, AggregateError, SuppressedError, `captureStackTrace`) and
`Error.stackTraceLimit` is positive (read from `Error`'s own property map, no
getter or prototype walk). It records a compact list of frame keys and
nothing else; the text is formed on first read.

1. **Interpreted frames.** Each interpreter register window
   (`$fs_tier0_registers`, LIFO, one per `fs_tier0_loop` activation) gets
   one trailing slot, written by `fs_tier0_push` when the window is
   allocated: the activation's Function (an `anyref` already live in the
   loop). `fs_tier0_pop` clears it with the window. This is the one per-call
   cost of the design: one `table.set` per interpreted activation, inside a
   push that already grows and bounds-checks the table; native code pays
   nothing. At capture the runtime walks the windows from `$fs_tier0_top`
   down (trailer, then the function's register count from its record to
   find the window below), for at most `limit` windows, and writes each
   function's source descriptor address (`Function.source`, the record
   `Function.prototype.toString` uses: start, end, script header) into the
   scratch area. Only addresses of immutable data are kept, never the
   Function: a captured stack retains no JavaScript object.
2. **Native frames.** The runtime calls the host import
   `ferroscript:js` `stack_capture(limit, skip, interpreted, count)`. The
   host walks the Wasm stack with a bounded frame-pointer walk
   (`WasmBacktrace::visit_pcs`, vendored Wasmtime, ported from
   `agent/error-stack`): at most `limit * 4 + 8` Wasm frames, so the cost
   depends on the limit, not the depth. Each return address is classified
   once per store (a hash map from pc to frame key, bounded):
   - a function of the runtime module: skipped, except `fs_tier0_loop`,
     which takes the next interpreted descriptor from step 1, in order;
   - a function of a unit module whose Wasm name carries a source suffix
     (`name-N@start`, see below): a JavaScript frame keyed by (the module's
     script, start, name);
   - anything else (helpers, trampolines, derived pieces without a suffix):
     skipped.
   The walk stops after `limit` JavaScript frames.
3. The host answers with a handle (an index into a bounded table of frame
   lists; errors created at one place share one list, keyed by the hash of
   their frame keys) or -1 for none. The runtime stores the handle in the
   error's [[ErrorData]] (`ErrorStack { chain: i32, text: anyref }`, 16
   bytes plus header; an error without frames keeps today's marker object).

**Naming native functions.** The front end (oxc, `oxc_body_checked`) names
each source-defined function's Wasm function `<name>-<n>@<start>`, `<start>`
being the UTF-16 offset of its text; derived functions keep the suffix. The
unit module's name (name section) is the identities of its scripts, as
`Function.prototype.toString` knows them. Names live in the name section:
they cost unit size (about 6 bytes a function), not instance memory.

**Interpreted functions** need no names: a descriptor gives the script and
start; the display name comes from the source text at format time.

## Formatting (lazy)

`get stack` on an error whose text is not formed yet calls the host import
`stack_format(handle, destination, capacity)`, which writes the frame lines
as UTF-16 into the scratch area; the runtime prepends the header and keeps
the string (the handle is dropped). For each frame the host derives:

- **name**: the function's name as written in the source: `function f`,
  a method or accessor key (`get x` shows `x`), `class C` constructors as
  `new C`, a `var f = function` / `f: () =>` binding name; anonymous
  otherwise. For a native frame the Wasm name gives it.
- **position**: the line and column of the start of the function's text
  (`script_sources`, line starts built on first use). Positions are
  function-level in every tier: no call-site position table exists, and
  adding one would cost size and memory for every call site. The order and
  names of frames are exact; a position says which function, not which
  statement.
- **script**: the registered name (the CLI registers the path; a browser
  embedder registers the URL) or `<anonymous>`. Eval and `Function` code is
  `<anonymous>` with its own line numbers.

The top level of a script is a frame `at script:1:1` (V8 shows the call
site).

## Tier differences

The same program shows the same frame names and order in `run`,
`run --tiered` and interpreter-only mode, except:

- a function inlined by Cranelift into its caller in a native unit has no
  frame of its own (the walk sees the caller only);
- promoted bodies and native islands without a suffix (helpers created for
  class fields, regexp sites) are skipped;
- generators and async functions resumed from a job show the frames of the
  resumption (the job loop is runtime code: nothing below them), as V8 does
  without async stack traces.

## Cost model

An error whose stack is never read pays: one property read for the limit,
the window walk (a few instructions a window), one host call, the bounded
walk (about 50 instructions a Wasm frame, `limit * 4 + 8` frames at most)
and one hash lookup; with `Error.stackTraceLimit = 0`, one property read.
Reading `stack` pays formatting once. Code that creates no error pays the
interpreter's trailer store per interpreted activation and nothing else.

## Host contract

```
(import "ferroscript:js" "stack_capture" (func (param i32 i32 i32 i32) (result i32)))
;; (limit, skip_descriptor, interpreted_descriptors_address, count) -> handle or -1
(import "ferroscript:js" "stack_format" (func (param i32 i32 i32) (result i32)))
;; (handle, destination, capacity_units) -> units written, 0 for an unknown handle
```

A host that answers -1 and 0 is correct and shows header-only stacks. The
browser embedder must register each script's URL (`script_sources`) for
locations; without it scripts show `<anonymous>`.

Left for later: source maps, async stack traces (`await` chains),
`Error.prepareStackTrace` and structured call sites, call-site positions.
