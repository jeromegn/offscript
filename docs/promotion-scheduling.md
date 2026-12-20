# Automatic promotion with compatible parameter profiles

The second launch of TypeScript used to spend much of its time recompiling
code stored by the first launch. Some cache lookups failed before the queue
filled up. Fixing those lookups usually prevented the queue from filling at
all. The change in `d6863fd37` keeps the CLI's Tier 0 startup, heat threshold,
64-slot limit and worker policy.

This follows the [initial script replay experiment](automatic-promotion.md).
The [process measurements](../bench/results/promotion-scheduling.csv)
include the isolated experiments and the final builds. No competing engine
was run.

## Which batches can be reused?

A function can see a mix of strings and numbers on one launch, then only
numbers before the next launch's first cache lookup. The original numeric
and string mix yielded a generic parameter. That code can take the numeric
input. Previously the CLI required at least one unseen specialized function
in the batch before it would even try the older code. Seeing all specialized
functions could trigger a recompile even with a compatible profile.

The worker still looks up the exact live profile first. On a miss it may
try one **distinct** stored profile for the same indexed group of functions
in a fixed script. Every observed parameter has to satisfy its stored
guard. A mixed numeric and string input cannot reuse a numeric
specialization. Previously unobserved parameters are still checked by the
compiled code when it runs. A conflict, missing record or failed link falls
back to current data. Manual visits, linked modules and speculative HTTP
requests retain their existing policies.

The disk lookup now borrows the function IDs. Only an embedder filling
in-memory history from a disk hit copies the group metadata. There are no
additional persistent entries per profile, fields in the index or queued
jobs. The GNU executable changed from 126,173,872 to 126,167,568 bytes.
Reusing a broader profile can postpone a narrower specialization. The
steady-state sample below checks that tradeoff on TypeScript only.

## Isolating queue pressure

One instrumented binary trained each cache with an ordinary first launch.
Every variant received a private copy of the same cache for that trial.
Five independent caches on one core and four on four cores used the same
five-iteration TypeScript workload. Each row shows medians for launch two.

| Experiment | One core, s | Compiled batches | Four cores, s | Compiled batches |
| --- | ---: | ---: | ---: | ---: |
| Previous lookup | 7.524 | 22 | 5.020 | 13 |
| Preserve groups under pressure | 6.311 | 5 | 5.095 | 9 |
| Compatible lookup | 4.779 | 0 | 4.914 | 0 |
| Both | 4.712 | 0 | 4.940 | 0 |

Preserving a group meant deferring the trigger until the group could fit
within the existing limit, using the ordinary overflow retry. This helped
when compiles were already backing up. It also caused repeated retries.
The one-core control recorded a median of 39 attempts to admit a group
larger than the remaining capacity. With compatible lookup alone, all nine
TypeScript traces had zero compiles and zero capacity misses. The extra
queue policy therefore has no demonstrated benefit once reuse is fixed.

## Compiler scheduling

A cold four-core Box2D trace showed a three-function batch taking 473 ms
from opening to installation. Another run of the same build installed
the same batch in 35 ms. The two jobs share a Rayon pool with the native
compiler. Restricting the pool to one outstanding batch while keeping
both worker threads made Box2D slower in nine traced trials. It also
reduced the median number of functions installed from 169 to 131.

Disabling parallel compilation inside Wasmtime for the process improved
cold Box2D from 1.292 to 1.189 s in 14 untraced comparisons. It slowed
PdfJS from 1.472 to 1.624 s in seven. Delaying the second job for the
first 256 crossings helped Box2D in that sample, but the improvement fell
from 9% to 2% in another nine comparisons. Waiting for half a batch before
admitting the second job in the initial burst slowed two-core PdfJS by
5.5%. None of the scheduling probes are in the candidate.

## Final builds

The previous build is `8e794324a`. The candidate has the runtime changes
in `d6863fd37`. The binaries ran without tracing. Times are median process
seconds, previous → candidate. Each pair started with separate copies of
a runtime-only cache. Each subsequent launch inherited that build's cache
from the preceding launch.

