# Oxc frontend lane

Branch `agent/oxc-frontend`; merged `test262/trunk` at `52039e5e` first.
Nothing pushed. Final artifacts and logs: `target/oxc-session48/`.
Only `ferroscript-exact`, `tier0_prepare-exact` and the `*-exact*` receipts
represent the final source; earlier binaries are development experiments.

## Deliverable

Tiered direct and indirect eval factories needing only ordinary function/arrow
creation helpers now reuse their checked Oxc owner. Every represented child
keeps its interpreter body, captures, source descriptor and promotion policy.
The outliner visits immediate creation sites directly, without collecting a
second child list, copying source, reparsing wrappers, or building Boa scopes.
Catalog metadata and the existing candidate/body maps supply the helpers.

The complete callable tree must emit before IR mutation. Classes, async or
generator callables, dynamic scopes, contextual super/new.target arrows,
patterns, regexps, templates and native islands retain the general path.
Computed method keys must stand alone. Caller-with and derived-this guards
remain. Collection stops at the first failed emission; unsuccessful sources
can still pay for partial bytecode emission before the compatibility parse.

Helpers borrow interpreter frames. Their raw prologue deliberately prevents
scalar/wide Function adapters, and includes a text-encoding separator. Recipe
recognizers accept precisely the old prologue and this new canonical spelling;
they do not trim every instruction or broaden admission of existing helpers.
Recursive collector and outliner entry points stay out of line.

The new outline flag is compile-local. No persistent descriptor/body format,
cache, source copy or retained root was added. Existing closure IR, bytecode,
capture vectors, source descriptors and the compile-local Oxc arena still cost
memory. Frontend cache identity: `tier0-oxc-eval-closure-recipes-v10`.

This is another eval-shell caller migration, not complete Boa deletion.
Module loading and deferred native bodies were already Oxc-owned. Shared
JAWSM AST types, contextual helper outlining, Boa vendor trees and Cargo entries
remain. The shared interner is already engine-owned.

## Preparation regression investigation

The untouched checkout and supplied main probe both corresponded to `52039e5e`.
A release-like test262-profile control measured +2.02% base / +1.89% TypeScript
instructions against main. It was not an equivalent shipping build.

The actual release control's `.text` was byte-identical to the supplied probe:
SHA-256 `784cbcc776e7230105c18474139762afb9925ef562592e5b5794b31e61740b88`.
Its instructions matched main within 0.03%. Thus the historical d2ea9b4b cost
cannot be attributed causally from this current source comparison.
Use gate-style `scripts/agent-cargo.sh rustc --release ...` for measurements,
under the shared build slots and resource limits. The scratch
`shipping-build.py` provides that wrapper; no agent script was changed.

An intermediate implementation added about 0.47% preparation instructions.
Keeping new recursive visitors out of line did not recover it. Replacing
per-instruction trimming with exact prologue matching did recover it.

Five matched samples on locked CPU 14, compiler/Rayon threads one, seeded fixed
runtimes and cold units; median millions of user instructions:

| Source / Bowser | Main -> final | Change |
| --- | ---: | ---: |
| base.js | 895.606 -> 895.481 | -0.01% |
| TypeScript | 1,351.564 -> 1,351.734 | +0.01% |

CLI: -0.02% / -0.00%. Final phase windows are in `prep-exact/results.json`.
There is no remaining preparation-instruction regression in these workloads.

## Eval measurements

Shipping main control versus final; cold unit caches, threshold infinity.
Process instructions include preparation and execution. All six workloads'
outputs were checked independently on both binaries.

| Workload | Pairs | Main -> final, M instructions | Change |
| --- | ---: | ---: | ---: |
| 128 small direct-eval factories | 9 | 2,284.004 -> 2,262.917 | -0.92% |
| 128 small indirect-eval factories | 5 | 2,228.622 -> 2,206.573 | -0.99% |
| 16 factories with 50 KB comments | 5 | 486.654 -> 387.290 | -20.42% |
| 16 dense factories, 2,500 updates each | 9 | 1,444.019 -> 632.395 | -56.21% |
| 16 unused dense factories | 5 | 1,380.114 -> 580.329 | -57.95% |
| 128 class evals, general fallback | 9 | 2,358.765 -> 2,357.422 | -0.06% |

The nine-pair repeat alternated binary order after our builds/tests completed.
Dense factories: least peak RSS 45,376 -> 40,504 KiB (-4.76 MiB); median minor
faults 5,039 -> 4,049 (-19.65%). Small/fallback RSS differences are below noise.
The pre-layout artifact also showed about 4.7 MiB lower dense peak RSS; its
measurements are not used as the final receipt.
One intervening block had a roughly 4 MiB candidate RSS offset across CLI cases
that did not repeat with byte-identical binaries. No fixed-CLI RSS win is claimed.
Timings moved between blocks; instruction reductions are the primary evidence.

CLI ELF `.text*`: 47,455,856 -> 47,470,176 bytes (+14,320, +0.03%).
ELF file: 85,788,312 -> 85,789,728 bytes (+1,416). Boa remains linked.

Seven-run `vs-quickjs.py`, Bowser probe print(0): final **31.9 MiB / 1,745
faults**, QuickJS **3.5 MiB / 259**. Main control was 29.4 MiB / 1,785 faults;
the RSS difference is below the host's 3 MiB noise threshold. The fixed-runtime
memory/fault gap remains; these eval-specific savings do not solve that floor.

## Correctness and handoff

- Normal agent-profile `--lib`: 452 passed, 22 ignored, zero failures.
- Encode-checked linked corpus, threshold 2: 14 cases, 211 interpreter entries,
  77 native compilations, zero failures; both compiler optimizer settings.
- Independent infinity corpus: 14 cases, zero regressions, heat promotions,
  first-use native contexts or first-call native bodies.
- New whole-module fixture: default and unoptimized both pass.
- Frozen CLI fixture: threshold 2 and infinity pass; statistics confirm Oxc eval
  bodies and Oxc promotion. Fixtures cover mutable captures, independent
  environments, named recursion, defaults, block cells, arguments aliasing,
  lexical this, exceptions, names/arity/prototypes and exact source text.
- Final shipping CLI Test262: 1,097/1,097 variants pass at each optimizer setting,
  threshold 2. No checkpoint gate or full corpus was run.
- Protected-path and diff checks pass.

Corpus filter: `oxc-tiered-eval-factories,oxc-tiered-eval-callable-shapes,oxc-tiered-callable-eval,oxc-tiered-leaf-eval,oxc-native-direct-eval,tier0-eval-expressions,tier0-eval-contexts`.
Lane-check Test262: `language/eval-code`, `language/expressions/arrow-function`.

Next: port pattern/native-island and contextual class helper outlining, remove
the eval shell and Boa scope adapter, then migrate the shared JAWSM AST types
and delete Boa vendor/Cargo entries. Existing limitation remains: an eval arrow
reading `this` before `super()` throws at creation on control and candidate;
the prior fixture checks the supported after-super case.
