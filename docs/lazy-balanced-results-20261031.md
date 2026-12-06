# Balanced lazy compilation results, 2026-10-31

The final candidate substantially improves first-use cost for large code while retaining warm-cache tradeoffs. With the common runtime ready, base completion falls from24.503s eager to13.727s defaultFull lazy (44.0% lower), with peakRSS1019.70→399.51MiB (60.8% lower). Opt-in quick bootstrap completes12.686s (48.2% lower),409.01MiB. With all application caches empty, completion is28.140/17.296/16.235s and peaks1022.42/406.72/394.21MiB. This is a balanced cold/warm result, not warm domination or a universal engine win.

Full bootstrap remains default. Quick bootstrap is explicit `OFFSCRIPT_LAZY_BOOTSTRAP_TIER=quick`; neither tier nor runtime source was changed after measurement. Deferred bodies remain quick at selected common64KiB. All final96cold,84learned and24width trials passed, with every repetition retained. Targeted32/128-key instruction costs5.22%/7.62% remain documented follow-up costs of the opt-in lazy mode.

The integrator accepted this cold/warm tradeoff after the unchanged merge queue passed at `370f1e85f60cf06d72f8b87d57e3c6fd0a1b8a3c`:225 Rust tests,480 JavaScript cases,559 sampled and22,946 targeted conformance variants, and34 release performance comparisons on the first attempt. Limits remained3% instructions,5% score,15% compilation time and2% output size; no waivers or protected-path exceptions were used. Separately, forced-lazy22,946 statuses exactly matched both preserved baselines, and two new-process replays proved140 native hits with zero compiler attempts. The integrated release binary is byte-identical to the measured candidate. All1,328 original work-in-progress files were rechecked unchanged after integration. The default engine remains eager; this acceptance does not claim that lazy mode wins every workload or metric.

## First-use results

A means no application runtime/source/native artifacts. B means only exact hash-attested common-runtime seedfiles, no target/warm-script units. Source/binary hash preflight warms OS pages; no OS flush or physical cold-disk claim. All compilation/native publication/execution/teardown is included. Stock QJS executes source fresh in both labels, without a separately prepared artifact.

Cells are three-trial medians; done shows all three-sample spread as min–max. Times below are seconds; peak is normal process HWM, not live heap. Full per-trial CPU, instructions, all milestones and disk files are retained, rather than selecting the favorable entry milestone.

### base

| State | Mode | First JS | First result | Verified | Done [min–max] | Exit | CPU | Instructions G | Peak MiB |
| --- | --- | ---: | ---: | ---: | --- | ---: | ---: | ---: | ---: |
| A | eager | 27.643 | 28.140 | — | 28.140 [28.099–28.174] | 28.213 | 28.057 | 305.384 | 1022.42 |
| A | lazy defaultFull | 11.490 | 17.296 | — | 17.296 [17.274–17.312] | 17.334 | 17.222 | 204.423 | 406.72 |
| A | lazy opt-inQuick | 10.472 | 16.235 | — | 16.235 [16.223–16.244] | 16.270 | 16.177 | 193.262 | 394.21 |
| A | QJS source | 0.142 | 0.146 | — | 0.146 [0.146–0.146] | 0.161 | 0.155 | 1.910 | 34.95 |
| B | eager | 23.938 | 24.503 | — | 24.503 [24.449–24.606] | 24.614 | 24.476 | 262.536 | 1019.70 |
| B | lazy defaultFull | 7.921 | 13.727 | — | 13.727 [13.710–13.730] | 13.762 | 13.681 | 161.613 | 399.51 |
| B | lazy opt-inQuick | 6.899 | 12.686 | — | 12.686 [12.639–12.691] | 12.722 | 12.645 | 150.448 | 409.01 |
| B | QJS source | 0.142 | 0.146 | — | 0.146 [0.146–0.147] | 0.161 | 0.155 | 1.910 | 34.86 |

### acorn-jquery

