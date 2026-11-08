# Map compact runtime table names from the manifest

Control: `e6541fa5`, after the required merge of `test262/trunk`.
Optional engines and fixed entry templates keep their process-lifetime roots.

## Attribution and measurement

Matched Bowser-config probes, warmed runtime caches, glibc, CPU 14 under its
measurement lock. Artifacts and malloc-size histograms are under
`target/private-lists/optimized/`. Profiling interposes malloc and records
`malloc_usable_size`, live/peak usable bytes, size buckets, `mallinfo2`, and
`smaps` at output, idle and teardown. It excludes Wasmtime's direct mappings
from malloc totals; `smaps` includes those mappings. Profiling is excluded from
performance runs.

All builds use `scripts/agent-cargo.sh`. The measured pair overrides its
`test262` profile to opt-level 3 for all packages, thin LTO, and release
assertion/overflow settings (`target/private-lists/build-optimized.sh`). The
wrapper's `test262-cache` feature remains enabled in both binaries. Its default
opt-level-2 builds were used for correctness, not the results below.

At the print(0) output checkpoint, the physical private-dirty split is:

| KiB | Control | Candidate |
| --- | ---: | ---: |
| Principal malloc arena | 2,080 | 1,876 |
| Guest memory | 460 | 460 |
| Executable private pages | 672 | 676 |
| Other private mappings | 436 | 432 |
| Total | **3,648** | **3,444** |
| Owned runtime Wasm image | 0 | 0 |

This consumer already uses `RuntimePreparation`; there is no owned runtime
image to remove. Logical glibc allocated arena chunks are 2,115/1,899 KiB;
free arena capacity is 265/269 KiB. These logical values overlap the physical
arena pages and must not be added to them. After the existing idle release,
an additional `malloc_trim(0)` releases no pages in either build.

Malloc usable live bytes are **1,991,160 -> 1,804,184**; usable peak bytes are
**2,000,032 -> 1,813,056**. The peak is only about 9 KiB above the output live
value. This does not establish a large temporary malloc spike; direct mappings
and shared/file-backed resident pages remain separate costs. The histogram and
previous allocation stacks identify table-name vectors and about 4.3k separate
name strings as avoidable live metadata.

## Change and cost model

`Table.functions` uses `TableNames`: concatenated UTF-8 text and end offsets,
with allocation-free iteration and indexing. Runtime construction appends names
directly from interned names, avoiding intermediate owned strings. Cache loads
borrow the text from the manifest mapping and allocate only the offset vector.
Off Unix, or when mapping is unavailable, one owned string supplies the same
interface. Empty slots, order, Unicode and repeated names are preserved.

Decoding validates monotonic offsets, UTF-8 boundaries, bounds and complete
coverage before exposing entries. Mapped text keeps the existing manifest
mapping alive through `Arc`; clones preserve ownership across replacement,
eviction and thread transfer. That mapping was already retained for entity
text, so no additional backing allocation or cache root is introduced.
The runtime's code-entry index consumes the iterator without materializing a
`Vec<String>`. The manifest version is 13 and the tiered identity is v114.

The warm path removes about 150 KiB of requested table payload and thousands
of allocation headers/size-class rounding bytes. The measured usable-byte
saving includes allocator rounding, unlike requested-byte accounting. Owned
construction still grows one string; other manifest fields, native module/type
metadata, instance state, guest memory and relocation pages remain live.

## Results

Three matched print profiles: control private dirty **3,648/3,648/3,648 KiB**;
candidate **3,444/3,448/3,440 KiB**. The saving is **200–208 KiB** (median
**204 KiB, 5.6%**). Allocation calls fall **20,709 -> 16,429** and usable-byte
traffic **3,502,608 -> 3,316,768 B**. Post-teardown idle private dirty falls
**2,224 -> 2,032 KiB** in the first profile.

Base.js live malloc storage falls about **183 KiB**, and usable malloc peak
falls **27,858,272 -> 27,674,720 B**, with similar reductions in two repeats.
Physical output private-dirty medians are **33,212 -> 33,008 KiB** across three
profiles, but paired savings range **8–776 KiB**. Idle/teardown resident values
vary in both directions with allocator placement; no precise base idle-memory
saving is claimed.

Seven interleaved startup pairs: instructions **65.047M -> 63.377M (-2.57%)**,
cycles **29.279M -> 28.480M (-2.73%)**. A second seven-pair batch gives
**65.048M/63.383M** instructions and **29.319M/28.717M** cycles.

Preparation instructions are unchanged within 0.02% for base and TypeScript.
Two forward CPU-14 batches showed TypeScript Bowser times 1.6–1.9% higher;
reversed 11-pair checks on CPUs 14 and 15 put times within 0.4%, with cycles
within 0.2% for Bowser. Whole-process RSS-harness CPU medians are neutral or
better: print 11.14/11.05 ms, base 127.35/126.40 ms, TS 219.11/218.39 ms.
Preparation timing is order-sensitive; only startup has a demonstrated CPU win.

Seven `rss-measure.py` pairs, least peak KiB control/candidate: print
**31,788/32,128**, base **62,224/62,100**, TS **85,376/85,500**. These are within
host noise; no peak-RSS saving is claimed. Probe ELF size grows **37,512 B
(0.059%)**; CLI grows **35,456 B (0.041%)**. Compilation is not included in
runtime measurements; dependency-rebuild times are not a compile comparison.

Seven-run `vs-quickjs.py`, candidate / QuickJS-NG:

| Workload | Wall seconds | Least peak MiB |
| --- | ---: | ---: |
| print(0) preparation | .014 / .002 | 28.9 / 3.5 |
| base preparation | .130 / .159 | 57.9 / 35.0 |
| TS preparation | .220 / .238 | 80.4 / 66.2 |
| CLI page | .164 / .174 | 63.8 / 35.0 |

The external main binaries still resolve to `52039e5e`. A separate standardized
main run gives .013/.131/.217/.159 s for print/base/TS/page, with peaks
31.8/60.7/84.4/64.1 MiB. Preparation-window comparisons against that binary are
in `prep-main/`; they include intervening trunk changes and build differences,
so only the matched pair isolates this change.

## Validation and next step

Focused Rust tests for table-name validation, mapped-manifest lifetime, and
`quick_units_link_serialize_and_run` pass. They cover empty slots, Unicode,
malformed offsets, owned/borrowed roundtrips, clone ownership and cache eviction.
`tier0-eval-release` passes. Test262 **built-ins/Function/prototype/call** passes
**90/90 variants at both settings**, including
`FERROSCRIPT_AGENT_TEST_OPTIMIZED=1`. Use that directory for lane-check.
No checkpoint gates or full corpora were run.

The 25 MiB peak and 2 MiB private-dirty targets remain unmet. Further trimming
is not a demonstrated floor lever. Remaining live module/type metadata and
manifest indexes need attribution before another representation change; fixed
engines/templates must stay resident. The public Rust table field is now an
immutable `TableNames` rather than a mutable `Vec<String>`; external callers
constructing or mutating that field need adaptation. JS behavior is unchanged.
