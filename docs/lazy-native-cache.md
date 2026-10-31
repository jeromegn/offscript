# Deferred native-unit cache investigation

This lane starts at `44e6de0965a782a785a50908aa3ea97ee42583fe`. It targets
the native CLI/host model, one lazy classic program per store. Browser work,
cross-page relocation and changing the default eager policy are out of scope.
Evidence belongs to `/data/ferro-agents/lazy-native-cache-20261031/`.

## Cost model and source map

`dynamic::compile_lazy` runs once for each first-used batch in every store.
Repeated calls in that store use the installed body and healed closures.
Currently every new store repeats all deferred compilation, even when the
program's top-level native unit was loaded from the private cache.

| Work | Source | Frequency and ownership |
| --- | --- | --- |
| Descriptor/source retrieval | `lazy::Program`, `units::cached_lazy_module` | Once per program load; Arc/store pins retain descriptors and source |
| Canonical-name extraction | `dynamic::link_names` | Host list grows with store names; copies UTF-16 bytes on first read |
| Arena reservation | `dynamic::arena` | Per batch; may grow linear memory and retry compilation if estimate is insufficient |
| Compiler runtime acquisition | `units::runtime`, `on_compiler_thread` | First compile on a worker builds/loads a RuntimeView; up to two idle workers retain views |
| Reparse/free bindings/lowering | `units::compile_lazy_unit` | All functions in the batch, including unused neighbors; wrapper and AST temporaries |
| Passes/Wasm emission | `unit_passes`, `emit_unit` | Per batch; native compilation follows separately |
| Native compilation | `dynamic::link_unit_tier`, `units::quick_module` | Every first-used batch/store; no existing native batch lookup |
| Data/names/table linking | `link_unit_tier`, `register_names` | Bulk data copy, canonical-name checks and registration, instance/import metadata; per store |
| Execution | `lazy::install` and runtime stubs | Installation at first call; bodies and closure healing preserve identity |

The existing fixed-property-site Acorn evidence already separates two major
costs. Guided N1's three batches cost 142.9/151.6/142.6 ms in Ferro and
218.5/217.9/218.7 ms in Wasmtime **plus linking** across the three cached
new-process samples. Their 361.6–369.9 ms total almost accounts for the
610 versus 242 ms first-parse difference. These are existing `4d6e72f7`
measurements, not new lane results; native compilation and linking were not
separated there. Repeated parsing is already within 0.72% in instructions.

## Testable design

Prototype an exact-link-state native cache before considering relocation.
Its complete identity must bind source/descriptors, batch, compiler build,
variant/options, native tier/engine, data address, table length and canonical
name offsets/text. Stored code must be Wasmtime serialized native code,
mapped through the existing private `FileStore` trust/ownership validation.
Native hits must happen before `link_names` or compiler runtime acquisition.
Data/name metadata remains necessary per store; no compiler AST or Wasm is
needed on the hit path. A different state is a safe miss, never a restart
after user side effects. Disk retention shares the existing 512 MiB unit
budget. No additional unbounded process cache is planned.

The existing `dynamic::names_digest` chains hashes at each observation and
therefore depends on observation boundaries. A batch cache needs a streaming
digest of the actual ordered names, independent of when earlier requests
observed them. Cached metadata must also preserve the value-only-name
exception used when the map-local intern filter matches a string literal.
Concurrent publication must not pair one writer's native code with another
writer's data; content-addressed native files and an atomic link record can
bind the pair.

Hypotheses: native hits remove both major compilation costs and avoid the
retained compiler RuntimeView in a new process; their remaining floor is
mapping/metadata, copying data, name checks, imports/instantiation and actual
guest work. Exact-state hits should cover repeated deterministic visits,
but changed first-call ordering or runtime names can lower coverage. The
prototype must measure this instead of claiming general relocation.

## Measurement and validation plan

