# Tier 0 suspension lane

Work begins at `f48a8487`; the final integration merges `ed5b51ca` at
`5308754d`. This lane implements per-invocation heap frames for
ordinary generators, async functions and async generators. Tiering remains opt-in.
The bytecode header records the suspension kind; lazy descriptor text kinds and
the default-off source selection remain unchanged. Native promotion reparses the
function's actual coroutine kind and uses the existing native transforms.

A frame owns the saved pc, exact register window, current lexical Scope,
root cleanup Scope and body-variable Scope,
receiver, arguments, metadata and handler state. Its one private callback resumes
the saved bytecode directly. Promotion of the function cannot redirect an older
suspended invocation. The exact window is allocated on first suspension and
reused; it is cleared while the live stack owns its contents, and all frame roots
are cleared on completion or an escaping exception. Stack windows remain bounded
at 65,536 roots and frame windows at 512 registers. Saved handler links are relative
to the window, because resumed invocations may execute at another stack depth.

`yield` and `await` save the window without a native state-machine transform.
Resume bytecode injects a throw into the active handler, or uses the emitter's
lexical cleanup stack for return; catch handlers do not intercept returns.
Copied finalizers can themselves yield or await. `yield*` forwards completion kinds
and preserves the exact synchronous delegate result, including value-getter
ordering. Async delegation and for-await use the existing async iterator and
promise helpers. Async functions use the existing PromiseResolve/reaction queue;
async generators keep the existing native request queue and driver. Synchronously
throwing PromiseResolve preparation resumes iteratively at the await site.

Native fallback remains for eval/with, unsupported metadata/context and
anonymous classes in named pattern defaults (their
name must exist before static initialization). The initial targeted matrix exposed
the latter existing pattern-emitter gap when generator bodies became eligible;
pattern defaults now use the same naming guard as ordinary named expressions.
No class storage, Scope layout or fallback-granularity implementation belongs here.

Per operation, suspension copies one register window into its owned GC array and
resumption copies it back. Wasm tables cannot bulk-copy to GC arrays, so these are
bounded in-runtime loops; no per-register host crossing occurs. Each invocation
currently owns a frame and Function callback, plus the
normal generator/promise allocations. Each suspension still allocates the ordinary
GeneratorResult (generators) or promise reaction; native iterator helpers retain
their ordinary argument/result costs. Native code, header/bytecode data, retained
table high-water capacity and guest frames must be counted separately. Measurements
and final correctness receipts will be recorded before handoff.

Development validation: the three exact-output suspension fixtures pass at off,
0, infinity and 2. The first unoptimized targeted selection had 3,647/3,647 passes
with tiering off and 3,613 at threshold 2; all 34 failures were named anonymous
class defaults in patterns. The 17 failing files (34 variants) pass after routing
those defaults through the existing naming fallback. That initial selection is an
iteration receipt, not the final merged correctness gate. The final checkpoint
uses the user's lighter scope: targeted suspension directories, threshold 2 versus
off, shipping optimization; the broad off/0/infinity/2 Test262 matrix is deferred.

The guest-heap probe (`examples/tier0_suspension.rs`) uses one script with 64
sync generators, 64 pending async functions, 64 async generators and 128 queued
async-generator requests. It retains the completed generator/promise objects.
Two independent process runs agree exactly. With 1-byte versus 65,536-byte typed
arrays, suspended infinity runs occupy 428,336 versus 13,009,712 guest bytes;
completed infinity runs occupy **377,096 bytes at either payload size**. The
register stack is empty after each script. Eager completed controls occupy
410,544 versus 4,604,336 bytes; threshold 2 occupies 410,120 versus 4,538,384 bytes.
The latter retain 64 and 63 large native buffers respectively; this is remaining
native-frame retention, not a tier-0 heap improvement claim for promoted frames.
These are post-full-GC guest occupancy measurements, separate from native mappings,
compilation peaks and heap capacity. The input scripts and all samples remain
under `target/suspension-memory/` and the final receipt records the observations.

