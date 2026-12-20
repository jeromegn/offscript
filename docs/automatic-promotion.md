# Automatic promotion across script launches

This report covers the first prototype. The [follow-up experiment](promotion-scheduling.md)
measures compatible profiles on TypeScript and retests cold Box2D.

This prototype shortens the second launch of Box2D and PdfJS. Keep it
separate from the release branch while investigating the four-core cold
Box2D slowdown. There is little effect on TypeScript or on fully warmed
throughput.

The first hot function in a cached batch can request native code before
its siblings have run. The previous lookup hashed the current parameter
feedback for the whole batch. One unseen sibling could therefore trigger
a full recompile. A Box2D trace showed 18 functions in the selected batch
and feedback for only six. A diagnostic probe could load the same code
using the original parameter digest.

The CLI still starts in Tier 0. It uses no offline training or application
precompile. The change targets the next launch after a normal run has
saved some native code. It does not lower the heat threshold, add workers,
compile unrequested code, or extend the wait at exit.

## Cache lookup

1. Try the exact current parameter profile first.
2. For a previously indexed script batch with an unseen specialized
   function, allow one more lookup if the cached guards cover every
   observed input. A generic parameter accepts any value. A nullable
   object guard covers a prefix containing only objects or only nullish
   values. A numeric guard rejects a mixed number and string profile.
3. Keep the existing program, layout, native image and canonical name
   checks. Compile from current observations on a miss. The generated
   guards still check future arguments. No historical value or object
   identity is copied into the new execution.

The index packs up to eight parameter tags into one integer per function
in a specialized multi-function batch. The in-memory tags use eight bytes
per function in those batches. The new index version invalidates old
indexes. The existing limits are 4,096 entries,
4 MiB per index read and 512 MiB across the private cache. The index
also distinguishes the string and value feedback switches. Manual
visits, linked module probes and HTTP speculation keep their own policies.

A separate issue affected the first call of a deferred sibling. The
host could finish installing its native body while handling a request
for bytecode, then overwrite that decision and later compile it again.
The host and the Wasm entry stub now recheck the directory after polling.
A cleared slot goes directly to the installed body.

## Measurements

[Individual process measurements](../bench/results/automatic-promotion.csv)
come from the x86-64 GNU CLI built with the repository's test262 Cargo
profile. The baseline executable was built at `44f0dd5a3`. Its runtime
sources are identical to the integration parent `f2c340835`. The candidate
was built from the sources committed as `d49c5b41e`. Both builds used
the same Wasmtime fork. No competing engine was run.

Each pair used separate private caches with only the runtime and a
`print(0)` seed. Each launch started a fresh process with the default
`offscript run script.js` command. The second and third launches reused
the preceding launch's cache. The order of builds alternated by pair.
CPU affinity applied to the process and its workers on a Ryzen 9 7950X.
Other jobs ran on separate CPU sets on the same host. Wall time includes
startup and shutdown. CPU time sums userspace and system time across
threads. Peak RSS is for the whole process, including the compiler.

### Equal work

The Zoo scripts used the print prelude from `scripts/zoo-compare.py`.
For Box2D and PdfJS only, scratch copies selected Octane's deterministic
loop by setting `BenchmarkSuite.config.doDeterministic = true` and
`BenchmarkSuite.suites[0].benchmarks[0].deterministicIterations = 12`
before running the suite. TypeScript already runs
five iterations. This avoids Octane adding a full extra timed window to
meet its minimum iteration count. These times are medians in seconds,
with the baseline first. Lower is faster.

| Workload | Cores | Pairs | First launch | Second launch | Third launch |
| --- | ---: | ---: | ---: | ---: | ---: |
| Box2D | 1 | 5 | 3.086 → 3.103 | 2.495 → 1.491 | 0.886 → 0.862 |
| PdfJS | 1 | 5 | 2.624 → 2.625 | 1.736 → 1.357 | 1.448 → 1.182 |
| TypeScript | 1 | 3 | 11.539 → 11.808 | 8.098 → 8.025 | 7.082 → 6.831 |
| Box2D | 4 | 9 | 1.283 → 1.352 | 1.072 → 0.843 | 0.830 → 0.852 |
| PdfJS | 4 | 9 | 1.492 → 1.503 | 1.225 → 1.131 | 1.184 → 1.134 |
| TypeScript | 4 | 3 | 6.304 → 6.137 | 5.508 → 5.447 | 5.260 → 5.202 |

On one core the second launch took 40% less wall time for Box2D
(five wins in five pairs) and 22% less for PdfJS (four in five).
Median aggregate CPU time fell from 2.479 to 1.481 seconds for Box2D
and from 1.727 to 1.350 seconds for PdfJS. Peak RSS fell from 136.4
to 98.1 MiB and from 102.3 to 99.1 MiB respectively. TypeScript's
second launch changed by about 1% on both CPU budgets.

