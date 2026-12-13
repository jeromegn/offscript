# L0 pressure and local spill

This test uses SlateDB `a1fd9493`, Greff `393d1e33f` and the Offscript local WAL
backend. It compares against SlateDB `75098a82` and Offscript `91a43f200`.
The [configuration guide](unikernel-local-wal.md#local-spill-under-pressure)
describes the local WAL defaults. Greff callers can pass a shared directory
and limit to `CloudDatabaseOptions::set_slate_spill` with
`Some(SlateSpillOptions::new(path, max_bytes))`. The library defaults to
memory-only operation. The current spill path requires a recoverable WAL
and does not support a segment extractor. Tenant scopes use one tree.

## What the tests cover

- A closed gate blocks object uploads while two tenants keep committing to
  a separate WAL. The tests check point reads, descending and recency scans,
  an older snapshot, a tenant-only checkpoint and an iterator held across
  publication. The replay frontier stays fixed until remote publication.
- Another gate blocks the WAL itself. The worker waits for a durability
  notification before creating a local file.
- Tests exhaust the byte budget, file slots and free-space allowance. The
  writer keeps the RAM copy and resumes when remote uploads can proceed.
  An oversized table remembers the failed reservation size for its next
  attempt. Readers that hold a mapping still consume quota.
- A child exits without cleanup during a blocked upload. The test deletes
  the first host's local files and opens a second directory with only the
  original WAL and remote store. Both tenants recover.
- One test fills L0 with compaction disabled. A remote flush waits while
  a WAL-only handoff completes. Another drains through blob packs and L0
  shards. The quiet scheduler test sets a one-hour poll interval to check
  that L0 growth wakes it without waiting for the next tick.
- Offscript fills L0, writes eight 64 KiB ranges and a page on a second
  volume, reads a spilled range, closes for WAL handoff, removes scratch
  and checks both volumes after reopening with the real local Greff peer.

The forced process exit and directory change simulate host loss. They do
not test a real multi-node WAL quorum, a power cut or a regional outage.

Targeted validation passed 1,243 SlateDB tests, 13 Greff tests and 37
regular Offscript storage tests. All five opt-in Offscript storage probes
also passed. The idle timer published after 20.03 seconds. In the retention
probe, GC removed WAL files 1 and 2 after 60.21 seconds and left file 3
at the replay boundary. These timings describe a healthy local store.
The migration probe used two separate local peers. The two-volume spill
recovery test also passed ten consecutive runs.

## Measurements

We alternated execution order between pairs on CPUs 9 through 12.
The 32-thread host had a load average of about 3–4 during the final
SlateDB runs. Treat small differences
and maximum latencies as local samples. The last error-only change to
spill cancellation happened after building the benchmark. It stops the
worker on failed publication during shutdown. No measured run used that path.

### Delayed remote writes

The SlateDB `spill_pressure` example uses a separate in-memory WAL. Tenant
A commits 94 one-MiB batches of 4 KiB pages against a 96 MiB memory budget.
Each run submits tenant B's one-page commit at the same durable sequence.
A reuses the same 256 keys or writes distinct pages with `DISTINCT_PAGES=1`.
The table target is 32 MiB. Object writes have a configured delay of 0 or
900 ms. After B finishes or waits 120 ms, new remote operations return to
normal speed. Existing throttled uploads can still take the full delay.
The test waits for publication and checks that pending spill returns to zero.

The table shows medians from seven pairs using the same binary. Setting
`PUBLICATION_SPILL_DIR` enables spill with a 256 MiB budget.

| Delay (ms) | Pages | B off (µs) | B on (µs) | Spill (MiB) | Peak RSS (MiB) |
| --- | --- | --- | --- | --- | --- |
| 0 | repeat | 77 | 61 | 0.00 | 117.1 → 117.3 |
| 0 | unique | 44 | 31 | 0.00 | 412.0 → 412.2 |
| 900 | repeat | 818782 | 10695 | 1.03 | 120.7 → 122.7 |
| 900 | unique | 886354 | 65394 | 33.08 | 411.8 → 446.3 |

We also ran 28 healthy checks for each page pattern and 28 for the scoped
scheduler. Each of the 84 checks used a fresh directory path. None began
a spill attempt or created the directory. With a shorter grace period, an
earlier version created scratch space in four of 22 distinct-page runs.
The final code waits another 15 ms after the soft grace period ends or
the urgent threshold trips. It also stops local encoding when an upload
finishes. This trades some latency under sustained pressure for fewer
unnecessary local writes. A sufficiently slow healthy store can still
trigger spill.

The in-memory stores retain the WAL and uploaded data in the test process.
Mapped pages and concurrent upload buffers can raise peak RSS even when
the next write can proceed. The admission threshold bounds estimated
unflushed work. It does not bound RSS.

### Compaction scheduling

The `tenant_publication` example streams 1,024 durable 64 KiB batches,
with 16 one-page writes from a second tenant. In scoped mode, those 16
writes also initiate tenant checkpoints. The stress configuration uses
one compaction worker, a 1 MiB table target, an 8 MiB memory budget and
an eight-file cap. The new build uses `PUBLICATION_TRIGGER=6` and a spill
directory. `PUBLICATION_POLL_MS` selects the polling interval. Offscript
uses a trigger of 12 and a cap of 20.

These are medians of 11 runs. The maximum column takes the slowest write
in each run and reports the median of those maxima.

| Poll (ms) | Checkpoints | Elapsed (ms) | p50 (µs) | p99 (µs) | Maximum (µs) |
| --- | --- | --- | --- | --- | --- |
| 5 | none | 55.0 → 56.1 | 48 → 48 | 132 → 140 | 224 → 225 |
| 5 | scoped | 56.6 → 56.7 | 49 → 49 | 132 → 142 | 245 → 258 |
| 50 | none | 361.4 → 55.9 | 49 → 48 | 149 → 137 | 45,535 → 242 |
| 50 | scoped | 361.6 → 55.9 | 48 → 48 | 148 → 134 | 45,438 → 262 |

All 88 scheduling runs wrote 1,041 WAL files totalling 67,833,392 bytes.
The new build produced zero spill bytes throughout. Starting compaction
earlier can create more objects. With 50 ms polling and no checkpoints,
the median compacted-directory count grew from 92 to 116 files and the
byte count rose from 4.93 to 5.37 MB. This inventory includes obsolete
objects. GC was off and the test sampled before closing or waiting for
all compaction to finish. It cannot predict steady-state storage cost.
The [follow-up measurements](unikernel-compaction-cost.md) count upload
bytes through the last eligible compaction and isolate memory pressure.

To isolate spill from scheduling, we also ran 25 pairs per mode with the
same new binary, the same six-file trigger and 5 ms polling. Toggling only
spill gave 50 µs median writes in all four cases. Without checkpoints the
p99 changed from 143 to 144 µs. With checkpoints it went from 142 to
144 µs. Peak RSS medians differed by less than 0.1 MiB in both cases.

### Local WAL commits

The ignored Offscript `measure_volume_commits` test uses one synced Greff
peer. It performs 16 rounds per workload and checks the resulting pages.
The eight-writer case waits for eight concurrent volume commits per round.
The table covers 30 pairs, including 20 extra pairs after two slower
single-writer rounds in the first ten. The first three measured columns
give the median across runs. The last column includes the slowest
individual round of all 30 runs.

| Writers | Bytes each | WAL bytes | Median (ms) | Run max (ms) | Worst (ms) |
| --- | --- | --- | --- | --- | --- |
| 1 | 512 | 2005 → 2005 | 5.739 → 5.756 | 5.992 → 5.976 | 36.760 → 9.718 |
| 1 | 4096 | 1917 → 1917 | 5.721 → 5.734 | 5.945 → 5.985 | 9.688 → 10.018 |
| 1 | 65536 | 7018 → 7018 | 5.757 → 5.782 | 6.003 → 6.010 | 9.688 → 8.241 |
| 8 | 4096 | 10040 → 10040.5 | 5.748 → 5.779 | 5.984 → 5.983 | 9.606 → 8.291 |

Every workload produced 16 WAL records. Across these four workloads,
the largest absolute change in median commit latency was 0.54%.
These short runs cannot rule out small tail effects.

GNU `size` measured 341,972 additional bytes of text in the Offscript
unit-test executable (0.26%). This includes the new test. It does not
measure the release CLI. The SlateDB publication example grew by 299,771
text bytes, including its new instrumentation.
