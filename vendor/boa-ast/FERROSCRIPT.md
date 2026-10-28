# FerroScript's Boa AST patch

This is `boa_ast` 0.20.0 from crates.io, sourced from Boa commit
`20fe60fcc6b2c738a13d9f42a125b1ec58b06ae2`. The included MIT and Unlicense
license files are from that same commit, matching the vendored parser.

The local patch adds `using` and `await using` lexical-declaration AST variants,
including bound-name, visitor, display, and scope-analysis handling. Parser
recognition of `await using` and disposal lowering for unsupported contexts
remain intentionally incomplete; the compiler must reject unsupported AST
inputs instead of silently treating them as ordinary constants.
