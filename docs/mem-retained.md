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
placement hints. These clean pages remain in the global file cache: this
reduces process PTE residency, not global file-cache capacity. The glibc
requirement remains 2.34; RELR compression would require 2.36.

A follow-up print/dom page-fault profile adds 85 startup placement hints for
new deserializers and neighbors. Missing hints retain ordinary linking order.
It removes about 0.8 MiB of extra touched host text introduced by the changed
instantiations, with no runtime dispatch or per-operation work.

## Measurements

Release CLIs, CPU 10, one compiler/Rayon thread, fixed cached runtime and engine
artifacts, private source-cold cache per run. Runtime artifacts were copied and
rekeyed only because their Wasm and serialized formats are identical. Page is
the dom-shim + base source used by `bench/tier0/e2e.py`, with its exact expected
output. Seven alternating baseline/final pairs, direct-child wait4 medians:

| Workload | Peak RSS KiB before -> final | Minor faults before -> final |
| --- | ---: | ---: |
| print(0) | 20,908 -> **18,584** | 1,863 -> **1,563** |
| dom-shim.js | 22,120 -> **19,224** | 1,970 -> **1,639** |
| dom + base page | 130,532 -> **128,504** | 28,356 -> **28,083** |

Page instructions 1,220,214,673 -> 1,221,021,984 (**+0.07%**). CPU 10
cycles were noisy, including +15.8% versus the intermediate loader binary.
A quieter CPU 9 repeat (nine rounds, rotating/reversed order) gives:
instructions 1,220,143,958 -> 1,220,941,919 (+0.07%); cycles
897,582,761 -> 884,161,399 (-1.5%); user-mode page faults
27,364 -> 27,463 (+0.36%). Final versus loader-only cycles are +0.66% there.
The official e2e.py three-run check gives RSS 130,640 -> 128,200 KiB and
page faults 27,416 -> 27,421. Its sequential CPU 10 cycle result rose 15.7%;
this did not reproduce in the quieter rotated comparison. Host activity and
one-second allocator decay remain sources of noise. Integrator quiet gates
are outstanding; none were run here.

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

| Group | Base | Final |
| --- | ---: | ---: |
| Host executable text, after startup clustering | 6,712 / 0 | 6,672 / 0 |
| Host rodata and ELF tables | 3,348 / 0 | 1,784 / 0 |
| Host data, RELRO and GOT | 1,268 / 1,264 | 1,268 / 1,264 |
| Malloc and writable anonymous mappings | 4,484 / 4,484 | 3,180 / 3,180 |
| Runtime native text | 1,932 / 0 | 1,932 / 0 |
| Runtime native metadata/data | 1,216 / 76 | 1,216 / 76 |
| Mapped manifest | 0 / 0 | 384 / 0 |
| Engine/entry artifacts | 48 / 0 | 48 / 0 |
| Shared libraries | 2,292 / 52 | 2,288 / 52 |
| Stacks and other mappings | 44 / 28 | 44 / 28 |

Anonymous memory falls 1,304 KiB. The retained manifest mapping is 384 KiB
of a 1,164 KiB file. Before the placement refresh, new deserializers raised
host text to 7,328-7,480 KiB. Resident pages include fault-around neighbors,
not only executed instructions. The release CLI is 88,001,240 bytes versus
87,823,784 (+0.20%); runtime/unit formats are unchanged. Generated unit
Wasm is byte-identical for print, dom-shim and page in the paired caches.
The tiny script still instantiates no embedded RegExp/Intl/Temporal engine.
The 48 KiB entry artifact is not evidence of an eager embedded-engine load.

A separate pagemap/ELF-section sample attributes **1,668 KiB** of baseline
residency to `.rela.dyn`, the loader's relocation input. These consumed
pages are now discarded; the remaining host text is the largest group.

## Validation and handoff

Three focused Rust tests pass (`--lib -- compact_metadata_`): pool roundtrip,
lookup/mutation/clone/deduplication; export ordering/replacement/deduplication;
and manifest cloning across threads, file replacement and eviction. The
owned/compact native-name equivalence test also passes. Release
CLI exact-output checks pass for `tier0-deferred-name-integrity`,
`tier0-linked-units`, `intl-number-format`, `temporal-zoned` at threshold 2,
and deferred-name integrity with whole-module compilation. Every measured
page produces the expected result, including the official e2e check. No
Test262 selection was run locally. An initial unfiltered lib invocation was
stopped; no full-lib result is claimed. Focused results are the checks above.
Diff whitespace and `scripts/agents.py check --path .` pass.
Integrator selections: `language/expressions/call`, `language/expressions/new`,
`intl402/NumberFormat`.

Remaining costs: native manifest fields, Wasmtime strings/type/instance data,
allocator slack, and host text/rodata. Host text is now the largest group;
profile its residual scattered pages before a larger layout change. Further
native-metadata borrowing can address only part of the remaining 3.1 MiB
anonymous group. Shared library/public Wasmtime APIs and library allocator
selection are unchanged. Keep the integrator's quiet cycles/fault/RSS and Zoo
checks, particularly for mutation-heavy Wasmtime metadata users.
