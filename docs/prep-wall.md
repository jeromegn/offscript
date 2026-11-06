# Preparation wall: bounded scratch and setup lifetimes

Branch `agent/prep-wall`, based on `3daa572e`. Current main (`3be10d8c`),
including requested `cdc7c22e`, is already an ancestor; merging main is a no-op.

## Change and cost

Placement previously allocated name, literal and layout address vectors for each
full body. Reuse those vectors within one placement request. Each vector drops
its allocation after a body if capacity exceeds 1024 entries. On 64-bit hosts,
at most 16 KiB of scratch capacity survives between bodies; nothing survives
placement. Large outliers remain temporary. Names, descriptors, ordering and
aliasing use the same placement logic; there is no format or runtime ABI change.

## Measurements

Five alternating before/after samples on CPU 12, one compiler thread, fresh
per-script caches and Stores, fixed runtimes cached. Tool:
`bench/tier0/prepare-measure.py --events instructions:u,cycles:u,page-faults`.
Sources: YouTube base/dom-shim and `bench/large/typescript.js` under the agent
benchmark directory. Receipts: `target/prep-wall/s12/operands/results.json`.
Probes: `s12/baseline-probe` (3daa572e) and `s12/operands-probe` (scratch only).

These use the required wrapper's standard **test262 profile**, which leaves
JAWSM unoptimized. They are not comparable to the preceding release receipts.
The wrapper rejects both release/profile overrides. No build or test from this
lane overlaps the samples; the host is shared and not demonstrably quiet.

Direct setup, before -> after; least / median; instructions and cycles in millions:

| Source/config | M instructions | M cycles | Page faults |
| --- | --- | --- | --- |
| base/cli | 128.495/128.525 -> 127.688/127.711 | 87.234/129.447 -> 78.358/120.719 | 3798/3798 -> 3797/3799 |
| base/bowser | 128.517/128.556 -> 127.676/127.720 | 90.810/119.486 -> 119.681/125.711 | 3791/3801 -> 3800/3802 |
| typescript/cli | 202.281/202.293 -> 201.574/201.628 | 241.972/261.469 -> 189.607/210.310 | 6329/6330 -> 6330/6331 |
| typescript/bowser | 202.265/202.331 -> 201.620/201.639 | 174.842/242.955 -> 233.110/261.872 | 6329/6332 -> 6332/6332 |
| dom-shim/cli | 0.762/0.765 -> 0.760/0.763 | 0.667/0.699 -> 0.645/0.691 | 10/13 -> 12/14 |
| dom-shim/bowser | 0.761/0.764 -> 0.761/0.762 | 0.682/0.751 -> 0.531/0.661 | 8/13 -> 16/17 |

Setup median instructions fall 0.63–0.65% for base and 0.33–0.34% for TypeScript.
Whole preparation median instructions fall 0.04–0.07% on those sources.
Cycles vary in direction with large spreads; no consistent cycle improvement
is established. Page faults are essentially unchanged. RSS was not measured;
reduced allocation traffic does not establish lower resident memory.

## Release finished setup storage

After their last use, drop the leaf-sharing table, old body-map buckets and
unreachable initializers, contextual-layout cache references, span index and
creation-recipe index. Live bodies and shared context Arcs retain their existing
owners. These request-local maps no longer overlap final bytecode placement.
Once descriptor IDs are final, reserve precisely for helper holes and the root
instead of doubling the indexed body vector for a few extra slots. Each slot
remains 16 bytes on this host; this changes capacity, not the representation.

Receipt: `target/prep-wall/s12/lifetimes/results.json`, comparing scratch-only
`s12/operands-probe` against `s12/lifetimes-probe`, with the same five-sample
protocol/profile above. Direct setup, least / median:

| Source/config | M instructions | M cycles | Page faults |
| --- | --- | --- | --- |
| base/cli | 127.692/127.728 -> 127.581/127.594 | 77.063/90.482 -> 79.185/83.152 | 3799/3801 -> 3364/3364 |
| base/bowser | 127.693/127.702 -> 127.552/127.572 | 74.571/106.985 -> 74.501/82.387 | 3790/3801 -> 3364/3367 |
| typescript/cli | 201.570/201.608 -> 201.462/201.523 | 110.813/131.330 -> 111.751/120.738 | 6328/6332 -> 5850/5851 |
| typescript/bowser | 201.591/201.665 -> 201.469/201.511 | 126.789/131.780 -> 129.149/131.402 | 6330/6331 -> 5848/5851 |
| dom-shim/cli | 0.761/0.764 -> 0.762/0.764 | 0.408/0.419 -> 0.397/0.411 | 11/16 -> 8/11 |
| dom-shim/bowser | 0.762/0.763 -> 0.762/0.763 | 0.400/0.430 -> 0.418/0.426 | 12/17 -> 10/12 |

Setup median faults fall 11.4–11.5% on base and 7.6% on TypeScript. Whole
preparation median faults fall about 2.1% and 1.0–1.1%, respectively. Small-script
setup faults fall by five; its instruction change is under 0.1%. Setup median
instructions fall 0.10% on base and 0.04–0.08% on TypeScript. Setup cycle medians
improve in this run, but least values and whole-preparation cycles remain mixed;
there is no reliable whole-preparation cycle claim. No RSS measurement.

## Validation and handoff

Both experiments preserve Wasm byte length and native text length for every
source/configuration. Host-probe text grows by 2104 bytes across both changes
(under 0.004%); ELF data+BSS is effectively unchanged.
`scripts/agents.py check --path .` passes.

Both changes: five focused `tier0::direct::tests` pass, including packed/segmented output,
nonzero descriptor bases (37), literal-leaf sharing and promotion.
The threshold-2 corpus passes in both compiler configurations, filtered to
`tier0-lexical`, `tier0-direct-preparation`, `tier0-named-site-closures`,
`tier0-direct-class-evaluation`, `tier0-direct-tagged-templates` and
`tier0-direct-regexp-literals`. The same six-case independently linked corpus
passes in both configurations at inf, including the no-native-compilation check.

Integrator Test262 directories: `language/statements/block`,
`language/expressions/function`, `language/expressions/class`,
`language/literals/string`. No checkpoint gate or Test262 run in this lane.
Remaining costs include per-body symbolic storage, name conversion/lookups,
and copying code into packed unit data. Next: release-profile lane-check,
including measurements and independent-unit inf coverage.
