# Per-process startup memory

Base: `57758b48`, branch `agent/mem-retained`. No unit/Wasm format change.
This session targets the fixed bootstrap work repeated by independent-script
hosts, rather than changing the parser or GC policy.

## Attribution and cost model

Raw mapping evidence and measurements are in `target/mem-retained/session4/`
(uncommitted). The diagnostic example can now save `/proc/self/smaps` at each
phase with `FERROSCRIPT_MEMORY_SMAPS_DIR=/absolute/private/path`. It reports
GC base/space ranges and linear-memory addresses alongside table counts.
`PROBE_CONFIG=bowser` selects the preparation probe's engine settings.
Diagnostic reads/allocations are excluded from performance measurements.

A cold-source CLI snapshot of `print(0); while (true) {}` had 17,752 KiB of
resident executable text, 5,200 KiB of executable data/rodata, approximately
9,664 KiB of mapped runtime native artifacts, and about 6 MiB anonymous RSS.
File fault-around makes the exact artifact/text residency noisy; these are
resident pages, not mapping sizes. On a source-cache hit, host text was only
6,836 KiB. These are attribution snapshots, not terminating-script peaks.

In the self-smaps diagnostic, engine construction added about 2 MiB RSS,
including only 104 KiB anonymous. Most of that delta was host code/data.
Thus deferring compiler construction alone cannot remove the larger cold
native-compilation footprint. Native wrappers for the fixed bootstrap were
still compiled in each fresh preparation-probe process, touching Cranelift
code and leaving allocator capacity despite an already cached runtime.

The earlier bootstrap census has about 454 KiB occupied GC data, three code
tables of 1,427 entries each, 64 register roots and one cached constant.
The table element buffers are tens of KiB, not multi-megabyte commitments.
The 8 MiB GC capacity and large stack mappings are demand-paged reservations;
shrinking them without resident-page evidence would not establish a win.
No GC capacity, table capacity, stack size or thread-count change is made.

A glibc `MALLOC_ARENA_MAX=1` experiment reduced probe faults slightly but
increased minimum RSS: print 36,972 -> 37,492 KiB; dom-shim 37,612 -> 37,844.
It is not shipped. The CLI uses jemalloc by default; the probe uses System.
No allocator policy is imposed on library embedders.

The final quick-configuration self-smaps snapshot after `print(0)` has
33,452 KiB RSS: host text 13,776; host data/rodata 3,400; native artifacts
7,124; anonymous mappings 6,992; other files 2,132; main stack 28. The
bootstrap GC mapping has only 456 KiB RSS of 1 MiB capacity (395,112 live
bytes at bootstrap), the main linear-memory image has 388 KiB resident, and
the compiler worker stack has 48 KiB resident despite its large reservation.
The largest remaining anonymous allocation mapping is 5,536 KiB. This
example uses the CLI jemalloc allocator and the public raw-Wasm API, while
the preparation probe below uses System; these are attribution, not paired
performance results. Auxiliary memories are zero-sized until used.

## Change and bounds

`units::script_module(..., false)` now reuses small native bootstrap modules
from the existing private disk cache. Eligibility requires at most 64 KiB of
Wasm and the `wasi:cli/run@0.2.1#run` function export. Export inspection stops
before code/data. The preparation probe already uses this production API;
its two fixed bootstrap modules can now deserialize in a fresh process.

Ordinary dynamic bodies already have native/link-record caching and are
excluded here, avoiding duplicate serialization/storage on native promotion.
`quick_module` remains uncached for native bodies. The default embedding
`Host::compile_native` honors `dynamic_disk_cache=false` by selecting that
uncached API. Source-independent data-only entry sharing is unchanged.

Keys bind exact Wasm bytes, executable build, engine compatibility, and actual
quick optimization/regalloc settings (including the no-quick fallback).
Missing, unavailable or invalid cache entries compile normally. Publication
uses verified private files and atomic replacement. The existing unit cache
has a 512 MiB aggregate disk bound and retires old executable builds. No new
process Engine/Module cache or Store roots are retained. Inputs larger than
64 KiB do not get hashed/serialized by this path. Serialization for diagnostics
and publication shares one temporary buffer, which is dropped immediately.

