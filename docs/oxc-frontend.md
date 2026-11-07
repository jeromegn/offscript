# Oxc frontend lane

Branch `agent/oxc-frontend`, based on `test262/trunk` `12f700bd`; nothing pushed.

## Deliverable

Recover preparation work before the next Boa deletion. The syntax-only Oxc
summarizer now skips own-body references to already-known function-root
bindings. Previously it inserted/updated these references in a hash table,
resolved them again, then discarded them before sorting the free references.
The fast path avoids that transient materialization for parameters and earlier
root declarations. Forward declarations and block locals retain final scope
resolution. Child capture packets and declarations are unchanged.

A root binding keeps an own-body use local even if an intervening lexical scope
shadows it. Existing eval, named-recursion and arguments-write rejection checks
run before the fast path. The new regression covers mutable captures, lexical
shadows, forward var uses and named recursion.

No unit format changes; cache identity remains `oxc-callable-leaf-eval-v7`.
Boa remains linked. Module loading and deferred native bodies already use Oxc;
the interner is already engine-owned. Contextual eval outliners and shared
JAWSM AST types still require migration before removing the Boa crates.

## Cost and measurements

Raw logs, frozen binaries, hashes and commands: `target/oxc-session45/`.
CPU 14 under its shared measurement lock, one compiler/Rayon thread. Matched
control and candidate use the agent wrapper with release settings: root and
dependencies opt-level 3, thin LTO, sixteen codegen units, incremental/debug
assertions/overflow checks disabled. Fixed runtimes are seeded before sampling.
Supplied main was frozen at `1cebd2ca`; hashes are in `binaries.sha256`.

`prepare-measure.py`, three-sample medians, millions of user instructions:

| Source / configuration | Control -> candidate | Change |
| --- | ---: | ---: |
| base / Bowser | 878.628 -> 868.408 | -1.16% |
| TypeScript / Bowser | 1,334.972 -> 1,318.781 | -1.21% |
| base / CLI | 878.708 -> 868.438 | -1.17% |
| TypeScript / CLI | 1,334.858 -> 1,318.562 | -1.22% |

The parse window accounts for the reduction: Bowser base 346.627M -> 336.483M;
TypeScript 509.889M -> 493.775M. Earlier compact-link-record recovery is already
on trunk; this commit does not claim that work again.

Separate three-sample supplied-main comparisons: base 861.288M -> 868.427M
(remaining **+0.83%**); TypeScript 1,301.867M -> 1,318.574M (**+1.28%**).
The starting matched control was about 2.0% / 2.5% above supplied main. This is
partial recovery, not proof of the residual gap's cause or complete recovery.
Phase samples put most of the starting gap in parsing, with a further catalog
gap for TypeScript. Those source paths were unchanged between `1cebd2ca` and
the starting trunk. Build/code-generation effects still need isolation.

`rss-measure.py`, seven interleaved runs, least peak KiB / median minor faults:

| Source | Control -> candidate |
| --- | ---: |
| print(0) | 34,752 / 2,108 -> 34,804 / 2,103 |
| base | 74,872 / 16,465 -> 74,480 / 16,470 |
| TypeScript | 100,488 / 23,502 -> 100,344 / 23,669 |

RSS changes are below the host's 2–3 MiB noise floor; no resident-memory or
fault win is established. CPU samples are noisy: base 172 -> 169 ms,
TypeScript 270 -> 271 ms. The instruction reduction is the demonstrated win.
The first RSS attempt used a relative cache path and rebuilt runtimes; discard
`rss-matched*`. Valid cached samples are `rss-valid*`, with an absolute work path.

Seven-run `vs-quickjs.py`: candidate print(0) **34.1 MiB / 2,107 faults** versus
QuickJS **15.7 MiB / 233**. Supplied main: 33.9 MiB / 2,120. Candidate base:
73.1 MiB / 16,463; TypeScript: 97.9 MiB / 23,511. Page: 0.218 s / 65.8 MiB /
16,412 versus QuickJS 0.190 s / 35.1 MiB / 8,652. Timing changed substantially
between main/candidate measurement blocks; do not attribute their wall-time
difference to this patch. The substantial QuickJS memory/fault gap remains.

CLI ELF `.text*`: 46,183,232 -> 46,180,672 bytes (**-2,560**).
ELF file: 86,289,296 -> 86,286,488 bytes (-2,808). This is not a Boa deletion.

The extra root-binding lookup also runs for free references. No cache, retained
root, source copy or host/Wasm crossing is added. Reference maps die with their
summary; globals, forward declarations and block locals retain the general
path. Oxc parsing, catalog construction, body emission and placement remain.
Lower transient allocation traffic does not establish lower resident memory.

## Correctness

- Root `--lib`: 440 passed, 21 ignored, zero failures; includes exhaustive
  syntax-only/full-grammar comparison tests.
- New `tier0-preparse-root-locals` whole-module regression passes with both
  default and unoptimized compiler settings. Protected-path and diff checks pass.
- Encode-checked linked threshold 2: eight variants, 110 interpreter entries,
  zero compilations or failures. Independent infinity: eight cases, zero
  regressions, including assertions against native compilation below threshold.
- Filter: `tier0-preparse-root-locals,tier0-preparse-summary-reuse,tier0-preparse-lexical-scopes,tier0-preparse-subtrees`.
- Test262 `language/statements/variable` and `language/statements/let`:
  **596/596** variants pass at each optimizer setting, threshold 2.
- Initial ignored-test invocation put the filter before `--`; opt-in external
  oracles failed for missing inputs. Corrected filtered invocations pass.

Lane-check directories: `language/statements/variable`, `language/statements/let`.
No checkpoint gate was run. Corpus runs were restricted by the filter above.

## Next step

Isolate the remaining supplied-main preparation gap before further deletion.
Then port callable eval creation/island outlining to checked Oxc syntax,
including factories and contextual classes, preserving interpreter-only
execution at infinity. Remove compatibility parser paths, migrate shared JAWSM
AST types, then delete `vendor/boa-ast`, `vendor/boa-parser` and Cargo entries.
