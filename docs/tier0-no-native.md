# Tier 0 setup programs: no-native preparation lane

This is the first checkpoint toward data-only script preparation, based on main
`520005ee`. Tiering remains opt-in. The checkpoint does **not** eliminate every
native body, skip Wasmtime, defer Boa, or introduce a new data-only embedding API.
Both `agent/tier0-phase1` and `test262/trunk` are ancestors; explicit merges before
the checkpoint gates reported already up to date. All work and scratch stay in
this worktree. Nothing is pushed and no Bowser source is changed.

## Changed path and cost model

A source function already starts in the bytecode interpreter. Its class, arrow,
closure and suspension setup can nevertheless have a native borrowed-frame
helper. These helpers run once per evaluated creation site, but all their bodies
were compiled before any script ran. The prior census attributes 813,515 native
bytes to 965 general class helpers, with further class recipes, creation helpers
and stubs. Most native for-in islands never execute at load.

The new guarded encoder consumes resolved helper IR, emits a compact data program
and removes the native helper. It preserves instruction order, the original four
frame arguments, typed runtime calls, independent Function creation, source sites,
class/private Scope objects, and constructor/lexical metadata. The precompiled
runtime supplies one bounded-register interpreter and a fixed vocabulary of call
bridges. It never crosses to the host per operation. Unknown IR retains the exact
native fallback; field-initializer hooks retain their existing ABI.

A strictly matched generated class-name finalizer restores only the helper's
local `$scope`. Supported programs cannot return or branch out of this wrapper.
On success the restore executes; on exception the entire borrowed frame is
cleared and the original exception is rethrown. General finalizers, explicit Wasm branches,
loops, raw text and unrecognized typed operations keep their native bodies.

Native code references inside supported creation programs use existing table-code
patch cells, including linked-unit rebasing. Synthetic constructors still have
native code in this checkpoint; their independent Function/source/environment
objects are created through the original factory. The exact-body constructor
sharing pass runs before encoding so these recorded references remain valid.

For-in now uses the existing bytecode emitter for ordinary safe loops as well as
loops with abrupt exits. The previous early island choice compiled whole loops
that the emitter could already interpret. Its iterator, lexical-environment,
Annex B initializer, break and continue implementation is unchanged. The Boa
island collector already walks loops with no island request, so nested creation
requests retain matching ordinals without changing the parser or scope analysis.

## Ownership, memory and remaining work

Setup programs use one-byte operations with operands only where needed. Integer
operands normally use allocation-free i31 references, with an exact boxed-number
fallback for values outside the signed i31 range. Calls use their original typed
runtime signature. The same bounded 65,536-entry register table supplies locals
and the operand stack. It is cleared on return, JavaScript throw and generator
return; there is no per-call frame object or process cache. Consumed operands can
remain roots until the helper returns, including across nested JavaScript calls.

Pooled immutable strings materialize only on first evaluation. A 12-byte data
record holds the source address, length and a Store-local reference-table index.
Equal uses of one pool global share that record. The reference table starts empty,
grows only for evaluated records, and lives with the Store. Its count is bounded
by referenced source-literal records, not by helper invocation count. Fresh linked
copies start with an empty cache; cached artifact bytes stay immutable. Unused
native pool globals are removed so the same unit does not retain two wrappers.
There is no per-operation scan. Table growth, old unit data and code remain
Store-lifetime costs; fewer native bytes alone do not establish lower RSS.

The encoder's helper maps, local maps, signature copies, code vectors and fixup
vectors die after compilation. Patch reads/writes use ordered data walks rather
than searching every segment for every helper. Raw-data relocations and hidden
canonical-name/string-value evidence use the existing linked-unit metadata.
Helpers with nullable GC type tests, unnamed parameters or windows larger
than the shared register stack retain native code. The encoder returns before
building metadata when there are no helper patch sites; pool-global liveness is
scanned only when a pool literal was encoded. The unoptimized funcref ABI retains
native creation helpers that require code references; for-in bytecode works in
both configurations.
Positive-tier cache identity is `tier0-setup-programs-v40`; independent snapshot
keys use `tier0-script-v4`. Tiering-off policy identities are unchanged.

