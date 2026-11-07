# Bowser floor: idle engine roots

Branch `agent/mem-retained`, based on merge `71bf9e51` of `test262/trunk`
(`9ac4339f`). One deliverable: make loaded engine-module ownership follow
live stores, and attribute the remaining fixed floor.

## Attribution

The preparation probe deliberately runs a seed using RegExp, Intl, Temporal
and normalization before measuring its input. The CLI's print(0) does not.
The seed's ASCII normalization takes the fast path: its warmed native modules
are RegExp, Intl and Temporal. Do not remove this seed or change the probe.

Release main binaries, fixed caches warm, input units cold, one compiler/Rayon
thread and quick units. Diagnostic snapshots at the first stdout write:

| Mapping group | Probe Rss / Private_Dirty KiB | CLI Rss / Private_Dirty KiB |
| --- | ---: | ---: |
| Host executable code | 12,076 / 0 | 7,260 / 0 |
| Host executable data | 4,592 / 592 | 3,080 / 1,280 |
| Runtime and entry native artifacts | 6,012 / 6,012 | 3,932 / 3,932 |
| RegExp / Intl / Temporal artifacts | 2,344 / 2,344 | 0 / 0 |
| Manifest | 1,080 / 1,080 | 356 / 356 |
| Anonymous mappings and stack | 4,840 / 4,824 | 3,692 / 3,676 |
| Other files | 2,236 / 72 | 2,384 / 60 |

These are **live mapping attribution**, not peak-RSS or checkpoint results.
The small LD_PRELOAD stdout hook adds diagnostic code/data. Cached files were
newly written; file-backed Private_Dirty includes dirty page-cache pages and
must not be mistaken for heap allocations or proof of relocation/COW writes.
The hook snapshots before and after glibc malloc_trim(0) in the probe: no
resident pages are released. Glibc arena trimming does not explain this gap.
Jemalloc is selected only by the CLI executable, not by a library feature.

An agent-profile counting-allocator diagnostic separately finds 3.6 MiB of
requested live Rust heap, 4.7 MiB anonymous Rss and 23.7 MiB executable Rss at
fixed-runtime-ready. Do not compare that profile's RSS to release gate values.
The public mutable Runtime.wasm Vec is still required by the public API;
the CLI uses a metadata-only runtime view. The probe retains both its public
runtime and fixed seed/empty artifacts. No second Wasmtime Engine is created.

Fresh release-main perf capture: 2,125 process user faults, with 411 memmove
leaf samples, 162 loader-relocation samples, 82 first minor-GC samples and
57 function-reference initialization samples. Release unwind paths are partial;
use the frame-pointer capture in [fault-sites.md](fault-sites.md) for reliable
callers: runtime image copy, Module::from_parts, type registration and engine
instantiation. Do not interpret faults times 4 KiB as allocation sizes/RSS.

Evidence and reproduction helpers are in `target/bowser-floor`: snapshot.c,
groups.py, probe-main/{live,trimmed}.smaps, cli-main/live.smaps,
probe-main/faults.{data,stacks,tsv}, and before/after counting-allocator logs.
Compile the diagnostic hook with `cc -shared -fPIC -O2`; preload snapshot.so
with FLOOR_SNAPSHOT_DIR pointing to an existing directory. FLOOR_TRIM=1 adds
the trim experiment. Use absolute FERROSCRIPT_CACHE_DIR paths with 0700 cache
directories and 0600 files. Copy only runtime-* files for a source-cold run.
All scratch is under this worktree's target directory.

## Change and costs

Previously a global cache strongly retained all loaded modules for four
Wasmtime engines, even after their last store was destroyed. The probe's seed
therefore left three engine modules mapped through every later preparation.

Now each embedding State allocates its four module slots only after first
successful engine loading. A bounded process cache holds at most 16 weak
module entries, prunes expired entries at lookup and checks exact Wasmtime
Engine identity before sharing. Overlapping stores share modules. The final
store owner's destruction drops the extra code/type roots. Guest instances
still retain Wasmtime's own module references for their lifetime.

Per store: an eight-byte optional owner field, a 32-byte slot allocation when
an engine loads, and one Arc wrapper per shared live module. No guest data,
wire format, lazy cache identity or script source ownership changes. No new
background worker, timer, guest crossing or hot guest-call branch is added.
The process index retains at most 16 weak wrappers and 16 index entries
(under 1 KiB of payload on x86_64, excluding allocator overhead). Expired
wrappers contain no live Module or Engine. Guest code bytes are unchanged.

Sequential stores with no overlap now reload native modules from the existing
private cache. If that cache is unavailable, they recompile. This is the main
performance risk; active-store sharing and disk-cache compatibility remain.
An engine module itself can stay alive through a Wasmtime instance even if
host State is extracted; the weak sharing index may then miss it, safely.

## Validation and handoff

Agent-profile attribution after the change: warmed engine-artifact Rss at
fixed-runtime-ready is 2,240 -> 0 KiB. Requested live Rust heap is
3,776,097 -> 3,660,314 bytes (-113 KiB). This confirms removal of the roots;
it is not evidence of lower release peak RSS. Executable residency also varies
with layout between these diagnostic binaries, so total RSS is not attributed
solely to this change. Raw smaps are in smaps-{before,after}-warm/000.smaps.

Focused Rust checks cover overlapping store owners, last-owner destruction,
reload, distinct Engine registries, actual first-use module installation,
all four engines and unavailable-host behavior. See test-engines.log.
An initial filter placed before `--` started an unfiltered lib run; it was
terminated and replaced with focused invocations. No checkpoint suite passed
or is claimed here. Run the integrator's normal lane-check after this commit.

Integrator Test262 directories: `built-ins/RegExp/prototype/test`,
`built-ins/String/prototype/normalize`, `intl402/NumberFormat`,
`built-ins/Temporal/Instant` (choose the lane-check selections as appropriate).
No Test262 runner, adapter, gate, agent script or progress ledger was edited.

The <=20 MB preparation peak target is **not established**. Dropping idle
roots reduces retained mappings, but cannot erase the seed's earlier high-water
mark. The remaining large difference is executable code and runtime/entry
artifacts, rather than allocator slack. A broader code-locality/shared-entry
change needs release mapping and instruction evidence; extending a CLI-only
linker hint to the probe would not improve Bowser's embedded library.

Leave print(0), dom-shim, base and page peak/fault/instruction measurements to
the integrator, as requested. No four-workload improvement is claimed.
