# DisposableStack

The synchronous `DisposableStack` constructor, prototype and `Symbol.dispose`
support resource registration, moving and reverse-order disposal. The methods
preserve the resource or callback receiver, capture a resource's disposal
method once, and combine successive disposal errors with `SuppressedError`.
Disposal marks the stack disposed and detaches its records before user code
runs; `move()` transfers those records without copying them.

Four focused Rust tests passed on the candidate. In a matched Test262 selection
covering all 93 `built-ins/DisposableStack` files (186 variants), passes
increased from zero to 172 with no status regressions. Ten variants reach the
missing `AsyncDisposableStack`; two are blocked by `$262.createRealm`; two
cannot compile their harness's regular-expression literal. Those 14 cases are
not counted as passes. The focused comparison predates the independent async,
`instanceof`, and Annex B fixes.
The combined build passed all four DisposableStack tests, five block
environment tests, and the constructor guard test.
The combined fixed 559-variant sample improved from 444 to 446 passes: the
two `DisposableStack.prototype.adopt` name variants changed from failure to
pass, and every other status matched the prior baseline.

Each registered resource allocates one linked record. Popping removes the
stack's reference to the chain before callbacks, and moving transfers ownership
in constant time. These costs have not been profiled for runtime RSS or
throughput. Among 18 comparable individually compiled sample variants,
generated Wasm grew by a median of 5,969 bytes (range 5,896–5,972 bytes);
these small conformance programs do not establish application-size changes.
