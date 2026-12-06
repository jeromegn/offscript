# Async performance: native promise core

Status: lane `agent/async-perf`. Promise states, reactions, the microtask
queue, `await` in compiled async functions and the fast path of
`Promise.prototype.then` are native Wasm (the "native promise core" in
`vendor/jawsm/src/wasm.rs`). `src/ecmascript/promises.js` keeps the public
API and the observable slow paths: species constructors, custom capabilities,
the Promise constructor's resolving functions, the thenable job with real
resolving functions, combinators and `finally`.

## Where the time went

At trunk `6fac1e7` an `await` of a resolved native promise cost about
38,000 user-space instructions (1.8 µs). A profile of the run phase showed
no single hot spot: about 22% global variable lookups (`get_variable`,
`variablemap_get` and the binding resolver for prelude helpers such as
`__fsQueue`, `__fsOwner` and `__es`), generic calls through `__es.call1` and
`call_function` with a fresh `JSArgs` each, named property reads of the
promise's `_state`, `_value` and `_reactions` own properties, and copying GC.
Each await also allocated two continuation closures, a six-element reaction
array, three job slots in a guest array and an argument array per call.

## Representation

- A promise is an ordinary `Object` whose `value` slot holds a
  `PromiseRecord { state, result, reactions }`; the record is the
  [[PromiseState]] brand (`fs_is_promise_object`). Promises no longer have
  `_state`, `_value` and `_reactions` own properties, which scripts could
  read and overwrite.
- `reactions` is null, one `PromiseReaction`, or a `PromiseReactionList`
  in registration order. Most promises have zero or one reaction.
- A `PromiseReaction` has a kind: an async function's await (the resume
  Function), internal callbacks without a capability, an intrinsic child
  promise, a custom capability, or "adopt" (the reaction the intrinsic `then`
  registers inside a PromiseResolveThenableJob).
- The microtask queue is one ring of five-slot entries
  `[tag, a, b, c, owner]` with power-of-two capacity. Jobs do not allocate:
  an await of a settled promise or a non-promise value queues the resume
  Function and the value directly. After a drain the queue keeps at most
  256 entries of storage. The 100,000-turn budget of the guest queue is kept.
- HTTP builds record the request owner (`__fsOwner`) with each job, as the
  guest queue did; `async_lower::install` replaces the two owner stubs. Script
  builds never read or write it.

## FinalizationRegistry cleanup

`src/collections.js` registers its poll with `__es.finalization_poll` on the
first `register`. Whenever a drain finds the ring empty, it calls the poll,
which moves the cells of dead targets to their registries and queues one
cleanup job per registry with dead cells (`__es.queue_job`, request owner 0);
the drain continues while the poll queued jobs. Cleanup therefore never runs
inside the job that found a target dead, registries are cleaned in the order
the poll finds their cells, and cleanup jobs are ordinary jobs: an exception
leaves the drain as before, and they count toward the microtask budget.
`register` also polls every 1,024 registrations, which only queues jobs.

## Async functions

`async_lower` still compiles each async function into typed continuation
nodes over a GC frame. The call wrapper creates the result promise natively
and runs the first node directly in the caller's execution context (there is
no entry closure). Each await site has one continuation Function, created on
the site's first await in an activation and kept in the frame; it resumes the
fulfilled or rejected edge according to two globals set by the drain
(`fs_async_resume_ok`, `fs_async_resume_value`). `fs_async_await` performs
PromiseResolve(%Promise%, value) and PerformPromiseThen without a capability.
Continuations carry the arrow bit, so a call passes the frame as the receiver
without the sloppy-mode `this` coercion of ordinary functions (which boxed
nothing but cost an `is_object`/`ToObject` pair on every resume); they keep
the source function's [[HomeObject]] and strictness.

