# Tiered ES modules: Speedometer census (2026-11-23)

The census used Ferroscript f620f002 and Bowser base9. The released 32-suite
run supplies the first scored iteration denominator. Two additional base9
runs bracketed suite preparation and scored steps. The first collected page
PMU counters and inherited instruction samples. The second collected CPU
samples and a Wasmtime symbol map through five iterations. Module paths came
from the engine's compile diagnostics and compiler workers were matched by PID,
request size and order. Both diagnostic runs used FERROSCRIPT_DIRECT_CALL_STATS.
A separate five-iteration run instrumented module functions at body entry in
the loopback mirror. It recorded the first eight plain parameters and completed
all 170 expected steps. This was a source-level adaptation of the parameter
census. It covers eager native modules, which the original bytecode probe
cannot observe. The diagnostic changes were confined to the benchmark harness.

## First visit

Scored totals in G instructions are from the released run. Load work is from
the diagnostic run in the table's order. Module compile G columns are samples
weighted by their PMU period. The page-thread column includes module linking
and cache administration. Execution during load also includes browser and
harness work, estimated by subtracting the page module column from all page
instructions. A zero compile column in the complex DOM rows indicates module
text reused from its ordinary-DOM counterpart. The shared TodoMVC CSS modules
are part of the Web Components measurements. Speedometer has 11 named scored
module suites on this list, with the CSS code contributing to those suites.

| Suite | Scored G | Load page G | Page module+link G | Frontend G | Compiler process G | Functions called / total | Never-called function source bytes |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| TodoMVC-WebComponents | 0.695 | 0.163 | 0.020 | 0.454 | 2.000 | 62 / 91 | 17.0% |
| TodoMVC-WebComponents-Complex-DOM | 0.892 | 0.760 | 0.012 | 0 | 0 | 62 / 91 | 17.0% |
| TodoMVC-Angular | 1.290 | 0.496 | 0.052 | 4.534 | 31.906 | 1,581 / 2,729 | 13.9% |
| TodoMVC-Angular-Complex-DOM | 1.309 | 0.746 | 0.018 | 0 | 0 | 1,581 / 2,729 | 13.9% |
| TodoMVC-Lit | 0.506 | 0.192 | 0.008 | 0.380 | 3.452 | 144 / 216 | 16.7% |
| TodoMVC-Lit-Complex-DOM | 0.556 | 0.667 | 0.002 | 0 | 0 | 147 / 216 | 14.5% |
| NewsSite-Nuxt | 2.473 | 2.487 | 0.060 | 3.848 | 32.258 | 805 / 1,409 | 25.0% |
| Editor-CodeMirror | 0.866 | 1.262 | 0.102 | 6.048 | 42.672 | 1,000 / 2,386 | 52.6% |
| Editor-TipTap | 3.282 | 0.694 | 0.062 | 4.552 | 30.898 | 740 / 1,878 | 56.6% |
| Charts-observable-plot | 2.060 | 0.695 | 0.052 | 4.156 | 31.070 | 515 / 1,990 | 60.1% |
| Charts-chartjs | 4.198 | 0.535 | 0.040 | 3.296 | 23.212 | 689 / 1,384 | 45.2% |
| **Total** | **18.127** | **8.697** | **0.428** | **27.268** | **197.468** | **7,326 / 15,119** | |

The compiler processes reported 33.08 CPU seconds for native work. Frontend
and page-module samples in the second run attributed about 4.4 and 0.11 CPU
seconds respectively to those load windows. Page load totaled 1.06 CPU
seconds and first scored steps totaled 1.55 CPU seconds in the first run.
No native module compilation was observed during the first scored steps.
Plot recorded a small tier-0 frontend sample during a scored step, outside
its module compile.

The matched classic control was TodoMVC-React. Its 150 KB classic bundle
is in the same size range as target bundles such as Chart.js and Angular's
234 KB main module. With the existing tiered policy React used 0.256 G
page instructions during load and 3.256 G during scoring in the diagnostic
run. It had no full native compiler callback during load. React can also
defer its top level. Stage 2 retains the native module wrapper.

The historical classic sizing data show cold-minus-warm compilation proxies
dropping 46.2% on acorn and 4.1% on app-vdom, with warm execution instructions
rising 35% and 46%. Source spans of never-called functions account for 42%
of the module compile-weighted body bytes here. That is a proxy and overlapping
nested spans count more than once. For an illustrative 10% reduction of the
224.7 G measured compile work, charging a 46% penalty on all 26.4 G of
first-visit execution and browser work leaves 10.3 G net, or 57% of the scored
denominator. At a 4.1% compile reduction that pessimistic execution penalty
can erase the win. The 5% hurdle requires a 5.8% compile reduction under the
same assumptions. This estimates instructions across threads, including work
before scoring. It does not predict a 57% change in the benchmark's score.

## Steady state

Join native i4/i5 instruction samples to module Wasm names and original source
spans, and then to the parameter census. This finds 102 matched native bodies
with at least two samples (8 M instructions). They have 373 generic dispatch
instructions remaining in their Wasm, including retained fallback sites, and
32 sampled formal positions that received only Numbers. These are opportunity
counts. Call sites will need same-unit targets and admissible protocols. The
numeric lowering still applies its profitability checks. Name/span matching
misses some compiler-generated bodies and some methods. The wider call census
finds 668 numeric-only positions across 2,800 functions called at least 100
times. The measurements do not assign a steady-state performance delta.

The earlier audit named d3-dsv's token as a hot function on the two chart
suites. Its mutable module binding accesses already use module-specific
helpers. A generic scope path for a promoted body has to be checked against
this eager baseline. The historical classic controls show feedback gains
concentrated in Perf-Dashboard (7.6% fewer instructions with numeric
parameters) and React-Stockcharts-SVG (2.1% fewer with call targets), with
geometric mean essentially unchanged.

The stop condition does not apply. The measured compile volume and confirmed
feedback candidates justify testing stage 2.
