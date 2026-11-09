# Interpreter-first dynamic code (default)

By default, `ferroscript run script.js` and embedding Stores select tier 0
for supported direct/indirect eval and Function,
GeneratorFunction, AsyncFunction and AsyncGeneratorFunction units. Ordinary
scripts retain their existing eager compilation policy. The user approved this
dynamic-only default on 2026-11-09 at 06:53 EST. `--no-eval-tier0` or
`FERROSCRIPT_EVAL_TIER0=0` selects eager native dynamic compilation. An explicit
`--eval-tier0` overrides the environment opt-out. Embedders can call
`set_eval_tier0_enabled(false)` before enabling future Stores; the existing
`set_eval_tier0()` API remains an explicit enable. Existing Stores retain their
policy. Unsupported bodies and unindexed configurations retain native fallbacks.

The existing dynamic compiler, scope and source-descriptor protocol handles
these units. Unsupported interpreter bodies retain their native fallback.
Unindexed runtime configurations retain their native path. The policy also
permits the existing bounded, data-only indirect-eval expression cache.
No eval text is put into a new cache or copied by policy selection. The eval-only
threshold is a four-byte `Option<NonZeroU32>` in Store-owned state (the test
State layout is 768 bytes, including existing test counters). It survives
independent script links, avoids a repeated Wasmtime global lookup, and does
not set the ordinary script threshold. Already tiered scripts keep their policy.

The default dynamic threshold is 1000; `FERROSCRIPT_EVAL_TIER_THRESHOLD=2`,
`inf` or `0` selects early promotion, interpretation only or eager dynamic
compilation while ordinary scripts keep their selected policy. The existing
`FERROSCRIPT_TIER_THRESHOLD` retains its global meaning: setting it also forces
ordinary-script tiering. It supplies the dynamic threshold when the eval-only
control is absent. An already tiered script keeps its own threshold. CLI hot functions use the
[managed background workers](tier0-background-tierup.md). Embedding hosts can
install their own queues/workers after `enable_dynamic`, or select automatic
workers with `FERROSCRIPT_TIER_ASYNC=1`; otherwise promotion uses the existing
synchronous fallback. Explicit interpreter-first enables retain their previous
automatic-worker behavior. The existing
`FERROSCRIPT_TIER_ASYNC=0` diagnostic selects synchronous promotion. Pools
start on the first hot request, hold at most the existing bounded queue and
in-flight jobs, and are dropped with the Store. Pending compiles are drained
at the CLI turn boundary. There is no on-stack replacement.

The eval-only threshold is read once when enabling a Store and kept in its
existing four-byte optional field. It adds no per-eval conversion or retained
representation. The focused Rust policy check and seven CLI semantic fixtures
pass with the independent control at 2 and inf; 0 uses native dynamic code and
an invalid value reports the named configuration error. No unit format changes.

Expected benefit: avoid frontend/native emission, Wasmtime compilation and
native-code retention for eval bodies that never become hot, especially the
unique Closure and jQuery chunks in CodeLoad. Remaining work includes source
conversion/parsing, names, bytecode/data placement, opcode dispatch and native
compilation of unsupported or hot bodies. A surviving eval closure may retain
its source and namespace; the existing dynamic-unit census releases dead units.

The focused eager-script test checks direct eval scope, strictness and mapped
arguments, all constructor kinds, exact source reflection and actual worker
promotion at threshold 2; interpreter-only mode dispatches no native work.
The standalone fixture guards dynamic construction for the whole-module runner.

## Release measurements

The tables below are historical opt-in measurements. The default-selection
follow-up is recorded in [default validation](zoo-eval-default.md).

The integrated-build follow-up, including page/private memory, startup and
JSON/template eval, is in [release validation](zoo-eval-tier0-validation.md).
The series below records the earlier implementation snapshot.

Three interleaved final runs, exact published Zoo QuickJS-NG, CPU 15 under both
host measure locks. The host is shared; scores vary substantially even for
unchanged native workloads. Scores are medians; RSS is the least process peak.
Runtime is primed untimed for each binary/configuration. Cold has empty unit
caches; warm adds cached units. The benchmark compiler and worker budget is one.

