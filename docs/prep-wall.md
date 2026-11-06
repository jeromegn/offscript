# Preparation costs

Scope: preparation only; emission selection and deferred native contexts stay
unchanged. Merged `agent/prep-no-boa` (4306de2c) cleanly before changes.

## Measurement

`tier0_prepare SOURCE total`, cached runtime, source-cold processes, CPU 4,
`perf stat -e instructions:u` with acknowledged phase enable/disable FIFOs,
median of three. Built through `scripts/agent-cargo.sh`: **test262 profile**,
not the integrator's release profile; compare these rows only with each other.
Scratch logs and the measurement driver live in `target/prep-wall/`.

| Step | base.js instructions | typescript.js instructions |
| --- | ---: | ---: |
| Merged baseline | 2,384,443,074 | 5,383,372,293 |
| Internal foldhash maps/sets | 2,130,821,444 | 4,766,584,697 |
| Semantic capacity estimates | 2,104,473,251 | 4,736,493,923 |
| Reuse dynamic scope facts | 2,058,042,365 | 4,651,043,282 |

The first step saves 10.6% / 11.5%. Internal emitter bindings, declaration and
name indexes, catalog construction maps, direct setup lookups, island sites,
recipe locals and link-name bookkeeping use randomized foldhash. Shared map
interfaces retain their existing types. No cache or additional retained state.

Capacity estimates remove Counter's complete AST pre-pass in compiler mode.
Initial scopes/symbols/references reserve source bytes / 128, / 64, / 16,
bounded by actual arena bytes, with small minimum capacities. Underestimates
grow normally. This saves another 1.24% / 0.63%. Sample frontend RSS peaks:
base 394 -> 394 MiB, TypeScript 223 -> 221 MiB; these are process samples,
not isolated semantic-table live sizes. Wall times were noisy.

The dynamic-binding scan skips scopes the catalog proves contain neither eval
nor `with`. Conservative/dynamic or synthetic scopes retain the scan, which
now stops on its first direct eval. Nested eval remains conservative, including
eval in children. This saves another 2.21% / 1.80%, with no new retained data.

## Validation and handoff

Each step runs the filtered `oxc-,tier0-` JS corpus at thresholds `inf` and `2`
(both optimized/unoptimized execution variants inside the corpus).
The merged baseline and foldhash step both have the same eight independent
corpus failures at each threshold: arrows, class-body-context, class-context,
and lazy-parse, once per optimization setting. No additional failures.
Integrator Test262 selections: `language/expressions/function`,
`language/expressions/arrow-function`, `language/eval-code`.

Remaining costs include complete eager semantic analysis and the existing
emission walks. Allocation traffic is not a resident-memory measurement.
