# Page preparation retention

Branch `agent/mem-retained`, based on `02e591da`. Evidence is under
`target/mem-retained/session12/` (uncommitted). Unit/runtime formats unchanged.

## Cost and first change

A large tier 0 CLI preparation scheduled the compiler allocator's release for
its first native view. Until a native request occurred, freed preparation
pages overlapped runtime startup. The page creates that view through Function.

For an uncached tier 0 source of at least 1 MiB with an explicit host allocator
callback, release idle preparation scratch and invoke the callback immediately
once the script unit is built. Preserve the existing later release after native
view construction. The unit owns its source/descriptors and link payloads;
linking still drops transport before executing. Small scripts keep their path.
No new pool, retained representation, cache identity or Wasm code is introduced.

## Focused comparison

Release CLI, CPU 9, one compiler/Rayon thread, fixed runtime/engine artifacts
cached, script units cold. Five alternating pairs, direct-child wait4 medians;
exact output checked. This uses the same dom + base page fixture as e2e.py.

| Workload | Peak RSS KiB before -> after | Minor faults before -> after |
| --- | ---: | ---: |
| print(0) | 18,308 -> 18,408 | 1,569 -> 1,565 |
| dom-shim.js | 19,584 -> 19,488 | 1,648 -> 1,646 |
| dom + base page | 115,604 -> 104,644 | 24,760 -> 25,440 |

Page instructions: 1,249,978,451 -> 1,249,953,528 (-0.002%);
cycles: 918,221,038 -> 868,122,057 (-5.5%, shared-host noise applies).
Perf user faults: 24,098 -> 24,987 (+3.7%). Direct-child faults rise 2.7%.
Expected benefit is less overlap of dead compiler capacity with live runtime
allocations. This first change reduces peak; end-of-run RSS stays ~103 MiB.

## Attribution and diagnostics

Opt-in load timings report jemalloc allocated/active/resident/metadata bytes
when built with `--features tikv-jemalloc-sys/stats`; normal builds return no
allocator counters. Accounting refreshes the stats epoch only in diagnostics.
Smaps remains the physical RSS authority: allocator resident/dirty estimates
can include untouched or discarded pages. Instrumented binaries are not used
for performance comparisons.

At the original page's top-level completion, ordinary smaps gives about
64 MiB anonymous + 39 MiB file-backed RSS. GC is only 4 MiB resident with
3.28 MiB allocated; exported linear mappings total under 1 MiB resident after
avoiding duplicate exports. Tables have 4,514 exported entries (also duplicated
exports). Wasmtime runtime text/metadata accounts for ~7.5 MiB, shared engines
~1.8 MiB, host text ~23 MiB and host rodata/RELRO ~5 MiB. These mapping groups
are physical residency, not execution or exclusive ownership.

The stats-enabled baseline has 27.3 MB live jemalloc allocations after unit
construction, 14.9 MB after scratch release, and 15.2 MB at guest completion.
This is distinct from anonymous RSS. A post-Store teardown stats print shows
10.1 MB live, 11.6 MB active, 2.8 MB metadata, and 68 MiB dirty capacity in the
separate oversize arena. The thread-arena purge does not purge this arena.
It is the next explicit-boundary reclamation candidate, not live guest data.

Transport payload diagnostics and native-view/reclamation phase snapshots are
available through FERROSCRIPT_LOAD_TIMINGS and FERROSCRIPT_LOAD_SMAPS_DIR.
The early-release page carries 1,585,035 bytes Wasm, 4,702,928 data bytes,
538,840 name bytes, and ~4.1 MB source + descriptor accounting before linking.
Transport is dropped before guest execution; source remains needed for lazy
emission, tier-up and reflection. The compact descriptor accounting excludes
shared contextual-map overhead. No AST/catalog is retained by the built unit.

## Validation and next step

Focused linked tier 0 corpus: tier0-linked-units and
 tier0-deferred-name-integrity, threshold 2, optimized and unoptimized options.
Measured print/dom/page output is exact; whitespace and agents check pass.
An initial misplaced test filter ran unrelated ignored diagnostic tests; those
requiring absent external fixtures failed. The corrected invocation filters
the binary after `--`.

Integrator Test262 selections: built-ins/Function/prototype/toString and
language/function-code. No Test262 runner/adapter/gates changed.
Remaining costs include oversize-arena dirty pages, native compiler metadata,
host text, shared engine mappings and required source/descriptors. GC sizing
is not the dominant gap on this page, so no collector policy is changed.
