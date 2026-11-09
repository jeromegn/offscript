# Generator, async and event-loop runtime lane

Commits: 954a1963 (requested trunk merge), e98ef549 (fixed app inputs).
Measurements and immutable release binaries: `target/runtime-calls/session10`; loop
receipts: `target/runtime-loop-work/calls10-*`. No Test262 was run.

## Profile and cost model

Instruction sampling on the source lane before retargeting: variablemap_get 5.78%,
get_variable_slow 4.92%, Generator_resume 4.39%, property walk 4.03%, scope read
3.66%, compact store 2.75%, binding declaration 2.59%, variablemap_set 2.49%,
new_function 2.09%, explicit call 1.94%, iterator result 1.32%. Calls were not counted.
The bench cycle profiles agree on these hotspots. Its summary misclassifies the
`runtime-package-*` images as host code; the named Wasm rows are the evidence.
Async: scalar explicit calls 5.87%, promise drain 4.34%, GC minor 3.69%,
property walk 3.66%, explicit calls 3.42%. Eventloop is a guest JS scheduler:
property split 11.09%, method reads 7.72%, numeric index 6.76%; native promise
queue changes cannot fix most of it. These samples guide work, not exact deltas.

## Shared iterator-result layout

The first ordinary result caches only its immutable shape. Later results allocate
a fresh Object and exact two-value array directly, avoiding two property-store
operations and the general growth capacity. Shapes already have runtime lifetime;
one cache entry holds no yielded values. Compact-disabled/shape-limit cases retain
the existing property definition fallback. Mutation, reflection, ordering, realm
prototype selection and delegated-result identity stay on ordinary object paths.

Ready runtime and warm units, medians of three `instructions:u` measurements,
CPUs 21–24, zero-iteration setup subtracted. Own release vs frozen main 7f7a0309
(SHA 3b5e5455b04111f5); “before” is the isolated merged source. G/iteration:

| Workload | Main | Before | Layout | QJS | V8 jitless | Isolated |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| app-generators | 1.412755 | 1.396328 | 1.343716 | 0.667563 | 0.452527 | -3.77% |
| app-async | 0.196916 | 0.195460 | 0.192839 | 0.429170 | 0.085237 | -1.34% |
| app-eventloop | 0.447791 | 0.425263 | 0.425264 | 0.894479 | 0.259836 | +0.00% |
| micro-calls | 0.058644 | 0.054567 | 0.054567 | 0.075944 | 0.037160 | +0.00% |

Zoo gate set: two fixed-work process counts, identical release profile. Runtime
compilation excluded, same workloads/iterations; counts include fixed process work.

| Zoo | Before G | Layout G | Isolated |
| --- | ---: | ---: | ---: |
| richards | 0.983795 | 0.983796 | +0.000% |
| deltablue | 1.301264 | 1.301271 | +0.001% |
| crypto | 0.903197 | 0.903092 | -0.012% |
| raytrace | 1.453785 | 1.453787 | +0.000% |
| navier-stokes | 1.944779 | 1.944795 | +0.001% |
| splay | 4.046143 | 4.047119 | +0.024% |

Runtime Wasm 1,578,553 -> 1,578,773 B; native text
8,634,368 -> 8,634,368 B; serialized image
12,324,384 -> 12,324,440 B. No unit code change.
Warm page instructions -0.01%; startup -0.01%. Peak RSS for generators was
25.55 -> 26.81 MiB in this shared-host run; no resident-memory win claimed.
Wall/cycle samples were not quiet-core measurements and are not speed evidence.

Correctness: three direct linked CLI regressions pass (iterator-result-shape,
generator-result-order, generator-sibling-yields), including descriptors, frozen
results, mutation/deletion, prototype setters and yield* identity. Both module
configurations are queued under the shared unit slots. Remaining: generator
scope lookup/state transfer and continuation allocation; native promise reactions
still allocate single-argument vectors. Runtime compilation is excluded throughout.
