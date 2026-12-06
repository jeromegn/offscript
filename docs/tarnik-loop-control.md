# Loop control in the Wasm generator

The Tarnik generator previously emitted fixed numeric branch depths for
`break` and `continue`. Nested `if` blocks change those depths, so a branch
could leave an `if` instead of continuing its loop, or target the wrong loop.
This affected the Proxy property traversal under development. Loop control now
uses the nearest loop's named targets. A `for` loop's continue target leads
through its index increment; its exit condition and index initialization are
also corrected. Unsupported labelled control and value-bearing breaks are
rejected rather than translated incorrectly.

The generator keeps the active targets in a thread-local cell while translating
a loop body and restores the previous context on exit. There is no per-loop
context allocation or retained stack capacity; generated loops do not use this
compiler state. `for` bodies now have an extra Wasm block to route `continue`
through the increment. Existing runtime source has many `break` sites, so
this is a shared generator change rather than a Proxy-only workaround.

Standalone tests against registry Wasmtime 50.0.0 passed for nested while loops,
deeply nested and bare breaks, for-loop continue and nested re-entry. The
fixed 559-variant Offscript sample had 456 passes on both revisions, with every
status, reason and structured outcome unchanged. For one small individually
compiled program, both generated Wasm modules were 1,158,844 bytes, though their
contents differed. This does
not establish a general code-size result. Runtime throughput, live memory and
allocation traffic were not measured.

In an unmerged Proxy candidate, the shared fix also made the previously failing
inherited `get` diagnostics pass without a local loop-control workaround. That
candidate still has a separate inherited `set` failure under investigation.
