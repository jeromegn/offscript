Vendored from https://github.com/drogus/tarnik at
`303de23d370a06f7a3656af714765df42d1b2893`, `generator/` subtree.
The upstream generator LICENSE file is copied unchanged.

Local changes:

- Make the manifest standalone with the same dependency versions.
- Recognize the AST CallIndirect instruction in return-type inference and
  token generation. Ferroscript inserts typed tables after macro generation;
  this does not add table syntax to the macro DSL.