| CodeLoad | Eager | Eval tier 0 | QuickJS-NG |
| --- | ---: | ---: | ---: |
| Cold score | 395 | 4394 | 14970 |
| Warm score | 271 | 3707 | 19705 |
| Cold peak MiB | 135.87 | 90.76 | 39.50 |
| Warm peak MiB | 127.54 | 92.88 | 76.87 |
| Cold minor faults | 79143 | 18845 | 20093 |
| Warm minor faults | 85467 | 16304 | 22539 |

Final score ratios are **11.1x cold / 13.7x warm**; they do not establish an
isolated ratio for the arena refinement. The earlier three-run reserve
experiment scored **370 -> 4176 cold**, **404 -> 5119 warm**, versus QuickJS
**20857 / 21850**. Fixed instructions below are the stronger speed evidence.
Octane's adaptive iteration count makes its whole-process RSS a different
workload from the fixed Closure+jQuery pair; do not pool their memory samples.

Three interleaved first-call runs on locked CPU 15: constructing an unused
350-operation eval function takes **34 -> 3 ms** cold, its first call **0 -> 0 ms**;
Function construction **28 -> 1 ms**, first call **0 -> 0 ms** (Date.now resolution).
The first Closure/jQuery load takes **35/477 -> 9/23 ms** cold and
**41/451 -> 17/20 ms** warm. All result checks agree.

Raw scripts, receipts, phase traces, profiles and checks are in
`target/eval-tier0/`. Frozen stage binaries and raw stage receipts are retained;
the final error-path cleanup and standalone-fixture correction do not change
the measured successful compilation policy.

## Avoiding repeated translation

The first policy profile showed jQuery compiled twice per load: its
345,348-byte data exceeds the native compiler's `16 KiB + 3 * source`
arena estimate. The final path grows the arena to the actual required size
and reuses the finished unit when its start address stays unchanged. Every
embedded data address remains valid. A moved region retains the existing
recompile fallback; failed growth releases the discarded source descriptors.
The estimate, capacity policy, unit format and cache identity are unchanged.
No new data representation or source cache is retained.

A larger-estimate experiment first saved 33% / 30% of remaining cold/warm
instructions. Final guarded reuse preserves that saving with the original
estimate. Three CPU-24 paired repetitions against that experiment establish
no material difference: final steady instructions are **0.2350G cold** and
**0.2734G warm**, versus **5.1571 / 5.1950G eager** and **0.1072G QuickJS**.
Frozen main `8b7618cf` is **5.1966 / 5.2359G**. The final saving versus eager is
**95.4% cold / 94.7% warm**. Whole fixed-call peak RSS leasts are
**97.21 -> 61.71 MiB cold**, **99.92 -> 61.04 MiB warm** (eager to flag).
Minor faults are **17175 -> 6742 cold**, **17258 -> 5903 warm**.
Against the larger estimate, RSS differs by less than 2 MiB; no memory win
is established. Diagnostic logical linear memory remains **1,507,328 bytes**.
The jQuery translation count is two before the optimization, one after.

The first policy instruction sample (419 samples, coarse attribution) put
Cranelift/register allocation at about **8.9%**, frontend/numeric emission at
31.4%, allocator routines 7.2% and memmove 4.5%. Further Cranelift tuning is not
justified by this profile; frontend representations and fallback modules remain.

## Correctness

- Three focused Rust checks pass: native callers into interpreted eval, strict
  and mapped arguments, source reflection, all constructor kinds, real worker
  publication, interpreter-only operation, arena reuse and failed growth.
- Encode-checked threshold-2 corpus: **12 cases**, **521 interpreter entries**,
  **200 compilations**, zero failures.
- Independently linked interpreter-only corpus: **12 cases**, zero regressions.
- Whole-module JS regressions: **6/6**, default and unoptimized, including both
  sides of the merge conflict. Direct-eval syntax is stored as text in this
  fixture; a separate eager Rust caller check covers the native boundary.
- Seven CLI semantic cases pass with threshold 2 and inf. Threshold 0 and a
  whole-module Wasm file also run correctly with the flag. No Test262 was run.
