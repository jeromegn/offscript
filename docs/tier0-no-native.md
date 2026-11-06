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

## Second checkpoint: early setup, script roots and site data

This continuation fast-forwards `b43750a8` to integrated `f9028554` before
measurement, then merges the indirect-eval integration `f3935df4` at `133fd82c`.
`test262/trunk` is already an ancestor. Tiering remains opt-in. Production work
is `e0c38468` and `8c2a5a72`; the receipts below distinguish their
measurements from the earlier checkpoint. Work and scratch remain in this
worktree, under `target/no-native2/`.

Binding analysis still consumes the complete helper bodies and compiler capture
edges. Source descriptors and shared lazy factories are then resolved, and the
guarded setup encoder runs **before** numeric, suspension, constant-pooling and
local passes. Removed stubs/helpers are excluded from native pass selections;
implicit-constructor lists are narrowed to their remaining definitions. This
avoids the rename-compatible linear lookup fallback for removed names. Actual
JavaScript-to-IR lowering and binding analysis still happen: this checkpoint
does not claim emission before native lowering or an oxc-only frontend.

The vocabulary now includes literal arrays/objects/methods, construction-site
operations, RegExp records and private field initialization. Mutable RegExp and
NewSite caches become four-byte data cells. A cell holds zero until first write,
then one reference-table index plus one. Every native fallback use of a moved
cache is rewritten to the same cell, retaining identity, mutation and aliasing.
Each evaluated site retains at most one current cache value, as its native
Global did; there is no per-invocation root or host crossing. Unknown globals,
typed operations, control flow and unsupported helpers retain native code.

Literal strings and IEEE-754 number bits use immutable twelve-byte records and
materialize on demand in the existing Store-local constant table. Equal source
ranges/numeric bits share a record within an encoding pass; signed zero and NaN
bits remain distinct. The encoder consumes literal construction sequences
before the native constant-pooling passes and avoids reboxing a literal through
the bridge. Compiler maps, fixups and IR die after preparation. The data and
reference table have the Store lifetime; host artifact-cache bounds remain the
embedder's responsibility. Register windows retain their fixed 65,536-reference
bound and are cleared on normal return and JavaScript/generator exceptions.
Consumed temporary operands can remain roots until their setup program returns.

Guarded script roots use the same interpreter. Declaration-instantiation checks,
strictness stores and script boundaries keep their original order. Unsupported
branches, loops and exception regions retain the original root. Independent
script completion is a frame-local value only when no other function or export
can observe its intermediate unit global; the existing generated entry still
saves/restores completion on recursive evaluation. The remaining native root is
a short call into the runtime. Empty function directories reserve no data bytes.

Field-initializer hooks use bit 31 of their existing header word to distinguish
a setup-record address from a native code index. The common runtime hook selects
the appropriate ABI without constructing a Function or argument wrapper.
Linked relocation preserves this tag. Compiler-only `ref.func/drop` capture edges
are removed after binding analysis when their hook is retired. Native promotion
continues reading the original constructor descriptor/header and therefore uses
the same initializer data after tier-up. Complex hooks keep their native path.

Default constructors without instance initialization or private/with context
use two fixed precompiled runtime bodies. Each class still creates a fresh
Function, prototype and source descriptor. Derived forwarding keeps its actual
constructor and original new.target/arguments through the existing super-call
helpers. The runtime factories keep both code entries in the shared code table;
linked data rebases only unit-local code indices. Constructors with instance
initialization retain their general lowering. No Function/Scope/frame layout
changes are introduced.

Positive-tier policy identity is
`tier0-oxc-leaf-facts-early-setup-sites-v42`; independent snapshot identity is
`tier0-script-v5`. Off-mode policy strings are unchanged. The optional
`FERROSCRIPT_TIER_SETUP_DUMP` diagnostics also show roots and implicit bodies.

### Entry-template experiment and current boundary

`examples/tier0/entry_template.rs`, enabled by `PROBE_ENTRY_TEMPLATE=1` in
`tier0_prepare`, measures a functional success-path entry-template prototype.
It requires exactly the native init/link/run carrier and finds the setup record
from the real unit. One immutable `fs_unit_record` import binds each instance;
the template calls the common recipe entry using the original relocated data,
name registration, source pins and lazy namespace. Its code bytes contain no
source-specific relocation/name metadata. The probe separately times first
native compilation, reuse of the immutable Module, instantiation and execution.

This is deliberately an experiment, **not a shipping data-only loader**. The
existing loader/module prepares and links the data outside those template
windows; the prototype only covers successful script execution. A production
replacement must move link/name/relocation metadata out of the native code key,
validate eligible units, preserve repeated/reentrant execution and exceptions,
and retain the general native fallback. Residual unsupported setup is still
native in the large page. Timing a Module clone does not claim that all remaining
loader or frontend work has disappeared.

### Measured receipt (2026-11-05)

The frozen performance comparison is integrated `f9028554` against `8c2a5a72`,
after integrating `f3935df4`. Measurements pin CPU 10 and one compiler/Rayon
thread, with source/unit/hot-code caches cold and shared runtime/engines cached.
Three repetitions alternate reference/candidate for independent units. Own
builds/tests had completed before these repeats; other work on this shared host
still makes seconds noisy. Phase medians come from separate runs and are not
additive. These are preparation measurements, not navigation-to-first-script
latencies. Both probes use the Script runtime; “Quick” selects Bowser's quick
native compiler/bootstrap configuration, without operating Bowser.

The combined source is dom-shim.js plus base.js and the drain script. Each cell
below is **G instructions / seconds**, before → after. Native means initial
source-unit compilation, excluding the already cached runtime and engines.
Setup encoding is included within passes. Boa syntax/scopes and oxc are within
frontend. Full total includes load execution.

| Phase | Full | Quick |
|---|---|---|
| Prepare and execute | 8.697 / 1.313 → 6.565 / 1.000 | 8.569 / 1.151 → 6.601 / 0.940 |
| Frontend | 7.103 / 1.083 → 6.174 / 0.898 | 7.100 / 1.044 → 6.174 / 0.894 |
| Initial native compilation | 1.297 / 0.114 → 0.087 / 0.014 | 1.105 / 0.090 → 0.067 / 0.011 |
| Load execution | 0.235 / 0.030 → 0.239 / 0.028 | 0.300 / 0.031 → 0.297 / 0.031 |
| Boa syntax | 2.273 / 0.319 → 2.278 / 0.307 | 2.273 / 0.297 → 2.278 / 0.300 |
| Boa scopes | 0.396 / 0.058 → 0.396 / 0.054 | 0.397 / 0.053 → 0.396 / 0.053 |
| oxc parse/scopes/bytecode | 1.027 / 0.179 → 1.027 / 0.181 | 1.027 / 0.172 → 1.027 / 0.172 |
| Native IR lowering | 0.528 / 0.101 → 0.529 / 0.096 | 0.528 / 0.096 → 0.528 / 0.093 |
| Passes including early setup | 1.309 / 0.177 → 0.837 / 0.120 | 1.306 / 0.148 → 0.838 / 0.115 |
| Early setup encoding | 0.000 / 0.000 → 0.231 / 0.022 | 0.000 / 0.000 → 0.230 / 0.020 |
| Late shared creators | 0.223 / 0.027 → 0.002 / 0.000 | 0.223 / 0.021 → 0.002 / 0.000 |

QuickJS-NG compile-only for that combined source is **1.563 G /
0.216 s**, excluding execution/context creation/source I/O. Full CLI's
same old/new API path measures 8.690 → 6.561 G; the actual new release CLI
measures 6.595 G (median 1.534 s). No old release CLI binary was retained, so
that last number is a new-head cross-check, not a paired CLI comparison.

