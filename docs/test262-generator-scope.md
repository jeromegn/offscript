# Generator and async block scopes

The suspension transformer saves block-scope locals when splitting a function.
An explicit iterator loop could reach its first split before a nested lexical
block had assigned one of those non-null locals, causing Wasm validation to
fail with an uninitialized local. Initial function entry now initializes these
bookkeeping locals from the established scope. A block overwrites its own
local upon entry; resumed callbacks restore the saved locals instead.

Four focused regression tests cover an explicit generator loop, nested lexical
scope across yields, an exception before an unentered block, and an async loop
across awaits. All four passed. The existing generator and async suites also
passed 27 tests, including yield delegation and generator return/throw cases.

The fixed 559-variant Test262 sample at source revision
`eccd31004681e9764ccdeef5a9d83f876225cc6d` had 443 passes, the same as
`0ada75e`. All 559 individual statuses matched, so the sample does not measure
the specific newly fixed loop case.

An additional matched selection of five iterator and generator Test262 files
(10 variants) had four passes, two runtime failures and four compiler-unsupported
variants on both revisions, with no per-case changes. Those selected files also
had identical Wasm sizes in the two runs.

For each generated block-scope local, initial entry adds a local read and
write. This is linear in the number of generated block scopes and adds no
runtime allocation or host crossing. For local indices under 128, the two
Wasm instructions encode in four bytes; larger indices require additional LEB
bytes. Whole-module size and runtime RSS were not measured.
