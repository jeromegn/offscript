# Host contract

Status: reference. Every signature below was confirmed against the code, not
copied from the lane documents; where a lane document disagrees with its code,
this one follows the code and says so. Verified at trunk `3662c9dc`, plus the
pending branches named in the next section at the heads given there.

The [later-loaded lazy classic-script contract](#later-loaded-lazy-classic-scripts)
is updated for this lane's current APIs, including independent placement,
worker snapshots, host-owned batch caching, layout records and learned grouping.

This is what an embedder of Ferroscript output must or may implement: the
Wasm imports a compiled module declares, the exports it calls, the state it
keeps per store, and what a program sees when a piece is missing. It was
written for a browser that runs a page on QuickJS first and later from cached
Ferroscript code (`../bowser`), but it states the contract of the runtime, not
of any one host. The checklist at the end orders the pieces by what a browser
needs first.

## Status of each piece

`T` means on `test262/trunk` (`3662c9dc`); `P` means only on the named branch.

| Piece | Where | Doc |
| --- | --- | --- |
| Whole modules, the separately compiled runtime and linked units, the runtime cache | T | `docs/runtime-split.md` |
| `eval`, `Function` and its variants, ES module loading, scoped functions, `$262`-style script evaluation | T | `docs/runtime-split.md`, `docs/modules.md`, `docs/with-statement.md` |
| Realms (one per window) | T | `docs/realms.md` |
| `Function.prototype.toString` source fetching (`script_source`) | T | `docs/function-tostring.md` |
| Temporal's time zone imports | T | `docs/temporal.md` |
| Weak collections and `FinalizationRegistry` (`ferroscript:weak`) | T | `docs/weak-references.md` |
| SharedArrayBuffer, Atomics, `ferroscript.shared.*`, timers | T | `docs/atomics.md` |
| The microtask budget export | T | `docs/async-performance.md` |
| Unbounded recursion throws a catchable `RangeError`: the `ferroscript.max_call_depth` export, and the native stack every guest thread needs | P `agent/stack-overflow` | `docs/stack-overflow.md` |
| Compiled-code cache for scripts and pages, `ferroscript.page.*` | P `agent/lazy-functions` (`2637ca21`, three commits ahead of trunk) | `docs/lazy-compilation.md` on the branch |
| Error stacks (`Error.prototype.stack`, `Error.captureStackTrace`, `Error.stackTraceLimit`) | **Not implemented.** A working prototype is shelved on `agent/error-stack` (head `bb7b4895`, not merged, not fully gated); it adds two mandatory imports, described under "Pending branches" | `docs/error-stack.md` on that branch |
| Engines loaded on first use (`ferroscript:engines`), merged after the first version of this document | T | `docs/lazy-engines.md` |
| Intl (`ferroscript:intl`, engine number 3 of `ferroscript:engines`) | P `agent/intl` (`f408b17e`, 16 commits ahead of trunk) | `docs/intl.md` on the branch |
| Standalone artifacts of custom targets (such as Bowser's app target, `bowser_app_v1`, which lives in Bowser), linked with `embedding::link`; the public `ferroscript::target` API | T | "Standalone artifacts" below, `docs/custom-targets.md` |

`agent/async-perf-2` adds nothing to the host contract: eight of its ten
commits are already on trunk, one is the same change as a trunk commit, and the
last only stops embedding script sources in the runtime partition (it keeps the
runtime id stable).

## What a host is

A Ferroscript program is a Wasm module that uses WasmGC, function references
and the exception-handling proposal. It has no operating system, no DOM and no
network of its own: every capability arrives through Wasm imports, and every
import is mandatory, because Wasm instantiation fails when a module imports
something the host does not define. There is no optional import. What a host
can leave out is the work behind an import (return a sentinel such as `-1`,
`null` or zero), and the globals the runtime reads from the host (the dynamic
compiler, the shared-memory host), which are null until the host sets them.

Two shapes of output exist:

- **Whole module.** One self-contained module. It carries the runtime, the
  preludes and the program. It imports the 33 functions of the first three
  tables below (more when the program reaches Temporal, and Intl on the
  branch). `eval`, `Function` and `import()` are unsupported in whole modules:
  eval is a compile error ("unsupported JavaScript lowering: eval"), and
  `Function` throws a `TypeError`.
- **Runtime plus unit** (`compile --link runtime`, and the default of `run`).
  The runtime (one Wasm module, 1.9 MB at this commit, one per compiler build)
  is instantiated once per store, and each program, page script or dynamic
  piece of code is a small unit module that imports the runtime's functions,
  globals, tables, tags and memory by name. The runtime imports 46 functions
  (the 33, Temporal's 8, Intl's 4 and `ferroscript:engines` `load`); a unit imports only
  from the runtime. Only this
  shape has dynamic code and modules.

All state is per `Store`. One store holds one runtime instance, its units, and
every realm created in it. The runtime is single threaded and every import is
synchronous: a host function cannot suspend the guest, so anything a browser
does asynchronously (fetching a module, instantiating a large engine) must
finish before the call that needs it, or be turned into a task that calls back
into the guest later.

## Engine configuration

The modules need Wasmtime 50.0.0 (the Cargo pin is `=50.0.0`) with:

| Setting | Why |
| --- | --- |
| `wasm_gc(true)`, `wasm_function_references(true)` | every value is a GC object or a typed function reference |
| `wasm_exceptions(true)` | JavaScript exceptions are Wasm exceptions (`JSException` tag) |
| multi-memory and bulk memory (Wasmtime's defaults) | the runtime exports two memories, `memory` and `ferroscript.temporal.memory` (the Temporal engine's); units copy data with `memory.init` |
| `shared_memory(true)` | only for a host that supports `SharedArrayBuffer` |
| `gc_heap_initial_size`: 8 MiB in `runtime_config()` | optional, the embedder's choice; the CLI's `run` uses `--gc-heap-mib` (default 16 MiB), `repl` 4 MiB, `serve` 2 MiB (docs/gc-heap.md) |
| `collector(Collector::Generational)` in `runtime_config()` | optional: any of the vendored Wasmtime's collectors runs the modules (`Copying`, `MarkCompact`, `Generational`; not `DeferredReferenceCounting`, which leaks cyclic garbage). Generational is Ferroscript's default (docs/gc-generational.md); `FERROSCRIPT_GC=copying` or `mark-compact` selects another for `runtime_config()`. Native code compiled for one collector is refused by an engine using another |
| `max_wasm_stack`: 2 MiB in `runtime_config()` | the runtime throws a `RangeError` after `ferroscript.max_call_depth` nested calls (default 1,000), and a call can cost up to about 1.2 KiB of Wasm stack; with Wasmtime's default 512 KiB, set the depth to about 250. The native stack under it must be larger: see "The call depth limit and the native stack" |

`ferroscript::runtime_config()` returns this configuration (without the heap
size override). Fuel (`consume_fuel`) and epoch interruption are the host's
choice and are how a host should bound run time; the runtime has no clock of
its own except `ferroscript:js now`.

The embedded Wasmtime in this repository is a local patch of 50.0.0
(`vendor/wasmtime/ferroscript.patch`). From the patch's own comments it adds
embedder GC-tuning and diagnostic APIs (`set_gc_heap_target_utilization`,
`reclaim_gc_heap_pages`, heap counters), bulk `i8` array copy helpers used by
the HTTP host, and a callee-size ceiling of 250 on inlining. None of it changes
what a module computes; it changes speed and memory. A stock Wasmtime 50 is
expected to run the modules (Bowser vendors none of the patch), but that was
not tested here, and compile time and heap growth will differ.

## Always-present imports

These 33 appear in every module, whole or runtime, however small the program
(`print(1)` imports exactly these). Memory is always the instance's own
exported `memory`; a host function that reads or writes guest memory gets it
with `caller.get_export("memory")`.

### WASI

| Import | Signature | Meaning | If a stub |
| --- | --- | --- | --- |
| `wasi_snapshot_preview1` `fd_write` | `(fd i32, iovs i32, iovs_len i32, nwritten i32) -> i32` | The only output. The `console` methods, `print(x)` and the report of an uncaught error go through it. `fd` is 1 (stdout) or 2 (stderr). `iovs` points at `iovs_len` pairs of `(ptr, len)` u32 in guest memory, UTF-8: each value, a space between values, and a final `"\n"`. One message may take several calls: a call carries at most 64 iovecs and 8 KiB of staged text (`fs_console_values` for console), and a long string is split between calls at a code point boundary. The guest passes the constant address `50` as `nwritten` and ignores the returned errno. | Nothing is printed; the program runs. |
| `wasi_snapshot_preview1` `proc_exit` | `(code i32)` | Called only by the `_start` export (`proc_exit(run())`). | Never reached by a host that calls `wasi:cli/run@0.2.1#run`. |
| `wasi:io/poll@0.2.1` `poll` | `(ptr i32, len i32, out i32)` | The WASI timer path; see "Timers". | See below. |
| `wasi:clocks/monotonic-clock@0.2.1` `subscribe-duration` | `(nanoseconds i64) -> i32` | Starts a timer for `setTimeout`; returns a pollable id. | See below. |

What the guest writes through `fd_write`:

- `console` is a global object as in browsers: a writable, configurable,
  non-enumerable global whose [[Prototype]] is an empty object, with
  `@@toStringTag` `"console"` and these own enumerable methods, each of
  length 0 and callable without a receiver (`apply`, `bind`, callbacks):

  | Methods | Stream | Output |
  | --- | --- | --- |
  | `log`, `info`, `debug`, `dir`, `dirxml`, `table` | fd 1 | safe native inspection and Logger substitutions, separated by spaces |
  | `warn`, `error` | fd 2 | the same |
  | `trace` | fd 2 | `Trace: ` and the values, followed by a native stack |
  | `assert(c, ...)` | fd 2 | nothing if `c` is truthy, else `Assertion failed` (`: ` and the values if any) |
  | `group`, `groupCollapsed` | fd 1 | the values if any; later output is indented two more spaces |
  | `groupEnd` | | one level less |
  | `count(l)`, `countReset(l)` | fd 1 | `<l>: <n>` (label `default` when omitted); a missing label warns on fd 2 |
  | `time(l)`, `timeLog(l, ...)`, `timeEnd(l)` | fd 1 | `<l>: <ms>ms` and the values (monotonic `performance.now` clock); a missing or repeated timer warns on fd 2 |

  A page may replace `console` or any method (Bowser's `browser.js` assigns
  its own `console`), and calls then go to what it assigned. A call written
  `console.log(...)` reads `console` as any reference and writes without a call
  while it finds the intrinsic console and `log` (`fs_console_fast`); `print(a)`
  always writes its argument to fd 1. `clear()` resets indentation; a text
  sink receives no terminal-clearing escape. Formatting never invokes user
  hooks, getters or proxies. See [console.md](console.md) for bounds, tables,
  substitutions, timer clock fallback and differences from Node. A host that
  wants levels can tell stdout from stderr, nothing finer.
- An uncaught exception inside a microtask or timer callback prints
  `Uncaught <string form>` on fd 2. An uncaught exception out of the program
  itself prints `error encountered <message>` on fd 1 and then rethrows, so the
  `run` call traps with a Wasm exception.
- The host decides what to do with the bytes. CLI `run` enables streaming and
  routes fd 1 and 2 to process stdout and stderr. Library runs without streaming
  append both to one output buffer. Bowser's `bowser_console_v1` import accepts fd 1 and
  2, at most 64 iovecs and 64 KiB per call, and keeps 64 KiB of console in one
  buffer: the guest's calls stay within those limits whatever the arguments.

### `ferroscript:js`: numbers, clock, randomness

All are pure host computation. The guest cannot compute these itself (Wasm has
no transcendental instructions). Results must match what a conforming engine
would return; the specification allows implementation-approximated results for
`Math.sin` and friends, so a host's libm is correct, but `pow` and `atan2` have
specified special cases that a plain libm call does not give (the reference
implementations are `ecma_number_exponentiate` and `ecmascript_atan2` in
`src/javascript.rs`).

| Import | Signature |
| --- | --- |
| `now` | `() -> f64`: milliseconds since the Unix epoch (`Date.now()`) |
| `random` | `() -> f64`: uniform in `[0, 1)` (`Math.random()`) |
| `log`, `log2`, `log10`, `exp`, `cbrt`, `sin`, `cos`, `tan`, `asin`, `acos`, `atan`, `expm1`, `log1p`, `sinh`, `cosh`, `tanh`, `asinh`, `acosh`, `atanh` | `(x f64) -> f64` |
| `atan2` | `(y f64, x f64) -> f64`, with ECMAScript's special cases |
| `pow` | `(base f64, exponent f64) -> f64`, with `Number::exponentiate`'s special cases (`1 ** NaN` is `NaN`, `(-1) ** Infinity` is `NaN`, ...) |
| `hypot` | `(x f64, y f64) -> f64` (`Math.hypot` of two arguments) |

Number formatting needs no host: `Number::toString` (shortest round-trip
digits), `toFixed`, `toPrecision`, `toExponential` and radix `toString` are
computed in the runtime (`docs/number-format.md`), as is decimal parsing
(`JSON.parse`, `Number()`, `parseFloat`). The former `ferroscript:js`
`format` and `ferroscript:http` `parse_decimal` and `format_decimal` imports
are gone, and with them Bowser's two-mode `format` drift.

The remaining `ferroscript:js` import, `script_source`, is `Function.prototype.toString`'s
source fetch; see its own section.

### `ferroscript:weak`: weak collections and finalization

WeakMap and WeakSet store their entries on the key; a collection that dies
leaves entries on live keys unless the host reports its death. The host does
that with Wasmtime's `externref` finalization: when the collector finds an
`externref` unreachable it drops the host data attached to it.

| Import | Signature | Meaning |
| --- | --- | --- |
| `sentinel` | `(kind i32, id f64, order f64) -> anyref` | Create an `externref` whose host data is `(kind, id, order)` and return it converted to `anyref`. `kind` 0: a weak collection with slot `id`. `kind` 1 plus the realm's number: a `FinalizationRegistry` cell with id `id`, registered in order `order`. `kind` -1: the linear-memory run of a large ArrayBuffer, `id` its first 64 KiB page times 2^17 plus its page count (`docs/memory.md`). The guest keeps the value reachable exactly as long as the collection (or the target, or the buffer's data) is. |
| `pop_slot` | `() -> i32` | A queued dead-collection slot, or `-1`. The host's `Drop` for a kind-0 sentinel queues its `id` here. |
| `pop_cell` | `(kind i32) -> f64` | A queued dead-target cell id of that kind (earliest registration first), or `-1`. The runtime also pops kind -1 for dead ArrayBuffer data; a host may first discard that run's pages of the caller's exported `memory` (so they read as zero and leave the resident set) and then returns the id plus 2^40, which tells the runtime the run needs no zeroing before reuse. |
| `collect` | `()` | Run a full collection now (`JAWSM.collectGarbage()`, used by tests only). |

Without death notification (return `null` from `sentinel`, `-1` from both
pops, make `collect` a no-op) everything stays correct and nothing is freed
early: dead collections keep their entries on live keys until the key dies,
and `FinalizationRegistry` callbacks never run, which the specification
allows. The linear memory of dead ArrayBuffers of 256 KiB or more is then
never reused, so it grows with every such buffer the program allocates. `WeakRef` always holds its target strongly. The mechanism needs a
host whose collector drops `externref` data on collection; a host built on a
JavaScript engine's `FinalizationRegistry` would have to answer `pop_*` from
its own callbacks (that has not been built).

## Calling the runtime

The sequence a host follows is the one in `host::run_program`:

1. Build the engine (configuration above) and compile the module. Everything
   below applies to a whole module, and to a runtime plus unit, whose steps are
   in "Runtime and linked units".
2. Create a `Store` and instantiate with the imports above.
3. Optionally, for the features the host supports, set the globals the runtime
   reads from the host: the dynamic compiler (`global/fs_dynamic_compiler`) and
   the shared-memory host (`ferroscript.shared.*`), and call
   `ferroscript.microtask_budget` and `ferroscript.max_call_depth`.
4. Call `wasi:cli/run@0.2.1#run`, `() -> i32`. It installs the globals, runs the
   program's top level and then the microtask queue to completion, and returns
   0. A JavaScript exception that escapes the program is printed (above) and
   rethrown: the call traps with a Wasm exception carrying the
   `JSException` value.
5. Run the host's event loop, if it has timers (below).

Exports of every module:

| Export | Kind | Meaning |
| --- | --- | --- |
| `memory` | memory | The guest's memory. |
| `wasi:cli/run@0.2.1#run` | func `() -> i32` | Run the program (step 4). |
| `_start` | func `() -> ()` | Run it as a WASI command: `proc_exit(run())`. |
| `main_loop` | func `() -> ()` | Continue the WASI timer loop (below). |
| `ferroscript.microtask_budget` | func `(i32)` | See below. |
| `ferroscript.max_call_depth` | func `(i32)` | See "The call depth limit and the native stack". |
| `ferroscript.shared.alloc`, `.host`, `.memory`, `.copy` | mutable funcref globals | Shared memory; see its section. |
| `ferroscript.temporal.memory` | memory | The Temporal engine's memory (modules that contain Temporal). |
| `cabi_realloc`, `canonical_abi_free` | funcs | Allocator pair used by the HTTP variant; a browser needs neither. |
| `func/…`, `global/…`, `table/…`, `tag/…` | various | The runtime of "Runtime and linked units" only. |

Other exports (`ferroscript.setup`, `ferroscript.benchmark`, `ferroscript.inspect`,
`ferroscript.allocations`, `ferroscript.test.*`, `ferroscript.http.*`) belong to
the benchmark harness, the Test262 executor and the HTTP server and are not part
of this contract.

### The microtask budget

`ferroscript.microtask_budget(budget i32)` sets how many jobs one microtask
checkpoint may run before the guest throws `Error("Microtask budget exceeded")`.
The default is 100,000; 0 or a negative value removes the limit. A checkpoint is
the drain that ends `run` and every drain after a task. Jobs are promise
reactions, `await` resumptions, thenable jobs, async generator settlements,
`queueMicrotask` callbacks and `FinalizationRegistry` cleanup jobs. Timer and
`Atomics.waitAsync` tasks are not counted and reset the counter. The value is
read when a drain starts, so a change made during a drain takes effect at the
next one. `host::set_microtask_budget` is the Rust wrapper (it saturates a `u32`
into an `i32`); the CLI's `run` sets 0, and `serve` and the Test262 executor
leave the default.

The drain itself is guest code (`__fsDrain()`, the last script of every
program). The host runs nothing between microtask turns. A browser that wants
to bound a page's script time uses fuel or epochs, which `docs/async-performance.md`
suggests but no code implements.

### The call depth limit and the native stack

Unbounded recursion must not end in a Wasm trap ("call stack exhausted"):
no `catch` sees it and it kills the instance. The runtime counts every call of a
JavaScript function (a call, `new`, a getter or setter, a conversion, a Proxy
trap, a callback of a built-in, a generator or async resumption) and, past a
limit, throws a `RangeError` ("Maximum call stack size exceeded") that the
program can catch.

`ferroscript.max_call_depth(depth i32)` sets the limit: how many calls may nest
before the next one throws. The default is 1,000; 0 or a negative value removes
it, leaving only Wasmtime's trap. Call it before the program runs or while no
call is active. `host::set_max_call_depth` is the Rust wrapper,
`RunOptions::max_call_depth` and `ferroscript run --max-call-depth N` set it.
Calls through the runtime (getters, `toString`, Proxy traps, built-ins that call
back) cost up to about 1.2 KiB of Wasm stack each and plain recursion about
0.45 KiB, so the limit has to stay well below `max_wasm_stack`: at or below
`max_wasm_stack / 2 KiB`. `runtime_config()` gives the guest 2 MiB for the
default of 1,000. A host that builds its own configuration with Wasmtime's
default 512 KiB should set about 250 (or raise `max_wasm_stack` to match).

**Stack and recursion.** Wasmtime runs the guest on the calling thread and
limits Wasm to `max_wasm_stack` bytes below the stack pointer where the guest
was entered; it does not know the thread's native stack. Every thread that
calls into the guest must have a native stack of at least `max_wasm_stack` plus
2 MiB (4 MiB with `runtime_config()`). On a smaller stack, recursion that passes
the depth limit (or runs with the limit off) overflows the native stack and
kills the process instead of trapping. The usual offenders are Rust's spawned
threads and Tokio's workers (2 MiB each), a libtest thread (2 MiB) and a main
thread under a small `ulimit -s`. In a browser build the same holds for whatever
thread, worker or fiber runs the module. The crate's own threads have 16 MiB
(`GUEST_THREAD_STACK_BYTES`; `guest_thread_builder()` and `with_guest_stack(f)`
give a host the same). Measurements and the list of where guest code runs in
this repository are in `docs/stack-overflow.md`.

### Timers

Script runtimes now provide lazy writable/configurable setTimeout, setInterval,
clearTimeout and clearInterval globals, selected by JavascriptOptions.web_timers.
Browser and Test262 omit this group by default. See [web-global.md](web-global.md#timers)
for Web IDL conversion, callback arguments, nesting clamping, cancellation,
replacement guards, presence/performance measurements and the deliberate rejection
of string handlers. Direct native setTimeout calls resolve the actual binding and
guard its builtin identity; replacements and lexical bindings use ordinary calls.
The conformance target retains its existing intrinsic-only compiler policy; Script opt-outs resolve ordinary bindings.

Two existing host paths are retained, without a new import:

- Shared-memory hosts use op 8 to schedule (a=id, b=0, c=milliseconds), op 7 to
  await completion, and op 8 with b=1 to cancel the timer in a. The CLI supports
  all three. Timers use Instant deadlines and stable insertion order on ties.
- Other hosts use WASI subscribe-duration and poll. The host returns ready IDs
  in deadline/registration order and calls main_loop. Each ready callback is
  removed before running and gets its own full microtask checkpoint. The CLI's
  WASI-only demo host still rejects timers; it uses the shared path instead.

An embedder without either protocol installs the existing
JAWSM.setAbortTimeout scheduler after reading a timer global or AbortSignal.
It receives (callback, milliseconds) and may return a cancellation function.
AbortSignal.timeout and the public globals share this hook. A legacy scheduler
without a canceler still works, but owns the uncancelable host wakeup/liveness.
With neither a hook nor a supported protocol, the host's existing unsupported-
timer error propagates. See web-global.md for an initialization example.

## Runtime and linked units

`compile --link runtime` and `run` produce units; a host needs the runtime they
were compiled against. `docs/runtime-split.md` has the design; this is the
contract.

**Names.** The runtime exports every function, global, table and tag under
`func/<name>`, `global/<name>`, `table/<name>` and `tag/<name>` (without the
leading `$`), and its memory as `memory`. A unit imports a subset of them, all
from one namespace `ferroscript-runtime:<id>`, where `<id>` is the FNV-1a
64-bit hash of the runtime's Wasm bytes in 16 hex digits (`Manifest::id`). `units::runtime_id(&module)` returns it for
a unit and `None` for a whole module.

**Instantiating.**

1. Instantiate the runtime module with the imports of the previous sections.
2. For each import of the unit module, take the runtime instance's export of the
   same name (`get_export(import.name())`), requiring all of the unit's imports
   to name the same namespace.
3. Instantiate the unit with those exports. `units::instantiate(store, linker,
   runtime_module, unit_module)` does both and returns the two instances.
4. Call the unit's `wasi:cli/run@0.2.1#run`, not the runtime's. It copies the
   unit's data to the runtime's data end (`memory.init` from a passive segment,
   growing memory first), moves `free_memory_offset` past it, appends its
   functions to the runtime's code tables (`table/fs_js_code_table`,
   `table/fs_scalar_code_table`; it traps with `unreachable` if a table's size
   is not what the unit was compiled against), registers its names in the
   runtime's globals (`fs_unit_data_start`, `fs_unit_names`,
   `fs_unit_index_offset`, `fs_unit_index_size`), starts the runtime
   (`fs_runtime_start`), runs the unit's top level and drains the microtask queue.

