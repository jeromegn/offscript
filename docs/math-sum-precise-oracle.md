# Math.sumPrecise exact-arithmetic oracle

The deterministic oracle contains 309 finite-input cases. Its generator sums
each input with Python `fractions.Fraction`, scales the exact value to integer
units of 2^-1074, then rounds to binary64 with integer quotient/remainder and
ties-to-even logic. It does not call a JavaScript engine to compute expected
values. The generated probe compares every result with `Object.is`.

Generate and run it with a built Ferroscript CLI:

```sh
python3 scripts/math_sum_precise_oracle.py --output /tmp/math_sum_precise_oracle.js
target/test262/ferroscript run /tmp/math_sum_precise_oracle.js
```

The expected final output is `Math.sumPrecise oracle ok: 309 cases`.
The corpus covers signed zero, exact and large cancellation, subnormal and
normal boundaries, ties, overflow boundaries, limb offsets 20–23, and
deterministic random finite bit patterns with cancellation variants.
