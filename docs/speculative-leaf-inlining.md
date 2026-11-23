# Leaf Call-Budget Elision and Guarded Small-Leaf Inlining

Two local call-site / call-protocol changes on top of guarded direct calls
(`docs/call-protocol.md`, `docs/direct-calls-round2.md`, `docs/stack-overflow.md`):

1. **Leaf call-budget elision (`FERROSCRIPT_LEAF_BUDGET=0` disables).** Plain
   JavaScript functions whose executed body contains no Wasm `loop`, no `try`,
   no JS call / tail call / indirect call / non-exempt `call_ref`, and no direct
   call to another JS entry in the module, and that cannot throw or reach
   script through a runtime helper, omit `fs_call_enter` and `fs_call_leave`.
2. **Guarded small-leaf inlining (`FERROSCRIPT_SPEC_INLINE=0` disables).** At
   guarded direct call sites targeting a same-module, plain leaf scalar body,
   `src/spec_inline.rs` inlines a pure, stack-invisible fast path inside
   `inline_target` under the existing code-identity / realm / strictness guard,
   with the original call as the `$fs_other_target` fallback.

Both switches are included in the native-unit and tier-up cache digests
(`src/units/lazy_native_cache.rs`, `src/units/tier_up_cache.rs`). Both changes
run inside `call_protocol::mark_with_feedback` and `direct_calls`, so they reach
all four compile paths: whole modules (`--link whole`), linked script units /
whole-script precompile (`--link runtime`), ES modules (`--module`), and tier-up
batches (`--tiered`, with dynamic call feedback).

## 1. Leaf call-budget elision

`Graph::is_leaf` (`src/call_protocol.rs`) classifies a `PLAIN` body as a leaf
when it has no loops, no `try`, no JS calls, and no direct calls to other JS
entries in the module. Creation sites pass `LEAF = 512` (bit 9) in the
strictness constant; `fs_function_with_strict`, `fs_function_with_site`
(`vendor/jawsm/src/wasm.rs`), `fs_new_function_at` (`src/late_cleanup.rs`), and
`fs_lazy_enter` (`src/lazy.rs`) store it in `Function.builtin` bit 28
(`LEAF_BUILTIN = 1 << 28`) while masking `Function.strict` with `255` so realm
tags (bits 8..31) and existing strictness flags (including bit 7 receiver
deferral) are unchanged. Packed arity in `Function.builtin` shrinks from 23 bits
to 22 bits (maximum 4,194,303).

### Call-depth `RangeError` soundness

`fs_call_budget` is used only for the catchable call-depth `RangeError`
(`docs/stack-overflow.md`), not for interruption. A leaf makes no JS calls and
has no loops, so it cannot recurse through plain JS-to-JS calls
(`fs_call_scalar`, direct calls, `fs_call_scalar_flip`, `fs_call_wide`). It can
still recurse indirectly by re-entering JS through runtime helpers (getters,
setters, `valueOf`, `toString`, Proxy traps). Every runtime-to-JS invocation
enters through `call_function` or `fs_call_explicit` (and `construct_protocol`),
which check `(function.builtin & (1 << 28)) != 0` and decrement/restore
`fs_call_budget` on leaf callees. Enclosing landing pads restore `fs_call_budget`
on unwind.

### Only leaves that cannot throw (second review)

A body without the budget is small enough for Cranelift to inline into its
callers. An inlined Wasm function has no frame of its own, so a leaf that threw
lost its `Error.stack` frame and its caller's position in linked units and
modules (`tests/js/revinline2-leaf-stack-frame-dropped.js`). `Graph::can_throw`
therefore keeps the budget on every leaf whose body has a `throw`, an integer
division, a `call_ref`/`call_indirect`, or a call to anything outside
`is_non_throwing_helper` (boxing, strict equality, `typeof`, logical not, the
empty marker functions). Stack output of the four stack tests is byte-identical
to the engine before this feature in `--link whole`, `--link runtime`,
`--module` and `--lazy`.

