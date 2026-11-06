# Page preparation retention

Branch `agent/mem-retained`, based on `02e591da`. First win: `f15b7b33`;
following commit reclaims the oversize arena. Evidence is under
`target/mem-retained/session12/` (uncommitted). Unit/runtime formats unchanged.

## Cost and changes

A large tier 0 CLI preparation deferred its allocator release until the first
native compiler view. Freed preparation pages therefore overlapped runtime
startup and that view's construction (the page reaches it through Function).
The callback also purged only the current thread's ordinary jemalloc arena.
The separate oversize arena retained 68 MiB of dirty capacity after execution.
This was bounded allocator decay, not live JavaScript data or an unbounded leak.

For an uncached tier 0 source of at least 1 MiB with a host release callback:
release idle scratch and call the callback once the unit owns its link data,
then preserve the existing callback after native-view construction. The CLI
now supplies `native_allocator::release_all_unused_memory`, using jemalloc's
public all-arena purge sentinel, including oversize extents. Existing
`release_unused_memory` keeps its thread-only semantics. Other embedders must
explicitly choose the process-wide API; library allocation policy is unchanged.
Small scripts and cache hits keep their paths. Live scratch, source, metadata,
GC objects and buffers on other threads are not freed by a purge.

There are no additional allocations or representations on the execution path;
the all-arena control uses a constant C string. Source/descriptors remain
shared/owned as before. Transport is already dropped after linking and before
guest execution. GC policy is unchanged: it is a small part of this workload.
Existing 64 MiB scratch caps, two-second expiry and explicit release remain.

## Focused measurements

Release CLI, CPU 9, one compiler/Rayon thread, fixed runtime/engine artifacts
cached, script units cold. Same concatenated dom + base + check fixture as
`bench/tier0/e2e.py`; this is one prepared script, not Bowser's independent
per-script worker lifecycle. Exact output checked on every measured run.
Seven alternating triples, direct-child wait4 medians:

| Workload | Peak RSS KiB baseline / early / final | Minor faults baseline / early / final |
| --- | ---: | ---: |
| print(0) | 18,616 / 18,552 / 18,652 | 1,567 / 1,569 / 1,570 |
| dom-shim.js | 19,636 / 19,804 / 19,744 | 1,650 / 1,653 / 1,651 |
| dom + base page | 115,432 / 105,052 / 93,108 | 24,776 / 25,438 / 25,429 |

Final page peak is **19.34% lower**, direct-child faults **2.64% higher**.
Perf medians, baseline -> final: instructions 1,249,880,223 -> 1,247,113,929
(-0.22%); cycles 905,428,710 -> 867,405,021 (-4.2%, shared-host noise applies);
user faults 24,097 -> 24,764 (+2.77%). A previous five-pair comparison gave
115,152 -> 92,928 KiB, faults 24,787 -> 25,510, instructions unchanged and
cycles +0.94%. Thus no precise cycle improvement is claimed.

The first commit's five-pair result: page 115,604 -> 104,644 KiB; faults
24,760 -> 25,440; instructions unchanged. Its print/dom peaks were
18,308/19,584 -> 18,408/19,488 KiB, faults 1,569/1,648 -> 1,565/1,646.

Uninstrumented final binary: 88,917,944 bytes vs baseline 88,833,192 (+0.095%).
The default release executable was restored after diagnostic builds and is
byte-identical to the measured `cli-final` (SHA256 starts c7efcf0fb27e7e8ce230).

## Physical attribution and lifetime

Normal-build smaps at final guest completion, Store/modules still live:

| Group | Resident KiB |
| --- | ---: |
| Host executable text, rodata, RELRO and BSS | 27,552 |
| Wasm native code/module mappings, including 8 KiB dynamic code | 9,504 |
| Shared runtime manifest | 1,024 |
| Unique exported linear memories | 6,444 |
| Wasm GC heap | 4,096 |
| Other native allocations, system libraries, stacks and bookkeeping | 18,496 |
| Total | 67,116 |

Baseline guest completion was ~103 MiB (64 MiB anon + 39 MiB file); final is
~65.5 MiB (27 MiB anon + 38 MiB file). Final after Store teardown but before
caller module handles drop: ~55.5 MiB. A diagnostic destructor captures both
binaries after the run returns, before exit: three alternating pairs give
87,164 -> 49,104 KiB RSS and 56,084 -> 17,816 KiB Anonymous. The same tiny
preload captures both; these are separate diagnostics, not benchmark results.

Final peak (~91 MiB) occurs before execution, during preparation; native-view
construction and execution stay below it. Preparation internals remain with
mem-prep/prep-wall. GC is 4 MiB resident / 3.28 MiB allocated, with four minor
collections and no heap growth. Exported table slots total 4,514 (includes
aliases); table storage is not the multi-megabyte gap. Module mappings are
mostly the fixed shared runtime/engines, not script-specific native code.

Before linking: transport has 1,585,035 Wasm bytes, 4,702,928 data bytes and
538,840 name bytes. Source + compact descriptors account for ~4.1 MB; shared
context-map overhead is excluded. Transport drops before execution; source
is required for lazy emission, promotion and reflection. No catalog/AST is
owned by the built unit. Cached compiler views and bounded source/program
registries survive the page; they are distinct from idle parse scratch.

## Heap accounting and diagnostic limits

Opt-in load timings now report jemalloc allocated/active/resident/metadata
when built with `--features tikv-jemalloc-sys/stats`. Normal builds have no
allocator counters. Instrumented binaries are not used for performance data.
At guest completion both builds have ~15 MB live jemalloc allocations; after
Store/caller teardown both have ~10.1 MB live and ~11.6 MB active. Live data
is essentially unchanged. Post-teardown oversize dirty capacity falls from
17,408 pages (68 MiB) to zero. Total allocator mapped + retained virtual
capacity stays exactly 132,644,864 bytes; purge moves extents to decommitted
retention, rather than unmapping address space. It does not bound virtual
address reservations or reclaim live caches.

Smaps is the physical RSS authority; allocator resident/dirty estimates can
include untouched pages. Load diagnostics now sum all VMAs within a memory's
range and avoid duplicate memory exports: the old base-VMA lookup reported
under 1 MiB linear residency, missing grown anonymous segments. A partially
overlapping resident VMA reports unknown, rather than counting neighbors.
FERROSCRIPT_LOAD_SMAPS_DIR also captures native-view/reclamation boundaries
and Store teardown. Diagnostics do not run in performance measurements.

## Validation and next step

Focused linked tier 0 corpus: tier0-linked-units and
tier0-deferred-name-integrity at threshold 2, both optimization settings pass.
Encode-checked final CLI runs of those fixtures and lazy-recovery-reflection
pass at thresholds 2 and inf. Reflection is padded beyond 1 MiB to exercise
the actual callback while checking Unicode source, aliases and promotion.
An initial misplaced filter ran unrelated ignored probes: six lacked their
required env inputs and one requires a dynamic compiler. The corrected
focused invocation passes. Whitespace and `agents.py check --path .` pass.

Integrator Test262 selections: built-ins/Function/prototype/toString and
language/function-code. No runner, adapter, gates or agent scripts changed.
Risk: a process-wide purge can increase future allocation faults on other
threads; the CLI chooses it at completed large preparations, while embedders
retain an explicit choice. Local fault increases remain below 5%.
Next: reduce preparation peak in its owning lanes; Boa removal can reduce
host text/native metadata. Do not tighten the GC heap to target allocator
retention. Independent-script worker idle release needs its own host evidence.
