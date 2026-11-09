# Runtime allocation and strings lane

Session baseline 2fbf8bea (merged by integrator); ready runtimes, warm units,
three instruction counts pinned to CPUs 20–29. No Test262.

## Direct literal backing construction

`create_object_literal` now chooses its final compact-values or entries backing
before allocating the Object. Previously it called `fs_new_object`, inspected
its empty shape, replaced its backing, and materialized the empty map on the
entries fallback. New objects have no watched identity or observable properties.
Initial field values, property ordering, prototype, capacities and fallback
selection are unchanged. The shared empty shape is a nonnull global initializer.

| Probe | Before instructions | After | Change |
| --- | ---: | ---: | ---: |
| 100k empty literals | 64,484,677 | 63,283,174 | -1.863% |
| 100k computed 1-field literals | 140,536,229 | 138,933,101 | -1.141% |
| 100k computed 4-field literals | 192,149,560 | 190,548,627 | -0.833% |
| 100k computed 8-field literals | 266,594,482 | 264,993,192 | -0.601% |
| 10k computed 64-field literals | 153,689,904 | 153,510,235 | -0.117% |
| 10k computed 65-field literals | 1,110,716,842 | 1,109,663,161 | -0.095% |

All probes verify the result's logical key count. 14 focused JS variants pass
(default and unoptimized): object-literal cases, object-compact-forms and
shape-key-padding. The held 0/4/65-field probes have identical allocation counts and live bytes.
Binarytrees10 is also identical: 347,350 allocations / 236,984 live B. Receipts:
`target/runtime-loop-work/alloc-s8-{before,direct,literal-before,literal-direct}`.

## Cost model and remaining work

Construction still allocates one object and, for nonempty capacity, one backing
array of the same size. Expected allocation traffic and retained data are equal;
this is an instruction optimization, not a claimed RSS improvement. No cache,
new roots, host crossings, per-property descriptors, temporary arrays or copied
bytes are introduced. Array allocation moves before object allocation.

Latest baseline profile: string writes are 28.75% of Splay sampled guest
instructions and 11.89% of PDF.js; literal construction itself is much smaller.
Byte-first string writes now skip that failed rope test on flat byte backing.
Ropes flatten with the existing helper and retry with updated data/info; wide
arrays keep the general path. Copy units, overlap rules, ownership, allocation
counts and retention policies are unchanged; there are no new roots or caches.

| String probe | Instruction change |
| --- | ---: |
| Byte concatenation, 1/4/8/32/128-unit pieces | -3.26/-3.70/-2.93/-2.91/-2.82% |
| Wide controls, same sizes | -1.38/-0.87/-1.43/-1.39/-1.30% |
| Splay | -0.379% |
| PDF.js | -0.410% |
| RegExp | -0.127% |
| TypeScript | -0.003% |

The 20-workload matrix is complete; final release/main checks are running.
Eight focused whole-module string variants and eight encode-checked threshold-2
corpus cases pass. Native runtime text and cwasm remain 8,593,408 / 12,273,616 B;
raw runtime Wasm is +30 B for both changes. String receipts:
`alloc-s8-{byte-first,write-before,write-after}` under `target/runtime-loop-work`.

Earlier landed allocation changes and measurements are retained in
`docs/runtime-perf.md`: pooled character storage, shape alignment padding and
permanent-view compaction guards. Those do not establish a broad application
RSS win. Binarytrees still has a separate 24 B values array per two-field node;
inline values require property-access/layout coordination. No unit format change.
