# Preparing scripts without an owned runtime image

Embedders that compile units and load native code can use
`units::runtime_preparation` instead of `units::runtime`. The preparation handle
exposes compilation and immutable linkage metadata, without exposing a mutable
Wasm Vec. Request it on the embedder's compiler thread, before requesting an
owned runtime:

```rust
let runtime = ferroscript::units::runtime_preparation(
    ferroscript::units::Variant::Script,
    Default::default(),
)?;
let base = runtime.module(&engine)?;
let entry = runtime.prepare_tier0_entry(&engine, false)?; // quick compiler
let program = runtime.compile_lazy_program(&[source, "__fsDrain();"], &policy)?;
let runtime_id = &runtime.manifest().id;
```

The host still instantiates `base` and the compiled unit, enables dynamic code,
and links independent scripts using the existing embedding APIs. This API does
not skip runtime initialization, engine warming, or script preparation. It also
supports page, ordinary, dynamic, and deferred-batch compilation.

`units::runtime` and `Runtime::build` preserve their owned mutable Wasm API.
Requesting the owned view after a preparation handle materializes its Vec;
requesting the handle after the owned view reuses that view. Callers that need
independent bytes for rewriting or serialization should keep the owned API.
The handle cannot mutate the shared metadata or expose an empty Wasm field.
`manifest()` borrows its Arc, so cloning the shared metadata owner is cheap.

Cloning a preparation handle increments an Rc without allocating. Handles stay
on their compiler thread. They reuse the existing process configuration slots
and per-thread views, so this API adds no cache, retention bound, or invalidation
policy. The runtime's immutable cache inode remains process-owned as before.

On a native-cache hit, `module` maps native code without requesting runtime
Wasm bytes. On a native-cache miss, it compiles from a temporary read-only file
mapping. If mapping fails, positional reads provide an owned temporary buffer.
Without a file cache, metadata-only construction transfers its encoded Vec
to the process image instead of cloning it; compilation borrows that image
through its Arc owner. The temporary mapping or extra owner is dropped after native
compilation; Wasmtime owns its compiled result independently. The CLI's
`script_runtime_module` also uses this borrowed fallback.

Cache integrity and runtime-id checks remain in force. This does not change
the runtime/unit formats, native configuration keys, or engine laziness.

Bowser must adopt these calls to avoid its owned runtime Vec. The unchanged
`tier0_prepare` example deliberately exercises the old owned API; results from
that probe must not be described as measuring this adoption. See
[mem-retained.md](mem-retained.md) for separate unchanged-probe and adopted-API
measurements, including the remaining floor.
