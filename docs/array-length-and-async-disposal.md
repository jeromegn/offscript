# Sparse arrays and asynchronous disposal

The [December 20 baseline](../bench/results/96f22a009/README.md#test-results)
recorded 15 WebAssembly traps in standard Test262 cases. Four came from
two array tests run in strict and sloppy mode. Seven involved modules and
four involved async generators. Six staging variants hit the same paths.

## Array length and backing storage

JavaScript can represent an array with 4,294,967,295 holes. Its largest
array index is 4,294,967,294. The next key, `"4294967295"`, is an ordinary
property. Previously the array constructor narrowed the length to a signed
integer and indexed stores tried to allocate storage up to the written index.

The [runtime](../crates/wasm-runtime/src/wasm.rs) keeps the dense prefix
bound in `$Array.length`. The unsigned sum of that bound and `sparse_tail`
is the JavaScript length. Direct element loads still check the dense bound.
The new 32-bit field fits in the existing 40-byte allocation in the copying
collector. A length above 1,048,576 in the constructor or a write more than
4,096 slots beyond the dense prefix can now leave the intervening holes
unallocated. Distant entries use the existing property map.

Shrinking an array checks stored descriptors and any sealed dense elements.
If a nonconfigurable index blocks the shrink, higher configurable indices
are removed and the length stops one past the highest blocking index.
Operations that must visit every index, such as iteration over values, can
still take time proportional to the JavaScript length.

The [array regression](../tests/js/array-sparse-length.js) covers both sides
of the signed boundary, the largest index, property order, locked lengths
and partial truncation. In a separate check, 1,024 maximum-length arrays
each held a value at index zero and at the last index. With a 2 MiB initial
GC heap, the default CLI read back both values from every array, shrank each
array to one entry and verified its keys. Median peak process RSS was
34.8 MiB across three warm runs. Process RSS includes the runtime and
compiled code in addition to the GC heap.

## Implicit awaits during disposal

A module with a top-level `await using` declaration must finish disposal
before its importer runs, even when it contains no explicit `await`
expression. The module wrapper and graph evaluator now use the same
[syntax check](../src/oxc_module.rs). Nested functions do not make the
enclosing module asynchronous.

The compiler used to queue an ordinary async callback during cleanup. That
path returned a null value to a driver expecting a generator result. Cleanup
now uses the enclosing function's await operation for every suspension,
including empty resources, synchronous disposal fallbacks, rejections and
loop heads. The [generator regression](../tests/js/async-generator-resource-disposal.js)
checks yielding, returning, closing and rejection. The
[module test](../tests/modules.rs) checks importer ordering with a linked
runtime and with whole-program compilation.

## Verification

The [optimized Test262 run](../bench/results/44f0dd5a3/test262.json) used
the same suite revision and variant selection as the baseline. All 21
previously trapped variants passed. Another 42 variants moved from runtime
failure to pass. No previous pass changed status.

The six fixed-work Zoo workloads used at most 0.18% more user-mode
instructions per run on CPU 2. Their Wasm outputs and the minimal program
grew by 901 to 906 bytes. These measurements compare `44f0dd5a3` with the
GNU/Linux test binary from `96f22a009`.

Run the focused regressions and the full optimized conformance check with

```sh
scripts/agent-cargo.sh build --bin offscript
OFFSCRIPT_JS_VARIANTS=default,unoptimized scripts/agent-cargo.sh test --test js_regressions -- \
  array-sparse-length element-numeric-stores async-generator-resource-disposal
scripts/agent-cargo.sh test --test modules -- importer_waits_for_implicit_top_level_disposal
OFFSCRIPT_AGENT_TEST_OPTIMIZED=1 scripts/agent-test262.sh \
  --scopes core annexB proposals intl402 staging harness
```
