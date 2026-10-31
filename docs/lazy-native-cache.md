# Deferred native-unit cache investigation

This lane starts at `44e6de0965a782a785a50908aa3ea97ee42583fe`. It targets
the native CLI/host model, one lazy classic program per store. Browser work,
cross-page relocation and changing the default eager policy are out of scope.
Evidence belongs to `/data/ferro-agents/lazy-native-cache-20261031/`.

## Cost model and source map

`dynamic::compile_lazy` runs once for each first-used batch in every store.
Repeated calls in that store use the installed body and healed closures.
Currently every new store repeats all deferred compilation, even when the
program's top-level native unit was loaded from the private cache.

| Work | Source | Frequency and ownership |
| --- | --- | --- |
| Descriptor/source retrieval | `lazy::Program`, `units::cached_lazy_module` | Once per program load; Arc/store pins retain descriptors and source |
| Canonical-name extraction | `dynamic::link_names` | Host list grows with store names; copies UTF-16 bytes on first read |
| Arena reservation | `dynamic::arena` | Per batch; may grow linear memory and retry compilation if estimate is insufficient |
| Compiler runtime acquisition | `units::runtime`, `on_compiler_thread` | First compile on a worker builds/loads a RuntimeView; up to two idle workers retain views |
| Reparse/free bindings/lowering | `units::compile_lazy_unit` | All functions in the batch, including unused neighbors; wrapper and AST temporaries |
| Passes/Wasm emission | `unit_passes`, `emit_unit` | Per batch; native compilation follows separately |
| Native compilation | `dynamic::link_unit_tier`, `units::quick_module` | Every first-used batch/store; no existing native batch lookup |
| Data/names/table linking | `link_unit_tier`, `register_names` | Bulk data copy, canonical-name checks and registration, instance/import metadata; per store |
| Execution | `lazy::install` and runtime stubs | Installation at first call; bodies and closure healing preserve identity |

The existing fixed-property-site Acorn evidence already separates two major
costs. Guided N1's three batches cost 142.9/151.6/142.6 ms in Ferro and
218.5/217.9/218.7 ms in Wasmtime **plus linking** across the three cached
new-process samples. Their 361.6–369.9 ms total almost accounts for the
610 versus 242 ms first-parse difference. These are existing `4d6e72f7`
measurements, not new lane results; native compilation and linking were not
separated there. Repeated parsing is already within 0.72% in instructions.

## Testable design

Prototype an exact-link-state native cache before considering relocation.
Its complete identity must bind source/descriptors, batch, compiler build,
variant/options, native tier/engine, data address, table length and canonical
name offsets/text. Stored code must be Wasmtime serialized native code,
mapped through the existing private `FileStore` trust/ownership validation.
Native hits must happen before `link_names` or compiler runtime acquisition.
Data/name metadata remains necessary per store; no compiler AST or Wasm is
needed on the hit path. A different state is a safe miss, never a restart
after user side effects. Disk retention shares the existing 512 MiB unit
budget. No additional unbounded process cache is planned.

The existing `dynamic::names_digest` chains hashes at each observation and
therefore depends on observation boundaries. A batch cache needs a streaming
digest of the actual ordered names, independent of when earlier requests
observed them. Cached metadata must also preserve the value-only-name
exception used when the map-local intern filter matches a string literal.
Concurrent publication must not pair one writer's native code with another
writer's data; content-addressed native files and an atomic link record can
bind the pair.

Hypotheses: native hits remove both major compilation costs and avoid the
retained compiler RuntimeView in a new process; their remaining floor is
mapping/metadata, copying data, name checks, imports/instantiation and actual
guest work. Exact-state hits should cover repeated deterministic visits,
but changed first-call ordering or runtime names can lower coverage. The
prototype must measure this instead of claiming general relocation.

## Measurement and validation plan

Record normal runs with TIMINGS disabled, LOAD_TIMINGS and batch phase
statistics enabled, real process peak RSS and instructions. Use separate
TIMINGS diagnostics for parser/passes/runtime-view attribution because that
mode resets kernel peak RSS. Start with the frozen network/SPF and Acorn
N0/N1/N4 inputs, then base.js after a tiny persisted hit is proven. Compare
eager, uncached lazy, learned native hit in a **new process**, additional
stores, repeated calls, changed call order and profile-guided versus
profile-free behavior. Separate first compile/write cost from learned visits
and profile acquisition from load. Use release builds and quiet repeated
measurements coordinated with the integrator.

Correctness checks will cover exact state matching, changed layouts and
names, source/options/build/tier invalidation, value-only names, closures,
reflection/prototypes/eval, malformed records, concurrent publication and
store lifetime. Property read-site placement before table lowering remains
unchanged. Record measured memory categories and distinguish compiler/live
store capacity from file-backed native mappings and GC occupancy.
