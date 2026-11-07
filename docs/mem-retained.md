# Bowser floor: metadata-only embedding preparation

## Floor split first

Paired warmed print snapshots at the probe's JSON write, before dropping live
objects, show the following resident mappings (MiB):

| Category | Owned API | Adopted API |
| --- | ---: | ---: |
| Host executable text | 11.69 | 11.97 |
| Native Wasm executable mappings | 5.96 | 5.44 |
| System executable mappings | 1.70 | 1.73 |
| Anonymous mappings excluding guest memory | 4.24 | 2.75 |
| Guest linear memory and GC | 0.75 | 0.75 |
| Other mapped data, including private COW pages | 9.52 | 7.43 |
| Total snapshot residency | 33.86 | 30.06 |

The separate 1,528 KiB anonymous runtime-image allocation disappears. Other
file-mapping residency varies; only that image allocation is attributed. Guest
linear memory includes file-backed COW initialization. These are mapping
residency snapshots, not process peaks or requested allocation bytes. The
LD_PRELOAD observer only copies `/proc/self/smaps` on the first stdout write;
performance measurements do not load it. Scratch: `target/floor-native/`.

**The 24 MiB / 1.2k-fault target remains unmet. Peak RSS remains noisy; no
reliable peak-RSS or broad speed win is claimed.** This change removes a
retained image and reduces startup faults when the embedder adopts the API.

## Change and adoption

`units::runtime_preparation` returns a cloneable `RuntimePreparation` handle
with immutable manifest access and ordinary/lazy/page/dynamic compilation.
`handle.module(engine)` loads native code without an owned runtime Wasm Vec;
`handle.prepare_tier0_entry(engine, full)` prepares the fixed entry.
See [embedding-runtime-preparation.md](embedding-runtime-preparation.md).

The old `runtime()` and mutable `Runtime.wasm` API are unchanged. Asking for
that owned view still materializes its Vec; asking for the preparation handle
afterward reuses it. Metadata-first and owned-first requests keep their prior
identity and independence rules. No new global cache or Wasm format is added.

On a native-cache miss, compilation borrows a temporary read-only file mapping.
If mapping fails it uses positional reads; cacheless metadata construction transfers its encoded Vec to the process
image, which compilation borrows through an Arc. The temporary mapping/owner is released
after compilation. The CLI's `script_runtime_module` adopts this fallback too.
Native hits invoke no byte provider and add no image allocation or global lock.

**Bowser must adopt the new calls for the preparation-fault reduction.** The
repository's `tier0_prepare` probe is unchanged and still uses the owned API.
An uncommitted measurement copy changes only the API acquisition/module/entry
calls and passes its manifest to the optional entry experiment. Engine warming,
source ownership, compilation, instantiation, linking, and measured phases are
preserved. Its generator and source are under `target/floor-native/`.

Optional engines are already lazy, and native artifacts are already mapped.
The probe deliberately warms all four engines; that workload remains intact.
Prior linker opt-ins remain documented in `embedding-startup-layout.md`; none
are enabled for these comparisons.

## Measurements

Merged `test262/trunk` at `750a980f`. Release-equivalent control/candidate builds
use `agent-cargo.sh` with the overrides in `target/floor-native/build*.sh`.
Measurements use CPU 14 or 15 under the corresponding host measurement lock,
one compiler/Rayon thread, fixed caches warmed, and script preparation cold.
The last pass runs without this lane's builds or tests. Compilation is excluded
from runtime metrics. Supplied-main comparisons include prior merged changes.

Fifteen interleaved `rss-measure.py` repetitions, median faults / least peak KiB:

| Source | Unchanged owned probe | Adopted API |
| --- | ---: | ---: |
| print(0) | 2,156 / 32,640 | 1,755 / 33,668 |
| base.js | 16,515 / 72,272 | 16,095 / 73,388 |
| typescript.js | 23,717 / 98,104 | 23,153 / 99,088 |

CPU-15 repeat faults: 2,177→1,768, 16,531→16,178, 23,578→23,236.
Print/base reductions repeat; TS has additional allocator variation. Paired
user+sys ms: 15.6→15.1, 170.3→171.9, 262.5→260.0. Peak-RSS differences
remain below the host's roughly 3 MiB uncertainty in these interleaved runs.

Seven-run `vs-quickjs.py`, faults / least peak MiB (QuickJS from adopted run):

| Preparation | Supplied main | Owned probe | Adopted API | QuickJS-NG |
| --- | ---: | ---: | ---: | ---: |
| print(0) | 2,163 / 32.2 | 2,155 / 33.8 | 1,825 / 29.9 | 231 / 15.7 |
| base.js | 16,522 / 71.4 | 16,512 / 73.1 | 16,177 / 69.0 | 8,603 / 34.9 |
| typescript.js | 23,725 / 95.9 | 23,715 / 97.9 | 23,223 / 93.5 | 16,637 / 66.2 |

CLI page: supplied main 16,567 faults / 64.8 MiB; candidate 16,480 / 65.2;
QuickJS 8,652 / 35.1. Both candidate probe runs use the same CLI; no page
improvement is attributed. Sequential clocks vary strongly, and RSS minima
conflict with the interleaved run. Neither establishes a broad speed/RSS win.

Three Bowser `prepare-measure.py` total windows, owned→adopted:
base instructions 878,350,006→878,384,266; TS 1,335,257,271→1,335,234,415.
Cycles 1,048,464,733→1,141,600,842 and 1,134,225,574→1,018,278,325;
user-window faults 12,995→12,997 and 17,078→17,076. The fixed-floor cut is
outside this preparation window; no algorithmic preparation-work win is claimed.
Wasm stays 285,282 / 355,899 bytes; shared native entry text stays 4,096 bytes.
The unchanged probe ELF grows 1,776 bytes and CLI ELF 3,744 bytes (<0.01%).
The API-adopted probe adds another 18,632 bytes of host code/data in total ELF.

## Validation, risk and next step

The focused library test passes: two concurrent compiler threads request
metadata/owned views in opposite orders, drop a cloned handle's original owner,
compare emitted units, load native code, and execute a closure with reflection.
The filtered independent corpus `regexp-engine.js` passes at threshold 2.
Fresh-cache seed runs exercise native compilation from a file mapping; a
cache-disabled Bowser smoke run exercises the shared owned-image fallback and
engine warming. The page and preparation measurement harnesses complete.
No checkpoint gates, full corpora, or Test262 were run. `agents.py check --path .`
and `git diff --check` pass. Suggested lane-check directories:
`built-ins/Function/prototype/toString` and `built-ins/RegExp/prototype/test`.

Risk: adoption is explicit; old callers keep the owned-image cost. Positional
read fallback still allocates when mmap fails. Cacheless builds retain their
canonical process image; compiler-thread metadata caches retain their existing
configuration bounds. Runtime-id/integrity checks and native-cache keys remain.
Next: adopt the API in Bowser, then profile the remaining ~1.8k print faults.
Host executable text and native-runtime metadata remain larger costs than the
remaining guest memory; the snapshots do not justify removing required warming.
