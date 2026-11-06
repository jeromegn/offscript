# Preparation costs

Scope: fixed per-script preparation work, then TypeScript preparation. Emission
policy, native fallback contexts, validation goals and the unit format stay
unchanged. Base is d0adb959. Scratch measurements live in target/prep-wall/s3.

## Fixed runtime work

Direct oxc preparation now creates an empty data-placement module, sharing the
runtime's immutable canonical-name offsets. It no longer clones runtime types,
functions, globals, counters, or bodies just to emit data and fixed-ABI recipes.
Native compilation retains its full runtime view and fallback behavior.

The fixed script-entry Wasm bytes are shared across compiler threads through
one Arc<OnceLock<Vec<u8>>> per built runtime configuration. This removes repeat
encoding when a worker first sees a runtime whose entry was already prepared.
The existing runtime configuration cache owns its lifetime; no script data,
Store handles, or unbounded source cache is added. Concurrent first users can
still compute the template twice; only one immutable result is retained.

Release tier0_prepare, cached runtime, source-cold processes, CPU 12, median of
three, phase=total, both CLI and Bowser configurations. Measurement driver:
bench/tier0/prepare-measure.py --phases=total --details=none. Local perf requires
sudo -n -E; a wrapper under target supplies that without changing host settings.
The ordinary helper and probes otherwise run unchanged.

| Script | Baseline | Data-only view | Shared entry | QuickJS-NG |
| --- | ---: | ---: | ---: | ---: |
| dom-shim.js | 10.537M | 7.092M | 6.655M | 2.460M |
| scheduler.js | 9.845M | 6.446M | 6.017M | 5.139M |
| typescript.js | 2.4523G | 2.4471G | 2.4466G | 2.2508G |

CLI medians above; Bowser small-script medians differ by less than 0.06M.
The paired shared-entry run remeasured data-only at 7.087M / 6.453M / 2.4472G.
Thus about 3.8M fixed instructions are removed per small script. Template
sharing accounts for about 0.44M on a cold worker, not on subsequent compiles.
Wasm sizes are unchanged. No resident-memory reduction has been established:
the avoided allocation/copy traffic is clear, but process memory includes
preparation of the fixed runtime and allocator-retained pages.

Twenty small-script perf record windows corroborated runtime-module cloning
and destruction as the first target. The TypeScript profile also identifies
catalog source-position scanning, repeated name lookup/conversion and
allocation as remaining costs. Small scripts still exceed QuickJS-NG.

## Validation

Filtered oxc-,tier0- linked corpus: 134 cases per threshold before the new
source-position fixture; 10 inherited failures (the same four scripts per
optimization setting, plus two class-body-context register-leak reports).
A saved pre-session baseline reproduces all ten. Independent corpus: eight
inherited failures per threshold, matching the prior session. No new failures
from either fixed-cost change. Both thresholds are inf and 2.

Integrator Test262 directories: language/expressions/function,
language/expressions/arrow-function, language/expressions/class,
language/expressions/object, language/eval-code, language/statements/with.

## TypeScript: positions and direct name placement

ASCII/LF source-position spans count bytes and newlines in bulk; CR, CRLF and
Unicode keep the character-based fallback. Direct placement now keeps one
UTF-8 spelling -> canonical address cache per emission, avoiding native symbol
interning and its second UTF-16 string/index representation. Native placement
continues to use WasmTranslator::name_key. All caches die with the emission.

Paired release totals: TypeScript 2.4469G -> 2.2882G (-6.49%); base.js 1.1453G
-> 1.0930G (-4.57%); dom-shim 6.661M -> 6.344M. Both configurations agree.
Wasm sizes are unchanged. oxc-source-positions.js covers ASCII, astral text,
CR/LF/CRLF and U+2028/U+2029, reflection, and repeated calls through promotion.
It and oxc-preparation-names pass ordinary default/unoptimized execution.
The catalog's existing focused scope/UTF-16 test passes.

The static prefix now reuses the catalog's unique binding/reference spellings;
its borrowed set handles property keys and unusual string spellings. Only
those distinct keys are checked for overlap. Bulk BTreeSet construction keeps
exact UTF-16 ordering and lone surrogates. Release TypeScript 2.2881G ->
2.2533G (-1.52%); base.js 1.0926G -> 1.0713G (-1.95%). Wasm sizes unchanged.
