# Oxc native frontend: steady execution parity

Base: `285e50d6`, branch `agent/oxc-frontend`. This session closes the Zoo
instruction regression; the earlier structural-island migration remains intact.
Preparation still uses Boa compatibility trees. This does not complete its removal.

## Fixes and evidence

Compared emitted linked WAT for the same hot operations under eager Boa lowering
and promoted oxc lowering. Scratch, measurements and dumps: `target/oxc-perf/`.

- `d3d83e27`: method calls use the shared call-property helpers, including computed
  keys, and guarded built-in intrinsics. `Vector.magnitude` previously used
  `fs_read_named_property_at` + `fs_call_scalar1`; Boa used `fs_read_method_at` +
  `fs_intrinsic_sqrt_1`. Oxc now emits the latter pair. Existing identity and
  descriptor guards preserve replacement/accessor behavior.
- `d6ce3bf0`: share immediate equality lowering. Richards' null tests now use
  `fs_loose_nullish`; strict null/undefined/boolean comparisons use the same
  immediate tests as Boa. Unrecognized operands retain ordinary equality.
  Suspending operands remain rooted; each operand emits/evaluates once.
- `6121bb4f`: promoted units cache straight-line global reads too. Ordinary
  deferred Full batches retain the loop heuristic; Quick stays generic.
  Assignment helpers remain generic. Readers retain existing epoch, descriptor,
  lexical-shadowing and realm guards.
- Final forwarding fix: oxc recognizes the narrow, zero-formal ordinary wrapper
  `return target.apply(receiver, arguments)` or its expression-statement form.
  It shares Boa's emitter and `fs_forward_apply`; arrows, derived constructors,
  suspending bodies, arbitrary operands and other argument uses keep the general
  path. This covers raytrace's `this.initialize.apply(this, arguments)` constructor.
  The shared fallback also preserves sloppy versus strict `arguments.callee`
  descriptors; it previously always constructed strict arguments objects.

## Measurements

`bench/tier0/steady.py`, release probe built through `scripts/agent-cargo.sh rustc
--release --example tier0_steady`, CPU 4, median of three process instruction
counts. Threshold 2 versus linked eager in the same build, setup subtracted.
Scratch harness only filters ITERATIONS; no benchmark/gate script was changed.
Final run uses three warmups: the initial two-warmup baseline encountered one
late navier-stokes compilation and correctly refused that sample. No compilation
occurred in final steady windows. A second full run reproduced these results.

| Benchmark | Baseline / integrator | Final delta |
| --- | ---: | ---: |
| raytrace | +79.70% reproduced | -1.55% |
| richards | +10.69% reproduced | -0.06% |
| navier-stokes | +0.04% integrator | +0.01% |
| deltablue | +5.11% integrator | +0.42% |
| splay | +1.51% integrator | +1.32% |
| crypto | +0.12% integrator | -0.04% |

Intermediate medians: method helpers gave raytrace +76.83%, richards +9.20%,
deltablue +2.70%; immediate comparisons gave richards +4.41%; global readers
then gave raytrace +75.74%, richards -0.06%, deltablue +0.39%. Forwarding closes
raytrace's remaining gap. Final raw samples: `target/oxc-perf/final.json`.
Hardware sampling with perf record was unavailable (event permission); attribution
rests on matched WAT and controlled instruction comparisons, not sampled profiles.

## Validation

Encode checking, both optimization settings, 15 selected tests/js files:

- Tier 0 threshold 2: 30 cases, 382 interpreter entries, 158 compilations, zero
  failures. Independent corpus: 30 cases each at inf and 2, zero regressions;
  inf enforces no native compilation.
- Selections cover built-in intrinsics, inherited/mutated method holders, numeric
  returns, loose/strict equality, suspended operands, globals and descriptor
  mutation, arguments objects, adapters and forwarding.
- New `tier0-immediate-comparisons` and `tier0-argument-forwarding` pass ordinary
  whole modules in default/unoptimized modes (4 cases). Forwarding checks getters,
  overrides, constructors, escaped independent arguments, formal-parameter
  rejection, and sloppy/strict callee descriptors after promotion.
- Three focused global-record Rust unit tests pass, including the bound of one
  reader/two globals per distinct eligible read name and no assignment helpers.
- Test262 threshold 2: `built-ins/Function/prototype/apply` and
  `language/expressions/equals`, 181/181 variants in each optimization setting.
- `scripts/agents.py check --path .` and `git diff --check` pass.

Integrator lane-check directories: `built-ins/Function/prototype/apply`,
`language/expressions/equals`, `language/expressions/does-not-equals`,
`language/expressions/strict-equals`, `language/expressions/strict-does-not-equals`,
`built-ins/Math/sqrt`, `language/expressions/call`.

## Costs, risks and next step

Forwarding removes the per-call arguments object/snapshot from the builtin path.
The helper still allocates one independent JSArgs buffer and bulk-copies argument
references: callees can retain/mutate their input. Overridden apply still gets a
real independently snapshotted arguments object. Emitted constructor-wrapper WAT
shrinks from 27 instructions/6 locals to 19 instructions/3 locals, matching Boa's
shape. No runtime ABI, unit-format or cache-identity change was needed.

Global records trade bounded code/roots for fewer runtime crossings: one reader,
one nullable Property root and one i32 epoch per distinct eligible batch read
name, shared across that batch's sites. They die with the installed instance;
there is no process-wide growing cache. A stale descriptor can remain rooted
until reread or instance disposal, as in existing readers. Missing/non-own global
records retain the generic fallback. Quick/deferred code-size policy is unchanged.
The final raytrace dump contains 43 local reader definitions across its units.
Actual resident memory and aggregate generated-Wasm size deltas were not measured;
reduced allocation traffic alone is not a resident-memory claim.

No checkpoint gates or YouTube preparation measurements were run. Next: integrator
lane-check including output/compile gates, then resume the structural migration
and lazy per-function emission described by the previous lane handoff. Remaining
front-end work includes unsupported islands/bodies, eager children, derived-arrow
cells and nested-body laziness; full-corpus no-Boa assertions remain open.
