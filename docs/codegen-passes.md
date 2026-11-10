# Compiler passes for the code Wasm GC produces

Two changes to the vendored Cranelift crates, both found by classifying the
machine instructions that profiles sample rather than by tuning one helper.

# 1. Branch facts: folding repeated type checks

Measured on 2026-11-09, release builds of main 083a1ee8 with and without the
pass (`FERROSCRIPT_BRANCH_FACTS=0`), linked units, CPU 14, seven alternating
runs, N iterations minus zero.

## What was slow

A Wasm GC `ref.test` compiles to a null check, an `i31` check and a header
comparison, merged into an `i32` that the following `if` tests again: about
14 machine instructions, three of them dependent loads. A helper that
dispatches on a value's type chains several, and each one repeated the null
and `i31` checks and reloaded the heap base. A `ref.cast` after a successful
`ref.test` repeated all three checks. Sampled cycles in the shared runtime,
by kind of instruction (app-vdom, app-objects, tooling-acorn):

| Kind | Share of runtime cycles |
| --- | ---: |
| type checks (null, `i31`, header, heap base) | 16–18% |
| booleans materialized and tested again | 8–10% |

Neither GVN nor the x64 backend removes these: the conditions are equal, but
each feeds its own conditional branch.

## The pass

`vendor/cranelift-codegen/src/branch_facts.rs` walks a function's blocks in
reverse post-order with the set of conditions whose outcome is known on every
path into the block. It folds a `brif` whose condition is known, removes a
`trapz`/`trapnz` that cannot fire, and retargets an edge into a block that
only branches on a condition known along that edge (a constant block
argument, or a known condition) straight to that branch's target.

`Context::optimize` runs it before the egraph pass, so that the blocks left
dominate one another and GVN merges their loads, and once more after it, when
equal conditions have become one value.

The truthiness helper `cast_ref_to_i32_bool` now tests null and `i31` once,
loads the header once and spends three instructions per further type;
`strict_equal` went from 523 to 245 instructions of code.

## Results

Instructions and cycles per fixed work, pass off → on:

| Workload | Instructions | Cycles (median of 7) |
| --- | ---: | ---: |
| app-objects | −11.3% | −5.5% |
| app-vdom | −12.0% | −8.8% |
| app-functional | −12.4% | −7.0% |
| app-classes | −12.6% | −4.8% |
| app-json | −11.2% | −9.1% |
| zoo-richards | −12.8% | −5.8% |
| tooling-acorn | −10.6% | −0.1% (minimum −3.6%) |
| app-text | −5.6% | not measured |

`run --tiered` at the default threshold: −6% to −10% instructions on five
workloads; interpreter only (`FERROSCRIPT_TIER_THRESHOLD=inf`): −4% to −6%.

Costs: compiling the tooling-acorn unit takes 8.0% more instructions
(7.79 G → 8.41 G) and app-vdom's 7.0% more; unit native code is 2% smaller
and the runtime's 3.4% smaller (12.46 MB → 12.04 MB).

Checks: `--test js_regressions` 664 passed, `--lib` 477 passed, and the
runtime compiles cleanly under Cranelift's IR verifier
(`FERROSCRIPT_VERIFY_CLIF=1`). Workload digests are identical.

## Measurement switches

`FERROSCRIPT_BRANCH_FACTS=0` turns the pass off, `3` runs it only before the
egraph pass (−9.6% instructions on app-objects for +2.4% compile), `4` only
after, and `2` repeats the egraph pass afterwards (about 0.5% more). The
caches do not key on this variable: give each setting its own
`FERROSCRIPT_CACHE_DIR`. `FERROSCRIPT_EMIT_CLIF=DIR` writes each function's
IR, and `FERROSCRIPT_INLINE_SMALL`/`_SUM`/`_CEILING` set Wasmtime's inlining
thresholds.

## Tried and rejected the same day

- Binaryen (`wasm-opt` 129) on the runtime module, `-O3`, `-O2` and two
  inlining-focused settings: 0% to +4% instructions.
- Larger inlining thresholds on top of this pass (small callee 100–200, sum
  4,000–8,000, ceiling 400–800): −2% to −3.5% instructions for 11–20% more
  runtime code.

# 2. Loop-carried references are spilled on the edges that change them

A GC reference that is live across a call lives in a stack-map slot, and
every use of it is a reload of that slot. A block parameter with such a
value was stored to its slot at the head of its block on every entry, even
when the edge passed a reload of that same slot: the store wrote the slot's
contents back. The interpreter's dispatch loop (`fs_tier0_loop`) carries
`acc`, `this`, the scope and two more references this way, so every bytecode
paid five stores and the register or stack moves feeding them: 9 of the 20
instructions of a dispatch.

`sink_param_spills` in `vendor/cranelift-frontend/src/frontend/safepoints.rs`
runs after the spill and reload rewrite. For a parameter with at least one
entry edge that passes a reload of its own slot, taken just before the
branch, it stores on the other edges instead (splitting an edge that leaves a
conditional branch) and removes the parameter, which has no use left.
`FERROSCRIPT_SINK_PARAM_SPILLS=0` turns it off for measurement.

Interpreter only (`run --tiered`, `FERROSCRIPT_TIER_THRESHOLD=inf`), on top of
the branch-fact pass, off → on:

| Workload | Instructions | Cycles (one run) |
| --- | ---: | ---: |
| app-objects | −8.0% | −7.2% |
| app-vdom | −8.3% | −7.9% |
| app-classes | −10.0% | −6.1% |
| tooling-acorn | −11.5% | −7.7% |
| zoo-richards | −13.9% | +4.2% (noisy) |

Per operation in the interpreter, instructions per iteration: empty loop
452 → 335, `t = o.x` 596 → 511, `f(i)` 1,699 → 1,529. A dispatch is now 11
instructions. Tiered runs at the default threshold gain 1–2%; native units do
not change.

# Both together against main 083a1ee8

Instructions per fixed work:

| Workload | Native units | Tiered (default threshold) | Interpreter only |
| --- | ---: | ---: | ---: |
| app-objects | −11.3% | −9.8% | −12.6% |
| app-vdom | −12.1% | −9.2% | −11.8% |
| app-classes | −12.6% | −9.0% | −14.9% |
| tooling-acorn | −10.6% | −8.2% | −16.4% |
| zoo-richards | −12.9% | −10.9% | −18.4% |

## What remains

In `fs_tier0_loop` (36% of interpreter-only tooling-acorn), 26% of the
cycles are still stack traffic: `pc` and the memory base live in stack
slots, because the one function holds every handler and nearly every handler
calls.

## What remains in the runtime's code

With the pass on, sampled cycles put function entry and exit at 23–27% of
the runtime's (the stack-limit check alone at 8–9%), register moves and
spills at 16–18%, array bounds checks at about 5%.

Those entry and exit samples are mostly the call's own cost landing on the
callee's first instructions, not the check. Measured on main 16c9bef1,
native units, with every stack-limit check removed (unsafe; measurement
only), seven alternating runs:

| Workload | Instructions | Cycles |
| --- | ---: | ---: |
| app-vdom | −4.8% | −3.7% |
| app-classes | −5.2% | −3.3% |
| zoo-richards | −4.5% | −3.0% |
| app-objects | −5.2% | −2.2% |
| tooling-acorn | −4.9% | −1.2% |
| app-functional | −5.4% | −0.7% |

That is the ceiling for any elision. Checking frames of up to 512 bytes
without adding the frame size (one instruction fewer in most prologues) gave
−1.0% instructions and no measurable cycles, and was not kept.
