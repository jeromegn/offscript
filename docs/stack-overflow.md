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
call `set_max_call_depth` with about 250, or raise `max_wasm_stack` to match. The
2 MiB must also fit in the native stack of the thread running the guest. The
CLI (main thread), the HTTP guests and the Test262 executors have 8-16 MiB; a
Rust test thread has 2 MiB, which suffices because the guard stops recursion
at about 1.2 MiB of it.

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
