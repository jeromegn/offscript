# Learning from server traffic

By default, `offscript serve` uses request traffic to optimize the layout
of native code for hot modules. This works with both Fetch and Node HTTP
handlers. Standard builds include the `adaptive-codegen` Cargo feature.
If you build with `--no-default-features`, add `--features adaptive-codegen`
to include it.

```sh
OFFSCRIPT_TIER_STATS=1 offscript serve server.ts
```

Look for `offscript-tier-layout` when the server installs a new layout.
Set `OFFSCRIPT_ADAPTIVE=0` to skip this pass while keeping background
promotion. To compare the two modes, use a separate, private
`OFFSCRIPT_CACHE_DIR` for each run. Leave out `--link whole`. The server
needs automatic promotion, a writable cache and sustained traffic.

## What changes while serving

1. A promoted unit counts visits to its basic blocks. After 2,048 polling
   turns the server checks whether a block has run at least 512 times.
   Cold units get progressively less frequent checks.
2. A background compiler reads the original Wasm from the cache, checks
   its digest and compiles it again with the measured execution counts.
   Initial promotions take priority.
3. At a safe point between turns, Wasmtime can replace the native code
   while preserving closures, globals, tables and inline caches. A refused
   swap leaves the old code running. The server retries with backoff.
4. Later launches can reuse the optimized artifact. A cache miss or
   eviction can leave a unit running its counting code for this launch.

The process admits up to 768 units and 24 MiB of input Wasm for training.
One recompile can run at a time and one result can wait per store. Up to
four compiler engines are cached and expire after inactivity. These bounds
cover the work queue. Peak memory also includes counters, compiler scratch
space and both versions of the code during a swap.

The feature also extends [speculative regions](speculative-regions.md).
Their guards resume the interpreter at the failed instruction, even during
a call. This is separate from replacing code between turns.
`OFFSCRIPT_ADAPTIVE=0` leaves those guards enabled. Use
`OFFSCRIPT_SPECULATE=0` to disable regions and `OFFSCRIPT_SPEC_STATS=1`
to inspect plans.

## Optional Wasmtime experiments

The pinned Wasmtime supports server learning. Two further experiments
require the development fork. For a local checkout next to Offscript,
add the following overrides to a scratch copy of the manifest and
regenerate its lockfile before building.

```toml
[patch."https://github.com/jeromegn/wasmtime.git"]
wasmtime = { path = "../wasmtime-offscript-layout/crates/wasmtime" }
wasmtime-environ = { path = "../wasmtime-offscript-layout/crates/environ" }
```

* Cranelift can use matching block profiles to choose how to save registers
  around calls and which values to spill. Use `OFFSCRIPT_PROFILE_CALLS=0` or
  `OFFSCRIPT_PROFILE_REGALLOC=0` at compile time to disable each part.
  Rebuild precompiled runtimes and use fresh caches when changing these
  diagnostic settings. They are outside the cache key.
* Build with `OFFSCRIPT_BUILD_LATENCY_GC=1` and start the server with
  `OFFSCRIPT_SERVE_GC=1` to let the generational collector spread mature
  marking over nursery collections. The policy applies per server store.
  Scripts and sandbox stores retain their usual collector settings.
  Compare request p99 alongside collection pauses, throughput and resident
  memory. Shorter full collections can shift work to other requests.
