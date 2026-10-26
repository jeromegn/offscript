# HTTP memory measurements

`ferroscript serve app.js --memory-details` and
`ferroscript-http --memory-details app.js` enable
`GET /__ferroscript/diagnostics/memory`. The endpoint is opt-in because it exposes
virtual addresses. It samples workers between dispatches, executes no guest code,
and does not collect garbage or reset the idle-reclamation clock. One snapshot
can be pending at a time, including timed-out work still queued to a worker.

Each Wasm worker reports:

- GC base and logical capacity, occupied allocation-space bytes (live **plus**
  uncollected garbage), and active/reserve semi-space ranges.
- Collection count, total/maximum collection duration, occupancy reclaimed,
  historical last/peak post-collection occupancy, successful growth count,
  bytes grown and growth time. Counters start after worker initialization;
  timings cover successful events, with root tracing included in GC time and
  prerequisite GC excluded from growth time. Enabling counters does not
  instrument each allocation.
- Linear-memory address and logical size; input/output packet buffer lengths
  and retained capacities; cumulative host-created guest input-array bytes.

The report includes host request-table lengths/capacities and the existing
activity/copy/idle-reclamation metrics. QuickJS reports its memory-used and
malloc sizes, object/property/shape/string/atom/function/bytecode sizes and
counts via its own diagnostic API, without requesting GC. These are engine
allocation statistics, not RSS. Some subcategories overlap and should not be
summed to obtain a total.

## External resident-page sampling

On Linux, `scripts/http_memory.py` brackets `/proc/<pid>/pagemap` and `smaps`
reads with worker snapshots. It retries if guest memory moves or grows. It
reports unavailable data if it cannot obtain stable ranges in three attempts.
GC may switch active/reserve spaces during a scan: total-heap residency remains
valid, but separate semi-space residency is omitted for that worker.

The resident partition contains guest GC, guest linear data, compiled Wasm
code/data, native executable code/data, other files and host anonymous pages.
Guest ranges take precedence over their backing file: initial linear-memory
pages backed by the compiled module are counted as guest data once. The compiled
memfd's cached backing outside process RSS is reported separately, deduplicating
clean file aliases and excluding private COW pages from the overlap calculation.

Also recorded: RSS, PSS, private/shared clean/dirty pages, anonymous pages, swap,
page tables, minor/major faults, thread count, logical mappings and inaccessible
virtual reservations. The latter are address space, not committed RAM. The
pagemap partition sums to its own observed RSS. The separately read smaps total
can differ under traffic; `rss_scan_delta_bytes` exposes this drift. These
successive observations are not an atomic process snapshot, and neither RSS
nor RSS-plus-file-cache is a count of unique physical pages. PSS is provided for
shared-page accounting. Zero-RSS VMAs can gain pages after the smaps read.

On supported Linux kernels, a read-only `PAGEMAP_SCAN` filters shared zero-page
entries: they can be present in page tables without contributing to process
RSS. `zero_page_filter` records support and excluded bytes. If unavailable,
present-PTE counts may overestimate residency; kernel smaps RSS/PSS remain the
authoritative process totals. The ioctl sets no write-protection flags. This
distinction was material in the mimalloc lazy-purge experiment.

## Running profiles

```sh
python3 scripts/profile-http-memory-matrix.py \
  --output target/http-memory-details/run --rounds 2 --seconds 5 \
  --oha /path/to/oha --deno /path/to/deno
```

This runs empty-response, products, stats, JSON, gateway and 1 MiB proxy cases,
with 32/128 clients where applicable, for both Wasm and QuickJS. Each case gets
its own server, two workers and reusable HTTP connections. Wasm compilation
runs in a separate process which exits before runtime sampling. The initial
heap is 2 MiB **per worker** and can grow. Reports include initial, warm, load,
drained and idle snapshots. Only after those snapshots does the driver force a
collection and census to measure retained objects. That census does not describe
the live set at peak concurrency. Numeric type IDs are local to the engine;
named types require the separate allocation-instrumented build/run.

`--memory-details` also enables this sampler in `bench-http-gateway.py`,
`bench-http-workloads.py` and `bench-http-heaps.py`. Sampling and event timers
perturb scheduling, especially QuickJS's heap walk: these are diagnostic runs,
not a replacement for timing runs with the flag omitted.

The matrix estimates aligned guest allocation churn from the change in occupied
bytes plus occupancy reclaimed by completed collections. This includes object
headers and alignment; it is not payload size or RSS. Host input-array bytes are
a subset, not an additional total. Exceptional allocations rolled back before
GC are not captured by this occupancy calculation.

For Rust allocation statistics, build a **separate** HTTP binary with
`--features http-quickjs,http-memory-diagnostics`. Its snapshots additionally
report live/peak Rust-requested bytes and allocation/free/reallocation counts.
This changes allocation cost; compare it as an instrumented profile. It excludes
C allocations, mmap memory, allocator bookkeeping, fragmentation and freed
allocator caches. The residual host anonymous category also includes thread
stacks and Wasmtime metadata; it cannot be called "host live allocations" or
attributed entirely to Wasmtime.

## Measured results

The [complete workload report](memory-details-results.md) includes all 63 profiles,
per-workload residency, GC timing/churn, live-object censuses, allocator figures,
compiled sizes, compiler/runtime separation and allocation-site breakdowns.

[Native allocation tracing and idle reclamation](host-memory-reclamation.md)
adds current malloc stack traces and a controlled glibc `malloc_trim(0)` probe.

[Native allocators and Wasmtime memory controls](allocator-comparison.md) adds
glibc/mimalloc v3/jemalloc comparisons, allocator-native statistics, Linux
`LazyFree` accounting, and executable GC limit/page-release probes.
