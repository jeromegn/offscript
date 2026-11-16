# Realm-owned template site objects

The template map belongs to each Realm Record. The shared runtime's
`$fs_templates` global is saved and restored by the existing typed realm bank;
it points to a private GC `TemplateMap`. No agent-owned map holds a realm's
arrays. A containing function's realm governs evaluation, including when a
foreign caller invokes it. Cooked and raw arrays use that realm's intrinsic
Array.prototype and retain the existing freezing and property semantics.

## Identity and execution paths

The map is an open-addressed table of immutable `(namespace, site, value)`
records. A last-entry cache accelerates repeated native lookups; a separate
record/value cache in the same map accelerates interpreter evaluation. Both
caches are inside the owning map, so a switch does not copy additional globals.
The interpreter performs a guarded cached value read, rather than retaining
arrays in the agent's constant table. Its descriptor token is read once on the
hot path; allocation of a fresh token happens only on first evaluation. The
map starts with an impossible token (-1), so a zero-initialized descriptor
cannot hit and the hot path needs no separate zero-token guard.

Lazy sites keep their existing unit namespace plus script/UTF-16 site offset.
Native promotion and recreated native children use exactly that same key.
Native sites without a lazy descriptor have a four-byte, zero-initialized unit
marker. On first use it receives a monotonic Store-local ID in the reserved
native namespace. A recycled unit data address therefore cannot alias an old
Parse Node. Cached compiled code contains neither the ID nor a realm's array;
the linked marker/namespace supplies identity. Reusing an artifact in another
realm retrieves that realm's value. A new link/Parse Node receives a new ID;
a promotion of an existing lazy site retains its namespace and site offset.
The engine build identity and regenerated runtime fingerprint invalidate old
compiled artifacts, including the previous interpreter cache-word semantics.

Native sites keep the original guarded global read before the runtime
creates another realm. The authoritative value is also inserted in the map at initialization.
Each used physical native cache registers a pure Wasm clearing setter. Before
the first second-realm creation, the runtime drains that setter list,
clearing every cached array reference. Registration precedes publishing an
array in its native cache, and a setter is removed only after a successful
clear. An interrupted transition can therefore retry without losing a root.
Thereafter native cache writes are disabled, and evaluations use the current realm's map. This one-time
transition preserves existing arrays and costs no host crossing. It adds no
work to later realm switches. The list itself is released after draining.
Collecting child realms does not re-enable native cache writes.

Programs that cannot create realms use the original global cache path directly.
`realms::specialize_templates` removes the other ownership branch before
optimization, as single-realm call-guard specialization does. Native caches
are selected after recipe lowering: recipes always use the map-only branch,
so simulated global caches cannot leave array roots in interpreter tables.
The passes first check for site globals; modules without tagged templates
skip both recursive instruction walks.

## Lifetime, memory and costs

A map is allocated only on its first evaluated site. It starts with 16 slots,
doubles above 75% occupancy and rehashes live entries. Its capacity is bounded
at 2^28 slots; the Store's heap/resource limits apply earlier in ordinary
embeddings. Site/cache tokens are never reused and are bounded at 2^31-1 per
Store. The interpreter uses the descriptor’s existing cache word for a token,
not its recyclable address, so its fast cache is safe under data reuse too.
Neither key structure holds JavaScript values outside its owning realm.
Entries cannot be evicted while the realm/site can still be evaluated, since
that would break observable identity.

On this collector's x86-64 layout (12-byte struct header, eight-byte alignment,
four-byte GC references), a TemplateEntry is 32 bytes, a TemplateMap is 32
bytes, and its initial 16-slot entry array is 80 bytes including the array
header. Thus the first site has 144 bytes of map metadata, excluding the two
template arrays and strings. A pre-transition native clearing-list node is
24 bytes and dies at the first realm transition. All reference fields,
including function references, occupy four bytes in the GC heap. There is one additional
numeric native-ID global per runtime. Native unit data reserves four bytes
per non-lazy site; this is code/data lifetime, not a GC root to a document.
Growth copies entry references into a replacement array; it does not copy
entries or template arrays. Rehashing capacity C temporarily keeps C + 2C
reference slots alive (12C bytes plus headers) until the old backing array
is collected. The new capacity remains with the live realm; the two one-entry
caches only duplicate references already owned by its map. These are layout
calculations, not RSS measurements. Gate measurements below separate
compilation and runtime memory.