Independent-unit tables use the actual eleven corpus files through
`LazyScriptSnapshot::independent` → `compile_lazy_script_snapshot` →
`link_lazy_script_unit`. There is no source execution or snapshot serialization
in these windows. Each cell is **M instructions / milliseconds**; Ferroscript
cells show before → after. QuickJS is compile-only eval of the same file.

#### Full independent units

| Script | QuickJS | Frontend | Native | Link | Total |
|---|---|---|---|---|---|
| base.js | 1587.88 / 218.42 | 7898.54 / 2107.86 → 6978.15 / 1884.77 | 1154.72 / 138.83 → 89.17 / 13.42 | 102.95 / 18.90 → 101.81 / 29.07 | 9152.98 / 2295.60 → 7168.93 / 1934.17 |
| dom-shim.js | 2.46 / 0.40 | 121.57 / 15.96 → 81.80 / 14.19 | 210.29 / 19.18 → 7.03 / 1.40 | 1.03 / 0.22 → 0.55 / 0.13 | 332.86 / 39.50 → 89.34 / 19.26 |
| inline0.js | 137.04 / 11.61 | 164.68 / 20.73 → 165.34 / 28.21 | 21.28 / 3.00 → 7.05 / 1.44 | 2.62 / 0.57 → 2.60 / 0.71 | 188.57 / 26.95 → 174.96 / 31.17 |
| inline1.js | 36.89 / 2.46 | 65.83 / 11.31 → 68.51 / 12.58 | 9.85 / 1.82 → 9.85 / 1.70 | 0.22 / 0.20 → 0.22 / 0.18 | 75.89 / 14.84 → 78.60 / 17.10 |
| inline2.js | 4.82 / 0.52 | 55.70 / 10.44 → 58.50 / 13.95 | 8.11 / 1.90 → 7.05 / 1.81 | 0.58 / 0.18 → 0.58 / 0.19 | 64.45 / 11.74 → 66.14 / 15.43 |
| intersection-observer.min.js | 3.17 / 0.51 | 68.51 / 13.73 → 67.32 / 12.72 | 25.22 / 3.52 → 7.03 / 1.68 | 0.31 / 0.14 → 0.29 / 0.14 | 94.05 / 18.70 → 74.62 / 12.78 |
| network.js | 9.08 / 0.97 | 95.27 / 14.95 → 90.87 / 14.39 | 29.95 / 5.77 → 7.05 / 1.54 | 0.63 / 0.19 → 0.60 / 0.16 | 125.83 / 19.43 → 98.49 / 16.65 |
| scheduler.js | 5.14 / 0.79 | 75.20 / 16.07 → 74.63 / 13.30 | 8.65 / 1.59 → 7.04 / 1.42 | 0.39 / 0.14 → 0.40 / 0.12 | 84.17 / 15.08 → 82.05 / 17.94 |
| spf.js | 25.45 / 3.50 | 176.67 / 25.41 → 162.98 / 32.90 | 34.17 / 4.23 → 7.05 / 1.64 | 1.71 / 0.42 → 1.68 / 0.37 | 212.54 / 28.78 → 171.69 / 25.23 |
| web-animations-next-lite.min.js | 35.32 / 3.25 | 208.07 / 28.64 → 180.85 / 26.95 | 100.81 / 10.08 → 7.03 / 1.85 | 1.78 / 0.37 → 1.57 / 0.38 | 310.52 / 49.49 → 189.37 / 37.79 |
| webcomponents-sd.js | 45.75 / 4.38 | 271.99 / 37.90 → 238.84 / 44.70 | 84.59 / 9.74 → 7.05 / 1.44 | 2.81 / 0.56 → 2.63 / 0.46 | 359.32 / 59.03 → 248.55 / 48.71 |

#### Quick independent units

| Script | QuickJS | Frontend | Native | Link | Total |
|---|---|---|---|---|---|
| base.js | 1587.88 / 218.42 | 7893.09 / 2385.10 → 6977.84 / 2081.68 | 961.07 / 125.76 → 67.89 / 9.99 | 102.97 / 27.82 → 101.82 / 30.09 | 8958.22 / 2501.96 → 7147.70 / 2054.91 |
| dom-shim.js | 2.46 / 0.40 | 121.58 / 16.28 → 81.70 / 18.79 | 190.62 / 20.19 → 5.85 / 1.45 | 1.03 / 0.26 → 0.54 / 0.15 | 313.24 / 43.60 → 88.16 / 16.96 |
| inline0.js | 137.04 / 11.61 | 164.66 / 26.95 → 165.33 / 26.33 | 13.45 / 1.93 → 5.86 / 1.14 | 2.62 / 0.51 → 2.60 / 0.56 | 180.77 / 31.06 → 173.74 / 30.52 |
| inline1.js | 36.89 / 2.46 | 65.83 / 14.49 → 68.51 / 14.51 | 7.61 / 1.41 → 7.62 / 1.37 | 0.22 / 0.20 → 0.22 / 0.22 | 73.65 / 12.36 → 76.38 / 17.02 |
| inline2.js | 4.82 / 0.52 | 55.68 / 12.80 → 58.47 / 10.41 | 6.52 / 1.55 → 5.84 / 1.16 | 0.58 / 0.18 → 0.58 / 0.19 | 62.82 / 12.32 → 64.93 / 11.82 |
| intersection-observer.min.js | 3.17 / 0.51 | 68.50 / 17.09 → 67.32 / 15.90 | 19.43 / 2.66 → 5.85 / 1.19 | 0.31 / 0.15 → 0.29 / 0.11 | 88.26 / 14.99 → 73.45 / 15.75 |
| network.js | 9.08 / 0.97 | 95.25 / 18.87 → 90.84 / 14.11 | 23.87 / 3.50 → 5.85 / 1.19 | 0.63 / 0.17 → 0.60 / 0.17 | 119.82 / 18.69 → 97.34 / 16.55 |
| scheduler.js | 5.14 / 0.79 | 75.09 / 11.82 → 74.60 / 12.47 | 6.81 / 1.61 → 5.87 / 1.14 | 0.39 / 0.14 → 0.40 / 0.13 | 82.30 / 18.28 → 80.88 / 16.88 |
| spf.js | 25.45 / 3.50 | 176.69 / 24.11 → 163.05 / 24.58 | 27.62 / 3.39 → 5.86 / 1.41 | 1.72 / 0.31 → 1.69 / 0.29 | 205.82 / 28.88 → 170.56 / 34.49 |
| web-animations-next-lite.min.js | 35.32 / 3.25 | 208.25 / 38.99 → 180.75 / 30.34 | 86.22 / 8.41 → 5.86 / 1.27 | 1.79 / 0.39 → 1.57 / 0.34 | 296.13 / 36.90 → 188.19 / 36.38 |
| webcomponents-sd.js | 45.75 / 4.38 | 271.56 / 41.76 → 238.86 / 46.14 | 73.08 / 7.80 → 5.85 / 1.18 | 2.82 / 0.54 → 2.63 / 0.46 | 347.89 / 51.46 → 247.41 / 47.50 |

