# Ordinary eager oxc lowering

Branch `agent/oxc-frontend`. Merged `cdc7c22e`; combined tiered cache identity
is `tier0-native-exceptions-oxc-eager-v84`.

## Selection and scope

Oxc is now the default native lowering for ordinary
classic scripts, both whole modules (`compile`, `run --link whole`) and linked
units (`run`, page scripts). `FERROSCRIPT_EAGER_FRONTEND=boa` restores legacy
script lowering; `oxc` explicitly selects the new default.
`FERROSCRIPT_OXC_NATIVE_STATS=assert` rejects an eager script before mutation if
its syntax would fall back; successful scripts report `eager-script=oxc`.
Typed-hint compilation, function-probe instrumentation, runtime prelude lowering,
modules, dynamic eval and Function-constructor entry points retain their existing
paths. Boa syntax/feature analysis remains transitional even for oxc scripts.
Unit cache names include the switch; immutable runtime caches remain shared.

## Implementation and cost

The existing checked oxc script emitter now lowers into the initializer directly,
without a wrapper function or extra runtime call. The catalog supplies child
capture, source, template and class metadata. Temporary syntax/catalogs and native
plans die with compilation. Ordinary scripts discard completion values; dynamic
script units preserve their completion ABI. No new persistent roots or caches.

Empty class constructors use two fixed helpers, without linking the interpreter
into whole modules. Explicit and field-bearing constructors use existing native
lowering. Legacy timers keep their scalar ABI; only spread calls build argument
arrays. Async generator explicit returns await operands inside the body.

Resource stacks/protected regions are created only for declaring function,
block, static-block, switch or for-of scopes. Dispose before iterator close;
restore scopes and clear resource/value roots on normal and abrupt completion.
Mixed async scopes register synchronous resources through the async stack ABI.
Ordinary bodies add a shallow allocation-free declaration scan; no new Wasm
protection or resource allocation is added to them.

## Validation and preliminary measurements

Scratch logs and raw JSON are under `target/oxc-eager/` (uncommitted).
Focused optimized/unoptimized fixtures pass: script hoisting, lexical captures,
Annex B, constructors, template identity, native islands, legacy timers,
async-generator requests, using/await-using and for-head disposal.
The initial whole-script assertion corpus was 892/902; its ten failures were
confined to the timer, async-generator-return and resource paths fixed above.
The frozen assertion corpus passes 902/902 with zero Boa fallback records;
the linked-unit test and the standalone CLI fixture pass. Final default-mode
checks include the allocation cleanup.

Initial six-Zoo A/B uses one test262-profile executable, one pinned CPU,
three alternating compiles and three score runs. Compile instructions changed
-0.32% to -1.42%; Wasm changed -0.12% to +0.08%; page faults changed -0.51%
to +0.12%; minimum compile peak RSS changed -2.89% to +2.20%.
Execution instructions changed -0.60% to +2.33%. Time and scores were noisy:
Splay best score -19.22%, crypto minimum compile CPU time +27.17%.
A five-run pinned-CPU repeat meets every requested budget: Zoo scores -2.30%
to +6.27%, minimum compile CPU time -7.06% to +2.07%, Wasm -0.12% to +0.06%,
compile faults -3.51% to +0.13%, and minimum compile peak RSS +0.12% to +1.81%.
Initial print(0) whole-module compile: 969143 Boa / 969153 oxc bytes;
minimum compile peak RSS 121680 / 123292 KiB (+1.32%).
The measured test262-profile binary has `.text` 57,826,304 bytes (GNU size text
86,255,150). Warm linked print(0) RSS is 30,788 KiB median; the source-cold
runtime-building run peaks at 433,632 KiB. Final-build diagnostics are pending.

## Integrator selection and next step

Test262 directories: `language/statements/async-generator`,
`language/statements/for-of`, `language/statements/class`.
The corrected assertion corpus and repeated eager budgets pass. Stage 4 removes remaining
Boa AST adapters and dependencies later. Runtime-prelude and feature-analysis
migration is still required before deleting Boa.
