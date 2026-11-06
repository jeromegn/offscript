# Ordinary eager oxc lowering

Branch `agent/oxc-frontend`. Merged `cdc7c22e` without conflicts. Combined tiered
cache identity: `tier0-native-exceptions-oxc-eager-v84`.

## Default and remaining Boa paths

Ordinary classic scripts now use oxc native lowering by default, for whole
modules (`compile`, `run --link whole`) and linked units (`run`, page scripts).
`FERROSCRIPT_EAGER_FRONTEND=boa` restores legacy script lowering; `oxc` explicitly
selects the default. `FERROSCRIPT_OXC_NATIVE_STATS=assert` rejects unsupported
eager scripts before IR mutation; successful scripts report `eager-script=oxc`.
The general fallback remains available without assertion mode.

This does not delete Boa. Runtime prelude lowering, syntax/scope/feature analysis,
typed-hint compilation, probe instrumentation, module lowering, and non-tiered
dynamic eval/Function-constructor entry points retain their existing paths.
Counters concern the selected native script boundary, not all Boa activity.
Unit cache names distinguish frontends; immutable runtime caches remain shared.

## Implementation and cost

The existing checked oxc script emitter lowers into the initializer directly,
without a wrapper function or extra runtime call. One catalog supplies child
capture, source, template and class metadata. Ordinary scripts discard completion
values; dynamic script units preserve completions, including with/UpdateEmpty.

Empty constructors share two code helpers and factories, without linking the
interpreter into whole modules. Explicit/field-bearing constructors retain the
native emitter. Legacy timers keep their scalar ABI; spread builds one argument
array. Async generator explicit returns await operands inside the body. A child's
creator cleanup barrier cannot suppress its tail calls (50,000-call regression).

Resource stacks/protected regions are created only for declaring function,
block, static-block, switch or for-of scopes. Dispose before iterator close;
restore scopes and clear resource/value roots on normal and abrupt completion.
Mixed async scopes register synchronous resources through the async stack ABI.
Ordinary statement lists add one shallow allocation-free declaration scan.

The cost audit removes an intermediate string-name hash set, hashes source only
when descriptors need it, skips Annex B plans for ordinary hoisted declarations,
and releases completed script-plan capacity. Syntax/catalogs die with the compile;
there are no new persistent caches or request roots. Remaining costs include Boa
analysis plus a fresh oxc parse, semantic pass and catalog for each eager script.
Large eager bundles were not separately profiled; no resident-memory reduction
is inferred from the smaller number of temporary allocations.

## Correctness

Logs and raw measurement JSON are under `target/oxc-eager/`, uncommitted.
All Rust builds/tests and Test262 runs use the agent wrappers.

- Frozen eager assertion corpus: **902/902** optimized/unoptimized variants,
  **902 oxc / 0 Boa script fallback records** (`corpus-fixed.log`).
- Final default-mode assertion corpus, including allocation cleanup: **902/902**,
  **902 oxc / 0 Boa fallback records** (`default-corpus.log`), no frontend switch.
- Actual binary/text encoder comparison: **14/14** optimized/unoptimized variants
  (`checked-final.log`). Retained Boa switch: **4/4** (`boa-switch.log`).
- Earlier focused fixes: 12/12 (async generators, timers, resources, script
  metadata and child tail calls); linked-unit Rust test passes.
- Final CLI default linked fixtures pass for classes/hoisting/templates/tail
  calls and await-using, with assertion mode and no frontend switch.
- Test262 async-generator + for-of: **2031/2032 at both settings**. The sole
  failure, `head-await-using-fresh-binding-per-iteration.js`, reproduces with
  `FERROSCRIPT_EAGER_FRONTEND=boa` (`test262-baseline-known.log`).
- `git diff --check` and `scripts/agents.py check --path .` pass.

## Eager performance

Same test262-profile binary, source-cold processes, pinned CPU 19. Five alternating
compiles/score runs; after the allocation audit, three alternating compiles with
statistics disabled. Every final Boa and oxc benchmark Wasm (six Zoo programs plus
print(0)) is byte-identical to its corresponding five-run artifact. Therefore the
recorded scores still measure the final generated code. This invokes measurement
helpers, not the checkpoint/performance gate. No campaign/progress files changed.

Changes below are oxc versus Boa. Compile CPU time and RSS use minima; instructions
and faults use medians; scores use the best of five. Compile columns are from
`post-audit.json`; scores are from `measure-final.json`.

| Zoo | Compile CPU | Compile instructions | Wasm bytes | Score | Compile faults | Compile peak RSS |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| raytrace | -4.65% | -0.41% | +0.06% | -2.19% | +0.04% | +1.05% |
| richards | +0.72% | -0.38% | 0.00% | -0.96% | -0.18% | +0.05% |
| navier-stokes | -3.10% | -0.71% | -0.12% | -1.67% | -0.40% | +4.06% |
| deltablue | -0.67% | -0.64% | -0.03% | +0.09% | -0.01% | -2.38% |
| splay | -1.35% | -0.32% | 0.00% | -2.30% | 0.00% | +0.08% |
| crypto | +5.66% | -1.42% | +0.03% | +6.27% | -0.99% | +0.19% |

All requested budgets pass. Initial shared-host samples were noisy and repeated;
the initial Splay score and crypto compile-time regressions did not persist.
Fixed-iteration runtime instructions changed -0.61% to +2.33% (setup subtracted).

print(0) whole compile: **969143 Boa / 969148 oxc bytes**; CPU +5.73%, compile
instructions +0.01%, faults +0.13%, minimum peak RSS +0.63%.
Final binary `.text`: **57,822,592 bytes**; GNU size text total **86,248,654 bytes**.
These are wrapper test262-profile diagnostics, not a release build comparison.
Final warm linked print(0) peak RSS: **32,348 KiB median**, range 32,264–32,456
(three fresh processes); matched Boa median 32,248 KiB. The first oxc run,
including cold runtime generation/Wasmtime compilation, peaked at **469,100 KiB**.
The warm readings exclude cold compilation; no matched cold-runtime reduction
claim is made (`binary-final-*`, `print0-final-rss.log`).

## Integrator selection and next step

Test262 directories: `language/statements/async-generator`,
`language/statements/for-of`, `language/statements/class`.
Run lane-check and the merge queue's eager gate. Stage 4 still needs the remaining
Boa AST adapters and lowering paths migrated before deleting `vendor/boa-*`.