The large-script preparation target is not met: combined preparation is still
about four times QuickJS's compile-only instructions. DOM shim improves from
333 M to 89 M at Full (313 M to 88 M at Quick), against QuickJS's 2.46 M. The
remaining fixed frontend/loader costs matter much more than syntax size here.
Inline1 and inline2 regress by 2.71 M and 1.69 M at Full in the frozen comparison;
their native compilation is unchanged or smaller. A final compiler-only audit
uses exact immutable ABI-name lookup for the setup call vocabulary, avoiding
whole-module scans for absent reserved helpers. It saves roughly 0.5 M per small
script, with identical emitted combined-page Wasm and 60/60 focused corpus
checks. Its separate four-file receipt is **not** substituted into the broad
frozen tables. The regression is reduced, not eliminated. Runtime baseline
reconstruction still regenerates helper bodies on a compiler thread; reducing
that fixed work needs a measured follow-up.

### Code, data and retention

The initial Full native body sum drops **251,652 → 13,384 bytes** (94.7%); Quick
305,348 → 16,270. Native function count falls **389 → 12**, Wasm code-body bytes
66,205 → 3,153, Full native text 344,064 → 24,576 and Quick text 401,408 → 24,576.
The load separately promotes one source function; that later module is outside
this initial-unit census. This is not a claim of zero native promotion. All 15,600 source functions in the combined source
initially select interpretation. Setup covers 9,228 helpers and one script root,
with 834,116 bytes of setup records. The remaining initial native bodies are:

| Kind | Functions | Full native body bytes |
|---|---:|---:|
| Mixed class declaration groups | 5 | 8,504 |
| Object-method helper | 1 | 922 |
| Tagged-template helpers | 3 | 1,143 |
| Init carrier | 1 | 115 |
| Global-read carrier | 1 | 373 |
| Entry | 1 | 2,327 |

The 242 RegExp helpers, assignment thunks and large root are retired. The former
81 mixed declaration groups become five, so mixed initializers are **not fully
eliminated**. The remaining islands are 776/1115/1333/1367/1444 (mixed classes),
151 (object), and 7/32/859 (templates) in the combined source census.

Accounting includes the cost moved into data and fixed code: unit data grows
10,757,880 → 10,873,668 bytes, while total portable unit Wasm shrinks only
10,893,914 → 10,888,074. Full serialized unit drops 11,307,032 → 10,926,704 bytes;
Quick 11,380,848 → 10,926,832. The fixed runtime grows from 4,001 to 4,008 defined
functions, Wasm 1,491,940 → 1,495,553 bytes, Full native text
8,409,088 → 8,425,472 (+16 KiB), and Quick text 5,873,664 → 5,881,856 (+8 KiB).
These shared costs are excluded from per-script native timings but remain real.

Post-load diagnostics count 2,065 logical constant reference slots and a
716-reference logical register capacity; these are not allocator capacities or
RSS measurements. Whole-process compiler/load peak RSS does **not demonstrate a
saving**: Full medians 346.3 → 354.2 MiB, Quick 345.9 → 352.7 MiB. The current
DynamicState test layout is 720 bytes and embedding state 160; the +8-byte
DynamicState change from the prior integration is the eval cache. Setup leaves
Function, Scope and frame layouts unchanged. Data/literal roots live with the
Store even after promotion; temporary operands can retain references until a
setup program returns. No unbounded per-invocation cache or new per-element
host/Wasm crossing is introduced.

### Template evidence and next checkpoint

Two distinct small sources and the actual DOM shim produce the same 12,393-byte
template Wasm (SHA-256
`2cb4127eb2c7a14d5f4bbefd4614672fec31ec8a023fd9ae570e26549c1cd602`), with
4 KiB native text. Both small sources return their expected `42` output and DOM
shim executes successfully. Full template compilation is 10.65 M instructions /
about 1.15 ms; Quick 8.89 M / 0.95 ms. Reusing its immutable Module costs
1,754–1,779 instructions / about 0.3 microseconds; instantiation costs roughly
16 K / 6–8 microseconds. This establishes a reusable code key and a substantial
native compilation opportunity for small data-only units. It does not remove
the original loader, which is outside the template windows. Production reuse is
therefore deferred to the next checkpoint with these concrete tasks:

1. Emit the remaining five class, object and template islands as guarded data;
   move setup generation before native lowering/bindings, rather than merely
   before subsequent passes. Coordinate the needed scope/source facts with the
   oxc-owned scope-plan lane; retain native fallback for unknown shapes.
2. Add a runtime script-record entry with the existing script completion,
   strictness, repeated/reentrant execution and exception semantics. Move data,
   creator/name relocation and namespace/source pins into a data-only link
   record. Cache the immutable entry Module per runtime/engine configuration,
   outside the source-specific key. Keep the measured prototype separate until
   that loader passes independent/linked/eval and background tests.
3. Profile per-thread runtime-baseline reconstruction and avoid building bodies
   that are discarded immediately; rerun tiny scripts and layout/size/RSS checks.
   Do not infer a general memory win from lower allocation traffic.

### Correctness and reproduction

The frozen `8c2a5a72` gate passed the complete linked JS corpus at infinity and
2, **704/704** at each threshold, in both compiler configurations. Interpreter
entries were 4,809,158 / 7,223; observed compilations 0 / 2,920. Script-unit
embedding tests passed 10 (two explicit ignored), background tests passed two,
and the focused cold independent corpus passed 60/60, including linked units,
class/field/private/setup cases. A warm-cache fixture run was discarded because
it asserted a new compilation profile must occur even when native cache reuse
already fulfilled tier-up; the fresh-cache run is the recorded gate.

Optimized targeted Test262 at off and 2 runs 23,280 variants each: **23,252 pass,
4 unsupported, 24 runtime failures**, with identical passing paths and outcomes
and no lost passing variants. The selection covers class statements/expressions,
arrows, async functions, generators, async generators, global/function code,
var/let/const, RegExp, objects and new expressions. The sorted passing-pair hash
is `8086d7067e21c392fac58fa0f53a727867a7000fb96507023774be61f11e5882`.
New progress records use `scripts/test262-progress.py record`; no campaign,
aggregate ledger, runner or gate was changed. A stale development-CLI attempt
was abandoned before these runs and supplies no gate results.

All seven default-off whole-Wasm outputs remain byte-identical: minimal and the
six Zoo programs. The release perf gate is skipped under the user's explicit
byte-identity waiver. The warmed tiered Zoo instruction gate (three warmups and
three repeats, zero timed interpretation/compilation) changes raytrace −0.27%,
Richards +4.41%, Navier–Stokes +0.04%, DeltaBlue +2.26%, Splay +1.09%, Crypto
+0.03%; all within 5%. The final full off/0/infinity/2 Test262 matrix remains an
integration-end gate.

A final integration-head refresh and its rerun results are recorded below;
these are distinct from the frozen paired performance measurements. All raw
repetitions, rejected diagnostics and logs remain under `target/no-native2/`.
The [machine-readable second receipt](benchmarks/tier0-no-native2-2026-11-05.json)
contains per-file source hashes, phase instructions/seconds, native body maps,
fixed runtime sizes, RSS, code-template evidence and gate provenance.

### Final integration refresh

Final production source is `b687df3f`: merge `3f02bc07` brings in
`agent/tier0-phase1` at `232f6e2f` (indirect-eval functions), and `b687df3f`
merges `test262/trunk` at `69a5c068` (WAT instruction separation). Both merge
cleanly; no gate, runner or other worktree is changed. Gates are rerun after
these merges. The complete linked corpus passes **710/710** at each of infinity
and 2, both compiler configurations; interpreter entries 4,809,627 / 7,414,
compilations 0 / 3,380. Embedding passes 10, background passes three, and the cold
independent selection (including the new eval cases) passes **72/72**. Layouts
remain DynamicState 720 and embedding state 160 bytes.

Optimized Test262 off: 23,280 variants, statuses `{'pass': 23252, 'unsupported-compiler': 4, 'runtime-failure': 24}`, passing hash `8086d7067e21c392fac58fa0f53a727867a7000fb96507023774be61f11e5882`.

