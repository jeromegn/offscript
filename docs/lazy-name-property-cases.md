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
