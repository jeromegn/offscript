# Retained manifest and native metadata

Base: `c7db7777`, branch `agent/mem-retained`. Evidence and measurement scripts
are in `target/mem-retained/session10/` (uncommitted). This replaces the previous
session's handoff; its CLI allocator policy remains in effect.

## Metadata change and cost

Unix runtime loads borrow entity declarations and hex name bytes from the
verified, immutable cache mapping. Each slice owns an Arc and byte range, so
clones, cross-thread reads, cache replacement and eviction preserve its bytes.
Postcard validates UTF-8 once; lookup does no decoding, copying or allocation.
After decoding the structural fields, Linux discards the mapping's resident
pages; later reads fault in the strings they actually use. The owned decoder
remains the fallback off Unix and when mmap fails. The public manifest's
`name_bytes` is now an immutable text wrapper that dereferences to `str`;
construction from a String uses `.into()`.

Wasmtime deserialization stores string-to-Atom lookup as sorted four-byte
Atoms instead of an eager hash table. Core module exports retain declaration
order in packed entries with a sorted u32 lookup index. Mutable compilation
pools/maps keep hash lookup. Insertion into a deserialized collection builds
its hash map once, fallibly, before replacing the compact index. Existing
string insertion needs no materialization. Duplicate decoding retains the
previous first-string / last-export-value behavior. Clones preserve Atom IDs
and independent ownership. Both serialized formats are unchanged, including
old native-cache compatibility; no runtime or unit version changed.

Costs: immutable lookups become binary searches; decoding sorts small indexes.
Strings in Wasmtime still have individual owned boxes. Manifest structural
vectors, tables and native-only fields remain owned. The mapping retains its
full virtual range, but unused pages are reclaimable. This adds no unbounded
cache: indexes belong to their existing manifest/module and die with it.

## Measurements

Release CLIs, CPU 10, one compiler/Rayon thread, fixed cached runtime and engine
artifacts, private source-cold cache per run. Runtime artifacts were copied and
rekeyed only because their Wasm and serialized formats are identical. Page is
the dom-shim + base source used by `bench/tier0/e2e.py`, with its exact expected
output. Five alternating pairs, direct-child wait4 medians:

| Workload | Peak RSS KiB before -> metadata | Minor faults before -> metadata |
| --- | ---: | ---: |
| print(0) | 20,900 -> 20,892 | 1,865 -> 1,571 |
| dom-shim.js | 21,968 -> 21,856 | 1,967 -> 1,656 |
| dom + base page | 130,580 -> 130,920 | 28,330 -> 28,129 |

Page perf medians: instructions 1,220,385,187 -> 1,220,857,570 (**+0.04%**),
user cycles 935,311,120 -> 944,071,043 (+0.94%). This is evidence of lower faults
and live anonymous memory, not a reliable total peak-RSS win. Host activity
and the allocator's one-second decay make page RSS and cycles variable.
The integrator owns quiet main-relative gates; none were run here.

## Attribution

Live smaps after `print(0)` in a stopped interpreted `while(true)` script,
without timing/preload instrumentation. Both binaries use the same source.
Copied cache files were fsynced before sampling so file dirtiness is not
mistaken for private COW data. Values are **Rss / Private_Dirty KiB**:

| Group | Base | Metadata |
| --- | ---: | ---: |
| Host executable text, after startup clustering | 6,712 / 0 | 7,328 / 0 |
| Host rodata and ELF tables | 3,348 / 0 | 3,396 / 0 |
| Host data, RELRO and GOT | 1,268 / 1,264 | 1,264 / 1,264 |
| Malloc and writable anonymous mappings | 4,484 / 4,484 | 3,176 / 3,176 |
| Runtime native text | 1,932 / 0 | 1,932 / 0 |
| Runtime native metadata/data | 1,216 / 76 | 1,216 / 76 |
| Mapped manifest | 0 / 0 | 372 / 0 |
| Engine/entry artifacts | 48 / 0 | 48 / 0 |
| Shared libraries | 2,292 / 52 | 2,276 / 52 |
| Stacks and other mappings | 44 / 28 | 44 / 28 |

Anonymous memory falls 1,308 KiB. The manifest's retained mapping is 372 KiB
of a 1,164 KiB file. Host code residency rises with the changed deserializers;
resident pages include fault-around neighbors, not only executed instructions.
The tiny script still instantiates no embedded RegExp/Intl/Temporal engine.
The 48 KiB entry artifact is not evidence of an eager embedded-engine load.

A separate pagemap/ELF-section sample attributes **1,668 KiB** of baseline
residency to `.rela.dyn`, the loader's relocation input. This is the next
movable item. RELR compression would raise the glibc requirement from 2.34 to
2.36, so it is not a compatible default.

## Validation and handoff

Three focused Rust tests pass (`--lib -- compact_metadata_`): pool roundtrip,
lookup/mutation/clone/deduplication; export ordering/replacement/deduplication;
and manifest cloning across threads, file replacement and eviction. Release
CLI exact-output checks pass for `tier0-deferred-name-integrity`,
`tier0-linked-units`, `intl-number-format`, `temporal-zoned` at threshold 2,
and deferred-name integrity with whole-module compilation. Every measured
page produces the expected result. No Test262 selection was run locally.
Integrator selections: `language/expressions/call`, `language/expressions/new`,
`intl402/NumberFormat`.

Remaining costs: native manifest fields, Wasmtime strings/type/instance data,
allocator slack, and host text/rodata. The next experiment discards the ELF
loader's already-consumed relocation input without changing mapped bytes or
raising the loader requirement. Shared library/public Wasmtime APIs and the
library's allocator selection are unchanged.
