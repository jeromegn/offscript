# Async function intrinsics

Async functions and async arrows inherit from the distinct
`%AsyncFunction.prototype%` intrinsic, which in turn inherits from
`Function.prototype`. The corresponding constructor inherits from `Function`.
The constructor is an intrinsic rather than a global binding; as with the
existing dynamic `Function` constructor, dynamic source compilation remains
unsupported.

A matched selection of ten Test262 files (20 variants) improved from eight to
18 passes. The two remaining failures are async-arrow prototype tests whose
harness resolves the intrinsic using dynamic `Function` construction. The
focused comparison predates the independent TypedArray and SuppressedError
changes. The combined build passed the focused function prototype descriptor
and constructor guard tests.

The combined fixed 559-variant sample passed 443 variants, with every status
matching the previous TypedArray-integrated baseline. Its sampled async-arrow
prototype case still relies on dynamic `Function` through the harness.

On this small selection, median generated Wasm grew by 419 bytes, from
1,154,965 to 1,155,384 bytes; maximum reported child-process RSS was 127,204
KiB versus 128,136 KiB. These are conformance-run measurements rather than a
runtime benchmark. The change adds one constructor and one prototype per
realm and assigns the existing prototype field when creating an async function;
it does not enlarge the Function structure.
