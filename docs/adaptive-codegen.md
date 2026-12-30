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

1. A promoted unit counts visits to its basic blocks. Normally, after
   2,048 polling turns a worker checks whether a block has run at least 512 times across
   matching workers. Cold units get progressively less frequent checks.
2. A background compiler reads the original Wasm from the cache, checks
   its digest and orders the machine code using the measured counts.
   On x86-64 and ARM64, the compiler can reuse instructions from
   promotion. It checks that the engine and Wasm match, then rebuilds
   the branches, relocation records and stack maps for the new order.
   Other targets and units without a recording recompile from Wasm.
   Full recompilations wait for initial promotions to finish.
3. At a safe point between turns, Wasmtime can replace the native code
   while preserving closures, globals, tables and inline caches. A refused
   swap leaves the old code running. The server retries with backoff.
4. Later launches can reuse the optimized artifact. A cache miss or
   eviction can leave a unit running its counting code for this launch.

## Sharing across workers

Each worker decides which functions to promote using its own traffic.
For the later layout pass, the compiler adds up live counters from
independent loads of identical Wasm in the same server engine. It checks
that the function indices, block graphs and counter slots match. Workers
running the same in-memory module already share counters and contribute
once. For example, two independent loads with 256 visits each to the
same block can qualify together.

The compiler reads a fresh snapshot at each check. A worker that finishes
training or releases the unit stops contributing. After four cold checks,
the worker also stops tracking that unit for this launch. Counts are
approximate and stay in the process. Each worker installs code between turns and
keeps its own JavaScript state. With `OFFSCRIPT_TIER_STATS=1`, look for
`offscript-tier-pool` with `hot` true and `local_hot` false to see where
pooling helped a unit qualify.

## Resource limits

The process admits up to 768 units and 24 MiB of input Wasm for training.
The registry holds weak references to those units. If the estimated
counter snapshot exceeds 4 MiB, the compiler uses the local profile alone.
One recompile can run at a time and one result can wait per store. Up to
four compiler engines are cached. They expire after inactivity, and the last
training worker to exit releases the cache. Peak memory also includes counters,
compiler scratch space and both versions of the code during a swap.

Recordings stay in memory and never enter the disk cache. The compiler
budgets up to 8 MiB per unit and 16 MiB per process, including a copy of
the Wasm. Once reservations reach 6 MiB, the server can check a recorded
unit after 256 turns, even while initial promotions are pending. This
frees space for new recordings. The same 512-visit threshold applies.
A cold early check keeps the recording and the normal retry schedule.
Workers in the same engine can reuse a recording for identical Wasm.
It is released after the first hot rebuild, when the last job for the
unit ends, or after ten seconds of compiler inactivity. A busy
compiler also reclaims older recordings when space runs low. These limits
exclude temporary compiler allocations and allocator overhead.

To measure the cost of recompilation, set `OFFSCRIPT_REPLAY=0` and use
a fresh cache. With `OFFSCRIPT_TIER_STATS=1`, the `layout compile` log
reports the number of functions replayed and any failed attempts.
A recording that cannot be replayed falls back to ordinary compilation.

The feature also extends [speculative regions](speculative-regions.md).
Their guards resume the interpreter at the failed instruction, even during
a call. This is separate from replacing code between turns.
`OFFSCRIPT_ADAPTIVE=0` leaves those guards enabled. Use
`OFFSCRIPT_SPECULATE=0` to disable regions and `OFFSCRIPT_SPEC_STATS=1`
to inspect plans.

## Restarting a server

A Node HTTP worker learns which hot functions it compiled together.
On the next launch a compiler worker reads those groups from the private
cache. If several functions get hot before the lookup finishes, Offscript
can still split a waiting batch to match the saved groups. Only code whose
module, names and type assumptions match the new worker can be installed.

The request thread keeps interpreting during the lookup. Offscript gives
a mixed batch up to 128 crossings into the host or eight turns for a plan
to arrive. Single functions wait at most 16 crossings for the lookup.
A full queue or an unavailable cache lets promotion proceed without a plan.

## Long-lived server heaps

After loading a Node HTTP application, the default server sizes each worker’s
heap from the objects still live. With at least 8 MiB live in a heap of at
least 32 MiB, Wasmtime can leave that graph in place while collecting recent
promotions. It records writes into the graph so references to newer objects
stay valid. This costs one bit per 512 bytes of the retained graph.

Unreachable objects in that graph, including weak targets, may survive up to
16 such collections. An explicit full collection, heap pressure or a growing
set of survivors force a full trace. Set
`OFFSCRIPT_GC_LOG=1` to compare `OFFSCRIPT_GC_TAIL` with `OFFSCRIPT_GC_FULL`
pauses. A custom heap utilization target skips automatic tuning.

Objects that own something outside the heap, such as a zlib stream, a hash or a
large `ArrayBuffer`, have a sentinel that tells the host when they die. The
collector looks for dead ones after 16 to 64 collections of the nursery. This
used to take a full trace whenever any sentinel existed, once a second for a
Next.js application under load, for 11 to 23 ms each. Now it only looks at the
objects promoted since the last full trace, where nearly all sentinels die: 0.4 ms
for the same application. While the retained graph itself has sentinels, a full
trace follows after at most 4 such collections, so that what the dead ones own
is not kept for long.

## Huge pages for the heap

Requests touch objects all over the heap, tens of MiB in 4 KiB pages: 51,000
accesses for a page of Next.js missed the first level of the data TLB. Once 128
collections of the nursery ran without the heap growing, a short-lived thread
asks Linux to replace the pages that the heap has filled with huge ones
(`MADV_COLLAPSE`, `huge_heap.rs` in the fork). That took 12 ms for 28 MiB, during
which the worker keeps running; it only waits if it touches the 2 MiB being
copied. If the host has no free huge pages, the collector waits twice as long
before it asks again.

Programs that exit soon never do this, and neither do heaps below 8 MiB. Resident
memory stays the same, except that the kernel fills up the piece between the old
space and the nursery. `OFFSCRIPT_GC_HUGEPAGES=0` turns this off;
`OFFSCRIPT_GC_HUGEPAGES=1` in addition asks for huge pages from the start, which
can stall startup on a host whose memory is fragmented. Only on Linux x86-64.

The pinned Wasmtime includes this policy. The separate experimental
`OFFSCRIPT_SERVE_GC` marking policy requires an additional Wasmtime
extension and stays disabled in standard builds.

## Native cache writes

Each promoted unit uses a single private `.tier` file. It contains the
Wasmtime image followed by the Wasm and linking information. The learned
image replaces the counting image in one rename. Workers can finish on the
old mapping, and the filesystem can reclaim it once the last user lets go.
If a compiler exits mid-write, a later scan of the private cache removes
its unfinished staging file once the file is at least a day old.

A single server can publish hundreds of units during startup. On Linux
with ext4, XFS, Btrfs or tmpfs, Offscript uses one nonblocking inotify
descriptor per process after repeated writes.
Idle compiler and HTTP workers release the watch. While active, it
charges the full size of each incoming unit, even on replacement. At the
limit it checks actual sizes and evicts in least recently used order. It can
free up to 16 MiB of additional space from older units to amortize the scan.
The limits remain 512 MiB for units and 128 files for shared runtimes.

Missed notifications, an unfamiliar filesystem or a restricted environment
fall back to directory scans. Cache hits and execution need no watcher.
