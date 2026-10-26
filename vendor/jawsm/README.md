# JAWSM compiler and runtime — maintained Ferroscript fork

This directory is an actively modified fork owned by this project. `vendor/`
records its upstream origin and separate crate/license, not external maintenance.
The root Cargo manifest patches the pinned Git dependency to this local source;
an ordinary build never substitutes the unmodified upstream compiler.

`prepend.js` originated in `src/js/prepend.js` in
[drogus/jawsm](https://github.com/drogus/jawsm/tree/6b3dd22479e7bb3cec102b42d2c2c44b0a9b8666).
Its Apache 2.0 license is included as `LICENSE.md`. Two local prelude lines call
the fast path for setting an array's length.

`Cargo.toml` and `src/` were copied from that same revision. The root manifest
patches the pinned Git dependency to this local copy. Local changes currently
cover short-circuiting and truthiness, JS integer conversions and unary operators,
assignment values and evaluation order, discarded expression values in loops,
top-level/sloppy `this`, object/array/global identity comparisons, and the missing
`RangeError` global. Hoisting now distinguishes bare `var` declarations from
initializers, deduplicates var bindings, and initializes function declarations
after parameters so they take precedence. The translator also records which
functions came from JS syntax for Ferroscript's optional binding optimization
in `src/bindings.rs`; the runtime Scope ABI remains unchanged.

Runtime fast paths return primitive values before coercion lookup/allocation
and handle already-numeric arithmetic/comparisons directly. Comparison scratch
strings/arrays are allocated only when needed. Related correctness fixes preserve
the complete `"default"` hint, treat a null coercion hook as absent, distinguish
unordered numeric comparisons, and compare both internal string representations
lexicographically. Coercion/evaluation order and exceptions have regression tests
shared with QuickJS in `tests/fixtures/coercion.js`.

In-bounds numeric array reads and writes now use dense storage directly after
checking the index range and integrality. Reads preserve the distinction between
holes and stored values, including null, undefined, and booleans. Other accesses
retain the generic runtime's existing behavior and compatibility limits. The
numeric helper inlining pass lives in Ferroscript's `src/numeric_helpers.rs`;
it preserves fresh Number boxes and leaves nonnumeric updates on the old path.

Further changes include argument-buffer forwarding support, primitive coercion
and increment/boxing fast paths, function representation hooks, symbol/property
identity, inherited setters, object prototype bootstrap, BigInt literals, and
Infinity. These are covered by the root project's correctness and HTTP tests.

The prelude is copied because upstream only embeds it in its CLI binary, not its
library API. Both comparison paths use this local copy. "JAWSM baseline" in the
benchmark tools means this corrected runtime with the selected optimization
passes disabled, unless a report explicitly identifies an original upstream run.

Ferroscript's root `src/` owns TypeScript checking and native lowering, most
optimization passes, exception modernization, Wasmtime embedding, HTTP/async
support, and additional JS libraries (`javascript.js`, `iterables.js`,
`collections.js`, and `http/*.js`). Core JS translation/runtime changes belong
here when they must affect the base semantics.

Local module support subsequently exposed two base compiler issues: async and
generator declarations now receive the same hoisting classification as ordinary
function declarations, and class declarations bind in their current lexical
scope instead of unconditionally entering the global scope. Module, receiver,
and HTTP async tests in the root project cover these fixes.

At the general CLI milestone, comparison against the pinned upstream revision
shows changes in three Rust files: `hoisting_transformer.rs` (+38/-20), `lib.rs`
(+340/-278), and `wasm.rs` (+1,147/-354), plus two added prelude lines. The original
manifest is unchanged. Reproduce with `git diff --no-index` between an upstream
checkout's `src/` and this directory's `src/`; compare upstream
`src/js/prepend.js` with local `prepend.js` separately. These are textual diff
counts, not semantic change counts. Do not refresh this directory from upstream
without reviewing and preserving its local changes.
