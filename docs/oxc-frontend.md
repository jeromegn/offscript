# Oxc native frontend: stage 3f

Base: `51aabb9e`. Stage 3f remains in progress; full-corpus native assertions
are not yet established. Preparation still owns Boa compatibility trees.

## Mixed class variable lists

Class islands now accept supported ordinary initializers alongside anonymous
classes and uninitialized identifiers. A single owner parse supplies class facts
and borrowed variable-list nodes. Matching checks declaration counts and binding
names before mutation. Initializers retain source order, declaration flags and
class name inference. A complete guard rejects nested functions/classes outside
the existing class seam, suspension and private/super expressions.

Focused cold-native-cache threshold-2 corpus: four cases (both optimization
settings), 20 native requests, zero fallback assertions or failures. Matching
independently linked selection passes four cases. New mixed-list regression
passes as an ordinary module in both settings. Logs: `target/oxc-stage3f/`.

## Ordinary, async and generator creations

Oxc headers now drive selected ordinary/async/generator child creation, including
mixed class lists. Named-expression scopes, inferred names, suspension wrappers,
arity and source descriptors use the shared creation ABI. Unselected leaf
children with supported bodies compile directly through oxc; unsupported or
nested native children retain the general fallback. Leaf argument metadata is
materialized only when the syntax references `arguments`.

Encode-checked threshold-2 creation/mixed-list selection passes four cases,
14 native requests, zero fallback assertions. The independent linked selection
also passes four cases. The creation regression passes both ordinary-module
optimization settings. These counters cover the focused selection only.

## Costs and remaining work

The existing per-owner class parse now also supplies borrowed initializer ASTs;
no per-initializer parse or source copy is added. Facts and arena die after the
owner is outlined. Binding comparison allocates nothing. Class evaluation still
allocates distinct functions/prototypes as required; temporary roots are cleared.
No unit format changed. Performance and resident-memory effects are unmeasured.

Previous full counters (stage 3e, not rerun): tests/js bodies 3,445 oxc / 515 Boa,
islands 101 / 438, eager Boa children 43; base.js islands 1,044 / 567.
Continue remaining variable-list shapes, async-arrow/nested creations, assignments,
objects and templates, then body fallback identifiers, eager children,
derived-arrow cells and nested-body laziness.

Integrator directories: `language/statements/variable`,
`language/statements/let`, `language/statements/const`,
`language/expressions/class`, `language/statements/class`,
`language/expressions/generators`, `language/expressions/async-function`,
`language/expressions/async-generator`.
No checkpoint or performance gates run.
