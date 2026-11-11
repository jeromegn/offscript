# Ferroscript changes to cranelift-codegen

Source: crates.io `cranelift-codegen` 0.137.0 (Cargo.lock checksum
``), selected through `[patch.crates-io]` in the root `Cargo.toml`.
The whole change is `ferroscript.patch`.

- `src/isa/x64/abi.rs`, `gen_store_stack`: integers narrower than 64 bits
  are stored as 64 bits, as `gen_load_stack` reloads them. Before, a
  caller stored an i32 stack argument (Wasm `i32`, or a 32-bit GC
  reference) with `movl` and the callee reloaded it with a 64-bit `mov`.
  A load wider than the store before it cannot be forwarded from the store
  buffer, so it waits for the store to commit: about 15 cycles per call on
  Zen 4 (microbenchmark: 21 against 6.3 cycles per call).
  - The slots are always at least 8 bytes, so the wider store stays inside
    the argument's own slot.
  - The upper bits it writes are the register's, which the callee already
    ignores: today's reload already reads 4 undefined bytes.

Effect: instruction counts are unchanged, and only cycles move.
- Calls from the tier 0 interpreter, a function far too large for Wasmtime
  to inline into, pass their fifth and later arguments on the stack
  (`fs_call_scalar` has eight). On an interpreted-call microbenchmark the
  median cycles fall 2.99 G -> 2.47 G (min 2.65 G -> 2.29 G).
- AoT units showed no measurable change (2026-11-09, six workloads): their
  hot runtime calls are inlined or pass every argument in registers.

- `src/branch_facts.rs` (new), `src/context.rs`, `src/lib.rs`: a
  branch-fact pass run before and after the egraph pass at every
  optimization level but `none`. It folds branches and conditional traps
  whose outcome an earlier branch decided and threads edges past blocks that
  only re-test a known condition. Design and measurements:
  docs/codegen-passes.md. This file is not in `ferroscript.patch` yet.

- `src/inline.rs`, `inline_one`: a call instruction copied from an inlined
  callee keeps the callee's source location (rebased to the caller's base
  source location) instead of none. Wasmtime's address map then gives the
  return address of a call in inlined code the callee's Wasm offset, and
  `FrameInfo::inlined_function` (vendored Wasmtime) names the inlined
  function, so error stacks show it (docs/error-stack.md). Generated code is
  unchanged. Only calls are tagged: tagging every inlined instruction grew
  compiled modules by 4.5% against 0.4-0.8% for calls only.

- `src/isa/x64/lower/isle.rs`, `sink_load`: a load folded into another
  instruction (`cmp`, `add`, ...) gets its address from the ISLE `to_amode`
  rules, as an ordinary load does, instead of the one-level
  `lower_to_amode`. `load (iadd (iadd base (uextend ref)) 12)` folded into a
  `cmp` (every Wasm GC array bounds check's length operand) was `mov; add;
  cmp 0xc(reg)` and is `cmp 0xc(base,ref,1)`. Instruction selection only.
  `FERROSCRIPT_SINK_LOAD_AMODE=0` restores the old path. In
  `ferroscript.patch`.
- `src/branch_facts.rs`, `branch_past`: a `jump` into a threadable block
  whose only instruction is `brif p, a, b` on a value the edge passes
  becomes that `brif` with the edge's arguments substituted, so a boolean
  computed for the jump feeds the branch instead of being materialized and
  tested again. `FERROSCRIPT_BRANCH_PAST=0` turns it off. Design and
  measurements of both: docs/runtime-code-classes.md.
- `src/isa/x64/inst.isle`, `value32_zeros_upper32`: an i32 `load`, `uload8`
  or `uload16` (little-endian or native) counts as having zero upper bits,
  so `uextend.i64` of it, the zero extension of a GC reference read from a
  field before it indexes the heap, needs no `mov r32, r32`. Those loads lower
  to `movl`/`movzbq`/`movzwq`, which write the whole register; integer
  spills and moves are 64-bit. `FERROSCRIPT_LOAD_ZEROS_UPPER=0` turns it
  off. In `ferroscript.patch`.