Optimized Test262 2: 23,280 variants, statuses `{'pass': 23252, 'unsupported-compiler': 4, 'runtime-failure': 24}`, passing hash `8086d7067e21c392fac58fa0f53a727867a7000fb96507023774be61f11e5882`.

Lost passing variants: 0; gained: 0. All seven default-off Wasm outputs are byte-identical again. Zoo changes on this final head:

| Zoo | Instruction change |
|---|---:|
| raytrace | -0.27% |
| richards | +4.41% |
| navier-stokes | +0.04% |
| deltablue | +2.26% |
| splay | +1.08% |
| crypto | +0.03% |

Post-merge combined phases, **G instructions / seconds** (same cold/warm protocol, three repeats):

| Phase | Full | Quick |
|---|---|---|
| total | 6.529 / 1.681 | 6.568 / 1.728 |
| frontend | 6.140 / 1.661 | 6.142 / 1.614 |
| native | 0.087 / 0.022 | 0.067 / 0.018 |
| execute | 0.238 / 0.051 | 0.296 / 0.052 |
| parse syntax | 2.271 / 0.482 | 2.271 / 0.484 |
| parse scopes | 0.396 / 0.098 | 0.396 / 0.099 |
| tier0 whole-script parse/scopes/emission | 1.027 / 0.275 | 1.027 / 0.275 |
| lower | 0.530 / 0.175 | 0.529 / 0.168 |
| passes | 0.815 / 0.303 | 0.815 / 0.292 |
| tier0 early setup | 0.230 / 0.056 | 0.230 / 0.061 |
| tier0 shared creators | 0.002 / 0.001 | 0.002 / 0.001 |

Post-merge independent totals, **M instructions / milliseconds**, alongside newly repeated QuickJS. Per-file frontend/native/link windows, individual repeats and unchanged-source reference pairs are in `final_integrated.independent` in the receipt.

| Script | QuickJS | Full | Quick |
|---|---|---|---|
| base.js | 1587.88 / 184.37 | 7133.16 / 2090.47 | 7111.53 / 1936.06 |
| dom-shim.js | 2.46 / 0.42 | 89.00 / 17.82 | 87.71 / 19.40 |
| inline0.js | 137.04 / 7.17 | 174.55 / 24.87 | 173.29 / 33.29 |
| inline1.js | 36.89 / 3.17 | 78.10 / 17.33 | 75.81 / 17.23 |
| inline2.js | 4.82 / 0.55 | 65.64 / 16.93 | 64.43 / 16.15 |
| intersection-observer.min.js | 3.17 / 0.38 | 74.10 / 16.60 | 72.91 / 17.44 |
| network.js | 9.08 / 1.31 | 97.82 / 18.84 | 96.63 / 19.12 |
| scheduler.js | 5.14 / 0.79 | 81.56 / 20.05 | 80.30 / 18.52 |
| spf.js | 25.45 / 3.46 | 170.72 / 27.72 | 169.54 / 34.40 |
| web-animations-next-lite.min.js | 35.32 / 4.37 | 188.17 / 44.54 | 186.96 / 38.60 |
| webcomponents-sd.js | 45.75 / 6.14 | 247.19 / 39.59 | 245.89 / 49.45 |

The final initial-unit census is 12 functions, 13,402 Full / 16,286 Quick native body bytes, 3,158 Wasm code-body bytes and 24,576 native text bytes in either configuration. The final actual release CLI cross-check is 6.561 G instructions / 1.613 s, with expected stdout in every sample.

The final measurements retain the same remaining native helper groups and unfinished loader/lowering work listed above. Default-off identity still permits skipping the release perf gate; the explicit tiered Zoo gate passes. `scripts/agents.py check --path .` and `git diff --check` pass at handoff. No push is performed.

## Third session: guarded islands and script-record loader (working notes)

Start: fast-forward `99fd2619` to integration `2e676e61`. The current lazy-parse
branch was inspected through `f42d6be6`/`b89642c4`: it owns interned selection
plans, canonical symbols, simple parameters/declarations, free-reference
summaries and stable child identities. Native fragments still use AST selection,
with the oxc Body as the sole owner of interpreter Scope layouts. This lane
reuses those facts and must not create another scope/source catalog. Its setup
IR still needs native-island capture edges until that plan covers the fragments;
removing binding analysis ahead of that proof would change native promotion.

The in-progress encoder adds guarded JSArgs array creation/stores, signed i31
extraction, slice intrinsic calls and tagged-template setup. Template i64 source
identities are transported as two exact i32 words, with a distinct namespace
relocation kind. Both stateful and independent linking bind the namespace before
execution. Runtime helpers reconstruct the original 64-bit identity. Evaluated
sites share the existing template registry across later native promotion.

The script-record path requires a recognized recipe-only root and no remaining
source native function, code-table entry or unit initializer. Unknown shapes and
direct eval roots retain their general native entry. The common runtime entry
owns completion in the recipe register window, including recursive execution;
it preserves the existing strictness and JS-exception boundary. A tiny portable
entry imports only the root record and policy plus fixed runtime helpers. Their
values live in a custom link section, separate from its code prefix. Existing
link metadata transports data/names/creator fixups, descriptors, source pins and
namespace placement; cached unit data stays immutable.

`units::script_module(engine, wasm, full)` shares the immutable entry Module;
`quick_module` and the default embedding Host use it automatically. A process
LRU holds at most eight exact Engine/code/mode entries, with no source or Store
roots. The private disk key starts `runtime-tier0-entry` and binds compiler build,
code, engine compatibility and full/quick mode. `prepare_tier0_entry` optionally
prepares that fixed code alongside the shared runtime/engines, without parsing
source or creating/prewarming a compiler worker. The preparation probe uses
this bootstrap and leaves the source worker cold in both measurements.

Scratch and frozen baseline binaries are in `target/no-native3/`. Measurements,
conformance, the WAT/binary equality corpus, and allocation/retention review are
pending; none of these working notes is a gate receipt or a parity claim.

The common template is also cached once in the compiler Runtime view; source
units copy only its small immutable code prefix before appending their link
record. Eligible units skip constructing the old native link/run carriers that
would be discarded. The unchanged general fallback remains the capture-analysis
boundary. Tests explicitly require distinct sources to reuse the same native
image, repeated execution to return a completion and restore strictness, and
repeated throws to release every register window and preserve the JS exception.

Fresh-thread diagnostic, test262-profile Rust compiler build, three acknowledged
counter windows on CPU 10: baseline reconstruction **45.039M / 9.099 ms →
34.145M / 6.218 ms**; installation **16.497M / 2.226 ms → 5.696M / 0.803 ms**.
The 11.24M-instruction generated signature/interface stage is unchanged.
`ecmascript::raw` now honors the existing body filter during baseline installation;
the recipe dispatcher skips its discarded handlers, and the main dispatcher
skips its nested dispatch-string construction while retaining the complete
helper interface and order. The full-vs-filtered baseline proof passes Script
shipping/unoptimized and Test262; Browser was added to the final proof. These
are compiler reconstruction costs, not native runtime or resident-memory wins.

The link audit removes a redundant namespace pass for independent units: their
existing address/code relocation walk already binds namespace operands. Stateful
linking still binds them once. This changes no emitted Wasm or data; it removes
one additional full relocation scan on the Bowser API path. Stateful namespace
binding still scans its relocation records; a separate compact namespace list
would be a measured wire-format follow-up, not a claimed saving here.

