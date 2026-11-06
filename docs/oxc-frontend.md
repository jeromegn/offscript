# Stage 4: oxc conformance preflight

Branch `agent/oxc-frontend`, starting at `7ced7534`. Ordinary eager classic
scripts already default to oxc (previous session: 902 assertion variants,
zero script fallbacks). This step removes every Boa reference from
`src/conformance.rs`; it does not finish deleting Boa.

## Change and authorization

The user explicitly authorized replacing the adapter's Boa preflight parse.
Merge with `--allow-protected src/conformance.rs`. Changes there are confined
to parsing and the corresponding AST capability-check call; execution,
instrumentation, result classification and protocol are unchanged.

Single-case scripts, modules, harnesses and compile batches now use the shared
`early_errors` validator. Batch preflight retains the checked oxc programs and
uses `syntax_support/oxc.rs`, avoiding a second parse into Boa just to inspect
capabilities. Source syntax still precedes harness syntax, then harness
capability checks precede source capability checks. Strict/raw prefix handling
is unchanged. Classic scripts use the script goal; modules use the module goal;
harnesses always use the script goal. Regex and semantic early errors run too.

The capability walk preserves the legacy unsupported-feature diagnostics and
derived-constructor/arrow restrictions. Differential tests cover direct,
parenthesized and optional eval, optional private fields, nested classes,
instance/static/private elements, spread and tagged templates. Invalid source
regressions test top-level return/new.target/using, duplicate bindings, private
names, regexes, labels and strict/raw/module/harness goal separation.

## Cost and lifetime audit

Preflight runs for every Test262 candidate. It now builds oxc syntax/semantics
instead of Boa syntax/scopes. The capability walk keeps only scalar context,
reads names directly, and allocates no formatted identifiers or private-name
sets. Template checks avoid UTF-16 scans unless a string's byte length exceeds
the representation limit. Diagnostics transfer their owned strings without a
second copy. No guest code or unit format changes; no cache identity bump.

The two batch parse arenas live for one request, preserving error precedence;
semantic stores are dropped after validation. No AST, new cache, or source root
survives the request. Shared validation still allocates semantic stores and
preflight still parses again during actual compilation. Reduced Boa work is an
expected preparation benefit, not a measured RSS or instruction improvement.

## Focused checks

Logs/summaries: `target/oxc-stage4/` (uncommitted).

- `syntax_support::oxc::tests`: 2/2 pass, including differential checks in both
  units and whole-module capability modes.
- Existing `preflight_matches_single_case_parse_and_unsupported_results`: pass.
- Filtered `tier0_js_corpus`, threshold 2, `tier0-eval-expressions`: 2/2 variants,
  65 interpreter entries, 7 compilations, zero failures.
- Same filtered independently linked corpus, threshold inf: 2/2 variants,
  zero native bodies/contexts/promotions and zero regressions.
- Test262 `language/module-code` + `language/eval-code`: **1047/1051** at both
  optimization settings using the final CLI. All 1051 match recorded trunk
  variants at `d31f049d`; **zero passing-variant regressions**. Four existing
  runtime failures: strict/sloppy `direct/new.target-arrow.js` and
  `direct/super-call-arrow.js` under `language/eval-code`.
- `git diff --check` passes. `scripts/agents.py check --path .` reports only
  the authorized protected adapter path; merge with the override above.

No checkpoint/performance gates or new measurements were run. The final
incremental CLI build reported 1m10s on the shared host; this is not a matched
clean-build comparison. Binary text size and print(0) peak RSS before/after,
build-time comparisons, full corpora, full `--lib`, and Zoo budgets remain
integrator checkpoints and final Boa-deletion deliverables.

## Earlier eager-default failures discovered during this step

An initial test command omitted the wrapper's `--` separator, starting an
unfiltered library run; it was stopped. Two failures seen there reproduce in
focused tests with the default frontend and both pass with
`FERROSCRIPT_EAGER_FRONTEND=boa`:

- `dynamic::tests::independent_data_literals_resolve_keys_in_each_realm`:
  missing `fs_unit_key_table` import (encoded literal-key fast path).
- `dynamic::tests::independent_large_minified_sequences_outline_and_execute`:
  largest function 313583 bytes, over the test's 32000-byte outlining limit.

These tests do not enter conformance preflight. They identify incomplete eager
oxc optimization parity from the preceding default switch, not fixes in this
commit. The earlier eager default must restore encoded literals and outlining
before its full `--lib` gate can pass. Logs: `observed-*.log`, including matched
Boa-switch passes. Do not describe the full library suite as passing.

## Remaining removal work

Next: resolve the preceding eager-default failures before another removal step.
Then migrate runtime preludes, Boa syntax/scope/feature analysis (including the
remaining `syntax_support` Boa API), typed hints, probes, modules, REPL and
non-tiered eval/Function lowering. The oxc capability walk can replace remaining
Boa capability consumers as their source/AST boundaries migrate. Its Boa
reference checks are test-only and must disappear with the comparison frontend.

Keep module/eval/Function/prelude Test262 selections with their corresponding
migration commits. Once production and test Boa references are gone, delete
`vendor/boa-{ast,parser,interner}` and Cargo entries. Preserve the retained Boa
switch until its consumers and the eager parity gaps have been resolved.
