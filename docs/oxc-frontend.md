# Oxc native frontend: stage 3h island increment

Branch: `agent/oxc-frontend`; base `b2dd9289`. This increment advances step 1;
full tests/js threshold-2 `FERROSCRIPT_OXC_NATIVE_STATS=assert` is still open.
Do not advance to the body-fallback groups until the remaining islands are done.

## Changes

- Named class expressions and class declarations with static method keys and
  identifier/null heritage use oxc class plans and selected child stub headers.
  They create the immutable inner class binding, preserve its TDZ during heritage
  evaluation, initialize the declaration's outer binding only after successful
  class evaluation, and restore the enclosing scope on exceptions. Anonymous
  classes keep their existing path, without the name scope or exception region.
- These class expressions/declarations also work in contextual derived owners;
  the accepted heritage shapes read bindings without consuming the owner's
  derived receiver. Contextual assignments retain ordinary reference evaluation.
- Nested method objects recursively validate the entire object tree before
  emission. Nested functions/classes share the owner's facts; nested objects do
  not acquire separate island ordinals. Existing oxc object emission preserves
  method home objects, computed keys, property order and inferred names.
- Tiered lazy cache identity is v53. No runtime ABI or serialized layout change.
  No tier 0 emission or `src/tier0/direct.rs` changes.

## Validation and counters

Scratch logs and measurements: `target/stage3h/`.

- New `oxc-native-named-class-islands` and `oxc-native-nested-object-islands`,
  threshold 2 with `STATS=assert`, both optimization settings: 4 cases,
  44 interpreter entries, 24 promotions; islands 14/14 oxc and promoted bodies
  24/24 oxc; zero Boa fallbacks or failures (`islands-final.log`).
- The new fixtures check inner-name identity after outer reassignment, immutable
  names, heritage TDZ and exception recovery, contextual derived owners,
  retained closures, nested method homes and computed/inferred property names.
  Owners in the named-class fixture stay cold to isolate the island seam; hot
  owners containing declarations/try still require the later body migration.
- Existing `oxc-native-class`, `oxc-native-object`, `tier0-class-body-context`:
  14 cases, 246 interpreter entries, 168 promotions, zero failures. Counters:
  islands 40 / oxc 32 / Boa 8; bodies 168 / oxc 144 / Boa 24. These are focused
  selection counters, not full-corpus coverage (`existing.log`).
- Independent script units, new fixtures at inf and 2: 4 cases per threshold,
  zero regressions. Inf also asserts that nothing compiles natively.
- Ordinary whole modules, new fixtures: default and unoptimized, 4/4 pass.
- Test262 threshold 2: `language/statements/class/name-binding` and
  `language/expressions/object/method-definition`: 569/569 variants pass in each
  optimization setting (`test262-final.log`, `test262-optimized-final.log`).
  The earlier optimized receipt was invalidated by a concurrent binary rebuild
  and is excluded.
- No checkpoint gates or full library/corpus runs; the integrator owns them.

## Zoo parity

`bench/tier0/steady.py` through the scratch filtering wrapper, release probe built
with `scripts/agent-cargo.sh rustc --release --locked --example tier0_steady`.
CPU 4, median of three instruction samples, eager versus threshold 2, setup
subtracted. Final raw data: `target/stage3h/zoo-final.json`.

| Benchmark | Threshold-2 instruction delta |
| --- | ---: |
| raytrace | -1.56% |
| richards | -0.06% |
| deltablue | +0.39% |

All meet the +5% limit and reproduce restored parity. The probe was rebuilt
from the final source before measurement; other lane validation had finished.

## Cost review and remaining work

Class headers borrow the compatibility tree without cloning bodies/elements.
One boxed class name is copied per named plan and dies with the owner's facts;
no names are allocated for anonymous plans, although every plan carries the
optional-name field. Nested preflight and emission each
walk the supported object tree once and reuse existing child lookups; there is
no per-nesting-level copy of the subtree, new cache or retained arena. Named
classes require the same runtime name Scope as the general path. Declaration-only
owners now require an oxc owner parse; owners with other islands share it.
Preparation time, resident memory and generated-code-size savings were not
measured; frontend migration alone does not establish savings.

Step 1 remains incomplete: fields/private elements/static blocks, computed class
keys and heritage beyond identifiers/null, contextual variable-list islands and
nested object values outside the recursive supported shapes still need the
correct general path. Then migrate Boa body fallbacks by identifier, largest
first; eager children; derived-arrow cells; and nested-body laziness. Compatibility
header construction, traversal and nested-body rescans also remain. The exploratory
hot-owner named fixture exposed body fallbacks for its declaration, try/catch
owner and derived constructor; they are not island-counter failures.

Integrator lane-check directories: `language/statements/class/name-binding`,
`language/expressions/object/method-definition`. Also run the full library and
independent corpus checks required by the merge queue.