Fixed entry images use the existing private runtime-cache policy (48 files,
oldest removed after writes, with old executable builds retired), alongside the
eight-entry process cache. The audit also removes a duplicate record-section
parse on quick native fallback; an unsupported unit now takes one eligibility
scan before ordinary native compilation. Neither audit changes guest bytes.

Eligibility also checks any regenerated runtime helper against the manifest's
existing definition hash, just as ordinary unit emission does. A familiar name
alone is not evidence that a remaining body can be replaced by an import.

### Remaining direct-data compiler boundary

Coordination was refreshed against lazy-parse `257ce814`. Its current interned
plan covers complete reconstructed ordinary creation trees; native fragments
and unsupported headers still use AST selection. Its new escape witnesses
across native boundaries must survive any earlier setup emission. This lane
introduces no parallel source/scope catalog. oxc Body layouts and stable child/
island identities remain authoritative; private/class/constructor context still
comes from the existing context bridge and native fallback.

Moving setup before native lowering and binding analysis is **not completed by
this checkpoint**. The combined baseline still spends 0.452G instructions in
lowering and 0.837G in passes, besides 1.010G in Boa syntax/scopes and 1.218G
in oxc/facts/bytecode. Removing source native bodies and sharing entry code do
not erase those earlier representations. The next checkpoint should consume
the catalog's selected creation/context/capture plan directly into guarded
recipe records, preserve its native-boundary escape witnesses and promotion
layouts, and materialize native AST/IR only for unsupported sites. Extend the
existing plan with the lazy-parse lane; do not infer captures from erased helper
bodies or invent another Scope layout. The manifest-only data path can later
avoid the remaining 34M-instruction compiler-thread view entirely; the measured
11.24M signature-generation stage and baseline hashing/name reconstruction
remain fixed costs on small cold scripts.

### Required integration refresh

Before the final checkpoint, integration advanced to `222b563b` (eval roots,
constructor roots, release/ownership fixes and whole-module fixture guards).
Merge `80c167f9` preserves both loader paths. Eval roots keep their runtime root
entry; classic data-only script records keep the cached immutable Module.
Recipe slots 22–24 remain eval global-store/regexp/string operations; the new
JSArgs creation/store and signed-i31 operations use 25–27. Both compiler and
runtime use this combined vocabulary, and positive-tier cache identity is v47.
The eval-root encoder uses the same immutable call-index map and rejects any
unbound template namespace operand. No second source/scope plan is introduced.

The frozen performance receipt measures `cf770712` before this integration
refresh; its binaries are retained under `target/no-native3/frozen-after/`.
Fresh merged-head correctness, default identity, Zoo and load results follow.
The initial merge compile was rejected for a missing Program initializer;
the corrected merge passes the 38 focused recipe/eval/constructor cases,
12 embedding tests and all four runtime-baseline proofs before broad gates.

### Third checkpoint measurement tables (2026-11-05)

Production source `cf770712`; baseline `2e676e61`. CPU 10, one compiler/Rayon thread, three serial repeats. Instructions are primary; shared-host seconds are indicative. Each phase is a separate window and medians are not additive.

Combined load, **G instructions / seconds**, before → after.

| Phase | Full | Quick |
|---|---|---|
| total | 4.985 / 0.833 → 4.877 / 1.237 | 5.022 / 0.806 → 4.935 / 1.164 |
| frontend | 4.597 / 0.954 → 4.580 / 1.085 | 4.597 / 0.727 → 4.581 / 1.119 |
| native | 0.089 / 0.015 → 0.012 / 0.012 | 0.067 / 0.013 → 0.011 / 0.011 |
| execute | 0.238 / 0.033 → 0.229 / 0.046 | 0.296 / 0.034 → 0.286 / 0.036 |
| parse syntax | 0.728 / 0.118 → 0.726 / 0.153 | 0.728 / 0.111 → 0.726 / 0.154 |
| parse scopes | 0.282 / 0.037 → 0.282 / 0.061 | 0.282 / 0.036 → 0.282 / 0.050 |
| tier0 whole-script parse/scopes/emission | 1.218 / 0.213 → 1.218 / 0.294 | 1.218 / 0.213 → 1.218 / 0.317 |
| passes | 0.837 / 0.153 → 0.832 / 0.277 | 0.836 / 0.155 → 0.830 / 0.217 |
| lower | 0.452 / 0.081 → 0.453 / 0.118 | 0.452 / 0.087 → 0.452 / 0.134 |
| tier0 early setup | 0.230 / 0.031 → 0.225 / 0.054 | 0.230 / 0.037 → 0.225 / 0.040 |

QuickJS-NG combined compile-only: **1.563 / 0.135 G instructions / seconds**. Context creation, source I/O, disposal and execution are excluded.


Full independent units, **M instructions / milliseconds**. Ferroscript cells show before → after; QuickJS is compile-only.

| Script | QuickJS | Frontend | Native | Link | Total |
|---|---|---|---|---|---|
| base.js | 1587.877 / 202.947 | 5466.719 / 1363.768 → 5415.871 / 1506.756 | 89.246 / 14.392 → 0.007 / 0.004 | 101.815 / 18.805 → 102.686 / 27.648 | 5657.646 / 1346.953 → 5518.198 / 1364.610 |
| dom-shim.js | 2.461 / 0.289 | 81.782 / 11.463 → 69.040 / 10.288 | 7.131 / 1.357 → 0.007 / 0.002 | 0.545 / 0.127 → 0.532 / 0.125 | 89.526 / 13.329 → 69.551 / 11.143 |
| inline0.js | 137.039 / 10.838 | 167.817 / 18.756 → 155.615 / 17.791 | 7.119 / 1.710 → 0.007 / 0.002 | 2.598 / 0.490 → 2.576 / 0.423 | 177.604 / 23.309 → 158.218 / 18.065 |
| inline1.js | 36.895 / 1.768 | 68.416 / 14.032 → 59.987 / 11.564 | 9.912 / 1.514 → 9.919 / 1.557 | 0.226 / 0.153 → 0.232 / 0.156 | 78.563 / 11.648 → 70.154 / 11.397 |
| inline2.js | 4.822 / 0.293 | 58.060 / 9.805 → 45.773 / 9.796 | 7.117 / 1.310 → 0.007 / 0.002 | 0.579 / 0.161 → 0.580 / 0.163 | 65.765 / 10.375 → 46.335 / 7.717 |
| intersection-observer.min.js | 3.165 / 0.362 | 65.073 / 10.145 → 52.672 / 8.682 | 7.128 / 1.280 → 0.007 / 0.001 | 0.288 / 0.089 → 0.278 / 0.091 | 72.473 / 14.651 → 52.988 / 8.461 |
| network.js | 9.077 / 0.910 | 85.451 / 11.930 → 73.054 / 10.798 | 7.139 / 1.309 → 0.007 / 0.002 | 0.601 / 0.145 → 0.591 / 0.136 | 93.161 / 14.583 → 73.653 / 11.264 |
| scheduler.js | 5.139 / 0.549 | 71.897 / 10.893 → 59.518 / 9.624 | 7.136 / 1.358 → 0.007 / 0.001 | 0.400 / 0.104 → 0.389 / 0.108 | 79.418 / 12.022 → 59.926 / 9.447 |
| spf.js | 25.448 / 2.365 | 149.392 / 18.737 → 136.809 / 17.734 | 7.133 / 1.412 → 0.007 / 0.002 | 1.683 / 0.255 → 1.680 / 0.274 | 158.235 / 20.755 → 138.539 / 17.439 |
| web-animations-next-lite.min.js | 35.321 / 3.077 | 154.791 / 19.087 → 142.059 / 18.020 | 7.120 / 1.293 → 0.007 / 0.001 | 1.569 / 0.262 → 1.569 / 0.270 | 163.472 / 20.736 → 143.620 / 18.811 |
| webcomponents-sd.js | 45.754 / 4.087 | 214.401 / 25.846 → 201.594 / 24.481 | 7.130 / 1.313 → 0.007 / 0.002 | 2.632 / 0.363 → 2.645 / 0.386 | 224.196 / 29.036 → 204.161 / 26.140 |