| State | Mode | First JS | First result | Verified | Done [min–max] | Exit | CPU | Instructions G | Peak MiB |
| --- | --- | ---: | ---: | ---: | --- | ---: | ---: | ---: | ---: |
| A | eager | 4.176 | 4.598 | 4.847 | 5.845 [5.828–5.850] | 5.916 | 5.875 | 75.445 | 521.56 |
| A | lazy defaultFull | 3.745 | 4.539 | 4.774 | 5.776 [5.761–5.777] | 5.846 | 5.807 | 74.855 | 504.48 |
| A | lazy opt-inQuick | 3.734 | 4.530 | 4.766 | 5.768 [5.739–5.768] | 5.835 | 5.796 | 74.800 | 503.48 |
| A | QJS source | 0.010 | 0.317 | 0.462 | 1.550 [1.549–1.553] | 1.690 | 1.677 | 21.144 | 152.74 |
| B | eager | 0.614 | 1.026 | 1.273 | 2.265 [2.254–2.268] | 2.333 | 2.314 | 32.605 | 494.38 |
| B | lazy defaultFull | 0.187 | 0.945 | 1.173 | 2.163 [2.157–2.172] | 2.230 | 2.213 | 32.009 | 494.28 |
| B | lazy opt-inQuick | 0.185 | 0.945 | 1.173 | 2.161 [2.158–2.169] | 2.227 | 2.211 | 31.953 | 494.98 |
| B | QJS source | 0.010 | 0.316 | 0.461 | 1.550 [1.536–1.551] | 1.691 | 1.679 | 21.144 | 152.82 |

The unused control shows about3.6s fixed runtime compilation in stateA; this is not a target-program win. Network stateB done is355.54/341.17/338.14ms eager/Full/Quick versus2.27ms sourceQJS. Earlier firstJS202.99/83.27/79.43ms does not imply the same completion gain. ColdQJS remains much faster and smaller. Acorn cold gains are modest because it executes all361 deferred functions and substantial repeated parsing. Quick is not uniformly a memory/code-size improvement over Full; runtime-ready base peaks overlap and its logical cache is slightly larger.

## Learned-cache results

Same-window fresh processes, fully populated native caches. Every lazy visit proves expected0/1/12/3 native hits and zero compiler attempts; eager proves native mapping without frontend compilation. Known QJS bytecode loads prove zero top-level source compiles. Times below are milliseconds and done again includes the three-sample min–max spread.

### base

| Mode | First JS | First result | Verified | Done/later [min–max] | Exit | CPU | Instructions M | Peak MiB |
| --- | ---: | ---: | ---: | --- | ---: | ---: | ---: | ---: |
| eager | 16.486 | 28.858 | — | 28.875 [28.426–38.245] | 44.193 | 38.863 | 286.008 | 60.621 |
| lazy defaultFull | 13.343 | 32.758 | — | 32.773 [32.674–33.178] | 50.105 | 44.580 | 305.703 | 60.281 |
| lazy opt-inQuick | 13.363 | 32.797 | — | 32.797 [32.666–32.870] | 50.048 | 44.528 | 305.591 | 62.359 |
| QJS source | 141.681 | 145.427 | — | 145.436 [145.232–146.018] | 160.539 | 154.373 | 1909.477 | 34.926 |
| QJS helper source | 141.005 | 144.989 | — | 145.000 [144.071–145.049] | 160.193 | 154.001 | 1909.398 | 34.953 |
| QJS known bytecode | 18.865 | 23.697 | — | 23.706 [23.456–23.853] | 37.200 | 31.746 | 180.941 | 26.312 |

### acorn-jquery

| Mode | First JS | First result | Verified | Done/later [min–max] | Exit | CPU | Instructions M | Peak MiB |
| --- | ---: | ---: | ---: | --- | ---: | ---: | ---: | ---: |
| eager | 6.800 | 259.388 | 488.000 | 1471.043 [1470.940–1473.856] | 1530.063 | 1517.344 | 22999.836 | 438.672 |
| lazy defaultFull | 6.533 | 263.994 | 492.445 | 1478.347 [1478.284–1478.444] | 1538.321 | 1525.339 | 23211.821 | 439.055 |
| lazy opt-inQuick | 6.703 | 263.512 | 490.588 | 1487.665 [1478.580–1487.950] | 1547.725 | 1534.687 | 23211.839 | 439.207 |
| QJS source | 9.609 | 317.363 | 464.329 | 1550.337 [1545.494–1556.126] | 1692.944 | 1680.611 | 21152.321 | 152.602 |
| QJS helper source | 9.828 | 318.689 | 463.394 | 1554.103 [1553.940–1559.524] | 1697.779 | 1685.484 | 21156.739 | 152.762 |
| QJS known bytecode | 2.387 | 297.318 | 444.974 | 1585.459 [1570.511–1597.276] | 1729.567 | 1717.838 | 21188.464 | 151.926 |

New eager instructions versus old95 are effectively flat (+0.094% base,−0.020% Acorn). Learned defaultFull lazy remains+6.89% base/+0.922% Acorn versus same eager. It reaches base firstJS earlier than eager/cachedQJS, but cachedQJS finishes base earlier. Offscript completes sustained Acorn sooner in this sample, while QJS verifies the first AST sooner and uses much less memory/instructions. Acorn later-three-parse-plus-check internal medians are983/986/995/1086/1091/1138ms in the table order. Full and Quick bootstrap show no material instruction difference on warm work.

