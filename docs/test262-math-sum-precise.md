# Math.sumPrecise

`Math.sumPrecise` sums Number inputs exactly before rounding once to binary64.
It handles signed zero, infinities, NaN, cancellation and subnormals, rejects
non-Numbers without coercion, and closes the iterator on errors required by the
algorithm. A signed, 90-limb base-2^24 accumulator holds the exact sum under
the specification's input-count bound. It is allocated once per call rather
than once per item; its limb payload is 360 bytes plus the Wasm array header.
Same-sign additions visit the occupied input limbs and propagate carries only
as needed; opposite-sign comparisons can scan the accumulator. Iterator and
Number representations retain their existing costs.

The focused sum test and existing Math regression tests passed. A deterministic
309-case independent exact-arithmetic oracle also passed; its generator and
reproduction command are documented in [the oracle notes](math-sum-precise-oracle.md).
A matched cohort of all 10 pinned `Math.sumPrecise` files improved from 0/20
to 20/20 passing variants. The fixed core and Annex B sample remained at
462/559 passes with no status changes; it is a regression check, not overall
ECMAScript coverage.

A Offscript-only guest-timed probe used precompiled Wasm, two warmups and three
alternating measured pairs. An existing 50,000-call `Math.sqrt` workload had
matching checksums and measured 31–32 ms on both versions. Candidate-only
small, large, cancellation and wide-exponent sums all produced expected results
in 1–3 ms per workload. These timings are close to the millisecond clock's
resolution and do not establish precise throughput. The matching ordinary Wasm
module grew by 4,867 bytes. Live and retained memory were not measured.