Record normal runs with TIMINGS disabled, LOAD_TIMINGS and batch phase
statistics enabled, real process peak RSS and instructions. Use separate
TIMINGS diagnostics for parser/passes/runtime-view attribution because that
mode resets kernel peak RSS. Start with the frozen network/SPF and Acorn
N0/N1/N4 inputs, then base.js after a tiny persisted hit is proven. Compare
eager, uncached lazy, learned native hit in a **new process**, additional
stores, repeated calls, changed call order and profile-guided versus
profile-free behavior. Separate first compile/write cost from learned visits
and profile acquisition from load. Use release builds and quiet repeated
measurements coordinated with the integrator.

Correctness checks will cover exact state matching, changed layouts and
names, source/options/build/tier invalidation, value-only names, closures,
reflection/prototypes/eval, malformed records, concurrent publication and
store lifetime. Property read-site placement before table lowering remains
unchanged. Record measured memory categories and distinguish compiler/live
store capacity from file-backed native mappings and GC occupancy.

## Prototype checkpoint

`e115fbc1` implements the guarded design. `src/units/lazy_native_cache.rs`
stores a bounded link record and Wasmtime serialized code. The atomic link
record identifies the native content hash, preventing concurrent writers
from pairing different data and code. Native files use the existing private
FileStore and `Module::deserialize_open_file`; no arbitrary downloaded code
is deserialized. Cache failure is a compile miss. Both file types share the
existing 512 MiB least-recently-used unit budget and executable-build
retirement. There is no new process-wide native-module retention cache.

The key binds SHA-256 of the exact source and lazy descriptors, batch,
compiler options/runtime variant, native tier, engine compatibility, actual
quick compiler optimization/register allocator, data base, table base and
the ordered canonical-name mapping. The quick settings need a separate
engine accessor because Wasmtime deliberately excludes them from its
compatibility hash. Name hashing reads the guest table in place and extends
a streaming hash; its result does not depend on observation boundaries.

The existing arena reservation still happens before lookup. A hit must fit
the current region at the exact data address it was compiled for. A miss
does not move the arena to accommodate an old artifact; normal compilation
and its existing oversized-data retry handle that case. Consequently a
workload that repeatedly outgrows the estimate can still pay an initial
translation before finding an artifact for the retry's address. Statistics
report actual compiler-attempt counts, including attempts before a later
hit. This is a coverage limitation, not general relocation.

Link records contain data plus offsets/lengths and value-only name
classification, rather than Wasm or a second persisted copy of every name.
The existing map-local-name filter is checked on every hit. The decoder
checks its checksum and all ranges before allocating names, allows valid
zero-length segments, and rejects overlapping ranges that could amplify
memory. Reads are capped at 64 MiB; decoded metadata and temporary copies
remain proportional to that bound. A normal hit still copies file data
into its decoded unit and into guest memory, and temporarily copies name
text for registration. These remaining copies are measurable costs.

`register_names` now leaves the host canonical-name vector unmaterialized
on native-only visits. Guest table growth uses an in-memory bulk move;
index rebuild reads guest UTF-16 directly; existing compiler name vectors
are extended only when already present. This avoids retaining a complete
compiler name map just to link native code. Runtime/GC objects, data and
function-table entries still belong to each store. Repeated stores map
native modules independently; sharing Wasmtime Module metadata within one
engine is a possible further optimization, not part of this checkpoint.

The control `FERROSCRIPT_LAZY_NATIVE_CACHE=0` disables native batch lookup
and publication. It does not disable lazy compilation or the established
top-level native cache. `FERROSCRIPT_LAZY_STATS=1` distinguishes native
hits/misses, compiler attempts, native compilation, persistence and linking,
and prints store/data/table/cache-state identities. TIMINGS diagnostics split
record read/decode, native mapping, runtime acquisition, serialization and
publication. Normal peak-memory measurements keep TIMINGS disabled.

## Validation so far

