# Process startup: native metadata experiment withdrawn

**No qualifying CLI startup CPU win. Park this lane.** The final attempt cut
native-metadata decoding and instructions, but four interleaved startup windows
showed no improvement in whole-process CPU. All experimental runtime changes,
profiling instrumentation and new tests were withdrawn. This commit changes
only this handoff; runtime source matches merged trunk `49de74a5`.

## Experiment and cost model

Cached Wasmtime module loading eagerly decodes module information, function
locations and types, then registers/canonicalizes types. The runtime has 4,073
functions, 5,590 pooled strings and 5,536 exports. The experiment:

- Put fixed-width function-name index records beside mapped name text, querying
  records on demand instead of allocating/decoding every `FunctionName`.
- Encoded the contiguous `FunctionLoc` array as fixed-width little-endian bytes;
  loading allocated one owned array and bulk-copied it. Other table fields
  retained their existing decoding. The raw copy required a checked eight-byte
  `repr(C)` layout; all field bit patterns were valid.
- Serialized packed string text, boundaries and a precomputed sorted Atom
  index. Frozen pools used binary lookup without building a hash table. Mutable
  pools retained hashing; append/clone/iteration preserved Atom identity and
  order. Decoding checked boundaries and indices, with duplicate interning and
  human-readable-format fallbacks. Native artifact versions changed to reject
  the old encoding.

No new cache or retained roots were introduced. Names stayed with their mapped
artifact; locations and string metadata remained module-owned. Serialization
added temporary packed buffers and sorting, moving work to artifact creation.
The candidate patch, binaries, scripts and raw measurements remain locally in
`target/startup-metadata/`; none are submitted.

## Measurements

Matched baseline: `49de74a5` plus temporary diagnostics; candidate: the same
source plus the experiment. Supplied main binaries were frozen from
`/data/ferro-agents/probes/{ferroscript-main,tier0_prepare-main}`. Comparisons
with supplied main include common trunk/build differences; the matched pair
isolates the experiment. Builds used the agent wrapper, test262 profile with
release-equivalent opt-level 3, thin LTO, 16 codegen units, and disabled overflow
checks/debug assertions. Build CPUs excluded 14/15.

CPU 14, its flock lock, one compiler thread, warm per-binary runtime caches,
RSS-correct `spawnrss`; randomized order, 101 samples per binary per window.
CPU is the median of individual user+sys sums, in milliseconds:

| Window | Baseline CPU | Candidate CPU | Change | Supplied main CPU |
| --- | ---: | ---: | ---: | ---: |
| Initial 1 | 7.919 | 7.949 | +0.38% | 7.673 |
| Initial 2 | 7.924 | 7.896 | -0.35% | 7.703 |
| Repeat 1, own builds finished | 7.487 | 7.523 | +0.48% | 7.294 |
| Repeat 2, own builds finished | 7.415 | 7.458 | +0.58% | 7.338 |

Repeat-2 wall medians were 8.416 / 8.438 / 8.385 ms respectively. Startup
instructions fell **29.312M -> 26.486M (-9.64%)**, 11 repetitions. User cycles
fell 14.963M -> 14.273M in the repeat, but neither proves a total CPU win.
Process faults stayed about 1,285 / 1,289; they are not this lane's goal.

`FERROSCRIPT_LOAD_CPU=1`, 31 warm runs, repeat-window mean runtime-native CPU:
**1.605 -> 1.356 ms**; supplied main **1.546 ms**. Initial means were
1.733 -> 1.466 ms. Later phase timings offset the reduction; its exact cause was
not isolated. Internal diagnostics, 31 runtime-module samples, median wall ms:

| Work | Baseline | Candidate |
| --- | ---: | ---: |
| Module information | 0.549 | 0.372 |
| Function tables | 0.144 | 0.058 |
| Type decoding | 0.137 | 0.139 |
| Type registration/canonicalization | 0.631 | 0.657 |

The <=0.5 ms phase, <=4 ms CLI CPU and <=7 ms Bowser wall targets remain unmet.
Type registration remains substantial even after the decoding reduction.

`vs-quickjs.py`, seven runs: Bowser print wall baseline/candidate/main was
13.957 / 13.937 / 13.882 ms. Page wall was 179.964 / 167.474 / 175.706 ms;
these sequential windows do not establish a paired page win. Page least RSS
was 66,248 / 66,104 / 65,892 KiB. No small RSS difference is claimed as a win.

`prepare-measure.py`, three repetitions: matched base.js CLI instructions
908.998M -> 908.822M; Bowser 909.006M -> 908.895M. TypeScript CLI
1,377.058M -> 1,377.056M; Bowser 1,377.151M -> 1,376.853M. Supplied main was
895.718M / 895.610M and 1,351.725M / 1,351.488M respectively; that common
excess also exists in the baseline. Page instructions were not measured.

`rss-measure.py`, seven runs: matched base.js 59,244 -> 59,100 KiB; TypeScript
83,088 -> 82,304 KiB. A separate main comparison yielded 62,204 -> 63,152 KiB
and 86,384 -> 87,096 KiB. These windows do not establish an RSS improvement.

## Correctness and handoff

All six focused metadata unit tests passed, covering frozen-pool validation,
mutation/clone/reload, sparse function locations, Unicode/missing function
names and recursive type reload/link/release. The initial filter was mistakenly
passed before `--`; the wrapper ran the broader library suite: 452 passed,
four failed, 22 ignored. Failures were old string-pool binary fixtures and an
artifact-version assertion. The correctly filtered rerun passed 6/6. Those
fixture updates were not pursued because the experiment was withdrawn.

No Test262 was run. No Test262 directory selection is needed for this docs-only
submission. Runtime source was restored exactly before handoff; diff whitespace
and `scripts/agents.py check --path .` checks pass.

The session did **not** achieve the required 2% CLI startup CPU improvement.
Park the lane. Do not ship the serialization changes based on instruction or
phase-local improvements alone. A future attempt would need evidence that
reducing type registration or truly borrowing larger metadata arrays improves
whole-process CPU, including later execution and teardown.