Wherever the runtime performs PerformPromiseThen(PromiseResolve(%Promise%, v))
for a `v` that is not an object (an await, an async generator's `yield` or
AsyncFromSyncIteratorContinuation's value wrapper), the new promise would be
fulfilled at once and never be reachable, so the reaction job is queued
directly instead of allocating it.

## Promise constructor

`new Promise(executor)` keeps its argument checks in `promises.js` and calls
`__es.promise_construct`, which brands the receiver and calls the executor
with native resolving functions. A pair shares one
`PromiseResolvingState { promise, resolved }`, passed as the captured
receiver (the arrow bit), and has the resolving functions' metadata: anonymous,
length 1, no [[Construct]] and no `prototype`. The PromiseResolveThenableJob
uses the same functions when it must call a `then` method.

## Async generators and async-from-sync iterators

The request queue driver of `docs/async-generators-design.md` is native
(`fs_ag_*`). Its state is in internal slots of the `AsyncGenerator` struct:
[[AsyncGeneratorState]], the operand mode of a pending await and
[[AsyncGeneratorQueue]] as flat `[kind, value, promise]` triples. A drained
queue keeps at most four requests of storage. An await by the body registers
a reaction for the generator itself (reaction kind 5, or job kind 4 for a
settled promise or a plain value), so no settlement closures exist.

`%AsyncFromSyncIteratorPrototype%` is native too (`fs_afs_*`). GetIterator
creates the wrapper with its [[SyncIteratorRecord]] in the object's value
slot instead of `_i` and `_n` properties, whose assignment ran any setter a
script had defined on `Object.prototype`. AsyncFromSyncIteratorContinuation's
unwrap and close steps are reaction kind 6, not two closures per step.

`src/ecmascript/async_generators.js` now only installs these methods and
`%AsyncIteratorPrototype%[@@asyncDispose]`, inside one closure: its 24
`__fsAG*`/`__fsAFS*` helpers are no longer global bindings or properties of
`globalThis`, and replacing those names has no effect
(`tests/js/async_generator_internals.js`).

## queueMicrotask

`queueMicrotask(callback)` (HTML 8.7, "microtask queuing") is a global with
the WebIDL operation's attributes (writable, enumerable, configurable; length
1; no [[Construct]]). A non-callable argument throws a TypeError. The callback
is queued as job kind 5 in the same ring as promise jobs, so all microtasks
run in one FIFO order, and is called with no arguments and an undefined
receiver. An exception it throws is reported, as HTML's "report the
exception" requires, instead of propagating: `Uncaught ` and the value's
string form are written to stderr (descriptor 2; harnesses that capture
output see it in the captured stream), and the checkpoint continues with the
next job. Reporting is the only behavior that differs from a promise job,
whose handler exceptions reject the derived promise. There is no `error`
event, since the script host has no event target. The callback's request
owner is recorded as for any other job.

## Microtask budget

A checkpoint (`__fsDrain`) throws `Error: Microtask budget exceeded` once it
has run more jobs than `fs_microtask_budget`; 0 or less means no limit. The
module default is 100,000, the guest queue's old constant, so harnesses and
the Test262 executor, which do not set it, behave as before and fail fast on
runaway job loops.

Hosts set it after instantiation, on the runtime instance, before the
program runs or between checkpoints:

- Wasm: the export `offscript.microtask_budget`, `(param i32)`. A host
  instantiating a linked unit calls it on the runtime instance
  (`units::instantiate` returns both instances).
- Rust: `offscript::set_microtask_budget(&mut store, &runtime, budget)`
  (false if the module predates the export), or
  `RunOptions { microtask_budget: Some(n), .. }` for `run_program`.
- CLI: `offscript run` sets no limit unless given `--microtask-budget N`.
  A script program has a single checkpoint, after its last statement, so any
  job limit there bounds the program's entire async work, not a busy loop
  between events; `--fuel N` bounds execution as a whole.
- HTTP (`serve`) keeps the module default: each request event drains, so the
  budget bounds the work one event triggers.
- A browser host should set 0 and bound responsiveness with time instead,
  for example with Wasmtime epoch interruption (an epoch deadline callback
  that yields or aborts), since a job count says nothing about how long the
  page is blocked.

## Prelude globals

`src/ecmascript/promises.js` declares only the global `Promise`; every
helper is local to one closure, so none is a binding of the global scope or a
property of `globalThis`. The microtask checkpoint `__fsDrain`, which
compiled programs (including the protected Test262 executor's appended
`__fsDrain();`) and the HTTP runtime call by name, is declared by
`ecmascript::install` the way `__es` is: a declared binding that is not a
`globalThis` property. `Array.fromAsync` and `AsyncDisposableStack` call the
native `__es.promise_await_callbacks` and capture the intrinsic `Promise`
instead of reading promises.js helpers. The HTTP request owner `__fsOwner`
moved to `src/http/web.js`, the only code that reads it; script programs no
longer have it, and the native drain resets it to 0 after each checkpoint.

