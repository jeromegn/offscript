# Calls between promoted units

## Late call rebinding and arrow targets (default on)

A promoted unit calls a function in another unit of the same module through a
private mutable `i32` cell (`$fs_external_code_<id>`, initialized to `-1`).
When a caller promotes before its callee, the cell starts unbound and calls fall
back to `fs_call_scalarN`. By default (`OFFSCRIPT_LATE_CALLS=1`, opt out with
`OFFSCRIPT_LATE_CALLS=0`), each module request also includes observed targets
that are still interpreted — including arrow functions, whose direct sites pass
the closure's lexical receiver (`Function.$this`) after the code guard.

When a later installation publishes a waited-on function, the Store re-runs the
caller's `offscript.dynamic.link` export, which refreshes only cells still `< 0`
without recompiling or holding any GC references.

## Portable cross-module direct JS calls

Calls across linked ES module namespaces (for example `nitro` -> `h3` ->
`radix3` -> `@vue/server-renderer` or `next-server` -> `app-render` ->
`react-dom-server`) resolve targets across the Store's loaded namespaces in
`call_feedback::snapshot_with_namespaces`. Each distinct cross-module target
(up to 128 per unit, supporting monomorphic sites, bimorphic local/cross-module
pairs, arrows, and constructors) is represented by a portable descriptor:
`(script_identity, local_id, expected_arguments, arrow, construct)` — with no
Store-local namespace base or GC root.

Units with cross-module targets emit `$fs_external_code_xm_<slot>` cells
(initialized to `-1`) and a self-describing link table:

- `offscript.xm.count() -> i32`: number of cross-module slots in this unit.
- `offscript.xm.meta(slot) -> (i64, i32, i32)`: 96-bit `script_identity` plus
  `local_id | (construct << 30)`.
- `offscript.xm.bind(slot, global_id) -> i32`: monotonically fills an unbound
  (`-1`) slot via `$fs_lazy_scalar_code` (or `$fs_lazy_construct_scalar_code`
  when `construct` is set).

Because the link table is embedded in the Wasm module itself, `.tier` native
images loaded cold from disk cache bind cleanly to the new Store's live module
bases without recompiling. Targets already promoted bind immediately at unit
installation; targets still in Tier 0 register in `late::Callers` under the
target namespace and bind automatically via `offscript.xm.bind` when that module
promotes. Retiring either the caller or target namespace releases its waiter
entries.

## Adaptive large-module batching and Tier-2 super-unit consolidation (default on)

Large bundled CJS/ESM modules (such as Next.js `app-page.runtime.prod.js` or
Nuxt `nitro.mjs`) previously hit the fixed `32` function / `32 KiB` batch cap
and shattered into dozens of tiny `.tier` units.

- **Adaptive batch capacity (`Window` in `src/dynamic/background.rs`):** When no
  explicit `OFFSCRIPT_TIER_BATCH_FUNCTIONS` or `OFFSCRIPT_TIER_BATCH_BYTES`
  override is set, modules with `>= 64` functions scale up to `96` functions /
  `128 KiB` source bytes per batch, and modules with `>= 256` functions scale up
  to `160` functions / `192 KiB`.