The `test262` profile is used only for correctness. Ten focused library
tests pass in `test-lazy-v3.log`, including new direct counters proving two
native hits and zero translation attempts in learned fresh stores. The
same compiled program is exercised in both first-call orders: each new
order initially compiles two batches, then maps both in subsequent stores.
Both default and unoptimized compiler configurations pass. Existing tests
cover closures, reflection, prototypes, property mutation/invalidation,
deferred names, descriptor lifetime, and the property-site ordering fix.
Record tests reject truncation, bit corruption and checksum-valid overlapping
data ranges, and accept valid empty segments. Protected-path and whitespace
checks pass. Independent review found and prompted the quick-tier identity
and metadata amplification fixes before this checkpoint.

An earlier functional smoke (`smoke-v1`) proved two new processes mapping
both tiny deferred batches with matching output. It predates the final
quick-key/guest-name-registration changes and is not release performance
evidence. Final release measurements, broader state/invalidation tests and
concurrent publication checks remain to be recorded below.

## First release measurements: small libraries

Frozen `e115fbc1` release SHA-256:
`6fb02504a89d7d0c891c6ada033c9a9aae576ad5692e2c664942c9130f4b8a32`.
The external harness used the unchanged frozen source inputs, default batch
size/tier, no profile, CPU 9, a 4 GiB memory limit, no swap, and three
interleaved cached visits in separate processes per configuration. No active
build was observed at any sample start. TIMINGS was disabled for these
normal peak-RSS samples. Runtime and top-level native caches were already
populated in every row; only deferred native persistence differs between
the two lazy rows. First native publication is a separate stage.

| Input / configuration | Median instructions | Process peak RSS | Load through top level |
| --- | ---: | ---: | ---: |
| network, eager | 56.396 M | 23.76 MiB | 4.4 ms |
| network, lazy native cache off | 1451.848 M | 77.76 MiB | 122.7 ms |
| network, learned native batches | 58.097 M | 24.68 MiB | 4.8 ms |
| SPF, eager | 57.427 M | 24.27 MiB | 4.6 ms |
| SPF, lazy native cache off | 3366.004 M | 94.91 MiB | 278.7 ms |
| SPF, learned native batches | 59.772 M | 25.53 MiB | 5.0 ms |

Learned instruction ranges are 58.095–58.098 M for network and
59.767–59.775 M for SPF; uncached-lazy ranges are 1451.737–1451.872 M and
3365.724–3366.137 M. Learned RSS ranges are 24.68–24.81 and 25.49–25.67 MiB.
Every learned visit explicitly mapped its batch and recorded zero compiler
attempts. A separate TIMINGS diagnostic observed record mapping without
compiler runtime acquisition, parse or lowering. A two-store process mapped
the same tiny state in both stores; repeated calls within each store made
only one batch request. All expected output comparisons passed.

This removes 96.0% and 98.2% of the repeated lazy instructions and most of
the compiler memory floor. It does **not** beat eager cached loading on
these small libraries: remaining instruction overhead is about 3.0% and
4.1%, with roughly 1 MiB additional peak RSS and 0.4 ms load time. The
extra program stubs, batch-module metadata, lookup and per-store linking
remain real costs. Candidate eager instructions agree with the published
eager control to about 0.02%. Evidence:
`harness/runs/tiny-small-e115/results.json`, its raw logs and sealed plan.

## First-run and Acorn results at e115fbc1

First runs were subsequently measured with no profile and native publication
enabled, so compilation, serialization and writing are included. State A is
an empty private application cache, including the shared runtime. State B
preseeds only the common runtime artifacts; the script, top-level native
unit, lazy descriptors and deferred native units are all absent. The regex
runtime is not preseeded. OS executable/page caches were not flushed.

