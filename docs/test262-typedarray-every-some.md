# TypedArray `every` and `some`

The shared TypedArray prototype now provides `every` and `some`. Both methods
validate the receiver, capture the initial length, read each element as it is
visited and call the predicate with the requested receiver. They short-circuit
and propagate callback errors. The focused Rust regression covers mutation,
escaped arguments, receiver binding, early exits, empty arrays, branding and
BigInt elements.

A matched Test262 selection covered all 88 files in the two method directories
(176 variants). The baseline passed 24 variants; the candidate passed 164,
with 140 failures becoming passes and no status regressions. The remaining 12
failures are the six resizable-ArrayBuffer files in both modes. The 58 results
completed by a separate individual candidate run all matched the batched run.
That comparison used the candidate before the independent generator-scope and
SuppressedError changes. The combined build passed the focused TypedArray and
SuppressedError Rust tests. Its fixed 559-variant sample was interrupted when
system memory became scarce, then resumed with 32 validated results reused.
The completed sample had 443 passes and matched every status from the previous
combined baseline.

Each callback currently allocates a fresh three-argument vector and boxes the
index and element value. A fresh vector preserves calls whose arguments escape
or whose generator callback consumes arguments after the iteration continues.
The iteration makes no intermediate element array or host crossing. Runtime
RSS and generated Wasm size were not measured.
