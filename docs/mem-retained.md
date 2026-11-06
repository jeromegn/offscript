# Worker floor and retained script memory

Base: `de21a758`, branch `agent/mem-retained`. Tiered lazy identity:
`tier0-packed-retained-oxc-native-prep-pool-independent-cli-v74`.
No parser, catalog, bytecode emission, GC layout or Wasm ABI change.

## Change and cost model

Positive-threshold `run_lazy_program` now uses an independently linked script
and a fixed empty page shell, matching the worker representation. Previously,
each new CLI source compiled a native initial wrapper even when every body
stayed interpreted. Data-only scripts now reuse the shared entry's native code.
Native islands retain their ordinary native compilation fallback and caching.

The fixed shell has private disk entries keyed by executable build, JavaScript
options and native engine compatibility. It is compiled on a missing/invalid
native artifact; its raw Wasm also persists. Source-specific Wasm/link records
are keyed by the full lazy identity, including threshold and profiles; native
islands additionally bind engine and actual quick compiler settings. Missing
or invalid source records prepare normally. Existing cache limits apply:
48 runtime files, 512 MiB of unit files, 64 MiB per link record. Oversized data
skips link-record encoding. No new process Engine/Module cache is introduced.
The existing shared-entry cache holds at most eight exact Engine configurations.

The host drops source-specific transport Wasm, data and names immediately after
the last realm links them, before running guest code. Linked guest data and
immutable lazy descriptors remain owned by the realm. Multiple diagnostic
`FERROSCRIPT_LOAD_PAGES` realms can still reuse the prepared record. Allocator
reclamation callbacks run only for large preparations, preserving cache hits.
Link-record publication seeds the native digest from its existing descriptor
encoding instead of encoding those descriptors again.

## Startup attribution and evidence

Raw evidence is in `target/mem-retained/session5/` (uncommitted). Linux
`/proc/self/smaps` snapshots are written by `tier0_page_memory` with
`FERROSCRIPT_MEMORY_SMAPS_DIR`; `PROBE_STANDALONE=1` selects the production
standalone host path. Diagnostic reads/allocations are excluded from gates.

Release probes were built with `scripts/agent-cargo.sh rustc --profile release
--example tier0_page_memory`. Reference is `de21a758`; the same diagnostic
example runs against each library. Each executable has its own private cache,
seeded with a different tiered script so shared runtime/shell/entry artifacts
are warm and the measured sources are cold. One compiler thread, one Rayon
thread, CPU 10. Three alternating terminating print-script snapshots:

| Live run phase, KiB | Reference median | Candidate median |
| --- | ---: | ---: |
| RSS | 32,208 | 27,484 |
| Host executable text | 14,208 | 10,932 |
| Host data/rodata | 3,160 | 3,032 |
| Anonymous mappings | 6,180 | 4,872 |
| Native artifact mappings | 6,388 | 6,552 |

Live RSS falls 4,724 KiB (14.7%). These are per-phase self-smaps observations,
not wait4 peak-RSS gate measurements; mapping-category medians need not sum.
The preceding single-source pair also fell, 35,180 -> 32,644 KiB. The separate
test-profile three-pair trial fell 41,116 -> 34,744 KiB (15.5%). No instruction,
cycle, fault or page-peak speedup is inferred from these snapshots.

A Bowser-configured bootstrap census has 395,088 occupied GC bytes in a
1 MiB reservation, 458,752 bytes of primary linear memory, three 1,427-entry
code tables, and 64 register roots. Other engine memories have zero capacity
until used. A prior raw mapping inspection finds only hundreds of KiB resident
in the heap and tens of KiB in each thread stack. Shrinking demand-paged stack
or heap reservations would not remove the observed multi-megabyte code cost.
Engine construction itself adds about 2-3 MiB, mostly host code/data and only
about 156 KiB anonymous in this diagnostic. Compiler initialization is still
eager; this change avoids touching additional compilation paths per source.

## What remains after preparation/linking

The independent dom-shim + base diagnostic, fixed runtime artifacts seeded,
uses Bowser engine settings, threshold 1000, one compiler thread and one Rayon
thread. It retains the realm while sampling; this is attribution, not e2e.py.

| Phase | RSS KiB | Anonymous KiB |
| --- | ---: | ---: |
| dom-shim executed | 37,452 | 8,512 |
| base prepared | 116,900 | 88,828 |
| base linked | 122,380 | 94,308 |
| transport released | 122,380 | 94,308 |
| base executed | 140,464 | 98,920 |
| preparation pool released | 140,464 | 98,920 |
| 3 seconds idle after release | 73,932 | 32,412 |
| explicit current-arena purge | 73,892 | 32,372 |

Base's transport capacities are 4,756,940 data bytes, 1,608,113 Wasm bytes and
1,163,610 name bytes, plus smaller bookkeeping. Its 15,438 function/batch
descriptors and exact source survive linking. Dropping those transport buffers
releases ownership immediately but not resident allocator capacity. Releasing
the preparation pool likewise does not synchronously purge dirty pages. About
65 MiB leaves RSS over the idle interval with the existing allocator decay;
current-arena purge afterward recovers only another 40 KiB. This is evidence
against treating the whole 140 MiB run-phase snapshot as live script data.

After execution the guest reports 3,645,208 occupied GC bytes / 6,553,600 heap
capacity, 6,488,064 primary linear-memory bytes, 851,968 regex-memory bytes,
196,608 Intl-memory bytes, and only one added native code-table entry. Runtime
metadata, source/descriptors, native views/code, allocator metadata and retained
capacity account for the remainder; the raw smaps retain each mapping.
`PROBE_IDLE_RELEASE=1` adds the idle/purge observations. Optional jemalloc
statistics require building with `--features tikv-jemalloc-sys/stats`; ordinary
builds may report an empty allocator counter map. In that separate stats build,
live allocator bytes fall 41,349,824 -> 30,912,992 when transport is dropped
(10.0 MiB), and 39,304,176 -> 19,833,056 when the pool is released (18.6 MiB).
Idle live bytes then stay near 19.5 million. Stats-enabled allocator metadata
changes RSS, so those RSS totals are not compared with the default build.

## Validation, risks and next step

The focused host regression passes at thresholds 2 and infinity, twice each
for cold/replay preparation: globals/lexicals, closures, source text, eval,
Function, native children, async generators/job draining, and uncaught errors.
The same selection also passes with three simultaneously retained realms.
The new `tests/js/tier0-standalone-shell.js` passes ordinary whole-module
execution in both default and unoptimized variants. No Test262 directories or
checkpoint gates were run. `scripts/agents.py check --path .` and
`git diff --check` pass.

Integrator Test262 selections: `built-ins/eval`,
`built-ins/Function/prototype/toString`, `language/expressions/arrow-function`,
`language/statements/async-generator`.

The integrator must establish the requested page instruction (+2%), fault
(+5%), cycle and peak-RSS budgets. In particular the first process without a
cached fixed shell still compiles it, and e2e.py's eager warmup does not seed
the tiered shell. Large cold/replay page behavior needs that gate comparison.
The public independent-script APIs already have the worker representation;
Bowser must drop its own transport/cache buffers after linking for the same
ownership benefit. Preparation's remaining transient work belongs to mem-prep.
The next host-code step is to separate immutable compiler/configuration
metadata from actual compiler construction in Wasmtime. Compatibility hashing,
artifact validation and early configuration errors currently consult compiler
flags, so a naive OnceLock around construction would change those contracts.
