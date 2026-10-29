# Generator yield recheck

The previously observed missing-loop-label failure was rechecked against the
current runtime. A focused regression now exercises nested generator loops,
`continue`, `break`, repeated resumption and `finally`; it passed without a
runtime or compiler change. Two pinned `Iterator.prototype.every` tests that
previously reported compiler failures now pass all four sloppy/strict variants.
The pinned `Array.fromAsync/mapfn-sync-iterable-sync.js` also passes both
variants. The prior loop-label diagnosis was based on older artifacts and should
not be treated as a current failure.

A separate current run of all 63 pinned `language/expressions/yield` files
selected 123 variants: 119 passed, three were unsupported by the compiler and
one failed at runtime. The runtime failure exercises sloppy-mode mapped
`arguments`: writes to an argument index do not currently update its aliased
formal parameter. An ordinary sloppy function exhibits the same issue, so it
requires a shared arguments-object fix rather than a generator-only change.
These targeted results are not an overall ECMAScript coverage rate.