| Workload | Physical cores | Pairs | First launch | Second launch | Third launch |
| --- | ---: | ---: | ---: | ---: | ---: |
| TypeScript | 1 | 10 | 12.048 → 12.346 | 8.322 → 5.316 | 6.575 → 5.235 |
| PdfJS | 1 | 7 | 2.696 → 2.676 | 1.343 → 1.209 | 1.105 → 1.082 |
| Box2D | 1 | 7 | 3.183 → 3.115 | 1.536 → 1.582 | 0.865 → 0.888 |
| TypeScript | 4 | 6 | 5.801 → 5.788 | 5.025 → 4.845 | — |
| PdfJS | 4 | 6 | 1.462 → 1.442 | 1.102 → 1.085 | — |
| Box2D | 4 | 12 | 1.360 → 1.352 | 0.853 → 0.843 | — |

TypeScript improved in all ten one-core second launches. In six separate
one-core pairs under `perf stat -e instructions:u`, second-launch
instructions fell from 113.40 to 82.46 billion (−27.3%) and time to the
first output byte fell from 7.318 to 4.780 s. The first launch was 2.5%
slower in the main sample and 0.3% faster in the counter sample, with
less than 0.1% change in instructions. No first-launch win is established.

On four cores much of the compilation had overlapped execution.
TypeScript's second-launch CPU time fell from 6.318 to 4.841 s and peak
RSS from 222 to 188 MiB. Wall time fell only 3.6%. First-launch peak RSS
rose from 395 to 412 MiB. On one core the second-launch peak fell from
204 to 188 MiB. These are whole-process peaks including compiler workers,
mapped code and live data. They do not measure retained guest memory.

Two additional TypeScript sequences began with matched cache copies.
On launches six through nine, median wall time was 4.810 s with the old
lookup and 4.688 s with compatible reuse. The main gain is reaching
warmed performance sooner.

One-core Box2D moved in opposite directions in two samples. Its second
launch slowed 3.0% in the main sample and sped up 3.5% in the counter
sample. Instructions changed by −0.2%. On four cores the old integration
build was also included in each comparison. The candidate retained the
repeat-launch improvement, from 1.098 to 0.843 s against integration.

The earlier 5.4% cold Box2D slowdown on four cores did not reproduce
consistently. After all other tests and benchmarks finished, 24 alternating
pairs on CPUs 8–11 gave 1.178 s for integration and 1.183 s for the
candidate (+0.5%). Both builds took over 1.25 s in seven runs. Both
still showed two timing clusters. The small median difference in this
sample does not establish a fix for the long delays.

## Measurement notes

- The [previous methodology](automatic-promotion.md#equal-work) applies.
  GNU x86-64 CLI, Ryzen 9 7950X, the same Wasmtime fork, 12 fixed
  iterations for Box2D and PdfJS and five for TypeScript. The integration
  binary is the same one used in the previous experiment. Every sample
  runs a fresh `offscript run` process. The runtime seed uses `print(0)`.
  Cache copies are made outside the timer. These are script starts with
  a prepared runtime, excluding first-ever runtime preparation.
- The CSV groups pairs by study, workload and CPU set. Pair order alternates
  and the order rotates for three or more variants. Concurrent jobs used
  disjoint physical cores, including sibling threads. They still shared
  package power and memory bandwidth. Compare within each study. The
  one-core TypeScript rows combine six pairs on CPU 12 and four on CPU 0
  for the main study, and three each on CPUs 1 and 6 for the counter study.
- `fixed` is the final uninstrumented comparison. `counter` records retired
  user-space instructions including worker threads. Its times include perf
  startup. First output is the first byte on stdout, the benchmark score
  after the work is done. Blank columns were not measured.
- `matched-trace` and `matched-long` use the same diagnostic executable with
  different policies, starting from copies of a common first launch per
  pair. Trace counts are events and may include repeated attempts. Compiler
  milliseconds sum reporting threads and omit time in stolen work.
- `schedule-trace` and `schedule` compare one outstanding batch, serial
  Wasmtime compilation and delaying the second job. `ramp` repeats that
  delay and varies the starting condition. The alternatives wait for
  the first completion, a half-full batch, 128 crossings of batch age or
  the first completion followed by a half-full batch. Cached work and
  explicit drains bypass these ramp experiments.
- The focused library run passed 110 cases with three ignored measurements.
  All 11 CLI cache and tier tests and 34 selected JavaScript cases across
  both compiler modes passed. A deterministic regression first stores a
  mixed parameter, reuses it with a numeric prefix after both functions
  have run, and forces a recompile on a conflicting input to another
  parameter. The trace confirms one compile, a cache hit, then one compile.