Tried and rejected: keeping the budget off and calling throwing leaves through
`call_ref` on an immutable funcref global, which Cranelift does not inline. On
the kernels below, elision alone then cost +5.4% (`callDirectLeaf`), +8.2%
(`callPropLeaf`) and +11.1% (`callClampLeaf`) against the budgeted call.

The price: `a + b`, `o.x` and `x < lo` can all throw, so elision alone no
longer moves the kernels below (within 0.5%); it still applies to constant and
identity-comparison leaves. Guarded inlining (section 2) does not depend on the
mark and keeps its gain: `callDirectLeaf` -53.2%, `callMethodLeaf` -48.8%,
`callPropLeaf` -8.2%, `callClampLeaf` -0.3%, `callCostBetween` -0.1%,
`findOptimalSeg` +0.2% with both switches on against both off. The "Step 2
only" column of the table in section 3 predates this change. Getting the
budget-free gain back for throwing leaves needs inlined frames to stay visible
in Wasmtime backtraces, which would also restore the frames `--link whole` and
`--module` already drop for some small functions.

## 2. Guarded small-leaf inlining

`src/spec_inline.rs` runs from `call_protocol::direct_calls` for same-module
plain leaf (`Graph::is_leaf`, whether or not the body kept its budget)
non-constructor direct sites when `in_loop || caller_insns <= 160`.

### Caller-size gate (Wasmtime 2,000-value budget)

Wasmtime (`Inlining::Yes`) inlines small unit-local helpers (such as
`fs_unit_read_at`, `fs_local_direct_target`, `fs_local_strict_equal`) while
`caller_clif_values + callee_clif_values <= 2000`. Inlining a leaf into an
already large caller can push it over 2,000 CLIF values and disable helper
inlining on hot loops. `spec_inline` therefore enforces:

- `MAX_CALLEE_INSNS = 64` Wasm AST instructions in the callee scalar body after
  stripping the sloppy-receiver and `new.target` prologues (and lowered output
  capped at `MAX_CALLEE_INSNS + 24`).
- `MAX_CALLER_INSNS = 450` Wasm AST instructions in the caller, updated
  incrementally (`caller_insns += added_insns + FALLBACK_INSNS`, where
  `FALLBACK_INSNS = 12` accounts for the cold direct fallback call) after every
  inlined site. This stays well below `global_records::INLINE_CALLER_SIZE` (700)
  so callers retain headroom for Wasmtime's own helper inlining.

### Evaluator soundness invariant and `Error.stack`

`src/spec_inline.rs` symbolically evaluates the callee body with a deferred
stack (`SVal`), enforcing five soundness rules across every arm:

1. **No deferred state is ever dropped:** every popped `SVal` carrying deferred
   `ops` (which may hold bail-out branches, type checks, or property IC checks)
   emits `ops` in exact source order. Type-test folding (`W::RefTest` on
   `SVal::Num`/`SVal::Bool`) emits `[ops..., Drop, I32Const(0|1)]` rather than
   discarding `ops`; property-read calls require the property name operand to be
   a pure `SVal::SiteOp`.
2. **No reordering across deferred operands:** every arm that writes directly to
   `out` (`W::LocalSet`, `W::Drop` of non-pure values, `W::Return`, `W::If`,
   `W::Block`, `W::Br`, `W::BrIf`) requires `stack.is_empty()` after popping its
   own operands.
3. **No aliasing to mutable storage:** single-write top-level aliasing in
   `W::LocalSet` is limited to immutable caller locals (`is_immutable_caller_local`),
   immutable constant globals, `F64Const`, `RefNull(Anyref)`, and caller
   `$fs_pair_local_box` pairs. Reads of callee scratch slots (`$fs_inl_*`) or
   any guarded/computed value materialize into a fresh scratch slot immediately.
