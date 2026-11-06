# Preparation wall: indexed direct placement

Branch `agent/prep-wall`, based on `de21a758`. No parsing, semantic, catalog,
preparser-option, runtime ABI, or unit-format change.

## Change and cost

Direct setup assigns consecutive, unique descriptor IDs. It now moves symbolic
bodies into an indexed vector instead of constructing a second hash table. Leaf
addresses use the output directory rather than a third hash table. Native/shared
candidate placement keeps the general hash-table path. Native-only descriptor
holes and the provisional root ID remain supported. All storage is request-owned;
this adds no retained cache. Descriptor/header bytes and their ordering are
unchanged. The vector includes native-only holes, bounded by descriptor count.

`perf record` on CPU 12, `cycles:u,cache-misses:u`, five repeated base preparations:
direct setup samples include 17% in emit, 10% in placement, 7% in memmove, and
substantial allocator/hash-table work. The recording is qualitative, taken while
another build was active. Raw profile: `target/prep-wall/s11/baseline.perf`.

## Measurements

Release probes, CPU 12, one compiler thread, cached fixed runtimes, fresh caches
and Stores, five alternating before/after samples. `prepare-measure.py` events:
`instructions:u,cycles:u,page-faults`. Reference is unchanged `de21a758` code,
saved as `target/prep-wall/s11/baseline-probe`; indexed candidate is
`target/prep-wall/s11/indexed-probe`. Receipt: `s11/indexed/results.json`.

Direct setup, before -> after, least / median:

| Source/config | M instructions | M cycles | Page faults |
| --- | --- | --- | --- |
| base/CLI | 87.294/87.302 -> 85.528/85.551 | 73.911/78.433 -> 67.511/73.088 | 4070/4073 -> 3798/3800 |
| base/Bowser | 87.270/87.303 -> 85.532/85.568 | 65.252/71.729 -> 65.563/67.615 | 4070/4071 -> 3791/3799 |
| TypeScript/CLI | 139.618/139.676 -> 136.969/137.040 | 136.314/141.239 -> 130.433/137.541 | 6326/6328 -> 6329/6330 |
| TypeScript/Bowser | 139.593/139.635 -> 137.027/137.034 | 144.303/164.096 -> 134.797/144.682 | 6326/6328 -> 6329/6332 |

Whole preparation median instructions fall about 0.2% for both large sources.
Base whole-preparation faults fall about 0.9%; TypeScript about 0.4–0.6%.
Whole-preparation cycles have large spread and inconsistent directions; no
whole-preparation cycle claim. Setup is only about a tenth of total instructions.
Remaining costs include eager body vectors, repeated emission walks, name
lookups/conversion, and copying into packed unit data. RSS is not inferred from
allocation traffic or page faults. Host was shared, not demonstrably quiet.

## Validation and handoff

Packed/segmented output equivalence passes (1 focused library test), including
nonzero descriptor bases (37). Filtered corpus checks follow before handoff.

Integrator Test262 directories: `language/statements/function`,
`language/expressions/function`, `language/expressions/arrow-function`,
`language/expressions/class`. Next: lane-check and merge-queue gates. No checkpoint
gate, broad corpus, or Test262 run is performed in this lane.
