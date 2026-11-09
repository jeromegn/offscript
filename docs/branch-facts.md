# Branch facts: folding repeated type checks in Cranelift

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

## What remains in the runtime's code

With the pass on, function entry and exit are 23–27% of the runtime's cycles
(the stack-limit check alone 8–9%), register moves and spills 16–18%, array
bounds checks about 5%.
