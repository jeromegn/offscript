# Eval compile cost: where it goes, and the fixed part removed

Lane: op-survey (follow-up to `docs/operation-survey-tooling.md`). Branch
`agent/op-survey`, from main `c5799739`. Commits `3dc32ca8` and `f08a14f6`
(compiler), `b1ca31b8` (regression). Counts are user-space instructions
(`taskset -c 14 perf stat -e instructions:u`), release CLI, one cache
directory per workload and mode, `FERROSCRIPT_TIER_DETERMINISTIC=1` for tiered
counts, N minus 0 iterations, median of three. Profiles used a separate
frame-pointer build (`RUSTFLAGS=-C force-frame-pointers=yes`) with
`perf record --call-graph fp --user-callchains`; the release build's DWARF
unwinding of the compiler thread fails, so the call trees below come only
from that build.

## What the survey's "15 M per eval" was

The survey's micro-loop evaluated 5,000 *distinct* one-expression strings. The
first 128 distinct indirect expressions take the data-only expression path
(`dynamic::compile_expression`, about 125 K instructions each). That cache has
no eviction by design (an expression can re-enter eval while its bytecode is
live) and is bounded at 128 entries / 1 MiB; after that, and for every direct
eval, every eval with declarations and every eval larger than 4 KiB, the
source is compiled as a **dynamic unit** (`units::compile_dynamic_unit`). That
unit cost was 15.8-16.3 M instructions for `1 + i`. A repeated identical
source hits the Store's reuse map (`linked`) and costs well under 1 M
(870 K for a repeated 11.7 KB eval, mostly hashing the source).

## Which path each form takes

Unchanged by this work; read from `dynamic.rs`/`units.rs` and confirmed with
`FERROSCRIPT_TIMINGS=1` and `FERROSCRIPT_LAZY_STATS=1`.

| Form | `run` (native scripts) | `run --tiered` | interpreter only |
| --- | --- | --- | --- |
| indirect eval, single expression, first 128 distinct | data-only tier-0 expression | same | same |
| indirect eval otherwise | dynamic unit, tier-0 policy (eval-only threshold 1000): functions deferred to tier 0, root data-only when the recipe translator accepts it, else a native root compiled by Wasmtime | same | same |
| direct eval | dynamic unit, as above | same | same |
| `new Function` and friends | direct oxc-to-data preparation (`compile_direct_source`), no unit pipeline | same | same |

Eval-only tiering is the CLI default (`docs/eval-tier0-policy.md`), so the
three modes take the same path: that is why octane-code-load was 44 G in all
three. `new Function` is cheaper per KB (0.45 M against 1.7 M per KB)
because it never runs the native unit pipeline: it parses with function-body
preparse and emits tier-0 data directly. Eval keeps a full oxc parse and
semantic pass, lowers the whole source to WAT, runs the unit passes, prints
and encodes a Wasm module, and emits tier-0 bodies for every function eagerly.

## Fixed cost of a one-expression dynamic unit (before)

Inclusive shares of a `1 + i` unit (frame-pointer profile, 3,059 samples):

| Phase | Share | Cause |
| --- | ---: | --- |
| `numeric_locals::optimize` | 33% | `format!("${name}")` for every one of the ~2,300 runtime functions to check arities (`Calls::new`), plus checks of the runtime's arithmetic helpers |
| `print_unit` | 25% | printed all 123 runtime types and the large pooled globals (`fs_ascii_strings` 14.8 KB of text, `fs_small_numbers` 8.9 KB, `fs_ascii_backing`) to hash-compare them with the manifest |
| `lower_tables` | 13% | rebuilt the manifest's call-context name set from text, scanned every runtime function for code-reference holders, looked up thousands of runtime observer names in the unit's call graph |
| `string_lengths::install` | 6% | `values_mut()` copied every runtime global into the unit to rewrite String constructors |
| `landing_pads` | 6% | `is_frozen` name lookup for every runtime function |
| encode, other passes | rest | |

A unit's module is a fork of the runtime's pre-pass view, and several passes
re-did runtime-wide work for each unit. Wasmtime compiles nothing for a
data-only root.

## Changes

`3dc32ca8` (src/numeric_locals.rs, src/units.rs, src/call_protocol.rs,
src/string_lengths.rs):