**Trust rules.** A unit's code embeds the runtime's data offsets, code-table
indices, type layouts and function names, so it can run only against the exact
runtime build it was compiled with. The id is the guard: a host must verify
that the runtime module it instantiates is the one whose id the unit names
(`units::runtime_module` hashes the runtime's Wasm when it has to build the
module and fails with "unit was compiled against another runtime" if the hash
is not the id; a runtime loaded from native code is trusted by its file name,
which contains the id). A unit must also be instantiated
at most once per runtime instance and only on a runtime instance that has not run
anything else, because its table and data bases are fixed at compile time.
Nothing of a unit crosses stores: units embed their store's layout.

**Cache (trunk).** `src/runtime_cache.rs` keeps the runtime's Wasm, manifest
and Wasmtime-compiled native code between runs, Linux only, in
`$FERROSCRIPT_CACHE_DIR/runtimes`, else `$XDG_CACHE_HOME/ferroscript/runtimes`,
else `~/.cache/ferroscript/runtimes`. The rules, which any host that maps native
code from disk must keep:

- The directory is absolute, opened without following symlinks, owned by the
  effective user, mode exactly 0700. Files are regular, owned by the user,
  one link, mode exactly 0600, opened without following symlinks.
- Writes go to a temporary name and are renamed into place; nothing is written
  in place. That is what makes `Module::deserialize` of a stored file sound.
- Entries are named by variant, compile options, and the executable's path and
  build (path, size, modification time, device, inode), so a copied or rebuilt
  binary never loads another build's entry. Native code is also named by the
  runtime id and `Engine::precompile_compatibility_hash`, and Wasmtime
  rejects an artifact it did not produce for the engine.
- Storing a build's runtime removes entries of older builds of the same
  executable; at most 48 files are kept, oldest first.
- Every failure is a miss and the runtime is rebuilt (about 0.6 s of Ferroscript
  compilation plus Wasmtime's).

A host that does not implement the cache falls back to building the runtime
every run, which needs the Ferroscript compiler in the process. A host that never
compiles (it only loads artifacts compiled elsewhere) needs the runtime's Wasm
and the units, and nothing else from this section.

## Engines loaded on first use

RegExp, the string normalizer and Temporal are separate Wasm modules ("engines",
`docs/lazy-engines.md`) that the separately compiled runtime loads the first time
a program uses them, instead of carrying them. Whole modules and the REPL still
link engines statically when the program can reach them; only the runtime defers
them, so this import appears in the runtime and not in a whole module.

```
(import "ferroscript:engines" "load" (func (param i32) (result i32)))
```

The parameter is the engine's number: 0 RegExp, 1 the normalizer, 2 Temporal (the
order of `regex_engine::ENGINES`, which is append-only). The result is 1 when the
engine is loaded and 0 when it is not available. A 0 makes the runtime throw a
catchable `TypeError("<feature> is not available in this host")` (`RegExp`,
`String.prototype.normalize`, `Temporal`) and the program continues. A host that
cannot load an engine because compilation or instantiation fails traps the
program instead, with the error's message: the in-tree host returns 0 only for an
index it does not know, and a failure to load is a trap; a host wanting the
catchable error returns 0 itself.

What the host does on `load(index)`, in order:

1. Obtain the engine's compiled module (its Wasm ships with the Ferroscript
   crate: `regex_engine.wasm`, `normalizer.wasm`, `temporal.wasm`). The CLI
   caches native code at `runtimes/runtime-engine-<name>-<wasm hash>-<engine
   hash>.cwasm` (at most one module per engine index per `Engine`, four
   engines' worth in memory, 64 MiB file reads).
2. From the calling instance (always the runtime) read its exports:
   `fs-engine:<name>:memory` (a 0-page placeholder memory; names are `regex`,
   `normalizer`, `Temporal`), `fs-engine:table` (one funcref table) and, for each
   engine entry point, the immutable `i32` global `fs-engine-slot:<name>:<entry>`
   holding its table slot.
3. Grow the placeholder memory to the engine's imported minimum and instantiate
   the engine into the **same store** with its imported `env.memory` bound to the
   runtime's placeholder memory, and any host functions the engine imports (only
   Temporal's: the eight `ferroscript:temporal` functions, which read the
   engine's memory through the engine's own `ferroscript.temporal.memory`
   export).
4. For every function the engine exports, `table.set(slot, func)`. Return 1.

After that the runtime's trampolines call the engine directly. A store loads an
engine once; nothing crosses stores. A host that implements the import with a
JavaScript API uses `WebAssembly.Instance` (synchronous) over a module compiled
ahead of time and `WebAssembly.Table.set`, as `docs/lazy-engines.md` says.
Engine entry points take and return numbers only and have at most one result.

Without the import (`load` not defined) the runtime does not instantiate. The
runtime still imports the eight `ferroscript:temporal` functions too (checked on
a built trunk runtime: 46 imports, 33 + 8 + 4 + 1), because the same runtime serves
whole-module linking; the Temporal engine, when loaded, gets the host's own
implementations of them (`Spec::host`), so a host defines them once and both
paths use them.

