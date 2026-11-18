Vendored from https://github.com/drogus/tarnik at
`303de23d370a06f7a3656af714765df42d1b2893`, `generator/` subtree.
The upstream generator LICENSE file is copied unchanged.

Local changes:

- Make the manifest standalone with the same dependency versions.
- Recognize the AST CallIndirect instruction in return-type inference and
  token generation. Ferroscript inserts typed tables after macro generation;
  this does not add table syntax to the macro DSL.
- Make `&&` and `||` short-circuit, with 0/1 results, instead of lowering
  them to `i32.and`/`i32.or` of both operands. `if`/`while` conditions that
  chain `&&` branch once per operand. See `docs/tarnik-logical-operators.md`.
- Lower `!=` between references to `ref.eq` followed by `i32.eqz`. It was
  lowered to `ref.eq` alone, so every such comparison in the runtime tested
  equality (`tests/reference_comparisons.rs`).

- Quote shared `tarnik_ast::Name` operands and declaration names as string
  literals, using the AST's host-only `tokens` feature; construct concrete
  names directly without intermediate owned Strings.
- Quote multi-value import result lists and enforce single-value operands
  for arithmetic and casts. See [typed Browser bindings](../../docs/typed-bindings.md).
