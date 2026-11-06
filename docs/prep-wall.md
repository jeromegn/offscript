# Preparation costs

Scope: fixed per-script costs, then TypeScript preparation. Base: d0adb959.
Emission policy, deferred native contexts, validation goals, unit format and
cache identity are unchanged. Scratch receipts: target/prep-wall/s3/.

## Fixed runtime work

Direct oxc preparation creates an empty data-placement module, sharing the
runtime's immutable canonical-name offsets. It no longer clones runtime types,
functions, globals, counters or bodies to emit data and fixed-ABI recipes.
Native compilation retains its full runtime view and fallback behavior.

Fixed script-entry Wasm bytes now share one Arc<OnceLock<Vec<u8>>> per built
runtime configuration across compiler threads. Its lifetime is the existing
runtime cache's. No script data or Store handles enter this cache. Concurrent
first users may still compute twice; only one immutable result is retained.
The saving applies to cold workers, not subsequent compiles on the same worker.

## TypeScript work

ASCII/LF source-position spans count bytes and newlines in bulk. CR, CRLF and
Unicode keep the character-based fallback. Position sort records now use u32
catalog indices: generated code confirms their stride shrinks from 16 to 12
bytes. This reduces scratch allocation and sort copies by 25% on this host.
The body-placement index uses sized foldhash storage, reserved by actual body
count so deferred bodies do not over-reserve it. Both die after placement.

Direct placement keeps one UTF-8 spelling -> canonical address cache per
emission. It avoids native symbol interning and its second UTF-16 string/index
representation. Native placement still calls WasmTranslator::name_key.

The static prefix reuses the catalog's unique binding/reference spellings.
Its borrowed set handles property keys and unusual strings; only distinct
keys are checked for overlap. Bulk BTreeSet construction preserves exact
UTF-16 ordering, lone surrogates and canonical addresses.

## Measurements

Release tier0_prepare built with scripts/agent-cargo.sh rustc --release
--example tier0_prepare. Cached runtime, source-cold processes, CPU 12,
median of three, phase=total; CLI and Bowser configurations. Driver:
bench/tier0/prepare-measure.py --phases=total --details=none.
Local perf needs sudo -n -E; a scratch wrapper supplies it without changing
host settings. Measurements use unchanged probes and driver.

| Step, CLI instructions | TypeScript | base.js | dom-shim | scheduler |
| --- | ---: | ---: | ---: | ---: |
| Baseline | 2.4523G | — | 10.537M | 9.845M |
| Data-only runtime view | 2.4471G | — | 7.092M | 6.446M |
| Shared entry | 2.4466G | 1.1453G* | 6.655M | 6.017M |
| Bulk positions/direct names | 2.2882G | 1.0930G | 6.344M | — |
| Reuse static catalog names | 2.2533G | 1.0713G | 6.327M | — |
| Compact sort/body index | 2.2465G | 1.0701G | 6.257M | 5.598M |
| QuickJS-NG compile-only | 2.2508G | 1.5879G | 2.460M | 5.139M |

*base's shared-entry row is the next paired run's reference. Each win is paired
with its immediate reference; instruction variation is small. Final Bowser:
2.2465G / 1.0701G / 6.267M / 5.602M. TypeScript is 8.39% below the session
baseline and narrowly (0.19%) below QuickJS. Small-script costs remain above
QuickJS: dom-shim is 40.6% below baseline, scheduler 43.1% below baseline.
Wall times were noisy and do not establish wall-time parity with QuickJS.

Wasm sizes are unchanged throughout: TypeScript 4,853,540, base 1,983,374,
dom-shim 13,595, scheduler 12,940 bytes; entry native text remains 4,096 bytes.
Probe executable .text grows by 1,520 bytes (file grows by 3,528 bytes).

Allocation/copy traffic improves, but resident memory does not. Two repeated
whole-process TypeScript peak-RSS samples were 208.4–209.3 MiB before versus
212.5–212.7 MiB after. This includes fixed runtime preparation, live frontend
data, bulk-prefix temporary storage and allocator-retained capacity; it is
not an isolated live-data measurement. Do not claim a resident-memory saving.

Twenty small-script perf record windows identified runtime cloning/destruction.
The final TypeScript profile still has copies/allocation, parsing, semantics,
Arguments emission walks, source hashing and catalog construction near its top.
A final dom-shim phase sample: frontend 5.786M, direct preparation 2.548M,
direct setup 2.490M, link 0.547M instructions. The remaining budget is mostly
script frontend/setup work, rather than cloning runtime metadata.

## Validation and next step

Final filtered oxc-,tier0- linked and independent corpora ran at inf and 2,
136 cases per selection, both optimization variants inside each corpus.
Linked: the same ten inherited failures (four scripts per setting plus two
class-body-context register-leak reports). A saved pre-session baseline
reproduces all ten. Independent: the same eight inherited failures. No new
failures. Threshold-inf independent mode retains its no-native assertion.

oxc-source-positions.js covers ASCII, astral text, CR/LF/CRLF, U+2028/U+2029,
reflection and repeated calls through promotion. Its .gitattributes rule keeps
intentional mixed terminators intact. It and oxc-preparation-names pass ordinary
default/unoptimized execution (four cases). The focused catalog scope/UTF-16
test passes. git diff --check and scripts/agents.py check --path . pass.

Integrator Test262 selections: language/expressions/function,
language/expressions/arrow-function, language/expressions/class,
language/expressions/object, language/eval-code, language/statements/with.

Next: integrator lane-check, including independent linking, encode checking,
Zoo and the full YouTube preparation comparison. TypeScript's lead is narrow;
small scripts still need further work. Coordinate emission walks with lane-emit
and deferred native context allocation with prep-no-boa. No checkpoint gates
were run here. Pre-existing Cargo.lock ordering change is left uncommitted.