- `Calls::new` builds its lookup key in one reused buffer.
- The call-context set is built once per runtime (`Runtime::call_context`,
  a `OnceLock` like the existing arity map) when the first unit compiles;
  warm cached runs never build it. It now owns `Box<str>` names.
- `landing_pads` iterates `module.functions()`, which is exactly the set the
  `is_frozen` filter kept.
- `print_unit` remembers, per compiler thread and per manifest id, the
  runtime type definitions and the large immutable pooled globals (64+
  initializer instructions) it has already checked against the manifest, and
  compares later units' definitions structurally instead of printing them. A
  definition is only remembered after its text matched; a different
  definition is printed and checked as before.
- `string_lengths::install` rewrites only the globals that construct a String.

`f08a14f6` (vendor/tarnik-ast/src/lib.rs, src/numeric_locals.rs,
src/function_tables.rs, src/call_protocol.rs):

- tarnik-ast exposes a fork's frozen definitions (`frozen_handle`, an
  identity handle that keeps the frozen set alive; `frozen_base_functions`;
  `frozen_overridden`; `own_function_values`). Read-only.
- `Calls::forked` computes the frozen definitions' arity matches once per
  frozen set and arity map, then adjusts for the unit's overrides and own
  functions. Renaming overrides fall back to the full scan.
- `function_tables::code_reference_holders` does the same for the
  code-reference holder scan.
- `call_protocol::Graph::new` intersects the runtime's observer names with
  the unit's index from the smaller side.

The memos are thread-local (the compiler thread), hold one frozen set or one
manifest at a time, and are replaced when it changes. Their size is bounded by
the runtime's own definitions: the frozen-arity mismatches, the holder names,
123 type definitions and a handful of pooled globals.

## Results

Instructions per eval (micro-loops in `target/evalfix/mk.py`; `ind_tiny` is
measured after 128 distinct expressions have filled the expression cache).
Each mode is within 0.3% of the native column, before and after.

| Operation | Before | After | node --jitless | QuickJS |
| --- | ---: | ---: | ---: | ---: |
| indirect `1 + i`, distinct, past the cache | 15.83 M | 4.61 M | 27.8 K | 22.3 K |
| indirect `1 + i`, first 128 (expression path) | 124 K | 125 K | 72.3 K | 19.7 K |
| direct `1 + i`, distinct | 16.29 M | 5.06 M | 32.8 K | 18.2 K |
| indirect 1.2 KB of function declarations | 18.22 M | 7.00 M | 295 K | 714 K |
| indirect 11.7 KB | 36.48 M | 25.05 M | 2.53 M | 6.99 M |
| direct 11.7 KB | 37.09 M | 25.66 M | 2.52 M | 6.61 M |
| indirect 11.7 KB, identical source | 902 K | 870 K | 144 K | 7.04 M |
| `new Function` small | 173 K | 173 K | 50.1 K | 33.3 K |
| `new Function` 11.7 KB | 5.36 M | 5.37 M | 2.24 M | 7.79 M |

The fixed part of a unit fell from about 16.3 M to 5.0 M instructions (-69%);
the per-KB part (1.7 M per KB) is unchanged.

Workloads (G instructions, N minus 0):

| Workload | Mode | Before | After | Change |
| --- | --- | ---: | ---: | ---: |
| octane-code-load | native | 44.13 | 39.64 | -10.2% |
| octane-code-load | tiered | 44.36 | 39.85 | -10.2% |
| octane-code-load | interpreter only | 44.24 | 39.74 | -10.2% |
| tooling-uglify | native | 5.33 | 5.28 | -0.9% |
| tooling-uglify | tiered | 31.56 | 28.41 | -10.0% |
| tooling-uglify | interpreter only | 13.64 | 13.64 | 0 |
| tooling-acorn | native / interp | 10.53 / 31.75 | 10.53 / 31.75 | 0 / 0 |
| tooling-acorn | tiered | 22.86 | 21.26 | -7.0% |
| zoo-richards | native / interp | 7.81 / 28.08 | 7.81 / 28.08 | 0 / 0 |
| zoo-richards | tiered | 9.81 | 9.59 | -2.2% |
| app-objects | native / interp | 10.55 / 21.95 | 10.55 / 21.95 | 0 / 0 |
| app-objects | tiered | 12.79 | 12.58 | -1.7% |
| shared-bench page.js, cached, `run --tiered` | whole run | 349.26 M | 346.28 M | -0.9% |

