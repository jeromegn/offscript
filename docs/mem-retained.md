# Private startup floor: packed native names

## Scope and attribution

Merged `test262/trunk`, then reverted `48136728` as requested in `5af88e77`.
The original remains reachable at `parked/engine-weak-cache`; engine cache roots,
sequential-realm reuse, and the probe's deliberate four-engine warmup are intact.
This change is default library behavior, with no embedder flags or probe changes.

Before choosing the change, a scratch glibc allocation observer recorded live
requested sizes, high-water size buckets, and backtraces for large allocations.
A separate parent sampled `/proc/PID/smaps_rollup`, saving peak smaps; preload
observers saved smaps at JSON output and after main/compiler-thread shutdown.
These observers are excluded from all performance samples. Scratch source,
raw profiles and recipes are in `target/private-floor/`.

Cache artifacts are warmed and fsynced before privacy attribution. Otherwise
newly written, read-only mapped cache files can appear as Private_Dirty before
writeback: a first trial counted ~17 MiB, including ~11 MiB of these file pages.
This is not evidence of anonymous/COW memory. No fsync is added to the library.

The before-build print snapshot has approximately 2.5 MiB of anonymous glibc
arena pages, 1.49 MiB of owned runtime image, 0.45 MiB guest GC, 0.63 MiB host
RELRO/COW, and ~0.4 MiB of stacks/other private pages. At shutdown the image and
guest allocations disappear; the arena still has ~2.5 MiB resident. Requested
live allocations fall from ~3.6 MiB at JSON output to ~0.77 MiB after shutdown.

Thus peak RSS minus exit RSS does not identify temporary private bytes.
Sampled private peaks are roughly 5.5–5.8 MiB, not a measured 10 MiB temporary
private heap. Sampling can miss short-lived direct mappings; the synchronous
malloc histogram independently bounds requested glibc allocations, not mappings.
The ~3.4 MiB shutdown private floor includes substantial free arena capacity.

## Change and cost model

Every cached native module previously decoded its interned names into separate
Box<str> allocations and a 16-byte-per-name vector, plus its sorted atom index.
Deserialization now appends UTF-8 to one immutable string, stores usize end
offsets, and retains the existing sorted index. Loading the large runtime pool
avoids thousands of small allocations and the arena holes they leave behind.

Atom order, duplicate-decoder behavior, Unicode/empty names, serialization bytes,
and mutable insertion remain compatible. Insertions build the mutable hash
index only when necessary; it borrows stable packed text and stable new boxes.
The map drops before either string owner. Compact clones copy their compact
storage; mutable clones re-intern into independent ownership. Debug output and
serialization visit both old packed names and later inserted names.

Ownership lasts exactly as long as the existing module pool. There is no new
cache, root, process policy, or retention limit. New compilation keeps the
existing boxed-name path; cached modules take the packed path. Serialized
native/unit formats do not change, so no units cache identity bump is needed.

Streaming blob growth can reallocate/copy, and freezing can shrink it. This
trades fewer allocation calls for slightly greater requested-byte traffic;
less allocation traffic is not claimed. The owned Runtime.wasm image remains
required by the existing public mutable Vec API.

## Measurements

Five samples per binary/source, private-dirty KiB (median of sampled peak and
JSON snapshot, taking their maximum; shutdown is a separate later snapshot):

| Probe workload | Peak before → after | Shutdown before → after |
| --- | ---: | ---: |
| print(0) | 5,628 → 5,500 | 3,540 → 3,264 |
| base.js | 34,664 → 34,532 | 19,932 → 19,652 |
| typescript.js | 58,880 → 58,752 | bimodal 15–33 MiB; no stable delta |

Print shutdown private memory falls **276 KiB / 7.8%**. The prior pass found
272 KiB; startup sampled-peak reduction varies (128–328 KiB), while the JSON
snapshot reduction repeats at 124 KiB. Base shutdown reduction repeats at
280–288 KiB; the large-script sampled-peak reductions are only 128–132 KiB.
Default CLI print samples show private peak 3,900 → 3,820 KiB and shutdown
3,348 → 3,268 KiB (80 KiB lower). The larger probe gain comes from glibc's
freed small-allocation capacity; the CLI already uses jemalloc reclamation.

