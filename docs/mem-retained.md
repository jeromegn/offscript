# Load native module names directly from artifact sections

Based on `03f69716`, after the required merge of `test262/trunk`.
Optional engines and fixed entry templates retain their process-lifetime roots.

## Attribution before the change

Release Bowser-config probe, Linux/glibc, warmed runtime caches, CPU 14 under
its measurement lock. Diagnostics and matched binaries are in
`target/private-tables/`; instrumented profiles are excluded from CPU/RSS runs.
The control is this session's trunk build, not an older external main binary.

At the print(0) output checkpoint, private dirty is **3,760 KiB**. Physical
attribution: main malloc arena **2,124 KiB**, separate owned-name malloc mapping
**148 KiB**, other private mappings **1,488 KiB** (including **460 KiB** guest
memory and **572 KiB** executable relocations). The owned runtime Wasm image
is **zero**: this consumer already uses `RuntimePreparation`.

Logical glibc allocated arena chunks are **2,157 KiB**, with **267 KiB** free
capacity; after idle they are 2,125/175 KiB. These logical sizes overlap the
physical arena pages and must not be added to the physical attribution.
An additional output/idle `malloc_trim(0)` reclaims no pages. The existing
release policy is working; free capacity is not a demonstrated large lever.

Malloc interposition gives **2,062,586 B live / 2,070,571 B peak** requested
memory. A size histogram and allocation-stack groups identify about 195 KiB
in packed native module strings and their owned end-offset array. This warmed
malloc peak is only 7,985 B above live bytes; it does not demonstrate the
previously hypothesized multi-MiB temporary malloc spike. Cold native compiler
scratch and shared/file-backed resident pages are separate costs.

## Change and cost model

Core native artifacts now contain `.wasmtime.module_names`: a little-endian
u32 count, u32 end offsets in Atom order, and concatenated UTF-8 text. The
ordinary postcard module metadata omits this duplicate payload. Loading checks
UTF-8, boundaries, monotonic offsets, total size and name uniqueness, then
builds the usual hash lookup index over the mapped strings. There is no
per-string deserializer source-range check or TLS state, unlike the reverted
mapped-name experiment. No embedder flag or probe change is required.

Freshly compiled modules verify that the section matches their existing Atom
order and retain their already-built hash index when installing the mapping.
This avoids recurring hash-index allocation and rebuilding. Compilation emits
one exact-capacity names buffer instead of inline postcard names; the buffer
is freed with the object builder. The slightly wider offset encoding becomes
shared, reclaimable artifact data rather than private heap.

Each mapped pool retains its immutable `CodeMemory` owner. Clones share this
storage but own their inserted strings and lookup index; subsequent mutation
and rehashing preserve Atom identity. There is no ownership cycle or new cache.
General serialization still emits the complete ordinary string sequence.
Older artifacts, components, big-endian target compilation and pools exceeding
the compact encoding's limits retain the owned path. The tiered lazy cache
identity is bumped to v112.

## Measured effects

Final matched print(0), control / candidate:

| Metric | Before | After |
| --- | ---: | ---: |
| Output private dirty, KiB | 3,760 | 3,576 |
| Main malloc arena private dirty, KiB | 2,124 | 2,084 |
| Owned-name malloc mapping, KiB | 148 | 0 |
| Other private mappings, KiB | 1,488 | 1,492 |
| Allocated arena chunks at output, KiB | 2,157 | 2,114 |
| Free arena capacity at output, KiB | 267 | 266 |
| Requested malloc live, B | 2,062,586 | 1,865,534 |
| Requested malloc peak, B | 2,070,571 | 1,873,519 |
| Allocation traffic, B | 3,875,547 | 3,313,030 |
| Private dirty after teardown + idle, KiB | 2,156 | 2,156 |

Thus requested live/peak memory falls **197,052 B**, allocation traffic falls
**562,517 B**, and live private dirty falls **184 KiB**. An earlier matched
profile gives 188 KiB less private dirty. The runtime image remains absent;
other private mappings and teardown floor are essentially unchanged. Additional
live-checkpoint trimming still reclaims no pages.