| Input / state | Eager wall | Lazy wall | Eager/lazy instructions | Eager/lazy peak RSS |
| --- | ---: | ---: | ---: | ---: |
| network, A | 3.979 s | 3.966 s | 46.702 / 46.745 G | 263.38 / 259.87 MiB |
| network, B | 0.372 s | 0.370 s | 3.897 / 3.940 G | 87.61 / 80.98 MiB |
| SPF, A | 4.192 s | 4.147 s | 49.356 / 49.222 G | 253.27 / 258.98 MiB |
| SPF, B | 0.588 s | 0.564 s | 6.551 / 6.417 G | 102.92 / 99.62 MiB |
| base, A | 28.093 s | 18.199 s | 304.991 / 216.211 G | 1014.88 / 523.37 MiB |
| base, B | 24.543 s | 14.698 s | 262.157 / 173.424 G | 1011.16 / 496.22 MiB |

Small rows are medians of three independent, interleaved fresh caches.
Base rows are **single exploratory pairs**, not a precise latency estimate.
Base deferred 11,468 bodies in 29 batches; its first load compiled 5,306
bodies in 12 batches (46.27%). Those are compiled bodies, not actual-call
counts. Its first-run reduction is from avoiding work, not from a native
hit: all cold lazy batches missed. Default 64 KiB batching compiles every
deferred body in network/SPF once any member is called; network first-run
instructions slightly increase and SPF improves only about 2% with the
runtime ready. An empty runtime cache adds a substantial common floor.

Learned Acorn N0/N1/N4 visits all mapped their expected two/three/three
batches with zero translation attempts and no profile. N4 uses 18.626 G
instructions versus eager 18.464 G (+0.87%), 214.11 versus 212.90 MiB peak,
and 1108.2 versus 1101.2 ms through program completion. Guest first/later
parse medians are 243/198 ms versus 241/197 ms. The N1−N0 first-work delta
is +1.13%; (N4−N1)/3 repeated-work delta is +0.66%, including GC effects.
Disabling native persistence still adds 4.64 G N4 instructions and about
55.6 MiB peak. Three cached samples per configuration were interleaved.

## Large-base cache coverage limitation

The first learned base visit hit only batches 0, 16 and 1, then compiled
nine more batches: 3.932 s, 48.531 G instructions, 170.57 MiB peak. The
strict pure-hit check stopped the remaining repetitions. Population had
taken 5.418 s, 67.373 G and 172.65 MiB. These are top-level-cache-warm
observations, distinct from the first-run A/B rows above.

Every program ID, batch order, data address and table length matches between
population and visit. Keys first differ at batch 2. All nine recompiles
produce **byte-identical link records and native artifact hashes** to the
already stored files. The full canonical-name digest is therefore more
restrictive than these batches' actual dependencies. Between batch 1's
version lookup and batch 2's user-agent lookup, source creates a random
`closure_listenable_...` property on a prototype; that short name becomes
canonical and is a concrete candidate for the difference. Individual-name
attribution still needs a diagnostic trace; it is not inferred as proven
merely from the key mismatch.

This checkpoint demonstrates real persistent native reuse on small inputs
and Acorn, but **not general large-program reuse**. A followup should validate
the canonical offsets the compiler actually uses, and reject collisions
with new names, while retaining exact data/table guards. Ignoring all
canonical names or guessing references from numeric constants would be
incorrect. Evidence: `base-cache-divergence.json`, `base-between-batches.txt`
and the failed proof retained under `harness/runs/base-e115/`.

## Remaining native-code and metadata costs

An ELF census of the exact program and batch files used by the small learned
visits, excluding the shared runtime and warmup artifacts, shows duplication:

| Input | Eager/native-lazy serialized bytes | Eager/native-lazy .text bytes | Eager/native-lazy ELF function symbols |
| --- | ---: | ---: | ---: |
| network | 592,216 / 735,760 | 348,160 / 430,080 | 550 / 761 |
| SPF | 1,216,416 / 1,496,200 | 753,664 / 933,888 | 941 / 1,285 |