At print JSON output, the synchronous heap histogram records requested live /
peak bytes 3,776,787 / 3,784,772 → 3,731,654 / 3,739,639. Calls fall
26,408 → 20,768 (−21.4%). Requested-byte traffic rises 5,230,797 → 5,550,192
(+6.1%, including realloc requests, not proof of bytes physically copied).
Shutdown live bytes are effectively unchanged, ~0.77 MiB, corroborating
that much of the resident improvement is freed capacity rather than live data.

15 interleaved `rss-measure.py` repetitions, least RSS KiB / median user+sys ms:
print 31,144 / 19.3 → 34,252 / 18.6; base 61,272 / 167.6 → 63,748 / 160.0;
TS 86,196 / 277.5 → 87,780 / 282.7. RSS minima move in the opposite direction
to private-dirty memory and vary in repeats; do not infer a resident-total win.

Final seven-run `vs-quickjs.py`, peak MiB / wall seconds:

| Workload | Supplied main | Candidate | QuickJS-NG in candidate run |
| --- | ---: | ---: | ---: |
| print preparation | 34.1 / .013 | 34.1 / .015 | 3.5 / .002 |
| base preparation | 63.5 / .129 | 63.0 / .140 | 34.9 / .163 |
| TS preparation | 86.4 / .209 | 86.3 / .229 | 66.2 / .235 |
| CLI page | 63.9 / .166 | 65.9 / .165 | 35.1 / .164 |

Three `prepare-measure.py` Bowser total windows, matched before → after:
base instructions 923,374,386 → 923,329,990; TS 1,388,622,419 → 1,388,720,112
(both <0.01%). Cycles 497,106,878 → 498,097,449 and 842,865,034 → 843,699,373;
window faults 7,365 → 7,219 and 12,323 → 12,341. Startup is excluded by this
window; no frontend algorithm win is claimed. Wasm remains 285,282 / 355,904
bytes and native entry text 4,096 bytes. Probe ELF shrinks 4,912 bytes; CLI ELF
grows 224 bytes (<0.001%).

All runs use CPU 14 under `/data/ferro-agents/tools/.measure-cpu-14.lock`, with
one compiler/Rayon thread. Release-equivalent matched before/after builds use
`target/bowser-floor-current/build.sh` through `agent-cargo.sh`; compilation is
excluded from runtime metrics. Supplied-main comparison is explicitly pinned to
`/data/ferro-agents/probes/*-main-92eb6800`. Its differences include merged work;
only the matched pair attributes this patch.

The 25 MiB peak-RSS / 2 MiB private-dirty target remains unmet. Total RSS and
clocks vary on this host; no broad RSS or speed win is claimed. Anonymous/COW
measurements and allocator capacities must remain separate from file residency.

## Validation and handoff

The focused root-library test `native_string_pool_packed_storage` passes. It
covers pristine/mutated clones, source-owner drop, round-trip byte compatibility,
Unicode, embedded NUL, empty names/pools, invalid atom lookup, duplicate decoding,
and insertion growth. An initial fixture mistakenly encoded an array (a
postcard tuple), fixed to a Vec sequence. An accidentally unfiltered invocation
also passed the other 443 library tests; the corrected invocation runs one test.

Test262: 250/250 variants pass at both ordinary and optimized settings:
`built-ins/Function/prototype/toString` and `built-ins/RegExp/prototype/test`.
The filtered independently linked corpus passes for `unicode-identifiers` and
`function-name-characters` at threshold 2. The optimized Test262 selection also
passes again on the final rebuilt binary.
`git diff --check` and `scripts/agents.py check --path .` pass. No checkpoint
gates, full JS corpora, full Test262, or perf gate were requested/run.

Remaining risks/costs: extra branch/slice lookup for packed names; temporary blob
growth; glibc arena fragmentation; fixed RELRO; retained runtime manifest and
native-module metadata; the probe's owned runtime image and mandatory warmup.
Main's native engine roots are preserved. Larger-script shutdown capacity is
allocator-dependent and noisy; it is not a live-object census.

Next: profile which surviving startup allocations pin glibc's free arena pages,
and compact their ownership without changing optional-engine lifetimes. Large
anonymous capacity after preparation warrants separate allocator/phase-boundary
work, measured against sequential browser realms before any default trimming.
