# Private memory per workload

Retarget baseline at 5f9f8753, measured 2026-11-09. The baseline is
followed by the compact-reviver result below. Baseline release CLI SHA256: 085fa686ececd8b1.
Sources match the step-back scoreboard at 060e8bf2 by SHA256. All eight target
execution digests match that scoreboard in plain, cold, diagnostic and stats runs.

## Measurement boundary

Each binary/configuration gets an untimed ready-runtime seed. Warm measurements
also prime the exact unit; cold measurements clone only the ready-runtime seed.
Three warm runs per row, pinned across CPUs 20–29 on the shared host; one cold
run. No compilation or RSS from the sampling Python process is included.

Peak private below is the sampled max(Anonymous, Private_Dirty), every ~3 ms.
Those fields overlap: their sum would double-count anonymous dirty pages.
Raw columns and per-VMA max sums are retained. At every diagnostic checkpoint,
the per-VMA max sum equals the rollup max: no discrepancy was observed.
Clean common binary/runtime mappings are excluded. Unit-image clean pages are
shown separately because they are specific to a workload, though not anonymous.

## First baseline table (MiB)

Empty script controlled warm private peak: 2.76 MiB. Warm
cache files were fsynced untimed before repeating three runs: newly written
file-backed unit images otherwise appear Private_Dirty despite zero Anonymous.
For example, raw Mandreel had 51.26 MiB of such unit-image pages. Fsync changes
their dirty accounting, not the heap or image RSS; this is not an optimization.

Warm anonymous and union peaks are tracked independently. `+0-it` separates
execution from source loading/setup. Cold is one ready-runtime run; its anonymous
column is sampled at its union peak, not independently maximized. Cold excess
includes compilation and retention and is not an allocation-owner attribution.

| Workload | Warm anon | Warm union | +empty union | +0-it union | Cold anon at union peak | Cold union |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| app-json | 69.65 | 69.65 | 66.89 | 52.59 | 80.58 | 80.58 |
| app-mapset | 15.39 | 15.39 | 12.63 | 9.57 | 34.24 | 34.24 |
| app-objects | 11.63 | 11.63 | 8.88 | 7.91 | 30.28 | 30.28 |
| app-functional | 15.15 | 15.15 | 12.39 | 8.42 | 34.09 | 34.09 |
| tooling-uglify | 35.12 | 35.12 | 32.36 | 11.34 | 118.62 | 118.62 |
| octane-gbemu | 21.25 | 21.25 | 18.49 | 15.26 | 91.96 | 91.96 |
| octane-mandreel | 43.09 | 43.09 | 40.33 | 0.37 | 997.50 | 997.50 |
| octane-typescript | 90.07 | 90.07 | 87.32 | 79.59 | 235.25 | 235.25 |
| page | 34.50 | 34.50 | 31.75 | 31.75 | 41.89 | 41.89 |

## At-end production breakdown (MiB; not sums of independent peaks)

Taken before store release in separate diagnostics. GC capacity and occupied
bytes come from the store; last/peak post-GC occupancy includes generational
policy effects and is not a whole-heap reachable-object census. Linear ranges
are deduplicated across runtime/program exports. Main stack is identified;
guest/worker stacks remain within other anonymous memory. `Unit image` includes
native code and serialized module data, excluding GC/linear mappings. Its RSS
can be file-backed/reclaimable and is not added to anonymous memory. A further
~1.17 MiB of common-image anonymous relocations occurs in every row and is
already included in the empty-script control.

| Workload | GC capacity / resident | Last / peak post-GC occupied | Linear resident | Unit image RSS | Other anon + known main stack |
| --- | ---: | ---: | ---: | ---: | ---: |
| empty | 4.00 / 0.46 | 0.00 / 0.00 | 0.29 | 0.02 | 1.83 + 0.03 |
| app-json | 63.81 / 63.81 | 5.83 / 51.76 | 0.42 | 0.23 | 3.96 + 0.03 |
| app-mapset | 11.69 / 11.69 | 3.24 / 6.38 | 0.46 | 0.31 | 2.55 + 0.03 |
| app-objects | 7.88 / 7.88 | 2.36 / 5.34 | 0.72 | 0.24 | 2.36 + 0.03 |
| app-functional | 11.25 / 11.25 | 3.20 / 6.17 | 0.61 | 0.36 | 2.50 + 0.03 |
| tooling-uglify | 13.12 / 13.12 | 5.12 / 6.68 | 1.52 | 7.21 | 20.47 + 0.03 |
| octane-gbemu | 8.62 / 8.62 | 1.01 / 4.64 | 1.90 | 4.69 | 9.33 + 0.02 |
| octane-mandreel | 4.00 / 2.45 | 0.75 / 1.45 | 31.45 | 51.26 | 8.54 + 0.03 |
| octane-typescript | 78.19 / 78.19 | 25.80 / 47.58 | 4.37 | 11.20 | 7.13 + 0.03 |
| page | 4.00 / 4.00 | 0.00 / 2.65 | 6.00 | 0.00 | 23.70 + 0.03 |

## Allocator diagnostic (MiB)