Module-info sections grow from 20,605 to 28,486 bytes and 29,878 to 40,671
bytes respectively. Symbols include Wasmtime trampolines; these are actual
serialized/code sizes, **not resident-memory attribution**. Cached eager
code already maps unused bodies without executing them. Lazy stubs plus
compiled batch neighbors can therefore add metadata/code even after the
compiler itself leaves the critical path. `native-layout-small.py/.json`
retain the artifact hashes and census. The full release report, individual
samples, spreads, commands and cache provenance are in `harness/SUMMARY.md`.

## Post-measurement cache-control followup

The batch key now also includes the resolved `FERROSCRIPT_ENVIRONMENTS`
optimization mode, and `FERROSCRIPT_BINDING_PROBE` bypasses batch lookup and
publication so native reuse cannot suppress instrumentation. The audit found
no additional numeric/type/binding frontend switches outside JavascriptOptions.
Wasm name retention and actual quick-compiler settings were already keyed;
function probing already disables native storage. Equivalent encoder routes
and compiler-only debug reports do not change semantic cache identity; use
`FERROSCRIPT_LAZY_NATIVE_CACHE=0` to request those compiler diagnostics.

Existing top-level cache diagnostic-control omissions are separate: a probe
that needs a fresh top-level compile must also use a fresh private cache.
This lane does not change that cache's policy. All e115fbc1 measurements
explicitly cleared these nondefault controls, so this followup does not
reinterpret the measured data. The full audit is `codegen-env-audit.md`.

## Canonical dependency guard refinement

The first-wave `e115fbc1` measurements above use the full canonical-table
hash. The follow-up replaces that conservative hash with a checked record
of the canonical names the batch actually used. This is motivated by the
nine base.js false misses: all nine regenerated byte-identical link records
and native code despite different full-name hashes.

The coarse key still binds the exact program, batch, data address, code-table
length, compiler/runtime options, engine and build. Compilation optionally
collects successful `WatModule::data_offset_of` lookups across cloned modules;
identifier-cache first insertions pass through that lookup. Direct
`Program.free` binding keys are included explicitly. Only offsets belonging
to the store's mutable canonical layer become persisted dependencies; the
runtime's static layer is fixed by the runtime/build key. The public
`DynamicUnit` API is unchanged. Uncached compilation allocates no collector.

Before native mapping, the loader resolves every recorded UTF-16 name in the
actual guest canonical tables and checks its exact offset. It also rejects
any newly emitted name that has become canonical since the original
compilation. Both runtime-static and linked names participate in this
collision check. Optimized runtimes use their guest hash indexes; the
unoptimized configuration scans the ordered tables. Neither path builds a
host copy of the whole name table. Current data-lookup call sites are
`add_data` and runtime setup: a negative batch lookup emits a segment, so
checking new segments covers negative dependencies. Any future query-only
lookup affecting generated code must record its negative dependency too.

A failed guard compiles normally before any batch data/name/code-table
mutation. Arena reservation retains its existing behavior; it may reserve a
new region before probing, but a cache candidate never consumes its cursor
or changes placement. The map-local-name filter and persisted value-only
classification are still checked by the common linker. A single metadata
candidate is retained per coarse key; incompatible dependency variants can
replace one another and alternate misses. This bounds the index and is a
coverage limitation, not relocation or unrestricted cross-program reuse.

The `fslazyN2` record stores each dependency's offset and text in a disjoint
serialized stream, capped with the rest of the record at 64 MiB. Decoding
rejects duplicate/descending offsets, dependencies outside prior data,
invalid UTF-16 byte lengths, overlapping own-data ranges and bad checksums.
Full-table hash state is removed from each store. Remaining hit work is
proportional to dependency/new-name metadata, mapping, data copies, index
updates, imports and Wasmtime instance creation.