## Width, memory and preparation

The final16/64/256 screen used unchanged sources and3 trials, all purehits: base done35.699/32.846/34.393ms (eager28.800); Acorn1488.368/1477.195/1473.495ms.64 is retained for the final comparison: best base warm, while256 gains only~0.25% Acorn done/~0.012% instructions and sharply increases base overcompilation. This is not a universal width optimum.

| Base lazy width | Loaded deferred modules | Included functions | Batch source bytes | Native body artifact bytes |
| ---: | ---: | ---: | ---: | ---: |
| 16KiB | 31 | 3679 | 522082 | 14441936 |
| 64KiB | 12 | 5306 | 792451 | 20923920 |
| 256KiB | 6 | 10102 | 1574405 | 37375928 |

Included functions contain uncalled neighbors, not just actual calls. Acorn includes all361 functions/183105bytes at each width. Native artifacts include serialized metadata, not only executable text. Logical base cache contents are145.01MiB eager/56.72MiB Full/57.39MiB Quick; aliases/runtime files mean these are not unique physical writes or resident memory. Higher/lower code bytes alone do not establish HWM improvement.

Known QJS bytecode is a separate artifact-distribution policy: complete controller SHA checks occur outside per-process clocks, then the loader does not reopen source. It is not automatic source-keyed invalidation equivalent to Offscript. Base artifact9,632,521bytes/Acorn1,092,248bytes retain source/debug. Three-repeat normal preparation includes compile-only serialization/fsync/cleanup: base196.35ms [183.63–202.75],1.895056G instructions,43.89MiB; Acorn28.44ms [26.65–36.60],131.527750M,7.35MiB. These are exec-boundary→chain-exit wrapper-inclusive observations; controller planning/sealing costs are separate. Preparation is not silently charged to another row or used for a universal break-even claim.

Acorn retains its first AST during later parsing on every engine; this bounded retention contributes to peaks and is not a runtime leak. Its structural/token checksum omits location objects/comment text. The common v3 browser fixture is normalized/audited, but network/base are inert initialization/capability programs, not real browser/network/layout work.

## Reproduction and complete evidence

Frozen release9ef884f11cc8db1472227d30c2877ec60f49fc9c SHA6a25305093491fa8d29c6b8cd1000db85a6d3c068b64d4e9d4330b827fecead9; unchanged v3 input951f2cfec95f96ec90fa5d9babc716248a980426422d33150d9761aaf5f97c9e. Standard unpatched QuickJS-ng0.16.2 fdad0838, corrected classic helperd649716e. Release builds, source/core/compiler/flags, function/fixture/flush proofs and exact argv/cwd are pinned in plans. CPU9/controller0,4GiB/no swap,TIMINGS0, no OS cache flush. Source/artifact hash preflight warms pages. Marker receipts are upper bounds with intervals; chain exit includes common helper teardown.

Evidence root `/data/ferro-agents/lazy-advantage-20261031/`:

- `milestones/cold-main-9ef-final64/{REPORT.md,summary.json,trials.csv,results.json,plan.json,runtime-seeds.json,sha256.json}`: all96 samples, all three values/ranges, every firstJS/host/library/firstresult/verified/later/done/exit clock, CPU/instructions/cycles/RSS/disk and strict source-cold membership/native-miss proof. Controllerc66088ed/SHA65e0e58e.
- `milestones/warm-main-9ef-seven/{REPORT.md,summary.json,results.json,plan.json,sha256.json}`: all84 same-window learned samples and seven configurations. Controller frozen6c19b4c.
- `milestones/warm-width-9ef-final/{REPORT.md,summary.json,artifact-body-census.json,results.json,sha256.json}`: all24 width samples and actual artifact SHA/byte/body counts.
- `qjs-classic-preparation/normal-8f49-r1/REPORT.md`: normal3-repeat preparation and outside-clock controller costs.
- `milestones/runtime-name-targeted-{first,spread}/`: original and repaired targeted costs, all samples and residual5–8%. Prior incomplete16/256 guard cohorts and v2 fixture qualification remain immutable.

All normal/cold/width processes are terminal. The result supports a substantial large-code cold benefit with explicit warm, memory, code-size and cache-policy tradeoffs. Default tiers were preserved. Integration validation is recorded above; these measurements do not establish universal lazy/QJS superiority.
