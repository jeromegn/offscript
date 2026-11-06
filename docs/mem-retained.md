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

## Loader input

The optimized Linux x86-64 CLI now discards complete file-backed pages of
`.rela.dyn` at main entry. The loader has already applied these dynamic
relocations. Read-only bytes and virtual addresses remain intact, so later
introspection can fault them back in; lazy PLT records are separate. This is
one madvise call, with no allocations or per-script work. Advice failure is a
no-op. Other executable/library paths do not call it. The existing
`FERROSCRIPT_HOST_STARTUP_LAYOUT=0` build opt-out disables it with the linker
placement hints. The glibc requirement remains 2.34; RELR compression was
rejected because it would require 2.36.

## Measurements

Release CLIs, CPU 10, one compiler/Rayon thread, fixed cached runtime and engine
artifacts, private source-cold cache per run. Runtime artifacts were copied and
rekeyed only because their Wasm and serialized formats are identical. Page is
the dom-shim + base source used by `bench/tier0/e2e.py`, with its exact expected
output. Seven alternating baseline/final pairs, direct-child wait4 medians:

| Workload | Peak RSS KiB before -> final | Minor faults before -> final |
| --- | ---: | ---: |
| print(0) | 20,884 -> **18,800** | 1,865 -> **1,575** |
| dom-shim.js | 22,160 -> **20,036** | 1,969 -> **1,656** |
| dom + base page | 130,556 -> **128,448** | 28,399 -> **28,115** |

Page instructions 1,220,269,288 -> 1,220,954,443 (**+0.06%**); user cycles
1,079,653,765 -> 1,048,474,020 (-2.9%). Host activity and the allocator's
one-second decay make page RSS and cycles variable. Integrator quiet
main-relative gates remain outstanding; none were run here.

Isolated metadata five-pair results: print/dom/page faults
1,865/1,967/28,330 -> 1,571/1,656/28,129; peak RSS KiB
20,900/21,968/130,580 -> 20,892/21,856/130,920; page instructions +0.04%.
This primarily improves faults and live anonymous memory. Isolated loader
release: print/dom/page RSS KiB 20,628/21,724/125,984 ->
18,944/19,928/128,384; faults 1,573/1,655/28,099 -> 1,573/1,652/28,096.
The page RSS increase in that first short run did not reproduce in the
seven-pair baseline comparison above; no precise page-RSS speedup is claimed.

## Attribution

Live smaps after `print(0)` in a stopped interpreted `while(true)` script,
without timing/preload instrumentation. Both binaries use the same source.
Copied cache files were fsynced before sampling so file dirtiness is not
mistaken for private COW data. Values are **Rss / Private_Dirty KiB**:

| Group | Base | Metadata | + Loader release |
| --- | ---: | ---: | ---: |
| Host executable text, after startup clustering | 6,712 / 0 | 7,328 / 0 | 7,480 / 0 |
| Host rodata and ELF tables | 3,348 / 0 | 3,396 / 0 | 1,568 / 0 |
| Host data, RELRO and GOT | 1,268 / 1,264 | 1,264 / 1,264 | 1,264 / 1,264 |
| Malloc and writable anonymous mappings | 4,484 / 4,484 | 3,176 / 3,176 | 3,180 / 3,180 |
| Runtime native text | 1,932 / 0 | 1,932 / 0 | 1,932 / 0 |
| Runtime native metadata/data | 1,216 / 76 | 1,216 / 76 | 1,216 / 76 |
| Mapped manifest | 0 / 0 | 372 / 0 | 372 / 0 |
| Engine/entry artifacts | 48 / 0 | 48 / 0 | 48 / 0 |
| Shared libraries | 2,292 / 52 | 2,276 / 52 | 2,276 / 52 |
| Stacks and other mappings | 44 / 28 | 44 / 28 | 44 / 28 |

Anonymous memory falls 1,308 KiB. The manifest's retained mapping is 372 KiB
of a 1,164 KiB file. Host code residency rises with the changed deserializers;
resident pages include fault-around neighbors, not only executed instructions.
The tiny script still instantiates no embedded RegExp/Intl/Temporal engine.
The 48 KiB entry artifact is not evidence of an eager embedded-engine load.

A separate pagemap/ELF-section sample attributes **1,668 KiB** of baseline
residency to `.rela.dyn`, the loader's relocation input. These consumed
pages are now discarded; the remaining host text is the largest group.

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
allocator slack, and host text/rodata. New deserializers increased touched host text; a
small placement refresh is being measured next. Shared library/public
Wasmtime APIs and the library's allocator selection are unchanged.
