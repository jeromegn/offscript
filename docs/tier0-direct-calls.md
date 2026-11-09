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

## Loop entry and stack traffic: measured, nothing landed (2026-11-09)

Every value the loop carries (pc, the memory base, the register base, vmctx,
the accumulator) lives in a stack slot, in the dispatch sequence and in every
handler. Three explanations were tested on main 80e67c0e, interpreter only,
instructions unless stated:

| Experiment | c0 (loop, no call) | call | zoo-richards | tooling-acorn | app-vdom |
| --- | ---: | ---: | ---: | ---: | ---: |
| loop without its `try` (calls no longer clobber every register) | −2.1% | −4.3% | −2.9% | −1.9% | −1.4% |
| no loop-invariant hoisting in functions over 1,000 blocks | +1.0% | −2.9% | −1.8% | −0.7% | −0.3% |
| dispatch without the jump-table clamp (opcode byte, 256-entry table) | −7.5% | −3.9% | −3.6% | −2.7% | −1.9% |

- The `try` is not what keeps the state out of registers: without it pc and
  the memory base are still in stack slots.
- Hoisting costs about 30 instructions per loop entry and gains nothing
  inside (a stack load replaces a load from vmctx), but removing it is worth
  about 1%.
- The clamp-free dispatch is 9 instructions instead of 12, but on this Zen 4
  the indirect jump then mispredicts in tight loops: branch misses on c0 go
  from 0.11 M to 35.6 M and its cycles from 2.09 G to 3.15 G (+46%, median
  of 7), and workload cycles do not improve (−0.6% to +1.3%). A build with
  the padded table and the clamp kept predicts as before, so the cause is the
  missing compare and conditional move, not the table. Not landed.

Branch misses are otherwise 0.6% of branches on tooling-acorn, so the
interpreter's time follows its instruction count. What keeps the state on
the stack is the allocator's treatment of one function of 8,000–14,000
instructions in which nearly every handler calls: bundles that live across
the whole loop are split around every denser local range. The options left
are structural: a small call-free loop for runs of simple opcodes that
returns to this one for the rest, or a register pinned to pc
(`enable_pinned_reg`, one register taken from every function).

## Run lengths of simple opcodes (2026-11-09)

An instrumented loop counted every dispatch and the lengths of runs of
opcodes a call-free loop could execute (constants, register load and store,
`this`, jumps, number comparisons), interpreter only, on main 80e67c0e.

| Workload | Dispatches | Simple opcodes | Mean run | In runs of 3 or more | `Store` | `Load` |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| tooling-acorn | 314 M | 65.7% | 2.41 | 42.4% | 24.1% | 13.7% |
| app-vdom | 276 M | 65.5% | 2.55 | 43.6% | 23.9% | 20.2% |
| zoo-richards | 339 M | 56.8% | 1.88 | 26.6% | 22.2% | 5.8% |
| app-objects | 172 M | 53.5% | 1.79 | 21.8% | 24.9% | 11.4% |
| app-classes | 255 M | 53.0% | 1.90 | 22.7% | 27.5% | 10.6% |
| app-functional | 290 M | 46.0% | 1.59 | 15.4% | 25.4% | 9.7% |

Counting number arithmetic as simple too (it would be with small integers)
adds 1–7 points and 0.1 to the mean run.

A separate call-free loop is not worth building. Modeled at 18 instructions
saved per opcode in it and 30 per entry, it saves between −0.4 and +4.1
instructions per dispatch, against about 113 instructions per dispatch in
total on tooling-acorn: at most 4%, and about 1% on four of the six.

What the counts do show is that `Store` is 22–28% of all dispatches: the
accumulator's results are moved to a register by a bytecode of their own.
The probe is scratch only (not in the tree).

## Reads perform a following `Store` (2026-11-09)

What precedes a `Store`, as a share of that opcode's own executions:

| Workload | `Get` | `Load` | `This` | `Read` | `GetKey` |
| --- | ---: | ---: | ---: | ---: | ---: |
| tooling-acorn | 61% | 37% | 46% | 61% | 68% |
| zoo-richards | 76% | 44% | 25% | 3% | 78% |
| app-vdom | 51% | 30% | 60% | 70% | 90% |
| app-classes | 54% | 40% | 47% | 60% | 55% |
| app-objects | 47% | 34% | 37% | 72% | 45% |
| app-functional | 33% | 36% | none | 62% | 88% |

The handlers of `Undefined`, `Load`, `This`, `Read`, `Get` and `GetKey` now
look at the next opcode and, when it is `Store`, write the register and step
over it. The bytecode is unchanged, so every jump target stays valid; a jump
that lands on the `Store` still executes it. This removes 16–20% of
dispatches, but the store itself remains and every such read pays the
three-instruction look.

Against main 80e67c0e, interpreter only (cycles: median of 7 alternating
runs, CPU 14):

| Workload | Instructions | Cycles |
| --- | ---: | ---: |
| tooling-acorn | −0.7% | −4.4% |
| app-objects | −0.3% | −1.9% |
| app-classes | −0.4% | −0.7% |
| zoo-richards | −0.3% | +0.1% |
| app-vdom | −0.4% | +0.2% |
| app-functional | −0.2% | 0.0% |

A fused bytecode emitted by the compiler would also save the look, about
another 1% of instructions by the same counts, but the emitter records jump
targets as raw code offsets, so it cannot tell whether one lands between the
two.