The reference host returns 0 only for an engine number it does not know and
fails with a trap (the error's message) when compiling or instantiating an engine
fails; a host that wants the catchable `TypeError` for an engine it cannot supply
returns 0 itself.

## Dynamic code

Only the runtime has it. `eval` (direct and indirect), `Function`,
`GeneratorFunction`, `AsyncFunction`, `AsyncGeneratorFunction`, dynamic
`import()`, ES module loading, `$262.evalScript`-style script evaluation and
host-supplied scoped functions all compile source while the program runs. The
runtime does not compile anything; it calls a host function.

**Hook.** The runtime keeps the compiler in a mutable global,
`global/fs_dynamic_compiler`, of type `(ref null func)`, initially null. A host
that can compile sets it to a function of type

```
(func (param kind i32) (param at i32) (param parameters i32) (param body i32)
      (result (ref null func)))
```

(`Func::wrap` with `Option<Func>` as its result in Wasmtime). The call carries
UTF-16 text in the runtime's memory at `at`: `parameters` code units followed by
`body` code units. The host compiles, links and instantiates a unit and returns
its `ferroscript.dynamic` export, a function `() -> anyref` whose result is the
completion value (the new function for `Function`). To report a failure it
returns null after storing a code in `global/fs_dynamic_error` (an `i32`
global): 1 SyntaxError ("Invalid dynamic source"), 2 TypeError ("Dynamic
compilation of this source is not supported"), 3 TypeError ("Cannot load the
requested module"). A trap in the hook is a trap in the program.

`kind` is the kind in its low byte and flags above it:

| Kind | Meaning |
| --- | --- |
| 0, 1, 2, 3 | `Function`, `GeneratorFunction`, `AsyncFunction`, `AsyncGeneratorFunction`: `parameters` and `body` are the arguments, ToString'd |
| 4 | indirect eval of `body` |
| 5 | direct eval, in the caller's environment (read from the runtime's `fs_direct_eval_*` globals) |
| 6 | a module's source in `body`, its host key in `parameters` |
| 7 | the module the specifier in `body` names, imported by the module keyed `parameters`; the host resolves and reads it. Flags 1 and 2 select a JSON or text module |
| 8 | a script evaluated in the running realm's global environment |
| 9 | a function whose scope is a chain of host-supplied objects (below) |

Flags (`kind >> 8`) describe a direct eval's caller: bit 0 strict, 1 inside a
function, 2 in a parameter list, 3 derived constructor, 4 class field
initializer, 5 `new.target` available, 6 method (home object), 7 class, 8 inside
`with`.

**What linking a unit involves.** The reference implementation is
`src/dynamic.rs` (`enable`, `compile`). A host with the compiler reads the
runtime's `table/fs_js_code_table` and name tables, compiles the source
against them with the Ferroscript compiler
(`Runtime::compile_dynamic`), places the unit's data in the store's arena,
registers the unit's new names, instantiates the unit with the
runtime's exports, and keeps the result by source so the same source later is
the same instance. A custom linker that previously inspected
`global/fs_interned_filter` should remove that check. Embedders using the
public link API need no changes. The reference host also releases eval and `Function` units
that nothing can run any more, through the patched Wasmtime's
`wasmtime::ferroscript` API (docs/dynamic-unit-memory.md): a host must not
keep a unit's `Instance`, entry or other exports itself, since a later unit
can reuse a released instance's slot. A linked name can become canonical even
when a live map holds the same spelling under its own key. That map adopts
the new address on its first matching lookup. See [name canonicalization](name-canonicalization.md).

**The arena and the name table are shared with the runtime.** The runtime adds
names itself: a string first stored as a property key that is not already a
name (`JSON.parse` keys, computed keys) becomes a *run-time name*, which the
runtime appends to the same linked-unit name table and hash index, allocating
its text, a moved table and a rebuilt index from the same arena
(docs/runtime-split.md, "Canonical names"). No import is involved, and a host
without a compiler needs to do nothing. A host that links units must allocate
from the arena only through the runtime's globals, and read the table's size
from the table, since both change while guest code runs:

| Global (mutable `i32`) | Meaning |
| --- | --- |
| `fs_arena_start`, `fs_arena_end` | the free part of the arena; 0 and 0 until either side first allocates. Allocate by bumping `fs_arena_start` (4-byte aligned); when the request does not fit, grow memory by enough whole pages and set both to the new pages' bounds (the runtime does the same, so never assume the arena ends at the memory's end) |
| `fs_unit_names` | the ordered table: `count: u32`, then `count` (offset, length) pairs, offsets increasing |
| `fs_unit_names_capacity` | entries the table at `fs_unit_names` has room for; 0 while it is still a unit's own table, which must be moved to the arena before an append |
| `fs_unit_index_offset`, `fs_unit_index_size` | the hash index (8-byte slots), as before |
| `fs_unit_index_count` | names the index holds; 0 while it is a unit's own index, which must be rebuilt before an insertion. Rebuild at `count * 4` slots once `count * 2` would exceed the size |
| `fs_unit_data_start` | the lowest unit or run-time name offset |
| `fs_runtime_name_count`, `fs_runtime_name_units` | Store-wide admission counters, limited to 32,768 names and 524,288 UTF-16 units. Hosts only read them |

A unit's data and its names must come from the arena at or past
`fs_arena_start` at the time it is linked, so offsets stay increasing.
Compile against the table's current contents: a unit compiled earlier can
only be linked while the table is unchanged (`dynamic::link_script_unit`
compares a SHA-256 chained over its entries). The compiler is a large crate
(the TypeScript checker is optional, the parser and the JAWSM lowering are not);
Bowser vendors only the small numeric host crate today.

**Without a compiler.** Leave the global null. The runtime then throws
`EvalError("Dynamic code compilation is not available")` from `eval`, `Function`
and its variants, and `import()` and module loading fail the same way. Nothing is
imported for it, so instantiation never fails for lack of a compiler. Literal
eval code is the exception inside the reference host: a source that is one
number, string, boolean, `null` or regular expression literal is evaluated by
the host without compiling and returned through `fs_dynamic_literal`; a host
without a compiler gets none of this.

**Scoped functions (inline event handlers).** Both of these are runtime
exports, usable only on a runtime whose store has the dynamic compiler:

- `func/fs_scoped_function(objects (ref $JSArgs), first i32, parameters anyref,
  body anyref) -> anyref`: ToString of `parameters` and `body`, then a chain of
  object environments for `objects[first..]`, outermost first, in front of the
  running realm's global scope, and a function compiled from
  `(function (parameters\n) {\nbody\n})` in it (kind 9). A Rust host builds the
  argument list with the runtime's `func/create_arguments_3(document, form,
  element)` and friends.
- `__es.scoped_function(parameters, body, ...objects)`, the same for glue
  written in script. It is a property of the runtime's private `__es` object,
  not a global.

HTML's inline handler (`onclick="..."`) is exactly this with `document`, the
form owner and the element, `event` as the parameter and `this` set by the
caller. The host decides: the objects of the chain (and a `WindowProxy` for the
global), the function's name, the realm to enter, and what to do with a
`SyntaxError` (the call throws it). The store's reuse map serves equal
parameter and body text from one unit, so the handlers of many elements with
the same attribute compile once and each evaluation makes a closure over its own
chain.

**Realms.** A window is a realm in the store. `func/fs_realm_create() -> anyref`
creates a realm (its global object is returned; it throws `TypeError("This
program cannot create realms")` in a program that cannot), and
`func/fs_realm_enter(realm)` makes one the running realm. A host enters the
target realm around a script unit's entry and leaves it afterwards; function
objects switch realms by themselves when called (see `docs/realms.md`, "Browser").

**Modules.** The runtime asks for modules through kinds 6 and 7. The loader the
reference host implements is synchronous (resolution against the referrer's file
path, `file:` URLs, JSON and text modules by import attribute). A browser's
loader has to answer inside the hook call: fetch and compile the module before
returning the entry, or compile ahead of time. `docs/modules.md` describes an
asynchronous `load`/`finish` interface as the design; it is not implemented, and
every import in this version is synchronous.

## Function.prototype.toString

A compiled module carries no source text. Each source-defined function has a
16-byte descriptor in the module's data: the start and end of its text in UTF-16
code units, the distance back to its script's header, and its arity; a script's
header holds its identity, a 64-bit FNV-1a hash over its UTF-16 code units and
its length in units (`jawsm::script_identity`). `toString` asks the host:

```
(import "ferroscript:js" "script_source"
  (func (param i32 i32 i32 i32 i32 i32) (result i32)))
;; (hash_low, hash_high, script_length, start, destination, count)
```

The host copies `count` UTF-16 code units of the script identified by
`(hash, script_length)`, starting at unit `start`, to the linear-memory address
`destination` as UTF-16LE, and returns `count`. Any other value means the text
is unavailable, and `toString` falls back to `function name() { [native code] }`.
The guest asks for at most 8,192 units (16 KiB) per call into its scratch area
and joins the pieces, so a large function costs several calls. A host that does
not have a script's text returns `-1` (the registry in `src/script_sources.rs`
does for unknown scripts); that is not an error.

A host keeps the text of every script it ran as `(hash, length) -> text`. The
identity is the key; it is computed over the script's exact source text,
including a `"use strict";` prefix a bundler added, and the descriptor offsets
are in UTF-16 units of that text. The CLI keeps a process-wide registry bounded
at 64 MiB (least recently used out), filled by the compiler for every
compiled script, and `compile --embed-source` appends the text to the Wasm file
as the custom section `ferroscript.sources` (records of `u64 hash, u32 length,
u32 byte_length, UTF-8 text`) for a later process; `script_sources::load_embedded`
registers it. A browser keeps the page's source it already has and implements the
import itself. Dynamic code registers the text it compiled (for `Function`, the
synthesized `function anonymous(a,b\n) {\nbody\n}`), so a host with a compiler
gets this for free through the compile path; a host that compiles elsewhere must
register those texts as well.

## Temporal

A program that can reach `Temporal` carries the `temporal_rs` engine linked into
its module (the runtime always does at this commit). The engine imports eight
functions of `ferroscript:temporal` for time zones and the clock. UTC, its 17
aliases and offset zones (`+05:30`) work without a host; every other named zone
is resolved through these. Zone ids are `i32`s the host chooses; they must stay
valid for the life of the store (records hold them), and `-1` means "none".

`out` pointers are addresses in the **engine's** memory, exported as
`ferroscript.temporal.memory`, not in `memory`. A host reads and writes it with
`caller.get_export("ferroscript.temporal.memory")` (the caller is the instance
that exports it).

| Import | Signature | Meaning |
| --- | --- | --- |
| `tz_get` | `(name i32, length i32) -> i32` | Host id of the zone named by `length` UTF-8 bytes at `name`, ASCII-case-insensitively, or -1 |
| `tz_name` | `(id i32, out i32, capacity i32) -> i32` | Write the zone's case-normalized identifier (UTF-8) at `out` if it fits in `capacity`; return its length (-1 for an unknown id) |
| `tz_primary` | `(id i32) -> i32` | Id of the zone's primary identifier (links resolved) |
| `tz_offset` | `(id i32, epoch_seconds i64) -> i32` | UTC offset in seconds then (`i32::MIN` for an unknown id) |
| `tz_candidates` | `(id i32, local_seconds i64, out i32) -> i32` | Offsets in effect for a wall-clock time (seconds since 1970-01-01T00:00 local): returns 1 or 2 and writes that many offsets as `i64`s at `out`, earlier instant first; returns 0 in a gap and writes the offsets before and after it and the transition's epoch seconds (3 `i64`s) |
| `tz_transition` | `(id i32, epoch_seconds i64, direction i32, out i32) -> i32` | The first offset-changing transition after (direction 0) or last before (1) the instant: returns 1 and writes its epoch seconds at `out`, or returns 0 if there is none |
| `now_ns` | `() -> i64` | Nanoseconds since the epoch |
| `system_time_zone` | `(out i32, capacity i32) -> i32` | Write the host's time zone identifier (UTF-8) at `out` if it fits; return its length (0 for UTC) |

Not providing zone data means answering `-1` from `tz_get`: named zones then
throw `RangeError` and UTC and offsets keep working. `now_ns` returning 0 gives
a clock stuck at the epoch; `system_time_zone` returning 0 makes the default
zone UTC. The CLI reads the system's TZif files with `jiff`; a browser supplies
the same from its own data, and no module embeds zone data. Calendars are ISO
8601 only. All eight imports exist in the runtime and in any module that
contains Temporal; a whole module whose program cannot reach Temporal does not
import them.

## Shared memory, Atomics and agents

`SharedArrayBuffer` and `Atomics` are always installed. They work for non-shared
typed arrays with no host; everything that touches a shared block needs the host.
The runtime exports four mutable funcref globals, all initially null, that the
host fills (`shared_memory::enable` does it for the CLI and the Test262 executor):

| Export | Function type the runtime casts it to | Set by | Meaning |
| --- | --- | --- | --- |
| `ferroscript.shared.alloc` | `(byte_length i32, max_or_-1 i32) -> anyref` | the host | Allocate a block in the cluster's shared memory; return its handle (an `externref` as `anyref`) or null on failure |
| `ferroscript.shared.host` | `(op i32, handle anyref, a i64, b i64, c f64) -> i64` | the host | The operations below |
| `ferroscript.shared.memory` | `(code i32, addr i32, a i64, b i64) -> i64` | the accessor module | Element access, `code = operation*4 + width` |
| `ferroscript.shared.copy` | `(dir i32, bytes (ref $ArrayBufferBytes), offset i32, addr i32, len i32)` | the accessor module | Copy between a shared block and an ordinary buffer |

The shared memory is a 32-bit shared `Memory` of at most 65,536 pages, created by
the host (`SharedMemory::new(engine, MemoryType::shared(1, 65536))`), not part of
the runtime. Only a small accessor module addresses it: it imports
`("ferroscript", "shared")` as `(memory 1 65536 shared)` and exports `op` and
`copy`, which the host stores into the third and fourth globals when the first
block is allocated or received (`attach`; the accessor's text is `accessor_wat` in
`src/shared_memory.rs`). Each block has a 16-byte header at `base - 16` (current
length, maximum length), blocks are 16-byte aligned, and the first starts at 64.

Host operations (`ferroscript.shared.host`'s `op`; nine, 0 to 8; any other value
is a trap in the reference host):

| Op | Meaning | Arguments and result |
| --- | --- | --- |
| 0 | base address of the block | `handle`; the address in the shared memory |
| 1 | maximum length | `handle`; the maximum, or -1 if the block cannot grow |
| 2, 3 | `Atomics.wait` on a 32 or 64 bit cell | `a` address, `b` expected value, `c` timeout in ms; 0 ok, 1 not-equal, 2 timed-out, -1 this agent cannot block (the guest then throws an error with the message "Atomics.wait cannot block this agent") |
| 4 | `Atomics.notify` | `a` address, `b` count; the number of waiters woken |
| 5, 6 | `Atomics.waitAsync` on a 32 or 64 bit cell | `a` = address, with the runtime's waiter id in the high 32 bits, `b` expected, `c` timeout; 1 not-equal or 2 timed-out at once, 0 when pending (the runtime keeps the promise under the id) |
| 7 | poll | The next settled `waitAsync` or timer as `id * 4 + result` (0 ok, 2 timed-out), or -1 when none can come. **It blocks the calling thread** until one settles when one is still possible and the agent can block |
| 8 | timer | `a` id, `b=0`, `c` milliseconds schedules a timer; `b=1` cancels that timer. A pending entry has no cell and settles "timed-out". |
| 9 | clock | `a=0`: monotonic nanoseconds since store creation; `a=1`: paired epoch origin in microseconds. |