The corpus probe preserves CRLF source bytes and permits unlimited output per
case. The first scratch conformance-batch attempt normalized CRLF and hit that
adapter's deliberate 128-KiB output cap on the console fixture; that attempt is
not a corpus gate. It additionally exposed a threshold-2 native class-field
per-iteration capture failure in `tier0-statement-islands.js`; baseline attribution
and final corpus results are recorded below. This lane does not change Scope
storage or native field-capture lowering.

A late lifetime audit found that the native async-generator driver completed an
unstarted coroutine on return/throw while retaining its private callback. For
an interpreted frame that callback retains parameter registers. The driver now
abandons that private callback's receiver, Scope and home-object references on
those two paths. It neither clears escaped Scope cells nor allocates a replacement
Function; the callback cannot run after this state transition. The exact-output
async fixture covers both paths, and a separate small/large retention control
checks their completed roots. This is also a native-driver retention correction.

The standalone mixed probe's heap statistics identify **192 frame objects of
72 bytes each (13,824 bytes)** on this Wasmtime build, in addition to callback
Functions, saved register arrays, scopes and ordinary protocol objects. Each
standalone frame stores seven i32 fields and eight GC references; saved arrays use four-byte
reference elements plus their allocation header/alignment. The interpreter's
store-wide table still starts empty, has a 65,536-root high-water bound and cannot
shrink. Pending invocations/requests are live semantic state, rather than a new
cache; no new unbounded registry or host request queue was introduced.

The cost model prioritizes cold compilation: the starting census attributed
5,911,980 inclusive quick native bytes to 185 suspending functions (182 with no
other blocker). Most are never entered during load. Moving their source bodies to
bytecode avoids native generator/async state-machine expansion before invocation;
it does not claim that copying a suspended register window makes hot code faster.
The per-invocation frame/callback allocation and per-suspension reference copies
are the runtime trade, while hot new invocations retain native promotion.

The added for-await-of matrix exposed two variants of a return from a yield in
an array-pattern default. The existing pattern cleanup handled throws only, so
return skipped its iterator close. Pattern cleanup now records iterator/done and
conditionally closes on return before outer cleanup, preserving original throws.
The dedicated exact-output regression covers both synchronous and asynchronous
patterns, promotion while suspended, close errors and original-throw precedence.
Positive-tier cache identity advances to v18. Escaping resume errors also dispose
frame roots if register-window allocation fails before dispatch starts.

Both broader failures are reproduced on the `f48a8487` reference source. Its
threshold-2 class fixture prints the first iteration's `0:1:2`, then `3:3:3` after
native promotion. Its native-child fixture reports two interpreted bodies, while
the existing library assertion still expects one: regexp and handlers ceased to
force native execution at the preceding syntax-b integration. The source and
assertion are unchanged in this lane. Baseline observations are preserved under
`target/suspension-reference/`; final receipts keep these failures explicit.

Final targeted shipping selection: **6,078/6,078 variants at off and 2**, identical
passing sets, 3,135 files. Final linked corpus: **658/658 infinity** (4,772,464
entries, no compilation) and **657/658 threshold 2** (5,846 entries / 3,098
compilations); the sole failure is the reproduced baseline class-field capture.
All ten new JS variants and both focused boundary/retention tests pass. The
release-config library-test LTO build was interrupted; the successful final
semantic checks used the normal agent test profile. Release CLI/probes and the
shipping Test262 selection were built and tested separately.

The final cold series sets the **separate lazy-bootstrap quick flag explicitly**.
On one CPU, three-run medians are **63.906G instructions / 6.641 s**, matched
reference **76.189G / 8.036 s**, eager **157.827G / 16.106 s**. The target is still
red. A separate full-bootstrap series (71.797G / 6.924 s) is preserved rather than
pooled. Actual load-cache native inspection uses the CLI's **4-MiB GC heap**:
base native bodies through load **12,256,193 bytes**, matched reference
**14,868,192**, eager **34,759,402**. Earlier probe figures used different heap,
inlining and bootstrap settings; the final receipt labels them separately. Exact
actual-cache function sizes match a recompiled quick4 configuration. The initial
native artifact has 12,931,072 text / 27,366,320 serialized bytes.