4. **Portable parity and strict typing:** `data_identity()` (`I32Const` and
   portable `GlobalGet("$fs_unit_data_*" | "$fs_unit_source_*")`) matches before
   `W::GlobalGet` so fixed-address and position-independent portable builds
   inline identically. `W::I31GetU`/`I31GetS` accept only `SVal::I31`/`SVal::Bool`
   (never `SVal::Any`), `W::Br`/`BrIf` target only active enclosing `W::Block`
   labels, and any unrecognised instruction or call rejects inlining (`None`).
5. **Exact `Error.stack` and caller line:column:** body bail-outs branch to
   `$fs_inl_bail` inside `inline_target` (after the target guard already proved
   `DIRECT_CALLEE` is `$scalar`) and call `$scalar` directly rather than
   `$fs_call_scalar`. Only guard misses branch to `$fs_other_target`
   (`$fs_call_scalar`). Calling `$scalar` directly skips dynamic dispatch on
   bail-out and preserves a direct `call $scalar` before the call-site marker so
   `Error.stack` retains the caller's exact `line:column` even under `--link whole`.

### Fast path and unboxed numbers

- **Unboxed numeric operands and results:** Caller operands of the form
  `[LocalGet, Call($fs_box_number|$new_number)]`, `[LocalGet, StructNew($Number)]`,
  pooled finite `$fs_constant_number_*` globals, and `$fs_pair_local_box` stay
  unboxed (`f64`) across `+`, `-`, `*`, `/`, unary `-`, `<`, `<=`, `>`, `>=`,
  `===`, `!==`, `==`, `!=`, and `$fs_pair_*` helpers. At split numeric call
  sites (`$fs_call_scalar_split`), unboxed `f64` results write directly to
  `$fs_direct_number` with `ref.null any` in `$fs_direct_result`, avoiding both
  boxing and `$fs_local_call_result_split`.
