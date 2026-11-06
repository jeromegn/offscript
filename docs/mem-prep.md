# Preparation working memory

This lane owns transient parser/semantic/catalog storage. Unit format, runtime,
execution heap, and retained unit representations are unchanged.

## Implementation

Each compiler thread has a source-free scratch pool. Catalog and direct tier-0
preparation lease its oxc arena, cleared semantic flat tables/arena, numeric
capture vectors, scope cursors, position requests, and method map. Leases own
all active storage; no AST or borrowed name enters the pool. Early returns and
unwinding drop leases normally. Scoping reset destroys self-referential
contents before resetting its owner arena.

Returned backing capacity is capped at 64 MiB, preferring the parse arena.
Large cold parses reserve at most 52 MiB without initializing unused bytes.
Linux discards whole interior arena pages beyond a 24 MiB hot suffix after
reset. Keeping every AST page resident raised base.js peak RSS from 141,388 to
166,020 KiB; partial decommit is necessary to avoid overlapping that footprint
with setup. Other platforms drop large arenas instead. Failed madvise also
falls back to dropping the arena.

One process-wide sleeping reaper holds only weak pool references. Buffers expire
after two seconds unused, including on a live but idle compiler thread. Thread
exit drops its pool immediately. `target::release_preparation_memory()` releases
unused scratch across compiler threads; active leases finish normally. Allocator
backends can retain freed allocations outside this pool's ownership.

`PROBE_WARM_PREPARE=1` measures a repeated source on one worker;
`PROBE_PREPARE_PREFIX=/path/script.js` prepares a preceding script before the
measured source. Both discard the prefix artifact. FERROSCRIPT_TIMINGS reports
pooled capacities by category after each return.

## Attribution and experiments

Parent: 92e2077b. Cached runtime, CPU 10, Bowser configuration, threshold 1000.
Base.js preparation-window faults: parse 10,929; semantic 3,741; catalog 993;
reachable emission 3,439; setup 4,142; whole window 27,202. Parse grew RSS by
about 46 MiB; semantic by 11 MiB; catalog by 4 MiB; emission by 13 MiB.

Perf sampling requires `--user-callchains` on this host. A sampled parent run
at period 17 attributed ~29% of faults to memmove, 8.4% to lhs parser writes,
7.7% to sysmalloc, and 5.1% each to assignment parsing and semantic reference
writes. Some samples were lost under host contention, so these are indicative.
A scratch realloc/backtrace probe identified >1 MiB growth copying 4.78 MB in
placement, 1.57 MB in data-segment vectors, 0.83 MB in semantic binding maps,
and 0.79 MB in catalog capture collection. Placement/encoded output remain
costs outside the pooled AST/catalog buffers.

Arena use/capacity: base.js 45.0/67.1 MB; TypeScript 54.0/67.1 MB. A single
reserved chunk lowers allocation traffic but did not materially lower faults.
MADV_HUGEPAGE succeeded, but did not consistently reduce faults and increased
system time/cycles; it is not retained.

## Measurements (pre-merge development samples)

Medians of three, cached runtime, whole process RSS via wait4; counters cover
only preparation. Heavy host contention makes cycles and wall time provisional.
Warm comparisons below use the 24 MiB resident suffix, against the same parent.

| Warm script | Instructions before/after | Cycles before/after | Faults before/after | ms before/after |
|---|---:|---:|---:|---:|
| base.js | 1.0046G / 1.0047G | 1.191G / 1.147G | 10,670 / 9,903 | 274 / 264 |
| typescript.js | 1.6189G / 1.6215G | 1.887G / 1.810G | 17,263 / 16,118 | 436 / 427 |
| dom-shim.js | 3.671M / 3.672M | 2.490M / 1.983M | 18 / 28 | .58 / .54 |

Cold process peak KiB before/after: base 141,388 / 146,076; TypeScript
178,836 / 183,200; shim 63,784 / 64,108. Full-process minor faults:
32,213 / 33,275; 46,054 / 46,527; 4,405 / 4,431. The change targets subsequent
scripts, with a small cold RSS/fault cost that needs the integrator's gates.
QuickJS-NG peaks: 35,852 / 67,852 / 13,992 KiB; process faults:
8,607 / 16,638 / 268. Its compile-window instructions: 1.588G / 2.251G / 2.461M;
initial quiet cycles: .636G / .902G / 1.103M; ms: 138 / 198 / .28.

## Validation and handoff

Focused pool tests cover the combined capacity bound, oversize rejection,
address reuse, idle expiry (including the background worker), explicit release,
semantic reset/early errors, and safe reuse after page decommit.
Corpus and final library validation are pending. Suggested Test262 directories:
`language/statements/function` and `language/expressions/arrow-function`.

Remaining work: measure on a quiet host; verify the page prefix path; reduce
cold copied bytes in placement and semantic binding-map headers. Further arena
compaction needs evidence against its copying cost. The pool intentionally
keeps no script-owned output buffers, names, AST references, or execution roots.
