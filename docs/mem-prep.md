# Preparation working memory

Base: 92e2077b. Merged agent/prep-wall 1e00871e (resource/unit format v68).
This lane changes preparation scratch and its host release boundary, not unit
representations, runtime/engine configuration, or the execution heap.

## Implementation

Each compiler thread owns a pool capped at 64 MiB of returned backing capacity:
oxc parse arenas, semantic flat tables and arena, scope-binding headers, numeric
capture vectors, scope cursors, position requests, and the method-span map.
Capacities include unused slots; fixed TLS/reaper bookkeeping is additional.
No AST, borrowed name, semantic binding, or execution root enters the pool.
Active leases own their data independently of the pool mutex.

Cold parse arenas grow compactly. Parse working sets over 24 MiB are released;
smaller ones reset and retain their last chunk. Measurements rejected retaining
small slices of large allocations: they displaced useful tables and worsened
allocator reuse elsewhere. Large speculative first chunks also lost warm faults.
For large scripts, the pool instead favors reusable semantic/catalog buffers.

Semantic reset destroys borrowed maps before resetting their owner. Empty
binding-header vectors change element lifetime through safe empty-iterator
collection; the pinned Rust compiler reuses their allocation (tested). Semantic
arenas reserve up to 6 MiB before traversal and use observed working size when
reset would otherwise retain an undersized chunk. Trimming can drop just the
semantic arena while keeping flat stores. Oversized stores are dropped.

A single sleeping reaper holds weak pool references. Unused buffers expire after
two seconds; thread exit releases its pool. `target::release_preparation_memory()`
releases unused buffers across compiler threads. Active leases finish normally.
The standalone host calls it after program/external-page preparation, before
execution state allocates. Bowser can call it at its own preparation batch
boundary. Allocator backends can retain freed pages outside pool ownership.

Semantic capacity estimates now use both source length and parsed arena size.
The emission span map contains only arrows, its only lookup consumers. Capture
scratch reserves a bounded initial capacity; Unicode position scratch is reused.
Unit serialization and the tiered cache identity are unchanged by this lane.

## Attribution

Cached runtime, CPU 10, Bowser probe configuration. Parent base.js window faults:
parse 10,929; semantics 3,741; catalog 993; emission 3,439; setup 4,142; total
27,202. RSS deltas were approximately +46/+11/+4/+13 MiB through emission.

Perf sampling used `page-faults:u --user-callchains`, period 17. Indicative shares:
memmove 29.2%, lhs parsing 8.4%, sysmalloc 7.7%, assignment parsing 5.1%, semantic
reference writes 5.1%. The contended sample lost 61 events. A scratch realloc
probe identified large growth copies: placement 4.78 MB, data-segment vectors
1.57 MB, semantic scope headers 0.83 MB, catalog captures 0.79 MB.

Actual oxc counts (syntax-only probe):

| Source | AST arena MB | Scopes | Symbols | References |
|---|---:|---:|---:|---:|
| base.js | 44.8 | 23,236 | 35,823 | 152,840 |
| typescript.js | 53.9 | 44,288 | 64,869 | 240,956 |

The old base scope reservation was 20,771, forcing header copies. The old
TypeScript reference reservation was about 558,000. New density bounds reduce
unused virtual capacity; this alone does not establish a resident-memory win.
MADV_HUGEPAGE succeeded but increased system time without consistent fault/cycle
savings, so no huge-page advice remains. Partial decommit was also rejected.

## Final measurements

Preparation-window medians, parent -> candidate, instructions/cycles/faults/ms.
Three repetitions, except the cold TypeScript repeat uses five. Runtime cached;
compilation of the runtime is outside the window. Host contention makes wall
time and cycle differences less reliable than faults and RSS.

| Cold source | Instructions | Cycles | Faults | ms |
|---|---:|---:|---:|---:|
| base.js | 1.00554G -> 1.00502G | 1.040G -> 1.050G | 27,203 -> 26,877 | 274 -> 275 |
| typescript.js | 1.62001G -> 1.62041G | 1.170G -> 1.165G | 39,511 -> 41,329 | 291 -> 291 |
| dom-shim.js | 3.697M -> 3.705M | 2.955M -> 3.159M | 52 -> 55 | .73 -> .80 |

| One preceding identical script | Instructions | Cycles | Faults | ms |
|---|---:|---:|---:|---:|
| base.js | 1.00452G -> 1.00311G | 1.168G -> 1.086G | 10,675 -> 10,390 | 275 -> 260 |
| typescript.js | 1.61909G -> 1.62160G | 1.473G -> 1.446G | 18,225 -> 12,340 | 333 -> 317 |
| dom-shim.js | 3.676M -> 3.682M | 1.828M -> 1.827M | 18 -> 20 | .41 -> .42 |

Cold whole-process peak KiB, wait4 median of three: base 141,388 -> 142,540;
TypeScript 178,836 -> 182,208; shim 63,784 -> 63,484. Minor faults:
32,213 -> 32,424; 46,054 -> 47,901; 4,405 -> 4,454. The TypeScript cold fault
cost (+4.6% windowed) is close to the gate and needs the integrator's quiet check.

QuickJS-NG compile windows (same three source order): instructions
1.588G / 2.251G / 2.461M; cycles .826G / 1.077G / 1.170M; faults
7,726 / 14,231 / 39; ms 185 / 246 / .31. Process peaks:
35,852 / 67,852 / 13,992 KiB; faults 8,607 / 16,638 / 268.

Independent full-page execution with explicit batch release: peak
139,696 -> 142,740 KiB (+2.2%), faults 34,875 -> 34,946. Keeping scratch across
execution previously raised page RSS about 10%; release at the boundary matters.
Actual CLI e2e, shared engines, three runs: 171,416 KiB median peak,
1.251G instructions, .496 s; all returned the expected page result.

## Validation and handoff

Full `scripts/agent-cargo.sh test --lib`: 358 passed, 19 ignored, zero failures.
All four filtered linked/independent corpus runs passed at inf and 2, with
FERROSCRIPT_CHECK_ENCODE=1, default/unoptimized: 174 cases per run. Independent
inf retains its no-native-function assertion. Pool tests cover bounds, oversize
rejection, allocation reuse, repeated semantic builds, early errors, idle expiry,
background release, and explicit release. An earlier full run was invalidated by
rebuilding its executable while self-spawning tests ran; clean reruns passed.

Test262 for lane-check: `language/statements/function` and
`language/expressions/arrow-function`. No Test262 selection or checkpoint gate
was run in this lane. `scripts/agents.py check --path .` and diff checks passed.

Probe knobs: PROBE_WARM_PREPARE=1; optional PROBE_PREPARE_WARMUPS=N;
PROBE_PREPARE_PREFIX=path; PROBE_RELEASE_PREPARATION=1; PROBE_SCOPE_STATS=1.
Remaining costs include the full large AST, unresolved-reference scratch, and
placement/encoding copies. Profile those before changing shared representations.
