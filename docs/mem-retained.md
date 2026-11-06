# Runtime memory attribution and retention

Base: `cc8a8585`, branch `agent/mem-retained`. Three changes: cluster cached
runtime bootstrap code, index canonical names without decoded per-name buffers,
and connect the CLI to its existing compiler-arena release callback.
The tiered lazy identity is v75. No JS layout or serialized manifest change.

## What the 32 MiB floor contains

Evidence: `target/mem-retained/session7/` (uncommitted). The reference library
was rebuilt from cc8a8585; only the diagnostic example records smaps. The
System-allocator preparation fixture warms regex/Intl/Temporal like tier0_prepare:
`PROBE_CONFIG=bowser`, CPU 10, one compiler/Rayon thread. It differs from the CLI.
`strace -f -k` identifies mmap callers outside timing; smaps-breakdown.py keeps
every VMA and sums RSS/Private_Dirty.

The following is the final peak-phase self-smaps snapshot (34,772 KiB,
33.96 MiB in this code/file-cache cohort); values are KiB, not reservations.
The earlier 32 MiB label is not a fixed allocation count. The CLI measured 29,800 KiB at
its final run-phase snapshot, including 11,276 KiB host text, 5,388 KiB runtime
text and 4,164 KiB jemalloc extents. Do not equate these two fixtures.

| Mapping group | RSS KiB | Private_Dirty KiB |
| --- | ---: | ---: |
| binary text | 11,660 | 0 |
| malloc: glibc arenas | 5,092 | 5,092 |
| Wasmtime runtime text | 4,304 | 0 |
| binary rodata | 4,032 | 0 |
| Wasmtime runtime rodata/metadata | 2,848 | 0 |
| shared libraries | 2,232 | 52 |
| Wasmtime shared engine text | 1,828 | 1,236 |
| Wasmtime shared engine rodata/metadata | 676 | 456 |
| binary data/RELRO | 548 | 548 |
| malloc and library bss (mixed VMA) | 540 | 540 |
| Wasm GC heap and metadata | 460 | 460 |
| Wasm linear memories (file image) | 388 | 72 |
| thread stacks | 36 | 36 |
| thread signal stacks | 36 | 36 |
| Wasmtime shell and entry rodata/metadata | 24 | 12 |
| kernel vvar/vdso | 16 | 0 |
| loader, TLS and glibc thread bookkeeping | 12 | 12 |
| shared libraries (anonymous bss) | 12 | 12 |
| malloc: glibc heap | 8 | 8 |
| Wasmtime shell and entry text | 8 | 4 |
| glibc getrandom state | 8 | 8 |
| Wasm linear memories | 4 | 4 |
| Total | 34,772 | 8,588 |

One 540 KiB resident VMA merges a 52 KiB libc BSS range and a 520 KiB
glibc allocation. Its RSS is reported jointly, without inventing a resident
split. Requested Rust heap at this point is 5,173,172 bytes.

Wasm tables share allocator pages: their roughly 34 KiB of element storage is
included in malloc, and cannot be assigned exclusive per-page RSS. The CLI
exports 4,368 slots; its reference tables initially contain zero elements.
The GC heap and metadata commit only about 0.45 MiB for the small probe.
Large GC/linear reservations have zero RSS until touched. Signal stacks were
reserved but had no resident pages in this specimen.

The native artifacts already use immutable file-backed mappings shared across
engines/processes. Their Private_Dirty above includes dirty *file-cache* pages
from cache publication where `Anonymous: 0`; it is not evidence of private code
copies. Anonymous RSS and logical malloc bytes are separate quantities.

## Changes and cost model

**Cached runtime code.** Startup executes a scattered subset of roughly 4,000
functions; Linux's file fault-around brings neighboring code into RSS. A
one-off instrumented bootstrap identified 450 executed functions. Instrumentation
was removed. Runtime construction now groups these definitions, preserving
function keys, symbols, exports, table slots, and relative order within each
group. Other variants/options ignore absent names and keep the general order.
Sorting and its transient set run only when building the shared runtime artifact;
cache hits retain no profile/set and do no sorting. Both encoders use that order.
Runtime RX RSS fell **5,388 -> 1,868 KiB** in same-fixture CLI snapshots, with
unchanged page-rounded native text size (8,268 KiB). This is reduced residency,
not a smaller compiled runtime. Maintain the hints when bootstrap code changes.

