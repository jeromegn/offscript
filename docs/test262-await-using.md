# Async resource declarations

Async functions support `await using` declarations in function and block
scopes. Disposers run in reverse declaration order, and each async disposal
is awaited in the enclosing function's continuation. Synchronous and async
resources can share a scope. A failed disposal suppresses an earlier throw,
and cleanup runs on return, break, continue, and throw.

Cleanup preserves the order of implicit awaits, including nullish async
resources and declarations that are never evaluated. The focused runtime
tests cover microtask ordering against an ordinary `await`, registration
failures, mixed disposal kinds, and nested suppression. Loop-head `await
using` and async generators remain unsupported; this is not full explicit
resource management coverage.

On a matched selection of 26 pinned Test262 files, the baseline rejected
all 52 variants at parsing; the candidate passed all 52. The fixed
559-variant core and Annex B sample stayed at 460 passes with no status
changes. These targeted results are not a full-suite conformance rate.
The pinned `AsyncDisposableStack` nullish-await test also passed in both
modes before and after the change.

Each active resource scope uses a stack and each registered resource uses a
record. Disposal consumes links and clears the stored value and method;
the scope stack is cleared after cleanup. The expected costs are allocations
for the stack and records, plus async continuation work when suspension is
required. In one size probe, an ordinary program grew from 1,183,556 to
1,198,431 bytes of Wasm; an `await using` program compiled to 1,219,660 bytes.
These are individual probes, not general code-size estimates. Runtime
allocation traffic and resident memory were not measured.
