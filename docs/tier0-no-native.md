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

## Validation and measurements

Final gate and phase receipts will be filled from the frozen source before this
checkpoint is handed back. Development probes have successfully executed the
YouTube load marker and the new exact-output class fixture. Their intermediate
census is 390 initial native functions / 267,720 native body bytes, compared with
the earlier 2,234 functions / 1,285,653 bytes. These intermediate figures are not
a substitute for the final release, independent-unit and steady-state results.

Scratch, raw outputs, frozen baseline binaries and build logs are under
`target/no-native/`. Release builds use `scripts/agent-cargo.sh rustc --release`
under the same host-wide build-slot lock and memory/CPU constraints as the build
wrapper, with no target-directory or rustc-wrapper environment override. The
QuickJS-NG compile-only probe uses the existing rquickjs dependency, with
`CFLAGS=-O3`; its acknowledged window surrounds `JS_Eval` with
`JS_EVAL_FLAG_COMPILE_ONLY`, excluding context creation, source I/O and execution.
