# Error stacks

`Error.prototype.stack`, `Error.stackTraceLimit` and `Error.captureStackTrace`
for today's tiers: native units and lazily compiled batches (`run`), the
tier 0 interpreter and promoted bodies (`run --tiered`), eval and `Function`
code, and whole modules (`--link whole`, the `js_regressions` harness).
`agent/error-stack` (bb7b4895, 2026-10-30) implemented the same semantics on
the architecture of that time (one whole module, boa front end, no
interpreter); its runtime code, host formatting and tests were ported, its
capture was redone. Implementation: `vendor/jawsm/src/wasm.rs` (the block at
the end of the runtime), `src/tier0/runtime.rs` (window trailers),
`src/wasm_names.rs` (`locate_frames`), `src/stack_traces.rs` (host),
`src/script_sources.rs` (names, positions), the vendored Wasmtime
(`WasmBacktrace::visit_pcs`, `frame_for_pc`).

## What a program sees

- `Error.prototype.stack` is the accessor of the Error stack accessor
  proposal: on `Error.prototype`, not enumerable, configurable, `get stack`
  (length 0) and `set stack` (length 1). The getter returns a string for an
  object with [[ErrorData]] (errors, subclass instances) and `undefined` for
  other objects; it throws a TypeError for a primitive. Errors have no own
  `stack`. The setter is SetterThatIgnoresPrototypeProperties: TypeError for
  a primitive receiver, a non-string value or `Error.prototype` itself;
  otherwise it sets or defines an own data property.
- The text is `Name: message` (as `Error.prototype.toString`, formed when the
  stack is first read and then kept) and one line `    at name (location)`
  per captured frame, innermost first, `    at location` for an anonymous
  function. A location is `script:line:column` (1-based, columns in UTF-16
  units), `script` the registered name or `<anonymous>`; without the script's
  text (a compiled `.wasm` without `--embed-source`) only the script part.
- `Error.stackTraceLimit` (writable, enumerable, configurable data property
  of `Error`, initially 10) is read when an error is created: its own data
  property, a Number; `ToInteger` of a positive value, at most 100; anything
  else (0, negative, NaN, a string, deleted, an accessor) captures nothing.
- `Error.captureStackTrace(target[, constructorOpt])` (length 2): an error
  that inherits the accessor and has no own `stack` gets the new frames;
  any other object gets an own non-enumerable writable data property holding
  the text. With `constructorOpt` (a function with source text) the frames up
  to and including its last activation are left out. Unlike V8, when it is
  not on the stack none are left out (Cranelift may have inlined it).
- `new` on a subclass of an error constructor (`class P extends Error`)
  leaves out the frames up to and including the `new.target` constructor, as
  V8 does (`Reflect.construct(Error, [], Unrelated)` keeps all frames).
- Errors the runtime creates (`null.x`, `undefined()`, `new Array(-1)`,
  `JSON.parse('{')`) have stacks like any other; their first frame is the
  JavaScript function that executed the failing operation.

### Frames: names and positions

Frame names and order are those V8 prints for the same program
(`tests/js/error-stack.js` was compared with Node 26), with these
differences:

- Names come from the function's source text: a declaration or expression
  name, a method or accessor key (`get x`, `#p`, `quoted key`), `new C` for a
  class constructor, the binding or property an anonymous function or class
  initializes (`f = () =>`, `f: function () {}`). V8 qualifies methods with
  the receiver (`K.m`, `Object.m`) and shows `new F` for an ordinary function
  called with `new`; Ferroscript shows `m` and `F`.
- Built-in frames (`Array.map`, `String.replace`, `gen.next`) and the top
  level of a script (`Object.<anonymous>`) are not shown, nor are eval's
  `eval at f (...)` origins: eval and `Function` code is the script
  `<anonymous>`, with its own lines (Function code's text starts with `(`).
- **A position is the call's**, as in V8: the line and column of the call
  the frame is making (the callee's name in a member call, `f` in `f()`,
  `new` in a construction, `super` in a super call), or of the `new` that
  made the error in the innermost frame. Where no call is known the
  position is the start of the function's text: an error the runtime throws
  from an operation that is not a call (`null.x` shows where `readNull`
  starts, where V8 shows `.x`), a frame whose call Cranelift inlined away
  (below), and calls the compilers do not mark (optional calls in a chain,
  private-method calls, which point at the name where V8 points at `(`),
  and native code of an async function resumed after an `await`, which
  shows the function's start.

### How call sites are found

- **Native code.** The front end ends every call and `new` with a no-op
  (`i32.const jawsm::SITE_MARKER | offset; drop`), the offset being the
  site's byte distance from the start of its function's text; a statement
  ends with a reset marker. After encoding, `wasm_names::locate_frames`
  removes the markers, gives every call instruction before a marker (back
  to the previous one) that marker's offset, and appends each function's
  table to its located name: `~` and base64-VLQ pairs of differences
  (instruction offset in the body, text offset). Names survive the `.cwasm`
  cache. The host looks a return address's instruction offset
  (`FrameInfo::func_offset`) up in the table. A call Cranelift inlined keeps
  the callee's Wasm offset (part 3), so the inlined frame has its call site;
  the caller that held the call has none, since the call is gone. The
  markers change nothing but locals' numbering in the encoded code (a
  `local.set`/`local.get` pair the passes no longer fold), which Cranelift's
  SSA removes: the controls run the same instructions with markers on or
  off (`FERROSCRIPT_CALL_SITES=0`).
