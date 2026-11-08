# Native module names backed by their artifact

Base: `b2617209` after merging `test262/trunk`. This session changes live
private memory, without releasing optional engines or fixed entry templates.
Those keep strong process-lifetime roots. No allocator policy change.

## Attribution

Release Bowser-config probe, Linux/glibc, warmed runtime/native caches, CPU 14
under the host measurement lock. Control is built from the merged base;
external main probe/CLI symlinks resolve to `52039e5e`. Scratch and raw results:
`target/mapped-names/`, with smaps snapshots in
`target/private-resident/mapped-{before,after}*/`.

A preload diagnostic snapshots the live realm at output, holds it three seconds,
then snapshots destruction and another idle interval. Diagnostic trims/holds
are excluded from performance runs. A separate malloc interposer records
requested live/peak sizes and a size histogram; its own bookkeeping is excluded.

| print(0), live output | Control | Candidate |
| --- | ---: | ---: |
| Live requested malloc bytes | 2,148,036 | 1,996,080 |
| Peak requested malloc bytes | 2,156,021 | 2,004,065 |
| Total requested allocation traffic, bytes | 3,961,472 | 3,444,239 |
| Live glibc arena chunks, KiB | 2,242 | 2,242 |
| Free glibc arena capacity, KiB | 270 | 266 |
| Other glibc malloc mappings, KiB | 148 | 0 |
| Owned runtime image bytes | 0 | 0 |
| Total private dirty, KiB | 3,852 | 3,696 |

Resident split: the principal malloc arena has 2,216 / 2,212 KiB private dirty;
the separate packed-name malloc mapping has 148 / 0 KiB; other mappings have
1,488 / 1,484 KiB. Other includes guest/GC mappings, stacks, executable and
native-artifact COW pages. The arena's live chunks and freed capacity cannot be
assigned independently to resident pages: logical malloc sizes are not RSS.
This is a live-buffer saving, rather than reclamation of freed allocator pages.
Idle teardown private dirty is essentially unchanged (2,184 / 2,176 KiB).

Base.js output private dirty was 33,428 / 33,284 KiB, but heap layout and reuse
capacity account for part of that difference. Its malloc mappings lose exactly
148 KiB and live arena chunks lose about 1.7 KiB. Claim the shared name-buffer
saving, not a larger workload-wide resident improvement.
The instrumented warmed print malloc peak is only about 8 KiB above live data;
there is no demonstrated large transient malloc spike in this run. It is not
an attribution of cold native compilation or a measurement of peak private RSS.

## Change, cost, compatibility

Wasmtime's cached-module decode previously packed interned names into an owned
UTF-8 allocation, copying strings already present in its native artifact.
`Module::from_parts` now supplies its immutable `Arc<CodeMemory>` during
metadata deserialization. String pools retain that owner and store checked
32-bit start/end ranges instead of copying name payloads. A range is eight
bytes, matching the previous 64-bit end offset; no second index is retained.
This removes about 152 KB live/peak requested allocation and 517 KB startup
allocation traffic. It applies by default to library embeddings and the CLI.

The scoped deserialization source is thread-local and restores its predecessor
on normal return, errors and unwinding. There is no global artifact cache or
new worker. Owners live with their pools, including explicit pool clones, and
drop with the last pool; no cycle back from CodeMemory to module metadata.
A clone shares immutable native storage and independently owns later inserts.
A pool clone can therefore retain its backing artifact until it is dropped.

Unrelated inputs, non-borrowing decoders, out-of-range offsets, no_std builds,
and newly inserted strings keep owned storage. Mixed borrowed/owned input
materializes its earlier ranges before releasing the owner. Duplicate sequences
still preserve first-occurrence interning. Atom identity/order, lookups,
mutation, cloning and serialization are preserved. The serialized native/unit
formats are unchanged, so no unit cache identity bump is needed.

The source scope's unsafe contract requires stable immutable bytes until the
last owner is dropped. CodeMemory pins its immutable metadata section; postcard
validates each borrowed UTF-8 string. Reads then avoid revalidating the same
strings on every hash/index access. No references acquire an erased lifetime;
returned slices borrow the pool's retained owner. The first checked-read
prototype added 3.5% startup instructions and was superseded for this reason.

## Validation and performance

Release binaries built only with `scripts/agent-cargo.sh rustc --release`.
Focused checks cover Unicode/empty names, atom order, duplicates, index growth,
independent insertion, owner/clone lifetime, unrelated and mixed JSON fallback,
nested unwind recovery, native serialize/deserialize/execute, and the single
`tier0-eval-release` JS regression. Selected Test262 directory for lane-check:
`built-ins/RegExp/prototype/test`: 90/90 pass at ordinary and optimized settings.
All four focused Rust tests and the single JS regression pass.
An accidental unfiltered unit invocation was stopped and rerun with `--` filters.
No checkpoint gates, full corpus or full Test262 runs were requested.

Seven interleaved rss-measure runs, exact control / final candidate:

| Bowser workload | Peak RSS KiB (least) | CPU ms (median user + sys) |
| --- | ---: | ---: |
| print(0) | 32,064 / 31,320 | 14.60 / 13.98 |
| base.js | 62,044 / 61,276 | 144.08 / 146.49 |
| typescript.js | 85,820 / 85,364 | 245.89 / 244.15 |

These RSS deltas are below the host's small-process noise bound; no startup
peak-RSS win is established. Seven whole-process print pairs: instructions
64.349M / 64.949M (+0.93%), cycles 30.761M / 31.142M (+1.24%). Remaining
cost is checked range construction and mapped-owner/range dispatch on reads.

Five prepare-measure samples against external main (Bowser total window):
base instructions 895.744M / 893.212M, cycles 543.971M / 516.123M;
TS instructions 1,351.630M / 1,357.170M, cycles 960.916M / 932.625M.
That window excludes startup and the external baseline predates unrelated trunk
changes; these numbers do not isolate this ownership change.

Final seven-run vs-quickjs.py, candidate / QuickJS-NG:

| Workload | Wall seconds | Peak RSS MiB |
| --- | ---: | ---: |
| print(0) | .014 / .002 | 30.9 / 3.6 |
| base.js prepare | .143 / .169 | 60.0 / 35.0 |
| TS prepare | .242 / .251 | 83.1 / 66.3 |
| CLI page | .181 / .198 | 64.2 / 35.1 |

External main's separate batch: print .014 s / 31.2 MiB; base .150 / 60.5;
TS .244 / 84.0; page .212 / 64.1. Wall times are noisy across batches.
Nine interleaved page pairs against exact control, fixed caches warm and script
units cold: wall .1927 / .1881 s; CPU 188.06 / 181.31 ms; RSS least
65,468 / 65,108 KiB. No runtime speed improvement is established.
ELF growth: probe 71,256 bytes (0.113%), CLI 53,000 bytes (0.062%).
`git diff --check` and `scripts/agents.py check --path .` pass.

## Limits and next step

The 25 MiB peak and 2 MiB live private-dirty targets remain unmet. Most remaining
live malloc is native module/type metadata and VMContext, rather than unused
runtime-image bytes or freed capacity. Broader mapped metadata tables are the
next larger lever: the preceding histogram measured 71 KB function locations,
66 KB module metadata, 65 KB function types and 56 KB Wasm subtypes among its
largest allocations. Such tables need an explicit immutable artifact layout;
this session establishes name mapping without changing the artifact format.
