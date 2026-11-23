# Tiered module functions

In a linked module graph, the module wrapper stays native. It creates the
module Scope, initializes hoisted functions, registers imports and drives
the existing generator or async-generator wrapper. Only function bodies use
the selected lazy policy. The CLI's `run --tiered` and `run --lazy` policies
reach the same loader as ordinary module execution. `FERROSCRIPT_TIERED_MODULES=0`
chooses eager module bodies even when either flag is present.

The compiler reuses the callable-eval selection and allows independently
admitted function trees. A leaf's preparation record can defer bytecode
emission until its first call. Other eligible functions keep bytecode and
creation recipes in the linked unit. Unsupported syntax/context stays on
the native path. The descriptor's module bit selects strict module grammar
when reparsing a body and enables the native `import()` and `import.meta`
lowering. Interpreted `import()` uses the same prelude entry with the binding
that holds the module's referrer key.

A module is a dynamic Scope owner. The interpreter leaves its captures on
the name-keyed path and the detached native compiler receives no fixed
outer slot claims for the module. Promoted batches may use the existing
module lookup cells to find a named binding, after checking the Scope and
slot metadata. The helpers route imports, uninitialized lexicals and
immutable writes through the module-aware runtime, including following the
exporter's live binding with the TDZ check.

The module cache still keys the unit by source text and compiler configuration.
The lazy policy and its descriptor domain enter the key. The same lazy
link record that scripts use carries relocatable names, data and descriptors.
The per-module first-call sidecar uses the existing deferred-body codec. Its
symbolic code cannot contain Store addresses. The module's first-call cache
has a 2 MiB record budget and a 2 MiB fresh-body staging budget. The latter
is allocated on demand. Symbolic module bodies also share the existing
bounded process-wide body cache. Promoted code uses the existing native
batch keys and records. A native wrapper owns the lazy namespace until the
module realm and any escaped module functions become unreachable.

The module path retains eager output byte-for-byte with the feature off in
the four-unit CLI regression graph. The compared classic linked script was
byte-for-byte identical to the baseline with either switch value.

## Imported read control

The test262-profile CLI ran a module function with a million additions of a
live imported binding and subtracted the counter from a zero-iteration run
of the same function. With generic lookup in the promoted batch this used
450.0 M instructions, against 412.0 M for eager f620f002 (+9.2%). Reusing
the validated module lookup cells in the promoted batch reduced the count to
386.0 M (−6.3%). The timed case saw the exporter's reassignment before all
million reads. Each count is the difference between medians of three
warm runs with synchronous promotion at threshold 2.

## Automatic Bowser visits

Bowser's automatic mode on Linux checks the ordinary eager module cache
before it looks for a lazy unit. The key depends on source text and the compiler configuration.
When the module is at least 1 KiB and misses that cache, the loader offers
a `ModulePrecompile` and proceeds with the lazy unit. Bowser's worker
compiles the same position-independent eager unit and publishes native code
then link metadata at the ordinary cache key. Both paths use the same
module frontend and full native code generator. While the worker runs,
another miss can reuse the lazy unit and its first-call records. The next
eager hit uses the ordinary loader without creating a lazy namespace.

Bowser admits at most 16 pending jobs, including the active job, and 32 MiB
of retained source. A key already pending cannot be queued twice. Queue
saturation, a graph gate that stays closed, waiting for admission and worker
or cache I/O errors are not attempts: the key stays eligible and is offered
again without a strike. A fill that was cancelled before it published, or
refused for memory, adds one strike per module key and document, however
often that document offers the key; publication clears the count. Three
documents with a strike, or one definitive failure, select the ordinary
eager loader, using a marker under the same build and source key.
Sources above 32 MiB go directly to that loader. A native unit or link
record that exceeds its cache limit, or a compile that fails within the
fill's smaller memory budget, is treated as a definitive failure.

Jobs offered by a static entry or a dynamic import completion wait for the
graph's foreground turn. The worker scans for an open gate every 10 ms.
A gate still closed after 2 s releases its queue slot. A ready native job has
750 ms to enter the allocator before it is put back. One low-priority frontend thread
and at most one native worker serve the queue. The worker can use up to
one third of the compiler budget, capped at 2 GiB. Foreground native work
retains the normal budget and slots: every foreground permit is the one it
would get with no fill, and the fill's reservation is compared with the
headroom left after all foreground commitments. If it does not fit, the
optional child is cancelled and the foreground waits for its permit to come
back; no foreground compile fails because of a fill, and no new fill starts
while a foreground request is waiting. A cancelled fill can restart from the
same Wasm twice during the visit, after 40 ms of foreground idle. Other platforms use the eager policy in
automatic mode.

