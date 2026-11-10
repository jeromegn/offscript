# No hoisting out of huge loops

Cranelift's mid-end hoists a loop-invariant pure value to the block ahead of
its loop. The value is then live across the whole loop. The vendored
elaborator (`vendor/cranelift-codegen/src/egraph/elaborate.rs`) no longer
hoists anything out of a loop of more than 1,024 blocks
(`FERROSCRIPT_LICM_MAX_LOOP_BLOCKS`; 0 removes the limit). Values still
leave the smaller loops nested inside such a loop.

## The case that showed it

TypeScript's `parseStatement` (47 KB of source) becomes one function of
22,000 blocks and 160,000 instructions whose whole body is a loop. As a
tier-up unit it took **18.0 s** to compile, 74% of the whole tiered run, in
regalloc2's allocation loop; the same function in the native program unit
took **0.53 s**.

The difference is how the two units name their data. A program unit has its
data addresses as constants, which Cranelift rematerializes at each use. A
tier-up unit is relocatable: an address is an immutable imported global, so
it is a load, and the address of a property-site cell is that load plus the
memory base. Both are pure and loop-invariant, so all of them were computed
ahead of the loop: 2,037 additions and 878 loads, each live across more than
a quarter of the function's blocks, against none in the program unit. With
the limit the tier-up unit compiles in **0.40 s**.

`FERROSCRIPT_SLOW_COMPILE_MS=N` (with `FERROSCRIPT_SLOW_COMPILE_DIR`) reports
each function whose compile takes at least N ms and writes its optimized
CLIF; it is how the function was found.

## Measured (release, main 61264356, same binary with the limit off and on)

- octane-typescript, tiered, deterministic, whole-process instructions:
  118.5 G → 54.1 G.
- Native, 14 workloads: 0.00% on twelve, zoo-raytrace +0.15%,
  babel-parser −0.07%.
- Interpreter only: zoo-richards −0.90%, tooling-acorn −0.46%,
  app-classes −0.40%, app-objects +0.08% (the interpreter's loop is itself
  a huge loop).
- Tiered: tooling-terser −1.91%, acorn, app-vdom and richards within 0.03%.
- The runtime's native code size is unchanged.
