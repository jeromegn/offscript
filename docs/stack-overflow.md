# Unbounded recursion: a catchable RangeError

Before this guard, `try { (function r() { r(); })(); } catch (e) { }` ran the
guest into Wasmtime's stack limit. That is a trap ("call stack exhausted"), not
an exception: no `catch` can see it, and the instance is dead. A program now
gets what every JavaScript engine gives it, a `RangeError` ("Maximum call stack
size exceeded") that it can catch, with the instance still usable afterwards.

## The guard

`fs_call_explicit` (`vendor/jawsm/src/wasm.rs`) is the one place that invokes a
compiled JavaScript function: `call_function`, constructors, getters and
setters, conversions, Proxy traps, every built-in that calls back, generator
and async resumption, and the cloned scalar-argument entries
(`fs_call_scalar_explicit`, made by `src/call_arguments.rs`) all reach it.
Self tail calls that replace the Wasm frame (docs/test262-strict-self-tail-calls.md)
do not nest and are not counted. The guard is a budget in a Wasm global:

```text
previous = fs_call_budget
if previous <= 0 { return fs_call_depth_exceeded() }   // cold; throws RangeError
fs_call_budget = previous - 1
... call the function ...
fs_call_budget = previous                               // normal return
```

and `fs_call_budget = previous` again in the `JSException` and
`GeneratorReturn` handlers. `fs_call_explicit` already had those handlers to
restore `current_function`, the home object and the strict flag, so accounting
costs no new try region. Every frame writes back the exact value it saw, so a
frame that unwinds restores its own level whatever happened below it. A level
is never lost or leaked by exceptions, generators (each resume is a call),
async continuations (jobs run from the queue at the shallowest depth) or
re-entry from the host, and a stray imbalance would heal at the next return.

The failing call throws before it changes any state. Building the error is
itself a counted call (the `RangeError` constructor), so `fs_call_depth_exceeded`
lends it a few levels past the limit and puts the budget back before throwing.

The cold path matters for cost: written as `if ... { fs_call_depth_exceeded(); }`
with the check's values still live afterwards, the guard cost 26 instructions
per call; returning the result of the cold call (`return fs_call_depth_exceeded();`),
so nothing is live after it, brought that to 9.

## The limit

The host sets it with the `ferroscript.max_call_depth` export, like
`ferroscript.microtask_budget`: `set_max_call_depth(store, runtime, n)`,
`RunOptions::max_call_depth`, `ferroscript run --max-call-depth N`. `n` is how
many calls may nest (a function, getter, callback or built-in invoked from
compiled or runtime code counts one); the call after that throws. 0 removes the
limit and leaves only Wasmtime's own. Call it before the program runs, or while
no call is active. The default is 1,000.

The limit has to be *well below* what the Wasm stack holds, because a call
costs a different amount of stack depending on what is between it and the
next call. Measured on Wasmtime's default 512 KiB stack, the most calls that
fit (counted calls, not recursion cycles):

| Recursion through | Counted calls before the stack ran out |
| --- | ---: |
| plain functions, mutual recursion, `new`, classes, `Reflect.apply` | 1,100 |
| generators, `Array.prototype.map/forEach/reduce`, JSON with replacers | 950-1,100 |
| getters, setters, `toString`, `valueOf`, `Symbol.toPrimitive`, template literals | 510-700 |
| Proxy traps (`get`, `set`, `has`, `defineProperty`, ...) | 420-530 |

So plain recursion costs about 0.45 KiB per counted call and the worst path
about 1.2 KiB. A single limit therefore has to follow the heaviest path, and on
512 KiB that would be about 300 calls, well below what programs recurse today
(1,100). `runtime_config()` now gives the guest a 2 MiB Wasm stack
(`WASM_STACK_BYTES`), four times the default, and the runtime's default limit
of 1,000 leaves at least 1.7x headroom on the heaviest path (1,694 counted
calls fit) and 4x on plain recursion (4,400):

```text
default limit  <=  max_wasm_stack / RECOMMENDED_STACK_PER_CALL   (2 MiB / 2 KiB = 1,024)
```

An embedder that builds its own `Config` with Wasmtime's default stack should
call `set_max_call_depth` with about 250, or raise `max_wasm_stack` to match.

## The native stack under the Wasm stack

Wasmtime does not look at the native stack. It runs Wasm on the calling
thread's stack and traps when the stack pointer is `max_wasm_stack` below where
the guest was entered. A thread whose native stack is smaller than that does
not trap on deep recursion: it runs off its own stack and takes the process
down with SIGSEGV, with no RangeError and no catchable error of any kind.

**Requirement.** Every thread that runs guest code (anything that calls into a
Wasm export: `run`, a microtask or timer export, an HTTP dispatch export) must
have a native stack of at least `max_wasm_stack` plus 2 MiB, which is room for
the host frames below the entry (the Wasmtime trampoline, the calling Rust
code, imports in the middle of a deep guest stack) and for compiling on the
same thread. With `runtime_config()` that is 4 MiB; the crate gives its own
threads `GUEST_THREAD_STACK_BYTES`, 16 MiB, which matches the compiler threads
that already had it (the parser and the lowering recurse on the source). Rust's
default for a spawned thread is 2 MiB, Tokio's is 2 MiB, the main thread has
whatever `ulimit -s` says (8 MiB by default, but containers and `ulimit -s`
change it) and a libtest thread has 2 MiB.

Measured on a runaway `(function r() { r(); })()` with the guard off
(`--max-call-depth 0`) under `ulimit -s 1024` (a 1 MiB main thread): before
`main` ran the CLI on its own thread the process aborted with "thread 'main'
has overflowed its stack" (exit 134); now the same run ends as Wasmtime's
"call stack exhausted" trap (exit 1). With the guard on, either one stops with
the RangeError first.

The crate exports what it uses itself:

- `guest_thread_builder()`: a `std::thread::Builder` with
  `GUEST_THREAD_STACK_BYTES`, for a thread that compiles or runs guest code;
- `with_guest_stack(f)`: runs `f` on such a thread and returns its result (a
  panic is resumed), for an entry point on a thread you do not spawn, such as
  `main`.

A compile-time assertion keeps `GUEST_THREAD_STACK_BYTES` at least
`WASM_STACK_BYTES` plus 2 MiB. If you raise `max_wasm_stack`, raise your thread
stacks with it.

### Where guest code runs in this repository

| Thread | Stack | |
| --- | --- | --- |
| CLI main thread: `run`, `repl`, `compare`, `test262 run` and `test262 batch` (the Test262 workers are processes, each running this), benchmark and stateful runs | `with_guest_stack` in `src/main.rs`: 16 MiB | was the process's `ulimit -s` |
| `js`, `profile`, `navier`, `wasm-bench` binaries | `with_guest_stack` in their `main` | same |
| HTTP guest threads, `ferroscript-http-N` (`src/http/server.rs`) | `guest_thread_builder()`: 16 MiB | **was 2 MiB**: a runaway handler could take the server down |
| Tokio workers and blocking pool of `serve` and `ferroscript-http`, which compile modules and start the guest threads | `thread_stack_size`: 16 MiB | was 2 MiB |
| Test262 agent threads (`src/test262_agents.rs`) | `guest_thread_builder()`: 16 MiB | already 16 MiB |
| Compiler threads (`lib.rs`, `backend.rs`, `units.rs`, `dynamic.rs`, `repl.rs`, `modules.rs`, `module_bundle.rs`, `http/guest.rs`, ...) | 16 MiB, literal | they compile; they do not run guest code |
| `tests/js_regressions.rs` worker threads, which run every script in `tests/js` | `guest_thread_builder()`: 16 MiB | was 2 MiB |
| `src/shared_memory.rs` test threads | `guest_thread_builder()` | was 2 MiB; they run a few instructions |
| Library and integration tests on libtest threads (2 MiB) | not changed | see below |

Rust's test threads cannot be given a stack from inside the test binary. The
many tests that run a small program there stay within it because the guard
stops recursion after at most about 1.2 MiB of guest stack; a test that
recurses deliberately must run on a thread it spawns, as the tests in
`src/host.rs` do. Running the test binaries with `RUST_MIN_STACK=8388608` gives
every libtest thread 8 MiB; `scripts/agent-cargo.sh` (protected) is the place
to export it.

The tests in `src/host.rs` (`cargo test --lib call_depth`) run the guard on a
thread with exactly the minimum, `WASM_STACK_BYTES` plus 2 MiB: the paths with
the most stack per call (getters, `toString`, Proxy traps, sort comparators,
JSON) must throw RangeErrors at the default limit, and with the guard removed
(`max_call_depth` 0) the same recursion must end as Wasmtime's "call stack
exhausted" trap, not as a native stack overflow. A third checks that
`with_guest_stack` from a 256 KiB thread works.

### For the host contract

Text for `docs/host-contract.md` (a row in "Engine configuration" and a short
section after it):

> | `max_wasm_stack` | The runtime throws a RangeError after `ferroscript.max_call_depth` nested calls (default 1,000), which costs up to about 1.2 KiB of Wasm stack each. `runtime_config()` sets 2 MiB; with Wasmtime's default 512 KiB, set the depth to about 250. |
>
> **Stack and recursion.** Wasmtime runs the guest on the calling thread and
> limits Wasm to `max_wasm_stack` bytes below the stack pointer where the
> guest was entered; it does not know the thread's native stack. Every thread
> that calls into the guest must have a native stack of at least
> `max_wasm_stack` plus 2 MiB (4 MiB with `runtime_config()`). On a smaller
> stack, recursion that passes the depth limit (or runs with the limit off)
> overflows the native stack and kills the process instead of trapping. The
> usual offenders are Rust's spawned threads and Tokio's workers (2 MiB each)
> and a main thread under a small `ulimit -s`. In a browser build the same
> holds for whatever thread, worker or fiber runs the module. The depth limit
> is set before the program runs with the `ferroscript.max_call_depth` export
> (`0` removes it, leaving only the trap that kills the instance).

## Cost

Calls are the guard's whole cost: one load, a compare, a store at entry and one
store at exit, in a function that already saves and restores four other
globals. Instructions per call, from `perf stat -e instructions:u` of
`fib(30)` (2.69 million calls) minus `fib(3)`, trunk against this branch: 801
and 810 (+1.1%), the worst case, since a call is nearly all of that program.

`scripts/perf-gate.py` (reference: the trunk build at `3662c9d`, CPUs 18 and 19,
one score repetition, other agents' gates running on the host), workload
instructions: raytrace +0.2%, richards +0.4%, deltablue +0.7%, navier-stokes
+0.0%, splay -0.0%, crypto -0.0%. Compile instruction counts are unchanged
(at most +0.0%); each program's Wasm grows by 390 bytes (+0.03%): the export,
the thrower and the stack-depth global. The scores in that run (-3.6% to
+23.0%) varied far more than the instruction counts, as the gate's
documentation warns they do on a loaded host.

## What is not covered

Only calls through `fs_call_explicit` are counted. Recursion that stays in
runtime code without ever calling a function object still reaches Wasmtime's
limit and traps, as before:

- chains of 10,000 or more Proxies with no traps (`p.x`, `x in p`,
  `Object.keys`, `Object.getPrototypeOf`) and prototype chains of that depth
  read with a Symbol key;
- `x instanceof f` and `Object.prototype.toString` on such chains, and `f`
  bound again and again as an `instanceof` operand.

Arrays nested 100,000 deep (`join`, `toString`, `flat`, `console.log`), and JSON of
that depth, are counted and throw. Cyclic structures (`a.push(a); String(a)`,
`o.self = o; JSON.stringify(o)`) hit the limit or the usual TypeError.

## Tests

`tests/js/stack-overflow-recursion.js`, `-reentry.js` and `-accounting.js`:
direct, mutual, constructor, method, arrow, tagged template and generator
recursion; recursion through getters, setters, conversions, Proxy traps, the
built-ins that call back and JSON; and that thousands of thrown, caught, and
unwound exceptions, generator and async resumption, promise jobs and repeated
overflows leave the capacity unchanged. `src/host.rs` has the host API tests
(`cargo test --lib call_depth`).
