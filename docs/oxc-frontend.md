# Remaining oxc native fallbacks

Branch `agent/oxc-frontend`, session base `06c35bd3` (merged as requested).
The full no-Boa assertion goal is **not complete**. No unit format/cache identity
changed. Direct preparation remains the path from main.

## Completed steps

- BigInt literals consume oxc's normalized decimal digits. Up to 64 digits use
  a fixed array; larger constants fill one array incrementally, bounding the
  operand stack and temporary local count. The temporary root is cleared.
- Computed assignment/update references accept supported key expressions.
  Simple assignments convert at the write, after RHS evaluation. Compound
  reads/updates share one object-key conversion through `fs_reference_key`;
  primitive numeric keys stay numeric for array/typed-array fast paths.
- Logical assignments branch before RHS evaluation, inferred function naming
  and writes. Skipped const writes do not throw. Private/super references share
  their existing accessors.
- Tagged templates share ordinary call receiver resolution, script namespace +
  absolute UTF-16 site identity, and existing template-array initialization.
  Class/template endpoints share one source scan; the sorted offset vector dies
  with the compile. Only source with backticks needs the extra syntax walk.
  Substitutions fill one exact argument buffer. Suspension clears completed
  roots; tagged self tail calls retain identity-guarded return calls. Borrowed
  legacy islands keep their prior eligibility.
- Delete handles identifiers, properties and nonreferences without loading a
  reference's value. Super resolves derived `this` before evaluating a computed
  key and throwing, without key coercion/base access. Optional chains remain
  guarded. Strict/Proxy behavior uses the existing runtime helpers.
- Break, continue, labels and do/while use native control targets. Scope is
  restored at the destination after intervening finalizers. Only bodies with
  escaping branches add scope snapshots; ordinary loops keep their old emitted
  path. Completed/abandoned nested-loop snapshots and caught-throw roots are
  cleared. No new try region is added to a loop or labelled block.
- Switch handles ordered selection, default placement, fallthrough, shared
  lexical TDZ and suspended selectors. It reuses branch-destination scope cleanup;
  only suspended tests need extra value locals.
- Destructuring catch predeclares every binding before keys/defaults/iterator
  steps run, preserving TDZ and iterator closing. Simple catch identifiers keep
  their existing Annex B behavior.
- Final super repair preserves `this` resolution, key-expression evaluation,
  base capture, then key coercion before read/modify/write or after a simple
  assignment RHS. Effectful reads/tags use the same corrected base ordering;
  literal reads keep their old path. The expanded class-super regression covers
  prototype changes during both key evaluation and RHS evaluation.
- Native statistics report rejection identifiers only on unsupported paths.
  Accepted subtrees/contextual Super no longer overwrite the actual rejection.

## Focused validation

All linked/independent selections below use threshold 2 and both optimization
variants. Counts are **requests / oxc / Boa**, compared with the same preexisting
scripts in the session baseline; new regressions and different native-child
lowering change request totals. The table records step snapshots; these are not full-corpus totals.

| Step | Before | After | Linked variants |
| --- | --- | --- | --- |
| BigInt | 36 / 4 / 32 | 38 / 28 / 10 | 12 |
| Computed references | 202 / 175 / 27 | 212 / 210 / 2 | 26 |
| Logical assignment | 10 / 8 / 2 | 26 / 26 / 0 | 6 |
| Tagged-template rejection group | 250 / 202 / 48 | 264 / 254 / 10 | 26 |
| Delete | 136 / 118 / 18 | 154 / 150 / 4 | 16 |
| Loop control | 102 / 60 / 42 | 124 / 94 / 30 | 10 |
| Switch | 77 / 47 / 30 | 84 / 64 / 20 | 10 |
| Catch patterns | 26 / 16 / 10 | 34 / 30 / 4 | 4 |

- Every corresponding independent selection passes. Computed-reference focused
  selection and logical-assignment independent selection also pass with
  `FERROSCRIPT_OXC_NATIVE_STATS=assert`.
- New JS cases cover large/radix BigInts and suspension; reference-key ordering,
  Symbols, typed indices and null receivers; const/naming logical assignments;
  cold/promoted template identity, invalid escapes, UTF-16 offsets and tail
  calls; delete ordering/strictness; captured loop scopes, nested labelled exits,
  finally overrides, zero iterations, and generator suspension.
