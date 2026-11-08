# Small-script lane: arguments alias repair

Baseline `b5cd9b66`, after `git merge test262/trunk` (already up to date).
This session repairs the `51828d27` gate regression. The first-execution
1.2x QuickJS-NG target remains unmet; no new speed or RSS win is claimed.

## Cause and fix

Oxc can represent Annex B’s root var copy for a block/switch function named
`arguments` as a function symbol. The catalog recognized only variable
symbols as aliases of implicit arguments. It therefore missed references,
including captures, to the arguments object. This invalidated the bytecode
unused-arguments shortcut and omitted mapped-arguments setup in native code.

The catalog now also recognizes root function symbols as aliases when the
implicit binding exists and the symbol is not a parameter. Lexical/parameter
shadowing remains explicit. Both emitters consume the corrected existing facts;
the bytecode proof oracle remains enabled in tests. The small function bodies
reproduce the issue without cold-child summaries.

The new regression covers object identity, mapped mutation, captures, block/
switch/nested declarations, lexical and var shadows, body functions and
non-simple parameters. The alias shape causes the reported catalog-proof
panics and throws in the matched non-test baseline; the fixed harness and Q pass.

The fix changes a flag mask in the existing arguments-reference walk. It
adds no scan, allocation, copy, map, wrapper, cache or retained state. Necessary
arguments objects/mapping now materialize for the affected observable uses.
Runtime WAT and serialized unit layout are unchanged; no cache identity bump.

## Matched persistent-realm comparison

Baseline/fixed probes differ only in this catalog correction. Both use
opt-level 3, package `"*"` and `jawsm` opt-level 3, thin LTO, debug assertions
off, features `http-quickjs,test262-cache`; built with `scripts/agent-cargo.sh`.
Same inert DOM/timer setup and regex warmup, three compile-only warmups,
no timed I/O or instrumentation. Two alternating rounds (7 + 9 batches) of 64
scripts; CPU 15 under its host measurement lock. Clock samples varied between
rounds, so the table pools all 16 batches and makes no causal latency claim.
Medians in microseconds; B=baseline, C=fixed, Q=QuickJS-NG. First execution
is measured separately from preparation.

| Source | Bytes | Prepare C/Q | Steady prepare+run C/Q | First prepare+run B/C/Q | First execution B/C/Q |
| --- | ---: | ---: | ---: | ---: | ---: |
| print(0) | 10 | 8.28/0.79 | 9.08/1.19 | 17.34/17.32/4.15 | 8.08/8.21/3.28 |
| synthetic 2 KiB | 1,997 | 65.63/29.33 | 79.02/31.19 | 102.53/100.02/32.02 | 35.14/35.37/4.00 |
| synthetic 4.7 KiB | 4,727 | 127.91/67.57 | 152.44/71.56 | 172.76/178.91/80.84 | 48.24/49.63/13.05 |
| inline1.js | 116,974 | 957.65/1670.51 | 1063.07/1666.44 | 1094.73/1127.77/1749.52 | 141.98/139.59/83.25 |
| spf.js | 38,482 | 1424.33/2122.71 | 1589.37/2184.64 | 2234.34/2229.08/2186.06 | 818.13/792.99/125.37 |
| scheduler.js | 8,197 | 248.04/370.95 | 325.80/394.37 | 750.72/776.88/450.90 | 492.98/506.16/47.65 |
| network.js | 14,351 | 534.70/736.59 | 629.40/736.89 | 1143.91/1153.88/799.81 | 580.33/626.48/72.82 |
| inline0 context slice | 2,082 | 36.15/23.15 | 42.17/24.87 | 60.18/65.34/25.86 | 20.92/20.57/3.24 |
| inline0 window slice | 101 | 11.13/1.72 | 12.22/1.97 | 23.36/22.71/2.54 | 9.79/10.07/0.75 |

Scheduler first prepare+run is 1.72x Q; network 1.44x. SPF is 1.02x,
inline1 0.64x. First-execution-only costs remain much higher than Q.
Clock differences between B/C are not claimed as wins. Five interleaved cold
counter pairs, using `bench/tier0/prepare-measure.py` with perf control windows:

| Source | Prepare instructions B/C | First execution instructions B/C | First execution faults B/C |
| --- | ---: | ---: | ---: |
| scheduler.js | 2,620,009 / 2,623,821 | 3,903,661 / 3,904,016 | 16 / 16 |
| network.js | 5,170,684 / 5,173,932 | 6,749,007 / 6,747,584 | 13 / 13 |
| spf.js | 14,894,998 / 14,891,531 | 8,324,460 / 8,323,755 | 30 / 29 |

Preparation instructions stay within 0.15%; first execution within 0.03%.
Linear-memory before/after ranges match B/C for all nine fixtures in all three
modes. Comparison executable section sizes are identical: 52,835,295 text,
815,152 data, 2,143,624 BSS bytes. No resident-memory saving is claimed.

## Checks

- Original binary: both reported files plus the new regression fail in both
  compiler settings: six catalog-proof panics. Final focused threshold-2 run:
  six cases, 30 native compilations, zero failures.
- Non-test matched baseline throws on the new regression; fixed probe and Q pass.
- Full independent corpus at inf: 1,074 cases, zero regressions, no unchanged
  off failures. Both compiler settings; asserts no below-threshold native work.
- Encode-checked full tier0 corpus at 2: 1,074 cases, 14,889 interpreter
  entries, 5,291 native compilations, zero failures; both compiler settings.
- Ordinary module regression, default/unoptimized: 2/2 pass.
- Test262 at inf, `annexB/language/function-code` and
  `language/arguments-object`: 619/619 pass with optional passes off, then
  619/619 with passes on.
- `scripts/agents.py check --path .`: passes.

Full corpora were rerun only because the integrator explicitly requested them
for this regression. No checkpoint gate, full Test262 or protected files changed.

Raw evidence: `target/catalog-fix/{repro-existing,release-baseline-regression,
release-ferro-final,corpus-2,independent-inf,js-regression,test262-unoptimized,
test262-optimized}.log`, `compare-combined.json`, `compare/fixtures.json`,
`counters.json`; builds in `build-baseline.log`, `build-fixed-final.log`,
`build-cli-final.log`.

Next: resume profiling first execution of real scripts. The previous evidence
points to regex compilation/matching and allocation in network, and rebuilding
scope/catalog data plus eight host emission requests in scheduler. Keep the
persistent-realm harness and isolate those costs before adding caches.
