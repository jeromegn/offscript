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

String literals take runs of plain ASCII characters (up to the closing
quote, a backslash, a line end or a non-ASCII character) from the input's
buffer in one step (`ReadChar::take_ascii_run`, implemented by `UTF8Input`);
the literal's units and the cursor's position are the same as reading them
one at a time.
`UTF8Input` finds the end of such a run eight bytes at a time.

`\uXXXX` and `\xXX` escapes take their digits' value directly instead of
building a string for `from_str_radix`. That also rejects a `+` among the
digits (`"\u+041"`), which `from_str_radix` accepted and the grammar does
not allow.

`AssignmentExpression` returns a string, numeric (not BigInt), boolean or
null literal that a `,`, `}`, `]` or `)` follows directly, as
`PrimaryExpression` would make it, instead of descending through every
precedence level, each of which peeks past it. The token after the literal
is lexed with the division goal, as those levels lex it.

Regular expression literals and template middles and tails, which the
parser has the lexer produce directly (`lex_regex`, `lex_template`), update
the span of the last consumed token as buffered tokens do. A source span
taken right after one (`cursor.span_since`) ended at the token before it,
so a concise arrow body ending in a regular expression or a template with
substitutions (`a => /x/`, ``a => `${a}` ``) had its text cut short for
`Function.prototype.toString`.

String literals also take an escape sequence of ASCII characters in one
step when it is a `SingleEscapeCharacter`, an identity escape, `\0` not
before a digit, `\xHH` or `\uHHHH` (`ReadChar::take_simple_escape`); octal,
non-octal decimal and `\u{...}` escapes, line continuations and escapes
split by the input's buffer take the general path. The literal's units, its
escape flags and the cursor's position are the same. YouTube's inline
scripts have 26,824 `\uHHHH` escapes, which cost about 450 instructions
each one character at a time.

`Parser::parse_script_syntax` and `parser::analyze_script_scope` expose the two
existing stages without changing the ordinary `parse_script` API. Ferroscript
parses complete independent scripts on workers, merges interner symbols in
source order, then analyzes scopes against the final symbols on workers.
Binding vectors may depend on symbol hash iteration, so scope analysis must
follow remapping for deterministic ASTs. See `docs/parallel-frontend.md`.
