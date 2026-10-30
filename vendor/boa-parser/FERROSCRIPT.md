# FerroScript's Boa parser patch

This is `boa_parser` 0.20.0 from crates.io, sourced from Boa commit
`20fe60fcc6b2c738a13d9f42a125b1ec58b06ae2`. The included MIT and Unlicense
license files are from that same commit.

The local patch parses `debugger` as a statement instead of a primary
expression, including automatic semicolon insertion. This also rejects it in
expression positions. The parser represents the no-op statement as an empty
statement, which preserves directive-prologue boundaries and control flow.

`UTF8Input` reads its input 8 KiB at a time instead of through
`Read::bytes`, which made a `read` call for every byte; the characters it
returns are unchanged.