GNU `size` reports these allocated CLI ELF sections. Their sum grows by
85,924 bytes; this is a section-layout count, not resident memory or live
JavaScript heap. Wasm output sizes are reported separately in the gate table.

| ELF section group | Reference bytes | Candidate bytes | Change in bytes |
| --- | ---: | ---: | ---: |
| text/read-only | 102,165,462 | 102,249,914 | +84,452 |
| data | 2,354,616 | 2,355,512 | +896 |
| BSS | 19,977,284 | 19,977,860 | +576 |

The collector test also exposed the pre-existing strong intrinsic-prototype
watch list. It held every realm's Array.prototype and Object.prototype and
therefore prevented collection even without templates. It is replaced by a
private `PropertyMap.identity` bit (bit 29). The lower identity range is now
29 bits; exhaustion still disables the guarded optimization and takes the
correct general path. Foreign indexed-prototype invalidation is preserved,
without a strong list or an O(number of realms) scan. Object layouts do not grow.

The collector oracle uses local tag bindings and scoped host references. It
checks that three discarded children return the live Realm count to the one
current parent and leave no TemplateMap alive, in native, tiered and interpreter
modes. Native global-property read caches can independently retain their last
Property record (even after its epoch becomes stale); global tag lookup exposed
that existing retention during development. That broader cache lifetime issue
is not repaired here and is excluded from this template-ownership oracle.
A follow-up should investigate non-owning cache references or clearing dead
Property records, preserving epoch checks and measuring native cache-hit cost.

## Tests and measurements

The Browser tests cover shared cached code in two realms, cooked/raw identity
and prototypes, frozen arrays, callee realm under foreign calls, nested sites,
native cache invalidation/repopulation, native/interpreter data-address reuse,
interrupted cache clearing, modules, borrowed literal islands, tier transitions
and collection. `tests/js/realm-template-sites.js` adds the
portable identity/freezing/escape checks, with its stdout produced by Node.
The existing template corpus covers generators, factory recreation, native
islands and interpreter recipes.

## Original verification (a1d78dc4)

The runtime source revision is `ee8a02687e80423ad9d0b11e37d64da666fd9f8e`; the reference runtime is
`d0023457d9ba4724323fd4712ba29a6be332707e` (origin/main before this work).
The reference CLI was built before runtime changes. The reference library
binary adds only the ignored instruction fixture (`8349b0c9`), with the d0023457
runtime unchanged. Both reference binaries were preserved under
`target/realm-templates/`. All builds used `scripts/agent-cargo.sh` and its
default 4 GiB cap; no build was killed and no 20 GiB retry was needed.

All checks ran sequentially in foreground scopes with
`MemoryMax=24G`, `MemorySwapMax=0` and `timeout`; the exact commands,
environments and elapsed times are in [the check record](realm-templates-checks.json).
No Test262 selection was run.

| Check | Result |
| --- | --- |
| Browser template selection, native | 5 passed |
| Browser template selection, threshold 2, deterministic promotion | 5 passed |
| Browser template selection, threshold inf | 5 passed |
| New portable regression, default and unoptimized | Passed; also included in both corpus runs |
| `test --test js_regressions`, default and unoptimized | 1,732 passed (866 scripts) |
| `test --lib` | 590 passed, 31 ignored |
| `test --test cli` | 27 passed |
| Corpus, threshold 2, `FERROSCRIPT_CHECK_ENCODE=1` | 1,732 cases; 131,333 interpreter entries; 9,200 compilations; zero failures |
| Corpus, threshold inf, `FERROSCRIPT_CHECK_ENCODE=1` | 1,732 cases; 26,690,591 interpreter entries; 0 compilations; zero failures |
| `scripts/agents.py check --path .` | Passed |
| Final CLI build | Passed |

Browser dynamic constructors use `FERROSCRIPT_EVAL_TIER_THRESHOLD=0`, `2`,
or `inf`; tiered/inf script execution also sets `FERROSCRIPT_TIER_THRESHOLD`.
Assertions verify interpreter entries and promotions in the tiered identity
test, and no promotion at inf. The current module-loader implementation emits
native module units; that path is exercised in each Browser selection.

## Instructions per template evaluation