Quick independent units, **M instructions / milliseconds**. Ferroscript cells show before → after; QuickJS is compile-only.

| Script | QuickJS | Frontend | Native | Link | Total |
|---|---|---|---|---|---|
| base.js | 1587.877 / 202.947 | 5466.269 / 1439.762 → 5417.407 / 1358.665 | 67.966 / 6.927 → 0.007 / 0.003 | 101.823 / 17.005 → 102.690 / 16.758 | 5635.872 / 1494.147 → 5518.863 / 1526.546 |
| dom-shim.js | 2.461 / 0.289 | 81.851 / 11.848 → 69.024 / 10.495 | 5.923 / 1.108 → 0.007 / 0.002 | 0.550 / 0.150 → 0.534 / 0.131 | 88.278 / 12.668 → 69.573 / 11.268 |
| inline0.js | 137.039 / 10.838 | 167.902 / 18.585 → 155.647 / 17.164 | 5.923 / 1.094 → 0.007 / 0.002 | 2.599 / 0.481 → 2.578 / 0.434 | 176.436 / 19.717 → 158.246 / 17.821 |
| inline1.js | 36.895 / 1.768 | 68.406 / 10.396 → 59.992 / 9.478 | 7.695 / 1.297 → 7.692 / 1.271 | 0.227 / 0.191 → 0.231 / 0.170 | 76.309 / 11.229 → 67.933 / 10.748 |
| inline2.js | 4.822 / 0.293 | 58.051 / 9.515 → 45.770 / 7.656 | 5.907 / 1.099 → 0.007 / 0.002 | 0.579 / 0.163 → 0.579 / 0.159 | 64.558 / 10.034 → 46.367 / 8.376 |
| intersection-observer.min.js | 3.165 / 0.362 | 65.046 / 9.722 → 52.686 / 8.429 | 5.921 / 1.076 → 0.007 / 0.002 | 0.293 / 0.092 → 0.278 / 0.090 | 71.277 / 11.466 → 52.950 / 8.701 |
| network.js | 9.077 / 0.910 | 85.472 / 11.940 → 73.062 / 10.479 | 5.916 / 1.082 → 0.007 / 0.002 | 0.603 / 0.130 → 0.590 / 0.143 | 92.014 / 13.395 → 73.647 / 10.772 |
| scheduler.js | 5.139 / 0.549 | 71.853 / 10.639 → 59.506 / 9.146 | 5.922 / 1.033 → 0.007 / 0.001 | 0.404 / 0.098 → 0.390 / 0.099 | 78.152 / 11.576 → 59.908 / 9.332 |
| spf.js | 25.448 / 2.365 | 149.379 / 19.269 → 136.915 / 16.937 | 5.930 / 1.053 → 0.007 / 0.001 | 1.686 / 0.244 → 1.682 / 0.243 | 157.041 / 20.274 → 138.586 / 18.804 |
| web-animations-next-lite.min.js | 35.321 / 3.077 | 154.848 / 18.897 → 142.092 / 18.413 | 5.927 / 1.040 → 0.007 / 0.002 | 1.572 / 0.261 → 1.567 / 0.272 | 162.276 / 20.913 → 143.695 / 18.400 |
| webcomponents-sd.js | 45.754 / 4.087 | 214.384 / 39.301 → 201.576 / 25.150 | 5.932 / 1.087 → 0.007 / 0.002 | 2.637 / 0.371 → 2.645 / 0.393 | 222.913 / 27.225 → 204.186 / 26.382 |

Fresh paired totals, repeated after all builds/tests, confirm **4.985G / 0.734 s
→ 4.873G / 0.699 s Full** and **5.024G / 0.732 s → 4.930G / 0.732 s quick**.
The earlier disjoint phase seconds above came from a more loaded batch. These
are preparation/load probes with inert DOM shim, not browser-navigation timing.
Actual Full release CLI control is **5.018G → 4.914G**, with the expected load
marker in all samples. QuickJS compiles the combined source in **1.563G /
0.135 s**; it does not execute it. Preparation parity is not achieved.

All eleven independent scripts reduce instruction counts in both native
configurations. Ten use the common Module; inline1 retains its guarded native
fallback. Base improves **5.658G → 5.518G Full**, but remains well above QuickJS's
**1.588G**. DOM shim improves **89.526M → 69.551M**, versus **2.461M**. Shared
native entry reuse measures roughly **7,000 instructions**, including record
recognition/cache lookup; instantiation and data/name placement remain in link.
Small-script seconds improve in the paired samples; base seconds vary and do
not establish a latency improvement despite lower instructions.

**Code and concrete memory accounting, frozen source.** Initial combined native
bodies fall **12 → 2 functions**, **13,402 → 1,348 bytes Full** and **16,286 →
1,713 quick**. Only init and the CLI run carrier remain. Wasm code falls
3,158 → 289 bytes; native text 24,576 → 4,096 in both configurations. The
independent common entry has 4-KiB native text shared across eligible units.
The fixed runtime grows 4,008 → 4,011 functions, **1,495,622 → 1,496,473 Wasm
bytes**, code 888,583 → 889,204. Fixed native text grows one 4-KiB page in either
configuration; native bodies grow 3,396 / 3,603 bytes Full / quick. Serialized
images and portable/guest data overlap conceptually and are not additive RSS.

Measured host layouts: Runtime **3,272 bytes**, script Record **16**, existing
link Data **24**, LazyScriptUnit **256**, DynamicState **720** (test build),
embedding State **160**, and a native-cache entry **48** before its buffers/code.
The compiler Runtime's new OnceCell<Vec<u8>> occupies **24 bytes** and holds one
small fixed entry prefix per configuration; its bytes are copied into each
owned unit's Wasm before source-specific link sections are appended. The global
cache retains at most eight Engine/Module/code entries (384 bytes of entry
storage before code/engine allocations). Its retention ends on eviction/process
exit; source and Store roots are not cached there. Function/Scope/frame layouts
are unchanged. Store data, sources, site cells, literal roots and capacities
retain their existing lifetime, including after promotion.

Source-cold whole-process peak RSS ranges, MiB: Full **295.9–302.4 →
301.6–304.2**, quick **293.4–298.0 → 297.7–301.3**. The mixed compiler/load
measurement does **not** establish lower resident memory. The lower discarded
body allocation traffic and smaller native image must not be presented as an
RSS saving. Existing Source/Program binding copies, per-unit data allocation
and Store-lifetime retention remain measured or explicit costs.

**Frozen checkpoint gates.** Linked initial corpus: 714/714 at infinity and 2,
including both compiler configurations; entries 4,809,837 / 7,470 and compilations
0 / 3,406. The full infinity encode check passes all 714 with identical bytes.
The independent corpus runs all 714 at both thresholds with zero regressions;
four `with` cases still reproduce their exact tiering-off failures. Embedding
passes 12 tests (two explicit ignored), background passes three, and both
ordinary fixture variants pass. Same-instance reentry returns outer completion
0 and inner completion 1; repeated execution, repeated throws and strictness
restoration pass. Both shared-entry tests also pass CHECK_ENCODE independently.

