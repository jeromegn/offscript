# Startup reuse and preparation faults

Branch `agent/mem-retained`, merged `30302a5f`; session 13 evidence lives in
`target/mem-retained/session13/` (uncommitted). Unit/runtime formats unchanged.

## Startup reserve

Session 12 purged every jemalloc arena immediately after a large preparation.
Runtime startup then faulted freed pages back in. The CLI now routes buffers
above 512 KiB (previously 4 MiB) to the separate oversize arena, purges other
arenas at the preparation boundary, and keeps the compiler thread's ordinary
arena available for startup. This reuses small/medium allocations rather than
retaining the largest temporary buffers. The existing post-native-view callback
still purges all arenas.

The reserve has an explicit 64 MiB dirty-page cap. Basic jemalloc page counters
work without its optional detailed statistics feature. If accounting fails or
exceeds the cap, fall back to a complete purge. Small thread caches remain
bounded by the existing 4 KiB allocation cutoff. The CLI retains its one-second
background decay; compiler scratch retains its independent 64 MiB cap,
two-second expiry, and explicit release. There is no new buffer pool or source
copy. Purging never releases live allocations. Process-wide controls remain
an explicit host choice.

`run_lazy_program_with_reclaimers` allows separate preparation/native-view
callbacks. Existing `run_lazy_program_with_reclaimer` keeps its behavior by
passing the same callback twice. Other embedding APIs and allocators retain
their policies. A startup placement hint covers the new host entry point.

## Focused page results

Release CLI, CPU 10, one compiler/Rayon thread, fixed runtime/engine artifacts
cached, script units cold. Same concatenated dom/base/check fixture used by
`bench/tier0/e2e.py`. Exact output checked each run; direct-child wait4.
Seven alternating pairs, session-12 baseline -> bounded reserve:

| Workload | Peak RSS KiB | Minor faults |
| --- | ---: | ---: |
| print(0) | 18,652 -> 18,800 | 1,567 -> 1,570 |
| dom-shim.js | 19,828 -> 20,040 | 1,649 -> 1,652 |
| page | 92,724 -> 90,968 | 25,421 -> 24,291 |

Page faults fall 4.45%, peak falls 1.89%. A five-pair repeat after updating the
placement hint gives page 92,784 -> 90,972 KiB and 25,653 -> 24,287 faults.
Its print/dom changes are +224/+284 KiB and +2/+2 faults. These small fixed-cost
increases are disclosed; they are under 1.5% RSS and 0.2% faults. Compared with
session 12's recorded page peak of 93,108 KiB, the result is lower, and faults
are below the pre-session-12 value of 24,776.

Seven-pair page instructions: 1,247,071,601 -> 1,247,006,182 (-0.005%). Cycles
1,039,035,936 -> 920,743,247; shared-host noise prevents claiming that cycle
improvement. Five-pair instructions also remain essentially unchanged.
A rejected experiment delayed the entire purge until after linking: peak
93,332 -> 103,196 KiB and faults 25,497 -> 25,686. It is not retained.

## TypeScript attribution

The release preparation probe has neither the CLI linker placement hints nor
its ELF relocation-page discard. Neither can cause this probe's regression.
Three-pair process measurements reproduce it: before (`a71575b5`) -> merged
head gives CLI 35,537 -> 36,405 faults and Bowser 35,156 -> 36,335, with peaks
about 124,000 KiB and little change. Windowed total faults
are 26,750 -> 28,047 (+4.85%). Instructions are effectively unchanged.
Most extra faults occur in catalog construction and setup, not parsing.

Reverting only compact Wasmtime indexes does not remove the regression
(CLI 36,489 versus head 36,404). Switching only the manifest decoder back to
owned storage does: CLI 35,545, Bowser 35,085 faults. The mapped loader avoids
a large short-lived heap buffer, changing glibc's adaptive allocation/reuse
behavior. With a diagnostic fixed 1 MiB glibc mmap threshold, head instead
has fewer faults than before (CLI 36,179 versus 36,737). No glibc setting or
allocator-priming allocation is added to production.

## Retire emission-only catalog tables

Direct preparation now moves only functions, captures, classes, private names
and names into `PlacementCatalog`. It summarizes dynamic/with scope state once.
Bindings, scope binding lists, scopes and construction indexes die before setup
allocates output. The move adds no copied table or cache. A separate placement
type makes accidental later use of retired binding tables a compile error.
Deferred plans already own their layouts; native compilation reparses source.

Three-pair TypeScript process medians, merged head -> placement:
CLI faults 36,417 -> 35,486; Bowser 36,323 -> 35,445. Before (`a71575b5`)
was 35,588/35,101 in the same run. Peak stays around 124,000 KiB; no peak
improvement is claimed. The windowed total improves 28,046 -> 27,176 faults,
but remains above before's 26,360. Instructions rise about 0.3%, principally
from moving deallocation into the catalog phase rather than later setup.
Five-pair page repeat, startup-reserve-only -> placement: peak 90,840 ->
90,384 KiB, faults 24,291 -> 24,110. Print/dom peaks +312/+404 KiB and faults
+4/+2 in that repeat; fixed-text placement remains a small remaining cost.

## Validation and next step

Encode-checked release CLI: tier0-linked-units, tier0-deferred-name-integrity,
and lazy-recovery-reflection pass at thresholds 2 and inf. Reflection is padded
above 1 MiB and exercises the callbacks, Unicode source, aliases and promotion.
All five direct-placement Rust tests pass, including packed-data equivalence,
script completion and interpreted/native linking. No runner, adapter, gates,
agent scripts or campaign ledgers changed.
Integrator Test262 selections: built-ins/Function/prototype/toString and
language/function-code.

Next: avoid duplicate capture-ancestor records during catalog construction,
and refresh placement of newly introduced cold-load code if beneficial. Remaining
costs include live descriptors/source, the fixed runtime/native compiler view,
and memory reservations; this policy bounds dirty reuse, not virtual mappings.
