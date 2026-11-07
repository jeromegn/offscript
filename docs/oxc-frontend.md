# Oxc frontend lane

Branch: `agent/oxc-frontend`; nothing pushed. Session starts with merge
`640380b1` of `test262/trunk` (`9366f408`). Its fused relocation encoder wins
conflict resolution: preserve packed kinds and five-byte padded section lengths,
without a second encoding pass or an encoded-payload move.

## Deliverable

Tiered Function, GeneratorFunction, AsyncFunction and AsyncGeneratorFunction
constructors now use the existing Oxc data-preparation/placement frontend.
They no longer build Boa native shells, restore shell positions/binding
summaries, materialize Boa scopes, select compatibility AST bodies, or lower a
native unit. Separate parameter/body validation remains in place.

The synthesized expression stays anonymous for binding and promotion purposes.
Source descriptors use the required displayed `anonymous` insertion, with
UTF-16 ranges adjusted once during descriptor emission. Original source and
promotion ranges remain unchanged. Original and displayed source registrations
belong to the dynamic unit's existing source lifetime; no new cache is added.
Constructor roots use the shared data entry, including active-root bookkeeping
and namespace/source release. Positive/infinite policies retain bytecode;
threshold zero keeps the existing eager Oxc frontend. The frontend cache tag is
`oxc-tiered-constructors-v4`.

The direct setup borrows synthesized source and canonical names. It needs the
compact runtime name table, rather than the native compiler's complete IR view.
It keeps child recipes, private/lexical context, suspension, and native helper
fallbacks in the existing direct-preparation representation. Required isolated
parameter/body parses and the two source representations remain costs.

## Validation

- Library after restoring the decoder: 432 passed, 21 ignored, no failures.
- Existing namespace/release test passes with the final shared constructor entry.
- `oxc-tiered-constructors`: default and unoptimized whole-module variants pass.
- Encode-checked linked corpus, threshold 2: 8 variants, 135 interpreter entries,
  15 compilations, zero failures.
- Independent corpus, infinity: 8 variants, zero regressions, heat promotions,
  first-use native contexts, or first-call native bodies.
- Corpus filter: `oxc-tiered-constructors,tier0-function-constructors,`
  `tier0-eval-expressions,tier0-reloc`. Covers source display before/after promotion,
  global-only constructor scope, nested closures, astral identifiers/strings,
  eval, classes, defaults/destructuring/duplicates, generators and async kinds.
- Test262 `built-ins/Function` and `built-ins/GeneratorFunction`: 935/939 at
  each optimizer setting. The four failures are both variants of
  `internals/Construct/{derived-return-val-realm,derived-this-uninitialized-realm}.js`;
  all four reproduce on the supplied main CLI (cross-realm error identity).
- Protected-path check and `git diff --check` pass. No checkpoint gate, full
  corpus, full Test262 or Zoo gate run.

## Measurements

Supplied main binaries match `8d575829`. Measurements use the shared CPU 15
lock, three interleaved instruction/cycle samples and seven preparation memory
samples. Release compilation uses `scripts/agent-cargo.sh rustc --release`,
explicitly under the host-wide build-slot lock and memory/CPU limits. Valid
receipts: `perf-restored-{main,isolated}`, `rss-restored`, `construct-final`,
`vsq-final`, and `size-final.txt` under `target/oxc-session39/`.

| Bowser preparation | Instructions main / lane | Peak KiB main / lane | Faults main / lane |
| --- | ---: | ---: | ---: |
| print(0) | — | 32,412 / 32,252 | 2,168 / 2,150 |
| base.js | 872.17M / 863.07M (-1.04%) | 72,080 / 74,956 | 18,144 / 17,881 |
| TypeScript | 1,323.27M / 1,313.41M (-0.75%) | 97,940 / 98,032 | 25,204 / 25,203 |

This confirms recovery of the original +2.60%/+2.29% preparation regression.
Recovery belongs to relocation encoding/validation, rather than replacement
Oxc lowering. Comparisons include intervening trunk changes. RSS differences
are within the host's ~3 MiB noise band; no startup/preparation RSS win is
claimed. Whole-preparation cycle samples were noisy; no total CPU gain is claimed.

Merge `640380b1` initially dropped the lane decoder when resolving the encoder
conflict. `65b2869c` restores it while preserving trunk's encoder. Isolated
against that intermediate decoder, Bowser link instructions fall 33.14M ->
27.50M (-17.04%) for base and 50.87M -> 42.89M (-15.69%) for TypeScript;
total preparation falls 0.65% / 0.55%. All six focused relocation tests pass.

Constructor measurements use cold script/dynamic units and warm runtime caches,
three interleaved CLI process samples on CPU 15. Each constructor body is unique.
Results include the whole branch versus supplied main, not just this commit.

| Constructor workload | Instructions main / lane | Median peak KiB main / lane | Faults main / lane |
| --- | ---: | ---: | ---: |
| 120 small constructors | 2,059.17M / 77.97M (-96.21%) | 37,200 / 22,980 | 3,084 / 1,755 |
| 12 factories, 200 children each | 725.67M / 148.34M (-79.56%) | 41,372 / 25,228 | 3,958 / 2,204 |

These workload RSS gains exceed the noise floor. They do not describe print(0).
CLI `.text*` totals 47,840,752 bytes: +31,472 versus the saved prior lane CLI,
-511,312 versus supplied main. These are whole-branch comparisons. This step
removes a constructor compatibility path, not the linked Boa libraries.

Final `vs-quickjs.py` comparison (seven runs, CPU 15; least RSS, median faults):

| Workload | Wall s lane / QJS | Peak MiB lane / QJS | Faults lane / QJS |
| --- | ---: | ---: | ---: |
| print(0) preparation | .014 / .002 | 33.2 / 15.7 | 2,102 / 233 |
| base preparation | .169 / .165 | 74.9 / 34.9 | 17,838 / 8,603 |
| TypeScript preparation | .263 / .247 | 97.8 / 66.2 | 25,147 / 16,637 |
| page | .213 / .187 | 64.6 / 35.1 | 16,229 / 8,652 |

QuickJS still wins wall time, RSS and faults in this cohort.

## Integration and next step

Use Test262 selections `built-ins/Function` and `built-ins/GeneratorFunction`
for this constructor change. Earlier unlanded frontend commits additionally
need `language/statements/debugger`, `built-ins/eval`,
`annexB/language/expressions/assignmenttargettype`, `language/statements/class`,
`language/expressions/tagged-template`, `language/module-code`, and
`language/expressions/dynamic-import`.

Boa is still linked. Production Boa parsing now remains for tiered direct and
indirect eval. Port their root environment/declaration setup while preserving
caller grants, configurable eval declarations, lexical scope and threshold
semantics. Routing eval through eager `Unit::OxcScript` would violate infinity.
Then remove the scope/shell adapter, migrate shared JAWSM AST/interner types,
and delete Boa vendor crates/Cargo entries. No vendor deletion is claimed here.

The pre-existing threshold-zero top-level arrow eval `new.target` issue in
`tier0-eval-function-environments.js` remains outside this change.