On four cores the second launch was faster for every Box2D and PdfJS
pair. First-launch Box2D time increased 5.4% across the nine pairs.
Two further blocks of 20 cold pairs each gave the following results.

| Cold Box2D | Baseline | Candidate | Change in medians | Median paired change |
| --- | ---: | ---: | ---: | ---: |
| Other tests running on separate CPUs | 1.281 s | 1.354 s | +5.7% | +1.4% |
| After most tests finished | 1.213 s | 1.259 s | +3.8% | +1.5% |

The candidate took longer in 15 of 20 pairs in each block. The ratio
of the two medians is sensitive to the mix of fast and slow runs.
For example, in the first cold block, runs below 166 MiB peak RSS took
about 1.38 s on both builds. The remaining runs took about 1.27 s.
The lower-memory group contained six baseline runs and eleven candidate
runs. This grouping is a post hoc observation. It does not establish
what changed the schedule.

Separate cold checks with the tier cache disabled (12 pairs) or two
workers explicitly pinned away from the guest (15 pairs) gave +1.8%
and +0.6% respectively. One dedicated worker (12 pairs) gave −2.4%.
These checks used different CPU sets. The first CPU listed for a pinned
run hosted the guest, the others hosted compiler workers. The results
suggest sensitivity to scheduling, with no clear cold-start benefit.

Four-core TypeScript peak RSS at first launch was 364.7 → 411.8 MiB
in the three-pair sample. A seven-pair cold repeat on a second CPU set
gave 406.3 → 398.6 MiB. There is no consistent memory saving here.

The cached runtime Wasm grew six bytes to 2,441,018 bytes. Its native
image stayed at 15,559,864 bytes. The test-profile CLI grew by 21,192
bytes (0.017%). The first launch of the tiny seed with a primed runtime
took about 10 ms on both builds.

### Original timed harness

The original one-core Octane runs used three independent pairs of
ten processes per workload. For launch two, median scores rose from
1,963 to 2,765 for Box2D and from 4,767 to 9,040 for PdfJS. For launches
six through ten, pooled medians were 7,920 to 7,776 and 12,042 to 11,994.
The improvement is earlier availability of compiled code. There is no
evidence here of higher sustained throughput. Occasional recompilation
remained visible in separate PdfJS traces on both builds.

Three initial control pairs on CPU 12 showed large score swings on
Richards and Navier-Stokes. Six follow-up pairs on separate cores put
first-launch median scores at 3,567 to 3,559 and 10,410 to 10,405.
The CSV includes both samples and identifies CPU affinity in the
`cpus` column. Compare within a CPU set. The `fixed` rows correspond to
the equal-work table. The `timed` rows contain the ten-launch sequences.
The other rows are controls and cold-start follow-ups. Pair numbers
restart for each workload, harness and CPU set.

### Other experiments

- Reducing the threshold from 1,000 to 32 reduced Box2D's one-core
  median score from 2,175 to 1,994 in six cold pairs on the packaged
  CLI. Effectively disabling promotion in a separate three-pair check
  helped Box2D but cut Richards from 3,626 to 677.
- On that CLI, moving from one to four available physical cores cut the
  time for 12 iterations from 2.949 to 1.384 s for Box2D and from 2.324
  to 1.387 s for PdfJS. Total CPU rose 15.5% and 4.3%. A third worker on
  four cores improved timed scores by less than 2%. Extra cores explain
  part of the difference between a one-core benchmark and everyday use.
- On the GNU CLI, limiting batches to four functions raised the cold
  Box2D timed score from 2,059 to 2,381 but lowered PdfJS from 4,792 to
  4,170. A prototype that used the quick native compiler reduced cold
  one-core time for 12 Box2D iterations from 2.945 to 2.562 s. Its fully
  cached trace took about 0.90 s versus 0.84 s. Neither change shipped.

### Validation

The targeted library run passed 109 tests with three ignored measurements.
The CLI cache and tier selection passed all 11 tests. The selected
JavaScript regressions passed all 414 cases across the default and
unoptimized compiler modes. The new tests cover replay before a sibling
runs, a changed argument type after installation, conflicting observations
before dispatch and malformed index metadata.

The [Zoo performance gate](../bench/results/automatic-promotion-gate.json)
passed all six compiled workloads and the string scaling check. The six
scores ranged from −0.7% to +1.4% relative to the reference. This gate
runs compiled Wasm, so the separate script measurements above are needed
to evaluate automatic promotion.

### Remaining work

The single-core cold path still spends most of its compiler time in
native code generation. A worker competes with the interpreter there.
On TypeScript the 64-slot queue can split an indexed group while earlier
work is running. A separate trace still spent around 2.6 CPU seconds
compiling on launch two. The next experiment should measure the cost of
keeping cached groups intact under backpressure and separately count
genuine feedback conflicts. Include peak memory and time to first output
before changing the worker policy.