Global lexical bindings are not free. `get_variable` reads a global
`var`/function binding directly only if a 64-bit filter of global lexical
names (`fs_global_lexical_filter`) does not contain the name's bit. Turning
the 21 promises.js helpers into script-level `const` declarations set about a
third of those bits and pushed unrelated globals onto the slow path: Zoo
DeltaBlue +9.4%, Raytrace +8.0% and Richards +4.9% instructions. Runtime
preludes should keep helpers in closures or on `__es`; this branch adds one
lexical name (`__fsDrain`) and removes one (`__fsSpeciesSymbol`), so the
filter holds as many runtime names as on trunk.

`tests/js/prelude_globals.js` fails on any `__fs` property of `globalThis`, and
on a former helper name that is visible as a binding. `src/iterables.js` and
`src/collections.js` are now each one closure, and `src/ecmascript/strings.js`
no longer binds the two string helpers nothing used. The four iterator helpers
other preludes need (`each`, `is_object`, `iterator`, `iterator_prototype`) are
handed over on `__es`, which promises.js, url.js and timers.js read;
`tests/js/prelude_globals_shadow.js` declares page globals with the old names
and runs Map, Set, WeakMap, iterators, strings and Promise.all.

`JAWSM` (`vendor/jawsm/prepend.js`) is also a global helper object, and HTTP
programs still see `__fsOwner` and the HTTP runtime's own helpers. A script
that declares `__fsDrain` itself now gets a redeclaration SyntaxError
instead of silently replacing the checkpoint.

The `http-quickjs` reference engine evaluates `ecmascript::SOURCE` inside
QuickJS with a small `__es` shim that lacks the promise helpers the guest
runtime has called since before this branch (`promise_constructor`,
`mark_promise_object`, `call1`), so it fails at startup; it needs a shim for
the native promise core before it can serve as a reference again.

## Promise protector

Some fast paths skip property reads that the specification performs. They
are taken only while a protector holds, in the style of V8's protector cells.

Invariants, checked where the specification performs the read:

