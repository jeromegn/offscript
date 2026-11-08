# Private preparation memory: image ownership and allocator reclamation

Baseline: `4061a54f` after merging `test262/trunk`. Scratch evidence and matched
binaries are in `target/private-capacity/`. No probe phases, optional-engine
warming, script contents, engine configuration or counters were removed.

## Attribution before changing policy

A warmed Bowser probe's print(0) output checkpoint has 5,456 KiB private dirty.
`mallinfo2` reports 2,223.7 KiB live arena allocation, 268.3 KiB free arena
capacity, and 1,676 KiB malloc mappings. The owned runtime image accounts for
1,528 KiB of those mappings (1,560,861 requested bytes). Explicit `malloc_trim`
saves no resident pages here. At shutdown, private dirty is 3,224 KiB, arena live
allocation is 875.2 KiB, and free arena capacity is 1,492.8 KiB. Trimming lowers
private dirty to 2,268 KiB: **956 KiB was reclaimable freed capacity**.

These are different accounting systems: free malloc bytes need not occupy whole
resident pages, and mallinfo live includes allocator rounding and cached small
blocks. Private dirty also includes guest GC, thread stacks, allocator metadata,
and private COW/RELRO pages. The earlier mapping attribution puts guest GC around
460 KiB and file-mapping COW around 748 KiB. Those are not allocator slack.
Read-only cache files were warmed and fsynced before all private-memory runs.

Base.js has a larger free-capacity cost: at output, private dirty is 34,484 KiB,
with 7,405 KiB arena live, 9,387 KiB arena free and 11,736 KiB malloc mappings.
Trimming reclaims 4,992 KiB. After three seconds idle, the existing pool expiry
alone leaves 33,980 KiB private dirty; trimming still reclaims 4,996 KiB.

## Changes and cost model

* The Bowser preparation example uses the existing `RuntimePreparation` library
  API to load native code and compile scripts. It no longer materializes the
  public mutable `Runtime.wasm` Vec or clones that Vec for the native loader.
  The optional entry-template helper accepts only the manifest it actually uses;
  its other example caller was updated too. Old `units::runtime` ownership and
  mutation compatibility remain intact. Bowser must use this metadata API to
  receive the image saving; its legacy owned API cannot silently change type.
* Independent-script snapshot preparation trims unused glibc pages after the
  complete unit or error returns from the compiler. This runs once per public
  script preparation, including the layout-aware path, not per function/batch.
  The bounded live reuse pool is preserved. There is no extra source conversion,
  allocation, serialization, retained root or new cache.
* The existing two-second idle reaper trims glibc once after an expired batch,
  outside registry and scratch locks. Explicit `release_preparation_memory`
  also trims after dropping scratch. Its active leases remain independently
  owned. Expiry reports whether it did work to avoid repeated idle trimming.

`release_system_unused_memory` is Linux/glibc-only and calls `malloc_trim(0)`.
It works in system-allocator embedders even when the crate's jemalloc feature
is enabled: only the executable selects Rust's global allocator. It does not
change mallopt policy or reclaim live allocations. Other platforms return false.
Jemalloc pages are unaffected; the CLI keeps its existing one-second background
decay and preparation purge callbacks. Stock jemalloc omits its optional stats
feature, so the existing load-timing mallctl accounting returns no CLI figures;
no CLI allocator split or policy improvement is claimed. A glibc trim can briefly
contend with other allocating threads; timing and concurrent semantics need the
integrator's normal gates. No runtime format/cache identity changes are needed.

## Private-memory results

| Checkpoint, KiB private dirty | Before | After |
| --- | ---: | ---: |
| print(0), live output | 5,456 | 3,908 |
| print(0), shutdown | 3,224 | 3,204 |
| print(0), shutdown plus diagnostic trim | 2,268 | 2,248 |
| base.js, live output, three-second-hold runs | 34,492 | 29,828 |
| base.js, after three seconds idle | 33,980 | 27,848 |

After print(0), mallinfo arena live is 2,224.6 KiB, free is 139.4 KiB, and malloc
mappings are 148 KiB. The 1,528 KiB runtime mapping is gone. A synchronous malloc-size histogram gives requested live/peak bytes
3,690,295 / 3,698,280 -> 2,129,265 / 2,137,250 (42.2% lower requested peak).
Traffic falls 5,510,050 -> 3,948,165 bytes; calls 20,767 -> 20,761. At shutdown,
requested live is effectively unchanged: 760,068 -> 759,732 bytes. This validates
image ownership, not a reduction in native-module metadata. After base idle, arena live
is 6,642.9 KiB, free capacity 10,553.1 KiB, and mappings 9,692 KiB. A second trim
saves no pages: the remaining free bytes are not wholly reclaimable pages.