- **Compact own-data property reads and closures:** `$fs_read_named_property_at`
  and `$fs_property_split_at` inline the compact own-data IC hit path (shape
  check + `$PropertyValuesArray` load on the callee's own site cell) and branch
  to `$fs_inl_bail` on any miss. Captured bindings read `$fs_direct_callee.$scope`,
  so distinct closures sharing one code index read their own scopes.

## 3. Engine measurements

`target/test262/ferroscript`, `--link runtime`, `perf stat -e instructions:u`,
setup-subtracted (`FERROSCRIPT_LEAF_BUDGET=0 FERROSCRIPT_SPEC_INLINE=0` vs Step
2 alone vs Step 2+3):

| Kernel | Base (M insns) | Step 2 only | Step 2+3 | Total delta |
|---|---:|---:|---:|---:|
| `callDirectLeaf` (5M `leafAdd(i, 1)`) | 883.5 | 811.0 (-8.2%) | 411.2 | -53.5% |
| `callMethodLeaf` (5M `methObj.add(i, 1)`) | 1,627.1 | 1,540.1 (-5.3%) | 828.8 | -49.1% |
| `callPropLeaf` (5M `getX(objs[i & 63])`) | 932.1 | 889.8 (-4.5%) | 858.5 | -7.9% |
| `callClampLeaf` (5M `clamp(i & 31, 5, 25)`) | 1,042.1 | 981.6 (-5.8%) | 975.6 | -6.4% |
| `callCostBetween` (2M `costHolder.costBetween`) | 1,537.6 | 1,521.2 (-1.1%) | 1,519.8 | -1.2% |
| `findOptimalSeg` (500 runs) | 1,938.3 | 1,928.3 (-0.5%) | 1,923.4 | -0.8% |

Zoo performance gate (`scripts/perf-gate.py`, post-fix Step 2+3 vs both switches
off; all checks `ok`):

| Benchmark | Instructions | Score | Compile insns | Wasm bytes |
|---|---:|---:|---:|---:|
| `deltablue` | -1.9% | +0.6% | -0.3% | -0.1% |
| `richards` | -0.8% | +0.9% | -0.3% | -0.1% |
| `raytrace` | -0.5% | +4.5% | -0.3% | -0.1% |
| `splay` | -0.4% | -1.5% | -0.3% | +0.0% |
| `navier-stokes` | -0.0% | +1.5% | -0.3% | -0.1% |
| `crypto` | +0.0% | -0.7% | -0.3% | -0.1% |
| `minimal` | — | — | -0.3% | -0.1% |
| `string-append.scaling` | 3.99 (linear) | — | — | — |

## 4. Speedometer 3.1 in Bowser

Measured in release Bowser (`bowser-eng-specinline` vs unmodified baseline
`bowser-eng-smoke` at `35d349da`), 32 suites, 5 iterations, steady-state
instructions (mean of iterations 4–5 via `instr45`):

- **Step 2 alone (`FERROSCRIPT_SPEC_INLINE=0`, vs `par-merge-eng-base`):**
  32-suite total instructions **-0.18%** (`57,375.6M` → `57,270.9M`,
  `-104.7M`/iter), 32-suite geomean **-0.05%** (`-0.0%`), 6 script-heavy suites
  total **-0.35%**.
- **Step 2 + Step 3 (post-fix `2df143ff`, vs `par-merge-eng-base2`):**
  32-suite total instructions **-0.12%** (`57,364.9M` → `57,297.7M`,
  `-67.2M`/iter), 6 script-heavy suites total **-0.29%** (`11,584.5M` →
  `11,550.9M`), 32-suite geomean **+0.06%** (`+0.1%`, within single-run
  GC/precompile variance), peak RSS `1,339.8 MiB` vs `1,358.7 MiB` baseline
  (`-18.9 MiB`).

Selected script-heavy suites (mean of iterations 4–5, millions of instructions;
post-fix `2df143ff` vs `par-merge-eng-base2`):

| Suite | Base (`base2`) | Step 2+3 (`2df143ff`) | Delta |
|---|---:|---:|---:|
| `TodoMVC-jQuery` | 7,182.7 | 7,110.6 | -1.0% |
| `TodoMVC-Angular` | 1,237.6 | 1,226.0 | -0.9% |
| `TodoMVC-Angular-Complex-DOM` | 1,298.5 | 1,289.4 | -0.7% |
| `TodoMVC-WebComponents` | 694.0 | 689.0 | -0.7% |
| `React-Stockcharts-SVG` | 2,791.7 | 2,779.1 | -0.5% |
| `TodoMVC-React-Complex-DOM` | 1,522.8 | 1,515.0 | -0.5% |
| `Perf-Dashboard` | 3,820.3 | 3,805.5 | -0.4% |
| `TodoMVC-React` | 1,467.2 | 1,464.6 | -0.2% |
| `Charts-observable-plot` | 2,025.7 | 2,026.4 | +0.0% |
| `TodoMVC-Preact` | 242.1 | 249.3 | +3.0% |

### Why Speedometer 3.1 moves less than micro-kernels

The pre-implementation census predicted a 32-suite Speedometer 3.1 ceiling
under 1% geomean, and the measurements match that ceiling:

1. **Wasmtime `Inlining::Yes`** already inlines small same-unit direct callees
   (≤250 CLIF values) at the Wasm/CLIF layer; removing `fs_call_enter`/`leave`
   (Step 2) captures most of the frame-overhead win on both standalone and
   Wasmtime-inlined leaves.
2. **Steady-state compile paths have no dynamic call feedback:** in iterations
   4–5, classic scripts run from Bowser's background whole-script precompile
   (`DynamicKind::Script`, `feedback=None`) and ES modules run from
   `DynamicKind::Module` (`feedback=None`), so only statically known same-unit
   direct calls are visible to `direct_calls`. (In a 2-iteration
   `FERROSCRIPT_TIER_STATS=1` Browser run, `spec_inline` fired on both ES
   modules — 14 sites in `TodoMVC-Angular/main.*.js`, 5 sites in
   `Charts-observable-plot/plot-*.js` — and tier-up batches with feedback —
   1 site in a `React-Stockcharts-SVG` batch.)
3. **Remaining `Call_dispatch` is mostly higher-order / polymorphic:** e.g.
   `d3.max` calling a callback parameter `t(e[a], a, e)` and `.call()`, not
   monomorphic direct leaf calls.
4. **Caller-size gate held:** `Perf-Dashboard`'s `findOptimalSegmentationInternal`
   (`costBetween`) stayed under Wasmtime's 2,000-value budget and improved
   (`-0.4%`, `-1.9%` on the standalone `callCostBetween` kernel) instead of
   triggering the `+8.3%` over-budget regression.

## 5. What was tried and rejected

- Storing the leaf flag in `Function.strict` bit 7 (`128`) collided with
  `fs_should_defer_receiver_allocation` (`strict & 130`). Moving storage to
  `Function.builtin` bit 28 (`LEAF_BUILTIN = 1 << 28`) via creation bit 9
  (`512`) and masking `Function.strict & 255` in all factory/install paths
  (`fs_function_with_strict`, `fs_function_with_site`, `fs_new_function_at`,
  `fs_lazy_enter`) kept strictness flags and realm bits untouched.
- Storing `$Scope`/`$EntriesArray` intermediate reads into `anyref` scratch
  locals failed Wasm GC validation in closure-capturing leaves; tracking typed
  ref locals (`Var::LocalRef` + `RefCast` on reload) fixed this cleanly.
- Aggressive multi-call / larger-caller inlining was deliberately not built
  because the Speedometer 3.1 census showed a sub-1% geomean ceiling and
  inlining into large callers risks exceeding Wasmtime's 2,000-value helper
  inlining budget.
- Folding `W::RefTest` directly to a constant without emitting the operand's
  deferred `ops`, aliasing single-write locals to mutable `$fs_inl_*` slots,
  shadowing `data_identity()` in `W::GlobalGet`, bailing out through
  `$fs_call_scalar` instead of a direct `call $scalar`, and emitting `W::Drop`
  on a non-empty deferred stack were caught by independent review and eliminated
  by enforcing the five-part evaluator soundness invariant above.

## 6. Tests

- `tests/js/leaf-call-budget.js` (`.stdout`)
- `tests/js/spec-inline-leaf.js` (`.stdout`)
- `tests/js/spec-inline-differential.js` (`.stdout`) — 8,178-case differential
  matrix across 50 leaf bodies × 18 operand kinds, verified against a
  non-inlined `try/finally` oracle and `FERROSCRIPT_SPEC_INLINE=0` across
  `--link whole`, `--link runtime`, `--module`, `--tiered`, and
  `page_host_js_corpus`
- `tests/js/revinline-reftest-drops-bailout.js` (`.stdout`)
- `tests/js/revinline-local-alias-mutation.js` (`.stdout`)
- `tests/js/revinline-portable-prop-leaf.js` (`.stdout`)
- `tests/js/revinline-stack-bailout-line.js` (`.stdout`)
- `call_protocol::tests::leaf_functions_omit_call_budget_while_loops_calls_and_try_keep_it`
- `spec_inline::tests::small_numeric_and_branching_leaves_inline_unboxed`
- `spec_inline::tests::large_caller_respects_wasmtime_inlining_budget_gate`
- `host::call_depth_tests::recursion_through_the_runtime_throws_on_a_minimum_size_thread`
- `realms::tests` (98/98 passed; no new GC roots added)
- `page_host_js_corpus` at `FERROSCRIPT_TIER_THRESHOLD=2`: `scripts=940 skipped=4 failures=0`,
  `portable check: batches=11103 function bodies=387202 unexplained differences=0`,
  `observed=0 inventoried=0 new=0 resolved=0`
- Full merge gate: `FERROSCRIPT_JS_VARIANTS=default,unoptimized scripts/agent-cargo.sh test --test js_regressions` (**1888 passed; 0 failed**), all touched `--lib` test suites passing, `scripts/perf-gate.py` all `ok`, `scripts/agents.py check --path .` exit 0.
