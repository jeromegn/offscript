# Oxc frontend lane

Branch: `agent/oxc-frontend`. Session baseline `ecdcc9e9`, after the required
merge of `test262/trunk` into `fcc83f17`.

## Deliverable

Retire Boa compatibility parsing/lowering for backend scripts and ordinary
initial/page units. This is the first portion of compatibility-path deletion;
contextual eval, modules and deferred native bodies still have Boa consumers.
No unit format, runtime ABI or lazy cache identity changed.

- Backend scripts retain one checked oxc program/catalog through lowering.
  Remove the Boa syntax enum, secondary feature parse, interner merge barrier,
  unused source-retention vector and retry of native lowering after Boa parsing.
- Ordinary eager and lazy units use `compile_oxc_unit` directly. Delete the
  alternate parse/scope/select/lower pipeline and its unreachable tiered-shell
  retries; tiered units retain their existing direct preparation path.
- Delete the private Boa parser packet and its `unsafe impl Send`, worker symbol
  remapper, parser worker stack adapter, and tests of that removed pipeline.
  Keep the multi-source page byte-equivalence check across worker counts.
- Delete the duplicate Boa TypeScript hint visitor and obsolete Boa feature
  visitors. Hints still attach to the same checked oxc syntax being lowered.
- Remove the temporary `FERROSCRIPT_EAGER_FRONTEND=boa` switch and its cache
  branch. Existing oxc cache keys remain identical. Coalescing tests now exercise
  both policy settings on the supported frontend.
- Oxc parse failures preserve the native `Syntax` category immediately; a unit
  no longer reparses invalid syntax with Boa. Add tests for syntax category and
  the first source's semantic error preceding a later source's syntax error.
- Remove a redundant dynamic-script oxc retry after its earlier native rejection.

## Checks

- `--lib`: 401 passed, 18 ignored; includes both new frontend tests.
- `js_regressions -- oxc`, default and unoptimized: 126 passed, zero failures.
- `modules -- type_hints`: all three selected tests pass, including incorrect
  hints, emitted parameter shapes and typed/untyped module boundaries.
- Filtered tier-0 corpus at threshold 2: 8 cases, 116 interpreter entries,
  76 compilations, zero failures. Both optimization settings are checked.
- Same independent corpus at infinity: 8 cases, zero regressions, with the
  existing assertion of no native compilation below the threshold.
- Corpus filter: `oxc-native-script-abi,oxc-native-patterns,oxc-runtime-preludes,oxc-strict-script`.
- Test262 selection for the merge queue: `language/statements/with` and
  `language/comments`: 259/263 pass at each optimization setting. The four
  nonpassing variants are `S7.4_A5.js` and `S7.4_A6.js`, sloppy and strict;
  each test compiles eval source for all 65,536 UTF-16 code units. Default
  runs trap on both candidate and the exact pre-step binary. Optimized runs
  time out on both. All four nonpassing variant statuses match the pre-step
  binary at each setting; no passing-variant regression was observed.
- The shipping Test262 measurement was recorded with `test262-progress.py record`
  in `tests/test262-progress/1c509ef5873863dbe8a1badc48828711badd9a5fb723248fd357a15b0e0fee35.json`.
- `scripts/agents.py check --path .` and `git diff --check` pass.

## Cost model and measurements

Fallback compilation previously built a second full AST, scope graph and symbol
namespace, sometimes followed by another oxc parse. Those routes are gone for
backend/ordinary units. Accepted source already used oxc, so ordinary preparation
is expected to change little. Backend wrapper preparation now also avoids a
second syntax vector and duplicate per-script source/features fields. There is
no new cache, retained capacity or runtime root; compile-local arenas and
catalogs still die after lowering. Shared JAWSM interning and remaining Boa
consumers still contribute code and memory.

Exact release `size -A` before/after this deletion:

| ELF text bytes | Before | After | Change |
| --- | ---: | ---: | ---: |
| CLI (`.text` + startup text) | 48,186,960 | 47,830,000 | -356,960 (-0.74%) |
| `tier0_prepare` (`.text`) | 37,401,584 | 37,186,800 | -214,784 (-0.57%) |

CPU 18 under the shared measurement lock; 7 repetitions for RSS/CPU and
head-to-head runs, 3 for preparation counters. RSS uses absolute scratch paths
so runtime caching is active. An initial relative-path run measured cold runtime
compilation and was discarded.

`rss-measure.py`, supplied main / candidate, peak KiB and minor faults:

| Preparation | Peak KiB (main / candidate) | Faults (main / candidate) |
| --- | ---: | ---: |
| print(0) | 35,096 / 35,196 | 2,123 / 2,132 |
| base.js | 81,372 / 81,192 | 19,090 / 19,095 |
| typescript.js | 105,716 / 106,004 | 26,372 / 26,312 |

Exact pre-step / candidate peaks are 35,476 / 35,272 KiB (print),
81,636 / 81,352 (base), and 106,312 / 105,860 (TypeScript); faults are
2,137 / 2,136, 19,099 / 19,087 and 26,371 / 26,330. CPU user+sys is
16.49 / 15.49 ms, 182.67 / 181.88 ms and 269.08 / 265.01 ms respectively.
These small changes do not establish a resident-memory or CPU improvement.

`prepare-measure.py`, Bowser total instructions, exact pre-step / candidate:
base 843,585,994 / 843,559,458; TypeScript 1,292,219,281 / 1,292,428,327.
Work is effectively unchanged (-0.003% / +0.016%). Supplied main / candidate
is 845,683,366 / 843,526,415 and 1,293,156,863 / 1,292,227,156; that
comparison includes the merged name-index work and is not this step's gain.

`vs-quickjs.py`, final same-harness Ferroscript / QuickJS-NG:

| Workload | Wall s | Peak MiB | Minor faults |
| --- | ---: | ---: | ---: |
| print(0) preparation | .015 / .002 | 34.4 / 15.4 | 2,135 / 231 |
| base.js preparation | .185 / .165 | 79.3 / 35.0 | 19,099 / 8,603 |
| TypeScript preparation | .270 / .249 | 103.4 / 66.2 | 26,372 / 16,638 |
| Page | .223 / .196 | 65.4 / 35.1 | 17,108 / 8,651 |

The executable text reduction is established. Preparation work and resident
memory are effectively unchanged; the broader QuickJS time/memory gaps remain.

Exact binaries, logs and measurement JSON remain in `target/oxc-session33/`.

## Remaining work and risks

The removed experimental Boa override is intentionally unsupported. Syntax
outside oxc lowering now reports an error in backend and ordinary units; focused
syntax coverage passes, and broader gates remain the integrator's responsibility.

Next remove the contextual eval/module and deferred-body compatibility consumers
in `src/units.rs`, `src/module_bundle.rs`, `src/module_units.rs`, `src/lazy.rs`
and `src/script_frontend.rs`. Preserve caller private/super/new-target grants,
reflection, lazy selection and unsupported-context fallback semantics. Then
retire the engine's Boa scope adapter and shared JAWSM AST/interner types. Only
after the inventory is empty should Cargo dependencies and `vendor/boa-*` go.