The ignored `realm_template_instruction_probe` runs 200,000 loop iterations
on CPU 2 under `perf stat -e instructions:u`. Each measured process has a
matched zero-iteration control, with site creation primed in both. The table
uses medians of three paired samples, alternating baseline/candidate order,
after discarded warm-ups. The driver loop and tag are native; the Function
body containing the site is forced native (eval threshold 0) or interpreted
(eval threshold inf). One realm evaluates once per iteration; two realms
alternate twice per iteration. Counts include loop, call and realm-switch
work, with compilation/startup subtracted by the control. They are instruction
counts, not wall-clock latency claims.

| Execution | Realms | Reference instructions/evaluation | Candidate | Change |
| --- | --- | ---: | ---: | ---: |
| native | 1 | 802.705 | 778.110 | -3.064% |
| native | 2 alternating | 6,421.373 | 6,496.860 | +1.176% |
| interpreter | 1 | 1,598.544 | 1,597.250 | -0.081% |
| interpreter | 2 alternating | 7,210.136 | 7,207.209 | -0.041% |

[Raw paired counters and binary hashes](realm-templates-instructions.json)
retain every measured pair. Ordinary single-realm native sites keep their guarded
global read. Interpreter hits use their realm's cached value, without a hash
lookup or host call. Multi-realm native sites pay the realm map lookup; the map
replaces the old saved template-list reference, so realm switches gain no
additional bank fields or host crossings.

## Repository performance gate

The gate passed with all default measurements and stricter `--score-budget .05`,
`--identical-score-budget .05`, `--compile-budget .15`. Other budgets were
unchanged (3% instructions, 2% output size, 5% compile faults/RSS, 4.5 append
scaling). Runtime peak RSS is reported by the gate without a pass/fail budget
because GC timing affects it. The command used the final candidate CLI and
the preserved d0023457 reference CLI, under a foreground scope and timeout.

Every comparison metric follows. Compile summaries, timed scores, setup
counters, output hashes and raw append measurements are in
[the gate recording](realm-templates-gate.json). RSS is KiB; compile time is
seconds; scores are the Zoo workload scores.

