# Oxc frontend lane

Branch: `agent/oxc-frontend`; nothing pushed. Session starts with fast-forward
merge of `test262/trunk` at `d4a54355`.

## Deliverable

Remove Boa's unused Module parser entrypoints, import/export/from/with-clause
parsers, and module-item grammar (about 1,200 lines). Remove the module lexer
mode and its per-token checks instead of retaining an always-false flag.
The remaining compatibility parser accepts Script/Eval only. Its `import.meta`
branch still rejects that syntax with the existing diagnostic.

Ferroscript's whole and linked module loaders already use `oxc_module` and
`module_bundle`; this deletion removes their obsolete vendor alternative.
There is no module fallback, unit-format change or cache identity change.
The root Cargo comment now describes the remaining compatibility users.

The new `oxc-eval-script-goal` regression rejects module declarations,
`import.meta` and top-level await in both direct and indirect callable eval,
and preserves sloppy `await` identifiers, HTML comments and strict eval.
Direct-eval syntax is synthesized behind feature detection because ordinary
whole-module regressions do not expose the dynamic compiler.

## Cost model

The removed module entrypoint had no runtime caller; deleting its grammar is
progress toward deleting Boa, not a large executable or resident-memory win.
The Script/Eval lexer no longer loads a module-mode byte while checking HTML
comments, import.meta or await identifiers. This only affects compatibility
eval parsing; ordinary base/TypeScript preparation uses Oxc already.

No new allocation, copy, conversion, cache, retained root or host/Wasm crossing
is introduced. Removing the lexer flag need not reduce the cursor's padded
layout. No process-memory improvement is inferred from source or ELF size.

The integrator's historical +2.60%/+2.29% preparation regression was recovered
by earlier lane commits now in trunk. Phase attribution in `9e435c1e` found
Oxc preparation improved (684.69M -> 677.70M), while relocation encoding grew
(11.83M -> 26.89M); compact relocation run encoding/decoding recovered that
cost. This session verifies current preparation against the supplied main,
without claiming a new recovery.

Release CLI `.text*` (`size -A`), isolated before / after:
47,409,536 / 47,398,208 bytes, down 11,328 bytes (0.024%). ELF file size:
87,438,424 / 87,409,032 bytes, down 29,392 bytes. Most module grammar was
already unreachable in the CLI; the small text change is consistent with
removing lexer branches and script instantiations, not a parser-sized win.

Preparation, supplied main / lane, median of three instruction samples on
locked CPU 14 using `prepare-measure.py` (`total`):

| Source | Bowser instructions | Change |
| --- | ---: | ---: |
| base.js | 859.819M / 859.712M | -0.012% |
| TypeScript | 1,306.655M / 1,306.497M | -0.012% |

CLI-configuration instructions: base 859.856M / 859.760M; TypeScript
1,306.711M / 1,306.644M. Preparation is effectively unchanged. This confirms
there is no remaining historical 2.3–2.6% regression against supplied main.

Final `vs-quickjs.py`, seven runs each on locked CPU 14, least RSS and
median faults (main / lane / QuickJS; independent serial harness runs):

| Workload | Peak MiB | Process faults |
| --- | ---: | ---: |
| print(0) preparation | 33.8 / 33.9 / 15.6 | 2,115 / 2,107 / 231 |
| base preparation | 69.8 / 72.8 / 34.9 | 16,763 / 16,764 / 8,603 |
| TypeScript preparation | 95.8 / 96.3 / 66.2 | 23,839 / 23,835 / 16,638 |
| page | 64.6 / 64.6 / 35.0 | 16,270 / 16,472 / 8,651 |

No RSS/fault improvement is claimed. In these separate runs, main / lane
wall medians were .012 / .014s for print, .145 / .163s for base, .223 / .252s
for TypeScript, and .195 / .191s for page. Wall samples are host-sensitive;
instruction counts above are effectively flat. This source deletion does not
address the remaining runtime memory gap. Receipts and frozen before/after
binaries are under `target/oxc-session42/`.

## Correctness

- `--lib`: 435 passed, 21 ignored, zero failures.
- `oxc-eval-script-goal`: both whole-module compiler settings pass.
- Encode-checked linked corpus, threshold 2: eight variants, 54 interpreter
  entries, 17 compilations, zero failures.
- Encode-checked independent corpus at infinity: eight variants, zero failures.
- Corpus filter: `oxc-eval-script-goal,oxc-tiered-leaf-eval,tier0-direct-eval`.
- Test262 `built-ins/eval` and `language/module-code`: 617/617 variants pass
  at each optimizer setting, tier threshold 2.
- Protected-path check and `git diff --check` pass.

The first whole-module fixture failed because guarded bare direct-eval syntax
is still unsupported there; it was corrected before the passing checks.

## Integration and next step

Select Test262 `built-ins/eval` and `language/module-code` for lane-check.
The intentional API removal is confined to the vendored Boa parser; root CLI,
module loading and eval retain their behavior. Boa's shared module AST types
remain because its generic AST visitors still reference them.

Callable tiered eval still uses the compatibility catalog/scope shell and
creation outliner. Port that path while preserving zero native compilation at
an infinite threshold; eagerly lowering all eval bodies would break that
contract. Deferred native bodies already use Oxc. Then migrate shared JAWSM
AST/interner types and delete the remaining Boa crates/Cargo dependencies.
