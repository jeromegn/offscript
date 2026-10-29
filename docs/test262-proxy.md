# Proxy support

The JavaScript runtime supports Proxy construction and revocation, callable and
constructible proxies, property and prototype traps, own-key and descriptor
traps, extensibility operations, and Proxy-aware reflection and enumeration.
Trap invariants and nested proxies use the target's current state after the
trap runs. The implementation also preserves the receiver when a Proxy appears
in an ordinary object's prototype chain.

The matched pinned `built-ins/Proxy` selection covers all 311 files in that
directory, across 607 variants. The baseline had 510 runtime failures, 74
harness-blocked and 23 compiler-unsupported variants. The candidate passed 508,
with 74 harness-blocked, 23 compiler-unsupported and two runtime failures; all
508 changes were failures becoming passes, with no status regressions. Both
remaining runtime failures occur before Proxy construction because the test
uses the missing `eval` global. Most harness blocks require `$262.createRealm`;
the compiler-unsupported cases include missing regular-expression lowering.
The fixed 559-variant sample improved from 456 to 460 passes, with four runtime
failures becoming passes and no other status changes. Neither selection is an
overall ECMAScript conformance percentage.

The focused integrated Proxy test passed, covering traps, invariants,
revocation, calls and construction, property ordering, prototype traversal,
receiver identity and reentrant computed keys. The separate generator tests
for nested loop control also passed before integration.

On a quiet ordinary-object microbenchmark, three alternating process pairs
with seven guest-timed samples each had median times before and after Proxy
support of 2,646 and 2,718 ms for five million fixed-property reads; 2,054 and
2,094 ms for five million existing-property writes; 412 and 439 ms for
500,000 fresh-object creations and new-property writes; and 453 and 462 ms for
10,000 enumerations of a 64-key object. All checksums matched. These results
show costs in this workload, not a general application or QuickJS comparison.
The compiled benchmark grew from 1,163,957 to 1,189,686 Wasm bytes; one small
program does not establish general code-size effects.

Ordinary own-miss writes perform a single prototype walk and only materialize
a property-key string when an actual Proxy is encountered. Trapped gets and
successful trapped sets currently materialize a JavaScript descriptor for an
existing ordinary own property during invariant checks; this allocation could
be avoided with a separately validated compact-target fast path. Trap argument
frames are allocated for calls to user handlers. Runtime RSS, live Wasm memory
and allocation traffic were not measured.