## Measurements

One compiler thread, one Rayon thread, CPU 10. Reference is the saved release
binary from the starting worktree; each binary has a private seeded cache.
Preparation uses `/data/ferro-agents/tools/rss-measure.py`, with its raw wait4
samples captured to report medians of three (the tool itself reports minimum
RSS). Its fixed engine bootstrap is unchanged; the candidate reuses compiled
bootstrap artifacts from the seed. Each measured process is fresh.

Final bootstrap-only build, medians of three:

| Source | Before RSS KiB | After RSS KiB | Before faults | After faults |
| --- | ---: | ---: | ---: | ---: |
| print(0) | 35,836 | 33,160 | 2,921 | 2,690 |
| dom-shim | 36,616 | 33,948 | 2,986 | 2,762 |

RSS falls 7.47% / 7.29%; minor faults fall 7.91% / 7.50%.
The independent earlier three-sample trial also improved both workloads.

| Source-cold page metric | Before | After | Change |
| --- | ---: | ---: | ---: |
| e2e instructions | 1,259,664,037 | 1,259,726,565 | +0.005% |
| e2e peak RSS KiB | 138,400 | 140,892 | +1.80% |
| Alternating user cycles | 1,492,773,306 | 1,487,218,883 | -0.37% |
| Alternating perf faults | 24,105 | 24,003 | -0.42% |
| Alternating wait4 minor faults | 26,622 | 26,537 | -0.32% |
| Alternating peak RSS KiB | 137,468 | 141,016 | +2.58% |

Page medians are three runs; the second check alternates binaries. Cycles
are noisy (1.41–1.61G reference, 1.44–1.54G candidate); no cycle speedup is
claimed. Page RSS is a small increase, not a memory win. Instructions/faults
meet the requested 2%/5% budgets, and page RSS remains within the 5% gate.
The paired CLI loop snapshots were 37,296 -> 39,120 KiB RSS (+4.9%), with
unchanged 6,008 KiB anonymous mapping RSS; extra resident host text/data
accounts for that increase. Code placement/fault-around remains a risk for
the integrator RSS gate, and the CLI floor is not claimed as improved.
The page comparison uses `bench/tier0/e2e.py --shared-engines`, seeds only
fixed `runtime-*` artifacts, and gives each run a fresh source/native-unit
cache. This is distinct from a source-cache hit. All accepted page runs must
print `object,object,object,undefined`.

## Validation and remaining work

The focused cache test checks separate quick settings, no-quick fallback,
uncached API behavior, actual disk publication, replay and execution in a
fresh Engine, byte-identical native artifacts, invalid-artifact recovery,
and bootstrap/size eligibility. The scoped test passes. Filtered
`tier0-arrows,tier0-control` passes in both compiler configurations: four
cases at threshold 2 (32 interpreter entries, 16 compilations), and four
independently linked cases at inf with zero regressions and zero native
compilation below the threshold.

Integrator Test262 directories: `built-ins/eval`, `built-ins/Function/prototype/toString`,
`language/expressions/arrow-function`. No Test262 directories were run in
this session. The cache changes compilation reuse, not JavaScript semantics.
`scripts/agents.py check --path .` and `git diff --check` pass.
No runner, adapter, gate, agent script or campaign/progress file changed.

Remaining costs include host parser/lowering and Wasmtime metadata code,
manifest/type metadata, public API raw-Wasm Vecs, actual runtime code pages,
GC live data and allocator capacity. The CLI cold-source lazy path still
compiles its source-specific native wrapper; this patch does not claim a
large reduction in that separate CLI floor. Moving that path to the stable
independent-script bootstrap/data-only entry is the next evidence-backed
architectural step. Lazy compiler initialization could address the smaller
~2 MiB engine-setup delta, but must preserve early configuration errors,
compatibility hashing and native artifact checks.