**Canonical-name index.** Direct preparation previously decoded all runtime
name bytes into 2,994 owned vectors and a hash table before placing a small
script. The vectors alone requested 155,096 bytes; map capacity was 3,584.
A sorted 47,904-byte descriptor array now searches the manifest's existing hex
bytes, verifies full content after hashing, and preserves last-duplicate wins.
Lookup allocates nothing. Construction reuses a 256-byte stack buffer plus one
short-lived growable buffer for longer names. Mutable/store-name overlays keep
priority; dependency tracking and private source-descriptor placement remain
intact. Once a native view exists, direct preparation reuses its owned map.
The index shares the immutable Manifest, with the existing Lookups lifetime;
there is no new registry or source root. A prior index can retain 47 KiB after
native promotion. Per-mapping snapshots isolated about 300 KiB less
anonymous RSS; final process measurements below include code-layout variation.

**Freed compiler capacity.** The CLI called `run_lazy_program`, passing no
allocator reclaimer. It now supplies the existing backend-specific callback.
For an uncached source >=1 MiB, reclamation runs on the compiler thread after
its first native view has reused available pages, or immediately if that view
already exists. It purges only unused arena pages; live metadata and stores
remain owned. Small scripts/cache hits keep their existing behavior. The
64 MiB warm pool, two-second idle release, and host release API are unchanged.
This changes the CLI; embedders still opt into the existing reclaimer API.

## Focused measurements

Final small-source CLI medians: peak **29,688 -> 25,740 KiB**; instructions
47,843,663 -> 46,932,783; perf faults 1,774 -> 1,663. This is the same
source-cold CLI fixture on each side, distinct from the System helper above.

Paired, source-cold page loads with each binary's shared engines seeded, CPU 10,
three samples; counters and wait4 RSS are separate from smaps diagnostics.
The integrator should repeat these on the merged head under its quiet gates.
Absolute cycles varied substantially between rounds on this shared host; do not
interpret the cycle delta as a precise speedup. Instructions are also below
the supplied 1.231G main reference, within the requested 2% budget.

| Page metric (median of 3) | Reference | Final | Change |
| --- | ---: | ---: | ---: |
| Instructions | 1,216,197,914 | 1,219,357,299 | +0.26% |
| User cycles | 1,393,784,542 | 1,363,163,093 | -2.20% |
| Perf page faults | 26,971 | 27,456 | +1.80% |
| wait4 minor faults | 29,482 | 29,971 | +1.66% |
| wait4 peak RSS KiB | 148,088 | 134,324 | -9.30% |

The initial candidate (layout + index, without allocator callback) peaked at
146,964 KiB versus 147,980 KiB reference. Adding the callback reduced the page
peak by another roughly 13 MiB. The floor is mostly mapped code; the page peak
has a substantial **freed preparation-capacity** component. An attribution run
finished preparation near 108 MiB and grew during execution/native promotion;
GC occupancy was only about 3 MiB. The purge's RSS reduction leaves live data
untouched, establishing that this part is retained malloc capacity. Further
reductions in preparation's working set belong with mem-prep; remaining live
metadata/source/native-view storage and host executable residency remain here.

Rejected paging hints, allocator tuning, manifest-input mapping and cold
annotations failed the RSS/fault tradeoff; none is retained. Host text remains
about 11 MiB, the largest remaining target. Profile execution and placement
before changing paging/compiler policy. Host-wide paging was unchanged.

## Validation and handoff

Four name-index tests pass, including every canonical name against the native
map. The new JS case passes default/unoptimized whole-module modes. Encode-checked
tier 0 passes four cases at threshold 2; independent linking passes four at
infinity with zero native compilations. A fresh-cache encoder selection and the
release CLI threshold-2 case also pass. Diff whitespace and agents.py checks pass.
An initial unfiltered lib invocation was interrupted; these results use explicit
filters. No Test262 run was made.

Suggested integrator Test262 directories: `language/literals/string`,
`built-ins/Object/defineProperty`, `built-ins/Function/prototype/toString`,
`built-ins/Array/prototype/map`. Protected paths are unchanged. The integrator
owns full correctness, cycles/fault/RSS, Zoo and output-size gates.
