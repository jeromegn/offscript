# Synchronous `using` in `for...of`

Synchronous `for (using binding of iterable)` creates a fresh lexical binding
and resource stack for each item. Disposal precedes the next iteration or
iterator closing, including on `continue`, `break`, `return` and exceptions.
Disposer failures use the existing `SuppressedError` handling. Async iteration
and `await using` remain unsupported.

The matched pinned `language/statements/using` selection contains 80 files
and 154 variants. The preceding implementation passed 132; this one passed
134, with 16 compiler-unsupported and four harness-blocked variants. Both
changed variants moved from unsupported to pass, and no status regressed.
Focused validation passed 11 `using` runtime tests, four synchronous and nine
asynchronous disposable-stack tests, and one parser early-error test. The
runtime tests include per-iteration closure capture, disposal order, nested
and labeled exits, iterator closing and error suppression.

The fixed 559-variant sample remained at 454 passes, with every status matching
the preceding baseline. It is a regression sample, not a full-suite
conformance percentage.

Compiler-owned resource scopes now keep their internal Wasm GC
`DisposableStackRecord` directly, avoiding one unobservable object wrapper
per scope or iteration. Each non-nullish resource still allocates a linked
resource record, and iteration creates a fresh lexical environment. The
direct record is never exposed as a JavaScript value; the helper accepts the
module's canonical internal record type as well as public DisposableStack
objects, while the asynchronous record has a distinct Wasm GC layout. Runtime
RSS, allocation traffic, throughput and generated Wasm size were not measured.