Net native source functions through load fall **2,760 → 2,611**, with one tier-up.
Of the 185 old suspension bodies, 160 interpret; 22 remain in selection/creation
contexts, two retain delete, one a separate parameter environment. The broader
context walk stops at already selected methods, retaining some coroutine children;
that selector/fallback work is left to the context lane. No Scope representation
or general fallback-granularity change is included here.

Zoo instruction changes stay within 5% (largest +4.408% Richards). The complete
release perf gate passes: worst compile CPU +1.25%, worst score -0.52%, output
+110 bytes, string scaling3.9937. Default-off broad integration still has the two
baseline library failures and class-field JS failure described above. This is a
suspension checkpoint with those integration blockers explicit, not a merge-ready
claim. The full gate tables, census and remaining work are in
[tiered execution](tiered-execution.md#phase-2-generators-and-async-suspension-suspension-lane)
and the [receipt](benchmarks/tier0-suspension-2026-11-05.json).

Fixed shared-runtime costs are counted separately from application bodies. The
candidate runtime is **1,483,252 Wasm bytes / 8,355,840 native text bytes /
11,984,200 serialized bytes**, versus reference 1,480,295 / 8,339,456 / 11,957,176.
Thus fixed native text grows 16 KiB; neither lower frame-allocation traffic nor
the smaller application body footprint is substituted for that cost.

## Combined suspension, template and class integration

`5308754d` merges `agent/tier0-phase1` at `ed5b51ca`. Both shared opcode
tables preserve all lane operations, and positive tier-cache identity is v21.
The incoming separate parameter/body environment requires preserving the
body-variable Scope across suspension in addition to the root used for cleanup.
A frame now stores seven i32 fields and nine GC references: **80 actual bytes**.
The 192 suspended mixed frames occupy 15,360 bytes, 1,536 more than standalone.
The saved register-array allocation and reuse policy is unchanged. The original
argument array remains when native creation helpers may consume its ABI; leaf
frames share the empty argument array. Native started-frame retention remains.

Boundary fixtures cover `super` after yield/await in generator, async and async
generator methods, and body-var declarations after yield/await when parameter
defaults created closures. Calls cross promotion while earlier bytecode frames
stay suspended. The stale native-child fixture now uses a BigInt literal to keep
its intended fallback boundary; generator, regexp, handler and delete syntax
have all become interpretable. Its exact stdout stays unchanged.

The final checkpoint follows the lighter lane scope: requested suspension
directories plus async expressions/arrows, Generator/AsyncGenerator prototypes,
for-await-of and template literals. Interrupted wider all-lane directory-union
runs are not checkpoint receipts. The full off/0/infinity/2 expanded matrix and
samples remain integration work. Final measurements are recorded in the final
suspension integration section of `tiered-execution.md`.

Final combined receipt: **6,192/6,192 shipping Test262 variants** at off and 2,
identical passing sets; **670/670 JS cases** at infinity and 2 and in ordinary
both-variant runs; composed library coverage **308 passed / 16 ignored**, all 56
selected integrations pass. Final focused boundaries also preserve template-site
identity across old suspended interpreter frames and promoted native calls.

Cold load is **42.61G instructions / 4.279 s** with the default full bootstrap,
versus matched f48a8487 **91.21G / 8.677 s**. Explicit quick bootstrap is
**37.94G / 3.896 s**. Both miss two seconds. Base.js compiles 765 source functions
initially plus one tier-up, with **4,654,199 full / 5,034,486 quick native bytes**
through load including helpers/implicit constructors. 184 of the original 185
suspending bodies interpret; one child remains under selection context. Remaining
full inclusive blockers are constructor creation context **1,895,883 bytes**
(overlapping super **1,725,165**) and selection context **388,677 bytes**.

Tiered Zoo's worst instruction change is **+4.408%**; all timed windows have zero
interpreter entries/compilations. The repeated release gate passes unchanged
budgets, with worst compile CPU +1.243%, worst score −0.116%, and 110-byte maximum
output growth. The first release Splay score outlier and the first contended full
cold series remain in the [receipt](benchmarks/tier0-suspension-merged-2026-11-05.json).
The full expanded four-threshold matrix is deferred under the lighter checkpoint
rule. Details, controls and the composed library reruns are in the final
suspension integration section of [tiered-execution.md](tiered-execution.md).
