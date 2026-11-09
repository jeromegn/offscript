# Tier 0 interpreter: inline fast paths and fewer loop bytecodes

Measured on 2026-11-09, test262-profile builds, linked units, pure tier 0
(`FERROSCRIPT_TIER_THRESHOLD=inf`, `run --tiered`), instructions:u.

## Where the interpreter's time went

Against QuickJS-NG on the same scripts, pure tier 0 ran 2.2–3.0× the
instructions (1.45–2.2× the cycles) on app-objects, app-classes, app-json and
tooling-acorn.

**The loop.** `fs_tier0_loop` was 27–35% of the instructions. Its one
`br_table` dispatch costs about 20 instructions, about 9 of them moving
spilled loop state between stack slots. A register handler (`Load`/`Store`
through the `$fs_tier0_registers` table) costs about 20 more.

**The calls.** Arithmetic, comparisons and branches all called generic
helpers: `add`, `less_than`, `increment_number`, `ToBoolean`, `ToNumeric`.

**The bytecode.** `for (var i = 0; i < N; i++) { t = i; }` compiled to 14
dispatches per iteration:

```text
Load i; Store tmp; Number N; Less tmp; JumpFalse
Load i; Store t
Load i; Numeric; Store tmp2; Increment; Store i; Load tmp2
Jump
```

Every back-edge also called `fs_tier0_backedge`. The empty loop cost 846
instructions per iteration, against QuickJS's 241.

## Changes

**Inline fast paths (`tier0/runtime.rs`).** Each handler takes its common case
inline and calls the same helper otherwise:
- `+ - *`, comparisons and strict (in)equality on two Numbers;
- `++`, `--` and `ToNumeric` on a Number;
- `JumpFalse`/`JumpTrue` on the boolean immediates 0 and 1.

**Fewer bytecodes (`tier0.rs`).**
- A binary operator whose left operand is a register local, and whose right
  operand is a literal or another register read, reads the local in place,
  without a copy through a temporary. Nothing evaluated in between can
  change the local, so the order of evaluation is unchanged.
- An update expression whose value is unused keeps no old value and no
  separate ToNumeric; `increment_number` performs its own. This covers
  expression statements, `for` updates and non-final sequence items.

**Back-edges.** A back-edge counts heat inline, with the same test as
`fs_tier0_backedge`.

**Calls (`vendor/cranelift-codegen/FERROSCRIPT.md`).** The interpreter calls
`fs_call_scalar`, which has eight parameters, so four arguments go on the
stack. Each call stalled on a store that cannot be forwarded to the wider
load after it; Cranelift now stores the arguments as wide as it reloads them.

## Results

Instructions per iteration, before → after:

| Operation | Before | After | QuickJS |
| --- | ---: | ---: | ---: |
| empty loop | 846 | 592 | 241 |
| `t = o.x` | 954 | 700 | 317 |
| `f()` | 2,046 | 1,799 | 528 |
| `t = d + 0.5` | 1,130 | 826 | 289 |

Interpreted-call cycles fell from 2.99 G to 2.47 G (median) with the Cranelift
change; its instruction count is unchanged.

Workloads, pure tier 0, instructions (all outputs identical):

| Workload | Change |
| --- | ---: |
| app-number | −11.0% |
| tooling-acorn | −4.3% |
| zoo-richards | −3.7% |
| app-objects | −2.9% |
| app-classes | −2.6% |
| zoo-deltablue | −2.6% |
| app-json | −1.2% |

The cold tiered YouTube page is flat: 1.143 G → 1.149 G instructions, 0.148 →
0.144 s. It spends about 85% of its time in host-side preparation.

## What remains

- **Boxing.** `new_number` is about a quarter of the empty loop's remaining
  cost. Every result beyond 0–255 allocates; docs/small-integers.md would
  remove it.
- **Interpreted calls**, about 1,200 instructions each against QuickJS's
  287. The shared lazy trampoline and `fs_tier0_run` learn the callee from
  `current_function`, so interpreted functions observe the protocol: never
  marked plain, every call takes `fs_call_scalar_explicit`, and
  `fs_scalar_fallback` builds an argument array. A direct path would pass
  the callee explicitly and give tier 0 a scalar entry.
- **Globals and outer variables** read from a function walk the scope chain
  by name (`get_variable_slow`), about 14% of app-objects. A global-read
  opcode through the global cache would avoid that, but it must not apply
  where a direct `eval` in an enclosing function can shadow the global, and
  functions nested in eval code carry no marker in the emitter today.
- **Dispatch.** Moving the loop's `try` out of the hot path would gain at
  most 1–5% (measured by removing it), so the spilling comes from the
  function's size. A tail-call-threaded design, one small function per
  handler, is the structural option.
