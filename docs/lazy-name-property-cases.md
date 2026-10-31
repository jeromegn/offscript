# Targeted runtime-name property workloads

These source-only cases investigate the cost of a 64-byte runtime canonical-name
reservation. The source audit predicts collisions in a property-name filter and
a two-way offset-to-String cache; this document does not claim a measured
regression. The existing four application workloads remain required.

`bench/milestones/runtime-name-properties.js` is a parameterized common script.
Freeze separate inputs for 8, 16, 32, 128 and 1024 keys by replacing only
`__KEY_COUNT__` and `__ROUNDS__`. Rounds are131072/key-count: each repeated phase
performs the same number of key visits regardless of cardinality. Full property
names are formed from a short prefix assembled with String.fromCharCode and a
loop index; they never occur as source string literals. No random values or
host-specific branches are used.

Each case creates one record with N enumerable own string keys, an empty holder
whose prototype is that record, and N nearby absent string keys registered on
a separate record. Present/probe name registration is interleaved; a missing
name has a real canonical registration rather than merely an uninterned string.
The record
exercises Object.keys and for-in ordering/value reads. A separate phase performs
computed missing reads and `in` probes on both the record and its holder.
Each enumeration round visits2N keys; each miss round makes4N property probes.
Explicit closed-form checks validate counts/sums and per-iteration key ordering.
All state remains bounded:2N key strings, two records, one holder and temporary
enumeration arrays. Enumeration allocation and cache misses are intentionally
part of the ordinary operations being compared.

The first result is one enumeration/probe round; the repeated phases follow
first_verified. `enumeration_done` separates enumeration from absent probes;
later_batch records both phase durations plus the combined work clock. Probe
timing starts after the enumeration marker is serialized/flushed; the combined
batch clock intentionally includes that common marker work. Every
configuration executes identical source, iterations, milestones and digest.
Record final actual runtime-name registration in a separate TIMINGS1 diagnostic
after pure-hit proof; static source construction alone is not a runtime counter.

Use the reviewed lazy-milestones.py runner externally with a new immutable input
manifest and ordinary positive native-request expectation. Do not edit protected
benchmark runners/gates. Before measuring, verify output/marker equality under
both frozen releases and obtain fresh actual-entry flush proofs. Learned lazy
visits must map the complete expected native batch sequence with zero compiler
attempts; eager controls must map their native unit without source compilation.
Compilation/population remains separate from measured visits. Any coverage
failure stops and preserves the cohort, including the failed sample.

The baseline is frozen aligned release95e9562d033966e60088151811b185cbc12d8258,
binary SHA25626472775a3d44ec27c0ef4a1e61923d9b0ff05d56412189ae189ff668e260b88.
The final candidate will be supplied and attested by the integrator. Keep its
bootstrap default full for this attribution comparison; a quick-bootstrap row
is a separate named configuration. No engine execution, build or performance
measurement is authorized by this source preparation alone.

Normal runs require a root-opened quiet window, three interleaved fresh-process
repetitions, CPU9/controller0, bounded memory/no swap and TIMINGS0 for real peak
RSS. Preserve full counters, CPU, RSS, stage receipt intervals and cache bytes.
Compare enumeration and miss phases separately and normalize by stated work;
do not report only the favorable cardinality or successful visits. Investigate
unexpected phase costs before selecting a balanced cold/warm configuration.

## First repeated result

The frozen name64 candidatef59b47ec7e84e8e5b6637a0da99f461da5530ce2 regresses
small and medium cardinalities versus the aligned95 baseline. All30 measured
trials passed: each mapped one native batch with zero compiler attempts, so
recompilation is not the cause. Both use full bootstrap/default quick batches.
No application normal matrix was started after this finding.

Each cell below is a three-trial median, old95/newf59. Full ranges and every raw
sample remain in the external evidence; no successful visit was selected away.

