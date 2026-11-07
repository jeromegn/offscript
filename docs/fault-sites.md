# Fault sites: base preparation and CLI page

Attribution at `48679800` (merge of `test262/trunk`), 2026-11-06.
Release builds, CPU 10, one compiler/Rayon thread, quick units. Runtime and
fixed engines cached; script units cold. The page is e2e.py's concatenated
dom-shim/base/check fixture, executed with `run --tiered`.

`perf record -e page-faults:u -c 1 --call-graph fp --user-callchains` resolves
callers with `RUSTFLAGS='-C force-frame-pointers=yes'` builds made through
`scripts/agent-cargo.sh rustc --release`. **`--user-callchains` is necessary**:
without it, this host refuses callchain collection at paranoid=2. DWARF
collection succeeded but could not unwind most Rust callers; discard those
captures. Frame-pointer captures below have no lost records or empty stacks.
These are attribution runs, not performance comparisons: instrumentation and
frame pointers change code layout and allocation reuse.

The complete per-path tables, including every low-count tail, are retained in
this worktree's `target/fault-sites/fp-{base-window,base-process,print-process,
cli-page-process,cli-print-process}.tsv`. Raw `.data` and `.stacks` and the
`attribute.py`, `stack-summary.py` reproduction scripts are beside them.
Each TSV row has owner, faults, faulted-page bytes, and its caller path.
The compact tables below abbreviate generic arguments and combine related
caller variants; raw stacks retain the complete call chain.

## All faults accounted for

| Capture | mem-prep | prep-wall | mem-retained | Total |
| --- | ---: | ---: | ---: | ---: |
| base, acknowledged `total` window | 9,668 | 6,241 | 1,930 | 17,839 |
| base, process | 9,746 | 6,227 | 4,822 | 20,795 |
| print(0), probe process | | | | 2,341 |
| page, CLI process | 9,525 | 3,105 | 8,945 | 21,575 |
| print(0), CLI process | | | | 1,553 |

Ownership in the raw TSV is a symbol-based first pass: `direct::prepare`'s
name set belongs to mem-prep, and `compile_lazy_unit`'s data map belongs to
prep-wall, even where the automated table calls them prep-wall/mem-retained.
Guest GC and execution are assigned to mem-retained. These captures are
separate processes; subtracting their counts is not a phase measurement.

## Base preparation: important paths

Bytes here mean **faults × 4,096**, not allocation sizes or unique resident
bytes. A page fault can touch code, source, or destination, and a reused page
can fault again. Allocation/copy sizes are separately measured below.

| Path (leaf ← callers), total window | Faults | Faulted bytes | Owner |
| --- | ---: | ---: | --- |
| memmove ← link_script_unit_with_lazy / Memory::write | 1,102 | 4,513,792 | mem-retained |
| memmove ← direct::emit (placement growth inlined) | 934 | 3,825,664 | prep-wall |
| memmove ← WatModule::append_packed ← add_raw_data ← emit | 930 | 3,809,280 | prep-wall |
| memmove ← WatModule::add_raw_data ← emit | 618 | 2,531,328 | prep-wall |
| materialize_summary ← preparse_general_function_body | 595 | 2,437,120 | mem-prep |
| FunctionCatalog::build_inner ← build_with_preparsed | 575 | 2,355,200 | mem-prep |
| function_catalog::oxc::Build::function | 300 | 1,228,800 | mem-prep |
| reserve_rehash u32→PreparedBody ← Functions::retain | 286 | 1,171,456 | prep-wall |
| HashMap<Vec<u8>,usize>::insert ← place_data | 255 | 1,044,480 | prep-wall |
| reserve_rehash &str set ← direct::prepare | 254 | 1,040,384 | mem-prep |
| memmove ← parse_statement_list_item | 241 | 987,136 | mem-prep |
| memmove ← ScopeSummary Vec growth ← materialize_summary | 221 | 905,216 | mem-prep |
| memmove ← parse_function | 220 | 901,120 | mem-prep |
| Ident→SymbolId map insert ← create_symbol_with_binding | 206 | 843,776 | mem-prep |
| memmove ← append_packed ← recipes::Direct::finish | 153 | 626,688 | prep-wall |
| sysmalloc ← Emitter::static_member ← chain_value ← call | 121 | 495,616 | prep-wall |
| sysmalloc ← Emitter::static_member ← chain_value ← expr | 118 | 483,328 | prep-wall |
| sysmalloc ← hash capacity ← Emitter::name_index | 89 | 364,544 | prep-wall |
| sysmalloc ← Functions::visit_function | 78 | 319,488 | prep-wall |
| sysmalloc ← static_member ← chain_value ← static_member | 59 | 241,664 | prep-wall |
| sysmalloc ← emit_body ← visit_function | 58 | 237,568 | prep-wall |
| sysmalloc ← ClassTableBuilder::declare_class_body | 56 | 229,376 | mem-prep |

The window has 6,322 memmove-leaf faults, 1,271 sysmalloc-family faults,
and 1,334 reserve_rehash-leaf faults. The complete TSV splits their respective
142, 136, and 22 caller groups. Rehash faults occurring inside malloc/memmove
are in those leaf groups instead; these are not inclusive stack totals.

## Page and fixed floor

| Path, CLI page process | Faults | Faulted bytes | Owner |
| --- | ---: | ---: | --- |
| memmove ← link_script_unit_with_lazy (guest data copy) | 1,238 | 5,070,848 | mem-retained |
| memmove ← MetadataBytes ← outer LazyScriptUnit::link_metadata | 1,236 | 5,062,656 | mem-retained |
| memmove ← inner ScriptUnit metadata serialization | 1,106 | 4,530,176 | mem-retained |
| memmove ← outer metadata serialization/growth | 243 | 995,328 | mem-retained |
| memmove ← host::run_lazy_program_with_reclaimers | 653 | 2,674,688 | mem-retained |
| guest GC minor collection | 559 | 2,289,664 | mem-retained |
| ELF relocation ← dl_main | 352 | 1,441,792 | mem-retained |
| reserve_rehash &str set ← direct::prepare | 256 | 1,048,576 | mem-prep |
| data-map insert ← compile_lazy_unit | 256 | 1,048,576 | prep-wall |

Page totals: 8,575 memmove-family faults (259 caller groups), 1,272
reserve_rehash-leaf faults (35 groups), only 2 sysmalloc-family faults.
Jemalloc services the Rust heap here, so glibc sysmalloc is almost absent.

Probe print(0): runtime image copy is 366 faults/1,499,136 page bytes;
ELF relocation is 168/688,128; guest GC minor collection 84/344,064;
Module::from_parts allocation 61/249,856; function-reference initialization
55/225,280; type-registry allocation 50/204,800. The probe deliberately
materializes its public mutable Runtime.wasm Vec; the CLI uses metadata-only
views. Base's probe source clone outside `total` accounts for another 652
faults/2,670,592 page bytes. The gate probe was not changed.

## Requested bytes, independently checked

An optional LD_PRELOAD diagnostic wraps malloc/realloc/calloc and ≥4 KiB
memcpy/memmove/memset, reads thread minor faults around each operation, and
records backtraces only for faulting calls. It changes allocation reuse, so
its counts must not be substituted for perf or wait4 results. Source:
`target/fault-sites/copies.c`; decoded paths: `probe-copies.tsv` and
`cli-warm-copies.tsv`. It corroborates these callers:

| Path | Requested/copied bytes across faulting operations | Diagnostic faults | Owner |
| --- | ---: | ---: | --- |
| base packed-data reallocations, 4 operations | 9,413,700 | 1,088 | prep-wall |
| base placement reallocations, 3 operations | 7,449,984 | 909 | prep-wall |
| base source clone, one copy | 2,658,706 | 649 | probe, unchanged |
| base guest data copy | 4,445,712 | 1,086 | mem-retained |
| runtime image copy | 1,502,770 | 366 | mem-retained |
| page guest data copy | 4,459,228 | 1,089 | mem-retained |
| page source snapshot copy | 2,668,373 | 653 | mem-retained |
| page outer metadata payload copies | 5,989,275 | 232 | mem-retained |
| page name-index zeroing | 617,536 | 151 | mem-retained |

## Allocators and next cuts

* CLI: `src/main.rs` selects `src/cli/allocator.rs`'s global NativeAllocator.
  Default Linux builds use tikv jemalloc 0.7, with one-second dirty decay,
  4 KiB tcache max, 512 KiB oversize arena threshold, and explicit startup/
  post-view purge boundaries. Without the feature it selects System/glibc.
* tier0_prepare: no global_allocator declaration. Linking Ferroscript with
  default features does **not** select jemalloc. Rust System/glibc owns the
  probe heap; Wasmtime also directly maps memory/code.
* Bowser: its Cargo.toml disables Ferroscript default features. No app global
  allocator is declared in src/ or crates/ in the read-only checkout. It uses
  Rust System (glibc on this Linux host), plus Wasmtime mappings. The library
  never installs its allocator in an embedding application.

Thus the gate's allocator matches this Linux Bowser build, but not the CLI.
Running the gate under CLI jemalloc would change faults and reclamation:
large growth can copy rather than glibc mremap, while dirty-page reuse can
avoid later faults. No numeric conversion factor is justified by these
workloads. Compare equal executable/allocator configurations for each win.

The lazy metadata change now eliminates the inner multi-megabyte metadata Vec
and reserves the final link buffer once, preserving the byte-identical cache
format. Recovered three-pair CLI page medians: process faults 22,251 -> 21,052;
peak RSS 83,196 -> 78,148 KiB; sys CPU 45.987 -> 38.913 ms. See
[mem-retained.md](mem-retained.md) for methodology, unchanged probe coverage
and remaining costs. The required guest data copy and public mutable runtime
Vec remain; zero-copy guest linking needs a separate memory-ownership design.

## Owned-source cut and fresh attribution

After `541552f9`, the CLI now transfers its owned large tier-0 source into
LazyScriptSnapshot; compact snapshots share their request with the reflection
registry. Small/native-only scripts retain the previous startup registration
order. Borrowed APIs, wire formats, registry bounds and oversized-capacity
fallbacks are unchanged. See [mem-retained.md](mem-retained.md) for validation
and measurements. No base.js probe-window improvement is claimed: that probe
still supplies its source through the existing snapshot/borrowed path.

Five alternating release CLI pairs, CPU 10, default jemalloc, fixed caches warm
and script units cold: page process minor faults **21,010 -> 19,981**, peak RSS
**78,004 -> 74,660 KiB**, user **135.690 -> 138.670 ms**, sys
**54.818 -> 53.435 ms**. Print(0): faults **1,564 -> 1,565**, RSS
**18,168 -> 18,588 KiB**, user **3.019 -> 4.157 ms**, sys
**5.972 -> 4.151 ms**. Page user cycles +1.29%; print -0.33%; no speedup is
established. Process and user-window fault counters are kept separate in the
handoff. The page's process fault/RSS reductions repeat in earlier captures.

A fresh final frame-pointer attribution has no lost records or empty stacks:
`target/fault-sites/final-cli-{page,print}-process.{data,stacks,tsv}`.
It uses the same command and ownership classifier as the original table;
the final instrumented executable is `target/fault-next/cli-fp-final`.
These totals include both this source cut and the preceding metadata cut;
allocation reuse/code layout differ, so do not subtract them as performance
measurements against the original instrumented build.

| Final attribution | mem-prep | prep-wall | mem-retained | Total |
| --- | ---: | ---: | ---: | ---: |
| CLI page | 9,358 | 2,918 | 7,045 | 19,321 |
| CLI print(0) | 17 | 18 | 1,514 | 1,549 |

| Remaining page path | Fault samples |
| --- | ---: |
| memmove, guest-data copy at link | 1,299 |
| memmove, final metadata unit payload | 1,111 |
| guest GC minor collection | 560 |
| ELF relocation | 352 |

The paired copy interposer independently sees the source snapshot's
**2,668,373-byte / 652-fault copy -> none**; the original guest-data and metadata
copies remain. Its files are `target/fault-next/copies2-{before,owned}.tsv`;
these diagnostic allocator-sensitive counts are not process measurements.
The final cache serialization buffer is now the next tractable copy: stream
it to the atomic cache writer while preserving the embedding Vec API. Mapping
guest bytes instead needs independent-realm relocation/mutation isolation.

## First-nursery placement (parent 38c6087a)

The first nursery now starts at the bottom of an empty generational heap.
Its first collection uses the existing full collector to compact survivors
within touched pages; later nurseries retain their original placement.
See [mem-retained.md](mem-retained.md) for ownership, checks and limitations.

Fresh ordinary-agent-build leaf attribution, zero lost samples:

| Page user-mode fault site | Before | After |
| --- | ---: | ---: |
| All mark-compact collector leaf symbols | 563 | 371 |
| Promoter reference-slot visitor | 470 | 329 |
| MinorCollection::collect_increment | 90 | 41 |
| memmove (all callers; leaf attribution) | 3,820 | 3,799 |
| Entire page | 17,011 | 16,923 |

This is leaf attribution, not the earlier frame-pointer ownership classifier.
Evidence: `target/fault-bootstrap/attribute-{before,final}-page.{data,txt}`.
A diagnostic GC trace confirms the first collection's 760,424-byte promotion
is removed; final GC residency is 4,194,304 -> 3,842,048 bytes, with identical
post-collection occupancy and four collections in each run.

25 paired agent-profile runs: page user-mode faults 16,990 -> 16,905,
process minor faults 17,524 -> 17,560, peak RSS 78,896 -> 78,584 KiB,
user 173.911 -> 176.253 ms, sys 35.896 -> 40.949 ms. Print process faults
2,018 -> 2,021, RSS 32,876 -> 32,884 KiB, user 5.575 -> 5.661 ms,
sys 5.774 -> 5.810 ms. Page instructions +0.28%, cycles +0.25%.
The GC-path cut is measurable, but process faults overlap and the higher sys
median prevents a speedup claim. The first full collection adds ordinary
bitmap/forwarding metadata; later promotion and the guest-data copy remain.