Module observations specialize promoted batches in the current Store.
Modules neither read nor write the site's `TierUpHistory`. Their whole-module
precompile has no origin partition or feedback. Publishing an eager unit
through the worker or the fallback loader retires the matching provisional
wrapper and first-call sidecar. Lazy publishers recheck after writing, so
an already-linked visit can keep running without leaving obsolete records. Previously linked Stores keep the code and body data they
own. Until publication, disk records use the private file store's 512 MiB
unit budget. Module batches are never written to the disk cache. Bowser
also avoids a second native artifact for provisional wrappers. The shared function cache has
its own separate budget when enabled for quick native code.

Set `FERROSCRIPT_TIERED_MODULES=0` to use the eager path on every module.
`BOWSER_FERRO_MODULE_PRECOMPILE=0` is the paired-run control that holds the
background queue back while preserving first-visit tiering. Set
`FERROSCRIPT_MODULE_CACHE_TRACE=1` to log which tier linked, how the cache was
accessed and the module's key. The trace and the tiering switch are excluded
from the eager compiler policy digest.

## Speedometer 3.1 control with shared admission

In the eleven-suite, eight-visit run, all 41 eager module cache pairs shared
by the switch-on and switch-off arms were byte-identical. Every suite used
eager code by visit four. The scored instruction geometric mean was within
0.2% on visits four through eight. In the 32-suite run, the module suites
averaged +0.08% on visits four and five. React-Stockcharts-SVG was −0.30%
and Perf-Dashboard +0.02%.

First-visit load wall time in the eleven-suite run was 16.35 s eager and
16.76 s with tiering and the background queue. Scored page instructions
rose 22.35% by geometric mean. The background queue as tested did not
preserve the earlier first-visit load gain. Retained lazy module pairs
occupied 63.78 MiB and 13 first-call sidecars occupied another 0.55 MiB.
The browser's peak RSS rose from 1,094.3 to 1,240.9 MiB in that run.

## Speedometer 3.1 with foreground reservation

Eleven module suites, fresh caches and the same timing window in three arms:

| First visit | Eager | Queue held | Queue active |
| --- | ---: | ---: | ---: |
| Load wall time | 15.64 s | 9.36 s | 9.71 s |
| Scored page instructions | 18.51 G | 23.22 G | 22.94 G |
| Scored wall time | 2.01 s | 2.39 s | 2.42 s |

The active queue preserved most of the held-arm load gain. Load was 3.8%
slower than held and 37.9% faster than eager. Scored instructions were
16.60% above eager by geometric mean. Earlier eager adoption in two shared
graphs accounted for 0.187 G of the 0.279 G instruction reduction relative
to held. With the same load tiers, nine suites ran 0.092 G fewer
instructions with different promotion timing. At each suite's held-arm rate,
changed work accounts for −0.040 s of scored wall time. The +0.068 s residual
includes contention, scheduling and code-tier IPC differences.

All suites loaded fully eager by visit two. The 41 eager artifact pairs
matched byte for byte and no provisional pair or module first-call file
remained. Measured retained cache size was 365.03 MiB eager and 181.91 MiB
active. The earlier implementation duplicated transient artifacts in
compiler caches. Peak browser RSS was 1,101.3 MiB eager and 1,157.7 MiB
active. Child compiler memory is outside this measurement.

The 1 KiB floor retains ordinary eager loading for 20 suite URL paths with
9,458 total source bytes. Sixteen contained no functions. Ten measured eager
native callbacks below the floor took a median of 16.5 ms, against 38.3 ms
for 22 callbacks above the floor. The floor avoids paying for a second
compiler invocation on these small units.

In the 32-suite run, the module suites averaged +0.18% scored instructions
on visits four and five. Classics outside the three established noisy
cases averaged +0.06%. React-Stockcharts-SVG was +0.01% and Perf-Dashboard
−0.01%. TodoMVC-Svelte-Complex-DOM was a +3.48% classic outlier in this
pair. In the module-only run, TodoMVC-WebComponents had +2.2% page-thread
load instructions across visits seven and eight. Its load window starts
at the last scored step of the previous iteration. The remaining module
suites were within 0.6% in that window. The 32-suite retained cache was
446.67 MiB eager and 359.10 MiB active, with peak browser RSS of 1,378.3
and 1,385.3 MiB respectively.

A module call tree that writes an import is kept together for native
lowering. Splitting a nested writer into a separate unit added a frame
to its TypeError because eager compilation could inline the writer.
The regression fixture matches eagerly and under native lazy compilation.
Its import TDZ read still reports the function-entry column in tier 0 and
the call-site column after promotion. Classic scripts already use those
different position sources. Reconciling the position sources is separate
from module binding compilation.
