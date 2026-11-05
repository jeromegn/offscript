# Tier 0 suspension lane

Work begins at `f48a8487`. This lane implements per-invocation heap frames for
ordinary generators, async functions and async generators. Tiering remains opt-in.
The bytecode header records the suspension kind; lazy descriptor text kinds and
the default-off source selection remain unchanged. Native promotion reparses the
function's actual coroutine kind and uses the existing native transforms.

A frame owns the saved pc, exact register window, current/function Scope,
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

Native fallback remains for eval/with, unsupported metadata/context, separate
parameter environments and anonymous classes in named pattern defaults (their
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

The suspended mixed probe's heap statistics identify **192 frame objects of
72 bytes each (13,824 bytes)** on this Wasmtime build, in addition to callback
Functions, saved register arrays, scopes and ordinary protocol objects. Each
frame stores seven i32 fields and eight GC references; saved arrays use four-byte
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