Shipping Test262 off/2 each pass **23,366/23,394** variants, with identical
passing-set hash `5fad0fd04349ef1bdbf60adb53e572ed535fa14b504e23dc31a6d22b53db79d7`,
zero losses/gains and identical 24 runtime failures/four unsupported variants.
The seven default-off whole Wasm outputs are byte-identical; the ordinary
release perf gate is waived under the user's rule. Warmed Zoo instructions
change raytrace −0.241%, Richards **+4.409%**, Navier–Stokes +0.037%, DeltaBlue
+2.373%, Splay +1.087%, Crypto +0.033%; every timed window has zero interpreted
entries and zero compilations. All satisfy the 5% gate. Results are separately
frozen before the required integration refresh described above.

The [machine-readable receipt](benchmarks/tier0-no-native3-2026-11-05.json) holds
all counter/time repeats, per-source hashes, native census, RSS, layouts,
identity and steady results. Raw work, frozen binaries and rejected development
attempts stay under `target/no-native3/`. Shipping conformance records were
created with `scripts/test262-progress.py record`; no aggregate ledger, runner,
adapter, gate or agent script was edited. Nothing is pushed or changed outside
this worktree. Final merged-head evidence follows below.


### Final integration receipt

Final production `9978ede3` contains integration `222b563b`. Cache identity v47 prevents mixing recipe vocabularies. The full merged corpus passes 726/726 at infinity and 2, both compiler configurations, including the full infinity WAT/binary check.

Combined merged-head **G instructions / seconds** (three fresh processes per phase; medians are not additive):

| Phase | Full | Quick |
|---|---|---|
| total | 4.902 / 0.712 | 4.955 / 0.728 |
| frontend | 4.600 / 0.674 | 4.600 / 0.655 |
| native | 0.019 / 0.008 | 0.015 / 0.007 |
| execute | 0.229 / 0.029 | 0.286 / 0.030 |
| parse syntax | 0.721 / 0.091 | 0.721 / 0.094 |
| parse scopes | 0.282 / 0.029 | 0.282 / 0.034 |
| tier0 whole-script parse/scopes/emission | 1.255 / 0.219 | 1.255 / 0.227 |
| passes | 0.805 / 0.134 | 0.808 / 0.362 |
| lower | 0.452 / 0.077 | 0.452 / 0.141 |
| tier0 early setup | 0.223 / 0.025 | 0.223 / 0.027 |

Full independent units, **M instructions / milliseconds**. Before is frozen `cf770712`; after includes eval integration. QuickJS is newly repeated compile-only.

| Script | QuickJS | Frontend | Native | Link | Total |
|---|---|---|---|---|---|
| base.js | 1587.888 / 134.402 | 5415.700 / 1016.891 → 5427.682 / 979.655 | 0.007 / 0.003 → 0.006 / 0.003 | 102.689 / 16.519 → 102.773 / 17.547 | 5518.564 / 1038.093 → 5530.865 / 1083.326 |
| dom-shim.js | 2.461 / 0.240 | 69.053 / 9.123 → 68.879 / 9.031 | 0.007 / 0.001 → 0.006 / 0.001 | 0.532 / 0.092 → 0.533 / 0.089 | 69.552 / 10.110 → 69.390 / 9.441 |
| inline0.js | 137.039 / 6.458 | 155.634 / 16.041 → 155.736 / 16.059 | 0.007 / 0.001 → 0.006 / 0.002 | 2.581 / 0.399 → 2.574 / 0.392 | 158.221 / 16.398 → 158.341 / 16.270 |
| inline1.js | 36.895 / 1.699 | 59.985 / 8.745 → 60.145 / 8.118 | 9.920 / 1.362 → 9.933 / 1.352 | 0.231 / 0.140 → 0.230 / 0.143 | 70.155 / 9.983 → 70.288 / 9.778 |
| inline2.js | 4.822 / 0.284 | 45.761 / 7.111 → 45.931 / 7.083 | 0.007 / 0.001 → 0.006 / 0.001 | 0.580 / 0.141 → 0.578 / 0.144 | 46.349 / 7.260 → 46.512 / 7.072 |
| intersection-observer.min.js | 3.165 / 0.332 | 52.657 / 7.613 → 52.729 / 7.946 | 0.007 / 0.001 → 0.006 / 0.001 | 0.278 / 0.062 → 0.275 / 0.069 | 52.974 / 8.252 → 53.032 / 8.710 |
| network.js | 9.077 / 0.866 | 73.010 / 9.548 → 73.095 / 9.602 | 0.007 / 0.001 → 0.006 / 0.001 | 0.590 / 0.107 → 0.586 / 0.101 | 73.631 / 9.443 → 73.713 / 9.633 |
| scheduler.js | 5.139 / 0.517 | 59.530 / 8.587 → 59.738 / 8.587 | 0.007 / 0.001 → 0.006 / 0.001 | 0.387 / 0.080 → 0.386 / 0.079 | 59.911 / 8.394 → 60.124 / 8.470 |
| spf.js | 25.448 / 2.288 | 136.949 / 16.526 → 136.957 / 16.923 | 0.007 / 0.001 → 0.006 / 0.001 | 1.682 / 0.243 → 1.682 / 0.247 | 138.596 / 16.785 → 138.716 / 17.704 |
| web-animations-next-lite.min.js | 35.321 / 3.066 | 142.062 / 17.610 → 142.251 / 17.648 | 0.007 / 0.001 → 0.006 / 0.002 | 1.566 / 0.241 → 1.557 / 0.240 | 143.634 / 18.340 → 143.848 / 18.394 |
| webcomponents-sd.js | 45.754 / 4.022 | 201.562 / 23.755 → 201.469 / 23.745 | 0.007 / 0.001 → 0.006 / 0.002 | 2.645 / 0.348 → 2.634 / 0.351 | 204.256 / 24.019 → 204.138 / 24.122 |

Quick independent units, **M instructions / milliseconds**. Before is frozen `cf770712`; after includes eval integration. QuickJS is newly repeated compile-only.

| Script | QuickJS | Frontend | Native | Link | Total |
|---|---|---|---|---|---|
| base.js | 1587.888 / 134.402 | 5416.219 / 2017.531 → 5426.238 / 1986.075 | 0.007 / 0.003 → 0.006 / 0.003 | 102.685 / 15.964 → 102.770 / 15.940 | 5519.085 / 945.830 → 5529.393 / 939.893 |
| dom-shim.js | 2.461 / 0.240 | 69.002 / 9.124 → 68.874 / 9.245 | 0.007 / 0.001 → 0.006 / 0.001 | 0.532 / 0.098 → 0.530 / 0.096 | 69.583 / 9.441 → 69.358 / 9.344 |
| inline0.js | 137.039 / 6.458 | 155.632 / 16.120 → 155.703 / 16.129 | 0.007 / 0.001 → 0.006 / 0.001 | 2.581 / 0.408 → 2.576 / 0.399 | 158.236 / 16.755 → 158.361 / 16.433 |
| inline1.js | 36.895 / 1.699 | 59.997 / 8.326 → 60.124 / 8.146 | 7.684 / 1.003 → 7.692 / 1.009 | 0.231 / 0.135 → 0.231 / 0.150 | 67.902 / 9.573 → 68.058 / 9.319 |
| inline2.js | 4.822 / 0.284 | 45.771 / 7.379 → 45.942 / 7.019 | 0.007 / 0.001 → 0.006 / 0.001 | 0.580 / 0.145 → 0.578 / 0.148 | 46.344 / 7.307 → 46.528 / 7.686 |
| intersection-observer.min.js | 3.165 / 0.332 | 52.653 / 7.769 → 52.752 / 7.856 | 0.007 / 0.001 → 0.006 / 0.001 | 0.282 / 0.071 → 0.276 / 0.066 | 52.979 / 7.779 → 53.003 / 7.822 |
| network.js | 9.077 / 0.866 | 73.043 / 9.649 → 73.092 / 9.580 | 0.007 / 0.001 → 0.006 / 0.001 | 0.590 / 0.106 → 0.586 / 0.105 | 73.639 / 9.749 → 73.669 / 9.862 |
| scheduler.js | 5.139 / 0.517 | 59.521 / 9.555 → 59.713 / 9.002 | 0.007 / 0.001 → 0.006 / 0.001 | 0.386 / 0.079 → 0.388 / 0.079 | 59.941 / 9.118 → 60.146 / 9.160 |
| spf.js | 25.448 / 2.288 | 136.848 / 17.402 → 137.022 / 16.443 | 0.007 / 0.002 → 0.006 / 0.002 | 1.680 / 0.245 → 1.685 / 0.234 | 138.585 / 17.364 → 138.746 / 17.392 |
| web-animations-next-lite.min.js | 35.321 / 3.066 | 142.124 / 19.047 → 142.296 / 18.452 | 0.007 / 0.001 → 0.006 / 0.001 | 1.568 / 0.255 → 1.557 / 0.254 | 143.695 / 18.742 → 143.820 / 18.180 |
| webcomponents-sd.js | 45.754 / 4.022 | 201.573 / 23.669 → 201.476 / 23.794 | 0.007 / 0.001 → 0.006 / 0.002 | 2.647 / 0.350 → 2.631 / 0.349 | 204.168 / 23.895 → 204.097 / 24.100 |