For base.js, output private dirty falls **33,344 -> 33,152 KiB** and idle
private dirty **28,240 -> 28,024 KiB**. Live allocated malloc storage falls
**195,952 B**, consistent with the floor saving carrying into the larger
workload. The earlier profile also gives a 192 KiB output reduction.

Seven interleaved startup pairs: instructions **63.550M -> 62.801M (-1.18%)**,
cycles **30.990M -> 30.341M (-2.09%)**. The earlier prototype batch gives
-1.22% instructions and -3.32% cycles. This saves startup CPU as well as private
memory, rather than trading CPU for a sub-MiB saving.

Seven preparation-window pairs, Bowser config: base instructions
**882.687M -> 880.140M**, cycles **468.409M -> 461.697M**; TS instructions
**1,347.083M -> 1,343.467M**, cycles **863.510M -> 854.050M**.
A second seven-pair batch confirms Bowser instructions 882.653M/880.149M
and 1,347.028M/1,343.503M, with cycles 486.927M/481.980M and
846.718M/819.788M. CLI-config instructions fall in both batches; cycles vary
but improve for both sources in the repeat. Repeated startup pairs give
63.544M/62.801M instructions and 28.103M/27.500M cycles.

Seven interleaved `rss-measure.py` runs, least peak KiB before/after:
print **29,796/32,280**, base **59,740/58,400**, TS **83,028/82,720**.
These differences are below the host's RSS noise bound; no peak-RSS win is
claimed. Probe ELF size falls 8,168 B (0.013%).

External main symlinks still resolve to `52039e5e`. Three preparation-window
pairs against it give Bowser base instructions **895.648M/880.112M**, TS
**1,351.561M/1,343.465M**. These comparisons include intervening trunk changes;
only the matched control isolates this change. Its repeated seven-run
vs-QuickJS batch gives main print .013 s / 31.2 MiB, base .130 / 60.0,
TS .222 / 80.8, and page .164 / 64.0.

Seven-run `vs-quickjs.py` repeat, candidate / QuickJS-NG:

| Workload | Wall seconds | Peak MiB |
| --- | ---: | ---: |
| print(0) preparation | .013 / .002 | 29.8 / 3.5 |
| base preparation | .132 / .168 | 58.8 / 35.0 |
| TS preparation | .225 / .242 | 81.7 / 66.2 |
| CLI page | .164 / .170 | 64.6 / 35.1 |

The first batch had a QuickJS page outlier (.553 s); the repeat above is more
representative. The matched instruction/private-memory results establish this
change's benefit; these sequential wall comparisons are sensitive to host load.

A delivery rebuild after extending the rehashing test has byte-identical CLI
text sections; another print profile gives 3,580 KiB private dirty, and startup
instructions/cycles 63.548M/62.793M and 28.974M/27.966M.

## Validation and next step

Focused Rust tests `artifact_module_names_preserve_atoms_and_owner` and
`quick_units_link_serialize_and_run` pass. The names test checks Atom identity,
UTF-8, malformed sections, serialization, mutation/rehashing, cloning and owner
release. `tier0-eval-release` JS regression passes. Test262
`built-ins/RegExp/prototype/test`: **90/90 variants pass at both settings**,
including `FERROSCRIPT_AGENT_TEST_OPTIMIZED=1`; use this directory for lane-check.
`git diff --check` and `scripts/agents.py check --path .` pass.
No checkpoint gates or full corpora were run.

This does not meet the 25 MiB peak or 2 MiB private-dirty targets. Remaining
private memory includes owned module/type/export metadata, manifest indexes,
instance/function-reference state, guest memory and executable relocations.
The larger canonicalized type tables still need immutable artifact storage
separated from engine-specific references; they cannot simply borrow portable
serialized bytes. Preserve optional-engine and fixed-template residency.
