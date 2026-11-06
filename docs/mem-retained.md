# Lazy native compiler initialization and the remaining floor

Branch `agent/mem-retained`, base `cd7e50ac`. First win: `e1d79c0e`.
No parsing, catalog, bytecode emission, guest layout or unit-format change;
the tiered lazy identity remains v74.

## Implementation and cost

Ferroscript's Cranelift engines keep validated immutable target/flag metadata
and prepared configuration. Actual primary and quick Compiler objects and
context pools are constructed separately, once, on their first compilation.
Compatibility hashing, config getters, host checks and deserialization use the
metadata, including branch protection, without constructing either backend.
Invalid flags and target constraints still fail at Engine creation. Bytecode
preparation continues to use its existing worker; native compilation workers
are not started by cache hits. Cached executable runtime code is still needed.

Cold Script runtime compilation packages the fixed CLI shell and both entry
modes before publishing its native runtime artifact. Uncached/invalid native
artifacts retain compilation fallback. Quick entries bind actual quick settings;
without a quick compiler the two entry modes share one artifact. Bowser hosts
using their own bootstrap/bundle path should include `prepare_tier0_entry` in
artifact creation; no external Bowser checkout was modified.

The fixed entry's 528 encoded Wasm bytes are also stored with the runtime,
plus an eight-byte checksum. This avoids per-process entry encoding even when
native code was already cached. A missing or corrupt record regenerates it.
The encoder is a separate cold function so cache hits avoid its code pages.
The filename binds executable build, runtime version/options and runtime ID.
The existing 48-runtime-file bound applies, with an additional 64 KiB limit
per encoded entry. Loading truncates the checksum in place; no second payload
copy or new process-level root cache is introduced. Existing eight-entry
Engine/Module caching and preparation-pool limits/releases remain in force.

Concurrent cold callers previously could return before another same-process
writer published the runtime cache file, causing unexpected native compilation
in a subsequent warmed engine. Cold runtime/shell misses now serialize and
recheck; hits take no lock. The runtime is published last as the readiness
marker. A host's Wasm-provider callback runs before the lock, allowing it to
prepare dependencies. No Store or source is retained by these locks.

## Measurements

Evidence is under `target/mem-retained/session6/` (uncommitted). Release binaries
were built through `scripts/agent-cargo.sh rustc --release`; the reference library
was rebuilt from exactly `cd7e50ac`. Diagnostic source is identical for reference
and candidate. CPU 10, one compiler thread, one Rayon thread, private per-binary
caches, three samples per round. No checkpoint gates were run.

`rss-measure.py` results below are the latest repeated round's **median** wait4
peak/fault counts, not the helper's minimum-RSS summary. Both probes perform the
same engine-seeding/program-wrapper startup before measuring preparation.

| Source | Reference peak KiB | Final peak KiB | Reference / final minor faults |
| --- | ---: | ---: | ---: |
| print(0) | 32,528 | 32,352 | 2,712 / 2,732 |
| dom-shim.js | 33,260 | 33,152 | 2,778 / 2,787 |
| base.js | 110,400 | 110,136 | 28,491 / 28,506 |

A separate fresh-cache round gave reference/final peaks of 35,496/33,200,
36,128/33,884 and 113,360/110,984 KiB respectively. Within-round samples were
close; cache-seeding cohorts move mapped-code RSS by several MiB. Both final
paired rounds pass the 5% peak/fault budget; do not infer a precise small-probe
RSS speedup from these differences. An earlier encoder placement regressed
small-probe RSS and was replaced by the cold-function version reported here.

`e2e.py`, tiered/default threshold, shared engines seeded, latest repeated round:

| Metric | Reference | Final | Change |
| --- | ---: | ---: | ---: |
| Instructions | 1,272,702,540 | 1,216,170,069 | -4.44% |
| Perf page faults | 28,246 | 27,021 | -4.34% |
| wait4 peak RSS KiB | 153,984 | 148,372 | -3.64% |

The other final round was 1,216,140,573 instructions, 26,969 faults and
148,324 KiB. Both return the expected page check. The page tiers one hot body;
it is not the infinity-threshold no-compiler test. This recovers about 5.5 MiB
of page peak, not the requested full 10 MiB.

## Live floor and next target

Three source-cold standalone print snapshots, runtime/shell/entry artifacts
seeded separately: lazy initialization alone versus final encoded-entry cache.
These are live smaps observations, distinct from process peak measurements.

| Run-phase category, KiB | Lazy initialization only | Final |
| --- | ---: | ---: |
| RSS | 28,404 | 27,244 |
| Host executable code | 11,388 | 10,192 |
| Host data/rodata | 2,944 | 2,996 |
| Native artifacts | 6,584 | 6,584 |
| Anonymous mappings | 5,160 | 5,116 |

Group medians need not sum exactly. Saving about 1.1 MiB here is principally
code residency, not a large freed compiler allocation. The shared runtime alone
accounts for 6,536 KiB: 5,324 executable, 820 read-only and 388 writable KiB,
plus its header. Other shell/entry artifacts total only 48 KiB.

The diagnostic now records present executable file pages through pagemap,
without reading/faulting that code. Symbol-span attribution measures resident
pages, not which functions executed. A separate cached-script minor-fault
profile observed 83 distinct faulting runtime RX pages, all with guest-code
IPs, against 5,324 KiB resident RX in smaps. This is consistent with substantial
file fault-around; prefetched pages may subsequently execute, so 332 KiB is
not a measured complete instruction working set. Next investigate packing
bootstrap callees (install_globals/module_start and property helpers). Merely
disabling fault-around may exchange RSS for faults and breach the fault gate.
The remaining floor is mostly mapped code, not another obvious 10 MiB buffer.

## Validation and handoff

Four focused unit tests pass together: metadata/deserialization without native
initialization, concurrent first native compilation, cached interpreter-only
execution, standalone threshold-2/infinity semantics, and raw-entry corruption
recovery. The concurrent cold-cache selection passed four consecutive fresh
runs after publication was fixed. The text-encoder selection also passes.
The final cold-function build passes all four focused tests and the filtered,
encode-checked standalone corpus at threshold 2 (two cases, no failures) and
independent corpus at infinity (two cases, zero native compilations).
`git diff --check` and `scripts/agents.py check --path .` pass.

Integrator Test262 directories: `built-ins/eval`,
`built-ins/Function/prototype/toString`, `language/expressions/arrow-function`,
`language/statements/async-generator`. No Test262, Zoo, broad correctness gates
or cycle measurements were run; the integrator should run those gates and
repeat the seeded-cache RSS comparison. Runtime bootstrap code placement is
the next supported investigation; parser/preparer work remains with mem-prep.
