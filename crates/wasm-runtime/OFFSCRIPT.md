Originally vendored from https://github.com/drogus/jawsm at
`6b3dd22479e7bb3cec102b42d2c2c44b0a9b8666` (Apache-2.0, included as
`LICENSE.md`), as `vendor/jawsm`. It is now the first-party crate
`offscript-wasm-runtime`; dependents keep the historical import name `jawsm`.
Offscript's runtime/compiler changes are described in the repository's `docs/`
files.

The runtime module in `src/wasm.rs` is written in the `wasm!` language of
`offscript-wasm-dsl` (`crates/wasm-dsl`) and built through
`offscript-wasm-ir`'s `dsl` decoder. The unused `src/js/prepend.js` copy was
removed; `prepend.js` at the crate root is the one the compiler embeds.

Name representation maintenance in this lane:

- Adapt IR declaration and operand construction to shared `tarnik_ast::Name`;
  keep temporary-root bookkeeping as shared names. Parsing, JavaScript text,
  and source/layout numbering rules are unchanged (docs/interned-names.md).

The trusted Browser installer lowers declared handles directly to integer
operands and can evaluate arithmetic on declared tuple fields in f64.
See [typed Browser bindings](../../docs/typed-bindings.md).
