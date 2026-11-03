# Position-independent embedded script units

`snapshot_independent_script_unit` opts a classic script into source-only native
caching. Its key includes source, compiler/runtime variant and semantic flags,
not a realm's canonical names, memory end or function-table length. Ordinary
programs, eval and lazy batches retain their existing compiler paths.

The compiler uses a fixed private data/table layout and keeps address operands
symbolic through optimization. Data/name addresses, function indices and source
reflection descriptors become immutable Wasm global imports in `ferroscript:unit`.
Only address-producing operations use this representation; an equal numeric
JavaScript literal remains a number. Binding analysis can inspect symbolic
identities without turning them back into absolute addresses. Pooled binding
metadata is initialized once when linking, using the resolved key and the
runtime's existing packed/GC fallback helper.

The linker allocates the unit's data, resolves equal canonical names to the
realm's existing addresses, binds source-descriptor interiors and code indices,
and initializes code tables and metadata. No JavaScript declarations run until
the host calls the unit entry. Native modules can therefore be shared across
realms with different earlier code/data while their heaps and globals stay
separate. Existing interned-name guards and runtime address bounds remain.

The regression executes one native module in two realms after adding unrelated
functions, keys and data to one. It checks each realm's own values, closures,
classes, function names/source reflection, lexical loops, regexes, generators,
async entry and a numeric literal equal to a virtual data address. On the initial
implementation, the full library suite passed 203 tests (14 ignored). Browser
cold/warm measurements are recorded by the embedding project after integration.

Costs are explicit: live address operands require immutable global imports and
link-time global allocation; initialization metadata remains per instance.
Unused symbolic globals are not emitted. Compiler snapshots omit realm names,
and immutable names/native code remain cached with the host's existing limits.
The current runtime still bounds compact function-source descriptors to its
23-bit word-address representation; relocation validates that bound as linking
requires. Removing that separate reflection/address-space limit requires a
runtime representation change.