| Metric | Reference | Candidate | Change |
| --- | ---: | ---: | ---: |
| `string-append.scaling` | 4 | 3.991689 | -0.208% |
| `minimal.compile_seconds` | 0.32895 | 0.298485 | -9.261% |
| `minimal.compile_instructions` | 3,049,732,154 | 3,053,452,308 | +0.122% |
| `minimal.wasm_bytes` | 1,040,811 | 1,042,231 | +0.136% |
| `minimal.compile_page_faults` | 21,655 | 21,725 | +0.323% |
| `minimal.compile_peak_rss_kib` | 127,644 | 132,272 | +3.626% |
| `raytrace.instructions` | 882,699,442.5 | 882,726,557 | +0.003% |
| `raytrace.score` | 6,358 | 6,441 | +1.305% |
| `raytrace.compile_seconds` | 0.380972 | 0.379244 | -0.454% |
| `raytrace.compile_instructions` | 3,940,235,877 | 3,944,454,481 | +0.107% |
| `raytrace.wasm_bytes` | 1,587,074 | 1,588,530 | +0.092% |
| `raytrace.compile_page_faults` | 20,263 | 20,090 | -0.854% |
| `raytrace.compile_peak_rss_kib` | 121,516 | 125,288 | +3.104% |
| `raytrace.run_peak_rss_kib` | 30,472 | 34,072 | +11.814% |
| `richards.instructions` | 677,170,133.5 | 677,140,318 | -0.004% |
| `richards.score` | 3,311 | 3,276 | -1.057% |
| `richards.compile_seconds` | 0.364513 | 0.361216 | -0.904% |
| `richards.compile_instructions` | 3,760,631,350 | 3,765,075,162 | +0.118% |
| `richards.wasm_bytes` | 1,550,870 | 1,552,327 | +0.094% |
| `richards.compile_page_faults` | 19,313 | 19,303 | -0.052% |
| `richards.compile_peak_rss_kib` | 117,948 | 122,052 | +3.479% |
| `richards.run_peak_rss_kib` | 28,068 | 31,380 | +11.800% |
| `navier-stokes.instructions` | 1,640,596,649 | 1,640,588,988.5 | -0.000% |
| `navier-stokes.score` | 7,018 | 7,074 | +0.798% |
| `navier-stokes.compile_seconds` | 0.378748 | 0.367297 | -3.023% |
| `navier-stokes.compile_instructions` | 3,799,687,492 | 3,804,179,514 | +0.118% |
| `navier-stokes.wasm_bytes` | 1,551,518 | 1,552,974 | +0.094% |
| `navier-stokes.compile_page_faults` | 19,287 | 19,454 | +0.866% |
| `navier-stokes.compile_peak_rss_kib` | 118,024 | 122,248 | +3.579% |
| `navier-stokes.run_peak_rss_kib` | 30,512 | 34,304 | +12.428% |
| `deltablue.instructions` | 859,101,395 | 859,104,118.5 | +0.000% |
| `deltablue.score` | 3,316 | 3,293 | -0.694% |
| `deltablue.compile_seconds` | 0.387879 | 0.377705 | -2.623% |
| `deltablue.compile_instructions` | 3,872,436,282 | 3,875,633,022 | +0.083% |
| `deltablue.wasm_bytes` | 1,573,453 | 1,574,910 | +0.093% |
| `deltablue.compile_page_faults` | 20,306 | 19,962 | -1.694% |
| `deltablue.compile_peak_rss_kib` | 120,304 | 125,684 | +4.472% |
| `deltablue.run_peak_rss_kib` | 33,940 | 35,820 | +5.539% |
| `splay.instructions` | 661,650,033.5 | 661,630,342.5 | -0.003% |
| `splay.score` | 5,674 | 5,582 | -1.621% |
| `splay.compile_seconds` | 0.35412 | 0.352034 | -0.589% |
| `splay.compile_instructions` | 3,570,513,275 | 3,574,860,112 | +0.122% |
| `splay.wasm_bytes` | 1,112,756 | 1,114,213 | +0.131% |
| `splay.compile_page_faults` | 18,795 | 18,624 | -0.910% |
| `splay.compile_peak_rss_kib` | 117,304 | 120,984 | +3.137% |
| `splay.run_peak_rss_kib` | 270,180 | 272,352 | +0.804% |
| `crypto.instructions` | 848,213,117 | 848,359,557 | +0.017% |
| `crypto.score` | 3,639 | 3,641 | +0.055% |
| `crypto.compile_seconds` | 0.434942 | 0.429526 | -1.245% |
| `crypto.compile_instructions` | 4,385,272,624 | 4,388,761,936 | +0.080% |
| `crypto.wasm_bytes` | 1,684,980 | 1,686,456 | +0.088% |
| `crypto.compile_page_faults` | 21,956 | 21,909 | -0.214% |
| `crypto.compile_peak_rss_kib` | 128,680 | 132,252 | +2.776% |
| `crypto.run_peak_rss_kib` | 32,652 | 32,456 | -0.600% |

Append scaling used 250,000 and 1,000,000 appends: 89,195,512.5 and 356,040,705 setup-adjusted instructions, respectively.

## Unchanged gate repeat and resident memory

The unchanged binaries passed the gate a second time with the same budgets.
[The full repeat recording](realm-templates-gate-repeat.json) retains every
metric and binary hash. Run peak RSS is reported below for both runs; the
first run's increases remain part of the measurement record. These process
peaks include code, runtime, allocator and general JavaScript memory; the
collection test separately counts live Realm and TemplateMap objects.

| Workload | First reference KiB | First candidate KiB | Change | Repeat reference KiB | Repeat candidate KiB | Change |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| raytrace | 30,472 | 34,072 | +11.814% | 31,540 | 34,652 | +9.867% |
| richards | 28,068 | 31,380 | +11.800% | 30,536 | 32,116 | +5.174% |
| navier-stokes | 30,512 | 34,304 | +12.428% | 31,300 | 34,364 | +9.789% |
| deltablue | 33,940 | 35,820 | +5.539% | 33,120 | 36,060 | +8.877% |
| splay | 270,180 | 272,352 | +0.804% | 270,432 | 272,632 | +0.814% |
| crypto | 32,652 | 32,456 | -0.600% | 32,108 | 34,596 | +7.749% |

The following controlled measurement isolates that whole-process RSS increase
to file-backed residency. Anonymous peaks and settled private memory match the
reference; no eager template-state allocation was found.

## Memory attribution follow-up (2026-11-16)

The reported increase was **file-backed RSS, not additional anonymous/private
runtime memory**. Executable text/read-only pages account for most of the
original gap; the compiled whole-program image also varies in residency,
including 0/2/4 MiB file-PMD mappings. These programs use whole Wasm modules,
so their single cached `.cwasm` image contains the runtime and program; no
separate script-unit cache is mapped.