The current encoder runs after the existing unit passes and source resolution.
It removes native compilation work but does not remove the initial lowering and
pass work that created its input. Most remaining class code is in mixed anonymous
class declaration islands that also contain ordinary expressions, including
native constructor-site caches. RegExp/template sites, object helpers, some
contextual setup, field hooks and unit entry/link code also remain native. Their
census and phase costs determine the next checkpoint; a data-only unit API is
premature while these functions remain. Boa work belongs to the parallel lazy
parse lane and is unchanged here.

## Checkpoint receipt (2026-11-05)

The large release measurement and broad gates freeze `1d7f7fe6`. Follow-ups
`712164ac` and `4806c382` narrow compiler acceptance and remove compiler lookup
work. They change no shared runtime code and emit the **exact same page Wasm**
(SHA-256 `32ee2ab1a2e4db93b136117401a818ed719d26a4c7542b9d7dd75dcdb5263fde`).
Their focused verification is recorded separately; the release host preparation
counts below precede those follow-ups. No improvement from the late empty-helper
fast return is claimed in those totals.

CPU 10, one compiler/Rayon thread, three fresh processes per component, shared
runtime **and fixed engines** cached, source/program artifacts cold. Instructions
are primary. Wall times vary substantially on the shared host even without other
work in this worktree. Independent component medians are not additive timings.

| Component | Full before → after, G instructions (seconds) | Quick before → after, G instructions (seconds) |
| --- | --- | --- |
| Boa syntax + scopes | 3.477 (0.484) → 3.491 (0.973) | 3.476 (0.524) → 3.489 (0.580) |
| Oxc parse/scopes/bytecode | 0.952 (0.165) → 0.952 (0.362) | 0.952 (0.178) → 0.951 (0.177) |
| Ferroscript lowering + passes | 1.943 (0.266) → 1.902 (0.918) | 1.944 (0.306) → 1.898 (0.287) |
| Other frontend, instructions by subtraction | 2.020 → 1.662 | 2.016 → 1.671 |
| Entire frontend | 8.391 (1.176) → 8.007 (1.440) | 8.388 (1.300) → 8.009 (1.732) |
| Initial Wasmtime compilation | 6.091 (0.520) → **1.286 (0.184)** | 4.779 (0.429) → **1.091 (0.094)** |
| Execute, including one promotion and cached-engine instantiation | 0.223 (0.028) → 0.236 (0.101) | 0.281 (0.034) → 0.300 (0.034) |
| Whole embedding window | 14.763 (1.763) → **9.589 (1.517)** | 13.508 (1.749) → **9.465 (3.108)** |

For the same shim + base + marker source, **QuickJS-NG compile-only is 1.563 G /
0.139 s**. Ferroscript's frontend + initial-native preparation is approximately
14.482 → 9.293 G Full and 13.167 → 9.100 G quick. This comparison excludes JS
execution on both sides; it is still far from the QuickJS goal. The remaining
**~8 G frontend**, including **~1.9 G lowering/passes**, is explicit evidence that
late helper encoding alone cannot reach oxc-only preparation.

Actual Full CLI loads, including the workload check, measure **14.798 → 9.627 G**
with medians **1.871 → 1.458 s**. Every marker matches. Final alternating repeats
retain 14.769 → 9.592 G Full and 13.511 → 9.465 G quick; wall medians are
3.136 → 2.310 s Full and 2.948 → 1.928 s quick. These repeated but variable times
support no stable browser-navigation or first-paint latency claim.

A rejected extra repeat copied the native files into a non-private cache
directory. The loader correctly refused it and compiled the shared runtime in
the counter window (about 60.7/55.7 G Full totals). It is excluded. The corrected
repeat uses private directories and 0600 native files, as the main harness does.

### Native code and memory