- **Interpreter.** The bytecode compiler records each call, construction
  and super call's pc and text offset; placement writes the table just
  before the record's scope keys (pairs, count, `CALL_SITES_MAGIC`). The
  side-array entry of a window has its record and a pc: a call op stores its
  pc while it runs and clears it when it returns, so the innermost frame of
  a runtime error has none rather than a stale one. The host looks the pc up
  in the record's table.
- **Offsets to positions.** The host adds the offset to the byte at which
  the function's text starts in the registered script and counts lines and
  UTF-16 columns there; for the text CreateDynamicFunction shows, it adds
  the length of `anonymous`, which the parsed text does not have.

## Capture (eager, compact)

When an error gets [[ErrorData]] (`fs_native_error`, which every
NativeError, `Error`, and `create_error` reach; AggregateError,
SuppressedError; `captureStackTrace`) the runtime reads the limit
(`fs_stack_limit`: one property-map lookup on `Error`) and, if positive:

1. **Interpreted frames.** `fs_tier0_push` writes an 8-byte entry for every
   interpreter register window (`$fs_tier0_registers`, LIFO) into a side
   array in linear memory, indexed by the window's end: the window's size
   and the source descriptor address of the function an activation of
   `fs_tier0_loop` runs (`Function.source`, the descriptor
   `Function.prototype.toString` uses; -1 for an activation of a function
   without one, such as eval code's top level, and 0 for recipes and eval
   roots, so that every loop frame on the Wasm stack has its entry). Two plain stores a push, nothing at a pop. A live
   window's entry is never overwritten, since every window above it ends
   higher; placement gives every function at least one register, so no
   window is empty. The array is allocated (`memory.grow`, 9 pages, for the
   table's largest size) with the first table growth; untouched pages cost
   no memory, a used one 8 bytes a window slot of depth. Generator frames keep
   their descriptor in `$fs_tier0_frame.descriptor` for resumption. A
   base-class constructor with fields gets its descriptor after the field
   initializers ran, so the window matches a loop frame on the Wasm stack.
   `fs_tier0_activations` walks the entries down from `$fs_tier0_top` and
   writes at most `limit` descriptors (`limit * 6 + 16` when a skip is asked
   for) into the scratch area. No `anyref` is stored: a captured stack keeps
   no JavaScript object alive.
2. **Host walk.** The runtime calls `stack_capture`. The host follows the
   frame-pointer chain of the store's Wasm activations for at most
   `limit * 6 + 16` frames (`WasmBacktrace::visit_pcs`, so the cost depends on
   the limit, not the depth) and classifies each return address once per
   store (a bounded hash map):
   - `fs_tier0_loop` (the interpreter): the next interpreted descriptor, read
     from guest memory, in order;
   - a function whose Wasm name ends in `@<script>.<start>`: a native frame of
     the function at that start in the script the module's name lists;
   - anything else (runtime functions, preludes, helpers, trampolines, lazy
     stubs): not shown.
   Consecutive native frames of one function from different Wasm functions
   (the pieces of an async function) are one frame.
3. The frames are interned as entries (script identity, start) and the list
   gets a handle; a list is shared by every error created at the same stack
   (keyed by a hash of the return addresses and interpreted descriptors).
   The runtime stores `ErrorStack { chain: handle, text: null }` as the
   error's [[ErrorData]]; an error without frames keeps the shared marker.

**Locating native functions.** The front end records, for every
source-defined function it creates, the Wasm name of its body and its site
(`SourceTable::frame_sites`; generator callbacks are recorded as derived
functions). After encoding, `wasm_names::locate_frames` appends
`@<script>.<start>` to those names in the name section only (with the
derived scalar entries, async pieces and await continuations) and sets the
module name to `ferroscript:<hash>.<length>+...`. This runs for program units,
dynamic (eval/`Function`) units, lazy and tier-up batches (whose roots come
from the lazy program) and whole modules. Code and data are unchanged.

## Formatting (lazy)

The first `get stack` calls `stack_format(handle, scratch, 8000)`; the host
writes the lines as UTF-16, the runtime prepends `Name: message`, keeps the
string in `ErrorStack.text` and drops the handle. For each frame the host
asks the script registry (`script_sources::locate`) for the script's name,
the line and column of the start (a per-script table of line starts, built on
first use, 4 bytes a line, counted in the registry's weight) and the
function's name from the 256 UTF-16 units around the start. The CLI names
its input script by canonical path (`script_sources::name_file`, matched by
the text's byte length, so the script is not hashed again).

## Tier differences

`tests/js/error-stack.js` prints the same frames in interpreter-only,
deterministic tiered and the harness's whole-module mode. Known differences:

- **Cranelift inlining (CLI `run`, tier-up batches).** Wasmtime inlines a
  callee whose body is at most 250 bytes into its caller in the same module.
  The vendored Cranelift keeps an inlined call's source location (the
  callee's Wasm offset), and the host asks `FrameInfo::inlined_function` for
  the defined function whose body holds it: that function's frame comes
  before the frame of the function holding the code. One level only: when a
  function that had others inlined into it is itself inlined, the middle
  function's frame is missing; so is a function into which a runtime
  helper was inlined in a whole module (`--link whole`, where the runtime
  shares the module: the call's location is the helper's). Under `run`,
  where runtime functions are imports, the regression now prints the same
  frames as the other modes. Cost: compiled modules (`.cwasm`) +0.4%
  to +0.8% (address-map entries: runtime 12,296,880 to 12,393,152 bytes,
  octane-typescript's unit +0.51%, tooling-acorn's +0.42%), a cold run that
  compiles the runtime and a unit +0.47% instructions (47.92 G to 48.14 G),
  Wasm output, machine code and run time unchanged (zoo-richards 7.832 G,
  app-objects 10.367 G native).
- Eval and `Function` frames are formed when first captured, since their
  text leaves the registry with their units.
- Interpreted and native frames of one program interleave correctly; a
  resumed generator or async function shows the frames of its resumption
  (the job loop is runtime code), as V8 does without async stack traces.

## Cost

See "Measurements" at the end. Code that creates no error pays two plain
stores per interpreter window (about 10 instructions an interpreted call)
and nothing in native code. An error whose stack is never read pays the limit
lookup, the window walk, one host call, the bounded walk and a hash lookup;
with `Error.stackTraceLimit = 0`, one property-map lookup.

## Host contract

```
(import "ferroscript:js" "stack_capture" (func (param i32 i32 i32 i32) (result i32)))
;; (limit, skip_descriptor, interpreted_descriptors, count) -> handle or -1
(import "ferroscript:js" "stack_format" (func (param i32 i32 i32) (result i32)))
;; (handle, destination, capacity_units) -> units written, 0 for an unknown handle
```

A host that answers -1 and 0 is correct and shows header-only stacks
(`embedding::link`, for standalone artifacts, does). A host that shows frames
links `stack_traces::link` (the CLI and `embedding::link_page` do) and must
register each script's text and name: the browser embedder calls
`script_sources::set_name(identity, url)` (or `register_named(text, url)`)
for each page script, otherwise locations read `<anonymous>`.

Left for later: source maps, async stack traces (`await` chains), nested
inlined frames, positions of non-call operations, `Error.prepareStackTrace` and structured call
sites, receiver-qualified names, module host keys as script names.

## Measurements

Release builds (`scripts/agent-cargo.sh rustc --release`), main `e6a95b6c`
(before) against this branch's head (after); user-space instructions from
`perf stat`, a loop of N iterations minus the same script with none,
divided by N (200,000; 20,000 for depth 50); identical across two
repetitions. Native is `run`, interpreter is `run --tiered` with
`FERROSCRIPT_TIER_THRESHOLD=inf`. In native code the benchmark's `make` is
inlined into the top level, so `new Error` there captures no frame (the walk
still runs); the depth-50 throw captures 10 frames in both modes.

| Instructions per operation | native before | native after | interpreter before | interpreter after | QuickJS-ng | V8 `--jitless` |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `new Error('x')`, stack never read | 1,802 | 2,666 | 4,065 | 5,788 | 8,780 | 16,015 |
| the same with `Error.stackTraceLimit = 0` | 1,800 | 2,043 | 4,065 | 4,348 | 2,323 | 4,271 |
| `new Error('x')` and `String(e.stack)` | 2,502 | 5,794 | 5,216 | 14,126 | 9,723 | 135,601 |
| throw and catch, depth 1 | 4,790 | 5,708 | 9,495 | 11,219 | 9,067 | 21,802 |
| throw and catch, depth 50 | 40,086 | 42,540 | 185,194 | 189,238 | 61,457 | 60,255 |
| 50-deep recursion, no error (per iteration) | 10,701 | 10,701 | 76,016 | 76,503 | | |

Code that creates no error: native unchanged; the interpreter pays about 10
instructions an interpreted call (two stores into the side array), 0.6% of a
1,520-instruction recursive call (76,016 to 76,503 per 50 calls; 78,134 with
the first design's two table slots a window). Interpreter-only controls
after the change: zoo-richards 28.046 G (+0.44%), app-objects 20.740 G
(+0.03%).

| Control (G instructions, `count.py`) | native before | native after | interpreter before | interpreter after |
| --- | ---: | ---: | ---: | ---: |
| zoo-richards | 7.831 | 7.832 | 27.924 | 28.046 (+0.44%) |
| app-objects | 10.369 | 10.365 | 20.734 | 20.740 (+0.03%) |

Size. Whole modules (`compile`, what the perf gate measures) grow 0.28-0.38%
on the Zoo programs (+4.0 to +5.8 KB: the runtime's new functions and the
located names); units (`compile --link runtime`): tooling-acorn +3,234 bytes
(+0.31%), octane-typescript +18,090 (+0.35%), app-objects +272 (+0.49%).
The suffixes live only in the name section (no data, no instance memory).

Memory. An error with frames holds an `ErrorStack` (an `i32` and a
reference, about 16 bytes with the header) instead of the shared marker;
frames, entries and lists are interned per store (at most 65,536 return
addresses, entries and lists; an entry keeps its formatted line once shown).
Peak `RssAnon` with a million retained errors (`kept.push(make(i))`, three
runs each): native 140-143 MB before and after (no frames: `make` is
inlined); interpreter 119.5 MB before, 223 MB after: about 16 MB more live
data pushed the generational heap past a growth step. A read stack keeps its
string (the frames' text) in the error.

### Call-site positions (part 4)

Release builds at the part-3 head (b78ec16e) and with call sites (both
after merging main e282d436 for size and controls; instruction counts per
operation as above):

| Instructions | native before | native after | interpreter before | interpreter after |
| --- | ---: | ---: | ---: | ---: |
| `new Error('x')`, never read | 2,731 | 2,727 | 5,864 | 5,969 |
| `new Error('x')` and `String(e.stack)` | 10,646 | 10,818 | 14,231 | 14,543 |
| throw and catch, depth 1 | 5,754 | 5,749 | 11,295 | 11,394 |
| throw and catch, depth 50 | 42,591 | 42,581 | 189,281 | 191,029 |
| 50 recursive calls, no error | 10,701 | 10,701 | 76,516 | 77,601 |

The interpreter pays about 22 more instructions an interpreted call (the pc
store and clear around the call, two more stores at a push). Native code
is unchanged: zoo-richards 7.831 G, app-objects 10.513 G, tooling-acorn
10.170 G, octane-earley-boyer 8.155 G with markers on and off.

Size: units (`compile --link runtime`) tooling-acorn +37,401 bytes
(+3.55%), octane-typescript +139,166 (+2.72%), app-objects +1,745
(+3.11%), all in the name section; whole modules (the perf gate's Zoo
outputs) +0.34% (richards) and +0.45% (splay). Compiled units: octane-
typescript 13,803,208 to 13,987,416 bytes (+1.3%), tooling-acorn
2,955,560 to 3,013,504 (+2.0%); a cold run that compiles them +0.71% and
+0.37% instructions. Formatted lines for call sites are cached per (frame,
site), at most 65,536.

### Frame identity across promotion

The subclass constructor that Error skips is identified by its script and the UTF-16 start of its class. A promoted constructor is compiled from the smaller method span. Its batch records the class start and adds the byte distance from class to method to its call sites. This keeps both the skip decision and the reported column stable, including after non-ASCII text.

Code created by `Function` has two source texts. The parser sees an unnamed expression and reflection shows the inserted name `anonymous`. A deferred body carries the displayed script identity and insertion position through compilation and history replay. Its interpreted and native frames resolve against that same text. The existing frame filter and async job handling apply in each realm and tier.
