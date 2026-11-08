# Private memory after a realm outlives preparation-pool expiry

Merged `test262/trunk`; parked `ed967ffe` as `parked/engine-weak-roots`
and reverted it in `368ed24f`. Optional engines and fixed entry templates
again keep strong process-lifetime roots. No engine/template release or reload
is introduced here.

## Attribution

Release Bowser-config probe, Linux/glibc, runtime/native caches warmed, CPU 14
under the host measurement lock. A preload diagnostic reads `mallinfo2` and
`/proc/self/smaps` at output, holds the live realm for three seconds (so the
preparation pools expire), then samples destruction and another three-second
idle interval. A final diagnostic `malloc_trim(0)` identifies reclaimable pages.
Holds and diagnostic trims are excluded from all performance measurements.
Raw files and scripts: `target/private-resident/`.

| Private dirty, KiB | Matched control | Candidate |
| --- | ---: | ---: |
| print(0), live output | 3,848 | 3,848 |
| print(0), live after pool expiry | 3,844 | 3,848 |
| print(0), just after teardown | 3,140 | 3,144 |
| print(0), after teardown + idle | 3,140 | 2,172 |
| print(0), after additional diagnostic trim | 2,176 | 2,172 |
| base.js, live output | 33,064 | 33,560 |
| base.js, live after pool expiry | 27,560 | 27,864 |
| base.js, just after teardown | 14,720 | 15,024 |
| base.js, after teardown + idle | 14,720 | 8,396 |
| base.js, after additional diagnostic trim | 8,276 | 8,396 |

The same logical allocations remain: this is reclamation of freed pages,
not lower live allocation. Small-script live output contains about 2,242 KiB
live malloc arena chunks, 266 KiB free arena capacity, 148 KiB other malloc
mappings and **zero owned runtime image bytes**. At teardown the control has
877 KiB live chunks and 1,507 KiB free arena capacity. Only 964 KiB of that
capacity is demonstrably resident and reclaimable; the rest includes fragments
and nonresident space. After trimming, about 2.13 MiB private dirty remains.
Malloc logical sizes cannot be summed directly with resident pages. Remaining
resident memory also includes guest GC memory, stacks, allocator metadata and
file-mapping COW pages; those were not independently reattributed this session.

Base teardown retains a 2,662,400-byte malloc mapping and about 877 KiB live
arena chunks. The control's diagnostic trim reclaims 6,444 KiB resident; the
candidate automatically reclaims 6,628 KiB in its own layout. Remaining free
arena capacity is 15.4/16.0 MiB respectively, much of it fragmented/nonresident.

A fresh malloc-size histogram for warmed print(0) reports 2,148,214 live bytes
and 2,156,199 peak bytes (20,766 calls; 3,961,948 bytes total traffic).
Its largest peak allocations are Instance/VMContext (155,692 B), packed native
module names (150,826 B), function locations (71,344 B), module metadata
(66,432 B), function types (65,168 B), manifest index (64,720 B) and Wasm
subtypes (56,448 B). This is an instrumented malloc peak, not a resident-memory
peak or an attribution of all directly mapped memory. There is no large
transient malloc spike in this warmed run. The remaining live allocations need
representation/ownership changes rather than another unconditional trim.

## Change and cost

Previously the worker trimmed when preparation pools expired. If the realm
survived that expiry, its later teardown freed metadata/source/guest bookkeeping
without waking the worker. The allocator retained those pages indefinitely.
Dynamic State destruction now schedules one coalesced two-second deadline on
the existing worker. Later realm destruction or preparation returns postpone
that cleanup. The trim runs outside registry/scratch locks. Explicit pressure
release clears the outstanding deadline and releases immediately.

The teardown path adds one timestamp and one existing registry mutex operation;
no allocations, copies, conversions, extra workers, per-realm jobs or retained
realm roots. Bookkeeping is one process-wide optional timestamp. Engines,
compiled entry templates, live guest data and live source handles stay resident.
This uses glibc's existing trim operation; the CLI's jemalloc policy is unchanged.
A native-only host which never created preparation pools creates no idle worker.
No public API, runtime/cache format or cache identity change.

## Validation and measurements

Main probe/CLI symlinks resolved to `52039e5e`. Release builds use
`scripts/agent-cargo.sh rustc --release`; compilation is excluded.
Seven interleaved `tools/rss-measure.py` process runs, CPU 14, main/candidate:

| Bowser workload | Peak RSS KiB (least) | CPU ms (median user + sys) |
| --- | ---: | ---: |
| print(0) | 31,812 / 32,016 | 13.12 / 14.28 |
| base.js | 61,420 / 61,824 | 141.53 / 139.60 |
| typescript.js | 85,800 / 86,036 | 224.57 / 227.33 |

These small RSS differences are below host noise; no peak win is claimed.
Seven matched before/after `prepare-measure.py` samples (Bowser total window):
base instructions 895.553M / 895.597M, cycles 516.517M / 519.964M;
TS instructions 1,351.707M / 1,351.652M, cycles 868.616M / 861.466M
(all medians). There is no established runtime speed change.

Final seven-run `tools/vs-quickjs.py`, candidate / QuickJS-NG:

| Workload | Wall seconds | Peak RSS MiB |
| --- | ---: | ---: |
| print(0) | .012 / .002 | 30.1 / 3.5 |
| base.js prepare | .126 / .154 | 58.9 / 34.9 |
| TS prepare | .228 / .266 | 82.3 / 66.2 |
| CLI page | .156 / .171 | 64.6 / 35.1 |

A nine-pair interleaved CLI page repeat against main, fixed caches warm and
script units cold: wall medians .1651 / .1616 s; CPU 162.78 / 161.63 ms;
RSS least 65,436 / 65,980 KiB; faults 11,711 / 11,712. No page regression
is established. Raw numbers differ between batches on this busy host.
Use absolute cache/work paths with rss-measure.py; private runtime directories
must be mode 0700. Cold-cache diagnostic trials were discarded.

Final release rebuilds reproduce 2,172 KiB print idle private dirty and
8,084 KiB base idle private dirty (no further diagnostic-trim saving).
Probe ELF growth is 34,344 bytes (0.055%); CLI grows 52,408 bytes (0.061%).

All 20 preparation pool/reuse/expiry unit tests pass, as does the focused
`unreferenced_dynamic_units_are_released` unit test and the single
`tier0-eval-release` JS regression. Test262 passes 90/90 selected variants at
ordinary and optimized settings. For lane-check/merge-queue selection:
`built-ins/RegExp/prototype/test`. No checkpoint gates, full corpora or full
Test262 runs were performed. `scripts/agents.py check --path .` and
`git diff --check` pass.

## Limits and next step

This improves private memory **after realm teardown and idle**. It does not
lower the live-realm floor or temporary startup peak. The 25 MiB peak and
2 MiB private-dirty targets remain unmet; do not present this as achieving them.
Continuous active navigation can postpone reclamation intentionally. The final
allocator trim can fault freed pages back in on a later navigation; there is no
engine/template recompilation or reload. It runs after idle rather than inside
preparation, avoiding the previously rejected synchronous trim policy.

Next: the 2.54 MiB base source mapping survives realm teardown, while warmed
small-script malloc is dominated by native module metadata and VMContext.
Attribute that source's ownership before changing its lifetime: portable
artifacts still require Function.prototype.toString. A mapped representation of
immutable native module metadata is a larger live-memory lead than field packing;
the allocation sizes above support investigating it, not a proven saving.
