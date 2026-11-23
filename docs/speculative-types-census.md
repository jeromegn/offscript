# Speculative numeric-type census and implementation — 2026-11-22

**Summary.** The Step-1 Speedometer 3.1 census on the seven script-heavy suites gave a modelled Stage 3 ceiling of **−1.79%** geometric mean (**−0.31%** math, **−1.47%** loop array-element unboxing; **−10.03%** on `Perf-Dashboard`, under 1.1% on every other classic suite, and 0% on ES-module suites which do not enter tier 0 today). Following the census, Steps 2–4 were implemented on `agent/spectypes` under a revised goal: **code that really is numeric gets fast, and everything else pays nothing**, using a general parameter-kind feedback record and transport so later non-numeric consumers (object/null, strings, single-shape objects) need no format, history, or cache-key changes.

Measured headline results (detailed in [Implementation and measurements](#implementation-and-measurements-steps-24) below):
- **Numeric targets (`--tiered`, cached, `PF=0 → PF=1`):** `sumLoop(20M)` **−50.91%**, `spectral-norm` (stripped JS) **−33.67%**, `zoo-crypto` **−26.19%**, `nbody` (stripped JS) **−22.30%** (matching explicit TS `--mode js` hints), `zoo-navier-stokes` **−12.12%**, `findOptimalSegmentation` **−8.71%**.
- **Bowser Speedometer 3.1 (32 suites, `i45` vs `par-merge-eng-base2`):** `Perf-Dashboard` **−7.6%** (`SelectingPoints` **−10.49%**), `TodoMVC-Preact` **−2.3%**, `TodoMVC-Preact-Complex-DOM` **−2.2%**, `TodoMVC-Lit-Complex-DOM` **−0.8%**, `React-Stockcharts-SVG` **−0.7%**, 32-suite geometric mean **−0.4%** (`i1` **−0.72%**), total saved cache **−0.0003%** (`129.35 → 129.35 MB`, `−441 B`), peak RSS **−1.83%** (`1,358.7 → 1,333.8 MiB`).
- **Zero-cost elsewhere & hard growth bound:** non-numeric tier-0 window overhead **+0.44%** (`revtypes-nonnum-window-overhead`, 290 calls at `threshold=300`) / **+0.16%** (990 calls at `threshold=1000`); both `revtypes-loop-spec-code-bloat` and `revtypes2-elem-bonus-bloat` **1.00×** (`+0 B`); 32-case generated-function worst-case encoded Wasm growth **4.55×** per function / **2.15×** per unit (capped at `4×` estimated Wasm bytes); explicit TypeScript `--mode js` **+0 B**; non-numeric Zoo `--tiered` (`richards`, `deltablue`, `raytrace`, `splay`) within **−0.23% to +0.09%**; unhinted neighbor functions compile byte-for-byte identically.

## Step 1: Speedometer 3.1 census — method and evidence

Base commit `35d349da` on branch `agent/spectypes`, built into Bowser (`bowser-eng-spectypes`) with the updated [diagnostic.patch](speculative-types-census/diagnostic.patch) applied temporarily for measurement and reverted before this commit; runtime and compiler sources are unchanged.

Compared with the 2026-11-12 [speculative-tier-probe/diagnostic.patch](speculative-tier-probe/diagnostic.patch), the updated patch makes three adjustments required by `35d349da` and the parameter census:
1. Immediate small integers (`fs_is_small_integer`) are tested before `ref.test (ref $Number)` in `probe_type`, `probe_index`, and `probe_result` so immediate integers are not misclassified as `other`.
2. Opcode IDs are normalized across primary and secondary dispatch tables, adding `IncrementLocal`, `DecrementLocal`, `IncrementFrame`, `DecrementFrame`, `EmptyStringAdd`, `GetRegisterKey`, `LoadForLess`, and `LoadForGetKey`, while disabling fusion/shortcuts under the probe so operations are counted once.
3. A per-function entry table (`probe_entry`) records parameter kinds (`small_int`, `number`, `string`, `boolean`, `null`, `undefined`, `array`, `typed_array`, `function`, `object` with 1-shape vs multi-shape tracking, and `mixed`) for up to 16 parameters per function. Store dumps are hooked in both `src/host.rs` and `src/dynamic.rs` (`release_unused_script_units`).

Each of the seven Speedometer 3.1 suites ran individually in Bowser under headless sway for 1 iteration with `BOWSER_FERRO_TIER_THRESHOLD=inf BOWSER_FERRO_PROMOTION=0 FERROSCRIPT_SPEC_PROBE_DIR=...` so every classic script ran entirely in tier 0. Baseline denominators are the steady-state instruction counts (mean of iterations 4 and 5, `i45`) from an unmodified Bowser + Ferroscript `35d349da` 32-suite run (`par-merge-eng-base`). Because Speedometer's harness runs as ES modules (compiled eagerly without tier 0), 100% of dumped tier-0 bytecodes belong to suite classic scripts and `new Function` bodies.

## Operators

`SI` is a finite integral Number in signed 30-bit range `[−2²⁹, 2²⁹−1]` (`-536870912..536870911`), excluding `−0`; `number` means number-only sites that saw at least one non-SI Number; `mixed` includes strings, booleans, objects, null/undefined, etc. Counts are executed operations across one Speedometer iteration.

| suite | path | tier-0 BC M | ops M (arith / cmp) | all ops SI / num / mix % | arith SI / num / mix % | cmp SI / num / mix % | ov31 / ov32 |
| --- | --- | ---: | ---: | --- | --- | --- | ---: |
| TodoMVC-React | classic | 36.73 | 3.00 (0.43 / 2.58) | 51.1 / 0.5 / 48.4 | 91.5 / 2.1 / 6.4 | 44.4 / 0.3 / 55.4 | 4 / 1 |
| TodoMVC-Preact | classic | 1.59 | 0.10 (0.03 / 0.08) | 28.7 / 4.1 / 67.2 | 71.5 / 16.6 / 11.9 | 14.5 / 0.0 / 85.4 | 0 / 0 |
| React-Stockcharts-SVG | classic | 63.96 | 5.74 (2.21 / 3.53) | 58.2 / 12.4 / 29.5 | 69.2 / 23.3 / 7.5 | 51.3 / 5.5 / 43.2 | 3,276 / 3,276 |
| Perf-Dashboard | classic | 104.91 | 16.88 (10.28 / 6.60) | 70.9 / 21.4 / 7.7 | 77.3 / 22.2 / 0.5 | 60.9 / 20.1 / 19.0 | 16,645 / 13,703 |
| TodoMVC-Angular | ES module | 0.00 | 0.00 | — | — | — | 0 / 0 |
| Charts-observable-plot | ES module* | 0.64 | 0.00 | — | — | — | 0 / 0 |
| Charts-chartjs | ES module* | 0.32 | 0.00 | — | — | — | 0 / 0 |

\* `Charts-observable-plot` and `Charts-chartjs` load their main bundles as ES modules (`compile_dynamic_unit(..., lazy: None)` in `src/units.rs:4147`); their only tier-0 execution is two `d3-dsv` `new Function("d", ...)` row-builder functions (plus a 297 B `setTimeout` wrapper in Chart.js) with zero arithmetic/comparison operators.

Key difference from the CLI Zoo/app workloads in [speculative-tier-probe.md](speculative-tier-probe.md):
- On the React/Preact/Stockcharts suites, **comparisons dominate arithmetic** (61–86% of operator executions), and 43–85% of comparisons are mixed-type (strict equality against `null`/`undefined`/objects/strings, `typeof` checks, fiber tag/props checks). Pure-arithmetic sites are 69–92% SI, but total arithmetic volume is small relative to baseline `i45` instructions (0.03M–2.21M ops against 242M–2,792M steady-state instructions).
- `Perf-Dashboard` is the sole numeric-heavy classic suite: 16.88M operators (92.3% numeric-only), plus 6.31M uint-indexed Array reads and 3.62M uint-indexed TypedArray reads.

## Parameter kinds on hot functions

Each cell below is call-weighted across parameter positions of functions called at least 100 times (`calls >= 100`). A position is classified by the union of all values ever passed to it during the iteration (`obj_1shape` = every call passed an ordinary object with the same compact shape; `obj_multi` = objects with >1 shape or dictionary; `mixed` = more than one JS value kind).

| suite | hot fns | param-calls M | `small_int` % | `number` % | `string` % | `obj_1shape` % | `obj_multi` % | `undefined` % | `array` % | `fn`/`bool`/`null` % | `mixed` % |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| TodoMVC-React | 222 | 1.621 | 18.2 | 0.1 | 4.5 | **38.3** | 10.2 | 0.7 | 1.1 | 3.1 | 23.8 |
| TodoMVC-Preact | 55 | 0.096 | 2.1 | 0.0 | 1.5 | **34.0** | 18.8 | 0.2 | 7.7 | 11.9 | 23.7 |
| React-Stockcharts-SVG | 348 | 2.864 | 12.2 | 12.0 | 6.5 | **22.5** | 15.2 | 1.3 | 2.1 | 4.6 | 23.5 |
| Perf-Dashboard | 99 | 3.091 | **82.8** | 8.1 | 1.7 | 1.5 | 3.5 | 0.0 | 0.1 | 0.0 | 2.2 |
| Charts-observable-plot | 2 | 0.017 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 100.0 | 0.0 | 0.0 |
| Charts-chartjs | 2 | 0.009 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 100.0 | 0.0 | 0.0 |

On the three framework/UI classic suites, **single-shape object parameters (`obj_1shape`, 22.5–38.3%) outnumber monomorphic numeric parameters (`small_int` + `number`, 2.1–24.2%)**. Even where numeric parameters appear in React (`TodoMVC-React` 36.8% of executed bytecodes in functions with ≥1 monomorphic numeric parameter; `React-Stockcharts-SVG` 28.3%), the dominant ones are React fiber `lanes` / `expirationTime` bitmasks (e.g. `function(e,t,n)` where `e` is mixed fiber/null, `t` is `obj_1shape` fiber, and `n` is a `small_int` bitmask used in one bitwise check). In `Perf-Dashboard`, 87.4% of bytecodes run inside functions with ≥1 monomorphic numeric parameter, dominated by two functions: `findOptimalSegmentationInternal(cost, previousNode, values, costMatrix, segmentCount)` (58.3% of bytecodes, 40 calls, `['array','array','array','obj_1shape','small_int']`, 1.214M inner backedges) and `costBetween(from, to)` (24.3% of bytecodes, 1.214M calls, `['small_int','small_int']`).

## Loop concentration

| suite | top 1 / 5 / 20 / 100 fns % BC | top-20 loops | top-20 backedges | top-20 loop BC % | BC in mono-num-param fns % |
| --- | --- | ---: | ---: | ---: | ---: |
| TodoMVC-React | 11.8 / 45.9 / 80.2 / 97.7 | 20 | 369,627 | 37.7 | 36.8 |
| TodoMVC-Preact | 19.4 / 55.7 / 93.3 / 100.0 | 13 | 14,541 | 36.6 | 2.5 |
| React-Stockcharts-SVG | 8.8 / 33.9 / 60.7 / 93.4 | 20 | 771,379 | 36.6 | 28.3 |
| Perf-Dashboard | 58.3 / 91.4 / 96.7 / 99.7 | 20 | 1,469,141 | 67.0 | 87.4 |
| Charts-observable-plot | 56.6 / 100.0 / 100.0 / 100.0 | 0 | 0 | 0.0 | 0.0 |
| Charts-chartjs | 56.6 / 100.0 / 100.0 / 100.0 | 0 | 0 | 0.0 | 0.0 |

Hot loops are highly concentrated in `Perf-Dashboard` (67.0% of bytecodes in top-20 loops, 58.3% in a single function) and moderately concentrated in React/Preact/Stockcharts (36.6–37.7% in top-20 loops, mostly `for..in` prop copies, fiber tree walks, and child reconciliation).

## Stage 3 model and sensitivity

Applying the Stage 3 formula from [speculative-tier-probe.md](speculative-tier-probe.md) (`dM = 5.0` instructions/SI op, `dF = 7.6667` instructions/non-SI numeric op, `dE = 74.0` instructions/uint-indexed array read × loop numeric ratio `q`, against steady-state `i45` instructions):

| suite | baseline `i45` M | loop SI / num ops | loop array uint reads | `q` | Stage 3 math % | Stage 3 elem % | **Stage 3 total %** | all-ops math % | 25 insn/op UB (mono-num fns) % |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| TodoMVC-React | 1,465.7 | 622,684 / 6,735 | 212,606 | 0.558 | 0.22 | 0.60 | **0.82** | 0.53 | 1.58 |
| TodoMVC-Preact | 242.3 | 22,098 / 4,200 | 6,875 | 0.537 | 0.06 | 0.11 | **0.17** | 0.07 | 0.02 |
| React-Stockcharts-SVG | 2,791.5 | 1,995,104 / 188,300 | 307,504 | 0.832 | 0.41 | 0.68 | **1.09** | 0.79 | 1.31 |
| Perf-Dashboard | 3,819.2 | 6,697,240 / 2,973,720 | 4,981,856 | 0.886 | 1.47 | 8.55 | **10.03** | 2.29 | 9.34 |
| TodoMVC-Angular | 1,238.4 | 0 / 0 | 0 | 0.000 | 0.00 | 0.00 | **0.00** | 0.00 | 0.00 |
| Charts-observable-plot | 2,025.9 | 0 / 0 | 0 | 0.000 | 0.00 | 0.00 | **0.00** | 0.00 | 0.00 |
| Charts-chartjs | 4,187.7 | 0 / 0 | 0 | 0.000 | 0.00 | 0.00 | **0.00** | 0.00 | 0.00 |
| **7-suite geomean** | — | — | — | — | **−0.31** | **−1.47** | **−1.79** | **−0.53** | **−1.80** |
| **4-classic geomean** | — | — | — | — | **−0.54** | **−2.55** | **−3.11** | **−0.93** | **−3.13** |

Sensitivity and 32-suite extrapolation:
- **Math-only upper bound (`25 insn/op UB`):** Even crediting every numeric-only arithmetic or comparison op inside any function with ≥1 monomorphic numeric parameter with 25 saved instructions (matching the `i < n` / `a + b` micro-kernel gap on untyped parameters, ignoring that many ops inside those functions are already unboxed locals or bitwise checks), the 7-suite geomean is still only **−1.80%** (and **−0.39% to −0.40%** on 32 suites if unmeasured suites gain 0).
- **32-suite Speedometer geomean (inferred):**
  - Lower bound (unmeasured 25 suites = 0%): **−0.39%** total (**−0.07%** math).
  - Realistic extrapolation (remaining ~16 classic suites at the 3 non-`Perf-Dashboard` classic mean of 0.69% total / 0.23% math, ~9 ES-module suites at 0%): **−0.74%** total (**−0.18%** math).
  - Generous upper bound (all 25 unmeasured suites at 0.69% / 0.23%): **−0.93%** total (**−0.25%** math).
- **TypedArray note:** `Perf-Dashboard` also performs **3,621,557** uint-indexed TypedArray reads (**2,407,701** in top-20 loops) that Stage 3's `loop_array_uint` formula does not credit. Even adding those to `Perf-Dashboard` moves only one suite of 32 (and TypedArray index fast paths do not require speculative parameter feedback).

## Reconciliation with existing engine notes

- [speculative-tier-probe.md](speculative-tier-probe.md): Confirms the probe's conclusion on browser workloads — general numeric speculation pays heavily on numeric kernels (`Navier-Stokes`, `Perf-Dashboard`), not on typical DOM/framework JS where comparisons against non-numbers, property reads, and object shapes dominate.
- [hints-v2.md](hints-v2.md) and [typescript-hints.md](typescript-hints.md): The existing guarded typed-entry machinery (`src/type_hints.rs`, `src/numeric_locals.rs`, `src/numeric_arguments.rs`) is already able to specialize numeric parameters behind an exact-semantics guard, at ~45% code growth and ~50% compile-time cost on hinted programs. That trade-off is unfavorable on Speedometer when the expected 32-suite math ceiling is ~0.2%.
- [direct-calls-round2.md](direct-calls-round2.md): Established the last-64-heat-ticks feedback window (`fs_tier0_feedback_window`) so cold first loads pay zero feedback cost. The Step-2 design below reuses that exact window.
- [tiered-modules-sizing.md](tiered-modules-sizing.md): Explains why three of the seven script-heavy Speedometer suites (`TodoMVC-Angular`, `Charts-observable-plot`, `Charts-chartjs`) never enter tier 0 today — Stage 2 (tiered ES modules) is not built yet, so any tier-0 feedback scheme misses all ES-module suites until Stage 2 lands.
- [visit-tiers.md](visit-tiers.md): Explains how `TierUpHistory` replays compiled tier-up batches across same-origin loads while Bowser's background whole-script precompile replaces them by loads 4–5.

## Feedback-transport design (Step 2)

If a future workload or ES-module tiering justifies numeric-parameter specialization, feedback should flow through the existing architecture without touching hot cold-start paths, GC root sets, or disk-cache keys:

1. **Tier-0 recording (zero cold-start cost, zero GC roots).**
   - Gate recording on the existing 64-tick feedback window (`fs_tier0_feedback_window`, `src/tier0/runtime.rs:323`) using one free bit in the function header's `flags` word (`offset = 20`; avoid `offset = 32`, which constructors and deferred bodies already occupy).
   - Store a 4-byte `param_mask` trailer word immediately before `CALL_SITES_MAGIC` (`src/tier0.rs:4729`): 2 bits per parameter for up to 16 parameters (bit `2*p` = saw Number via `fs_is_small_integer` or `ref.test (ref $Number)`; bit `2*p + 1` = saw non-Number). Only `0b01` is treated as monomorphic numeric. No heap allocations and no GC roots (so `unit_gc_caches` / realm retention is unaffected).
   - Record out of line in `fs_tier0_record_params` at `fs_tier0_run` and `direct_call` (handling both register-passed inputs under `REGISTER_INPUTS` and stack/array arguments) only when the window flag bit is set. Cold first loads that never cross `threshold - 64` execute one bit-test on the already-loaded header flags.
   - Before landing any recording code, measure cold tier-0 overhead on a first-load micro-benchmark and confirm zero regression when below threshold.

2. **Promotion (`TierUpRequest` / `LazyRequest`).**
   - In `take_requests` (`src/dynamic/background.rs:563`), while on the `Store` thread, read each requested function's 4-byte `param_mask` into an immutable `param_feedback: BTreeMap<u32, Vec<Option<Fact>>>` attached to `LazyRequest` (converting `0b01` slots to `Fact::Number`).
   - In `compile_lazy_unit` (`src/units.rs:4996`), feed `param_feedback` into `translator.translated_function_hints` so `type_hints::specialize`, `numeric_locals`, and `numeric_arguments` run unchanged.
   - **Required guardrail (`src/numeric_locals.rs:2795`):** `else if !hints.is_empty() && inline_everywhere(&function.body.borrow())` currently expands `INLINE_SITE` helpers across *every* small/loopy function in a module whenever *any* function in the module has a hint. For speculative feedback, restrict that branch to explicit TypeScript-hinted compilations (or only to functions that actually received parameter hints) so one hinted function in a tier-up batch or whole-script precompile does not bloat unrelated functions by ~45%.

3. **Replayed tier-up batches (`TierUpHistory` + `tier_up_cache`).**
   - Replayed batches in `TierUpHistory` (`src/units/tier_up_cache/history.rs`) already store the compiled `(Arc<ScriptUnit>, Module)` produced by `compile_lazy_unit`, so replayed tier-up batches inherit typed entries automatically.
   - For deterministic on-disk `tier_up_cache` portability (`FERROSCRIPT_CHECK_PORTABLE=1`), include a digest of `param_feedback` in the cache batch identity so feedback-specialized and generic tier-up batches do not alias when feedback differs.

4. **Whole-script background precompile (`ScriptSnapshot` via `TierUpHistory`).**
   - In Bowser, repeat-loaded classic scripts promote after `PROMOTE_AFTER_LOADS = 2` loads via `RequestPrecompile` (`ScriptSnapshot::independent(Variant::Browser, options, source)` serialized across the `compile_worker` IPC boundary to `compile_script_snapshot`, stored in the origin-partitioned disk cache keyed by `cache_bucket_material()`), replacing tier-up batches completely by iterations 4–5.
   - Carry a bounded per-script feedback table inside `TierUpHistory` (keyed by `(source_identity, sha256(source))`, e.g. capped at 64 scripts / 256 KiB total), updated by monotonic bitwise-OR on each `take_requests` snapshot (so a later non-Number observation clears `0b01` → `0b11` across loads). Because Bowser already partitions `TierUpHistory` per `(origin, engine)` and excludes `"null"` / sandboxed origins, no cross-origin information leaks.
   - Add `ScriptSnapshot::with_history(&TierUpHistory)` (or `with_param_feedback(...)`) that attaches the matching `(function_span, param_mask)` table to `ScriptSnapshot` and serializes it in `encode()` / `decode()`, forwarding it into `compile_dynamic_unit` -> `translator.translated_function_hints`.
   - **Do not include feedback in `ScriptSnapshot::cache_bucket_material()`:** because every typed entry is guarded and falls back to the exact generic body, a feedback-specialized cached script and a generic cached script are semantically interchangeable. Keeping `cache_bucket_material()` feedback-independent lets load 4's `UseCached` lookup hit the disk cache without knowing which feedback digest was used at precompile time.
   - **When feedback is absent** (first precompile before any tier-up happened, `"null"`/sandboxed origin, evicted `TierUpHistory` entry, disk cache populated in an earlier browser session, or ES modules before Stage 2 tiering), `param_feedback` is empty and compilation produces today's generic code with zero extra cost.

## What later milestones would need

1. **Single-shape object parameters (`obj_1shape`, 22.5–38.3% of hot parameter calls on React/Preact/Stockcharts):**
   - Cannot reuse `param_mask` as a 2-bit tag alone; needs a bounded shape-id slot per parameter (still zero GC roots if keyed by compact `shape_id: u32`) and a **portable shape signature** (ordered property-name/layout fingerprint) to survive across `TierUpHistory` → `ScriptSnapshot` → `compile_worker` subprocess boundaries where runtime `shape_id`s are process- and realm-local.
   - Must distinguish between checking a parameter's shape once at function entry and hoisting/eliminating redundant shape guards across multiple property accesses on the same parameter (which is where the real instruction savings live, given `docs/speculative-tier-probe.md` and `engcode/audit.md` showing 20.5% of instructions in property access).
2. **Typed property reads:**
   - Needs field-kind feedback on shapes (or per-read-site value-kind masks) plus shape/property-write invalidation or guarded unboxing after the inline slot load (`ref.test` / `fs_is_small_integer` without full generic helper calls).
3. **Typed returns:**
   - Needs callee return-kind feedback (or split numeric return signatures already present in `src/numeric_locals.rs` / `src/typed_calls.rs` extended to feedback-discovered monomorphic callees) coordinated with guarded direct calls (`specinline`) so callers can consume unboxed `f64`/`i32` returns without re-boxing.
4. **Non-speculative TypedArray & dense Array element fast paths (for `Perf-Dashboard`):**
   - `Perf-Dashboard`'s 8.55% Stage 3 element ceiling plus 3.62M TypedArray reads come from indexed loads inside loops. Step 3 below adds in-loop `inline_element_split` inside specialized typed copies; extending a similar check to non-speculative loops would capture element reads even without a numeric parameter.

---

## Implementation and measurements (Steps 2–4)

### General parameter-kind feedback record and transport

To avoid changing wire layouts, history structures, or cache keys when later consumers arrive (object-or-null truthiness/equality, strings, single-shape objects), the feedback record carries the full census kind set rather than a numeric-only bitmask (`src/param_feedback.rs`):

- **Record (`ParamKind`):** 8 bytes per parameter (`kinds: u32`, `shape: u32`) for up to `MAX_PARAMS = 8` leading formal parameters.
  - `kinds` bitmask: `KIND_SMALL_INT` (`1<<0`), `KIND_NUMBER` (`1<<1`), `KIND_STRING` (`1<<2`, covering both `$String` and `$StaticString`), `KIND_OBJECT` (`1<<3`, plain objects with null `$Object.$value`), `KIND_ARRAY` (`1<<4`), `KIND_TYPED_ARRAY` (`1<<5`, fixed-length non-BigInt views), `KIND_BOOLEAN` (`1<<6`), `KIND_NULL` (`1<<7`), `KIND_UNDEFINED` (`1<<8`), `KIND_FUNCTION` (`1<<9`), `KIND_OTHER` (`1<<10`).
  - `shape`: `SHAPE_NONE = 0` when no plain object was seen, `shape_id + 1` when every plain object shared one compact `$PropertyShape`, or `SHAPE_MULTI = u32::MAX` once >1 shape or an unshaped/dictionary object is observed.
- **Tier-0 recording (`src/tier0.rs`, `src/tier0/deferred.rs`, `src/tier0/leaf_reads.rs`, `src/tier0/runtime.rs`):**
  - Uses three header flag bits at `offset=20`: permanent engine-written `HAS_PARAM_FEEDBACK = 1 << 18` (set solely by `place_inner` / `deferred::place` when a trailer was actually appended, allowed in `direct_call` / `leaf_reads` / `register_return`), dynamic gate `PARAM_FEEDBACK_OPEN = 1 << 17` (excluded from fast-entry paths only during sampled calls), and 1-bit countdown `PARAM_FEEDBACK_SECOND = 1 << 19`.
  - **No magic-word probing:** every reader (`fs_tier0_feedback_window`, `fs_tier0_record_params`, `param_feedback::snapshot`) checks `(flags & (HAS_PARAM_FEEDBACK | deferred::FLAG)) == HAS_PARAM_FEEDBACK` and derives the slot count strictly from `min(header.parameters, MAX_PARAMS)` (`header + 4`), never from untrusted trailer memory.
  - **Bounded 3-sample budget:** starts open for entry #1 (`PARAM_FEEDBACK_OPEN`, `SECOND=0`) and clears immediately after recording 1 call; re-opens in `fs_tier0_feedback_window` at `count + 64 == threshold` with `OPEN | SECOND` (sampling 2 consecutive calls — catching both odd/even alternating callers even on looping functions — then closing immediately); closes unconditionally at `count == threshold`. Thus non-numeric functions take `direct_call` / `leaf_reads` / `register_return` on >99% of tier-0 calls even inside the window (`+0.43%` at `threshold=300`, `+0.16%` at `threshold=1000`).
  - Trailer is placed at `scope_keys_ptr + scope_keys_count * 8` (between `scope_keys` and `layouts`: O(1) lookup, zero relocations, zero GC roots, zero heap allocations). Disabled entirely when `FERROSCRIPT_PARAM_FEEDBACK=0` or `FERROSCRIPT_TIER_THRESHOLD=inf`.
- **Per-function storage cost (exact):**
  - **Tier-0 linear memory:** **0 B** for 0-param, non-tierup, suspended (async/generator), `threshold=inf`, or uncalled deferred bodies. Once a tierable `p`-param function is materialized on first call, **`8 × min(p, 8)` B** (no magic/count header): **8 B** (1 param), **16 B** (2 params), up to **64 B** (≥8 params).
  - **`TierUpHistory` (in-memory per-origin history, `src/units/tier_up_cache/history.rs`):** **64 B** per script (`sizeof(ScriptFeedback)`) plus **`32 + 8 × min(p, 8)` B** per recorded function (**40 B** for 1 param, **48 B** for 2 params, up to **96 B** for ≥8 params), monotonically merged by `(source_hash, (start, end))` and bounded globally per origin at `FEEDBACK_SCRIPTS = 64` scripts and `MAX_FEEDBACK_BYTES = 256 KiB` LRU eviction (preserving existing script entries and continuing to merge updates to known spans when hitting the byte cap).
- **Transport across all classic compile paths:**
  1. **Tier-up promotion (`src/lazy.rs`, `src/dynamic.rs`, `src/dynamic/background.rs`, `src/units.rs`):** Snapshotted on the `Store` thread into `LazyRequest.param_feedback` (both background `take_requests` and synchronous `compile_lazy`) and forwarded to `translator.translated_function_hints`.
  2. **Cache identity (`src/param_feedback.rs`, `src/units/tier_up_cache.rs`, `src/units/lazy_native_cache.rs`, `src/dynamic/background/visit.rs`):** A canonical code-affecting digest (`hint_digest_snapshot` / `hint_digest_table`, `[0; 32]` when no function has numeric hints) is folded into `lazy_native_cache::Cache`, `tier_up_cache` record names / `Entry` (`INDEX_MAGIC = "fstierI5"`), `TierUpHistory` batches, and `ScriptSnapshot::cache_bucket_material()` / `cache_key_material()`. `Identity::load` stores the loaded `param_digest` on the `Entry` inserted into `TierUpHistory` (preventing stale index digests), and `visit.rs` distinguishes an empty history (`None`, falling back to disk `e.param_digest`) from a history that explicitly observed polymorphic/non-numeric calls (`Some([0; 32])`, preventing stale numeric replay). Non-numeric workloads share one cache key; numeric workloads never stay pinned on an unspecialized cached batch (`1.000×` poisoned vs fresh cache in both sync and async modes).
  3. **Whole-script precompile (`src/dynamic.rs`, explicit embedder threading):** No ambient thread-local state (`ACTIVE_HISTORY` removed). `ScriptSnapshot::independent` starts with empty feedback (exact base behavior and byte-identical `encode()` output); embedders with per-origin histories explicitly call `ScriptSnapshot::with_history(&history)` (in Bowser, `Histories::history_for(&engine, &host.security, top_level)` mirrors `Histories::get` and checks `policy.origin() == "null" || policy.is_sandboxed()`, and `observe_script` receives real `host.security.is_sandboxed()`). `DynamicRequest.param_feedback` is `#[serde(skip)]`, and `ScriptSnapshot::encode` appends a tagged `PFB\x01` extension after `binding_key` only when non-empty, preserving full backward compatibility with pre-change snapshots. `ScriptSnapshot::decode` enforces explicit caps on `PFB\x01` tails (`ext.len() <= MAX_FEEDBACK_BYTES` = 256 KiB before decode, `feedback.len() <= MAX_FEEDBACK_FUNCTIONS` = 4096, `params.len() <= MAX_PARAMS` = 8, and `table_bytes(&feedback) <= MAX_FEEDBACK_BYTES`), and `function_hint` defensively clamps `params` to `MAX_PARAMS`. `attach_oxc_spans` matches functions, arrows, class methods/constructors/accessors, and object methods/accessors while filtering out `async` and generator methods.

### Numeric specialization and guardrails

- **Consumer (`src/param_feedback.rs`, `vendor/jawsm/src/type_hints.rs`, `src/numeric_locals.rs`):**
  - Emits `FunctionHint { speculative: true, ... }` **only** for promoted functions with ≥1 parameter whose observed `kinds` are exclusively numeric (`is_number()`), also attaching `Fact::NumberElements` to any parameter on that function whose observed `kinds == KIND_TYPED_ARRAY`.
  - Gates `inline_everywhere` (`src/numeric_locals.rs`) on `ts_program` (`hints.values().any(|h| !h.speculative)`) and keeps parallel `numeric_locals` analysis enabled for all unhinted functions whenever `decided.is_empty() && typed_names.is_empty()` (always true for speculative hints).
  - **Principled acceptance rule (gain vs. size):**
    - Cost is `margin = size_margin(typed.copied) = (typed.copied / 64).max(1)` for looping speculative functions and `size_margin(typed.copied).max(4)` for loop-free speculative functions (never `margin = 1`).
    - Gain counts **only** strictly new work over two plain copies (`2 * outcome`): `score_gain = specialized.score().saturating_sub(2 * outcome.score())` plus, for looping speculative functions only, `new_loop_ops + (new_loop_splits + new_loop_views) * 4`, where `new_loop_ops` counts strictly new in-loop specialized arithmetic/comparison/direct/unboxed ops and `new_loop_splits + new_loop_views` counts only in-loop element reads/typed-array accesses **newly** turned from boxed into unboxed (all weighted by loop nesting depth `1..=3`; zero outside loops and zero for reads/ops already unboxed in the generic `outcome`). Accepted only when `score_gain + element_bonus >= margin`.
    - Eliminates code bloat on both `revtypes-loop-spec-code-bloat.js` (`1.00×`, `2,520 -> 2,520` code bytes / `5,446 -> 5,446` unit bytes) and `revtypes2-elem-bonus-bloat.js` (`1.00×`, `3,319 -> 3,319` code bytes / `6,871 -> 6,871` unit bytes).
  - **Independent code-size growth cap (`src/numeric_locals.rs`, `src/addition_pairs.rs`, `src/lookups.rs`, `src/constant_numbers.rs`):**
    - Regardless of `score_gain` or `element_bonus`, every speculatively specialized function is independently bounded to **`4×`** of its generic post-analysis `estimated_wasm_bytes` (counting real Wasm opcode/LEB128 widths including 4-byte GC opcodes, `$fs_number_to_int32` post-localize expansion, and multi-instruction `W::Identifier` snippets such as `inline_element_split`).
    - Body duplication (`$fs_typed_copy` + fallback) must fit within `4×`; the remaining byte budget drives ROI-ordered, depth-prioritized `addition_pairs::inline_calls` (cheap arithmetic/box helpers first, then in-loop split element reads, then dense element reads; deeper loops first within each tier; calls stay compact once the budget is spent).
    - Speculative entries set `lookups::INLINE_COPY` without `INLINE_SITE` (so `constant_numbers::pool` keeps `struct.new $Number` inline while `lookups::sites` never expands straight-line property sites), and `lookups::inline_loop_reads_with_policy` evaluates `INLINE_CALLER_SIZE` and `INLINE_LOOP_SITES` excluding `$fs_typed_copy` so body duplication never flips a small function into loop property inlining.
    - Stress-tested across 32 generated + adversarial + real functions (`dynamic::background::tests::speculative_growth_bound_holds_for_generated_functions` — covering 0–40 out-of-loop and in-loop properties/stores, 0–24 array and typed-array element reads, loops of 0/1/many iterations, nesting depth 0–3, with and without numeric parameters, `tiny_costBetween`, `findOptimalSegmentationInternal`, and both bloat reproducers): largest observed encoded Wasm growth is **`4.55×` per function** (`d1_it10_elem24out_elem4in`: `1,371 -> 6,241 B`, strictly `<= 4.75×`) and **`2.15×` per unit** (`d1_it1_props20in_elem8in`: `13,460 -> 28,893 B`, strictly `<= 2.50×`), while `findOptimalSegmentationInternal` keeps its in-loop fast paths (`809 -> 3,331 B`, `4.12×` function / `1.28×` unit).
- **In-loop unboxed element reads (`src/addition_pairs.rs`, `src/numeric_locals.rs`):**
  - Added `inline_element_split` for `$fs_element_split_index` inside loops of speculative `$fs_typed_copy` (gated on `hint.speculative` so explicit TypeScript `--mode js` adds `+0 B`): fast-paths dense numeric `$Array` (`$F64Array` with `ARRAY_HOLE` check), boxed `$AnyrefArray` (`$Number`), and fixed-length `Float32Array` / `Float64Array` (`$I32Array` / `$I64Array` / `$LinearBytes`), falling back to `$fs_element_split_index` on holes, OOB, non-integral indices, detached/resizable buffers, proxies, or non-numeric elements.
  - Added `lazy_element_gains` filtered by `lazy_numeric_uses` (`src/numeric_locals.rs`) so locals loaded from `$get_property_or_array_value` inside a typed copy promote to lazy pairs only when consumed by arithmetic/comparison/bitwise/element-store operations, and otherwise fold their shallowest depth into `lazy_others`.

### Measured results

#### 1. Tier-0 cold cost (never promotes, uncached, `instructions:u`, median of 3)

200 3-parameter functions called 40 times each (8,000 calls total):

| Configuration | `PF=0` (M) | `PF=1` (M) | Delta |
| --- | ---: | ---: | ---: |
| `FERROSCRIPT_TIER_THRESHOLD=1000000` | 52.67 | 52.77 | **+0.19%** |
| `FERROSCRIPT_TIER_THRESHOLD=inf` | 52.28 | 52.29 | **+0.03%** |

#### 2. Numeric kernels, stripped `hints-v2`, and all 6 Zoo workloads (`--tiered`, cached, sync `FERROSCRIPT_TIER_ASYNC=0`, `instructions:u`)

| Workload | `PF=0` (M) | `PF=1` (M) | Delta | TS `--mode js` (`no-hints → hinted`) |
| --- | ---: | ---: | ---: | --- |
| `sumLoop(20M)` | 589.21 | 289.22 | **−50.91%** | — |
| `spectral-norm` (`n=400`, stripped JS) | 4,871.27 | 3,230.88 | **−33.67%** | 3,403.33 → 2,366.03M (−30.48%) |
| `zoo-crypto` (1×) | 822.40 | 607.05 | **−26.19%** | — |
| `nbody` (100k steps, stripped JS) | 3,497.62 | 2,717.73 | **−22.30%** | 3,642.23 → 2,774.45M (−23.83%) |
| `propMonoRead(5M)` | 1,566.25 | 1,251.16 | **−20.12%** | — |
| `zoo-navier-stokes` (3×) | 2,712.67 | 2,384.03 | **−12.12%** | — |
| `findOptimalSegmentation` (80×8 ×30) | 1,011.74 | 923.67 | **−8.71%** | — |
| `plb/numeric-hints` stripped (10M) | 2,781.36 | 2,631.38 | **−5.39%** | — |
| `advance+accumulate` (5M) | 1,421.38 | 1,356.39 | **−4.57%** | — |
| `callCostBetween(5M)` | 4,838.08 | 4,628.08 | **−4.34%** | — |
| `callDirectLeaf(5M)` | 1,516.45 | 1,471.47 | **−2.97%** | — |
| `binarytrees` (`depth=13`, stripped JS) | 1,886.28 | 1,869.97 | **−0.86%** | 1,993.10 → 1,956.22M (−1.85%) |
| `zoo-raytrace` (4×) | 973.81 | 971.52 | **−0.23%** | — |
| `zoo-splay` (60×) | 3,916.54 | 3,916.59 | **+0.00%** | — |
| `zoo-richards` (30×) | 808.02 | 808.10 | **+0.01%** | — |
| `zoo-deltablue` (20×) | 1,104.22 | 1,105.19 | **+0.09%** | — |

#### 3. Unit size and compile time (uncached tier-up, `PF=0 → PF=1`)

| Program | Units (spec / total) | Total Wasm bytes | Total `.text` code bytes | Frontend ms | Wasmtime ms |
| --- | ---: | ---: | ---: | ---: | ---: |
| `sumLoop` | 1 / 1 | 3,406 → 3,529 (+3.6%) | 585 → 708 (+21.0%) | 18.7 → 19.7 | 6.0 → 5.6 |
| `findOptimalSegmentation` | 2 / 3 | 17,672 → 20,922 (+18.4%) | 4,637 → 7,767 (+67.5%) | 29.7 → 31.3 | 17.6 → 25.5 |
| `nbody` (stripped) | 1 / 1 | 16,837 → 28,660 (+70.2%) | 11,777 → 23,367 (+98.4%) | 24.5 → 24.2 | 41.4 → 60.1 |
| `spectral-norm` (stripped) | 3 / 3 | 13,437 → 15,310 (+13.9%) | 3,163 → 4,043 (+27.8%) | 28.8 → 33.0 | 22.0 → 22.4 |
| `zoo-navier-stokes` | 5 / 8 | 52,873 → 72,781 (+37.7%) | 16,670 → 34,695 (+108.1%) | 52.1 → 61.6 | 53.9 → 81.1 |
| `zoo-crypto` | 3 / 13 | 96,750 → 104,549 (+8.1%) | 29,800 → 36,142 (+21.3%) | 70.7 → 73.1 | 87.0 → 94.5 |
| `zoo-raytrace` | 4 / 24 | 167,801 → 203,080 (+21.0%) | 59,492 → 93,428 (+57.0%) | 165.6 → 235.1 | 259.4 → 475.1 |
| `zoo-deltablue` | 3 / 54 | 262,137 → 271,435 (+3.5%) | 61,380 → 69,601 (+13.4%) | 370.9 → 592.4 | 818.2 → 887.2 |
| `zoo-richards` | **0 / 17** | 86,066 → 86,066 (**+0.0%**) | 19,950 → 19,950 (**+0.0%**) | 72.5 → 71.4 | 76.0 → 76.6 |
| `zoo-splay` | **0 / 15** | 80,247 → 80,247 (**+0.0%**) | 23,050 → 23,050 (**+0.0%**) | 110.7 → 129.8 | 170.4 → 238.4 |

Per-specialized-function examples (final bounded inlining):
- `findOptimalSegmentationInternal` (section-10 Wasm / unit): fn `809 → 3,331 B` (`4.12×`), unit `10,086 → 12,870 B` (`1.28×`).
- `costBetween` (section-10 Wasm / unit): fn `127 → 379 B` (`2.98×`), unit `4,977 → 5,511 B` (`1.11×`).
- `navier-stokes` `lin_solve`: Wasm `6,785 → 9,855 B` (`1.45×`), `.text` code `2,367 → 4,993 B` (`2.11×`).
- `navier-stokes` `lin_solve2`: Wasm `7,138 → 11,597 B` (`1.62×`), `.text` code `2,601 → 6,606 B` (`2.54×`).
- `navier-stokes` `advect`: Wasm `6,261 → 9,190 B` (`1.47×`), `.text` code `1,992 → 4,432 B` (`2.22×`).
- `crypto` `am3`: Wasm `6,671 → 9,043 B` (`1.36×`), `.text` code `1,951 → 3,584 B` (`1.84×`).

#### 4. Bowser Speedometer 3.1 (all 32 suites, 5 iterations, `instr45` vs `par-merge-eng-base2`)

- **`Perf-Dashboard`:** `3,820.3M → 3,530.1M` (**−7.6%** on `i45`; `i1 −5.97%`, `i2 −6.08%`, `i3 −6.06%`, `i4 −7.59%`, `i5 −7.60%`); subtests (`i45`): `SelectingPoints` **−10.49%** (`2,777.55M → 2,486.12M`), `Render` **−0.23%** (`282.01M → 281.37M`), `SelectingRange` +0.25% (`760.75M → 762.64M`). Both tier-up (`i2/i3: 3,571.7M / 3,574.4M`) and explicit `with_history` whole-script `script_precompile` (`i4/i5: 3,527.6M / 3,532.6M`) preserved the specialized code end-to-end.
- **Other notable classic gains (`i45`):** `TodoMVC-Preact` **−2.3%**, `TodoMVC-Preact-Complex-DOM` **−2.2%**, `TodoMVC-Lit-Complex-DOM` **−0.8%**, `React-Stockcharts-SVG` **−0.7%**, `TodoMVC-Backbone-Complex-DOM` **−0.5%**, `TodoMVC-Vue-Complex-DOM` **−0.5%**.
- **All 32 suites:** geometric mean **−0.4%** (`i45`; `i1` **−0.72%**), peak RSS **1,358.7 → 1,333.8 MiB** (**−1.83%**), total saved cache **129.35 → 129.35 MB** (**−441 B / −0.0003%**; Ferroscript/script cache `115.68 MB`, `+835 B`).

#### 5. Eager Zoo perf gate (`scripts/perf-gate.py --reference PF=0`)

Across all 6 Zoo workloads (`raytrace`, `richards`, `navier-stokes`, `deltablue`, `splay`, `crypto`) and `minimal`: all metrics `ok`, `wasm_bytes` **+0.0%** (byte-identical on all 7 programs), `instructions` **−0.0% to +0.0%**, `score` **−0.3% to +0.6%**, `compile_seconds` **−2.8% to −0.0%**, `compile_instructions` **−0.3%**, `string-append.scaling` **3.99** (linear).

### Verification

- `tests/js/speculative-param-types.js` and all 9 `tests/js/revtypes*.js` regressions (+ `.stdout`) pass across 7 modes: default whole-module, `--tiered` (default threshold, 65, 2, sync & async), and `FERROSCRIPT_CHECK_PORTABLE=1` (70/70 passed).
- `FERROSCRIPT_JS_VARIANTS=default,unoptimized scripts/agent-cargo.sh test --test js_regressions`: **1,894 passed; 0 failed** (947 scripts × 2 variants).
- `FERROSCRIPT_TIER_THRESHOLD=2 FERROSCRIPT_CHECK_PORTABLE=1 scripts/agent-cargo.sh test --lib -- --ignored page_host_js_corpus`: **943 scripts, 0 failures** (`classic=4716 eval=4660 Function=4510`, `batches=11053`, `function bodies=395156`, `unexplained differences=0`).
- Unit tests (`scripts/agent-cargo.sh test --lib`): `param_feedback`, `tier_up_cache::`, `dynamic::background` (including `speculative_growth_bound_holds_for_generated_functions` and `polymorphic_history_overrides_numeric_disk_replay`), `script_snapshot_decodes_base_format_and_isolates_histories`, `realm_retention_*`, `numeric_locals`, `type_hints`, `tier0::`, `lazy::tests`, `call_protocol` — **151 passed; 0 failed**.
- `python3 scripts/agents.py check --path .`: passed (exit 0).

### What ES modules would need (not solved here)

ES modules (`TodoMVC-Angular`, `Charts-observable-plot`, `Charts-chartjs`, Lit, Editor-*, etc.) still compile eagerly via `compile_dynamic_unit(..., lazy: None)` (`src/units.rs:4147`) and never execute in tier 0. Bringing ES modules onto this feedback transport requires **Stage 2 tiered ES modules** ([tiered-modules-sizing.md](tiered-modules-sizing.md)):
1. Compile module function bodies as deferred tier-0 records (keeping the module top-level wrapper native) and make tier-0 binding reads (`ReadSlot`/`ReadCached` or by-name fallback) follow `$ModuleImport` live bindings.
2. Give module units position-independent caching and a `TierUpHistory` key (by module source digest) so tier-0 parameter feedback recorded during early executions flows into both lazy module tier-up and repeat-visit module precompile without changing `ParamKind` or `ScriptTable`.