No production runtime change was needed. The new Browser regression
`realm_template_browser_allocates_only_for_evaluated_sites` verifies that
100 dormant sites allocate no map, creation of another realm allocates no map,
one evaluated site starts with 16 slots, and two used realms own exactly two
maps across multiple linked modules. It runs in native, tiered and interpreter
modes. The first-realm clearing list is also null until a native site is used.
Prototype markers reuse an existing i32; the object census confirms no object
layout growth. The realm bank still has one template-map reference in place of
the old template-list reference; it does not have an array sized to program sites.

### Protocol and receipts

Three alternating repetitions per binary/workload, CPU 2, one process at a
time under a 24 GiB foreground scope and timeout. Reference: d0023457;
candidate: c4d4b000 (a1d78dc4 runtime plus the allocation regression only).
All required checks and the gate were rerun with the final build. The CLI
`.text` and `.data` bytes and mapped section offsets/sizes were identical
before and after the test-only change; the build-identity string changed.

Each native cache was warmed in discarded runs. Immediately before each
launch, both executables, all private native-cache files and all Wasm inputs
were read to EOF. `mincore`, using a PROT_NONE mapping without touching file
contents, confirmed every checked page resident: 3,402,036 pages across
936 file checks. No system-wide cache eviction or allocator/GC-policy
change was made. Shared libraries were warmed by discarded runs.

`/proc/PID/status` was sampled about every 1 ms; new sampled peaks retained
`smaps_rollup` and full `smaps`. Peak RSS and peak anonymous memory can occur
at different times, so both are recorded. All values below are medians of
three runs, in KiB unless stated. PSS is captured at the matching snapshot.
These are sampled peaks, not instruction-accurate allocation high-water marks.
The original, unmodified gate programs supply the ordinary peak comparison.

For settling, a separate matched fixture appends a 2.5-second `Atomics.wait`
after the suite. It enables existing CLI GC/linear-memory diagnostics and
retains a final periodic snapshot during the wait. The fixture adds one tiny
shared buffer/view and diagnostic overhead; comparisons stay within that
fixture. Occupied GC bytes include garbage until collected. Fresh full-GC live
bytes are measured separately using the existing ignored
`host::gc_census_probe::measure`, frozen workload Wasm with full debug names,
and null diagnostic exports; those census runs are not RSS measurements.

[Summary, all mapping medians, sections, per-run counters and checks](realm-templates-memory.json),
[address-level peak/settled mapping snapshots](realm-templates-memory-raw.json.gz),
[profiling driver](realm-templates-memory-probe.py), and
[complete rerun gate metrics](realm-templates-memory-gate.json) retain the evidence.
The driver takes reference, candidate and output-directory arguments, from the
repository root, inside `systemd-run --user --scope -q -p MemoryMax=24G
-p MemorySwapMax=0 -- timeout 1200 python3 docs/realm-templates-memory-probe.py
REFERENCE CANDIDATE OUTPUT`.

### Ordinary peaks beside the gate's whole-process RSS

The gate rows are the fresh required gate, whose cache warming differs from
the explicitly primed matrix. File/anonymous maxima are independently sampled;
the full simultaneous RSS-peak snapshots follow.

| Workload | Gate peak RSS ref → cand | Anonymous peak ref → cand | File-backed peak ref → cand | PSS anon at anon peak ref → cand |
| --- | ---: | ---: | ---: | ---: |
| raytrace | 32,356 → 33,000 (+1.99%) | 10,332 → 10,328 | 22,480 → 22,636 | 10,332 → 10,328 |
| richards | 29,036 → 28,876 (-0.55%) | 7,744 → 7,740 | 22,872 → 22,828 | 7,744 → 7,740 |
| navier-stokes | 31,068 → 29,720 (-4.34%) | 8,628 → 8,624 | 22,608 → 22,644 | 8,628 → 8,624 |

### Simultaneous process snapshots

Each cell is reference → candidate. `RssShmem` and `Pss_Shmem` were zero in
all these snapshots. The held fixture is intentionally separate from ordinary
peaks because diagnostics page in additional code.

