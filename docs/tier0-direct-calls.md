# Tier 0: interpreted calls enter the dispatch loop directly

Measured on 2026-11-09, release builds, linked units, interpreter only
(`run --tiered`, `FERROSCRIPT_TIER_THRESHOLD=inf`), instructions:u, against
main c981e4d3.

## The path before

An interpreted function is a closure whose code is the shared lazy
trampoline. Calling one from interpreted code went through six functions
before the callee's first bytecode ran:

| Step | Share of the call's cycles |
| --- | ---: |
| `fs_call_scalar` (frontend) | 6.7% |
| `fs_call_scalar_explicit` (protocol: four globals, a try region) | 12.3% |
| `fs_scalar_fallback` (scalar arguments back into a `JSArgs`) | 11.5% |
| `fs_lazy_trampoline`, `fs_lazy_enter` (directory lookup, heat) | 7.9% |
| `fs_tier0_run` (window, try region, cleanup) | 11.4% |
| `fs_tier0_init` | 7.9% |

`t = f(i)` with a local `f` cost 1,165 instructions more than `t = i`.

## The change

The call handler (`direct_call` in `src/tier0/runtime.rs`) recognizes such a
closure by its code index, which the trampoline publishes in
`$fs_tier0_trampoline_code` the first time it runs, and does the work of
those functions itself when the callee's record has no constructor,
suspension, derived-class or deferred flag (flags below 128), the callee is
of the running realm, the call budget is not exhausted and the callee is
still cold:

- the receiver `call_function` and `fs_call_explicit` would pass
  (`fs_tier0_receiver`);
- the protocol's globals (budget, home object, current function,
  strictness), saved in locals of the caller's loop frame;
- the register window, `fs_tier0_init`, then `fs_tier0_loop` itself;
- `fs_tier0_run`'s cleanup, and on a strict self tail call (the callee's
  loop returns with the tail globals set) the same function again in the
  same window, without growing the Wasm stack. A function that has become
  hot leaves through `call_function`, which compiles it.

An exception out of the callee reaches the caller loop's handler, which
first undoes the above (`direct_abort`, guarded by `$in_call`). Every other
callee, and every call in a build without code tables, takes the old path.

A first version kept the callee in the same loop invocation, with the
caller's state saved in the register table. It was slower: seventeen table
writes and reads per call cost more than the Wasm frame they replaced, and
making the loop's parameters mutable added three moves to every dispatch
(+7% on a loop without calls).

## Results

| Operation | Before | After |
| --- | ---: | ---: |
| `t = f(i)` minus `t = i` | 1,165 | 955 |

| Workload | Instructions |
| --- | ---: |
| zoo-richards | −8.6% |
| app-classes | −3.4% |
| app-functional | −2.2% |
| app-vdom | −1.8% |
| tooling-acorn | −1.5% |
| app-objects | −1.1% |

Tiered runs at the default threshold do not change beyond run-to-run
variation (tooling-acorn, whole process, three runs each: 22.82–22.94 G
before, 22.36–22.53 G after): a function is interpreted for two calls only.

Regression: `tests/js/tier0-direct-calls.js`, whose output is the same from
native units, the interpreter alone and tiered runs.

## What a call still costs

Of the 955 instructions, entering `fs_tier0_loop` is about 145 (it saves
five registers, copies twelve parameters and preloads some twenty
loop-invariant values into stack slots) and holds half of the loop's cycles
on this benchmark; `fs_tier0_init` is about 110 and building the `JSArgs`
about 80.
