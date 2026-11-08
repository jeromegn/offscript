# Private startup floor: sparse entity constants

## Attribution first

Baseline is `9f5d4cea`, after merging `test262/trunk`. Default library behavior
changes; the probe, embedding flags, optional-engine roots and warmup are intact.
Scratch observers, builds and raw measurements are in `target/private-floor-next/`.

The Bowser probe's print(0) output snapshot has 5,496 KiB private dirty:
4,664 KiB in anonymous mappings, 804 KiB in file mappings (COW/RELRO included),
and 28 KiB on the main stack. Anonymous mappings include a 1,528 KiB owned
runtime-image allocation, 460 KiB guest GC, roughly 2,380 KiB native arena pages,
and compiler-thread stack/other pages. At thread/process shutdown, private dirty
is 3,264 KiB: 2,488 KiB anonymous, 748 KiB file mappings and 28 KiB main stack.
The image and guest heap have disappeared, but much free arena capacity remains.

A synchronous malloc observer records requested live/peak bytes at print JSON
output of 3,731,811 / 3,739,796, and 803,264 live bytes at shutdown. Largest
live allocations include Runtime.wasm (1,560,861 bytes), instance VMContext
(155,692), native packed-name text (150,826), manifest code-table names
(102,744 in vectors plus 84,596 in 4,281 strings), and entity indexes
(97,080 + 34,584). At shutdown the manifest is the largest surviving owner.

Independent smaps sampling finds startup private peaks around 5.5 MiB,
not a measured 10 MiB transient private heap. Peak total RSS minus exit RSS
also includes changing file residency. Do not interpret it as temporary heap.
Sampling can miss short mappings; requested malloc bytes exclude mappings and
allocator slack. Cache files are warmed and fsynced before private attribution,
so freshly written read-only artifacts do not masquerade as dirty heap pages.
Observers are excluded from runtime performance measurements.

## Change and cost model

Every runtime manifest retained a 24-byte tuple per function/global entity,
including Option<i32> even though functions never have constant values.
The private index now keeps 16-byte bounds/hash tuples and sparse eight-byte
constant records. A separate general fallback supports positions above u32::MAX.
The common script runtime saves exactly 43,280 requested live bytes, including
additional vector headers. Constants add a few allocation calls while growing.
There is no new cache, root, public field type, global allocator policy or
process-wide reclamation operation. Ownership follows the existing manifest.

Both mapped and owned deserializers construct this layout directly, without an
intermediate vector of larger tuples. Serialization retains the original tuple
sequence byte for byte; no manifest/native format or lazy cache identity changes.
Clones own independent indexes and preserve the existing text ownership.
Name search decodes constants only after a match. Iteration merges the sorted
constant records in one linear pass, avoiding a binary search per entity.

## Measurements

Two five-sample private-memory batches, second batch in reversed binary order:

| Probe print(0), KiB | Before | After |
| --- | ---: | ---: |
| JSON private dirty, both batch medians | 5,496 | 5,452 |
| Shutdown private dirty, both batch medians | 3,264 | 3,220 |
| Sampled peak private dirty, first / second median | 5,612 / 5,684 | 5,644 / 5,644 |

The reproducible resident saving is **44 KiB** at JSON output and shutdown.
A startup private-peak reduction is **not established**. Requested live bytes
at shutdown fall 803,264 -> 759,984 (43,280 bytes, 5.4% of requested live heap).
Requested allocation peaks fall about 43 KiB; this is the smaller retained base,
not evidence that short-lived compilation scratch itself shrank. Traffic falls
about 42 KiB, with several extra allocation calls for sparse constant growth.

Large-script private residency remains noisy. Base JSON medians in the two
batches are 34,720 -> 34,492 and 34,536 -> 35,164 KiB: the apparent first win
reverses. TS peak/JSON is 58,760 -> 58,788 and 58,756 -> 58,784 KiB; shutdown
is bimodal around 16/33 MiB. No large-script private peak win is claimed.

Eleven interleaved `rss-measure.py` repetitions, least RSS KiB / median CPU ms:
print 33,656 / 14.6 -> 33,716 / 15.4; base 63,596 / 148.4 -> 63,348 / 150.7;
TS 86,900 / 253.1 -> 87,416 / 256.1. These do not demonstrate a total-RSS or
speed win. Small-process RSS differences below 3 MiB are not persuasive here.

Seven-run `vs-quickjs.py`, peak MiB / median wall seconds:

| Workload | Supplied main 92eb6800 | Candidate | QuickJS-NG, candidate run |
| --- | ---: | ---: | ---: |
| print preparation | 33.6 / .016 | 32.6 / .016 | 3.5 / .003 |
| base preparation | 62.4 / .150 | 61.5 / .156 | 34.9 / .178 |
| TS preparation | 86.1 / .264 | 85.1 / .255 | 66.2 / .269 |
| CLI page | 64.0 / .180 | 65.1 / .180 | 35.3 / .193 |

Supplied main includes other differences; only the matched 9f5d4cea pair
attributes this patch. Three Bowser preparation windows: base instructions
923,549,967 -> 923,392,356; TS 1,388,702,787 -> 1,388,671,346 (both <0.02%).
Startup is outside these windows. TS cycles initially rise 1,042,657,144 ->
1,207,025,797; a five-run repeat gives 914,434,120 -> 909,153,595, and wall
.2108 -> .2105 s. This does not establish a speed change. Probe ELF grows 2,416 bytes and CLI ELF 9,904
bytes (both <0.02%). Compilation is excluded from runtime measurements.
Builds use the release-equivalent configuration in
`target/bowser-floor-current/build.sh` through agent-cargo. Measurements use CPU
15 under its host lock, one compiler/Rayon thread, with observers separate.

## Validation and next step

The two focused entity-index Rust tests and existing mapped-manifest test pass.
They cover legacy wire bytes, dense/sparse/empty constants, full integer bounds,
lookup order and misses, independent clones, and mapped-file replacement and
eviction. Built through agent-cargo; focused binaries ran under the same host
unit-slot locks and 8 GiB memory limit after the polling queue stalled.
Test262 passes 250/250 variants at ordinary and optimized settings:
`built-ins/Function/prototype/toString` and `built-ins/RegExp/prototype/test`.
`git diff --check` and `scripts/agents.py check --path .` pass. No checkpoint
gates, full corpora, full integration suite or full Test262 were run.

The 25 MiB peak-RSS / 2 MiB private-dirty target remains unmet. Remaining costs
include the owned public Runtime.wasm Vec (the largest single live allocation),
public String/Vec<String> manifest fields, native-module metadata, and glibc's
freed arena capacity. Eliminating the image copy requires resolving its public
mutable ownership contract; simply dropping caches at shutdown does not reclaim
fragmented arenas. Next investigate phase-local allocation ownership and idle
reclamation against repeated browser realms, preserving default engine reuse.
