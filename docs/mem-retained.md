# Stream cold lazy-link cache metadata

Branch: `agent/mem-retained`; parent `b836ff46` (owned source transfer).
One deliverable: remove the final large lazy-link serialization buffer.
Wire format and unit cache identity are unchanged.

## Cost and ownership

Cold independent script caching previously allocated one exact-size Vec and
copied guest data plus lazy descriptors into it before writing the cache file.
The page's two bulk copies were 4,459,228 and 931,698 bytes. They coexist with
the original unit and descriptors, and touch fresh destination pages.

The large-unit path now serializes directly into FileStore's atomic temporary
file through an 8 KiB BufWriter. Size counting skips bulk byte contents, and
the existing descriptor limit is checked before encoding into the file. Flush
must succeed before rename. Producer/write/flush errors leave the previous
entry intact and unlink the temporary file. File permissions, eviction and
cache limits retain their existing behavior. No retained buffer or pool is
introduced. Descriptors still have one temporary encoded Vec.

Units with <64 KiB of guest data keep the previous Vec/write sequence, including
allocation order: the streaming buffer is not useful for small records. The
public embedding Vec API remains available and shares the same serializer.
Unit format and descriptor bytes are identical, so no identity bump is needed.

## Measurements

25 alternating before/final pairs, CPU 5 (less busy than CPUs 10/11).
Direct-child wait4 medians; RSS in KiB, time in milliseconds:

| Workload | Minor faults | Peak RSS | User | Sys |
| --- | ---: | ---: | ---: | ---: |
| print(0), before -> final | 1,568 -> 1,566 | 18,536 -> 18,816 | 4.190 -> 4.772 | 4.572 -> 4.474 |
| page, before -> final | 19,993 -> 18,502 | 74,428 -> 68,552 | 152.133 -> 144.618 | 44.935 -> 41.684 |

Page faults -7.46%, peak RSS -7.90%, sys time -7.23%. Small-script RSS +1.51%
while faults are flat; short process user/sys timings remain noisy. Separate
perf-stat medians from the same alternating sequence:

| Workload | User page faults | Instructions | User cycles |
| --- | ---: | ---: | ---: |
| print(0), before -> final | 1,550 -> 1,551 | 46,082,160 -> 46,021,398 | 20,747,515 -> 20,647,200 |
| page, before -> final | 19,317 -> 17,857 | 1,166,868,428 -> 1,170,574,419 | 762,381,393 -> 765,545,117 |

Page cycles +0.42%, instructions +0.32%; print cycles -0.48%, instructions
-0.13%. ELF bytes 88,933,632 -> 88,892,040 (-0.05%). No speedup is established.
Evidence: `target/fault-stream/guarded25-cli.json`, `guarded25.log`,
`measure25.py`, retained `cli-before`/`cli-final`, and `summary-final.log`.
Per-sample runtime caches were removed after collection to bound scratch space;
seed caches and raw resource/perf results remain.

Release CLI, default jemalloc, one compiler/Rayon thread, quick units. Fixed
runtime/engine caches warm; script units cold. The page fixture concatenates
YouTube dom-shim/base/check exactly as e2e.py does. Every stdout is checked.
Measured with direct-child wait4 and separate perf stat processes; CPU affinity
and alternating before/final order are recorded in the local scripts.

Earlier samples on CPUs 10 and 11 overlapped heavy shared-host activity; the
first diagnostic also overlapped one exploratory sample. These are retained
separately and do not establish a cycle regression or improvement. An initial
unguarded implementation allocated a streaming buffer even for print(0);
that version is also retained separately from the final guarded build.

The paired LD_PRELOAD copy diagnostic confirms both bulk metadata copies are
removed (1,088 + 227 observed faults before, zero afterward). Its allocator perturbation makes diagnostic totals unsuitable as
performance measurements. The remaining runtime-side bulk copy is guest data
through Memory::write: 4,459,228 bytes / 1,089 diagnostic faults. Cached restore
also still copies the data out of its serialized record; this change concerns
cold cache writes. Streaming does
not affect the tier0_prepare probe, which does not write link metadata; no
preparation-window improvement is claimed.

## Correctness and next step

The release build and focused legacy-wire/stream/atomic-failure regression
passed. All four focused source-ownership tests passed as a group. Final guarded CLI smoke checks
passed at both thresholds; `git diff --check` and
`scripts/agents.py check --path .` passed.

The extended existing Rust wire regression compares stream bytes against both
the embedding Vec API and legacy nested postcard encoding at 0, 127, 128,
16,383, 16,384 and 1 MiB data lengths. It checks exact limit acceptance,
one-byte-too-small rejection, partial producer failure, prior-entry preservation
and a subsequent successful write. Cold/cached CLI checks cover print and the
page at thresholds inf and 2. No Test262 semantics were changed; lane-check
selections: `built-ins/Function/prototype/toString`, `language/function-code`.

Next candidate is guest-data mapping at link. The independent linker mutates
this payload for per-realm addresses, canonical names and lazy namespaces;
sharing ordinary mutable memory is incorrect. Wasmtime's public Memory API has
no file-image replacement operation: use a supported engine mapping extension
with correct COW/alignment/lifetime semantics, or a different immutable-data
layout. Do not bypass its memory ownership via a raw MAP_FIXED replacement.
GC first touches still require separate attribution; its initial heap capacity
is demand committed, so lowering reserved size alone does not prove savings.
No compiler pool, GC policy, runner, gate, adapter or agent scripts changed.