The metadata-only intermediate build alone lowers print output to 3,904 KiB.
Its base output is 32,956 KiB and idle is 27,392 KiB. Thus image removal explains
the small-script saving; reclamation explains the additional large-script saving.
Allocation placement varies slightly across builds; these checkpoints are not
claimed as sampled startup private peaks. Shutdown frees more objects after the
last library boundary; automatic process-exit reclamation is not claimed.

## Whole-process measurements

Nine interleaved warmed runs, CPU 15 under its host-wide measurement lock;
release-equivalent thin-LTO builds via `scripts/agent-cargo.sh`, one compiler and
Rayon thread. Peak RSS is least-of-nine; CPU is median user + system time.

| Probe workload | Before RSS KiB | After RSS KiB | Before CPU ms | After CPU ms |
| --- | ---: | ---: | ---: | ---: |
| print(0) | 33,964 | 30,396 | 22.46 | 21.21 |
| base.js | 63,156 | 53,540 | 215.67 | 219.15 |
| typescript.js | 87,316 | 79,820 | 265.28 | 260.38 |

A second interleaved nine-run batch on CPU 14 gives peak RSS KiB print
31,472 -> 30,320, base 61,324 -> 56,200, TS 85,220 -> 80,492. Median CPU ms
is 15.03 -> 14.69, 142.58 -> 140.89, 238.48 -> 239.16. Large-script RSS
savings reproduce; the small-script total-RSS movement remains noisy. An earlier
CPU 14 attempt used a relative cache path, recompiled every runtime, and is
excluded. The harness requires an absolute work/cache path.

Seven-run `vs-quickjs.py` repeat: candidate RSS MiB / wall seconds is print
30.5 / .020, base 55.7 / .153, TS 79.1 / .282, CLI page 65.1 / .179. QuickJS-NG
in the same run is 3.5 / .003, 34.9 / .171, 66.2 / .355, and 35.1 / .267.
The earlier supplied-main run gives 32.9 / .021, 62.1 / .209, 85.1 / .315, and
64.5 / .243. Supplied main includes other changes. Timing changes between batches are large;
use matched,
interleaved comparisons for attribution. No CLI memory or speed win is claimed.

Five Bowser preparation-counter samples have median instructions base
919,476,016 -> 919,523,561 and TS 1,382,699,926 -> 1,382,673,453 (<0.01%).
A seven-sample CPU 14 repeat gives Bowser cycles base
529,221,099 -> 526,679,458 and TS 927,749,456 -> 912,311,556, with medians
122.77 -> 122.64 ms and 212.03 -> 211.11 ms. The first batch's TS slowdown
does not reproduce. Compilation is excluded from all
runtime results. Probe ELF grows 3,088 bytes (0.005%); CLI shrinks 512 bytes. Small RSS movements alone are not evidence of a memory win;
private accounting establishes the removed image, and large-script RSS repeats
check reclamation independently.

## Validation and next step

All 16 pool/expiry/reuse tests and four snapshot ownership/metadata/error tests
pass. The metadata handle's concurrent owned/metadata ordering and execution test also
passes (one test, 2.48 s). Unit builds
use agent-cargo; already-built focused tests also run under the shared unit-slot
lock, taskset and 8 GiB systemd limit when the build-slot queue stalls.
Test262 passes 90/90 variants at both ordinary and optimized settings in
`built-ins/RegExp/prototype/test`.
No checkpoint gates, full corpus, full integration suite or full Test262 runs.
For lane-check, select `built-ins/RegExp/prototype/test`.

The 25 MiB peak-RSS / 2 MiB private-dirty target remains unmet. Remaining live
costs include manifest String/Vec fields, native-module metadata, VMContext,
guest GC, and fragmented allocator pages. A caller that drops realms and then
calls `target::release_preparation_memory` can reclaim newly freed capacity;
trimming cannot reclaim live runtime metadata. Next attribute allocations after
that realm-drop boundary before attempting more per-entity trimming.
