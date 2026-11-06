# CLI retained allocation floor

Base: `1fd0bddf`, branch `agent/mem-retained`. This session bounds the standalone
`ferroscript` CLI's native thread caches. Other executables keep their existing
allocator configuration; the library still selects no global allocator.
Evidence is under `target/mem-retained/session9/` (uncommitted).

## Change and cost

The CLI caches allocations through **4 KiB**, rather than jemalloc's default
32 KiB. Freed medium buffers return to their arena instead of remaining in a
thread cache. Small allocations keep their existing fast path. The one-second
dirty-page decay and 4 MiB oversize-arena threshold remain. Muzzy pages use
jemalloc's default immediate decay instead of waiting an additional second.
The compiler's live 64 MiB warm pool, explicit release API and idle expiry are
unchanged. `_RJEM_MALLOC_CONF` can still override the executable defaults.

`src/cli/allocator.rs` contains the CLI-specific configuration. The shared
executable allocator file is unchanged. No per-allocation wrapper, lookup,
conversion, request bookkeeping or retained root was added. The backend,
allocation alignment and JavaScript behavior are unchanged. Medium allocations
that previously hit a thread cache now use their arena; instruction cost and
later reuse faults are the tradeoff to check on allocation-heavy workloads.

The release executable remains **87,823,784 bytes**. Its host text and rodata
section sizes are unchanged. No runtime/unit/cache format changed.

## Attribution

A temporary allocation tracer recorded live Rust allocations at load marks,
using preallocated bookkeeping and native backtraces. It recorded allocations
of at least 256 bytes, not direct C allocations, small Rust allocations,
allocator slack, freed thread-cache entries or mmap regions. Its intrusive
memory/timing results were excluded from the performance measurements. The
tracer and its hooks were removed.

At `print(0)`'s final execution mark, those live requests total **2,642,412
bytes** in 499 allocations. Major owners are:

| Owner | Live requested bytes, allocations >=256 bytes |
| --- | ---: |
| Manifest entity strings/indexes | 749,634 |
| Other manifest fields | 465,970 |
| Manifest function tables | 102,744 |
| Wasmtime string-pool hash indexes | 210,064 |
| Wasmtime export index storage | 246,112 |
| Wasmtime instance allocations | 153,160 |

This is a lower bound on live Rust data, not a complete explanation of the
approximately 5.1 MiB allocator floor. The cache-limit experiment reduces
faults without removing these owned values. `StringPool` eagerly rebuilds its
string-to-Atom hash index during native metadata deserialization. A compact
immutable index could save some of the 210 KiB, but must preserve fast export
lookups, insertion and cloning. The owned manifest is the larger remaining
candidate; splitting cold native metadata needs an API/compatibility design.

The tiny run does not invoke the embedded engine loader. RegExp, Intl,
Temporal and normalization already load on first use; their instantiation is
not an outstanding eager-startup fix. Wasmtime runtime/type metadata remains.

## Measurements

Release CLIs, one compiler/Rayon thread, CPU 10, cached fixed runtime/engine
artifacts, source-cold private cache per run. Both binaries were copied with
the same buffered-write procedure and seeded independently. Direct child
`wait4` medians of five alternating paired runs:

| Workload | Peak RSS KiB before -> after | Minor faults before -> after |
| --- | ---: | ---: |
| print(0) | 21,104 -> **21,096** | 1,892 -> **1,866** |
| dom-shim.js | 22,640 -> **22,324** | 2,064 -> **1,969** |
| dom + base page | 131,920 -> **131,280** | 28,464 -> **28,353** |

The print RSS result is unchanged within noise. Dom RSS falls 1.4% and faults
4.6%; page RSS falls 0.5%. A separate seven-pair page repeat confirms:

| Page perf counter | Before | After | Change |
| --- | ---: | ---: | ---: |
| Instructions | 1,218,669,415 | 1,220,336,356 | +0.14% |
| User cycles | 1,005,889,963 | 1,003,206,327 | -0.27% |
| Page faults | 27,515 | 27,440 | -0.27% |

The first five-pair cycle median rose 4.5%; the seven-pair repeat above is
within budget. Host contention makes cycles noisy, so this is not evidence of
a precise speedup. The integrator still owns the quiet main-relative gates.

Disabling thread caches entirely was rejected: page instructions rose about
13%. Reducing arena count gave no convincing additional benefit. Mapping the
manifest's 1,189,414-byte serialized input was also rejected: fewer copies did
not produce a reliable total-RSS win. Longer config literals and a separate
read-only option section increased touched host pages in trials; neither
experiment is retained. Resident text/rodata changes alone do not prove which
functions or tables executed (Linux fault-around maps neighbors).

## Validation and handoff

The configured release CLI passes exact-output checks for
`tier0-deferred-name-integrity`, `tier0-linked-units`, `intl-number-format` and
`temporal-zoned` at threshold 2, plus name-integrity through whole-module
compilation. The page returns its expected output on every measured run.
The effective options were checked (`tcache_max=4096`, `dirty_decay_ms=1000`,
`muzzy_decay_ms=0`), and the tiny run loads no embedded engine. Diff whitespace
and `scripts/agents.py check --path .` pass. No Test262/checkpoint gate was run.
Suggested integrator selections:
`language/expressions/call`, `intl402/NumberFormat`.

Remaining checks are the integrator's quiet cycles/fault/RSS gates and Zoo,
particularly for workloads with frequent medium native allocations or reuse
after the one-second dirty decay. Live compiler scratch is still retained by
its existing bounded owner, independently of freed allocator caches.