| Workload / phase | RssAnon | RssFile | Pss_Anon | Pss_File |
| --- | ---: | ---: | ---: | ---: |
| raytrace, ordinary RSS peak | 10,332 → 10,328 | 22,480 → 22,636 | 10,332 → 10,328 | 21,362 → 21,550 |
| raytrace, held RSS peak | 11,212 → 11,216 | 30,444 → 30,140 | 11,212 → 11,216 | 29,326 → 29,050 |
| raytrace, settled | 10,860 → 10,852 | 30,444 → 30,140 | 10,860 → 10,852 | 29,326 → 29,050 |
| richards, ordinary RSS peak | 7,744 → 7,740 | 22,872 → 22,828 | 7,744 → 7,740 | 21,594 → 21,532 |
| richards, held RSS peak | 8,588 → 8,592 | 30,512 → 30,856 | 8,588 → 8,592 | 29,220 → 29,594 |
| richards, settled | 8,208 → 8,204 | 30,512 → 30,856 | 8,208 → 8,204 | 29,220 → 29,594 |
| navier-stokes, ordinary RSS peak | 8,628 → 8,624 | 22,608 → 22,644 | 8,628 → 8,624 | 21,288 → 21,338 |
| navier-stokes, held RSS peak | 9,452 → 9,460 | 30,980 → 30,436 | 9,452 → 9,460 | 29,664 → 29,128 |
| navier-stokes, settled | 9,104 → 9,104 | 30,980 → 30,436 | 9,104 → 9,104 | 29,664 → 29,128 |

### GC and linear memory

Both heaps remained at an 8,388,608-byte accessible capacity throughout every
run, with **zero growths**. Physical GC and linear-memory residency is from the
held fixture's mappings. Fresh full-GC live bytes are from the independent
census of the original workload, after its frames returned. Every named type's
count and bytes agree except one empty AnyrefArray: the reference's
`fs_watched_prototypes = []` is 16 bytes; the replacement null clearing-list
head allocates nothing. TemplateMap, TemplateEntry, TemplateEntries and
TemplateCacheLink have zero live objects on these workloads.

| Workload | GC mapped / RSS at peak ref → cand (KiB) | GC RSS settled ref → cand | Fresh GC live bytes ref → cand | Linear accessible / RSS at peak ref → cand (KiB) |
| --- | ---: | ---: | ---: | ---: |
| raytrace | 8,192 → 8,192 / 4,900 → 4,900 | 4,900 → 4,900 | 314,744 → 314,728 | 448 → 448 / 364 → 364 |
| richards | 8,192 → 8,192 / 2,340 → 2,340 | 2,340 → 2,340 | 290,536 → 290,520 | 384 → 384 / 344 → 344 |
| navier-stokes | 8,192 → 8,192 / 3,252 → 3,252 | 3,252 → 3,252 | 1,096,240 → 1,096,224 | 384 → 384 / 336 → 336 |

Linear memory's accessible size is unchanged at peak and after settling.
Its resident bytes include private COW data and clean pages from the native
image; the receipt separates those mappings. GC occupied bytes and historical
post-minor-collection occupancy are also in the receipt and are not mislabeled
as current live bytes.

### Mapping attribution

The following are the held fixture's settled mappings, after about 2.4 seconds
idle. All mapping segments, including shared libraries, protected reservations,
PSS and private/clean/dirty counters, are in the receipt. This table shows the
code/data segments responsible for the earlier difference. `r--p #1` is the
large executable read-only segment; `r--p #2` contains relocation data and has
2,092 KiB anonymous COW residency in both binaries. BSS and writable data do
not grow in residency. Native-image `.rw` aliases used for linear memory are
classified under linear memory, not double-counted as code.