Refinement validation (correctness only, test262-profile CLI): the focused
library selection passes 11/11, including both compiler configurations.
Controlled equal-size canonical-name changes prove unrelated changes hit,
new literal collisions miss, the same text at another offset misses, vanished
positive dependencies miss, and learned revisits hit. Existing call-order,
closure/reflection/eval, source lifetime and property-site tests remain green.
`test-lazy-deps-v4.log` records the run. A separate 49-case process harness
passes native revisits, three stores, long/map-local value strings, name-table
growth, corruption repair, quick/full tier and ENVIRONMENTS invalidation,
BINDING_PROBE bypass, and four concurrent publishers followed by a pure hit.
A six-process guest-created random-property-name check observed six distinct
names; all five learned visits had one native hit and zero compiler attempts.
Evidence is in `semantics/deps-v2/` and `semantics/random-name-deps-v1/`.

An earlier process harness stopped at its eager reference because the large
literal fixture expected one extra trailing hyphen. The original input,
manifest, harness and failed log are preserved; the versioned correction
changes that expected literal only. Earlier development logs also preserve
a compile-time field-access typo and an accidentally broad test selection
that was stopped; neither is counted as validation. Independent read-only
review found no correctness blocker. These checks establish guarded reuse,
not new performance results; release measurements of base.js coverage and
cost remain required after this checkpoint.

## Initial index marker correction

Frozen release `4d4c2206` establishes the dependency refinement's coverage:
base.js has 12/12 native hits with zero compiler attempts in each of three
new processes. Network/SPF and Acorn also have pure hits. Base's learned
load still costs 37.9 ms versus eager 27.1 ms, 421.58 versus 286.24 million
instructions, and about 6.4 MiB additional peak RSS. Its summed lookup phase
is 10.289 ms and linking 2.384 ms. These lookup timings combine record I/O,
decoding, name validation and native mapping; they are not an isolated guard
timer. The first batch alone spends 5.569/5.588/5.777 ms in lookup, while later
batches spend roughly 0.37–0.51 ms. Evidence is under
`harness/runs/{base,sanity}-4d4c2206/`.

Source inspection found a concrete recurring cost: `finish_unit` creates
its ordered name table and full hash index from the same `names` vector,
copies them to memory, and sets the index address/size, but leaves
`fs_unit_index_count` at the runtime's initial zero. The first guarded native
lookup therefore treats this valid index as stale and scans the entire
table for each dependency/new name. The first name registration rebuilds
the index and sets the count, explaining the subsequent faster lookups.

The correction publishes `names.len()` beside the prefilled index address
and size, after both tables have been copied. It changes no capacity claim,
index growth policy, dependency condition or stale-index fallback. The
unoptimized configuration still has no index. A regression first failed on
the old code with count 0 versus 130; after the correction it verifies every
initial index entry, an intentionally stale/empty index's linear fallback,
260 guest-created names and index growth, and native reuse across three
stores in both configurations. The focused lazy suite passes 12/12, and
the existing runtime-name ordering/budget/later-unit test passes in both
configurations (including 20,000 names, map-local overflow and eval). New
release measurements are required to quantify the correction's benefit.


## Measured index correction and remaining work

Frozen `248cab4b` release (SHA-256
`9b8937f6a7d408f1d393a0edb0dbc67251ad52bee9622f0a8083b8be4d14468d`)
keeps all six workloads' expected native hits and zero compiler attempts
across three new processes each. Detailed controls, spreads and reproduction
commands are in the external
`harness/FOLLOWUP-index-248cab4b.md`; the previous report is
`harness/FOLLOWUP-4d4c2206.md` and remains unchanged.

| Workload | Learned native instructions before → after, millions | After / same-candidate eager |
| --- | ---: | ---: |
| base | 421.580 → 335.792 | 1.1733× |
| network | 58.776 → 58.162 | 1.0314× |
| SPF | 63.142 → 60.133 | 1.0469× |
| Acorn N0 | 281.137 → 277.010 | 1.0147× |
| Acorn N1 | 8024.247 → 8020.100 | 1.0114× |
| Acorn N4 | 18628.964 → 18624.811 | 1.0087× |