- All eight new regressions pass `FERROSCRIPT_OXC_NATIVE_STATS=assert` in
  linked and independent execution: 16 variants each, 104 linked requests,
  all oxc. BigInt checks in outer test drivers use the constructor so an
  unrelated unsupported top-level literal cannot force a script fallback.
- Latest ordinary `oxc-native-*` selection: **60 default/unoptimized variants
  pass**. Separate template/delete/switch selections also pass (10, 8 and 2 variants).
- Test262 at threshold 2: `language/statements/do-while` and
  `language/statements/labeled`, **107/107 pass**, repeated with
  `FERROSCRIPT_AGENT_TEST_OPTIMIZED=1`: **107/107 pass**. Switch also passes
  **216/216** at threshold 2 in both optimization settings.
- Try directory: **386/388** in both settings. The two failures are sloppy/strict
  `language/statements/try/completion-values.js` (`39` versus `undefined`). Both
  also fail on the current eager Boa path and the pre-session
  `target/baseline-ferroscript`, with the same message; they are not introduced
  by this lane. Receipts: `try-completion-{eager,baseline}.log`.
- Three-sample Zoo after every step, warmed execution with setup subtracted,
  threshold 2 versus linked eager: raytrace about **-1.67%**, richards about
  **-0.06%**, deltablue **+0.16%**, all within +5%. Probe uses the agent wrapper's
  test262 profile. These are generated execution instruction counts, not frontend
  compilation or RSS. Latest receipt: `target/remaining-native/catch-zoo.json`.
- `git diff --check` and `scripts/agents.py check --path .` pass at each commit.
  Other receipts are under `target/remaining-native/`, not committed.

## Final source selection and repair

`final-order-selection.log`: **258 variants, zero failures**, 1,572 requests /
1,328 oxc / **244 Boa**, versus the same preexisting selection's 1,418 / 1,020 /
**398 Boa**. The eight new regressions add no Boa fallbacks. The unchanged
14,000-argument `large-local-slots.js` was excluded from this repair rerun; it
passed both variants in the earlier broader run. This is a filtered selection,
not a full tests/js assertion. The final independent super selection and both
ordinary class-super variants pass. Final three-sample Zoo is -1.671%, -0.061%,
+0.160% (raytrace/richards/deltablue); `order-zoo.json`. The probe disables dynamic
native disk caching, so it compiles the current frontend before each window.

## Costs and remaining work

No persistent cache, runtime helper, host crossing or retained AST was added.
Template offsets add one Vec field to the compiler translator and bounded
per-body scratch; no AST or populated offset vector survives the compile.
Remaining allocations include runtime BigInt construction, first-use frozen
arrays/site registry entries, and each tagged call's argument buffer. Compound
nonliteral keys add a reference-key call; literal keys/simple writes do not.
Scope snapshots are bounded by syntactic loop/label count and exist only when
branches can escape. Generated code size, resident memory and frontend cost were
not measured; the integrator owns checkpoint gates and preparation measurements.

Baseline diagnostic selection: 122 scripts / 244 variants, zero failures,
1,424 / 1,024 / 400. It was derived from the old fallback log and is not claimed
to cover every current fallback. Final selected Boa groups: 88 deferred
whole-script helpers and 156 ordinary bodies, including 62 class/private-shape rejections, 22 for-of, 14 Annex B block functions,
14 optional chains, 14 calls, and smaller groups. Direct eval and destructuring
assignments also remain. Script helpers need script/borrowed-frame ABI handling,
not ordinary function lowering.
The two eager-child fallbacks are eval-bearing arrows created by indirect eval
in `oxc-catalog-layouts.js` and `tier0-deferred-preparation.js`. The 64-argument
call/new guard remains; implement streaming arguments after the body/child work.

Integrator Test262 directories: `language/literals/bigint`,
`language/expressions/assignment`, `language/expressions/compound-assignment`,
`language/expressions/logical-assignment`, `language/expressions/postfix-increment`,
`language/expressions/prefix-increment`, `language/expressions/tagged-template`,
`language/expressions/template-literal`, `language/expressions/delete`,
`language/statements/for`, `language/statements/while`,
`language/statements/do-while`, `language/statements/labeled`,
`language/statements/switch`, `language/statements/try`, plus `language/expressions/super`.