| Initial combined unit | Before | After |
| --- | ---: | ---: |
| Native functions | 2,233 | **390** |
| Native body bytes | 1,285,222 | **252,757 (-80.3%)** |
| Native text | 1,552,384 | 339,968 |
| Serialized native image | 12,742,032 | 11,302,968 |
| Wasm code bytes | 307,236 | 66,340 |

All **15,451 base.js source functions** still start interpreted; one promotes
through load. The machine/helper counts above are different from source counts.
The remaining leading native groups are 81 mixed class-declaration helpers /
161,870 bytes; 242 RegExp helpers / 32,835; init / 28,662; 16 object-method helpers /
10,284; and 14 class assignment sites/thunks / 4,669. Template, recipe, global-read,
synthetic-constructor and entry code also remain. No no-native or data-only-unit
completion is claimed.

The 8,881 data programs occupy **732,724 bytes**, including **71,048 header
bytes**. Their 325 shared literal records add **3,900 bytes**. These immutable
programs and mutable cache cells are copied into guest data and remain after
promotion. The constant table starts empty and retains at most one root per
evaluated record for each loaded unit; its backing capacity and bookkeeping have
not been separately measured. The existing register table remains bounded to
65,536 references. Function, Scope and suspended-frame layouts are unchanged;
background tests still measure DynamicState 712 and embedding State 160 bytes.

The fixed cached runtime grows **1,486,581 → 1,491,940 Wasm bytes**; code
880,577 → 885,512; native bodies 7,106,869 → 7,127,788; text 8,388,608 →
8,409,088; serialized image 12,022,680 → 12,052,688; functions 3,995 → 4,001.
This fixed cost is separate from per-script work. Serialized images, Wasm/data,
guest copies and mapped code overlap and must not be summed as RSS.
Actual CLI process peaks are **358.1–373.0 MiB before / 370.5–386.1 MiB after**.
The mixed compiler/load peaks therefore establish **no resident-memory saving**.
Eager Boa, temporary IR and allocator retention still dominate that question.

### Independent units and QuickJS reference

The replay uses the actual `LazyScriptSnapshot::independent` →
`compile_lazy_script_snapshot` → `link_lazy_script_unit` path, persisted metadata,
two fresh realms and a changed synthetic inline. Cold windows include transport,
link and execution, not just compilation.

| Cold independent visit | Before | After |
| --- | --- | --- |
| Full | 16.472 G / 2.352 s | **10.553 G / 4.316 s** |
| Quick | 15.139 G / 2.181 s | **10.403 G / 2.006 s** |

The Full wall result is noisy: alternating repeats give 16.471 → 10.551 G /
3.602 → 2.637 s. Warm changed-inline windows retain 0.2835 → 0.2846 G Full and
0.3398 → 0.3473 G quick. The cache/linking benefit is preserved.

Per-script quick frontend/native/link/execute medians, milliseconds:

| Script | Before | After | QuickJS compile-only, G / ms |
| --- | --- | --- | --- |
| dom-shim.js | 13.461 / 15.808 / 0.165 / 0.130 | 15.987 / 16.079 / 0.169 / 0.164 | 0.00246 / 0.275 |
| base.js | 1628.161 / 461.772 / 14.361 / 13.590 | 1827.642 / 82.386 / 16.214 / 14.173 | 1.588 / 137.550 |
| Synthetic inline | 3.438 / 2.120 / 0.044 / 0.015 | 3.397 / 2.011 / 0.055 / 0.020 | different source; not compared |

Base's independent native text shrinks **1,548,288 → 290,816 Full** and
**1,728,512 → 352,256 quick**. Its external data grows 9,555,284 → 10,113,016,
while Wasm shrinks 4,465,750 → 3,787,945 and relocation records shrink
3,489,320 → 3,479,136. Metadata is still a substantial preparation cost.

QuickJS compile-only for the remaining actual corpus, G instructions / ms:
inline0 0.13704 / 6.688; inline1 0.03689 / 1.731; inline2 0.00482 / 0.298;
intersection-observer 0.00317 / 0.352; network 0.00908 / 0.900; scheduler
0.00514 / 0.532; spf 0.02545 / 2.354; web-animations 0.03532 / 3.166;
webcomponents 0.04575 / 4.199. The corresponding **Ferroscript actual-small-script
and per-phase independent-API census remains unfinished**, rather than being
represented by the synthetic inline replay. This is an explicit next-checkpoint
measurement gap.