| Workload / mapping | Virtual size ref → cand | Resident ref → cand | Anonymous ref → cand |
| --- | ---: | ---: | ---: |
| raytrace, GC heap rw-p #1 | 8,192 → 8,192 | 4,900 → 4,900 | 4,900 → 4,900 |
| raytrace, executable BSS (anonymous) rw-p #1 | 19,508 → 19,504 | 32 → 28 | 32 → 28 |
| raytrace, executable r--p #1 | 30,200 → 30,212 | 5,684 → 5,768 | 0 → 0 |
| raytrace, executable r--p #2 | 2,096 → 2,096 | 2,096 → 2,096 | 2,092 → 2,092 |
| raytrace, executable r-xp #1 | 69,576 → 69,648 | 15,228 → 14,832 | 0 → 0 |
| raytrace, executable rw-p #1 | 212 → 212 | 28 → 28 | 28 → 28 |
| raytrace, linear memory anonymous rw-p #1 | 84 → 84 | 0 → 0 | 0 → 0 |
| raytrace, linear memory file rw-p #1 | 364 → 364 | 364 → 364 | 192 → 192 |
| raytrace, program native image (includes runtime) r--p #1 | 4 → 4 | 0 → 0 | 0 → 0 |
| raytrace, program native image (includes runtime) r--p #2 | 2,864 → 2,868 | 1,072 → 1,076 | 0 → 0 |
| raytrace, program native image (includes runtime) r-xp #1 | 6,204 → 6,208 | 6,012 → 6,016 | 0 → 0 |
| raytrace, program native image (includes runtime) rw-p #1 | 84 → 84 | 0 → 0 | 0 → 0 |
| raytrace, program native image (includes runtime) rw-p #2 | 100 → 100 | 0 → 0 | 0 → 0 |
| richards, GC heap rw-p #1 | 8,192 → 8,192 | 2,340 → 2,340 | 2,340 → 2,340 |
| richards, executable BSS (anonymous) rw-p #1 | 19,508 → 19,504 | 32 → 28 | 32 → 28 |
| richards, executable r--p #1 | 30,200 → 30,212 | 5,744 → 5,752 | 0 → 0 |
| richards, executable r--p #2 | 2,096 → 2,096 | 2,096 → 2,096 | 2,092 → 2,092 |
| richards, executable r-xp #1 | 69,576 → 69,648 | 14,792 → 15,068 | 0 → 0 |
| richards, executable rw-p #1 | 212 → 212 | 28 → 28 | 28 → 28 |
| richards, linear memory anonymous rw-p #1 | 44 → 44 | 4 → 4 | 4 → 4 |
| richards, linear memory file rw-p #1 | 340 → 340 | 340 → 340 | 164 → 164 |
| richards, program native image (includes runtime) r--p #1 | 4 → 4 | 0 → 0 | 0 → 0 |
| richards, program native image (includes runtime) r--p #2 | 2,776 → 2,776 | 2,392 → 2,392 | 0 → 0 |
| richards, program native image (includes runtime) r-xp #1 | 6,044 → 6,044 | 5,276 → 5,276 | 0 → 0 |
| richards, program native image (includes runtime) rw-p #1 | 84 → 84 | 0 → 0 | 0 → 0 |
| richards, program native image (includes runtime) rw-p #2 | 100 → 100 | 0 → 0 | 0 → 0 |
| navier-stokes, GC heap rw-p #1 | 8,192 → 8,192 | 3,252 → 3,252 | 3,252 → 3,252 |
| navier-stokes, executable BSS (anonymous) rw-p #1 | 19,508 → 19,504 | 32 → 28 | 32 → 28 |
| navier-stokes, executable r--p #1 | 30,200 → 30,212 | 5,684 → 5,672 | 0 → 0 |
| navier-stokes, executable r--p #2 | 2,096 → 2,096 | 2,096 → 2,096 | 2,092 → 2,092 |
| navier-stokes, executable r-xp #1 | 69,576 → 69,648 | 15,240 → 14,700 | 0 → 0 |
| navier-stokes, executable rw-p #1 | 212 → 212 | 28 → 28 | 28 → 28 |
| navier-stokes, linear memory anonymous rw-p #1 | 48 → 48 | 0 → 0 | 0 → 0 |
| navier-stokes, linear memory file rw-p #1 | 336 → 336 | 336 → 336 | 140 → 140 |
| navier-stokes, program native image (includes runtime) r--p #1 | 4 → 4 | 0 → 0 | 0 → 0 |
| navier-stokes, program native image (includes runtime) r--p #2 | 2,772 → 2,772 | 2,384 → 2,388 | 0 → 0 |
| navier-stokes, program native image (includes runtime) r-xp #1 | 6,060 → 6,068 | 5,228 → 5,236 | 0 → 0 |
| navier-stokes, program native image (includes runtime) rw-p #1 | 84 → 84 | 0 → 0 | 0 → 0 |
| navier-stokes, program native image (includes runtime) rw-p #2 | 100 → 100 | 0 → 0 | 0 → 0 |

### A captured original RSS gap, attributed by mapping

