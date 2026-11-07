# First nursery in already touched pages

Branch: `agent/mem-retained`; parent `38c6087a` (merged `test262/trunk`).
One deliverable: reduce the generational collector's first promotion faults.

## Change and cost

An empty heap now starts its first nursery at `ALIGN`, using the existing
nursery-size limit. Previously it started at the top of the heap, and its
first minor collection copied survivors into fresh pages below it.

With no old objects or promotion room below the initial nursery, the existing
full collector handles its first collection. It compacts survivors into pages
already touched, reclaims dead objects, updates roots and aliases, handles
externref sentinels and rebuilds the crossing map. Subsequent nurseries use the
original placement and minor/full selection. Heap growth while that initial
nursery contains objects still follows the existing growth fallback. Detach
resets the bump pointer, so a reused empty heap gets the same initial placement.

There is one placement branch per nursery reset, no new pool, cache, guest
layout or wire format. Small scripts that never collect allocate no new side
tables. The first full collection does allocate/retain its ordinary live bitmap
and forwarding table (about 24 KiB for a full 1 MiB initial nursery), and does
more metadata work than a minor collection. Old-space large allocations fall
back to the initial nursery until the first collection. GC scheduling changes;
subsequent collection policy constants are unchanged.

## Focused checks

- New Rust unit: `host::mark_compact_collector::generational_first_nursery_compacts_in_touched_pages`:
  64 KiB / 8 MiB heaps, initial and later placement, mutation and aliases across
  repeated collections.
- Existing `generational_keeps_young_objects_stored_into_old_ones` passed:
  automatic collections, heap growth, structs/arrays, old-to-young barriers,
  large arrays, roots and externref destruction.
- Existing `tests/js/gc-compaction.js` passed with both unoptimized and default
  compiler options: interleaved garbage, cycles, Map/WeakMap keys and WeakRefs.
- `git diff --check` and `scripts/agents.py check --path .` passed.

Integrator Test262 selections: `built-ins/WeakRef`,
`built-ins/FinalizationRegistry`. No Test262 run or checkpoint gate was run here.

## Measurements and limits

25 alternating pairs, CPU 5, agent `test262` profile, default jemalloc,
main `38c6087a` versus the change. One compiler/Rayon thread, quick units,
fixed runtime/engine caches warm and script units cold. Page fixture is the
YouTube dom-shim/base/check concatenation. Every stdout is checked.
Direct-child wait4 medians; RSS in KiB and times in milliseconds:

| Workload | Process minor faults | Peak RSS | User | Sys |
| --- | ---: | ---: | ---: | ---: |
| print(0), before -> after | 2,018 -> 2,021 | 32,876 -> 32,884 | 5.575 -> 5.661 | 5.774 -> 5.810 |
| page, before -> after | 17,524 -> 17,560 | 78,896 -> 78,584 | 173.911 -> 176.253 | 35.896 -> 40.949 |

Separate perf-stat process medians: page user-mode faults **16,990 -> 16,905**
(-0.50%), instructions **1,846,617,265 -> 1,851,839,395** (+0.28%), user cycles
**903,670,375 -> 905,974,117** (+0.25%). Print user-mode faults 2,003 -> 2,006;
instructions -0.003%, cycles -0.065%. ELF bytes 116,223,192 -> 116,223,768
(+576). No generated guest layout/code change is expected.

The runtime-path reduction is established; a whole-process fault or speed win
is not. Process fault ranges overlap (page 17,509–17,799 before,
17,414–17,758 after). Sys medians are higher, with overlapping ranges
27.929–44.805 / 27.844–53.643 ms. An earlier seven-pair run also had overlapping
process results and noisier cycles; retain the 25-pair result without claiming
quiet-host timing precision. These are not release-profile gate measurements.

Fresh leaf-symbol attribution (`perf record -e page-faults:u -c 1`, zero lost
samples): page GC faults **563 -> 371**, all page faults **17,011 -> 16,923**.
This avoids relying on unavailable frame-pointer call stacks in the ordinary
agent build. A separate diagnostic trace reports first-collection promoted
bytes **760,424 -> 0**, final GC residency **4,194,304 -> 3,842,048 bytes**,
with four collections in both cases (four minors -> one full plus three minors).
Traced live occupancy is identical after each corresponding collection.

Evidence: `target/fault-bootstrap/{repeat25-cli.json,measure25.log,measure.py}`,
`attribute-{before,final}-{page,print}.{data,txt}`, `trace-{before,final}.log`,
focused test logs, and retained `cli-before` / `cli-final`. Measurements use
wait4 as the RSS tool does; the preparation-only probe is unaffected by this
execution change and was not measured.

Remaining costs: later nursery promotion, newly allocated guest objects, guest
unit data copies and preparation allocations. Guest-data mapping needs a
supported engine image API with COW, alignment, lifetime and per-realm mutation
isolation; raw MAP_FIXED replacement would violate memory ownership. Broader
nursery sizing/placement changes require workload evidence beyond this session.
