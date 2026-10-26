Vendored from https://github.com/drogus/tarnik at
`303de23d370a06f7a3656af714765df42d1b2893`, `ast/` subtree.
The upstream Apache 2.0 license is included as `LICENSE.md`.

Local changes:

- Make the manifest standalone, retaining the upstream dependency versions.
- Correct the cursor's stack effects for all six integer shift instructions:
  each consumes two operands and produces one result. The former unary effects
  split declaration initializers incorrectly during JAWSM's hoisting pass.
  JavaScript regression coverage lives in `tests/bitwise.rs`.
- Add fixed typed function tables, active element initialization, and
  `call_indirect`, including its argument/index stack effects. Ferroscript's
  function-table pass uses these after the original lowering passes.