The first matrix reproduced the original a1d78dc4 Richards gap. One complete
simultaneous peak pair had anonymous RSS 7,748 → 7,740 KiB and file RSS
22,096 → 24,176 KiB. This was the same production code as the final matrix;
only the added Rust regression test/build identity differs. The mapping
breakdown accounts for the entire 2,080 KiB file increase: executable text
+1,616, large read-only segment +992, native image -556, libm +28 KiB. The
relocation segment's anonymous COW pages are unchanged. The receipt retains
this pair separately from the final matrix.

| Mapping | Virtual KiB ref → cand | Resident KiB ref → cand | Anonymous KiB ref → cand |
| --- | ---: | ---: | ---: |
| executable r--p #1 | 30,200 → 30,212 | 4,992 → 5,984 | 0 → 0 |
| executable r-xp #1 | 69,576 → 69,648 | 8,008 → 9,624 | 0 → 0 |
| executable r--p #2 | 2,096 → 2,096 | 2,096 → 2,096 | 2,092 → 2,092 |
| executable rw-p #1 | 212 → 212 | 28 → 28 | 28 → 28 |
| native image total | 9,340 → 9,348 | 7,028 → 6,472 | 156 → 156 |
| libm total | 992 → 992 | 316 → 344 | 8 → 8 |

### Actual code/data growth and the identical-copy control

Wasm data-section payload sizes are unchanged for all three workloads. The
new helper/type/dispatch code adds roughly 1.4 KiB to portable Wasm. Compiled
whole-program images grow modestly; their `.rodata.wasm` initial-data image
sizes are unchanged. This is fixed feature code/type metadata, not an eager
heap, site-sized realm array or duplicated native cache. The earlier CLI ELF
section table remains applicable: native `.text` grows by 74,944 bytes,
`.rodata` by 1,152 bytes, `.data` and `.bss` are unchanged; other read-only,
relocation and TLS sections account for the rest of the 85,924-byte allocated
section increase. The Rust code includes builders for the new Wasm helpers;
there is no megabyte-scale data/image increase to explain the RSS gap.

| Workload | Portable Wasm ref → cand | Native image ref → cand | Image `.text` ref → cand | Image `.rodata.wasm` ref → cand |
| --- | ---: | ---: | ---: | ---: |
| raytrace | 1,587,074 → 1,588,530 | 9,280,312 → 9,286,200 | 6,348,800 → 6,352,896 | 557,056 → 557,056 |
| richards | 1,550,870 → 1,552,327 | 9,024,504 → 9,034,552 | 6,180,864 → 6,189,056 | 536,576 → 536,576 |
| navier-stokes | 1,551,518 → 1,552,974 | 9,035,768 → 9,049,872 | 6,201,344 → 6,209,536 | 532,480 → 532,480 |

A separate Richards control used the original a1d78dc4 candidate and a
byte-identical copy (matching SHA-256), with independent warmed caches and the
same EOF/mincore priming. Their anonymous peaks match within noise while
file-backed residency differs by megabytes. The original candidate's RSS gap
also reverses relative to the reference in this control. Thus the earlier
whole-process RSS rows do not establish additional private memory demand.
Residency depends on file/cache/mapping layout and PMD coverage, as described
in [startup-faults.md](startup-faults.md), rather than only section byte counts.

| Richards control | Anonymous peak KiB | File peak KiB |
| --- | ---: | ---: |
| reference | 7,740 | 22,932 |
| original | 7,736 | 21,236 |
| identical_copy | 7,744 | 24,064 |

### Revalidation

The template Browser selection passes **6 tests in each of native, threshold
2, and threshold inf modes**. Full JS regressions pass 1,732 cases; library
passes 591 tests (31 ignored); CLI passes 27. Both interpreter corpora pass
1,732 cases with `FERROSCRIPT_CHECK_ENCODE=1`; agent check and final CLI build
pass. All builds used the wrapper's default 4 GiB cap, with no killed build or
20 GiB retry. No Test262 runner or suite was run.

The fresh repository gate passes all 54 comparisons against the preserved
origin/main d0023457 build, with the same stricter 5% score / 15% compile
budgets. Its run peak RSS rows are explicitly beside the private-memory
comparison above; [all metrics](realm-templates-memory-gate.json) remain raw.


---

Raw evidence files over 30 KiB that this note links to are not on `main`. They are on branch `agent/realm-templates` at commit `be4016e4`.