1. `%Promise.prototype%.constructor` is the original data property and holds
   `%Promise%` (Await's PromiseResolve, SpeciesConstructor).
2. `%Promise.prototype%.then` is the original data property and holds the
   intrinsic `then` (resolving a promise with a promise).
3. `%Promise%[@@species]` is the original accessor and its getter is the
   original `get [Symbol.species]` (SpeciesConstructor).
4. Per promise: the brand, the intrinsic prototype (`own_prototype` is
   `%Promise.prototype%`) and no own string-keyed properties (`size == 0`).
   This replaces write barriers on instances: an own `then` or
   `constructor`, or any other own property, simply makes that promise take
   the generic path.

`fs_promise_protect`, called once at the end of `promises.js`, pins the
three property cells (the `Property` structs and their indices in the maps)
and sets `fs_promise_protector`. A check of invariants 1-3 verifies that the
cell is still at its index in the current map of the intrinsic and still holds
the original value (and, for the accessor, the original getter). The first
check that fails clears `fs_promise_protector` permanently; every later
operation takes the generic path. Checking at the read rather than in the
write paths covers every way to change a property (assignment, which updates
the `Property` in place, `defineProperty`, `delete`, freezing, replacing a
map) without adding work to any property write, and an invalidated protector
cannot become stale. The cost is about ten loads and compares per
operation, against a generic `[[Get]]` through the prototype chain.

Fast paths and their conditions:

| Operation | Skipped read | Requires |
| --- | --- | --- |
| `await p`, PromiseResolve(%Promise%, p) | `p.constructor` | 4, 1 |
| resolve(q, p) | `p.then` | 4, 2 |
| `p.then(f, r)` | `p.constructor`, `C[@@species]` | 4, 1, 3 |
| thenable job with the intrinsic `then` | species reads; resolving functions and child promise, which are unreachable | 4, 1, 3 |

Everything else (subclasses, foreign thenables, patched intrinsics) uses the
generic steps, natively or in `promises.js`. `tests/js/promise_protector_*.js`
patch each guarded property while jobs are pending (in-place assignment,
accessor redefinition, delete and restore, an instance's own `then` and
`constructor`, `setPrototypeOf`, `Symbol.species`) and check the exact job
order afterwards. Their expected output was derived from the specification
and matches trunk, whose guest runtime always takes the generic path.

## Benchmarks

`bench/async/run.py --offscript BINARY [--offscript OTHER]` compiles each
`bench/async/*.js` with N and with N = 0, counts `instructions:u` for both
and reports the difference per operation, plus the in-program elapsed time
per operation (best of the repetitions).

## Results

Measured on 2026-10-30 against trunk `1287ed3` on a shared, loaded host.
Instruction counts are user-space instructions per operation, the
difference between N = 20,000 and N = 0 (median of three); times are the best
in-program elapsed time and vary by about 2x with host load.

| Benchmark | Trunk instr/op | Lane instr/op | Ratio | Trunk µs/op | Lane µs/op |
| --- | ---: | ---: | ---: | ---: | ---: |
| `await` of a resolved promise | 38,540 | 2,704 | 14.3x | 3.60 | 0.15 |
| `await` of a plain value | 63,065 | 2,316 | 27.2x | 3.05 | 0.15 |
| 100 interleaved async functions | 63,773 | 2,038 | 31.3x | 3.15 | 0.10 |
| async call awaited by its caller | 129,662 | 7,214 | 18.0x | 13.25 | 0.65 |
| `await new Promise(r => r(1))` | 71,648 | 12,938 | 5.5x | 3.45 | 0.65 |
| `then` chain link | 95,463 | 21,077 | 4.5x | 5.35 | 1.05 |
| batched scheduler task | 78,360 | 15,775 | 5.0x | 4.05 | 0.90 |
| `for await` over an async generator | 178,709 | 17,427 | 10.3x | 8.75 | 0.90 |
| `for await` over an array | 170,654 | 29,186 | 5.8x | 7.30 | 0.70 |

What remains per operation is mostly not promise machinery:

- An await is two Wasm calls into the core, one ring entry and one resume
  through `call_function`/`fs_call_explicit` (saving and restoring the
  execution context) plus the continuation's frame reads and writes. Frame
  fields are `anyref`, so numeric locals of async functions stay boxed:
  `sum += await i` allocates Numbers, and GC is about a third of the
  remaining cost. Typed frame fields (running numeric-local inference before
  the coroutine split) are the next large step for async-heavy code.
- `then` chains and the scheduler are dominated by the closures and calls in
  the benchmark code itself (`fs_call_scalar_explicit`), and a chain of 20,000
  pending promises by copying GC of the live chain.
- Each promise is an `Object`, its own empty `PropertyMap` and a
  `PromiseRecord`; the property map is the largest of the three and exists
  only because every `Object` has one.

Memory: a pending await holds one `PromiseReaction` (7 fields); each await
site creates its continuation Function once per activation. Before, every
await allocated two continuation Functions, a six-element reaction array and
argument arrays, and each promise carried three own properties. Queued jobs
take five slots of the ring and no allocation; the ring and an async
generator's queue release storage above 256 entries and four requests once
drained. Peak RSS of the CLI is dominated by Wasmtime compilation (about
1.1 GB), so it does not show these differences.

Zoo instruction counts do not involve promises, but before
`agent/perf-layout` they moved by up to 4% with unrelated changes to interned
string offsets: the global and named-property lookup caches were
direct-mapped by string offset. With this branch's strings DeltaBlue measured
+3.8% and Richards +0.3%; lengthening one prelude error message by 20
characters gave DeltaBlue +0.2% and Richards +3.7%. The branch carried a
lengthened message ("The Promise executor must be a function") that happened
to keep both within 1%. With the layout fix on trunk `6e4a6f2` the natural
message is back. Against a fresh build of trunk `1287ed3` the perf gate
measures raytrace -0.1%, richards -0.7%, navier-stokes -0.0%, deltablue
+0.2%, splay +0.1% and crypto -0.0%; outputs grow by 0.2-0.4% (the native
promise core, queueMicrotask and the budget export ship in every program).

The guest queue's fixed budget of 100,000 jobs per drain, which a
`for await` over about 50,000 async-generator items (two jobs each) already
exceeded, is now a host setting (see "Microtask budget").
