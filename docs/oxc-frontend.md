# Oxc native frontend: stage 3g island expansion

Branch: `agent/oxc-frontend`; base `a92da473`. This is a stable increment of
stage 3g's first step, not completion of the full-corpus no-Boa goal. Preparation
still builds compatibility trees. Earlier Zoo parity fixes remain intact.

## Changes

- Object islands accept computed keys and spread operands when the borrowed-frame
  expression guard supports them. They share ordinary oxc object emission:
  once-only key conversion, ordered spread getters, property ordering, accessors,
  symbols, inferred function/class names and method home objects.
- Generator, async and async-generator declaration islands use oxc source/name/
  suspension facts and selected child stub headers. Unsupported children reject
  before translator mutation. No declaration body is compiled through this seam.
- Async-arrow islands use oxc span facts and selected stubs for ordinary lexical
  receiver/arguments/home-object capture. `new.target`, direct eval and derived
  contexts retain the general fallback; these require the later cell migration.
- Tiered lazy cache identity is v52. Runtime ABI and serialized unit layout did
  not change. No tier 0 emission or `src/tier0/direct.rs` changes.

## Validation and counters

Scratch logs and measurement data: `target/stage3g/`.

- New `oxc-native-object-island-keys` and `oxc-native-declaration-islands`:
  threshold 2 with `FERROSCRIPT_OXC_NATIVE_STATS=assert`, both optimization
  settings: 4 cases, 48 interpreter entries, 22 promotions; 20/20 islands and
  22/22 promoted bodies use oxc, zero Boa fallbacks or failures.
- Independent script units, the same two fixtures: 4 cases each at inf and 2,
  zero regressions. Inf also checks that no function compiles natively.
- Ordinary whole modules: both fixtures pass default and unoptimized (4 cases).
- Existing focused selection: `oxc-native-object`, `oxc-native-creation`,
  `oxc-native-patterns`, `tier0-native-islands`, `tier0-class-body-context`.
  Both settings: 12 cases, 256 interpreter entries, 144 promotions, zero failures.
  Diagnostic totals: islands 64 / oxc 38 / Boa 26; bodies 144 / oxc 118 / Boa 26.
  These are selection counters, not full-corpus coverage claims.
- Test262 threshold 2: `language/expressions/object/method-definition` and
  `language/expressions/async-arrow-function`: 667/667 variants pass in each
  optimization setting. The optimized receipt is `test262-optimized-final.log`.
- `scripts/agents.py check --path .` and `git diff --check` pass.

The wrapper's Rust test filter belongs after `--`, e.g.
`scripts/agent-cargo.sh test --lib -- tier0_js_corpus --ignored --nocapture`.
Initial exploratory invocations put it before `--` and ran unrelated ignored
probes; their results are excluded from the validation above.

## Zoo parity

`bench/tier0/steady.py` through a scratch filtering wrapper; release probe built
with `scripts/agent-cargo.sh rustc --release --locked --example tier0_steady`.
CPU 4, median of three instruction samples, three warmups, eager versus threshold
2, setup subtracted. Final raw data: `target/stage3g/zoo-final.json`.

| Benchmark | Threshold-2 instruction delta |
| --- | ---: |
| raytrace | -1.55% |
| richards | -0.06% |
| deltablue | +0.42% |

All satisfy the +5% limit and reproduce the restored parity. No checkpoint gates,
full library/corpus runs or YouTube preparation measurements were intentionally
run; the integrator owns those checks.

## Costs and remaining work

These paths execute during owner outlining/preparation, not on each JS call.
Computed/spread islands reuse existing emitters and runtime helpers; declarations
reuse stub headers. The added map borrows direct async-arrow AST nodes, allocates
only when populated, is bounded by that owner's direct async arrows and dies
with the owner's oxc arena. Ordinary arrows add no entries. A lexical-context
scan visits an async arrow before emission. There are no new global caches,
retained ASTs, runtime crossings or data copies in the emitted paths.

Declaration-only owners now require a transitional oxc owner parse; owners
already collecting other oxc island facts share that parse. Compatibility
headers and traversal, nested-body rescans and separate regexp parsing remain.
No preparation-time or resident-memory reduction was measured. Removing legacy
lowering routes is evidence of migration progress, not a memory saving claim.

Finish unsupported islands before advancing to the later steps. The focused
selection still falls back for named/declaration classes, fields/contextual class
initializers, class assignments and nested object shapes whose child plans are
not available. Next come Boa body groups (e.g. try/catch, class/context and
computed assignment restrictions), eager children, derived-arrow cells, then
nested-body laziness. Full tests/js threshold-2 `STATS=assert` remains open.

Integrator lane-check directories: `language/expressions/object/method-definition`,
`language/expressions/object/dstr`, `language/expressions/async-arrow-function`,
`language/statements/generators`, `language/statements/async-function`,
`language/statements/async-generator`.
