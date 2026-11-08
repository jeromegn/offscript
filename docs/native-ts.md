# Native TypeScript classes and nullable values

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
rejected. Recursive fields are the next step. `T | undefined` remains unsupported.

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

Nullable values support `T | null` for numbers, strings, records, classes and
fixed buffers, strict null equality, native local narrowing, calls and returns.
Reference unions use a nullable GC reference. Nullable numbers box only on
entry to the union; proven numeric locals unwrap to f64. JavaScript boundaries
translate native null to/from the runtime's i31 null sentinel. Mutable field
narrowing is not trusted: alias-sensitive dereferences check null and throw a
catchable TypeError. Writes evaluate RHS effects before that check. Local
narrowing has its own native flow proof and avoids redundant runtime guards.
Collections in nullable fields remain unsupported.

Four focused nullable tests passed, including generic null conversion and
catchable read/write TypeErrors. The final native suite after local guard
elimination is queued under the shared test limit. Constructor/field metadata
and null checks add no runtime cache or unbounded roots.

Existing-program instructions (same release host, CPU 15 under flock):

| Example | Main | Class candidate |
| --- | ---: | ---: |
| hybrid | 14,928,523 | 14,926,917 |
| loop | 14,932,257 | 14,933,027 |
| records | 14,931,402 | 14,939,567 |
| retained | 15,002,056 | 15,002,318 |
| roundtrip | 14,932,989 | 14,932,764 |

All five generated modules are byte-identical. Spread is at most 0.055%; these
whole-process counts include execution-host startup. The initial mixed-profile
comparison was discarded. Next: cycle-safe schemas and binarytrees acceptance.