Tiered runs also improve because tier-up compiles go through the same unit
passes (`lazy passes`). Workloads without eval do not move natively or
interpreted. Peak RssAnon of code-load native is 113 MiB before and 114 MiB
after (polled, 20 ms).

## What remains for octane-code-load (sized)

After these commits, by inclusive share of code-load's instructions (40-run
frame-pointer profile; 212 M instructions per iteration before the second
commit):

- **Wasmtime/Cranelift compiling a native eval root: about 30%.** Both of
  code-load's roots fail the recipe translator (`tier0::recipes::eval_root`):
  the Closure root at `call $set_property_value_at` (a property store with a
  site cache, which the translator does not support at all) and the jQuery
  root at `global.get $fs_new_site_module_N` (eval roots run with
  `cached_sites: false` on purpose: their NewSite caches would live in the
  Store-wide recipe constant table, which has no group ownership to release
  them with the eval unit). Single-pass register allocation for the quick
  compiler (`FERROSCRIPT_QUICK_COMPILER=single_pass`) saves only 8.5% of the
  workload.
- **Parsing and preparing the source: about 19%**, of which eager tier-0
  bodies for every function (`tier0::eval_bodies`) 8%, oxc parse 4%, semantic
  4%, function catalog 3%. `new Function` already preparses bodies.
- **The unit pipeline for the large root: about 37%** (binding analysis
  `bindings::optimize_lazy` 6%, recipe lowering 4%, translation 6%, printing
  and encoding 6%, placement 3%).
- **Running the evaluated code: about 11%.**

The structural fix is to give eval the `new Function` treatment: oxc-to-data
preparation with deferred bodies and a data-only root. It needs
EvalDeclarationInstantiation in the direct emitter (configurable global
bindings for sloppy eval, a private lexical environment per evaluation, a
private variable environment for strict eval, the caller's environment for
direct eval, completion values), which the direct script path does not model.

Other remaining fixed work per unit (about 4.6 M instructions): encoding
through WAT text and `wast` (10%), the unit's global/type maps in
`print_unit` (10%), the runtime arithmetic-helper checks in
`numeric_locals` (6%; the module always has frozen overrides by then, so a
per-runtime memo of that check never hit and was dropped), and the
`function_tables` global scans.

## Not changed, and why

- The 128-entry expression cache still falls back to the unit path. Placing
  uncached expressions past the bound would retain data per evaluation, and a
  repeated source past the bound would re-place each time, where the unit path
  caches it. Measured fallback retention for comparison: 2,000 distinct
  one-expression evals grow linear memory by 256 KiB (about 140 bytes each).
- Per-KB cost and native roots (above).

## Checks

On `623bf5c3` (the last code commit; `9235d847` and `623bf5c3` only move a
doc comment and fix a library unit test's set type), test262 profile:

- `js_regressions`, `FERROSCRIPT_JS_VARIANTS=default,unoptimized`, all 689
  scripts in 14 filtered batches (the binary built at `b1ca31b8`, whose
  non-test code equals `623bf5c3`'s): 0 failures.
- `scripts/agent-cargo.sh test --lib`: 477 passed, 0 failed, 22 ignored.
- `tier0_js_corpus`, `FERROSCRIPT_CHECK_ENCODE=1`, both variants:
  threshold inf 1,378 cases, 0 compilations, 0 failures; threshold 2
  1,378 cases, 7,103 compilations, 0 failures.
- `tier0_independent_js_corpus`, threshold inf: 1,378 cases, 0 regressions.
- `scripts/agents.py check --path .`: clean.
- CLI, eval-related `tests/js` scripts through `ferroscript run` (native,
  interpreter only, tiered at 2), baseline against final: identical results.
  `tier0-eval-function-environments.js` fails under plain `run` with both
  binaries (it is a linked-unit fixture); everything else passes.

The new regression `tests/js/eval-distinct-units.js` covers more than 128
distinct indirect expressions, global and configurable eval bindings,
strict eval, direct eval with the caller's variables, arguments, `this` and
`new.target`, nested eval, eval in parameter defaults and class fields,
aliased and shadowed eval, early SyntaxErrors with no bindings left, hot
functions created by eval, and 150 distinct `Function` constructors. Its
expected output comes from node; QuickJS agrees; the baseline and final CLI
pass it natively, interpreter-only and tiered at threshold 2.
