# Synchronous `using` declarations

Synchronous `using` declarations are parsed and lowered in ordinary block and
function statement lists. Each binding evaluates and registers its resource
before initialization; the captured disposal methods run in reverse order at
scope exit, including return, break, continue and throw. Multiple errors are
combined with `SuppressedError`. Nullish resources are skipped, and other
primitives are rejected before any disposal-method lookup.

The parser enforces Script-top-level and direct switch-clause early errors and
retains contextual `using` as an identifier where appropriate. Valid forms
that do not yet have disposal lowering, including `await using` and resource
declarations in classic loop heads, remain rejected rather than running without
cleanup. Synchronous `for...of using` was implemented subsequently; see
[its validation report](test262-using-forof.md). The Test262 module harness and
some nested/async-generator contexts also remain unsupported.

The matched pinned `language/statements/using` selection covered 80 files and
154 variants. Baseline had 58 passes, 88 syntax rejections, four compiler
unsupported and four harness-blocked variants. The candidate had 132 passes,
18 compiler unsupported and four harness-blocked variants, with no
baseline-pass regressions. All 53 selected parse-negative variants still
passed; four runtime-negative variants improved from syntax rejection to pass.
An additional eight ordinary for-of/lexical paths (14 variants) passed on both
revisions. The current candidate passed six focused using runtime tests,
the parser early-error test, four synchronous and nine asynchronous stack
regressions; the latter stack tests preceded the final contextual-keyword
parser-only fix.

The fixed 559-variant sample improved from 448 to 454 passes, with six
syntax-rejected-to-pass changes and no status regressions. Two changed variants
are in a file named `await-using-allows-undefined-initializer.js`; its actual
source uses synchronous `using` inside an async function, so they do not
establish `await using` support.

Only scopes containing `using` create an internal resource stack. The original
implementation created an object and stack record; the subsequent for-of work
uses the record directly. Each non-nullish resource adds a linked record.
Disposer calls use an empty argument frame: the default JavaScript compilation
path shares one immutable frame per module, while compilation modes that disable the
empty-arguments optimization allocate a frame for each call. Records reuse
the synchronous DisposableStack disposal machinery.
Runtime RSS, allocation traffic and throughput were not measured. For 18
comparable individually compiled fixed-sample cases, generated Wasm grew by
951 bytes; those small programs do not establish application-size changes.
Boa AST 0.20 is vendored for the new declaration and loop-head variants; its
provenance and local changes are described in `vendor/boa-ast/FERROSCRIPT.md`.
