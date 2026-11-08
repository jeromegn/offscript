# Oxc frontend lane

Branch `agent/oxc-frontend`; started with merge of `test262/trunk` `58e9fbe9`.
Nothing pushed.

## Deliverable

Helper-free tiered eval arrows, object methods, getters and setters now use the
checked Oxc owner instead of the Boa shell. Independent sibling declarations
also qualify. Selection preserves Arrow/Method descriptor kinds, captures,
source text, arity and promotion. Computed method starts come from the catalog's
complete property span, matching native closure plans.

The catalog replaces `function`/`class`/`=>` text prefilters. It rejects nested
owners, async callables, classes, eval/with bodies, contextual super/new.target
and object scopes before body emission. The existing standalone-key check keeps
contextual computed method keys on their general path. Caller `with` environments
and derived-caller arrows reading `this` also retain the general path. Bodies
requiring creation, pattern, regexp, template or island helpers remain general.
The collector stops after its first emission failure.

This removes compile-local Boa shell parsing/scope adaptation on successful
evals. Existing candidate maps and body records are reused; no added source
copy, cache, shared owner or retained root is introduced. Record layout is
unchanged. Oxc syntax/catalogs, bytecode, descriptors and unit emission still
allocate. Frontend cache identity: `tier0-oxc-eval-callable-shapes-v9`.

This is incremental caller migration, **not a Boa deletion**. Module loading
and deferred native bodies were already Oxc-owned. Contextual outlining, shared
JAWSM AST types and the Boa vendor/Cargo entries remain.

## Measurements

Final frozen binaries, hashes, scripts and logs: `target/oxc-session47/compact/`.
Earlier layouts outside `compact/` are not the final candidate. Control is this
session's merged trunk; supplied main was frozen from `92eb6800` symlinks.
Measured builds use the agent wrapper, root/dependency opt-level 3, thin LTO,
sixteen codegen units, no incremental/debug assertions/overflow checks. CPU 14
holds its host measurement lock; compiler and Rayon threads are one. Caches
are seeded, units cold. Final correctness uses the normal agent test262 profile;
Test262 explicitly uses the frozen measured CLI.

Five-sample matched preparation, median millions of user instructions:

| Source / Bowser | Control -> candidate | Change |
| --- | ---: | ---: |
| base.js | 919.816 -> 920.382 | +0.06% |
| TypeScript | 1,380.127 -> 1,380.725 | +0.04% |

CLI: +0.08% / +0.05%. Unit Wasm sizes match in both configurations:
285,282 / 355,904 bytes. Against supplied main, three samples give base/Bowser
+0.11% and TypeScript/Bowser -0.39%. The historical approximately 2.5% gap is
absent from current trunk; later changes prevent isolating d2ea9b4b causally.

Eval CLI process instructions (`perf stat`, threshold infinity), five interleaved
samples, median millions:

| Workload | Control -> candidate | Change |
| --- | ---: | ---: |
| 128 arrow + 128 method/accessor evals | 4,405.393 -> 4,386.948 | -0.42% |
| 16 approximately 50 KB arrow evals | 755.834 -> 727.721 | -3.72% |
| 128 factory + 128 class evals (fallback) | 4,591.513 -> 4,593.611 | +0.05% |

Three-sample primed repeat: -0.46%, -3.70%, +0.08%, respectively. Timings vary
between blocks; no causal wall-time improvement is claimed. The fallback still
pays for an unsuccessful Oxc attempt before its general parse.

CLI ELF `.text*`: 46,227,952 -> 46,198,528 bytes (-29,424).
ELF file: 84,569,896 -> 84,535,488 bytes (-34,408). Boa remains linked.

Keep the three recursive collector entry points out of line. The discarded
inlined layout increased CLI eval RSS by 5–7 MiB. Its exit-time smaps snapshot
attributed +6,840 KiB to executable-backed mappings (+5,588 executable / +1,252
read-only), with anonymous memory 144 KiB lower. This is not a peak-heap profile.
The final primed CLI repeat is within 0.8 MiB of control on all three workloads.
No heap allocation change is claimed from the layout correction.

Nine primed `rss-measure.py` pairs; least peak KiB / median minor faults:

| Source | Control -> candidate |
| --- | ---: |
| print(0) | 33,408 / 2,102 -> 31,656 / 2,164 |
| base.js | 63,288 / 10,604 -> 61,216 / 10,669 |
| TypeScript | 87,284 / 18,787 -> 85,284 / 18,850 |

RSS differences are below the host's 2–3 MiB noise floor. Probe faults increase
slightly; no fixed-runtime RSS/fault win is claimed.

Seven-run `vs-quickjs.py`: Bowser print(0) is **31.2 MiB / 2,143 faults** versus
QuickJS **3.5 MiB / 259**. Page: 0.184 s / 67.0 MiB / 11,717 faults versus
QuickJS 0.182 s / 35.2 MiB / 8,679. Host timing shifts between blocks; the fixed
runtime memory/fault gap remains.

## Correctness

- Root `--lib`: 444 passed, 21 ignored, zero failures.
- Encode-checked linked threshold 2: 12 cases, 179 interpreter entries,
  48 native compilations, zero failures, both compiler optimizer settings.
- Independent infinity: 12 cases, zero regressions, zero heat promotions,
  first-use native contexts or first-call native bodies.
- New whole-module fixture: default and unoptimized both pass.
- Frozen CLI fixture: threshold 2 and infinity pass; Oxc statistics confirm
  newly eligible callable requests take the Oxc tiered path.
- Test262: 1,097/1,097 variants pass at each optimizer setting, threshold 2.
- Protected-path and diff checks pass.

The fixture covers mutable captures, independent eval environments, direct-eval
this/arguments, defaults, computed keys (including callable and contextual keys),
accessors, names/arity/prototypes/property order, source text, exceptions,
sibling declarations, promotion, and general contextual/factory fallbacks.
Corpus filter: `oxc-tiered-eval-callable-shapes,oxc-tiered-callable-eval,oxc-tiered-leaf-eval,oxc-native-direct-eval,tier0-eval-expressions,tier0-eval-contexts`.
Lane-check Test262: `language/eval-code`, `language/expressions/arrow-function`.
No checkpoint gate or full corpus was run.

## Next step

Migrate contextual creation/island outlining, including factories and contextual
classes, then remove the eval shell, Boa lazy selection/scope adaptation, shared
JAWSM AST dependency and Boa vendor/Cargo entries. Existing limitation:
`eval("() => this")` created before `super()` throws at creation on control and
candidate. Caller lexical-cell work must fix this separately; the fixture
checks the supported after-super case.
