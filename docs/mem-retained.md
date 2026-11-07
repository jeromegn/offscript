# Fault attribution and lazy-link metadata

Branch: `agent/mem-retained`; resumed after the accidental interruption.
Attribution commit: `8f5f9926`; latest trunk merged by `41f2d596`.
See [fault-sites.md](fault-sites.md) for per-path ownership, counts and allocator
selection. The full fault-path TSVs and raw captures remain in
`target/fault-sites/` in this worktree for the other lanes.

## Cost and change

The cold CLI page serializes a ScriptUnit into an intermediate Vec, then copies
that byte string into outer LazyScriptUnit metadata. The outer Vec can also
reallocate while appending descriptors. The fault trace attributes 1,106 faults
to inner serialization and 1,236 to the outer bulk copy, plus 243 to outer
serialization/growth. These are separate first-touch samples, not a prediction
that all of those faults can disappear.

Lazy metadata now counts its nested fields with postcard's Size flavor, reserves
one final Vec, and serializes the fields directly into it. Bulk data and encoded
descriptors use serialize_bytes, so sizing reads lengths without walking their
bytes. Names, dependencies and sites are visited twice; descriptor encoding and
the one final payload copy remain. No cache, pool or retained capacity is added.
The temporary nested unit Vec and final-buffer growth are removed.

The bytes remain identical to lazy-link-v1, including the nested byte-string
length. ScriptUnit uses the same field tuple as before. No unit format or cache
identity changes; old cache entries remain readable.

## Recovered measurements

These measurements survived the interrupted session: release before/metadata
binaries, three alternating pairs, CPU 10, one compiler/Rayon thread, quick
units, fixed runtime/engine caches warm and script cache cold. Exact stdout was
checked. Evidence: `target/fault-sites/metadata-cli.json`, binaries `cli-before`
and `cli-metadata`, fixture `page.js` matching e2e.py's concatenated page.
The later trunk merge changes parser handling and was not remeasured here;
these numbers isolate the metadata change on the earlier merged base.

Direct-child wait4 medians (RSS in KiB; CPU time in ms):

| Workload | Process faults before -> after | Peak RSS before -> after | User before -> after | Sys before -> after |
| --- | ---: | ---: | ---: | ---: |
| print(0), CLI | 1,557 -> 1,558 | 18,144 -> 18,152 | 3.637 -> 3.836 | 5.399 -> 4.771 |
| page, CLI | 22,251 -> 21,052 | 83,196 -> 78,148 | 147.201 -> 141.738 | 45.987 -> 38.913 |

Page process faults decrease 5.39%; peak decreases 6.07%. Small-script memory
and faults are effectively flat. Timing is noisy on the shared host.
Separate perf-stat runs (not wait4 totals including perf's own overhead):

| Workload | Process faults before -> after | Instructions before -> after | Cycles before -> after |
| --- | ---: | ---: | ---: |
| print(0), CLI | 1,544 -> 1,543 | 46,085,793 -> 46,023,248 | 20,139,924 -> 20,060,228 |
| page, CLI | 21,599 -> 20,405 | 1,171,165,783 -> 1,169,101,842 | 715,342,943 -> 720,002,181 |

Page cycles +0.65%; no cycle improvement is established. ELF bytes decrease
88,905,928 -> 88,903,560. The summary printer in measure-cli.py failed because
perf named its event page-faults:u; all runs and the saved JSON completed, and
the medians above were recovered from that JSON without rerunning workloads.

The unchanged tier0_prepare probe never calls link_metadata, so base.js process
and windowed preparation improvements are **not expected or claimed** for this
win. Its attribution baseline remains 20,795 process / 17,839 total-window
fault samples (frame-pointer instrumented); do not compare those with unmodified
release performance numbers. No new checkpoint measurements were run after
resuming, per the lane instructions. The integrator should measure the merged
head for base.js, print(0), and the page, including windowed counters.

## Validation and handoff

The focused metadata regression checks byte-for-byte legacy encoding with
nonempty names/dependencies and payload sizes 0, 127, 128, 16,383, 16,384 and
1 MiB, exact requested capacity, and a real LazyScriptUnit restore/reencode.
All four source-ownership/metadata tests pass. The restored namespace test
passes across both optimization settings and independent/dependent units.
`git diff --check` and `scripts/agents.py check --path .` pass. An initial
misplaced test filter started the full library suite; that run was stopped
and is not claimed as a completed check. No Test262 run was needed for this
serialization-only change.

Test262 directories for lane-check: `built-ins/Function/prototype/toString` and
`language/function-code`; serialization itself is covered by the Rust tests.
No Test262 runner, adapter, agent scripts, gates or progress ledgers changed.

The QuickJS-NG fault target is still unmet. This change removes CLI cache-write
scratch; the required guest-memory copy (about 1,100 base/page faults), probe
source/runtime copies, parse/semantic first touches and emitter allocations
remain. mem-prep owns parse/semantic/catalog; prep-wall owns emitter, setup,
placement and encoding. A guest zero-copy design requires different Wasm memory
ownership and must preserve independent realms; it is not a local buffer fix.
The gate uses System/glibc, matching the inspected Linux Bowser build. CLI
jemalloc results cannot be transferred numerically to that probe configuration.
