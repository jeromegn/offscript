# Oxc native frontend: stage 3f, partial structural islands

Base: `51aabb9e`. Commits before the template step: `8c85e3f9`, `f10005dc`,
`09de297f`. Full-corpus `FERROSCRIPT_OXC_NATIVE_STATS=assert` remains open.
Preparation still owns Boa compatibility trees independently of these changes.

## Implemented

Mixed class variable lists accept supported ordinary initializers, selected
function creations and uninitialized identifiers alongside anonymous classes.
Declarations retain source order, flags and inferred names. Matching checks
counts, binding names and exact class source ranges before mutation.

Oxc headers drive selected ordinary/async/generator function creation. Named
expression scopes, names, suspension wrappers, arity and source descriptors
use the shared creation ABI. Unselected supported leaf children compile through
oxc; unsupported bodies and nested native children keep the general fallback.
Leaf argument metadata is emitted only when syntax references `arguments`.

Simple identifier/named-property/primitive-computed-property class assignments
use oxc reference lowering and shared class setup. Reference resolution precedes
class evaluation; identifier name inference and assignment results are preserved.

Static-key object islands share the ordinary oxc object emitter, using selected
stubs or supported leaf methods, accessors, function values and class values.
The runtime preserves home objects, prototype setters, property order and names.
Computed keys, spreads, unsupported children and constructor-cell contexts keep
the general fallback. Whole-object guards run before emission.

Template islands now decode cooked/raw UTF-16 through oxc. Shared site caching,
freezing and source-position namespaces retain identity across linked units and
promotion. Invalid escapes produce undefined cooked entries. Raw/cooked scratch
roots are cleared after initialization. Template-call expressions in promoted
bodies still need their own oxc lowering; this step handles site-object islands.

One owner parse supplies borrowed initializer/function/object/template ASTs and
compact class facts. Maximal object/list and requested for-in boundaries preserve
outer island ordinals. Assignment, object and list class seams prove exact source
ranges; templates prove opening-backtick positions before emission.

## Validation

Cold native caches, encode checking, threshold 2, six focused files including
the existing class-island regression, both optimization settings:

- 12 cases, 104 interpreter entries, 48 native requests, zero failures.
- 42 islands through oxc, zero island/body/eager-child fallback assertions.
- Independently linked selection: 12 cases at each of `inf` and `2`, zero
  regressions; `inf` checks that interpreted functions never compile natively.
- Five new regressions pass ordinary whole modules in both settings (ten cases).

Test262 threshold 2: `language/expressions/object/method-definition` and
`language/expressions/template-literal`, 671/671 variants in each optimization
setting. Logs: `target/oxc-stage3f/`. `scripts/agents.py check --path .` passes.
No checkpoint gates, full corpus runs or performance measurements were run.

## Costs, risks and next step

No per-initializer parse or source copy is added. Newly supported island owners
still pay one wrapper copy and oxc parse; owners containing regexps may also pay
the existing separate regexp parse. Borrowed facts and arena die after outlining
one owner. Binding comparison allocates nothing. Guards create no guest objects.
Evaluation still allocates distinct functions/prototypes as required. No cache,
queue, unit-format change or growing history was added. Performance and resident
memory effects remain unmeasured; expected benefit is less legacy lowering.

Previous full counters (stage 3e, not rerun): tests/js bodies 3,445 oxc / 515 Boa,
islands 101 / 438, eager Boa children 43; base.js islands 1,044 / 567.
The integrator must recount base.js and tests/js to quantify this step.

Remaining: unsupported variable-list/class shapes, async arrows and non-leaf
creation islands, computed/spread objects, declarations and contextual seams.
Then process body fallback identifiers (iteration handlers first), the eager
children, derived-arrow cells and nested-body laziness. These later steps were
not implemented in this session. Full-corpus assertion success is not claimed.

Integrator gate directories: `language/statements/variable`,
`language/statements/let`, `language/statements/const`,
`language/expressions/class`, `language/statements/class`,
`language/expressions/generators`, `language/expressions/async-function`,
`language/expressions/async-generator`, `language/expressions/object`,
`language/expressions/assignment`, `language/expressions/template-literal`.
