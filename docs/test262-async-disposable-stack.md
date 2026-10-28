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

Each non-nullish registration allocates one resource record; nullish uses now
coalesce into one flag in the existing stack record. Asynchronous disposal
creates a promise and continuation closures. Records release their method,
value and next references as disposal progresses.
For 18 comparable individually compiled fixed-sample cases, generated Wasm
grew by a median of 29,766 bytes (range 29,729–29,767 bytes); these small
conformance programs do not establish application-size changes. Throughput was
not measured.

The coalescing change passed nine async and four sync Rust regressions and
matched all 208 statuses in the AsyncDisposableStack selection. The integrated
fixed sample also stayed at 448/559, with no status changes. In seven
interleaved precompiled-Wasm runs, a 5,000-nullish-use workload had median
execution time 2.318 s before and 2.303 s after, with peak RSS 815,620 and
815,152 KiB. A mixed 2,000-disposer/2,000-nullish workload had median time
2.322 s and 2.314 s, with peak RSS 818,296 and 820,840 KiB. These differences
are within noise and do not establish guest-heap savings; source compilation
was measured separately. Each nullish use structurally avoids one linked GC
record allocation. The compiled Wasm grew by 75 bytes for each workload.