The direct checkpoint comparison below uses the original combined-head baseline
`2e676e61` and final merged source `9978ede3`; **M instructions / milliseconds**.
It separates the integration refresh from the paired frozen-lane comparison above.
All eleven scripts improve instructions against the starting head in both modes;
wall-time differences on the shared host do not prove every small-script latency
improves. Context creation, I/O and execution are excluded from these API windows.

| Script | QuickJS compile-only | Full before → final | Quick before → final |
|---|---|---|---|
| base.js | 1587.888 / 134.402 | 5657.646 / 1346.953 → 5530.865 / 1083.326 | 5635.872 / 1494.147 → 5529.393 / 939.893 |
| dom-shim.js | 2.461 / 0.240 | 89.526 / 13.329 → 69.390 / 9.441 | 88.278 / 12.668 → 69.358 / 9.344 |
| inline0.js | 137.039 / 6.458 | 177.604 / 23.309 → 158.341 / 16.270 | 176.436 / 19.717 → 158.361 / 16.433 |
| inline1.js | 36.895 / 1.699 | 78.563 / 11.648 → 70.288 / 9.778 | 76.309 / 11.229 → 68.058 / 9.319 |
| inline2.js | 4.822 / 0.284 | 65.765 / 10.375 → 46.512 / 7.072 | 64.558 / 10.034 → 46.528 / 7.686 |
| intersection-observer.min.js | 3.165 / 0.332 | 72.473 / 14.651 → 53.032 / 8.710 | 71.277 / 11.466 → 53.003 / 7.822 |
| network.js | 9.077 / 0.866 | 93.161 / 14.583 → 73.713 / 9.633 | 92.014 / 13.395 → 73.669 / 9.862 |
| scheduler.js | 5.139 / 0.517 | 79.418 / 12.022 → 60.124 / 8.470 | 78.152 / 11.576 → 60.146 / 9.160 |
| spf.js | 25.448 / 2.288 | 158.235 / 20.755 → 138.716 / 17.704 | 157.041 / 20.274 → 138.746 / 17.392 |
| web-animations-next-lite.min.js | 35.321 / 3.066 | 163.472 / 20.736 → 143.848 / 18.394 | 162.276 / 20.913 → 143.820 / 18.180 |
| webcomponents-sd.js | 45.754 / 4.022 | 224.196 / 29.036 → 204.138 / 24.122 | 222.913 / 27.225 → 204.097 / 24.100 |

Final combined load is **4.902G / 0.712 s Full** and **4.955G / 0.728 s quick**,
against the starting paired **4.985G / 0.734 s** and **5.024G / 0.732 s**.
QuickJS's combined compile-only control is **1.563G / 0.135 s**. These differ in
execution semantics: Ferroscript's combined load includes the marker execution,
which costs 0.229G / 0.286G Full / quick; QuickJS's window only compiles. Neither
measurement establishes browser navigation-to-first-script latency.

The merged initial native census remains **two carriers / 1,348 Full and 1,713
quick native-body bytes / 289 Wasm code bytes**. Native text is now **8,192 bytes**
in each configuration, versus 4,096 at frozen `cf770712`; this includes the
integration refresh, so the frozen page saving is not the final merged layout.
Serialized initial images are 10,894,072 / 10,894,136 bytes Full / quick.
Ten of eleven independent sources still use the source-independent Module;
inline1 retains its guarded fallback. Shared-entry recognition plus lookup costs
roughly 6,400 instructions. Final test-build DynamicState is **728 bytes**;
the other reported layouts are unchanged. The RSS samples above measure the
frozen lane only; no merged RSS improvement is claimed.

**Final merged checkpoint gates.** Corpus infinity/2 passes **726/726**, including
both compiler configurations: 4,810,602 / 7,699 interpreter entries, zero / 3,523
compilations. The separate infinity CHECK_ENCODE corpus also passes 726/726 with
identical WAT/binary bytes. The focused independent-unit selection passes 90
cases with no failures/regressions. Embedding passes 12 (two ignored), background
passes three, dynamic compilation passes 35, and all four runtime-baseline
configuration proofs pass. The linked-units regression is included in the corpus.
The final release rebuild and shipping targeted Test262 selection use optimization
passes; shipping off/2 each pass **24,275/24,307** variants, with identical 28
runtime failures/four unsupported cases and no lost/gained passing variants.
Passing-set SHA-256 is
`35f21b349473638af40baedce8dad1c3b5b2cec3f3a2aca36876e76ed32e1bae`.
The selection includes the original constructs plus eval and Function after the
required integration merge. All seven default-off whole Wasm outputs remain
byte-identical. The ordinary release perf gate is skipped under the user's rule.

Final warmed Zoo instruction changes are raytrace −0.241%, Richards **+4.409%**,
Navier–Stokes +0.037%, DeltaBlue +2.373%, Splay +1.087%, Crypto +0.024%; all timed
windows have zero interpreter entries/compilations. The 5% instruction gate passes.
The final receipt's `merged` member records source, integration, repeats, hashes,
identity, layouts and census separately from the frozen measurements. The merged
passing pairs are saved in
[tier0-no-native3-merged-2026-11-05-passing.json.gz](benchmarks/tier0-no-native3-merged-2026-11-05-passing.json.gz).

**Next session.** The production data-only link/entry and baseline reconstruction
work are implemented. The remaining class/object/template categories in the
measured initial unit are guarded data; unsupported cases retain native fallback.
However, setup generation still follows native lowering and binding analysis.
Moving it before those phases is unfinished and must consume lazy-parse's direct
oxc catalog/binding plan, preserving native-fragment capture edges. Do not build
a second source/scope plan. The remaining frontend is about **4.600G** combined,
including about **1.003G Boa syntax/scopes**, **1.255G oxc/emission**, **0.805G
passes**, **0.452G lowering** and **0.223G setup** (independent phase windows).
This checkpoint does not meet the requested oxc-only or QuickJS preparation goal.
It stops here under the checkpoint rule with integration `222b563b` merged.
