# Dynamic tier-zero execution

Work starts from main/integration `520005ee` on `agent/tier0-eval`. Tiering
remains opt-in. This first checkpoint introduces guarded, data-only **indirect
eval expressions**. It does not yet remove the botguard wait, interpret eval
declarations or closures, change direct eval, or interpret Function constructors.
Those forms retain the synchronous general compiler. The next checkpoint must
extend preparation and function metadata, rather than treating these fallbacks
as completion of the lane.

## Evidence and implementation boundary

The read-only Bowser report identifies three Eval requests: two literal `1`
probes and one generated-body native compilation, 329,650 Wasm bytes / 214.25 ms.
The source fetch succeeded: 63,662 bytes, SHA-256
`985e1c9492c52ee708bcbf5c6de4ae916e7b2c462e4147ea72e56467ec29820e`.
Its URL is
`https://www.google.com/js/th/mF4clJLFLucIvL9cbeSukW57LEYuQUfqcuVkZ-wpgg4.js`.
The source and derived body remain under `target/tier0-eval/`, not in git.

Before designing loading, this lane inspected `agent/tier0-no-native` at
`712164ac`. That branch encodes class/creation setup as interpreted programs,
but explicitly does not yet provide a data-only unit API. This checkpoint
uses the existing dynamic arena, canonical-name validation/registration and
precompiled bytecode interpreter. It introduces no Wasm module, native code,
element segment or lazy-function namespace for supported expressions. A future
general data-only loader should subsume this narrow placement helper.

The oxc parser and semantic pass validate a single expression statement (with
optional empty statements). The existing function emitter emits its operations;
guarding rejects Scope creation, lexical layouts, closures, native islands,
patterns and private contexts. Completion uses an ordinary interpreter return,
never the lazy-function tail-transfer ABI. Unsupported syntax and diagnostics
fall back to the existing compiler and its early errors. In particular, eval
code is not silently wrapped in a function: declarations and caller contexts
need their own semantics before selection can include them.

The common no-argument entry consumes a pending record address **before**
execution, so nested eval cannot overwrite its parent's record. It supplies
global Scope and global this, clears strictness for indirect eval, and restores
the caller's strictness on normal return and JavaScript throw. The interpreter
already unwinds/clears its register window. Literal eval retains its existing
fast path. `allow_dynamic` still runs before cache lookup or reading source;
the existing eval/Trusted Types entry remains the only guest entry.

## Cost and ownership

Each previously unseen eligible expression parses/emits once and resolves its
names against the runtime and realm's existing canonical names. It borrows the
runtime's name table rather than cloning a compiler view of all runtime functions,
types and globals. Placement patches addresses once, transfers the bytecode
buffer into the final payload, appends names/strings and copies the payload into
the existing dynamic arena. Buffer growth can reallocate/copy existing bytes;
there is no separately retained flattened bytecode copy. Source AST, semantic
tables, emitter vectors and the temporary data-only module die after preparation.
There is no Wasmtime compilation or instantiation on this path. Cache hits still
stage/decode/hash source and cross the existing host callback once, then execute
the bytecode again. They never cache an object or an expression result.

The separate interpreted-form cache retains at most 128 digests/record offsets
and 1 MiB of code, strings, names, header and site-cell data per Store. Source
inputs over 4,096 UTF-8 bytes use the general path. The cache allocates only
after the first successful preparation. It never evicts/recycles executing
bytecode: reentrant expressions can keep an older record live. On reaching a
bound, new sources use the existing native cache; earlier interpreted hits
remain valid. Canonical-name table/index growth, dynamic-arena page rounding,
interpreter register high-water capacity and runtime code are additional costs,
not included in the 1 MiB payload limit. All die with the Store. Literal strings
are raw immutable UTF-16 data and need no canonical property key.

An allocation-free first-non-whitespace check also avoids materializing the
complete UTF-16 source just to reject the regexp-literal fast path. Only a source
beginning with `/` needs that existing temporary vector. This preserves regexp
matching, comments, whitespace and lone-surrogate behavior.

## Validation and next work

The checkpoint receipt will record final gates and measurements here. Scratch,
logs, fetched source, frozen baseline and compiler caches stay in
`target/tier0-eval/`. The regression fixture is
`tests/js/tier0-eval-expressions.js` with exact stdout. It checks expression
effects, fresh aggregate values, receivers, global lexicals, nested calls and
exceptions, strictness restoration, plus unchanged general fallbacks for
declarations, direct eval and Function construction.

Next: emit eval declaration instantiation and completion records, load function
descriptors into the existing shared lazy namespace, preserve source/toString,
and promote functions through the existing background queue. Coordinate with
the no-native loader before generalizing placement. Then support caller Scope,
arguments/this/new.target, var hoisting and inherited strictness for direct eval,
and parameter parsing/source metadata for Function and its other constructors.
All require the requested targeted Test262 directories, interpreted/compiled
caller fixtures, default-off byte identity and Zoo instruction checks.