| Keys | Instruction ratio new/old | CPU ms | Enumeration ms | Missing-probe ms | Peak RSS MiB |
| ---: | ---: | --- | --- | --- | --- |
| 8 | 1.2346 | 82.008 / 98.657 | 30 / 44 | 41 / 43 | 26.688 / 26.500 |
| 16 | 1.3107 | 81.651 / 103.450 | 28 / 44 | 42 / 47 | 26.406 / 26.414 |
| 32 | 1.2824 | 83.818 / 103.164 | 28 / 35 | 44 / 57 | 26.559 / 26.785 |
| 128 | 1.1653 | 135.963 / 158.889 | 39 / 48 | 85 / 99 | 26.898 / 27.047 |
| 1024 | 1.0022 | 637.511 / 638.972 | 138 / 139 | 483 / 483 | 26.719 / 27.070 |

Normal counters/RSS use TIMINGS0, CPU9/controller0,4GiB/no swap, no OS cache
flush; all active-build observations are empty. Whole-process instructions
include setup and common helpers. Equal key visits do not imply equal array
allocation/setup across N; compare releases within each cardinality. Date.now
phase timers are integer milliseconds and do not independently attribute the
whole instruction excess. Small RSS differences do not establish a memory win.

Separate TIMINGS1 counter-only runs used private learned-cache clones. They
prove actual32 runtime-generated names/278UTF16units for N16 and2048names/
21418units for N1024 on both releases, all remaining one hit/zero attempts.
The N1024 linear capacity is720896bytes old versus786432 new; this is not RSS
or live data. No TIMINGS1 wall/RSS observation enters the table above.

Frozen inputs are `runtime-name-properties-v2/manifest.json`, SHA256
`0cd89c2ecc17d0ca1fc6cb2ad67b9933f230b5a6424d3d6e65967d0f250dda55`.
Full evidence is under the campaign's `milestones/runtime-name-targeted-first/`
(`REPORT.md`, `phase-summary.json`, `results.json`, `plan.json`, `sha256.json`),
with counter proof under `runtime-name-registration-proof-v2/`. The source
audit's clustered filter/String-cache hypothesis is consistent with the exposed
cost, but these measurements do not isolate each structure's instruction share.
Fix the recurring changed-path cost, then rerun these unchanged cases before
advancing application performance claims.

## Dispersion repair repeat

Release `9ef884f11cc8db1472227d30c2877ec60f49fc9c`, SHA256
`6a25305093491fa8d29c6b8cd1000db85a6d3c068b64d4e9d4330b827fecead9`,
changes three hash expressions while leaving canonical allocation and guards
unchanged. A new interleaved 30-trial comparison uses the same frozen inputs,
work counts and reviewed controller. Every trial passes with one native hit and
zero compiler attempts; no builds were active. No application normal matrix
starts automatically after this targeted result.

| Keys | Instruction ratio repaired/old95 | CPU ms old/repaired | Enumeration ms old/repaired | Missing-probe ms old/repaired |
| ---: | ---: | --- | --- | --- |
| 8 | 0.9777 | 82.324 / 81.672 | 30 / 30 | 40 / 40 |
| 16 | 0.9570 | 81.752 / 79.556 | 28 / 28 | 42 / 40 |
| 32 | 1.0522 | 84.315 / 87.360 | 29 / 28 | 44 / 48 |
| 128 | 1.0762 | 135.417 / 147.345 | 39 / 45 | 85 / 91 |
| 1024 | 1.0018 | 637.923 / 639.610 | 138 / 139 | 482 / 484 |

The repair removes most of the exposed clustering cost and improves the 8/16
cases versus old95. Residual 5.22%/7.62% instruction overhead at 32/128 keys
remains a recurring cost, not a blanket pass for the changed path. Further
attribution or an explicit tradeoff decision remains necessary. The earlier
f59 results stay unchanged; no cross-window wall speedup is claimed. Full RSS,
cycles, CPU, wall and phase ranges are in the new raw evidence, including the
small normal HWM differences (not a demonstrated memory win).

Evidence is `milestones/runtime-name-targeted-spread/` under the campaign root,
including `REPORT.md`, `phase-summary.json`, `results.json`, `plan.json` and
`sha256.json`. Earlier actual runtime-registration diagnostics retain their
95/f59 provenance and are not relabeled as 9ef runs. Fresh 9ef semantic/cache/
flush proofs also pass the four representative programs in eager/full/quick
configurations, but they do not establish application performance. Both prior
incomplete batch cohorts and all their failed visits remain preserved.
