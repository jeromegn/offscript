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
