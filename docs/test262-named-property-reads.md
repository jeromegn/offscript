# Named property reads and the fixed Test262 sample

Named reads on `null` and `undefined` must throw a `TypeError`; this also
applies under `typeof`. Optional chaining still short-circuits before the
read. The regression test covers reads, calls, getter behavior and both
binding optimization modes.

The fixed 559-variant sample changed from 423 to 421 passes. Both changes are
the strict and sloppy variants of
`built-ins/ThrowTypeError/unique-per-realm-unmapped-args.js`. Before this fix,
the strict arguments object's missing `callee` descriptor caused a read of
`.get` on `undefined` to return `undefined`. The test then compared two
`undefined` values and incorrectly passed. A separate probe confirmed that
`Object.getOwnPropertyDescriptor(strictArgs(), 'callee')` returns `undefined`
in the previous build. The correct named-read error exposes the missing
arguments descriptor; it does not establish that this feature regressed.

The 18-variant property-accessor selection remained 18/18. In a small
alternating before/after benchmark of one million named object reads per
sample, two runs of six samples each had medians of approximately 526 ms
before and 526 ms after. Other compilation and Test262 work was running, so
these are a coarse regression check rather than a general performance claim.
The benchmark's generated Wasm was 1,053,772 bytes before and 1,053,719 bytes
after. No allocation is added to successful reads; only the exceptional path
creates an error object.

## Nullish property assignments

Simple writes evaluate their right-hand side before throwing for a nullish
receiver. Compound writes and updates first read the reference and therefore
throw before evaluating their right-hand side. Computed property expressions
are evaluated before the right-hand side, while conversion of the property key
is deferred until after the nullish receiver check. Focused Test262 variants
improved from 4/8 to 8/8; the fixed sample retained the same 421 statuses.

An alternating before/after probe of one million iterations containing a named
object write and a computed array write had sample medians around 659–663 ms
before and 670 ms after, while other suite work was active. This is a noisy
microbenchmark, not a general throughput estimate. Its Wasm grew from
1,054,529 to 1,054,800 bytes. Successful writes add receiver checks but no
error allocation; the exceptional path constructs a TypeError.