- **Post-warmup feedback-preserving consolidation (`OFFSCRIPT_TIER_CONSOLIDATE=0`
  to disable):** When a tiered namespace still splits into `>= 2` installed
  units during warmup and then goes quiet (`>= 6` idle Node turns or `>= 32`
  turns in Node demand mode; `>= 512` crossings in non-Node managed mode), a
  low-priority background consolidation request merges the namespace's promoted
  batches into balanced super-units (up to `192` functions / `256 KiB` source
  each).
  - Consolidation re-snapshots live Tier-0 call feedback across all namespaces
    (`call_feedback::snapshot_with_namespaces`) and merges preserved per-function
    call, parameter, and property-read feedback so formerly cross-unit calls
    become local intra-unit direct Wasm `call` targets eligible for
    `spec_inline`, `numeric_arguments`, and `numeric_returns`.
  - On installation, `$fs_lazy_bodies` is overwritten atomically, live
    `$Function` closures in the GC heap are remapped to the super-unit's code
    indices and marks, matching `CODE_TABLES` slots are updated, `late::Callers`
    waiters rebind, and superseded fragmented instances retire cleanly between
    turns once no live closure or continuation references them
    ([installing consolidated units](warmup-serving.md#installing-consolidated-units)).
  - `OFFSCRIPT_TIER_STATS=1` logs `offscript-tier-consolidate` per consolidated
    super-unit.
  - Every worker plans the same chunks from the same batches. Chunks do not
    depend on a worker's own call counts, because workers share `.tier` files by
    their contents: with different chunks each worker compiles its own. Workers
    whose batches differ a little take the chunks of the first one
    ([the same functions in large units](promoted-code.md#the-same-functions-in-large-units)).
  - A second consolidation only merges the units installed since the first.
- **Namespaces with one unit** are recompiled the same way with the property
  shapes their sites have seen, after 16 Node turns and 6 idle ones. Only units
  with enough warm sites qualify (3 for at least 10 functions, 6 for 3 to 9, never
  fewer functions), at most 4 per Store, warmest first.
  `OFFSCRIPT_SINGLE_UNIT_TIER2=0` turns this off; `=1` recompiles up to 32 units
  with any warm site.
- **Property sites with a recorded shape** become constant shape tests in these
  units: up to 40 per function and 8 per function on average over a unit (96 to
  640 in all), functions with most recorded sites first. Sites without a record
  keep the smaller limits of ordinary units.

## Cross-unit clone inlining and native built-in direct calls (default on)

- **Cross-unit clone inlining (`src/spec_inline/chain.rs`):** Enabled by default
  for full-tier promoted units whenever late calls are enabled
  (`OFFSCRIPT_CHAIN_OPT=0` disables it). Small (`<= 480 B`, up to `32` clones /
  `6 KiB` per unit) cross-batch callees are privately cloned behind the live
  `$fs_external_code_<id>` guard so `spec_inline` collapses call chains across
  remaining unit boundaries.
- **Native built-in & method direct calls (`src/call_feedback.rs`,
  `src/call_protocol.rs`):** Enabled by default when `adaptive-codegen` is
  built (`OFFSCRIPT_NATIVE_FEEDBACK=0` disables it). Both strictness-agnostic
  (`AGNOSTIC`) and sloppy-caller `PLAIN` runtime built-ins specialize directly
  to their scalar bodies. Method calls whose callee was just read from the same
  receiver via `$fs_read_method_at` / `$fs_local_string_method_at` /
  `$fs_unit_method_at` skip the redundant `null` receiver check, and loop sites
  use a single-branch inlined guard (`inline_target`).

## Optional experiments

Two independent experiments target residual calls left after specialization.
Both default to off. Each combination has its own compiled cache entries.

### Join a method read and a call

With `OFFSCRIPT_METHOD_PAIR=1`, promoted code can use one helper for
`object.method(args)`. Sites of the same arity in a unit share the helper.
It checks the live property cache, including the shape, prototype holder
and mutation epoch, then reads the current slot. On a miss it performs
the ordinary read once. Both paths call the value they just read with the
original receiver.

This works for up to four arguments whose evaluation can safely move before
the read. A getter must still run before any observable argument effect.
The compiler also rules out local writes that an exception handler or later
code might see. Loop sites that already use a local method reader keep it.

### Enter a closure across a unit boundary

With `OFFSCRIPT_CROSS_CALL=1`, the caller can check the live closure and
call through its code table directly. This saves a trip through the shared
`fs_call_scalarN` or `fs_call_wide8` entry. The closure supplies its code
index, scope and lexical receiver. The caller retains no target. A different
realm, incompatible strictness, an unmarked function or a non-callable
value takes the original path with the same operands.

The compiler first uses call feedback for targets in other units. It can
then expand up to 12 remaining sites per function and 96 per promoted unit,
with loops first. When both experiments are active, shared method helpers
take priority over this expansion. Constructors, tail calls, special numeric
returns and Map and Set intrinsics keep their existing paths.

## Check coverage

`OFFSCRIPT_TIER_STATS=1` reports compiled sites in `offscript-method-pairs`,
`offscript-direct-calls` (the `cross_unit` field), `offscript-cross-calls`,
`offscript-xm-calls` (immediate and deferred cross-module bindings), and
`offscript-late-calls` (same-module and cross-module late rebindings).
A compiled site might never run. Add `OFFSCRIPT_GUARD_STATS=1` to count
executions during adaptive training. `offscript-guard-counts` reports method
calls by arity, own and inherited slot hits, general call fallbacks, and
hits and misses for observed and residual calls. Only units reaching code
replacement report counters. Disable counters when timing requests.
