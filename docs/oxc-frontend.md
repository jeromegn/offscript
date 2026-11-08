# Oxc frontend lane

Branch `agent/oxc-frontend`; merged `test262/trunk` first (`b28b1fe7`).
Scratch, binaries and receipts: `target/oxc-session51/`. Nothing pushed.

## Deliverable

Preparation-cost prerequisite before the next Boa deletion: omit unused Oxc
trivia metadata in compiler parses. The compiler does not consume comment
attachments, purity/no-side-effects annotations, or irregular-whitespace
records. Source descriptors still retain the original text for reflection.

Oxc's new opt-in `ParseOptions.skip_trivia` defaults false. Compiler parsing
opts in via the shared early-error options. Lexing still scans all comments,
sets token newline flags, and reports unterminated comments and other syntax
errors. The general Oxc parser retains its default metadata behavior.

Cost model: token-frequency bookkeeping writes the previous token and comment
attachment state even when no consumer uses it. Skipping that work replaces it
with a branch, and prevents comment/whitespace record allocation. The option
and enable flag are parser-local; there is no new cache, source copy or runtime
root. Original source retention, scanning, semantic analysis, and code/data
placement remain. No unit format or cache identity change.

## Regression investigation

The merged control's Bowser preparation counters against the supplied main
probe are 893.346M versus 895.658M for base.js (-0.26%), and 1,368.508M versus
1,351.769M for TypeScript (+1.24%). The previously reported d2ea9b4b
+2.6%/+2.3% does not reproduce in this control. Classic-script preparation
returns before the contextual-eval code changed in that commit.

A ten-preparation cycles profile of the prior shipping-equivalent lane probe
shows lexer next_token at 14.3% sampled self cycles, malloc at 3.3%, memmove at
3.0%, and source identity at 2.0%. This identifies a real recurring lexer cost;
it does not attribute the historical regression. Profile has zero lost samples,
uses CPU 14 and `--user-callchains`; uninstrumented paired counters are the
performance comparison.

Shipping-equivalent builds use agent-cargo with profile.test262 inheriting
release, opt-level 3 (also `*` and jawsm), and ThinLTO. Both control and final
have identical settings. Correctness uses the normal agent profile.

## Measurements

Five interleaved CPU-14 Bowser preparation pairs, millions of instructions:

| Source | Merged control -> final | Supplied main -> final |
| --- | ---: | ---: |
| base.js | 893.379 -> 885.242 (-0.91%) | 895.608 -> 885.281 (-1.15%) |
| TypeScript | 1,368.680 -> 1,345.353 (-1.70%) | 1,351.498 -> 1,345.376 (-0.45%) |

Both sources now use fewer preparation instructions than supplied main
(`52039e5e`). This recovers the current measured excess; it does not establish
the cause or reproduce the historical +2.6%/+2.3% report. Paired preparation
wall medians are base 119.3 -> 121.7 ms and TypeScript 207.0 -> 203.1 ms.
Wall/CPU remain noisy; no general preparation latency win is claimed.
Prepared output sizes are unchanged: base 285,282 Wasm bytes, TypeScript
355,904, and 4,096 native-text bytes for each probe.

Seven paired process runs, least RSS KiB / median minor faults:

| Source | Merged control | Final |
| --- | ---: | ---: |
| print(0) | 29,664 / 1,810 | 31,080 / 1,767 |
| base.js | 59,580 / 10,228 | 60,916 / 10,195 |
| TypeScript | 82,700 / 18,109 | 84,348 / 18,091 |

RSS deltas are below the host's 3 MiB noise threshold; no resident-memory win
is claimed. Fault reductions are small. Eliminating trivia allocations does
not remove original source, arena capacity, compiler scratch or fixed code.

ELF `.text*`: probe 36,422,064 -> 36,422,768 bytes (+704); CLI
46,828,576 -> 46,832,416 bytes (+3,840). Boa remains linked.

Seven-run final `vs-quickjs.py`: Bowser print(0) 30.8 MiB / 1,774 faults,
versus QuickJS 3.5 MiB / 259 faults. Page wall 0.164 s versus QuickJS 0.180 s.
The separate supplied-main scoreboard block gives print(0) 31.7 MiB / 1,708
faults and page 0.163 s / 64.9 MiB / 11,710 faults, versus final page
65.5 MiB / 11,589 faults. These blocks include all intervening trunk changes
and are context, not attributed lane wins. CPU timing is effectively flat.

Receipts: `prep-control/`, `prep-paired/`, `prep-main/`, `rss.json`, `vsq/`,
`vsq-main/`, `size-*.txt`, and `profile-report.txt`. All scratch is worktree-local.

## Correctness

Regression `tests/js/oxc-comment-trivia.js` checks ASI in block/line comments,
ignored purity annotations with real side effects, HTML comments, malformed
comments, repeated callable use, and exact comment retention in toString.
Dynamic compilation checks use feature detection for ordinary whole modules.

Normal agent-profile `--lib`: 455 passed, 22 ignored, zero failures.
- Whole-module comment regression: both optimizer settings pass (2 cases).
- Encode-checked linked corpus, threshold 2: 8 cases across both optimizer
  settings, 105 interpreter entries, 48 promotions, zero failures.
- Independent corpus, infinity: 8 cases, zero regressions; no unexpected native
  compilation below threshold.
- Test262: 281/285 pass at each optimizer setting. The remaining four variants
  are both modes of `language/comments/S7.4_A5.js` and `S7.4_A6.js`, exhaustive
  65,536-eval Unicode loops. Saved merged control reproduces the exact failure
  set/status: four runtime traps unoptimized, four timeouts optimized. These
  are existing failures, not newly lost passing variants. Receipts include
  `test262-{unoptimized,optimized}.log` and both control logs.
- Protected-path and whitespace checks pass. No checkpoint gates, full corpora,
  full Test262, runner/adapter changes, or protected ledger edits.

Lane-check Test262: `language/comments`, `language/asi`.

## Remaining Boa work

This session handles the requested preparation prerequisite, not a Boa deletion.
The remaining contextual class helper outliner and tiered direct/indirect-eval
shell still use Boa, as do shared JAWSM AST types. Module loading, deferred native
bodies and the shared interner already have Oxc/engine owners. Vendor/Cargo
removal remains outstanding.

Next: move contextual class helper outlining to the checked Oxc owner, then
remove the eval shell and Boa scope adapter. Preserve the existing interpreter
threshold and native helper ABI. Existing separate-eval template identity and
pre-super this-reading eval arrow limitations are unchanged.