### Correctness, steady execution and compiler audit

The full linked JS corpus passes **694/694 at infinity** (4,808,424 entries,
zero compilations) and **694/694 at 2** (6,833 entries, 3,231 compilations), both
compiler configurations, exact stdout and empty register windows. All 10
script-unit embedding tests and both threaded background tests pass. Focused
independent cases pass 22/22 at each threshold. Shipping off/2 Test262 each pass
**19,385/19,413**, with identical passing-set SHA-256
`c498a8fe63606b0eb1d43fc321504288560522fe0c731d5aabb0ceb2b50f2f2f`,
24 identical runtime failures and four unsupported variants. Reports were recorded
only through `scripts/test262-progress.py record`. The final expanded full
threshold matrix remains the separate pre-main integration gate.

All seven default-off portable minimal/Zoo outputs are byte-identical, so the
ordinary release perf gate is skipped under the user's waiver. The separate
three-repeat warmed Zoo instruction gate passes: RayTrace -0.1432%, Richards
**+4.4081%**, Navier-Stokes +0.0371%, DeltaBlue +2.4629%, Splay +1.0868%,
Crypto +0.0393%. Every timed window has zero interpreter entries and compilations.

An infinity-threshold class-creation driver, setup-subtracted and warmed, costs
**16,537.952 → 18,586.012 instructions per class (+12.4%)**; wall medians are
1.143 → 1.342 microseconds. It includes construction, captured methods and a
static call. This measures an interpreter cost, not a hot native regression.

The final compiler-only audit avoids building metadata for empty helper sets,
rejects nullable type tests and impossible windows, and filters removed helpers
out of native outlining. The previous rename-compatible function lookup scanned
all remaining functions for each removed class helper. Reusing the existing
removal set reduces the same-profile `tier0 shared creators` phase
**428.645 → 327.284 M instructions (-23.6%)**, 49.747 → 37.344 ms. These are
`test262`-profile diagnostic samples, **not** a subtraction from release totals.
The follow-ups pass 32 focused JS and 22 independent cases at 2, and preserve the
measured page Wasm exactly. The broad gates above precede these conservative
compiler-only follow-ups; this distinction is retained in the receipt.

### Next checkpoint and reproduction

Finish the actual-small-script/API phase census first, then eliminate the
remaining mixed class initializer and script-root code. Move guarded setup data
emission before native lowering/passes, with deferred source/name fixups; the
unchanged ~1.9 G pass/lowering cost is the evidence for doing so. Field hooks and
shared default constructors must also become runtime/data operations before a
fully data-only unit is possible. Boa remains the parallel lane's responsibility.

A fixed precompiled entry-template module is a candidate once a unit has no
source-specific code: import one immutable record-address global per instance,
then call a runtime script-record entry. It could preserve the existing zero-arg
`wasmtime::Func`/PAGE_LINKED exception path while reusing compiled template code
across scripts. Keep source-specific relocation/name metadata outside the code
cache key. This is a design to measure, not an implemented API or claimed saving.

Builds use `scripts/agent-cargo.sh`; release uses its `rustc --release` passthrough
under a host-wide build-slot lock. Measurements use `bench/tier0/load-cost.py`,
`e2e.py`, `units.py`, `steady.py`, `native-census.py` and the new
`quickjs-compile.py`. The QuickJS example builds with `--features http-quickjs`
and `CFLAGS=-O3`; its acknowledged window surrounds `JS_Eval` with
`JS_EVAL_FLAG_COMPILE_ONLY`, excluding context creation, I/O and execution.
Scratch, frozen binaries, failed/noisy experiments and raw repeats remain under
`target/no-native/`. The [machine-readable receipt](benchmarks/tier0-no-native-2026-11-05.json)
retains component counts/times, unit sizes, gates and audit provenance.
