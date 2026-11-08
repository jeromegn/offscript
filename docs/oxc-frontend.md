# Oxc frontend lane

Branch `agent/oxc-frontend`; merged `test262/trunk` (`49de74a5`) first.
Nothing pushed. Artifacts and logs: `target/oxc-session49/`.
Only `ferroscript-final` and `tier0_prepare-final` represent the final source.
The initial candidate had a promotion-identity bug and is not a deliverable.

## Deliverable

Tiered direct/indirect eval callables with regexp and tagged-template literals
now reuse their checked Oxc owner. Literal helper sites come from the existing
bytecode request list and one borrowed AST walk, alongside closure creations.
No copied source, wrapper parse, Boa AST or Boa scope graph is needed for these
evals. This extends the preceding closure-recipe migration; it does not delete
all contextual eval compatibility or the Boa crates.

Admission still proves the complete callable tree before changing IR. Classes,
async/generator callables, dynamic scopes, contextual arrows and other native
islands retain the general path. Existing with/derived-this guards remain.
Ordinary destructuring already emitted as bytecode continues to work; contextual
pattern helpers have not been migrated.

Each owner sorts/deduplicates its literal requests once; the visitor uses fixed
ordinal counters and binary search, stopping at nested callable boundaries.
Requests borrow no retained syntax and are released when the stub is built.
Regexp pattern/flags and template data materialize once per emitted helper.
Fresh regexp instances and frozen template objects retain their existing runtime
costs and recipe representation. No new runtime crossing or persistent cache was
added. Compile-local AST, bytecode, captures, descriptors and guest data remain.

An owner stub must register before outlining any template helper, so the first
helper reserves the same template namespace as the later promoted native body.
Moving its existing function name around the outlining walk preserves the
creation caller's final-child contract without cloning it. The initial version
failed the new identity assertion only after promotion; the corrected version
passes at threshold 2 and infinity. The borrowed-frame prologue retains its
canonical separator and remains opaque to ordinary Function adapters.
Frontend cache identity: `tier0-oxc-eval-literal-recipes-v11`.

## Preparation regression and measurements

The supplied main probe still names `52039e5e`. A matched shipping release
control from the newly merged trunk measured -0.26% base / +0.38% TypeScript
Bowser preparation instructions against it (five pairs, locked CPU 14).
The historical d2ea9b4b +2.6%/+2.3% increase does not reproduce. The preceding
session traced the misleading comparison to a different build profile; this
session also uses the shipping release profile, through agent-cargo.

Final preparation instructions (millions, Bowser):

| Source | Supplied main -> final (5 pairs) | Merged control -> final (3 pairs) |
| --- | ---: | ---: |
| base.js | 895.637 -> 893.267 (-0.265%) | 893.290 -> 893.367 (+0.009%) |
| TypeScript | 1,351.661 -> 1,356.728 (+0.375%) | 1,356.687 -> 1,356.567 (-0.009%) |

The migration adds no measurable preparation-instruction regression. Matched
RSS preparation controls also show no material peak RSS change. Absolute cache
paths are required for `rss-measure.py`: only `rss-fixed.json` is valid. Initial
`rss.json` samples disabled cache reuse and included runtime compilation; discard
them. Compilation memory is not a measurement of preparation's live data.

Nine interleaved pairs on locked CPU 14; supplied main versus final, cold units,
standard engines warmed, threshold infinity. Process counts include prepare and
run. Every workload asserts its expected output on both binaries.

| Eval workload | Main -> final, M instructions | Change |
| --- | ---: | ---: |
| 128 small regexp factories | 2,216.498 -> 2,192.578 | -1.08% |
| 128 small tagged-template factories | 4,951.873 -> 4,931.171 | -0.42% |
| 16 dense literal factories, 2,500 updates each | 1,024.483 -> 939.629 | -8.28% |
| 16 unused dense factories | 958.717 -> 886.980 | -7.48% |
| 64 class factories, general fallback | 2,392.509 -> 2,391.616 | -0.04% |

Minor faults: regexp factories 3,253 -> 3,197; dense invoked factories 5,970 ->
5,895. Unused dense factories regress **5,246 -> 5,573 (+6.23%)**, while least
peak RSS is flat (49,640 -> 49,744 KiB). That fault increase repeats in the
initial engine-cold block; its cause has not been profiled. All other RSS deltas
are below the host's 3 MiB noise threshold. No RSS reduction is claimed.
Native helper generation and body/source bookkeeping still cost work.

Matched merged-control probe ELF `.text*`: 36,872,304 -> 36,880,304 bytes
(+8,000, +0.022%); ELF file +8,640 bytes. CLI `.text*` versus the supplied older
main: 47,455,856 -> 47,513,392 bytes (+0.12%, includes intervening trunk changes).
Boa remains linked; this is a caller migration, not a large vendor deletion.

Seven-run `vs-quickjs.py`: Bowser print(0) **32.0 MiB / 1,708 minor faults**;
QuickJS **3.5 MiB / 261**. The fixed-runtime memory/fault gap remains. All scratch
and runtime caches stay inside this worktree. Final receipts: `prep-final/`,
`prep-paired/`, `rss-fixed.json`, `eval-warm-metrics/`, `vsq/`, `size-probe.json`.

## Correctness and handoff

- Final normal agent-profile `--lib`: 453 passed, 22 ignored, zero failures.
- Encode-checked linked corpus at threshold 2: 16 cases across both optimizer
  settings, 245 interpreter entries, 100 native compilations, zero failures.
- Independent infinity corpus: 16 cases, zero regressions or unexpected native
  compilation below the threshold.
- New whole-module fixture: default and unoptimized both pass.
- Final shipping CLI fixture: threshold 2 and infinity pass with native Oxc
  assertions enabled. Each reports eight Oxc eval compilations and no fallback.
- Fixture covers mutable regexp instances, flags, Unicode patterns, shared
  template identity across closures/promotion, distinct source sites, invalid
  cooked escapes, default-parameter ordinals, receiver/evaluation order and
  direct-eval captures.
- Test262 at threshold 2: 500/502 variants pass at each optimizer setting.
  Both failures are `language/expressions/tagged-template/cache-eval-inner-function.js`
  (strict/sloppy); the supplied main binary fails both at both settings too.
  Separate evals of identical source incorrectly share a template object on
  main and final. This pre-existing cache-identity limitation remains.
- The optimized shipping result is recorded with `test262-progress.py record`.
  The registry intentionally rejects unoptimized runs; their receipts remain
  in `target/oxc-session49/test262-unoptimized.log`.
- Protected-path and diff checks pass. No checkpoint gate or full corpus run.

Corpus filter: `oxc-tiered-eval-literals,oxc-tiered-eval-factories,oxc-tiered-eval-callable-shapes,oxc-tiered-callable-eval,oxc-tiered-leaf-eval,oxc-native-direct-eval,tier0-eval-expressions,tier0-eval-contexts`.
Lane-check Test262: `language/eval-code`, `language/expressions/tagged-template`.

Next: profile the unused-dense fault increase before broader admission. Migrate
contextual class/pattern helper outlining and remove the eval
shell/Boa scope adapter, then move the shared JAWSM AST types off Boa and delete
vendor/Cargo entries. Module loading and deferred native bodies are already
Oxc-owned; the shared interner is already engine-owned. The prior derived-caller
limitation (creating a `this`-reading eval arrow before `super()`) also remains.
