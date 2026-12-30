# Constant type indices

A cast or an allocation needs the engine-wide index of a GC type. Wasmtime
assigns these when it registers a module's types, so compiled code normally
loads them from a table. Code that has them as constants needs no load, and a
cast compares an object's header with an immediate.

`Config::offscript_reserved_type_ids(256)` sets the first indices of each engine
aside. `CodeBuilder::offscript_assign_type_ids` gives them to the types of the
shared runtime in order (the largest has about 160). Units use the runtime's
types and are compiled with the same constants.

The indices are part of an artifact. An engine loads one only if it can give its
types the same indices, in any order of loading. It refuses the artifact if
another module took an index for a different type. Two rules follow:

- One runtime per engine. If a host loads another one, the engine refuses its
  packaged code and compiles it again, with constants only for the types that
  have the same indices in both. A host without a compiler needs an engine for
  each runtime.
- Units can be compiled, or loaded, before their runtime. The compiler then
  registers the runtime's types first (`hold_runtime_types` in `src/units.rs`),
  so that the unit does not take their indices.

Each instance also keeps a copy of the indices that did not become constants in
its context, which saves one pointer load.

Tests: `tests/fixed_type_ids.rs` in the Wasmtime fork.
