# Explicit super calls in derived constructors

Derived class constructors support explicit `super(...)`, including spread
arguments, with initialization of `this` and instance fields after the
superclass completes. Access before initialization and a second `super()`
are checked, and constructor returns are resolved after `finally` has had
the opportunity to override them. Receiver allocation is deferred through
derived constructors so that `new.target.prototype` is observed at the
correct point. The implementation also covers tested ordinary, built-in,
bound and Proxy construction paths.

This is a partial implementation. Arrows that capture lexical `this`,
`super`, or `new.target` in a derived constructor are rejected, and some
class-field forms remain unsupported. In a matched selection of 22 pinned
Test262 variants, the current-main baseline passed 8 and the candidate
passed 20; ten unsupported cases and two runtime failures became passes,
with no regressions. The remaining two variants were unsupported in both.
The fixed 559-variant core and Annex B sample improved from 460 to 462 passes,
with both modes of the `new.target` rest-parameter case newly passing and no
other status changes. All 52 selected `await using` variants remained green.
These selections are not a full-suite conformance percentage.

A Offscript-only guest-timed probe measured 2.4 million constructions per
sample, with seven alternating-order pairs and matching checksums. Median
ordinary construction was 1,390 ms before and 1,460 ms after (5.0% slower);
implicit-derived construction was 1,732 ms before and 1,882 ms after (8.7%
slower). A fast path reduced the initial implicit-derived slowdown from about
14%. This microbenchmark does not establish application-wide performance.
The ordinary probe's emitted Wasm grew from 1,201,180 to 1,228,520 bytes;
live memory and allocation traffic were not measured.
