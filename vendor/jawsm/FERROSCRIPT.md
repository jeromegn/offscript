Vendored from https://github.com/drogus/jawsm at
`6b3dd22479e7bb3cec102b42d2c2c44b0a9b8666`. The upstream license is
included as `LICENSE.md`. Ferroscript's runtime/compiler changes are described
in the repository's `docs/` files.

Name representation maintenance in this lane:

- Adapt IR declaration and operand construction to shared `tarnik_ast::Name`;
  keep temporary-root bookkeeping as shared names. Parsing, JavaScript text,
  and source/layout numbering rules are unchanged (docs/interned-names.md).
