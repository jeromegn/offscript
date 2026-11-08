# Native TypeScript classes

Base: `aca8f7c0`; branch `agent/native-ts`. Strict native compilation stays
explicit: no rejection selects the generic backend.

Class declarations add nominal fixed layouts with mutable Wasm GC struct
fields. Constructors become native functions returning a fully initialized
record; methods become direct functions with an explicit receiver. Arguments
and constructor assignments evaluate once in source order. Instances and aliases
share the original GC reference. Existing immutable records keep their layouts
and scalar replacement.

Supported: explicitly typed fields, a straight-line constructor assigning each
field once, `new`, field reads/plain writes, and explicitly typed methods.
Constructors cannot read or expose `this` before initialization. Classes must
precede executable top-level statements. Inheritance, accessors, static/private/
modified/optional members, field initializers, and generic-runtime exposure are
rejected. Nullable and recursive fields are the next steps.

Cost: one GC struct per instance, direct loads/stores/calls, no method table,
wrapper, extra root, host crossing, or runtime cache. Signature instances reuse
their parsed shape rather than reinterning duplicate layouts. Metadata lifetime
is one compilation. Constructor field temporaries preserve initializer order.

Validation: 8 `native_syntax` and 6 `retained` tests passed; focused class tests
passed again after avoiding redundant schema interning. Five runnable
`examples/*.ts` emit byte-identical Wasm against release main `30743a65`.
`examples/navier-stokes.ts` has the same existing `addFields` bounds rejection
on both compilers. Instruction comparison executes both generated modules with
one release host, avoiding release/test-profile host differences. Raw artifacts
are in `target/native-ts/` (untracked); final measurements will replace this note.

Test262 directories for the integrator: `language/statements/class` and
`language/expressions/class`. These exercise the unchanged generic path; strict
native additions are covered by the existing native Rust test target.

Next: nullable references, then cycle-safe schemas and binarytrees acceptance.