Op 7 is how a script's drain waits for the next timer or `waitAsync` result, so
the reference host's event loop is a blocking sleep inside the guest's call.
That is correct for a command-line process and wrong for a browser's main
thread. Answering -1 at once ends the drain with timers still pending and
nothing to resume it, so on this path a browser's timers need the WASI protocol
(which returns to the host's event loop and re-enters through `main_loop`); see
"Timers".

Without the host (the globals stay null): `new SharedArrayBuffer` throws
`TypeError("SharedArrayBuffer is not supported by this host")` and so does any
host operation on a shared buffer; `Atomics.wait`/`waitAsync` on a non-shared
array throw `TypeError("Atomics.wait needs a SharedArrayBuffer")`; `notify`
returns 0; and `setTimeout` takes the WASI path. A page that never uses
`SharedArrayBuffer` needs none of it.

`$262.agent` and the `ferroscript:test262` imports (11 of them: `agent_text`,
`agent_broadcast`, `agent_report_length`, `agent_take_report`, `agent_sleep`,
`agent_now`, `agent_receive`, `agent_received_kind`, `agent_received_bits`,
`agent_received_number`, `agent_can_block`) exist only in the Test262
executor's runtime and are not part of a browser's contract. A browser's
workers would be the cluster's agents, each with its own store, over one shared
`WebAssembly.Memory`; `docs/atomics.md` has the design (the window agent cannot
block; `waitAsync` results arrive as tasks); it is not built.

## Globals that pages expect on both engines

Bowser's page engine, QuickJS-NG, defines five web globals in the engine itself
(`vendor/page-quickjs/quickjs/quickjs.c`: `queueMicrotask`, `performance`,
`DOMException`, `atob`, `btoa`), so a page may use them with no host code on
that engine and expects them on Ferroscript too, where a realm cannot mix
engines. Ferroscript provides one of the five. Checked by running a program on
the trunk binary (`typeof X`, then a call):

| Global | Ferroscript today | QuickJS-NG (what pages see) | What the host must supply |
| --- | --- | --- | --- |
| `queueMicrotask(callback)` | **Provided** (installed by the Promise prelude, `src/ecmascript/promises.js`). A non-function throws `TypeError("queueMicrotask requires a function")`. The job shares the promise queue, counts toward the microtask budget, and an exception it throws is reported (`Uncaught Error: boom` on fd 2, checked) without stopping the drain (the next job still runs). Property is writable, enumerable and configurable (the HTML attributes). | A global function, `length` 1 | Nothing. |
| `performance` | **Provided in Script** by default, off in Browser/Test262. A lazy Performance EventTarget with now(), timeOrigin and toJSON(), one-microsecond resolution. No timeline entries/marks/measures. See [web-global.md](web-global.md#performance). | An object with now() and timeOrigin, with no Performance Timeline. | The shared-host function's op 9 supplies monotonic elapsed nanoseconds (a=0) and epoch-origin microseconds (a=1), with no new import. Otherwise install JAWSM.setPerformanceClock({now, timeOrigin}) after reading performance. Without either source, clock access throws NotSupportedError. Browser embedders normally provide their own window performance. |
| `DOMException` | **Absent**. Ferroscript's own runtime never throws one (it throws the ECMAScript error types), so nothing inside the runtime depends on it. | A class: `new DOMException(message = "", name = "Error")` (calling without `new` throws `TypeError("constructor requires 'new'")`), prototype object inheriting `Error.prototype`, enumerable accessors `name`, `message` and `code` on the prototype, `Symbol.toStringTag` `"DOMException"` (configurable only), the 25 legacy constants `INDEX_SIZE_ERR` (1) to `DATA_CLONE_ERR` (25) on the constructor and the prototype, `code` derived from `name` through the legacy table (0 for other names), and its own `stack`. | The class. Every DOM or Web API error that the host raises, and the `atob` and `btoa` errors below, must be instances of the same class, so `e instanceof DOMException` and `e.name === 'AbortError'` hold for pages. Its constructor must be the one `globalThis.DOMException` names. |
| `atob(string)` | **Absent**. | Returns a Latin-1 string. Throws `DOMException("The string to be decoded is not correctly encoded", "InvalidCharacterError")` for a code unit above 0x7F or invalid base64. It implements the Infra standard's forgiving-base64 decode: ASCII whitespace is skipped, trailing `=` padding may be omitted, only `+` and `/` are the extra alphabet characters (`-` and `_` are rejected). | A function with that decode, throwing the `DOMException` above. |
| `btoa(string)` | **Absent**. | Returns the base64 of a Latin-1 string. Throws `DOMException("String contains an invalid character", "InvalidCharacterError")` for a code unit above 0xFF. | A function with those semantics. |

How a host supplies them (two ways; the code supports both today):

1. **A script run first in the realm.** All four missing globals are ordinary
   script-level code. A host adds one JavaScript file ahead of the page's
   scripts (a first external script of the page unit, or a unit of its own that
   it compiles once and caches with the runtime), which defines them with
   `Object.defineProperty(globalThis, ...)`. This was tried here: a 30-line script
   defining `class DOMException extends Error` with `#name` and `#message`
   private fields and accessors, `btoa` and a `Date.now()`-based `performance`
   ran on the trunk binary (compiled as an ordinary script) and gave `e instanceof DOMException` and `Error`
   true, `e.code` 5, `Object.prototype.toString.call(e)` `[object DOMException]`.
   It needs no new import; its size and per-realm cost were not measured. It
   does not make `performance.now()` monotonic, and an instance's `stack` is `undefined` because
   Ferroscript on trunk has no `Error.prototype.stack` (see "Error features
   QuickJS-NG gives pages" below).
2. **A runtime variant for the host**, with these in `src/ecmascript/` or its own
   prelude and, for `performance`, a new import (the HTTP server variant, `src/http/`,
   is a separate prelude and import set built this way). It changes the runtime
   id and so invalidates every cached unit.

Also differing from QuickJS-NG, and already listed above: `setTimeout`,
`setInterval` and `clearTimeout` are not values (Ferroscript lowers a direct
`setTimeout(...)` call only), and `structuredClone`,
`TextEncoder`, `TextDecoder`, `URL` and `AbortController` do not exist. QuickJS-NG
in Bowser gets its `console` and timers from the host; Ferroscript has its own
`console` (above), which `browser.js` replaces the same way on both engines,
and a page written against the host's timers is only portable to Ferroscript
when the host redefines those too.

### Error features QuickJS-NG gives pages

QuickJS-NG gives every error a `stack` (an own, non-enumerable data property
with `Name: message` and a line for each frame), and defines
`Error.captureStackTrace(target[, constructorOpt])` and `Error.stackTraceLimit`
(10). Ferroscript on trunk has none of the three: `new Error().stack` is
`undefined`, so `e.stack.split('\n')` throws, and `Error.captureStackTrace(this)`
(common in custom error constructors) throws a `TypeError` ("Can't call a
non-function object"). Checked by running them on the trunk binary.

| What a page reads | Ferroscript today | What the host must supply |
| --- | --- | --- |
| `error.stack` | `undefined` | A string. A script run first in the realm can give a header-only stack, which keeps `e.stack.split('\n')[0]` and `String(e.stack)` working and has no frame lines (below). Real frame lines need the host (see the shelved prototype under "Pending branches"). |
| `Error.captureStackTrace(target, ctorOpt)` | absent | A function that makes `target.stack`. The stand-in below does that with the header only. |
| `Error.stackTraceLimit` | absent | A writable number, initially 10. Nothing reads it without real frames. |

A stand-in that was run on the trunk binary (it makes `new TypeError('bad').stack`
`"TypeError: bad"`, a captured plain object `"Custom: m"` with `stack` own and
not enumerable, and a subclass that calls `captureStackTrace(this, E)` `"E: x"`):

```js
(function () {
  var proto = Error.prototype;
  if (!Object.getOwnPropertyDescriptor(proto, 'stack')) {
    Object.defineProperty(proto, 'stack', {
      configurable: true,
      get: function () {
        return this instanceof Error
          ? String(this.name) + (this.message ? ': ' + this.message : '') : undefined;
      },
      set: function (v) {
        Object.defineProperty(this, 'stack',
          { value: v, writable: true, configurable: true, enumerable: false });
      }
    });
  }
  if (!Error.captureStackTrace) {
    Object.defineProperty(Error, 'captureStackTrace', { configurable: true, writable: true,
      value: function (target) {
        var header = String(target.name === undefined ? 'Error' : target.name)
          + (target.message ? ': ' + target.message : '');
        Object.defineProperty(target, 'stack',
          { value: header, writable: true, configurable: true, enumerable: false });
      } });
  }
  if (!('stackTraceLimit' in Error)) { Error.stackTraceLimit = 10; }
})();
```

It reads the name and message when the stack is read, not when the error was
made, as the shelved prototype does, and it matches the accessor shape of the
Error stack accessor proposal (Test262 `built-ins/Error/prototype/stack`, 35
files, 68 of 70 variants failing on trunk and all passing on the prototype). A page that
parses frame lines (a logger that reads the caller's file, an error reporter)
gets nothing from the stand-in.

## Standalone artifacts

A custom target (`docs/custom-targets.md`) compiles a whole module without
WASI. `Translation::install_host_boundary(console_module)` imports `fd_write`
from the target's `console_module` instead, with the WASI signature and
contents described under "WASI" above; every other WASI import becomes a
function that traps, and the WASI command exports (`_start`, `main_loop`,
`wasi:cli/run@0.2.1#run`) are gone. The target exports its own entry points.
Such an artifact has no timers of its own (the WASI timer imports trap) and
no dynamic code.

`ferroscript::embedding::link` defines every runtime import a standalone
artifact can declare, through the same host functions the CLI links
(`javascript::link_host`, the musl port of `docs/math-musl.md`):

| Imports | When |
| --- | --- |
| `ferroscript:js` `now`, `random`, the 19 unary Math functions, `atan2`, `pow`, `hypot` | always |
| `ferroscript:weak` `sentinel`, `pop_slot`, `pop_cell`, `collect`, `publish` | The weak-record quota on `embedding::State` bounds sentinels. `publish` registers a key’s backing for conditional tracing in the Store. |
| `ferroscript:js` `script_source` | when the target does not embed its own sources (`Translation::embed_script_sources`): returns -1, so `toString` shows native code and never another program's text |
| `ferroscript:temporal` (8) and `ferroscript:intl` (4) | when the program uses Temporal or Intl |
| `ferroscript:fetch` `integrity` | when the compiled runtime includes local Fetch integrity verification, with either transport |

It is generic over the embedder's store data through `embedding::Host`: the
`State` above and `runtime_charge(bytes)`, which the imports that compute
call first (Math, clock, randomness, `sentinel`, `collect`, Temporal's, and
Intl's for the bytes of each string they read), so the host can charge fuel or
account work and stop the guest with an error. The host links the target's own imports beside it, its console
among them. `embedding::tests::link_runs_target_artifacts_with_the_cli_math`
builds the smallest target with the public `target` API alone (the runtime
preludes, the program, the host boundary and an export that runs the scripts)
and instantiates its artifact with only `link` and a console that collects the
output; the program prints the bits of `Math.exp`, `pow`, `hypot` and others
at their special and extreme inputs, and the output equals the CLI host's.
When the app target still lived in Ferroscript, a JavaScript app using
Temporal and Intl, a TypeScript one and a native UI subset one were also
instantiated with `link` alone plus stubs for the `bowser_*` imports.

Retired imports are not defined: modules compiled before `996156ce` import
`ferroscript:http` `parse_decimal` and `format_decimal` (and older ones
`ferroscript:js` `format`), which only a host that still wants to load such
binaries defines (Bowser's own `ferroscript-runtime-host` crate does, for
saved app binaries).

### Bowser's app target

Bowser's app target (JavaScript, checked TypeScript or the native UI subset)
lives in Bowser, in the `bowser-app-target` crate (`crates/app-target`), and is
built on the public `ferroscript::target` API only; it is the reference
out-of-tree target. Ferroscript does not ship it: it keeps page support, the
host boundary and the API. Bowser owns this interface; when the target moved,
its modules had:

| Import or export | Signature | Meaning |
| --- | --- | --- |
| `bowser_console_v1` `fd_write` | as WASI's | Console output. Bowser accepts fd 1 and 2, at most 64 iovecs and 64 KiB a call, and keeps 64 KiB. |
| `bowser_app_v1` `create_element`, `create_text_node`, `append_child`, `insert_before`, `remove_child`, `set_text_content`, `set_attribute`, `remove_attribute`, `set_style_property`, `remove_style_property`, `set_control_text`, `set_control_checked`, `retain_handle`, `release_handle`, `destroy_detached_subtree`, `focus`, `scroll_to`, `capture_pointer`, `release_pointer`, `request_animation_frame`, `get_bounds`, `event_info`, `event_read`, `event_code`, `last_error` | handles are `i64`, strings UTF-8 `(ptr, len)` in the app's staging area; statuses `i32` | The UI host; a module imports those its SDK or program uses. |
| export `app_init` | `(root i64)` | Install the globals, run the program; the root handle is the mount point. |
| export `app_handle_event` | `(target i64, kind i32) -> i32` | Deliver an event; 1 when a handler prevented its default, else 0. |
| export `app_on_animation_frame` | `(time f64)` | Run the frame callbacks. |
| export `app_on_terminate` | `()` | Before the host drops the instance. |

## What the runtime does not provide

Anything not listed above is not a host dependency, and equally not
something the runtime can do:

- No DOM, `window`, `document`, `fetch`, `XMLHttpRequest`, storage, URL,
  `TextEncoder`, `setInterval`, `clearTimeout`,
  `requestAnimationFrame`, `structuredClone`, `postMessage`, `performance`,
  `DOMException`, `atob` or `btoa` (the last four: "Globals that pages expect
  on both engines"). A browser
  variant adds these as its own imports and a prelude compiled with its
  runtime, the way the HTTP runtime variant (`src/http/`) does for requests; the
  extension points are `src/javascript.rs` (imports), `src/ecmascript/` and the
  preludes (`__es` is the private namespace for host glue), and
  `docs/runtime-split.md`'s "Hosts" (a runtime variant per host). Bowser's
  app target (in Bowser, "Standalone artifacts" above) is a separate,
  UI-only compile target with its own `bowser_app_v1` imports and no WASI.
- No per-script timing, memory limit or cancellation; use fuel, epochs and
  `Store` limits.
- No ABI version for the host imports. Imports are identified by module and
  name only, and the runtime id protects unit-to-runtime linking but not host
  imports. A host should compare a module's import list with what it defines
  when it loads one, and refuse it with a message, rather than let Wasmtime
  report the first missing import.

## Pending branches

Not on trunk at `3662c9dc`: the compiled-code cache for pages (`agent/lazy-functions`)
and Intl (`agent/intl`). Error stacks, once a shelved prototype here, are
described in the section after it. Heads are the ones
verified when the document was written; `git log test262/trunk..<branch>` shows
what has moved.

### Error stacks (`docs/error-stack.md`)

Two imports in every runtime and whole module, called only when an error is
created (with `Error.stackTraceLimit` positive) and when its `stack` is first
read:

| Import | Signature | Meaning |
| --- | --- | --- |
| `ferroscript:js` `stack_capture` | `(limit i32, skip i32, interpreted i32, count i32) -> i32` | Walk the Wasm stack, innermost first, for at most `limit * 6 + 16` frames, and return a handle (a non-negative integer of the host's choosing) for up to `limit` JavaScript frames, or -1 for none. A frame of a function whose Wasm name ends in `@<script>.<start>` is that function (the module name lists the scripts, `ferroscript:<hash>.<length>+...`); each frame of the runtime's `fs_tier0_loop` takes the next of the `count` source-descriptor addresses at `interpreted` (0: none). With `skip` nonzero (a source descriptor), the frames up to and including the last call of that function are left out when it is on the stack. The guest keeps the handle in the error. |
| `ferroscript:js` `stack_format` | `(handle i32, destination i32, capacity i32) -> i32` | Write, as UTF-16 at `destination` in guest memory, `\n    at name (location)` for each frame of the handle, at most `capacity` units (8,000), and return the units written (0 for an unknown handle). Called at most once for each error whose stack is read. |

A host that returns -1 and 0 is correct: errors get the header only
(`embedding::link` does, for standalone artifacts). One that shows frames
needs a Wasm stack walk bounded by the number of frames (stock Wasmtime 50's
`WasmBacktrace::capture` walks the whole stack; the vendored Wasmtime adds
`visit_pcs` and `frame_for_pc`), the name section, and the script registry
for names, lines and columns: `stack_traces::link` with
`script_sources::set_name(identity, url)` for each page script.

### Compiled-code cache and page units (`agent/lazy-functions`)

The deployment model of `docs/lazy-compilation.md` on that branch is yours:
run the page on QuickJS at once, compile its scripts in the background, cache
the results, and on a later visit run on Ferroscript only if all of the page's
external scripts are cached (a realm cannot mix engines).

What the branch adds that a host touches:

- **Engine native code through the same cache.** The first-use engines of
  "Engines loaded on first use" are mapped like the runtime's native code (named
  with the build's tokens, keyed by SHA-256 of the engine's Wasm and the engine
  compatibility hash, retired with older builds) instead of being read into
  memory under `runtime-engine-<name>-<fnv>-<hash>.cwasm`. No new import.
- **A page unit**: one unit for a page's external scripts, with an entry per
  script. It exports `wasi:cli/run@0.2.1#run` and `memory` as before, plus
  `ferroscript.page.start` `() -> ()`, `ferroscript.page.script` `(k i32) -> i32`
  (run external script `k`, then a microtask checkpoint; returns 1 and counts a
  failure if it threw, without rethrowing), `ferroscript.page.inline`
  `(length i32) -> i32` (below), `ferroscript.page.finish` `() -> i32`,
  `ferroscript.page.scripts` (immutable `i32` global: the number of external
  scripts) and `ferroscript.page.failures` (mutable `i32` global). Call exactly
  one of `page.start` or `run`, once, on a fresh runtime instance; a second call
  traps. Calling `script(k)` out of range runs nothing and returns 0.
- **Inline scripts**: the host writes the script's UTF-16LE text at the
  runtime's `global/free_memory_offset` (growing memory first), then calls
  `page.inline(length)`. It compiles through the dynamic-compiler hook, not
  cached, so an inline script needs the compiler and the dynamic hook of
  "Dynamic code", and fails (counted) without them.
- **A native-code cache** for units and pages. This is the trust-sensitive part:
  native code is executable, so it may come only from a store the user's own
  compiler wrote.
  - The key is a function of the source text, the compiler build (which fixes the
    runtime id and every pass), the compile options and the engine
    (`Engine::precompile_compatibility_hash`). Sources and Wasm are hashed with
    SHA-256 (`s<hash>` for a single script, `g<hash>` for a page: the hash of
    `"ferroscript page\0"`, the script count, and each external script's hash in
    order; inline scripts are not part of the key).
  - The CLI's store is the runtime cache's directory with the trust rules above
    (0700 directory, 0600 single-link regular files, no symlinks, atomic rename)
    and adds `unit-` entries bounded at 512 MiB, least recently used first.
    `Module::deserialize_open_file` maps a stored file copy-on-write, which is
    sound only because files are replaced by rename and never rewritten.
  - Nothing checks content integrity: the source hash is only in the file name,
    and Wasmtime checks only its own artifact header. Code from the network, or
    from another user, must never be loaded this way; at most a unit's Wasm could
    be fetched and compiled locally.
  - A browser should partition the cache by origin as it does its HTTP cache, and
    apply its own quota.
  - **What exists is the CLI's store, not a host interface.** The documented
    `CodeKey` and `CodeStore` types do not exist; the store is
    `FileStore` inside the crate and reads only environment directories, the
    compiler build is the executable's path, size and modification time, and
    `Host` is not public, so `run_inline_script` and `dynamic::enable` cannot be
    reused by an external embedder. A browser implements the same keys and trust
    rules itself.
  - A miss needs the in-process compiler. So does a runtime native-code miss
    (the runtime is rebuilt by the compiler), so a cached visit "needs no
    compiler" only once the runtime's native code is also cached.
  - A corrupt unit `.wasm` is not purged: `Module::new` fails and the program
    errors. A runtime-id mismatch fails with "unit was compiled against another
    runtime".
  - A page with exactly one external script is compiled as an ordinary unit (no
    `page.*` exports) under the single-script key, so `run_page` fails on it; the
    branch's test covers two or more.

### Intl (`agent/intl`)

Head `f408b17e`. Four imports in `ferroscript:intl`, for locale data and locale
services, and Intl is engine number 3 of "Engines loaded on first use" (`ENGINES`
is `[RegExp, normalizer, Temporal, Intl]`), loaded by `ferroscript:engines` `load(3)`
the first time a program reaches Intl, like Temporal. The runtime always carries
the Intl layer, so it imports the four functions itself (48 imports, up from 44),
and the host also defines them for the Intl engine's own instance (`Spec::host`
is `intl::link_host`); a whole module that can reach Intl links the engine
statically and imports them. Reading of the branch, not a run: the runtime import
count follows from `may_use_intl = ... || runtime` in `src/backend.rs` and the
`install` in `src/intl.rs`.

| Import | Signature | Meaning |
| --- | --- | --- |
| `data_len` | `(marker i32, id_ptr i32, id_len i32, flags i32) -> i32` | Find one ICU4X data payload: `marker` is ICU4X's 32-bit data-marker hash, `id` is UTF-8 `locale[\x1E attributes]`, `flags` bit 0 asks for a prefix match on the attributes. Stores the payload host-side and returns its length, -1 for an unknown marker, -2 when nothing in the locale's fallback chain has data |
| `data_read` | `(out i32)` | Write the payload `data_len` found at `out` |
| `data_checksum` | `(out i32) -> i32` | Write the payload's 64-bit little-endian checksum at `out` and return 1, or return 0; consumes the stored payload |
| `locale_op` | `(op i32, in_ptr i32, in_len i32, out i32, capacity i32) -> i32` | UTF-8 in, UTF-8 out; returns the result length (when it exceeds `capacity` nothing is written and the guest retries with a larger buffer) or -1 on failure |

`data_len` is stateful: it must be followed by `data_read` and then
`data_checksum` for the same payload. All pointers are in the **engine's**
memory, exported as `fs-intl:memory` and `ferroscript.intl.memory`. `locale_op`
operations: 0 canonicalize a locale tag, 1 the default locale, 2 best available
locale for a tag, 3 maximize (likely subtags), 4 minimize, 5 check a time zone
name, 6 zone offset (input `name\x1Eepoch_ms`; the result is a decimal seconds
string).

What is delivered: the CLI links a build-time blob of ICU4X data (header `FSI1`,
tables of markers, entries, payloads, checksums and available locales; 46 default
locales, extendable with `FERROSCRIPT_INTL_LOCALES` and the `intl-all-locales`
feature) into the executable and serves it through `data_len`, doing locale
fallback host-side; the build machine's locale is not used. The default locale is
`FERROSCRIPT_INTL_LOCALE`, else (after `use_system_locale()`, which `run`, `repl`
and `serve` call) `LC_ALL`/`LC_MESSAGES`/`LANG`, and must be exactly an available
locale or becomes `en-US`. Time zone names and offsets come from the system
database through `jiff`; the default zone is hard-coded `UTC` (it is not a host
service). There is no host calendar service: calendars come from the data.

Implemented at the head: `Intl.getCanonicalLocales`, `Intl.NumberFormat`,
`Intl.PluralRules`, `Intl.DateTimeFormat` (with `supportedLocalesOf`),
`Intl.Collator` and `String.prototype.localeCompare`, `Intl.ListFormat`,
`Intl.RelativeTimeFormat`, `Date.prototype.toLocale*String`, and the
`toLocaleString` of `Number` and `BigInt`. Absent: `Intl.Locale`, `DisplayNames`,
`Segmenter`, `DurationFormat` and `Intl.supportedValuesOf`. `Collator`'s
`usage: "search"` compares as `sort` (no search collations in the data).

If the imports exist but `data_len` answers negative: `RangeError("Intl data is
missing for this locale")`. If `locale_op` answers -1, canonicalization throws
`RangeError("Incorrect locale information provided")` and the other operations
return `undefined`. If the imports do not exist, the runtime does not
instantiate; a host that has no data defines the four imports and returns -2 and
-1. A browser would answer from its own data (or, better, a smaller data set) and
from `Intl` itself for the locale operations. If `load(3)` answers 0, the runtime
throws a catchable `TypeError("Intl is not available in this host")` (the message
names the feature as the engine's `Spec` does; not run).

## Checklist for a browser, in order

1. **Engine.** Wasmtime 50.0.0 with GC, function references and exceptions (the
   Bowser build has WasmGC), and the vendored generational collector
   (`Config::collector(Collector::Generational)`, the vendored `wasmtime`,
   `wasmtime-environ` and `wasmtime-internal-cranelift` crates). Add `shared_memory(true)` only if workers and
   `SharedArrayBuffer` are wanted. Give the guest `max_wasm_stack` of 2 MiB (or
   lower `ferroscript.max_call_depth` to match) and run it on a thread with at
   least 2 MiB more native stack than that.
2. **The 35 always-present imports.**
   - `fd_write` to the page console (fd 1 stdout: log, info, debug, dir,
     table, group, count, time; fd 2 stderr: warn, error, trace, failed
     assert and console warnings; at most 64 iovecs and 8 KiB of text a call).
   - `proc_exit`, `poll`, `subscribe-duration`: stubs for now (see 8).
   - `ferroscript:js` numbers: the 19 unary functions, `atan2`, `pow`, `hypot`,
     `now` and `random`. Number formatting and parsing need no import.
   - `ferroscript:weak`: `null`/`-1`/no-op is valid.
   - `ferroscript:js` `script_source`: answer from the page source you already
     cache, keyed by `(hash, length)`, or return -1 and live with native-code
     `toString`.
   - `ferroscript:js` `stack_capture` and `stack_format` (`docs/error-stack.md`):
     link `stack_traces::link` through `embedding::link_page` and name each
     page script by its URL (`script_sources::set_name`), or return -1 and 0
     for header-only stacks.
3. **Run a program.** Instantiate, optionally set the microtask budget (use a
   finite budget in a page), call `wasi:cli/run@0.2.1#run`, treat a trap as an
   uncaught error, and keep one store per page (per agent cluster).
4. **Runtime plus unit.** Build or ship the runtime module for the compiler build
   that produced the units; verify the unit's runtime id before linking;
   instantiate the unit through the runtime's exports and call the unit's `run`.
   This is the only path with `eval`, `Function`, modules and scoped functions.
5. **Cache and trust.** Keep native code only in a store you wrote, keyed by
   source hash, compiler build, options and engine hash, never from the network
   (see the cache sections). Partition by origin.
6. **Temporal imports**, because the runtime imports them: `tz_get` returning -1
   and `now_ns`/`system_time_zone` are enough to instantiate; answer real zone
   data to make named zones work.
7. **Dynamic code.** Either leave `fs_dynamic_compiler` null (eval and `Function`
   throw `EvalError`; inline scripts are not compiled at load), or implement the
   hook with the Ferroscript compiler in the process, including `import()`
   resolution and, for inline handlers, `fs_scoped_function` with the real
   `document`/form/element chain and `fs_realm_*` for iframes. A host that links
   units allocates its data, name table and index through the runtime's arena
   globals and reads the table fresh before each compile, because the runtime
   appends run-time names to the same table and arena ("The arena and the name
   table are shared with the runtime"); there is no import for it.
8. **Timers.** Either enable the shared-memory host (op 7 and 8) or drive the WASI
   `poll`/`main_loop` protocol from the browser's event loop. Neither is shipped
   in a form a browser can reuse; without one, `setTimeout` traps.
9. **Engines on first use** (on trunk; required to instantiate the runtime):
   `ferroscript:engines` `load`, with the three engine modules shipped and the
   table/slot protocol of "Engines loaded on first use"; returning 0 gives a
   catchable `TypeError` for RegExp, `normalize` and Temporal. Page scripts that
   use RegExp (most of them) need it to work, not just to exist.
10. **Intl** (when `agent/intl` lands): the four `ferroscript:intl` imports over the
    browser's data (they instantiate the runtime and serve the Intl engine) and
    `load(3)`; returning -2/-1 makes `Intl` throw `RangeError`.
11. **Workers and shared memory**: the four `ferroscript.shared.*` globals, the
    accessor module, a lock-guarded allocator and waiter lists shared across
    workers, and a non-blocking poll for the window agent.
12. **Web globals QuickJS-NG gives pages**: `performance`, `DOMException`, `atob`,
    `btoa` as a script run first in each realm (see "Globals that pages expect on
    both engines"); `queueMicrotask` already exists. Also `Error.stack` and
    `Error.captureStackTrace` (a header-only stand-in in the same script, below).
13. **Things the runtime will never do for you**: DOM and network (a runtime
    variant with its own prelude and imports), console levels beyond stdout and
    stderr, any
    per-page budget other than fuel and epochs.

## How this was verified

- The import list of a built module and of the runtime was read from the Wasm
  import section (a whole-module `print(1)` has 33 imports and the current trunk runtime 46)
  and the exports from its export section.
- Each signature was read from its definition: `#[import(...)]` in
  `vendor/jawsm/src/wasm.rs`, `add_import` in `src/javascript.rs`,
  `src/ecmascript/numbers.rs`, `src/temporal.rs`, `src/script_sources.rs`, and the
  host side in `src/host.rs`, `src/javascript.rs`, `src/temporal.rs`,
  `src/dynamic.rs`, `src/shared_memory.rs`. Pending branches were read with
  `git show` at the heads named above.
- The runtime's exports of `fs_scoped_function`, `fs_realm_create`,
  `fs_realm_enter`, `create_arguments_3`, `fs_dynamic_compiler` and
  `fs_dynamic_error` were confirmed in the built runtime's export section.
- The `console` object (methods, descriptors, streams, replacement, `apply`,
  `bind` and callbacks; `tests/js/console-object.js`) and the
  presence or absence of the five web globals (`typeof` and a call each) were
  run on the trunk binary. `queueMicrotask`'s error text, its reporting of a
  throwing callback on stderr, and a script-level `DOMException`/`btoa`/
  `performance` prelude were run there too. QuickJS-NG's behavior was read from
  `../bowser/vendor/page-quickjs/quickjs/quickjs.c` (read only).
- The trunk runtime was rebuilt at `3662c9dc` after `agent/lazy-engines` merged
  and its 44 imports counted; the engine loader was read in `src/engines.rs`.
- Not run: the pending branches (read, not built; the error stack prototype was
  built and measured by its own lane), a stock Wasmtime, and the WASI timer
  protocol (no host in the repository drives it).

### Private host functions in Browser realms

Use `browser::typed::configure` before compiling a Browser runtime to grant its trusted installer direct, typed Wasm imports in each page realm. See [typed bindings](typed-bindings.md) for signatures, exceptions, re-entry and examples.

### Indexed initial-script selection and returning-visit promotion

`browser::page::compile_with_options(&scripts, &lazy)` preserves the ordered
script slice and its entries. `LazyOptions::eager_scripts` is an optional
`Arc<BTreeSet<usize>>` of zero-based indexes in **that slice**, combined with
`eager_prefix`. It selects arbitrary initial scripts' bodies for eager
compilation within the single initial unit/realm; top-level execution order and
page entry indexes do not change. Out-of-range indexes do nothing. Shared
`configure_bindings` scripts are runtime code and do not occupy these indexes.
Include any bootstrap explicitly passed in `scripts` when numbering them.

For functions, prefer the source-bound `LazyOptions::eager_profile` over the
legacy `eager` line/column set (which remains supported and applies to all
scripts). `lazy::EagerProfile` contains script indexes, SHA-256 of each exact
UTF-8 source, and byte ranges of compiled functions. Changed/reordered source
ignores mismatching hints; it cannot reuse old function code or bindings.
Promotion includes nested bodies and neighboring functions loaded in the same
batch. It describes loaded code, not an exact call trace. Eval/Function bodies
remain dynamic, and `toString`, closure bindings and release rules are unchanged.

```rust,ignore
use std::{collections::BTreeSet, sync::Arc};
let mut options = ferroscript::lazy::LazyOptions::default();
options.eager_scripts = Some(Arc::new(BTreeSet::from([0, 2])));
options.eager_profile = Some(Arc::new(previous_profile.clone()));
let compiled = ferroscript::browser::page::compile_with_options(&scripts, &options)?;
// Before executing any initial page entries:
store.data_mut().ferroscript_mut().enable_lazy_promotion(true);
// At a host-chosen checkpoint, before dropping the visit's Store:
let learned = store.data_mut().ferroscript_mut().take_lazy_eager_profile();
previous_profile.merge(&learned);
```

Import `embedding::Host` to use `ferroscript_mut()`. Recording is opt-in and
independent of `enable_lazy_profiling`'s 128-compilation telemetry cap. It uses
one bit per descriptor batch, records successful translations **and native
cache hits**, retains no additional Program/guest roots, and is dropped when
disabled or when the Store drops. Taking hints clears the bits and returns
metadata with no source text. `Program::eager_profile(batch_ids)` also converts
host-recorded batch IDs without enabling recording. Merge with older hints:
previously promoted functions no longer enter the lazy hook. A different source
hash at an index replaces that index's old ranges when profiles merge.

`EagerProfile` supports serde for transport/persistence; hosts bound profile
bytes, script count and age, partition by origin, and key the **initial unit and
native artifacts** by all lazy options (including indexed selection and the
profile). The compiler's lazy identity includes these inputs; descriptors carry
that identity and the resulting deferred set. Host page caches must add them to
their own request keys. Source-only page cache keys are insufficient. This is
an opt-in policy: promotion moves translation/native work into preparation of a
new initial unit and saves subsequent fresh visits; keep the promoted unit's
native artifact to obtain that saving. It does not eliminate preparation cost,
novel execution paths, or eval/Function translation. No global frontend cache
or automatic eager/lazy size threshold is enabled.

### Reusing compilation across script releases

This is opt-in. A host can call
`units::compile_script_layout(source, options, previous)` or
`browser::page::compile_eager_layout(scripts, previous)` and keep the returned
`layout::LayoutRecord` alongside the new unit. Persist `record.encode()` and
restore with `LayoutRecord::decode()`. On the next release, consume that record
as `previous`; replace it with the newly returned record after a successful
compile. No previous source or parsed tree is required. The page API takes one
record for the complete ordered script slice, including any bootstrap scripts.
The CLI equivalent is `FERROSCRIPT_LAYOUT_OUT=FILE`, optionally with
`FERROSCRIPT_LAYOUT_FROM=PREVIOUS`, on `compile --link runtime`.

Use a logical bundle/page key that survives versioned URL changes, partitioned
by origin and compiler/options. Use records produced by your compiler and
kept in its host-owned cache; arbitrary placement fields are not an untrusted
input format. Keep the usual exact source/build/options/engine keys for executable artifacts. A layout record does not authorize loading an
old unit for new source. It chooses addresses, numbering and ordering; every
new function is still compiled and Wasmtime decides whether its native-code
cache key matches. An unrelated record, uncertain rename or ambiguous function
match can cost reuse but cannot substitute old semantics. Runtime, option and
code-table-base mismatches ignore hints. Unsupported record versions start a
fresh layout; malformed current-format records return a decoding error, which a
host can handle as a cache miss. Version 3 adds rename fingerprints and function
shapes; discard version 2 records on upgrade.

Records include hashes, name spellings and numbering metadata, and contain no
function-body text or native code. The rename evidence is bounded to 65,536 names,
2 MiB of name text, 65,536 function fingerprints and 1,048,576 references,
scanning at most 16 MiB of source per page; exceeding a limit stops collecting
further evidence, without limiting compilation. Other layout metadata scales
with the unit. Apply a byte/age quota to the serialized records and retain only
the latest useful predecessor per logical bundle. Existing memory and numbering
waste limits restart layouts when old holes exceed half of the space. A host
need not retain intermediate records or keep the old unit instantiated.

Native reuse additionally needs Wasmtime incremental compilation enabled with
a byte-bounded store large enough for the bundle's functions. Bowser's current
8,192 direct-mapped slots cannot hold a YouTube player; a layout record does not
fix that eviction limit. See `docs/compile-reuse.md` for measured rates, sizes,
CPU costs and remaining conflicts between minifier naming domains. There are
no changes to unit linking, fresh-instance requirements, or execution imports.

### Wasmtime cache hits before translation

The vendored Wasmtime function cache now indexes Wasm functions before
Cranelift translation. Keep the existing
`config.enable_incremental_compilation(Arc<dyn wasmtime::CacheStore>)` call;
there is no additional host interface, execution import, artifact format or
SQLite schema. Bowser's current byte-bounded `FunctionCache` already accepts
the 32-byte keys and variable-length values. Update the vendored crates together
and keep `settings.wasm_incremental` enabled. The old 8,192-slot store described
in the earlier compile-reuse report has since been replaced in Bowser; this
change does not require another store replacement.

The new versioned SHA-256 key namespace is separate from the CLIF cache. A
small index record refers to the existing compiled-stencil record, rather than
copying machine code. Both records use the host's existing byte/age quota and
trust boundary. If either is absent, rejected, evicted or undecodable, ordinary
translation and CLIF caching remain available. Hosts must continue to protect
native records from untrusted writers; this is not an authenticated artifact
format. Keep the store partitioned by compiler build and origin as before.
A build-time fingerprint of the actual four vendored source trees, manifests,
Rust compiler and build mode joins the target/ISA settings, tunables, collector
and native ABI in the key. Source edits invalidate it automatically, even before
patch/provenance regeneration.

Standalone core modules without inlining use function-local dependencies.
Local direct-call indices can be remapped like Cranelift relocations, preserving
call aliasing and encoded instruction widths; referenced signatures and
non-collecting facts remain dependencies. `ref.func` bodies, components,
branch-hint-enabled compilation, native/guest debugging, wmemcheck and CLIF
dumps retain ordinary translation. Large type graphs also fall back. Every hit
still runs Wasm validation using the current module and enabled features.

With module-wide inlining, the first implementation deliberately keys the exact
Wasm plus its prepared module, segment maps and canonical types. Preparation
settings outside Tunables can change this context even for identical Wasm.
A complete set of function hits skips translation and the
inliner. Partial eviction reconstructs ordinary IR before computing the call
graph, preserving inlining decisions and generated code. Changed releases do
not get this full-tier shortcut. This trades reuse for a sound dependency
boundary and avoids persisting inlineable CLIF alongside machine code.

For an isolated diagnostic process, `WASMTIME_PRETRANSLATION_CACHE=0` disables
this level while retaining the CLIF cache;
`WASMTIME_PRETRANSLATION_VERIFY=1` translates and compiles on hits and asserts
that compiled code, source locations, relocation names and GC-heap requirements
match. Cranelift's existing incremental-cache-checks flag enables verification
too. `WASMTIME_FUNCTION_CACHE_PROFILE=1` enables phase clocks;
`wasmtime::function_cache_stats::{snapshot, NAMES}` exposes process-wide counts
and worker CPU nanoseconds on 64-bit Linux (elapsed nanoseconds elsewhere).
Leave these clocks off in production. See `docs/wasm-function-cache.md` for
measurements, bounds, fallback cases and the remaining release-pair costs.

### Later-loaded lazy classic scripts

After `embedding::enable_dynamic`, Bowser can use the same lazy policy for
network-loaded classic scripts as for its initial page. Do not instantiate a
second initial page unit. Use a monotonically assigned script index in the
page's original source list, including later scripts, for promotion hints:

```rust,ignore
use ferroscript::{embedding, lazy::LazyOptions};
let lazy = LazyOptions { batch_bytes: 1024, ..Default::default() };
let snapshot = embedding::snapshot_independent_lazy_script_unit(
    &mut store, &source, script_index, &lazy)?;
// A worker may receive LazyScriptSnapshot::decode(&snapshot.encode()?).
let unit = embedding::compile_lazy_script_snapshot(&snapshot)?;
let module = ferroscript::units::quick_module(&engine, &unit.unit.wasm)?;
// Retain/persist unit.link_metadata() with this native artifact. On a hit:
// let unit = embedding::LazyScriptUnit::restore(wasm, &metadata, &source)?;
let entry = embedding::link_lazy_script_unit(&mut store, &unit, &module)?;
// Enter the script's realm, then use Bowser's existing linked-entry runner
// (including exception reporting and the microtask checkpoint).
```

`LazyScriptSnapshot::independent(variant, options, source, script_index, lazy)`
needs no live store and is the source-only worker equivalent. For an absolute
snapshot tied to the current state, use `snapshot_lazy_script_unit` and the
same compile/link functions; `compile_lazy_script_unit` combines those first
two steps. Absolute units reject changed data/table/name state before placing
anything. Independent units resolve canonical names, descriptor addresses,
code indices and lazy IDs at link time and can reuse the same native Module
in differently laid out Stores. Each successful link pins its descriptors in
that Store until it drops; dropping the worker result is then safe. Keep one
dynamic State enabled for the lifetime of the runtime. Script units and their
batches are permanent code for that Store, unlike releasable eval units.

Always call `link_lazy_script_unit` on the wrapper, including cache hits.
`link_script_unit(&unit.unit, ...)` cannot pin its descriptors or bind its
namespace. Restore requires the exact source, because descriptors contain
ranges rather than text. A native-only hit may pass an empty `wasm` as with
`ScriptUnit::restore`; keeping Wasm is necessary for a literal-name fallback
that needs the Wasm operand census. The metadata and Module must come from the
same compilation and trusted host-owned cache entry. Lazy linking also checks
compiler variant/options and the unit Module's runtime namespace. Follow the
existing exact runtime-instance/build contract when enabling the compiler.

Key executable entries by SHA-256 of `snapshot.cache_key_material()`, compiler
build/runtime, engine configuration and origin. This material is compact,
source-bound, deterministic across worker serialization, includes all lazy
options and the script index, and excludes live placement for independent
units. Bound bytes/count/age of both native artifacts and metadata. No CLI disk
cache is required: set `Host::dynamic_disk_cache()` false and implement
`Host::compile_native(engine, wasm, full)` with Bowser's existing byte-bounded
native cache/worker. It sees every newly translated batch; key by exact Wasm,
engine and `full`. This native hook does not skip Ferroscript translation.
Placement changes can miss; a native artifact never carries a guest instance.

Module units (docs/tiered-modules-sizing.md, stage 0) have their own policy:
`Host::module_cache()` (default true) lets Ferroscript keep each module's
compiled unit, native code and link record derived from the fetched module
source, in its private cache directory and a process-wide reuse list, keyed
by the module's text and the compiler configuration (not its URL). Answer
false for private browsing or wherever the host must control what reaches
disk; module units are then compiled for every load and nothing about them is
written or kept. `dynamic_disk_cache()` keeps governing eval and `Function`
code only.

`compile_lazy_script_snapshot_layout(&snapshot, previous)` additionally returns
a `layout::LayoutRecord`. Persist the latest record by logical bundle, origin,
compiler and policy; include its hash in a compile request's cache key when
using it. The record guides virtual strings, literals, environments and code
numbering, while every function is recompiled and physical addresses are still
bound at link time. Linked lazy source descriptors remain private, and
independent property-site blocks are freshly placed; these fields currently
receive no predecessor placement reuse. Existing layout waste/size limits
apply. Ordinary compilation opens no layout session.

`eager_scripts`, `eager_prefix` and source-bound `eager_profile` refer to the
host-supplied `script_index`, even though this worker compiles one source.
`enable_lazy_promotion` / `take_lazy_eager_profile` now cover the initial unit
and all later lazy scripts, including successful native hits. Assign a new
index to a second load of the same text. Reordering or changing text ignores
stale hints. Merge drained hints before the next visit as described above.

The default `BatchPolicy::SourceOrder` preserves the legacy byte target.
The opt-in `BatchPolicy::Adaptive { target_batches: 64, max_bytes: 131072 }`
raises a script's byte target only when it has at least 256 KiB of deferred
text, to `max(batch_bytes, min(ceil(deferred_bytes/target_batches), max_bytes))`.
Small scripts retain their original byte target and acquire no minimum stall.
A single large function is indivisible, so this is a target, not a hard CPU or
byte ceiling. `FERROSCRIPT_LAZY_BATCH_BYTES` explicitly selects that policy; optionally add
`FERROSCRIPT_LAZY_TARGET_BATCHES` (0 means legacy) and
`FERROSCRIPT_LAZY_MAX_BATCH_BYTES`. The adaptive settings participate in code
identities. Grouping remains deterministic and never crosses script boundaries.

For returning visits, prefer source-bound grouping of learned loaded code:

```rust,ignore
lazy.batch_policy = ferroscript::lazy::BatchPolicy::Profiled { hot_bytes: 32768 };
lazy.batch_profile = Some(std::sync::Arc::new(previous_loaded_profile.clone()));
// Enable promotion recording on the previous visit and merge the result of
// take_lazy_eager_profile() into previous_loaded_profile. Leave eager_profile
// unset to keep these functions deferred, or use eager_profile to promote them.
```

Profiled grouping places previously loaded functions together in larger batches,
while unseen functions keep `batch_bytes`. It never executes a function early.
The same script-index/source-hash validation applies as to promotion. With no
valid hints it uses the legacy policy. Both hints and `hot_bytes` are in code
identities. The equivalent CLI controls are `FERROSCRIPT_LAZY_BATCH_PROFILE`
(JSON from `EagerProfile`) and `FERROSCRIPT_LAZY_PROFILE_BATCH_BYTES` (32768 by
default). Hosts merge profiles across visits, including paths that disappear
from the hook after grouping, and apply their usual byte/age quotas. Loaded
neighbors are conservative hints, not proof of an actual call. The first cold
visit without hints still has the legacy compile count; adaptive grouping trades
more unused compiled code for fewer requests and is not the default because
our player replay made it slower.

`enable_lazy_profiling(true)` exposes `take_lazy_totals()` for uncapped batch,
translation-attempt and compile/link CPU totals (process CPU on Linux; zero
elsewhere). `take_lazy_profiles()` remains capped at 128 entries per drain;
entries now include script index, local function ID, namespace and source byte
range. These are first batch requests, not a complete function-call trace:
loaded neighbors bypass the compiler. Disabled profiling reads no CPU clocks.

## Explicit memory pressure and page teardown

Between guest turns, call
`embedding::trim_memory(&mut store, runtime, embedding::TrimLevel::{Light,Full})`.
The context-generic API returns `anyhow::Result<embedding::TrimReport>`; it checks
for active Wasm frames and rejects re-entrant calls from guest imports. Light
releases known-unused GC/linear pages and evictable cache references. Full first
runs a synchronous full collection (previously measured at 0.5–0.9 ms per MB of
live data), then discards freed nursery/old-space pages. Installed native code,
suspended generator/async frames, file-mapped placed data and external buffers
survive. Tier-up jobs are neither cancelled nor awaited.

The report has GC and linear discard bytes, approximate cache eviction weight,
resident GC/runtime/auxiliary-memory estimates before/after (Linux; unknown on
unsupported systems), and elapsed microseconds. Discard bytes include potentially
nonresident pages; the estimates exclude native allocator and code/metadata.
Finalization follows ordinary collection/checkpoint rules; trim executes no
JavaScript callbacks and does not change the current strong-target WeakRef policy.

Trim selects no allocator. Order the engine trim before the host's allocator
purge. Hosts using this build's `native_allocator::NATIVE_ALLOCATOR` can explicitly
call `native_allocator::purge_unused_memory()` for all-arena/backend purge and its
available resident accounting. See [memory-trim.md](memory-trim.md) for cache
scope, bounds, return fields and the opt-in serve operator endpoint.

At page teardown, dropping the Store does not stop an already dispatched tier-up
worker: cache-eligible successful results are stored before completion delivery,
even when the receiver is gone. A long-lived browser may let them finish.
`embedding::settle_tier_up_compiles(&mut store, bound)` optionally waits before
retiring the Store without installing results or dispatching more work; process
exit, unlike Store drop, can lose unfinished compiles.

## Embedder-supplied source digests

An embedder already holding a collision-resistant digest can construct
`SourceIdentity::new(SourceDigestAlgorithm::Sha256, digest_bytes)` and call
`LazyScriptSnapshot::cache_key_material_with_source_identity(identity)`. The
accepted algorithm is **SHA-256, exactly `[u8; 32]`**, over exactly the UTF-8 bytes
supplied for compilation, after decoding, rewriting or prefix insertion.
`SourceIdentity` has private fields and no string/URL/mtime/size/weak-hash
constructor. A digest from subresource integrity is suitable only if it covers
these exact decoded/compiler input bytes. `run_lazy_program_with_source_identity`
is the corresponding single-script reference-host API; its optimization applies
to the cached tiered path, not native-only lazy fallback.

`FERROSCRIPT_SOURCE_IDENTITY=0` disables hint reuse for A/B. With no supplied
identity the existing API, hash calculation and cache keys are unchanged.
Snapshot keys made with the new method have a versioned domain that includes
algorithm tag **and** digest bytes **and** the engine's original validated
source/configuration identity. Executable, native batch and deferred-body files
continue to use the original SHA-256 identity family, allowing safe sharing with
the ordinary path. No record format is reinterpreted and no weaker key replaces
SHA-256.

The supplied digest is an index, not permission to trust other source code.
On a first hint miss the engine computes its ordinary full SHA-256 identity and
atomically writes a versioned hint containing configuration, supplied algorithm/
value, the computed identity, source byte length and **all original source bytes**.
A hit maps that same immutable inode read-only and compares every source byte
before reusing its identity. Length, configuration and algorithm/value are checked
too. There is no keyed sampling or probabilistic source-equality shortcut. A
mistaken/reused digest selecting a hint for different source is a miss; the
engine computes the correct identity and loads/compiles only that source. Atomic
publication keeps the checked source and its computed key together even when
writers mistakenly use the same digest. Concurrent replacement/eviction leaves
readers' mapped inodes valid. As with executable artifacts, this relies on the
existing trusted private-cache ownership/write contract; it is not protection
against a malicious cache owner able to replace native executable files.

This saves repeated cryptographic hashing, **not** the full input check: a warm
hit reads/compares O(source bytes) mapped bytes. It adds one exact source copy on
disk, not an owned RAM copy; the temporary mapping is unmapped before record
loading. Hints use the existing 512 MiB unit-cache budget, LRU/eviction, build
retirement and 64 MiB per-source limit. Missing storage, old/truncated/malformed
hints, a mismatch, or disabled reuse falls back to ordinary full hashing. Keep
normal Store/source lifetime release and memory-pressure entry points unchanged.

## Server Fetch transport: `JAWSM.setFetchHandler`

The `web_fetch` runtime group supplies Request, Response and fetch. Script
runtimes include it by default. Browser runtimes opt in with `web_fetch: Some(true)`. Test262 runtimes omit it. It requires
Headers, FormData, Blob/File, Streams, URL, text codecs and the structured-clone
option. Disabling a dependency
removes the dependent group. `JavascriptOptions.web_fetch = Some(false)` removes
this group; regenerate precompiled runtime/cache artifacts with matching options.
All public globals are writable/configurable and may be replaced by an embedder.
See [Fetch implementation and measurements](web-fetch.md).

With the default transport, one optional JavaScript handler serves every realm
of the runtime. A realm with access to JAWSM can replace that shared handler.
Browser embedders can select `JavascriptOptions.host_fetch` to omit the
setter entirely and dispatch to Rust with the fetching function's realm ID.
Rust can supply that realm's current URL base and authorize reads from
another document's blob URL registry. Constructors support a per-realm snapshot cap.
Streams upload under a buffering limit by default. A host can select byte-credit
delivery per request and receive owned chunks between turns.
See [the Rust fetch contract](host-fetch.md).

The JavaScript setter accepts a function or a nullish value.

```js
JAWSM.setFetchHandler(handler); // callable; null/undefined uninstalls it
```

No socket, TLS, DNS, HTTP, cookie jar or cache implementation is included. With
no handler, HTTP(S) fetch rejects with `TypeError("no fetch handler is installed")`.
The runtime handles data: and its own blob: URLs without calling the handler;
other schemes reject. Installing a handler does not materialize the classes.

The handler is called with undefined as this and one ordinary request record:

```js
{
  method: "POST", url: "https://example.test/path", // normalized, no fragment
  headers: ["accept", "*/*", "content-type", "text/plain;charset=UTF-8"],
  body: readableStreamOrNull, // Uint8Array chunks; only one consumer
  signal: abortSignal,
  redirect: "follow", cache: "default", credentials: "same-origin", mode: "cors",
  referrer: "about:client", referrerPolicy: "", integrity: "",
  keepalive: false, duplex: "half"
}
```

Headers are a flat alternating name/value list, sorted and combined by Fetch's
header rules, with Set-Cookie entries kept separate. The list is a snapshot;
changing it cannot change a Request. The URL is absolute. Header syntax
validation, immutable guards, method validation, bad-port checks and duplex
checks run before dispatch. Browser-only name filtering and the 64 KiB aggregate
keepalive-body quota require `web_fetch_browser_rules=true`. In every runtime
variant the JavaScript hook receives engine defaults for missing Accept,
Accept-Language, User-Agent and applicable Content-Length. With `host_fetch`
selected, the Rust host receives only normalized script headers plus any
body-derived Content-Type. It supplies the HTTP defaults and framing for
document and worker requests alike. See [the header table](host-fetch.md#request-headers-on-the-wire).
The engine never adds Origin: server runtimes have no browser origin, as required by WinterTC's
explicit deviation note. Browser origin/CORS/cookie behavior is why this group
is off in the Browser variant.

The handler returns a promise (or thenable/value) resolving to this plain record:

```js
{
  status: 200, statusText: "OK",
  headers: ["content-type", "application/octet-stream"],
  body: readableStreamOrBufferSourceOrNull,
  url: "https://example.test/final", redirected: false
}
```

Only status is required: it must be an integer in 200..999. The other defaults
are empty statusText, empty headers, null body, the request URL and false.
statusText is a ByteString without CR/LF. Headers use the same flat list format.
Bytes are snapshotted on acceptance; streams transfer their consumption to the
runtime, and enqueued Uint8Array backing buffers may be transferred/detached.
Do not reuse a returned chunk or mutate response bytes after handing them over.
Request bodies must be consumed or canceled by the handler, including early
responses. The handler owns upload completion and must honor the signal for
network work and uploads that outlive response headers. A network stream must
error with TypeError on transport failure. Do not call replaceable public stream
methods from native integrations; use the documented JAWSM.streams bridge.

A thrown/rejected handler result or invalid record makes fetch reject with
TypeError. Abort before or during dispatch rejects with the built-in signal's
exact reason; after headers it errors the response body with that reason.
Response headers are immutable and expose all supplied names, including
Set-Cookie/Set-Cookie2, in the default server configuration. Setting
`JavascriptOptions.web_fetch_browser_rules=true` restores browser name filtering.
Successful responses have type basic; HEAD and null-body statuses discard/cancel
provided bodies. Manual redirects preserve status, headers, body and basic type
by default. With browser rules enabled they become opaque-redirect responses. Error mode
rejects redirects in either configuration. Final URLs lose fragments.

The handler implements network redirect following, the 20-redirect limit,
redirect method/body/header rewrites, cache, credentials/cookies, referrer policy
and integrity verification for HTTP(S). `redirect: "follow"` means return the
final response and its final URL/redirected flag. The runtime does not retry or
redispatch a returned redirect. Streaming request replay is consequently the
handler's responsibility. No browser-origin policy is invented by the runtime.
The engine verifies integrity on the response bytes of local data and blob URLs
before exposing the response. See `docs/host-fetch.md` for algorithm selection.

The JavaScript network handler runs inside Wasm using the existing stream,
weak-lifetime and promise support. Local integrity uses the engine-provided
`integrity` import from `ferroscript:fetch` with either transport. Embedders
must continue draining microtasks/weak deaths as described above.
Completed requests release native watches, abort registrations, payload
roots and upload bookkeeping; discarded unread responses are cleaned up after
GC. Active readers and stream tee branches retain their required source data.

## Compression streams

`JavascriptOptions.web_compression` (Script on / Browser off / Test262 off)
requires `web_streams` and the default-on engine Cargo feature `web-compression`.
Disabling any prerequisite removes the API, its runtime code, and these imports.
`embedding::link`, `embedding::link_page` and the CLI supply the pure-Rust host
implementation. There is no JavaScript hook or embedder implementation to ship.
All functions below are synchronous and cannot reenter JavaScript.

| Module / import | Wasm signature | Contract |
| --- | --- | --- |
| `ferroscript:compression` / `create` | `(format i32, mode i32) -> anyref` | Format 0=zlib (`deflate`), 1=raw deflate, 2=gzip, 3=RFC7932 Brotli. Mode 0=compress, 1=decompress. Returns an opaque host-owned context or null on resource failure. `format=-1` queries capability (mode is ignored; the runtime passes 0): return a nonnull value if all four formats and both modes are supported, null otherwise; it must allocate no context. Other invalid inputs return null. |
| `ferroscript:compression` / `process` | `(op i32, handle anyref, bytes anyref, offset i32, length i32, result i32) -> anyref` | op 0=process, 1=finish, 2=release. Returns a packed mutable i8 GC array containing exactly the nonempty output bytes, i31(0) for no output, or null on an invalid/unavailable handle or unsupported operation. Release returns null. See the byte/status protocol below. |

A custom host without a backend returns null from the capability query and
process stub: registration omits both JavaScript globals. Wasm itself has no
optional imports: to omit the import definitions entirely, compile the runtime
with `web_compression: Some(false)`. A module already compiled with enabled
imports still needs those definitions to instantiate. The Rust engine feature
being absent is equivalent to the option being false and removes imports too;
its capability bit participates in every compilation/cache identity.

For op 0/1, `bytes` is an existing packed mutable i8 GC array. Nonnegative
`length` means read exactly that range from `bytes`, at unsigned `offset`.
Negative `length` means read `-1 - length` bytes from the caller's exported
`memory` at unsigned `offset`; `bytes` is then the canonical empty byte array,
used to select the output's structural GC array type. Both paths are limited
to 65,536 input bytes per call. Ranges are checked; malformed array types or
out-of-bounds array/result ranges may trap. The compiled runtime supplies
valid types and ranges, and invalid compressed data uses status codes below,
not a host trap. The host must not retain
borrowed memory or a borrowed GC pointer across a call, allocate while a GC
pointer is borrowed, or call user JavaScript. GC input is copied in bulk into
a bounded transient vector; linear input is borrowed. Output is limited to
65,536 bytes, bulk-copied into a new exact-sized array of the same GC array
type as `bytes`. The runtime wraps that array in an ordinary Uint8Array without
another payload copy. Neither input ownership nor buffer detachment is
transferred to the host.

`result` points to eight reserved bytes in the caller's `memory`. Before
returning output, write two little-endian i32 words: consumed input bytes,
then status. Status 0 means this supplied piece is drained; 1 means call again
with its unconsumed input (or empty input to drain pending output). Status -1
means invalid compressed data or a failed checksum; return i31(0).
Status -2 means trailing input or a truncated finish; its output array may
contain bytes that must be enqueued before the stored TypeError is thrown.
The runtime batches output in guest memory until the entire original input
chunk has been processed. A -1 discards that whole batch before any enqueue;
a -2 enqueues the batch and then errors, following the standard's distinct
algorithm steps. This also finishes all input reads before a pending read
promise's observable then getter can mutate the input. The runtime preserves
the rest of the original input chunk and repeats
as needed; it never transfers more than one 64-KiB piece per call. With finish,
status 0 means the format trailer was emitted/verified and the stream ended.
A stalled operation must error rather than spin. Release is idempotent and
does not access byte/result arguments.

The runtime defers create until a nonempty transform or close; idle instances
retain only a private format/mode descriptor, and cancellation before work
requires no release import. The opaque context is an externref whose host
data owns all workspaces, with
no store-side registry or owned GC root. JavaScript has no access to this
reference: it lives in hidden runtime state. Wasmtime roots belong to one
store and are not reusable across stores. Type-check the host data before use;
never accept a numeric handle. Close/error releases codec workspaces eagerly,
cancellation invokes release, and collection drops unfinished contexts. The
engine caps active native contexts at 256 per store and forces collection on creation
once per 16 creations while at least 16 contexts remain, with one final
collection at quota exhaustion; failure is JavaScript TypeError. Codec
workspaces are lazy, and finished decoders retain only an end guard.
A host keeps no output backlog: each context has one 64-KiB output workspace,
the codec window/work state, and at most 64 KiB of transient GC-input copying
while processing. Backpressure and expanded output live in the ordinary
TransformStream queues; see [web-compress.md](web-compress.md) for limits and
measured memory. Hosts must check all gzip checksums, reject additional gzip
members and trailing bytes in every format, and restrict Brotli to RFC7932.
## Optional Web Crypto host capability

`web_crypto` uses an optional nullable function slot, like shared memory and
dynamic compilation, because a missing mandatory Wasm import cannot be tested
by guest code. There are **no new mandatory imports**. The exported mutable
funcref global is `ferroscript.crypto.host`, initially null. Set it before the
runtime start/run entry. A null slot omits Crypto, SubtleCrypto, CryptoKey and
crypto entirely. The Rust unit-instantiation/dynamic paths install it; for a
standalone artifact use `embedding::enable_crypto(store, instance)`.

The callback signature is `(i32 op, anyref handle, i64 a, i64 b, f64 c) -> anyref`.
It executes synchronously and must not reenter guest JavaScript or retain any
linear-memory pointer. Memory is the calling runtime's exported `memory`.
For op=1, handle is null, a is a byte address, b a byte length (0..65536), c=0.
Fill exactly that range from an OS CSPRNG. Return null on success, i31 3 on
failure (OperationError). Check arithmetic and memory bounds before writing.
The guest checks Web IDL types and the 65,536-byte quota before invoking it;
the Rust host independently checks all ranges. Buffers remain guest-owned and
are borrowed for the duration of the call. No random bytes are retained by the
host. The guest chunks the operation to fit its existing scratch reservation.
Custom hosts can install their own callback with this signature or leave it
null and install their own replaceable JavaScript globals. Constructor/method
replacement uses ordinary global assignment/defineProperty.

The algorithm operations use the same callback. A packed input range is
`(u64(byte_length) << 32) | u32(byte_address)`, carried in i64. All addresses
refer to the calling runtime memory; no pointer/range survives a call. The
return is null for a successful byte/boolean operation, an opaque anyref key
for successful key creation, or a **non-null** i31 error code: 0 TypeError,
3 OperationError, 28 NotSupportedError, 29 InvalidAccessError, 30 DataError,
31 SyntaxError. The existing runtime DSL's nullable i31 type includes null;
implementations must test null first when interpreting status.

| op | handle | a | b | c | Result written / returned |
|---|---|---|---|---|---|
| 2 digest | null | packed message | output byte address | hash id | 20/32/48/64 bytes; null |
| 3 import HMAC | null | packed raw key | bit length | flags | opaque key reference |
| 4 generate HMAC | null | 0 | bit length | flags | opaque key reference; OS CSPRNG |
| 5 export raw key | key | output address | exact byte length | 0 | raw bytes; null |
| 6 HMAC sign | key | packed message | output address | 0 | u32 LE length followed by MAC; null |
| 7 HMAC verify | key | packed message | signature address | signature length | u32 LE boolean at b; null |

Hash ids: 1 SHA-1, 2 SHA-256, 3 SHA-384, 4 SHA-512. Key flags are hash id plus
256 when extractable. Op 5 independently enforces extractability, and operations
6/7 use the handle's bound hash. Comparison is the HMAC crate's constant-time
verify_slice. Inputs are already snapshots, after synchronous normalization.
Verify's signature storage is overwritten by its result only after comparison.
For digest/sign, the output must be disjoint from the packed message range.

The Rust implementation represents a key by a GC-traced Wasmtime externref
containing an Arc of a private Key. The key's Zeroizing<Vec<u8>> never enters
guest memory on generation, signing or verification. Import makes one
host-owned secret copy; export makes a guest copy only for an extractable key.
Within-realm structured cloning shares the opaque host reference and creates
independent public metadata caches. There is no handle integer, registry,
per-operation root list or pending work queue. Collection of the final key
wrapper releases the reference and zeroizes its material, including store
teardown. Failed operations release temporary state; they do not invalidate an
otherwise live CryptoKey. Handles from another callback/store are rejected.

The callback's budget is initialized only on the first key: at most 16,384
live host key records, 64 MiB per key, and 256 MiB combined secret bytes per
runtime capability. Resource exhaustion returns OperationError. Garbage
collection releases the charges; cloning adds no charge for shared material.
Custom hosts must implement equivalent store isolation, unforgeability,
collection-driven release and bounded resource accounting. No extra mandatory
host imports are required by adding algorithms.

AES extends key flags with `algorithm_id << 16`: 5 HMAC, 6 AES-GCM,
7 AES-CBC, 8 AES-CTR, 9 AES-KW. A zero algorithm field retains the original
HMAC interpretation. AES has hash id zero and bit length 128, 192 or 256.
Operations 3/4 import/generate these keys with the same ownership and quotas.

Operations **8 encrypt/wrap** and **9 decrypt/unwrap** take the key handle,
`a=descriptor_address`, `b=48`, `c=0`. The descriptor has little-endian fields:

| Offset | Field |
|---:|---|
| 0 | packed message span (u32 address, u32 byte length) |
| 8 | packed IV/counter span; empty for AES-KW |
| 16 | packed additional-data span; empty except AES-GCM |
| 24 | packed output span (address, capacity) |
| 32 | u32 actual output length, written on success |
| 36 | u32 GCM tag length in bits, or CTR counter length in bits |
| 40 | u32 algorithm id, required to match the key |
| 44 | reserved |

All inputs and the descriptor must be disjoint from output; ranges are checked
independently. The runtime reserves message length + 32 output bytes, sufficient
for CBC padding and GCM/KW tags. GCM ciphertext appends its authentication tag;
decryption consumes it. The built-in Rust host accepts GCM IVs of 1–32 bytes
and tag lengths 32/64/96/104/112/120/128 bits; empty or longer IVs return i31 3
(OperationError). This IV bound is documented in web-crypto.md. CBC includes/removes PKCS#7 padding. CTR increments only
the specified low counter bits and rejects a message that would reuse a counter.
KW uses RFC 3394's integrity check. Authentication/integrity/padding failures
return i31 3 and zero the entire output span. A host must not reenter **or run
guest collection** while borrowing the descriptor or bytes. All buffers remain
guest-owned; no input/output pointer is retained and no host result Vec is used.

HKDF and PBKDF2 extend algorithm ids to 10 and 11. Import operation 3 accepts
raw secrets (including zero bytes), with `b` their bit length, no hash flag,
and extractable=false. Generation and export are unsupported. Operation **8**
also derives bytes: span 0 is salt, span 8 HKDF info (empty for PBKDF2), span
16 empty, span 24 the exact requested output capacity; offset 32 initially
holds that requested byte count and is overwritten with the actual count.
Offset 36 is PBKDF2's u32 iteration count, offset 40 the algorithm id, and
44 a hash id (1..4); AES writes zero there. Both KDFs reject non-byte-aligned
or null bit lengths in the runtime. HKDF rejects expansion beyond 255 digest
outputs before allocating. PBKDF2 rejects zero iterations, even with zero output.
No result Vec, pending request registry or per-iteration host crossing is added.

NIST elliptic curves use algorithm ids 12 ECDSA and 13 ECDH. Flags add
`curve_id << 9` (1 P-256, 2 P-384, 3 P-521); hash low byte is zero for key
creation. The host retains parsed curve keys; these allocations count toward
the same key/byte budgets and are released by the final traced owner.

| op | handle | a | b | c | Result |
|---|---|---|---|---|---|
| 10 curve import | mutable anyref GC array, length 3 | packed key bytes | format id | key flags | null; array[0] opaque imported key |
| 11 curve generation | mutable anyref GC array, length 3 | 0 | 0 | key flags | null; array[0] private, array[1] public |
| 12 curve export | opaque key | output address | capacity | format id | u32 LE length, then encoded bytes |
| 13 agreement | anyref GC array [private handle, public handle] | output address | 0 | requested bits; -1 for all | u32 LE byte length, then secret |

Format ids are 0 raw SEC1, 1 SPKI DER, 2 PKCS8 DER, 3 UTF-8 JSON containing the
already-converted JWK dictionary. Public generated keys are always extractable.
On generation/import, the output array is rooted through the call; its third slot
is an i31 address for optional public RSA metadata (ignored for other curves); entries are
traced opaque references, never numeric handles. On failure, discard the array.
Export independently checks extractability/type. The runtime supplies 32,768
bytes of capacity for encoded curve export. Host-side JSON export contains
only curve/key material fields; the runtime adds private-policy ext/key_ops.

Operations 6 and 7 also serve ECDSA. Op 6 c is hash id and the output capacity
is at least 136 bytes; the result has a u32 length and P1363 signature bytes.
Op 7 c is `hash_id * 4294967296 + signature_byte_length`, exactly representable
in f64. Input signatures are at b, and b is overwritten with the u32 boolean
after verification. Agreement supports omitted length and non-byte lengths;
unused low bits of the final result byte are zero. Reject another store's key,
an algorithm/curve/type mismatch, oversized length, and invalid curve points.
No host allocation, borrowed slice or result root survives the call except
material explicitly owned by a returned opaque key.

The same curve operations support 14 Ed25519 and 15 X25519, with curve_id=0.
Raw public keys are exactly 32 bytes; DER follows RFC8410 with absent algorithm
parameters. Key generation uses 32 OS-random seed bytes. Ed25519 operations 6/7
use hash_id=0 and a 64-byte signature. X25519 uses operation 13, and an all-zero
shared result is OperationError (constant-time comparison). JWK host exports
contain crv/d?/kty/x; the runtime supplies alg=Ed25519 for Ed keys and policy
ext/key_ops. There are no additional imports or canonical Wasm types.

RSA uses ids 16 RSASSA-PKCS1-v1_5, 17 RSA-PSS, 18 RSA-OAEP, curve_id=0,
and a bound hash id in the flags' low byte. Op 10 imports SPKI/PKCS8/JWK (raw
is unsupported). For op 11, a is the packed unsigned-big-endian public exponent
and b is modulus bits (1024..8192); there are no hidden per-key metadata calls.
Before invoking op 10/11, output array slot 2 contains an i31 metadata address.
For RSA the host writes u32 LE modulus bits, u32 LE exponent byte length (1..5),
then the minimal unsigned exponent bytes at address+8. It still places key
references in slots 0/1; the third slot remains the caller's address. Public
metadata is copied into independent private-policy buffers by the runtime.

RSA-OAEP uses the existing 48-byte op 8/9 cipher descriptor: offset 8 is the
arbitrary binary label, offset 44 is the bound hash id; output capacity is the
modulus length in bytes. Encryption requires a public key, decryption a private
key. Decrypt and sign explicitly use OS-random blinding. Multi-prime RSA
imports are unsupported (DataError), and invalid generation parameters are
OperationError. Public exponent bounds are odd 3..2^33-1.

| op | handle | a | b | c | Result |
|---|---|---|---|---|---|
| 15 RSA sign | private key | packed message | output address | PSS salt bytes; 0 for PKCS | u32 LE signature length then at most 1024 bytes |
| 16 RSA verify | public key | packed message | verification descriptor | PSS salt bytes; 0 for PKCS | u32 boolean written at descriptor+8 |

The verification descriptor contains u32 LE signature address, u32 LE length,
u32 result. The host reads the signature before writing the result. All input
ranges and output capacities are validated. Signature/hash/algorithm policy is
bound to the opaque key; no secret material or arithmetic state is serialized
by getters. Public metadata and signatures share the existing scratch storage;
they do not introduce a buffer registry. Imported key bytes remain private
snapshots and are erased after the host returns, including error paths.

### Engine-owned WebAssembly service

`web_assembly` now defaults on in Script and Browser and off in Test262. This
supersedes the older Browser inventory for this namespace. The Rust embedding
API's `HostLayer` supplies the service automatically; implementing the
`embedding::Host` trait requires no new callback. `Host::allow_web_assembly(realm)`
may deny author compilation: synchronous and asynchronous compilation then
produce `WebAssembly.CompileError`. Store fuel, epoch deadlines and an installed
ResourceLimiter apply to author Wasm as well as JavaScript. The additional
author allocation quota supplements that limiter.

A host implementing the Wasm contract without the Rust host layer has two
choices: build the runtime with `web_assembly: Some(false)` and supply its own
namespace, or implement the native-facade service. Its lazy requirements are
recorded in the `WebAssembly` row in `src/web_platform.rs`:

* `ferroscript:engines.load (i32) -> i32` loads the trusted native facade at the
  runtime's current data/code-table positions. Negative configuration addresses
  identify the namespace request. The configuration cell contains option bits
  and a table slot for the private guest-to-guest Fetch bridge. The result is
  the namespace getter's external-table slot plus one; zero means unavailable
  and class materialization throws TypeError. No author bytes are engine code.
* The facade imports `ferroscript:wasm.bootstrap (i32) -> i32`. Kind 1 returns
  the external-table slot of the service `(i32, anyref, anyref) -> anyref`;
  kinds 2 and 3 return escaped-exception converters `(ref exn) -> anyref` and
  `anyref -> (ref exn)`; kind 4 returns the private guest bridge's slot
  (Fetch consumption and Module-clone brand registration). These
  slots are installed only when first requested. Whole modules route these
  requests through reserved negative `engines.load` operations instead.
* The class service implements the operation ABI in `src/web_assembly.rs`, using
  the same Engine and Store, the facade's exported conversion helpers, and its
  JSException tag. It must root/traverse all retained JS references, preserve
  wrapper/exception identity, and synchronize/detach exposed buffers after
  successful growth before re-entering JS. Import callbacks re-enter the JS
  call protocol; they do not run a microtask checkpoint.
* A direct-call implementation requires this vendored Wasmtime's private trap
  landing pad, traced exception-wrapper slot, resource accounting and growth
  signal. A different host may use typed host frames to catch language traps
  instead. It must preserve JS try/catch placement and exception identity;
  epoch/fuel interruption remains host termination and is never translated
  into a catchable JavaScript or Wasm exception.

The prototype's ABI is internal, not an independent stable C interface. A host
without these operations must disable the group or return the documented lazy
loader failure, rather than installing a partly functional service. Built-in
Response streaming additionally requires the built-in Fetch/Streams family;
a host's foreign Response class does not carry its private brand.

For an Engine with run-time compilation disabled, a precompiled **whole**
module can carry the complete facade and report CompileError for author bytes.
A separately precompiled shared runtime still needs a matching precompiled
native facade or the compiler for its first class materialization. The current
runtime distribution does not yet bundle that facade. The whole-module test
establishes compilation-denial behavior, not every resource API: first use of
an external-memory accessor or generated adapter also needs its trusted helper
module precompiled or the compiler available. Compiler-disabled deployments
should disable the group until they supply those trusted modules. Compiler
presence is distinct from `allow_web_assembly` policy.

#### Resource reflection and resizable views

The current internal class-service ABI adds operation 56 for independent
resource type records (Memory/Table/Global/Tag; return JSON text), and operation
57 for an explicit Memory buffer-mode switch. Operation 10 returns the current
mode's buffer; operation 57 with an absent third argument requests fixed mode,
and with the native true value requests resizable mode. The resource handle is
the second argument. The same-mode result preserves buffer identity. A switch
allocates and roots the new buffer before detaching the old one.

The facade exports `func/fs_web_asm_resizable_buffer`
`(i32 length, i32 accessor_base, i32 maximum, i32 resize_slot) -> anyref` and
`func/fs_web_asm_buffer_refresh (anyref buffer, i32 length) -> i32`. The first
constructs an aliased, non-transferable ArrayBuffer with immutable resizability
and logical maximum; the second refreshes its ExternalBytes length in place.
The resize slot has signature `(i32 new_byte_length) -> i32`: trusted code grows
the memory in whole pages and returns -1 on ordinary refusal. Epoch/fuel/host
termination must propagate as termination, not be returned as -1.

The canonical Memory wrapper now caches its buffer as a traced GC edge. On a
hit the getter checks detachment instead of calling the service. Synchronizing
successful growth **before every author-to-JS callback and return, including
exception paths**, is therefore part of the contract. Fixed grow(0) also
detaches. Resizable growth refreshes length without replacing the wrapper.
Explicit mode switches update the facade cache and detach the former buffer.
Shared-memory constructors remain outside this implementation's allocation
profile; do not advertise shared/resizable support with fixed-buffer behavior.

Optimized export metadata may opt into the engine's private scalar table
protocol. A custom host can instead report no fast slot and supply the ordinary
argument-vector entry; it must not forge a scalar marker unless its signature,
realm, result-cell and trap contract agree with this runtime. The marker ABI is
internal and versioned with the generated facade, not a stable embedding ABI.
