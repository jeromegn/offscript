# Ferroscript compiler interner

Engine-owned `Sym`, `Interner` and string-formatting traits, shared by JAWSM,
the Oxc lowering adapter, and the remaining compatibility AST/parser.

The storage implementation derives from `boa_interner` 0.20.0 with its
MIT/Unlicense files retained here. It owns pinned UTF-8/UTF-16 buffers and
releases both lookup maps and all buffers with the compiler interner. No
process-global mutable cache or GC integration is required.

Symbols are nonzero 32-bit insertion indices. Common symbols retain their
previous numeric identities. One declarative list generates constants and
both static string encodings. UTF-16 common-name lookup narrows at most
sixteen ASCII units on the stack before using the UTF-8 perfect hash.
Non-ASCII strings and lone surrogates retain the general interning path.
New static names borrow both supplied immutable encodings without copying.

The parser still requires both encodings. This migration retains that storage
contract and its stable-buffer implementation; it does not claim that fewer
symbol bytes alone prove lower process RSS.

Standalone tests use `scripts/agent-cargo.sh test --manifest-path
crates/interner/Cargo.toml --lib` after generating its local lockfile with
`scripts/agent-cargo.sh generate-lockfile --offline --manifest-path
crates/interner/Cargo.toml`. The local test feature/profile support the shared
agent wrapper; the root package controls production builds.