The production build has jemalloc statistics disabled. A separate release build
with `tikv-jemalloc-sys/stats` provides allocated/active/resident/metadata/retained
figures at the memory-report checkpoint. Its purge implementation can retain
the current arena below 64 MiB; production falls back to all-arena purge when
stats are unavailable. Consequently its resident values are NOT production
smaps attribution and are not added to the table above. Retained is virtual
address capacity, not resident memory. The normal release binary was restored.

| Workload | Allocated | Active | Resident | Metadata | Retained virtual |
| --- | ---: | ---: | ---: | ---: | ---: |
| empty | 1.47 | 1.62 | 4.18 | 2.34 | 0.12 |
| app-json | 3.10 | 3.48 | 8.24 | 4.43 | 2.65 |
| app-mapset | 1.93 | 2.19 | 7.02 | 4.34 | 1.78 |
| app-objects | 1.78 | 2.03 | 4.72 | 2.34 | 2.08 |
| app-functional | 2.01 | 2.23 | 4.95 | 2.34 | 1.85 |
| tooling-uglify | 12.18 | 12.99 | 19.39 | 4.63 | 2.14 |
| octane-gbemu | 8.25 | 8.73 | 11.73 | 2.57 | 3.74 |
| octane-mandreel | 7.84 | 8.20 | 11.18 | 2.43 | 0.72 |
| octane-typescript | 6.04 | 6.43 | 9.98 | 2.43 | 2.41 |
| page | 13.22 | 13.78 | 27.42 | 2.57 | 2.07 |

## What to investigate next

The GC dominates app-json and TypeScript's at-end anonymous memory. Collector
policy/algorithms remain gc-major's area; reducing live objects or backing
storage is this lane's route. App-json occupancy peaks must be separated into
minor-collection old garbage and reachable live data before a layout proposal.

Mandreel's warm anonymous memory is about 43 MiB: 31.45 MiB of deduplicated
linear memory is its largest identified private component. Its 51.26 MiB unit
image has zero anonymous pages and must be kept separate from the heap. Cold
unit compilation reaches about 1 GiB anonymous; investigate its compile phase
and unit data/code sizes before proposing an object-layout change there.

The page has ~23.7 MiB other anonymous at end, with only 4 MiB GC capacity;
its source/descriptor/native allocations warrant an ownership profile. Uglify
has ~20.5 MiB other anonymous and 13.1 MiB GC residency. Allocator live bytes
and retained capacity must be separated; the stats-build table alone cannot
establish production purge savings. These are the next lane-owned probes.

A next change must save >=1 MiB private memory on a named target and cost no
more than about 2% Zoo instructions. No CPU-for-small-memory trade is proposed.
Normal automatic landing remains in effect; no merge or manual land marker.

Receipts: target/runtime-loop-work/private-s1/{results,attribution}.json;
per-target warm/cold peak smaps and diagnostic phase smaps; stats/ for the
separate allocator build; clean-results.json for writeback-controlled repeats.
Sampling, source copying and build scripts are local
scratch. The completed allocation batch is documented in runtime-alloc.md.

## Compact reviver records (session at 8ec2354f)

The next ownership probe found one ordinary Object (48 B), a four-slot
values array (32 B), and eager primitive token copies per reviver node.
Private JSONParseNode records now occupy 32 B, hold immutable input plus token
offsets, and materialize source strings during the walk. Child arrays have
null prototypes so an extended result array cannot expose private records
through an inherited getter. Collector policy and algorithms are unchanged.

Fresh release baseline 040590499f377410; final 7c62711842c7f11a; supplied
main 3b5e5455b04111f5. The earlier 085fa686 baseline and a mistakenly labelled
`trial` receipt are disambiguated in private-s2/manifest.json: `trial` is the
fresh session baseline, with no JSONParseNode in its emitted Wasm. Only the
fresh baseline is used for the isolated result. Ready runtimes per binary,
three warm private samples, three source-cold samples, CPUs 20–29; shared host.

| App-json metric | Session before | Final | Supplied main |
| --- | ---: | ---: | ---: |
| Warm private peak, MiB | 69.64 | 51.67 | 64.50 |
| Cold private peak, MiB | 80.34 | 62.91 | not rerun |
| GC capacity / resident at end, MiB | 63.81 / 63.81 | 46.38 / 46.38 | not sampled |
| Peak post-GC occupied, MiB | 51.76 | 41.76 | not sampled |
| Warm process instructions, G | 54.240093 | 54.354796 | 55.679478 |

Empty-control subtraction gives incremental app-json private 66.33 ->
48.82 MiB (-17.50 MiB); the empty samples are 3.31 / 2.85 MiB.
Warm private falls 17.97 MiB (25.8%) against this session and 12.83 MiB
against supplied main. Cold falls 17.43 MiB. Instructions cost 0.21% against
the session and improve 2.38% against main. Collections increase 304 -> 476
with the smaller heap; this is an observed cost, not a collector change.
Other target medians change by less than 0.42 MiB. All eight application
benchmark digests match baseline/main, including cold app-json repeats.
Zoo/page/startup evidence and correctness are in runtime-alloc.md.
Receipts: target/runtime-loop-work/private-s2/manifest.json, label-specific
results.json files, cold-results.json and private-s2-{current,after}-gate/.
