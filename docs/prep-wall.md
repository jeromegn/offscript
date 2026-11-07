# Compact unit relocation wire format

Branch `agent/prep-wall`, session parent `e1e6223d` (merged `test262/trunk`
first). Measurement reference is the supplied main binaries, frozen from
`/data/ferro-agents/probes/{tier0_prepare,ferroscript}-main`, whose symlinks
pointed to `41c09d51`. Comparisons include inherited trunk changes; they do
not isolate this commit from its session parent.

## Format and cost

`ferroscript.tier0.link.v2` keeps the two little-endian directory/count words.
Each following unsigned LEB128 token contains a zigzag signed byte-address
delta, two kind bits (0, high-bit-tagged data, code, namespace), and a run flag.
A flagged token carries another varint: repeat count minus three. Runs preserve
record order, including duplicate addresses and backward/unaligned operands.
Full-width u32 addresses work; oversized addresses, unknown kinds, truncated
varints, overflowing deltas/runs and duplicate link sections are rejected.
The reader still accepts v1 fixed-width sections. Tiered cache identity is
fresh (`tier0-compact-link-wire-oxc-v91`).

The encoder counts and emits in two passes, reserving the final unit buffer
without an intermediate encoded table. Runtime iteration decodes directly
from immutable unit bytes and patches only the Store's existing data copy.
There are no new per-record allocations, maps, expanded relocation tables,
roots, caches, or host/Wasm crossings. `Data` grows from 24 to 32 fixed bytes
on this host. Iterator state and run counters have request-local lifetimes.
The guest data payload remains separate and is unchanged by this format.

Initial preparation rose to 886M / 1.339G instructions. ELF inspection found
per-record calls to the decoder, varint reader and an outlined closure.
Inlining those functions and replacing the closure with an inlined method
removes those call sites; final preparation is 871M / 1.322G instructions.
Two-pass encoding and variable-length decoding still cost CPU. Further
micro-optimization needs attribution rather than assuming these loops dominate.

## Measurements

Artifacts: `target/wire/`. Release builds use `scripts/agent-cargo.sh`.
All measurements use CPU 19 and the shared `.measure-cpu-19.lock`, with one
compiler/Rayon thread. Rust compilation is outside measurement windows.

Three interleaved preparation-window medians from `prepare-measure.py`,
Bowser configuration (`prepare/results.json`):

| Source | Main / final Wasm bytes | Instructions | Faults |
| --- | ---: | ---: | ---: |
| base.js | 1,474,466 / 285,280 (-80.7%) | 853,276,608 / 870,765,147 (+2.05%) | 15,604 / 15,086 |
| typescript.js | 1,936,529 / 355,897 (-81.6%) | 1,297,064,023 / 1,321,590,351 (+1.89%) | 19,891 / 19,143 |

Native text remains 4,096 bytes. CLI configuration shows the same instruction
trend. Cycles: base 699.9M / 696.6M, TypeScript 1,152.8M / 1,086.2M; these
windows had mean sibling load 19.2%, so do not infer a timing win from them.

Seven paired whole-process `rss-measure.py` samples (`rss.json`), main/final:

| Source | RSS KiB (least) | Faults (median) | User ms | Sys ms |
| --- | ---: | ---: | ---: | ---: |
| print(0) | 33,004 / 35,660 | 2,186 / 2,093 | 7.83 / 6.79 | 5.96 / 5.87 |
| base.js | 73,368 / 69,128 | 19,174 / 18,654 | 122.59 / 116.49 | 30.90 / 33.71 |
| typescript.js | 98,704 / 98,632 | 26,399 / 25,637 | 180.52 / 168.17 | 44.95 / 48.86 |

Mean sibling load was 0.33%, maximum 1.96%. An earlier invocation supplied a
relative work directory, disabling the runtime cache. Its uncached samples
are discarded (`rss-discard-relative.log`); only absolute-path `rss-clean/`
and `rss.json` are valid.

`vs-quickjs.py`, seven samples, final / QuickJS (`vsq/vs-quickjs.json`):

| Source | Wall ms | RSS MiB | Faults | User ms | Sys ms |
| --- | ---: | ---: | ---: | ---: | ---: |
| base.js | 149 / 146 | 74.3 / 34.9 | 18,560 / 8,603 | 118.93 / 127.93 | 31.00 / 16.96 |
| typescript.js | 224 / 217 | 99.0 / 66.2 | 25,564 / 16,639 | 175.31 / 183.97 | 44.89 / 31.93 |
| page | 173 / 158 | 64.8 / 35.1 | 16,905 / 8,650 | 135.35 / 138.98 | 36.61 / 18.00 |

Mean sibling load: main cohort 0%, final 0.80% (maximum 3%). Separate cohorts
are sensitive to frequency and allocator variation; use the interleaved quiet
comparison below for the target cases.

Seven accepted interleaved samples per cell (`quiet/results.json`). Require
CPU 19 and sibling 3 <=5.1% busy before launch, sibling <=5.1% during the
whole process, and process CPU >=95% of elapsed time. Attempts: base main /
final / Q 10 / 7 / 8; page 11 / 9 / 7. Medians except RSS (least):

| Case | Main / final / QuickJS wall ms | User ms | Sys ms | RSS KiB | Faults |
| --- | ---: | ---: | ---: | ---: | ---: |
| base | 148.50 / 142.22 / 143.03 | 112.80 / 109.25 / 125.89 | 34.84 / 33.95 / 16.94 | 76,036 / 75,992 / 35,792 | 19,086 / 18,561 / 8,604 |
| page | 165.36 / 161.94 / 150.81 | 132.31 / 125.60 / 132.53 | 35.86 / 38.70 / 17.03 | 66,436 / 66,292 / 35,952 | 17,100 / 17,060 / 8,652 |

The wire-byte and probe-fault reductions are repeatable. There is no general
RSS improvement: the paired base reduction does not repeat in quiet or
head-to-head runs. Page faults improve only slightly with the jemalloc CLI.
The sys-time target is **not achieved**: final quiet sys time exceeds QuickJS
plus 5 ms by 12.01 ms (base) and 16.67 ms (page).

## Validation and next step

- Five focused relocation unit tests pass on final source: v1/v2 logical and
  linking equivalence, all kinds, full-width/backward/unaligned/duplicate
  addresses, run compression, compact/wide IR equality, malformed records.
- Final encode-checked threshold-2 filtered corpus: eight cases, 140 interpreter
  entries, 36 native compilations, zero failures; default and unoptimized.
- Independent infinity filtered corpus: eight cases, zero regressions, no heat
  promotions, first-use native contexts or first-call native bodies.
- Packed direct-data equivalence and independent native relocation/reflection
  tests pass. Filter: `tier0-name-indices,tier0-class-discovery,`
  `tier0-named-site-closures,tier0-suspension.js`.
- `git diff --check` and `scripts/agents.py check --path .` pass. No checkpoint
  gates, full corpora, full lib suite or Test262 were run by this lane.
- Main/final ELF text+rodata: probe 47,202,928 / 47,245,168 bytes (+0.089%);
  CLI 60,244,832 / 60,334,816 (+0.149%), including inherited changes.

Integrator Test262 directories: `language/expressions/function` and
`language/statements/class`. Integrator should run the full lib checks and
normal lane gates. The next sys-time step is fresh fault-site attribution on
v2: eliminating 81% of unit Wasm saves only ~520 of ~19k probe faults and
~40–60 page faults, so the remaining data/frontend working set needs evidence
before choosing another representation or ownership change.
