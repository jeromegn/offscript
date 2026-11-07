# Oxc frontend lane

Branch `agent/oxc-frontend`, based on `test262/trunk` `49854d28`; nothing pushed.

## Deliverable

Oxc prepares tiered direct and indirect evals containing one ordinary callable
whose bytecode needs no creation, pattern or native-island helpers. Its checked
AST, semantic result and function catalog feed bytecode emission directly.
These requests no longer construct a Boa AST or compatibility scope graph.
The existing Oxc closure creator installs the interpreter stub. Eval captures
remain dynamic, including names that classic scripts would resolve globally.

This is an incremental migration, not completion of Boa deletion. Factories,
arrows, classes, methods, suspending functions, unrepresented bodies and callable
evals inside a caller's `with` keep the compatibility outliner. The `with` guard
preserves the caller's dynamic creation environment; the regression exercises it.
Conservative source checks skip common factories before speculative semantic
work. Contextual validation remains in place. The frontend cache identity is
`oxc-callable-leaf-eval-v7`.

## Cost and ownership

Supported requests remove the compatibility parse, native scope construction
and legacy selection/name walks. Bodies move through an exactly reserved,
source-ordered vector into existing selection tables; no body hash map, AST
clone, source copy or persistent cache is added. The vector and checked syntax
die with the compile. Owned literal/name buffers keep the existing placement
contract. There is no additional runtime root or host/Wasm crossing.
Evals without callables bypass the new visitor and source identity calculation.
Oxc parsing, semantic analysis, bytecode emission and native-root unit passes
remain; fewer compatibility allocations do not prove lower resident memory.

Rejected single-callable bodies can still do speculative Oxc work before the
compatibility path. Three locked-CPU instruction samples of 100 fresh evals
show regexp +0.12%, pattern -0.25%, factory effectively flat. No material
fallback regression is demonstrated; full outliner migration removes that
remaining duplication. These tiny differences are not claimed as speedups.

The historical `d2ea9b4b` regression was previously traced to compact link-record
encoding/decoding, not replacement Oxc lowering. See `9e435c1e` and preceding
recovery commits: direct preparation fell 684.69M -> 677.70M instructions while
encoding rose 11.83M -> 26.89M. Single-pass encoding and cursor-based decoding
recovered most of the reported increase. This session does not claim that fix
again, or recovery of the supplied-main gap below.

## Measurements

Raw samples, commands and frozen binaries: `target/oxc-session44/`. CPU 14 under
its shared lock; one compiler/Rayon thread. Local control and lane both use the
agent wrapper with release settings: root/dependencies/JAWSM opt-level 3, thin
LTO, sixteen codegen units, debug assertions and overflow checks disabled.
Fixed runtimes are seeded before measurements. Supplied main is frozen separately
as `tier0_prepare-main`, with SHA256 recorded in `main-sha256.txt`.

Seven interleaved eval-probe runs. First 100-call turn contains 99 fresh source
keys after a one-call warmup. Turn timing excludes setup; instruction counts
cover the complete seeded process, including cached turns and setup.

| Eval / threshold | First turn ms control -> lane | Whole-process instructions M |
| --- | ---: | ---: |
| Plain / infinity | 183.3 -> 173.5 | 1,792.269 -> 1,787.464 (-0.27%) |
| Capture / infinity | 188.8 -> 180.8 | 1,807.885 -> 1,796.265 (-0.64%) |
| Plain / 2 | 217.3 -> 191.0 | 5,842.057 -> 5,834.606 (-0.13%) |
| Capture / 2 | 209.0 -> 195.1 | 5,676.182 -> 5,663.161 (-0.23%) |

Timing is noisier than instructions; do not extrapolate these percentages to
page performance. Infinity has zero native callbacks in both binaries. At 2,
first-turn native callbacks/bytes match: 2 / 6,499 plain, 2 / 6,408 captured.
A separate stats run observes ten Oxc callable-eval preparations and zero native
callbacks across all four turns (`eval-frontend-proof.*`).

Three-sample preparation medians, millions of instructions:

| Source / configuration | Matched control -> lane |
| --- | ---: |
| base / Bowser | 878.846 -> 878.856 (+0.001%) |
| TypeScript / Bowser | 1,335.352 -> 1,334.912 (-0.033%) |
| base / CLI | 879.041 -> 878.766 (-0.031%) |
| TypeScript / CLI | 1,335.343 -> 1,335.006 (-0.025%) |

Preparation is effectively flat. Supplied-main / lane Bowser counts are
861.318M / 878.781M (+2.03%) and 1,301.921M / 1,335.047M (+2.54%). The matched
pre-change trunk already has this gap; trunk/build differences are not isolated
by the supplied-main comparison. No new preparation recovery is claimed.

Seven interleaved `rss-measure.py` runs, least peak KiB / median minor faults:

| Source | Control -> lane |
| --- | ---: |
| print(0) | 33,352 / 2,154 -> 33,848 / 2,140 |
| base | 73,296 / 16,512 -> 74,256 / 16,503 |
| TypeScript | 98,704 / 23,554 -> 99,580 / 23,540 |

RSS changes are below the host's 2–3 MiB noise floor. No general RSS/fault win
is claimed. Seven-run `vs-quickjs.py`, least MiB / median faults, lane vs QJS:
print(0) **31.8 / 2,142 vs 15.4 / 234**; base 70.6 / 16,499 vs 34.9 / 8,603;
TypeScript 95.5 / 23,556 vs 66.2 / 16,639. Page: 0.211s / 65.1 MiB / 16,405
versus 0.180s / 35.2 MiB / 8,652. Substantial memory and latency gaps remain.

CLI ELF `.text*`: 46,155,792 -> 46,180,368 bytes, **+24,576 (+0.053%)**.
ELF file: 86,338,576 -> 86,383,672 bytes (+45,096). This phase adds host code;
it does not delete a linked Boa crate or demonstrate lower resident code cost.

## Correctness

- Final root `--lib`: 439 passed, 21 ignored, zero failures.
- New `oxc-tiered-callable-eval` whole-module regression: both settings pass.
  Covers direct captures, indirect lexical isolation, reentry, strict eval,
  Annex B declarations, recursion, Unicode, arguments, defaults, new.target,
  exceptions, promotion and factory/pattern/regexp/with fallbacks.
- Encode-checked linked threshold 2: ten variants, 84 interpreter entries,
  33 compilations, zero failures.
- Encode-checked independent infinity: ten cases, zero regressions; zero heat
  promotions, first-use native contexts or first-call native bodies.
- Filter: `oxc-tiered-callable-eval,oxc-tiered-leaf-eval,tier0-eval-functions,tier0-direct-eval`.
- Test262 `language/eval-code` + `language/expressions/function`: **938/938**
  variants pass at each optimizer setting, threshold 2. Supplemental
  `built-ins/eval` property tests: 20/20 at each setting.
- Protected-path check and `git diff --check`: pass.

Lane-check directories: `language/eval-code`, `language/expressions/function`.
No checkpoint gate or full corpus was run.

## Next step

Port callable eval's creation/island outliner to checked Oxc syntax, including
factory children and contextual classes. Preserve interpreter-only execution
at an infinite threshold. Then delete the remaining compatibility parser paths,
migrate shared JAWSM AST types and remove `vendor/boa-ast` / `vendor/boa-parser`
and Cargo entries. The interner is already engine-owned; module loading and
deferred native bodies already use Oxc. Boa remains linked in this commit.
