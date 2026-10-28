# AsyncDisposableStack

The synchronous resource-management support is complemented by
`AsyncDisposableStack` and `Symbol.asyncDispose`. The implementation captures
disposal methods at registration, disposes in reverse order through the
intrinsic Promise/await path, preserves async-from-sync ordering, and combines
disposal errors using `SuppressedError`. Stack state is detached before user
callbacks; `move()` transfers the records without copying them. Sync and async
stack receivers have distinct Wasm GC brands.

Eight focused async tests and four synchronous disposal regressions passed.
They cover nullish resources, receiver branding, reentrancy, symbol mutation,
fallback and rejection ordering, metadata, new-target fallback and nested
errors. The complete matched Test262 `built-ins/AsyncDisposableStack`
selection covered 104 files (208 variants): passes improved from zero to 202,
with no status regressions. Four variants remain compiler-unsupported because
their helpers use regular-expression literals, and two are blocked by missing
`$262.createRealm` support.

The combined fixed 559-variant sample improved from 446 to 448 passes. Both
changes were AsyncDisposableStack constructor variants; all other statuses
matched the prior baseline.

Each registration currently allocates one resource record, including a
nullish marker, and asynchronous disposal creates a promise and continuation
closures. Records release their method, value and next references as disposal
progresses. These allocation and runtime-memory costs have not been profiled.
For 18 comparable individually compiled fixed-sample cases, generated Wasm
grew by a median of 29,766 bytes (range 29,729–29,767 bytes); these small
conformance programs do not establish application-size changes. Throughput was
not measured.
