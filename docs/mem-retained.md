# Map immutable native function locations

Based on `ec59c534`, after the required `git merge test262/trunk`.
The rejected mapped-name change was already reverted on trunk. Optional engines
and fixed entry templates remain strongly resident for the process lifetime.

## Change and cost model

Core native modules now encode function locations as an aligned, fixed-width
little-endian `.wasmtime.func_locs` section. Loading a cached module borrows this
immutable array and retains its `CodeMemory` owner, avoiding per-entry postcard
decoding and an owned array. Freshly compiled modules switch to the same view
once their artifact exists. No embedder flags or probe changes are required.

Namespace, sparse-index and source-location maps retain their existing format.
Older artifacts without the section, big-endian target artifacts and components
keep the owned representation. General table serialization still includes all
locations, including for mapped tables. Section size/alignment are checked;
`FunctionLoc` has an asserted 8-byte C layout. No borrowed pointer escapes its
retained owner, and there is no new cache or ownership cycle. The tiered lazy
cache identity is bumped.

A lookup adds an inline owned/mapped selection. Startup saves the substantially
larger decoding loop. Compilation writes one exact-capacity fixed-width buffer,
then frees the original owned locations when installing the mapped view.
The fixed-width artifact data can be larger than postcard data; it is shared,
reclaimable file-backed memory rather than private heap.

## Attribution and measured effects

Scratch and matched binaries are under `target/mapped-locations/`. Measurements
use release builds, warmed native caches, CPU 14 under the host measurement
lock. Instrumented holds/trims and malloc interposition are excluded from CPU
and RSS performance runs. Control is current trunk, candidate changes only this
array representation. These measurements do not isolate a cold native compiler
scratch peak.

Matched print(0), output checkpoint / after three seconds idle:

| KiB, except requested malloc bytes | Before | After |
| --- | ---: | ---: |
| Private dirty, live checkpoint | 3,852 | 3,764 |
| Main malloc arena private dirty after idle | 2,216 | 2,128 |
| Allocated arena chunks, live checkpoint | 2,242 | 2,158 |
| Free arena capacity, live checkpoint | 270 | 266 |
| Other malloc mapping (owned names) | 148 | 148 |
| Requested malloc bytes live | 2,148,232 B | 2,062,587 B |
| Requested malloc bytes peak | 2,156,217 B | 2,070,572 B |
| Private dirty after teardown and idle | 2,180 | 2,168 |

The owned runtime Wasm image is absent: this consumer already uses
`RuntimePreparation`. The remaining live private mappings include about
460 KiB guest memory, 568/572 KiB executable relocations, stacks and smaller
runtime mappings. Logical allocated/free arena bytes overlap resident arena
pages and must not be added as independent physical measurements. Additional
live-checkpoint trimming reclaims no pages. Requested malloc peak is only
7,985 B above live bytes in both builds; this warmed measurement does not
show the previously hypothesized multi-MiB temporary malloc spike.

Requested live heap falls **85,645 B** and observed print private dirty falls
**88 KiB**. Malloc allocation traffic falls 3,961,669 -> 3,875,849 B, with ten
fewer allocations. The first cold-source base.js output/idle profile shows
private dirty 33,584/27,900 -> 33,016/27,284 KiB. Live allocated arena chunks
fall 87,184 B; the larger resident delta also includes allocator layout/free
capacity differences and is not claimed as an equivalent live-data saving.
A second base profile reverses the resident delta: output/idle private dirty
33,048/27,444 -> 33,496/27,804 KiB, while live allocated arena chunks still
fall 85,552 B. Thus the live-heap reduction carries through to base, but a
base private-resident or peak reduction is not established.

Seven interleaved whole-process print pairs: instructions
**64.361M -> 63.451M (−1.41%)**, cycles 33.027M -> 31.860M (−3.53%).
A second seven-pair batch confirms instructions 64.361M -> 63.445M (−1.42%)
and cycles 30.667M -> 29.922M (−2.43%). This is a small private-memory saving
with a reproducible startup CPU improvement, rather than a CPU tradeoff.

Seven preparation-window pairs, Bowser config, before/after:
base instructions 893.333M/893.237M; TS 1,356.607M/1,356.525M.
A fresh seven-pair repeat gives 893.335M/893.141M and
1,356.601M/1,356.508M. Base cycles change +0.53% then −0.87%; TS cycles
change −4.14% then −0.70%. These small instruction reductions do not establish
a preparation wall-time improvement. CLI-config instruction counts also fall.

Seven interleaved RSS runs, least peak KiB before/after:
print 32,204/32,064; base 62,188/61,880; TS 86,096/86,036.
All differences are below the host's RSS noise bound; no peak-RSS win is claimed.

Seven-run `vs-quickjs.py`, candidate / QuickJS-NG:

| Workload | Wall seconds | Peak MiB |
| --- | ---: | ---: |
| print(0) preparation | .014 / .002 | 31.1 / 3.5 |
| base preparation | .141 / .175 | 60.4 / 34.9 |
| TS preparation | .238 / .255 | 83.4 / 66.2 |
| CLI page | .161 / .183 | 64.7 / 35.0 |

External main symlinks still resolve to `52039e5e`. Its separate seven-run batch
has print .013 s / 32.4 MiB, base .137 / 61.1, TS .230 / 84.8, and page
.170 / 63.8. Three preparation-window pairs against external main give base
895.648M/893.214M instructions and TS 1,351.692M/1,356.554M. These comparisons
include intervening trunk/frontend changes; only the matched control isolates
this change. Probe ELF grows 78,280 B (0.12%).

## Validation and handoff

Focused Rust tests `mapped_function_locations_preserve_lookup_and_owner` and
`quick_units_link_serialize_and_run` pass. The first checks dense and sparse
keys, absent functions, reverse lookups, source locations, serialization and
owner release. `tier0-eval-release` JS regression passes. Test262
`built-ins/RegExp/prototype/test`: **90/90 variants pass at both settings**,
including `FERROSCRIPT_AGENT_TEST_OPTIMIZED=1`; use this directory for lane-check.
`git diff --check` and `scripts/agents.py check --path .` pass.
An initially misplaced test filter started all library tests; that run was
stopped and both intended tests were rerun with explicit `--` filters.
No checkpoint gates or full corpora were run.

This does not meet the 25 MiB peak or 2 MiB private-dirty targets. Larger module
and type tables still require separation of immutable artifact metadata from
engine-specific canonicalized references. Their current mutable representation
cannot safely be mapped wholesale. This change establishes a measured mapped
array path without expanding that redesign or weakening fixed-engine retention.
