# Optimizing promoted functions

Offscript starts a tiered program in the interpreter. As functions get hot,
workers compile them in batches. These optimizations affect the generated
batches and need no changes to application code.

## Compiling across HTTP workers

When several workers serve a Node HTTP app, they can discover the same hot
functions in different orders. The first worker to request compilation
records which functions it grouped together. Other workers can then ask for
the same unit, share a compilation already in progress or use the compiled
result. While a worker waits, it continues to interpret those calls.

Each worker checks the unit against its own module and bindings. Workers
keep their own heaps, closures and module state. The server keeps weak
references to a bounded set of plans. If a plan is missing or full, workers
can still build units independently. Set `OFFSCRIPT_LIVE_GROUPS=0` to
disable this coordination for a comparison.

### Sharing native code and post-startup route chunks across workers

Workers in a multi-worker server share one `wasmtime::Engine`. Beyond
coalescing simultaneously in-flight compilations, two strictly bounded
in-memory caches eliminate redundant per-worker disk reads, verification, and
duplicate `mmap` VMAs when workers arrive at the same code sequentially or on
warm restarts:

- **Shared immutable `.tier` `wasmtime::Module` cache**: Once a worker
  publishes or verifies an uncounted `.tier` unit (ordinary promoted units and
  adaptive learned-layout replacements), its `wasmtime::Module` handle is held
  in a process-wide LRU table bounded to at most 384 entries, 48 MiB of native
  image bytes, and 4 active `Engine`s. Subsequent workers opening the same
  immutable `(dev, ino)` inode with matching prefix length, SHA-256 digest, and
  `Engine` clone the existing `wasmtime::Module` in O(1) without re-hashing or
  creating another `mmap` mapping. Counted (block-counter instrumented) modules
  are never placed in this table so each training load keeps independent
  counters until its uncounted learned layout replaces it.
- **Bounded post-startup module LRU**: Multi-worker startup allows up to 1,024
  module entries (64 MiB) while workers initialize, then releases startup
  entries once every worker is ready. Dynamic route chunks loaded after startup
  (such as lazy `require()` / `import()` targets on the first HTTP request) are
  held in a separate post-startup LRU strictly bounded to 64 entries and 4 MiB
  per active multi-worker `Engine` (holding no Store or GC roots). Evicting an
  engine or calling host memory trim immediately drops its cached modules.

## Shared address bases

Workers place each position-independent unit's data and function entries in
two contiguous ranges. A unit imports one address per range and computes
the others as offsets. This reduces the number of imports and the loads
Cranelift can move to the start of a loop. Names can resolve to strings in
other units, so they keep their own imports.

This is enabled by default. Set `OFFSCRIPT_UNIT_ADDRESSES=0` for a comparison.

## Building strings

A loop that appends rows after a string check can use a private buffer until
the final read. See [how the compiler recognizes these loops](string-builders.md).

## Properties named by a module's symbols

Reads and flag updates such as `state[kState] |= kEnded` skip the generic
computed access when a top-level `const` of the module holds the symbol. This
is enabled by default. Set `OFFSCRIPT_SYMBOL_FLAGS=0` for a comparison. See
[symbol flags](symbol-flags.md).

## Experimental guards

Optional compiler switches trade extra native code for fewer calls to
shared runtime helpers. Their effects depend on the workload.

- `OFFSCRIPT_HOT_READS=1` tries property reads and method lookups in the
  caller. Each read checks the live object shape against the runtime's cache.
  Inherited methods also check the prototype identity and mutation epoch.
  A miss uses the ordinary lookup once and continues in the same function.
  Reads can share a receiver check until an operation could change the
  receiver or run JavaScript. Each function has a budget of 24 and each
  batch has 160. A property costs one and a method costs two.
- `OFFSCRIPT_SHAPE_OPT=1` checks a receiver's layout once for a group of
  property reads. See [shared layout guards](shape-layouts.md).
- `OFFSCRIPT_CHAIN_OPT=1` can inline small functions across promotion batches.
  See [inlining across units](chain-inlining.md) for the limits and fallback.
- `OFFSCRIPT_LATE_CALLS=1` lets a linked module call a function promoted in
  a later batch through a guarded entry. Until installation the caller uses
  the ordinary call path. The worker then fills a private cell in each
  waiting instance without recompilation. A different target still takes the
  ordinary path. This covers ordinary scalar calls. Out-of-batch arrows and
  constructor-only targets are excluded.

Each store tracks at most 1,024 waiting units and 8,192 target IDs, with at
most 256 IDs per unit. Retiring a namespace drops its entries. Workers
sharing compiled code bind their own cells independently.

## Inspecting a run

Use `OFFSCRIPT_TIER_STATS=1` to see how many addresses were rewritten,
reads were expanded, delayed targets acquired callable entries, and how many
in-memory `.tier` `wasmtime::Module` hits (`offscript-tier-shared-module`,
`offscript-tier-worker-share`) avoided duplicate deserialization across
workers. These are compilation and linking counts. A linked entry may execute
rarely. Warm each configuration independently before timing it.
