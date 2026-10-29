# `Array.fromAsync` function metadata

`Array.fromAsync` is a nonconstructible built-in function and has no own
`prototype` property. Its runtime flag now suppresses lazy creation of that
property while preserving the existing name, length and nonconstructibility
behavior. This also avoids materializing an incorrect prototype object when
the function's properties are reflected.

In the matched pinned `built-ins/Array/fromAsync` selection, both runs covered
186 variants. The baseline passed 154, with 28 compiler-unsupported, two
runtime failures and two async failures. The candidate passed 156, with the
same 28 compiler-unsupported and two async failures. The only changes were the
strict and sloppy `builtin.js` variants, both from runtime failure to pass.
The focused runtime test also passed on the integrated candidate.

Compiling the same pinned `builtin.js` request produced 1,183,056 bytes of
Wasm on both revisions; this single small program does not establish a general
code-size result. Runtime throughput, RSS and allocation traffic were not
measured. The fixed 559-variant regression sample remained at 454 passes, with
every status matching the preceding baseline; it is not a full-suite
conformance percentage.