Base's instruction count falls 20.35%; first-batch combined lookup falls
from 5.588 to 2.024 ms (median), and total lookup from 10.289 to 6.896 ms.
This supports removing the initial linear scan, not changing the hash
algorithm. Base still costs 49.60 million extra instructions (+17.33%) and
about 6.01 MiB extra peak RSS versus the same-candidate eager load
(57.55 → 63.56 MiB). Smaller scripts are close but still above eager's
instruction floor. Acorn N4 remains within 0.87% total instructions.

Elapsed times are noisy: the three first-batch lookups are
1.996/2.024/11.622 ms, and eager LOAD rises to 39.4–41.8 ms despite nearly
unchanged instructions. The reported native/eager median wall ordering is
therefore not a cached-startup win. Normal process peaks retain the kernel
high-water mark. A separate TIMINGS diagnostic has a single 8.8 ms read
excursion; its phase totals (read 9.3, decode 1.2, map 3.8 ms) cannot be
subtracted from normal lookup or interpreted as physical disk latency.

Read-only assessment identifies work still inside lookup. The first batch
re-encodes 663,806 descriptor bytes and hashes them plus the complete source
for `Program::native_digest`; later batches reuse its 32-byte result. Across
12 base records, decoding materializes 11,496 dependency strings and 2,212
new-name strings (406,938 bytes total), plus 1,024,096 data bytes. Native
mapping also decodes Wasmtime metadata and registers types; linking creates
12 module instances and their imports/data/names. Those are real costs,
while their share of the remaining instructions is not yet profiled.

The assessment and byte census are saved externally as
`remaining-startup-assessment.md` and `remaining-native-metadata-census.json`.
A future identity optimization could carry the full SHA-256 already computed
by `lazy_key` and combine it with a digest of the actual descriptor bytes,
avoiding re-encoding and a second source hash. It must preserve source/order
matching, descriptor integrity, cache-domain invalidation, same-owner reuse
and the full-text fallback for descriptor-only recovery. It must also count
any work moved earlier on visits that use no deferred bodies. This is a
proposal, not part of the tested runtime checkpoint. No hash-function change,
metadata representation change, or 4/16 KiB granularity experiment has run.
Broader conformance and ordinary merge gates remain the integrator's task.

## Integration acceptance (2026-10-31)

The unchanged merge queue accepted this lane at `a09261d6d5de` on its first
performance attempt, with no conflicts or waivers. It reported 209 passing
Rust tests (14 manual tests ignored), 472 passing JavaScript regressions,
559/559 stratified Test262 variants, and the 22,946-variant targeted selection
with exactly the recorded statuses (22,906 pass, 36 existing runtime failures,
4 existing unsupported). All 34 release performance comparisons passed the
3% instruction, 5% score, 15% compile-time and 2% output-size limits.

The separate forced-lazy/native-cache run matched all 22,946 statuses. Its
32,327 requests mostly exercised misses (32,326 translations and one native
hit). A fresh 64-variant cache population followed by two new-process replays
proved 140 native hits with zero translation attempts, with all 128 replay
executions passing. No batch fallback, timeout, crash or truncated stats
occurred. Alternate-mode results were not adopted as the trunk ledger.

The accepted release executable is byte-identical to the measured `248cab4b`
release: SHA256
`9b8937f6a7d408f1d393a0edb0dbc67251ad52bee9622f0a8083b8be4d14468d`.
Evidence is retained under
`/data/ferro-agents/lazy-native-cache-20261031/merge-gate-248cab4b/` and
`conformance-248cab4b-review.md`. An independent preservation check also
confirmed all 1,328 original changed files still match their saved hashes
and sizes. The source change remains opt-in through lazy compilation;
default eager execution passed the ordinary gates. Identity reuse and
granularity experiments remain follow-up work, with no new wall-time claim
or default enablement implied by acceptance.
